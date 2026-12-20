//! Planar Untangle: drag the points until no two lines cross.
//!
//! Generation:
//! 1. Scatter `n` distinct points on an integer lattice in a square of side
//!    about 4·sqrt(n).
//! 2. Offer every point its few nearest neighbours as edges, shortest first,
//!    and accept an edge when it crosses no accepted edge, passes through no
//!    other point and keeps both degrees at most [`MAX_DEG`] (a point still
//!    alone afterwards may exceed that). This layout is planar by
//!    construction and, stretched over the whole world, is the solution.
//! 3. Draw a uniformly random order of all points: the start has them evenly
//!    on one circle in that order, at every size. The world grows with `n` so
//!    that neighbours on the circle are always about [`SPACING`] units apart.
//!
//! The description holds the edges, the solution's lattice points and the
//! order around the circle.
//!
//! The space is that square for `box`. For `open` there are no borders: a
//! point may be moved [`OUT`] sides of the square away from it in every
//! direction. The points are bucketed sparsely, only where there are some.
//!
//! Positions are integers in 1/[`FP`] of a world unit, fine enough that even
//! the largest circle is strictly convex after rounding: no point of the start
//! lies on another's line, and two chords cross exactly when their ends
//! interleave. Crossing tests are exact (f64 with an error bound, i128 where
//! that cannot decide). Two edges sharing an endpoint do not cross unless one
//! runs along the other; a point lying on a line it does not end on counts as
//! a crossing. Any layout without crossings wins.
//!
//! The crossing count is kept per edge and in total. At the start it comes
//! from the order around the circle in O(m log m). A move of one point tests
//! its few edges against all others once, which on a tangled board is what the
//! move changes.
//!
//! A press takes the nearest point within [`GRAB`] units, or within
//! [`GRAB_PX`] pixels where that is more. Games begun before [`GRAB`] was this
//! large replay with [`OLD_GRAB`] up to the mark `save::NEW_DRAGS`.
//!
//! With keys there is no cell grid for the shared cursor. A ring marks a
//! chosen point; the arrows go to the nearest point within 45 degrees of
//! theirs, found bucket by bucket. A point picked up is carried in steps of
//! [`STEPS`] to a bucket side (the mean spacing of a solved board), and putting
//! it down is the one move a drag there would make.
//!
//! Drawing is bounded by the screen, not by the number of lines. Up to
//! [`MAX_LINES`] lines in view are all drawn. Beyond that a sample of them
//! (edges are stored in random order, so those of lowest index are a fair one)
//! gives the length of line in every small square of the view, and the square
//! is shaded as dark as drawing all of them there would make it.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;

use crate::save::{NEW_DRAGS, OLD_DRAGS};
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, SOLVE_ENTRIES, Session, Theme,
    View, Writer, key,
};

pub struct Untangle;

/// How many sides of the square an open space reaches beyond it on each side.
/// At the largest size that is about four million units, where the `f32` of
/// pointer and picture is still fine to half a unit.
const OUT: i64 = 64;
/// Fixed-point steps per world unit.
const FP: i64 = 1 << 17;
/// Moved points land on multiples of this (1/64 unit), exact in `f32` at every size.
const SNAP: i64 = FP / 64;
/// Arrow steps of a carried point to the side of a point bucket; W, A, S and D
/// go four at once.
const STEPS: i64 = 8;
/// Distance between neighbours on the starting circle, in units.
const SPACING: f64 = 2.0;
const MIN_N: usize = 4;
const MAX_N: usize = 200_000;
/// Degree limit while adding edges.
const MAX_DEG: usize = 4;
/// Solve goes step by step while undoing one of its entries tests points
/// against no more lines than this in all: about as many as a move of one
/// point does on the largest board.
const MAX_RECOUNT: usize = 2 * MAX_N;
/// Nearest neighbours offered as edges per point.
const NEAR: usize = 6;
/// Bucket side on the solution's lattice (about one point per bucket).
const GEN_BUCKET: i64 = 4;
/// No edge of a solution is longer than this along either axis, in lattice steps.
const REACH: i64 = 3 * GEN_BUCKET;
/// Where the generator's neighbours ([`SPACING`] apart) are at least this many
/// screen pixels apart, lines and points are drawn large; at [`CLOSE`] and
/// below they are thin and small, and in between in between.
const ROOMY: f32 = 20.0;
const CLOSE: f32 = 6.0;
/// The grab radius in units, the same as it was before, and the radius in
/// pixels of the engine's scale it never falls below.
const GRAB: f64 = 1.0;
const OLD_GRAB: f64 = 0.6;
const GRAB_PX: f64 = 14.0;
/// The large sizes in screen pixels: a line's width and a point's radius.
const WIDE: f32 = 2.0;
const DOT: f32 = 4.5;
/// Lines are drawn wide up to the first number of them, thin from the second.
const FEW_LINES: f32 = 150.0;
const MANY_LINES: f32 = 600.0;
/// With at most this many points in view all their lines are drawn.
const ALL_LINES: usize = 300;
/// With more points in view than this all are drawn small.
const MAX_SIZED: usize = 1000;
/// Up to this many lines passing through the view are all drawn.
const MAX_LINES: usize = 6000;
/// With more, this many of them stand for all.
const SAMPLE: usize = 12_000;
/// Side of the shaded squares, in pixels.
const CELL: f64 = 4.0;
/// Most lines drawn over the shading, and the length of them in pixels per
/// pixel of the view.
const TEXTURE: usize = 1500;
const TEXTURE_COVER: f64 = 0.15;
/// A line over more squares of the shading than this is long: where lines are
/// few it shows as it runs, not as a staircase of squares.
const LONG: f64 = 16.0;
/// The fewest such squares that are drawn as lines.
const LONE_LEAST: usize = 64;
/// With more edges than this, a view of a small part of the world finds the
/// edges crossing it by [`Edges`] rather than looking at all.
const INDEX_FROM: usize = 20_000;
/// The most edges a frame puts into that index, or sorts in it: a larger one
/// is made over several frames.
const INDEX_PART: usize = 100_000;
/// Side of the buckets of short edges, in point buckets: longer than the edges
/// of a solution.
const SHORT: i64 = 4;
/// Most directions long edges are told apart by.
const DIRECTIONS: i64 = 1024;

static SPEC: [ParamSpec; 2] = [
    ParamSpec::int("n", "Points", MIN_N as i64, MAX_N as i64, 10),
    ParamSpec::choice("space", "Space", &["open", "box"], 0),
];

type Pt = (i64, i64);

impl Puzzle for Untangle {
    fn id(&self) -> &'static str {
        "untangle"
    }
    fn name(&self) -> &'static str {
        "Planar Untangle"
    }
    fn blurb(&self) -> &'static str {
        "Drag the points until no two lines cross."
    }
    fn help(&self) -> &'static str {
        "The points start on a circle in random order. Press on a point, drag it and let go to move it. Lines that \
         cross are drawn in red. Lines meeting at a shared point do not cross, but a point lying on a line counts \
         as a crossing. In an open space there are no borders: a point can be dragged far away, to take part of the \
         tangle aside, and Fit brings all points into view; in a box they stay on the board. Every puzzle can be untangled, and any layout without crossings wins, not only the one the \
         puzzle was made from. A great many lines in view are shown as shading, as dark as drawing every one of them \
         would make it, with only some drawn singly; zoom in on a point to see all of its lines. Keys: the arrows \
         move a ring to the nearest point that way; Enter picks that point up, the arrows then move it a step and \
         W, A, S, D four steps; Enter puts it down (not onto another point) and X puts it back. Solve moves the \
         points one by one to where they were when the puzzle was made, until no lines cross; with more than \
         about 14000 out of place it is one move."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("10 points", "n=10,space=open"),
            ("6 points", "n=6,space=open"),
            ("15 points", "n=15,space=open"),
            ("25 points", "n=25,space=open"),
            ("50 points", "n=50,space=open"),
            ("200 points", "n=200,space=open"),
            ("5000 points", "n=5000,space=open"),
            ("200000 points", "n=200000,space=open"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let n = p.usize("n").clamp(MIN_N, MAX_N);
        loop {
            let sol = scatter(n, rng);
            let mut ends = connect(&sol);
            // A graph whose edges all share a point never crosses; try another.
            if ends.len() < 2 {
                continue;
            }
            rng.shuffle(&mut ends);
            let mut order: Vec<u32> = (0..n as u32).collect();
            for _ in 0..20 {
                rng.shuffle(&mut order);
                if interleaved(&ends, &order).iter().any(|&k| k > 0) {
                    let mut desc = encode(&ends, &sol, &order);
                    desc.push(p.get("space") as u8);
                    return Ok(desc);
                }
            }
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (ends, sol, order, open) = decode(desc)?;
        Ok(Session::boxed(Tangle::new(ends, &sol, &order, open)))
    }
}

/// How far from [`CLOSE`] to [`ROOMY`] neighbours are at `px` screen pixels a
/// unit: 0 to 1.
fn roominess(px: f32) -> f32 {
    ((SPACING as f32 * px - CLOSE) / (ROOMY - CLOSE)).clamp(0.0, 1.0)
}

/// A point's radius in screen pixels where neighbours leave it room: from 0.12
/// units (at most [`DOT`]) where they are close to [`DOT`].
fn point_radius(px: f32) -> f32 {
    let small = (0.12 * px).min(DOT);
    small + roominess(px) * (DOT - small)
}

/// Lattice units per side of the square the solution is scattered in.
fn side(n: usize) -> i64 {
    let want = 16 * n as i64;
    let mut l = (want as f64).sqrt() as i64;
    while l * l < want {
        l += 1;
    }
    l
}

/// The world's side in units: room for the circle and the solution's
/// lattice, plus a unit of margin all round.
fn world(n: usize) -> i64 {
    let circle = (n as f64 * SPACING / std::f64::consts::PI) as i64 + 1;
    side(n).max(circle) + 2
}

fn encode(ends: &[(u32, u32)], sol: &[Pt], order: &[u32]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(sol.len() as u64);
    out.var(ends.len() as u64);
    for &(a, b) in ends {
        out.var(a as u64);
        out.var(b as u64);
    }
    for p in sol {
        out.var(p.0 as u64);
        out.var(p.1 as u64);
    }
    for &i in order {
        out.var(i as u64);
    }
    out.0
}

/// Edges, the solution on its lattice, the points in order around the circle,
/// whether the space is open.
type Parts = (Vec<(u32, u32)>, Vec<Pt>, Vec<u32>, bool);

fn decode(desc: &[u8]) -> Result<Parts, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let n = r.range(MIN_N, MAX_N)?;
    let m = r.range(1, 3 * n)?;
    let mut ends = Vec::with_capacity(m);
    for _ in 0..m {
        ends.push((r.range(0, n - 1)? as u32, r.range(0, n - 1)? as u32));
    }
    let l = side(n) as usize;
    let mut sol = Vec::with_capacity(n);
    for _ in 0..n {
        sol.push((r.range(1, l)? as i64, r.range(1, l)? as i64));
    }
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    for _ in 0..n {
        let i = r.range(0, n - 1)?;
        if std::mem::replace(&mut seen[i], true) {
            return Err(corrupt());
        }
        order.push(i as u32);
    }
    let open = r.range(0, 1)? == 0;
    if !planar(&ends, &sol) {
        return Err(corrupt());
    }
    Ok((ends, sol, order, open))
}

// ---------------------------------------------------------------- geometry

/// Sign of the cross product (b - a) × (c - a).
fn orient(a: Pt, b: Pt, c: Pt) -> i32 {
    let (ux, uy, vx, vy) = (b.0 - a.0, b.1 - a.1, c.0 - a.0, c.1 - a.1);
    // The differences are below 2^53, so only the products and their
    // difference are rounded, each by at most 2^-53 of itself.
    let (l, r) = (ux as f64 * vy as f64, uy as f64 * vx as f64);
    let det = l - r;
    if det.abs() > (l.abs() + r.abs()) * 4e-16 {
        return if det > 0.0 { 1 } else { -1 };
    }
    (ux as i128 * vy as i128 - uy as i128 * vx as i128).signum() as i32
}

/// For `p` collinear with segment ab: whether it lies on the closed segment.
fn within(a: Pt, b: Pt, p: Pt) -> bool {
    a.0.min(b.0) <= p.0 && p.0 <= a.0.max(b.0) && a.1.min(b.1) <= p.1 && p.1 <= a.1.max(b.1)
}

/// Whether the closed segments ab and cd meet.
fn segs_meet(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    sides_meet(orient(c, d, a), orient(c, d, b), a, b, c, d)
}

/// The same, given the sides `d1` of a and `d2` of b of the line cd.
fn sides_meet(d1: i32, d2: i32, a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    if d1 * d2 > 0 {
        return false;
    }
    let (d3, d4) = (orient(a, b, c), orient(a, b, d));
    if d3 * d4 > 0 {
        return false;
    }
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    (d1 == 0 && within(c, d, a))
        || (d2 == 0 && within(c, d, b))
        || (d3 == 0 && within(a, b, c))
        || (d4 == 0 && within(a, b, d))
}

/// Whether two edges cross by the rules: meeting at a shared endpoint is fine,
/// running along each other from one is not.
fn edges_cross(pos: &[Pt], e: (u32, u32), f: (u32, u32)) -> bool {
    let p = |i: u32| pos[i as usize];
    let shared = [e.0 == f.0, e.0 == f.1, e.1 == f.0, e.1 == f.1];
    match shared {
        [false, false, false, false] => segs_meet(p(e.0), p(e.1), p(f.0), p(f.1)),
        [true, false, false, true] | [false, true, true, false] => true,
        _ => {
            let (a, b) = if e.0 == f.0 || e.0 == f.1 { (e.0, e.1) } else { (e.1, e.0) };
            let c = if f.0 == a { f.1 } else { f.0 };
            let (pa, pb, pc) = (p(a), p(b), p(c));
            along(pa, pb, pc)
        }
    }
}

/// Whether the segments from `o` to `a` and to `b` run along each other.
fn along(o: Pt, a: Pt, b: Pt) -> bool {
    let dot = |u: i64, v: i64| u as i128 * v as i128;
    orient(o, a, b) == 0 && dot(a.0 - o.0, b.0 - o.0) + dot(a.1 - o.1, b.1 - o.1) > 0
}

/// Deterministic sine and cosine from basic arithmetic only (the platform's
/// libm may differ between native and WebAssembly builds).
fn sin_cos(t: f64) -> (f64, f64) {
    let x = if t > std::f64::consts::PI { t - 2.0 * std::f64::consts::PI } else { t };
    let (mut s, mut c) = (0.0, 0.0);
    let (mut ts, mut tc) = (x, 1.0);
    for k in 1..=16 {
        s += ts;
        c += tc;
        let k = k as f64;
        ts *= -x * x / ((2.0 * k) * (2.0 * k + 1.0));
        tc *= -x * x / ((2.0 * k - 1.0) * (2.0 * k));
    }
    (s, c)
}

// ---------------------------------------------------------------- buckets

/// A square grid of buckets of ids over a square of side `wf`.
struct Grid {
    g: usize,
    b: i64,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(wf: i64, b: i64) -> Grid {
        let g = (wf / b + 1) as usize;
        Grid { g, b, cells: vec![Vec::new(); g * g] }
    }

    /// All of `pts`, each bucket in order of id.
    fn of_points(wf: i64, b: i64, pts: &[Pt]) -> Grid {
        let mut grid = Grid::new(wf, b);
        for (i, &p) in pts.iter().enumerate() {
            let c = grid.of(p);
            grid.cells[c].push(i as u32);
        }
        grid
    }

    fn cell(&self, v: i64) -> usize {
        ((v.max(0) / self.b) as usize).min(self.g - 1)
    }

    fn of(&self, p: Pt) -> usize {
        self.cell(p.1) * self.g + self.cell(p.0)
    }

    /// Every bucket meeting the rectangle.
    fn rect(&self, x0: i64, y0: i64, x1: i64, y1: i64, mut f: impl FnMut(usize)) {
        for cy in self.cell(y0)..=self.cell(y1) {
            for cx in self.cell(x0)..=self.cell(x1) {
                f(cy * self.g + cx);
            }
        }
    }

    /// Every bucket meeting the segment's bounding box.
    fn span(&self, a: Pt, b: Pt, f: impl FnMut(usize)) {
        self.rect(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1), f);
    }
}

/// Points by place, in square buckets of side `b` anywhere in the plane, only
/// those holding any being kept: by row and column, the ids in order.
struct Points {
    b: i64,
    cells: BTreeMap<(i64, i64), Vec<u32>>,
}

impl Points {
    fn new(b: i64, pts: &[Pt]) -> Points {
        let mut points = Points { b, cells: BTreeMap::new() };
        for (i, &p) in pts.iter().enumerate() {
            points.cells.entry(points.key(p)).or_default().push(i as u32);
        }
        points
    }

    fn key(&self, p: Pt) -> (i64, i64) {
        (p.1.div_euclid(self.b), p.0.div_euclid(self.b))
    }

    /// The points of the bucket holding `p`.
    fn at(&self, p: Pt) -> &[u32] {
        self.cells.get(&self.key(p)).map_or(&[], Vec::as_slice)
    }

    /// The points of every bucket meeting the rectangle, row by row.
    fn rect(&self, x0: i64, y0: i64, x1: i64, y1: i64, mut f: impl FnMut(&[u32])) {
        let ((cy0, cx0), (cy1, cx1)) = (self.key((x0, y0)), self.key((x1, y1)));
        if cx0 > cx1 || cy0 > cy1 {
            return;
        }
        // Look up each bucket of a small rectangle; for a large one go
        // through those there are in its rows.
        if (cx1 - cx0 + 1).saturating_mul(cy1 - cy0 + 1) <= self.cells.len() as i64 {
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    if let Some(ids) = self.cells.get(&(cy, cx)) {
                        f(ids);
                    }
                }
            }
        } else {
            for (&(_, cx), ids) in self.cells.range((cy0, i64::MIN)..=(cy1, i64::MAX)) {
                if cx >= cx0 && cx <= cx1 {
                    f(ids);
                }
            }
        }
    }

    /// Move `id` between buckets, keeping them sorted so that the order does
    /// not depend on the moves played.
    fn shift(&mut self, id: u32, from: Pt, to: Pt) {
        let (c, d) = (self.key(from), self.key(to));
        if c == d {
            return;
        }
        if let Some(ids) = self.cells.get_mut(&c) {
            if let Ok(k) = ids.binary_search(&id) {
                ids.remove(k);
            }
            if ids.is_empty() {
                self.cells.remove(&c);
            }
        }
        let ids = self.cells.entry(d).or_default();
        if let Err(k) = ids.binary_search(&id) {
            ids.insert(k, id);
        }
    }
}

/// Edges by where they are, to find those that can cross a rectangle. Short
/// ones (neither side of their box longer than `b`) by the bucket of side `b`
/// holding the box's least corner. A long one crosses too many buckets for
/// that: it goes by its length (the next power of two), its direction (the
/// longer, the finer told apart) and its distance from `origin` across that
/// direction. Each group is a row sorted by that distance, or by the column.
struct Edges {
    b: i64,
    origin: i64,
    /// Class (0 for short edges, else the bits of the length) and row or
    /// direction.
    groups: BTreeMap<(u32, i64), Vec<(i64, u32)>>,
}

impl Edges {
    /// The whole index at once, to compare with one made in parts.
    #[cfg(test)]
    fn new(b: i64, origin: i64, ends: &[(u32, u32)], pos: &[Pt]) -> Edges {
        let mut edges = Edges { b, origin, groups: BTreeMap::new() };
        for (e, &(u, v)) in ends.iter().enumerate() {
            edges.put(e as u32, pos[u as usize], pos[v as usize]);
        }
        for row in edges.groups.values_mut() {
            row.sort_unstable();
        }
        edges
    }

    /// Put an edge at the end of its row, which is then to be sorted.
    fn put(&mut self, e: u32, a: Pt, b: Pt) {
        let (group, key) = self.place(a, b);
        self.groups.entry(group).or_default().push((key, e));
    }

    fn directions(&self, class: u32) -> i64 {
        (((1i64 << class) / self.b).max(1) as u64 * 4).next_power_of_two().min(DIRECTIONS as u64) as i64
    }

    /// The unit normal of direction `k` of `of`: those cut half a turn evenly
    /// along the diamond |x| + |y| = 1.
    fn normal(k: i64, of: i64) -> (f64, f64) {
        let p = (k as f64 + 0.5) * 2.0 / of as f64;
        let (x, y) = (1.0 - p, 1.0 - (1.0 - p).abs());
        let len = x.hypot(y);
        (-y / len, x / len)
    }

    fn across(&self, n: (f64, f64), p: Pt) -> f64 {
        n.0 * (p.0 - self.origin) as f64 + n.1 * (p.1 - self.origin) as f64
    }

    /// The group of the edge from `a` to `b`, and where in it.
    fn place(&self, a: Pt, b: Pt) -> ((u32, i64), i64) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.abs().max(dy.abs());
        if len <= self.b {
            return ((0, a.1.min(b.1).div_euclid(self.b)), a.0.min(b.0).div_euclid(self.b));
        }
        let class = i64::BITS - len.leading_zeros();
        let (dx, dy) = if dy < 0 || (dy == 0 && dx < 0) { (-dx, -dy) } else { (dx, dy) };
        let turn = 1.0 - dx as f64 / (dx.abs() + dy) as f64;
        let of = self.directions(class);
        let k = ((turn / 2.0 * of as f64) as i64).min(of - 1);
        let n = Edges::normal(k, of);
        ((class, k), self.across(n, a).min(self.across(n, b)).floor() as i64)
    }

    fn remove(&mut self, e: u32, a: Pt, b: Pt) {
        let (group, key) = self.place(a, b);
        if let Some(row) = self.groups.get_mut(&group) {
            if let Ok(k) = row.binary_search(&(key, e)) {
                row.remove(k);
            }
            if row.is_empty() {
                self.groups.remove(&group);
            }
        }
    }

    fn add(&mut self, e: u32, a: Pt, b: Pt) {
        let (group, key) = self.place(a, b);
        let row = self.groups.entry(group).or_default();
        if let Err(k) = row.binary_search(&(key, e)) {
            row.insert(k, (key, e));
        }
    }

    /// Every edge that can cross the rectangle, and some that do not, each
    /// once. `None` when there are more than `most`.
    fn near(&self, lo: Pt, hi: Pt, most: usize) -> Option<Vec<u32>> {
        let mut out = Vec::new();
        let mut take = |row: &[(i64, u32)], from: i64, to: i64| {
            let i = row.partition_point(|x| x.0 < from);
            let j = i + row[i..].partition_point(|x| x.0 <= to);
            let fits = out.len() + (j - i) <= most;
            if fits {
                out.extend(row[i..j].iter().map(|x| x.1));
            }
            fits
        };
        // A short edge begins at most a bucket before the rectangle.
        let first = |v: i64| (v - self.b).div_euclid(self.b);
        let rows = (0, first(lo.1))..=(0, hi.1.div_euclid(self.b));
        for (_, row) in self.groups.range(rows) {
            if !take(row, first(lo.0), hi.0.div_euclid(self.b)) {
                return None;
            }
        }
        for (&(class, k), row) in self.groups.range((1, i64::MIN)..) {
            let of = self.directions(class);
            let n = Edges::normal(k, of);
            let corners = [lo, (lo.0, hi.1), (hi.0, lo.1), hi].map(|p| self.across(n, p));
            let from = corners.iter().fold(f64::MAX, |a, &b| a.min(b));
            let to = corners.iter().fold(f64::MIN, |a, &b| a.max(b));
            // An edge is at most this far across its group's direction: its
            // length times the most its own direction differs, 2 / of.
            let spread = (1i64 << class) as f64 * std::f64::consts::SQRT_2 * 2.0 / of as f64;
            if !take(row, (from - spread).floor() as i64 - 1, to.ceil() as i64 + 1) {
                return None;
            }
        }
        Some(out)
    }
}

/// How many squares of a grid are filled, in any block of them.
struct Filled {
    cols: usize,
    rows: usize,
    /// Filled squares above and left of each corner.
    sums: Vec<u32>,
}

impl Filled {
    fn new(len: &[[f32; 2]], cols: usize) -> Filled {
        let rows = len.len() / cols;
        let mut sums = vec![0; (cols + 1) * (rows + 1)];
        for y in 0..rows {
            let mut row = 0;
            for x in 0..cols {
                let l = len[y * cols + x];
                row += (l[0] + l[1] > 0.0) as u32;
                sums[(y + 1) * (cols + 1) + x + 1] = sums[y * (cols + 1) + x + 1] + row;
            }
        }
        Filled { cols, rows, sums }
    }

    /// The filled squares and all squares at most `r` from square `k` each way.
    fn around(&self, k: usize, r: usize) -> (u32, usize) {
        let (x, y) = (k % self.cols, k / self.cols);
        let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(self.cols));
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(self.rows));
        let at = |x: usize, y: usize| self.sums[y * (self.cols + 1) + x];
        (at(x1, y1) + at(x0, y0) - at(x0, y1) - at(x1, y0), (x1 - x0) * (y1 - y0))
    }

    /// Whether any square of the block from `p` to `q` is filled.
    fn any_between(&self, p: usize, q: usize) -> bool {
        let at = |x: usize, y: usize| self.sums[y * (self.cols + 1) + x];
        let (x0, y0) = (p % self.cols, p / self.cols);
        let (x1, y1) = (q % self.cols + 1, q / self.cols + 1);
        at(x1, y1) + at(x0, y0) > at(x0, y1) + at(x1, y0)
    }

    /// A filled square where lines are few: of the squares near it at most
    /// four in five are filled, and of those farther around at most half.
    fn lone(&self, k: usize) -> bool {
        let few = |r: usize, one_in: usize, of: usize| {
            let (filled, all) = self.around(k, r);
            filled as usize * of <= all * one_in
        };
        few(2, 4, 5) && few(7, 1, 2)
    }
}

// ---------------------------------------------------------------- generation

/// `n` distinct lattice points in [1, side]².
fn scatter(n: usize, rng: &mut Rng) -> Vec<Pt> {
    let l = side(n) as usize;
    let mut taken = vec![false; l * l];
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let k = rng.below(l * l);
        if !taken[k] {
            taken[k] = true;
            out.push(((k % l) as i64 + 1, (k / l) as i64 + 1));
        }
    }
    out
}

/// Planar edges between near neighbours, shortest first.
fn connect(pts: &[Pt]) -> Vec<(u32, u32)> {
    let n = pts.len();
    let pg = Grid::of_points(side(n), GEN_BUCKET, pts);
    let d2 = |a: Pt, b: Pt| (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2);
    let mut cand: Vec<(i64, u32, u32)> = Vec::with_capacity(n * NEAR);
    let mut near: Vec<(i64, u32)> = Vec::new();
    for (i, &p) in pts.iter().enumerate() {
        near.clear();
        let r = 2 * GEN_BUCKET;
        pg.rect(p.0 - r, p.1 - r, p.0 + r, p.1 + r, |c| {
            for &j in &pg.cells[c] {
                if j as usize != i {
                    near.push((d2(p, pts[j as usize]), j));
                }
            }
        });
        near.sort_unstable();
        crate::work::tick(near.len());
        for &(d, j) in near.iter().take(NEAR) {
            let i = i as u32;
            cand.push((d, i.min(j), i.max(j)));
        }
    }
    cand.sort_unstable();
    cand.dedup();

    let mut eg = Grid::new(side(n), GEN_BUCKET);
    let mut ends: Vec<(u32, u32)> = Vec::new();
    let mut deg = vec![0usize; n];
    for pass in 0..2 {
        for &(_, a, b) in &cand {
            crate::work::tick(1);
            let (ua, ub) = (a as usize, b as usize);
            let fits = if pass == 0 { deg[ua] < MAX_DEG && deg[ub] < MAX_DEG } else { deg[ua] == 0 || deg[ub] == 0 };
            // In the second pass one end has no edges, so the pair is new.
            if !fits {
                continue;
            }
            let (pa, pb) = (pts[ua], pts[ub]);
            let mut ok = true;
            pg.span(pa, pb, |c| {
                for &q in &pg.cells[c] {
                    if q != a && q != b && orient(pa, pb, pts[q as usize]) == 0 && within(pa, pb, pts[q as usize]) {
                        ok = false;
                    }
                }
            });
            if !ok {
                continue;
            }
            eg.span(pa, pb, |c| {
                for &f in &eg.cells[c] {
                    crate::work::tick(1);
                    if edges_cross(pts, (a, b), ends[f as usize]) {
                        ok = false;
                    }
                }
            });
            if !ok {
                continue;
            }
            let id = ends.len() as u32;
            ends.push((a, b));
            deg[ua] += 1;
            deg[ub] += 1;
            let mut cells = Vec::new();
            eg.span(pa, pb, |c| cells.push(c));
            for c in cells {
                eg.cells[c].push(id);
            }
        }
    }
    ends
}

/// Whether the edges are as [`connect`] makes them: none longer than
/// [`REACH`], none of length zero and no two crossing (or equal).
fn planar(ends: &[(u32, u32)], sol: &[Pt]) -> bool {
    let mut eg = Grid::new(side(sol.len()), GEN_BUCKET);
    let mut cells = Vec::new();
    for (e, &(a, b)) in ends.iter().enumerate() {
        let (pa, pb) = (sol[a as usize], sol[b as usize]);
        if pa == pb || (pa.0 - pb.0).abs() > REACH || (pa.1 - pb.1).abs() > REACH {
            return false;
        }
        cells.clear();
        eg.span(pa, pb, |c| cells.push(c));
        for &c in &cells {
            crate::work::tick(eg.cells[c].len());
            if eg.cells[c].iter().any(|&f| edges_cross(sol, (a, b), ends[f as usize])) {
                return false;
            }
        }
        for &c in &cells {
            eg.cells[c].push(e as u32);
        }
    }
    true
}

/// The solution's lattice points stretched over the whole world.
fn stretch(sol: &[Pt]) -> Vec<Pt> {
    let n = sol.len();
    let step = (world(n) - 2) * FP / (side(n) - 1) / SNAP * SNAP;
    sol.iter().map(|p| (FP + (p.0 - 1) * step, FP + (p.1 - 1) * step)).collect()
}

/// Points evenly on a circle in the given order.
fn circle(order: &[u32]) -> Vec<Pt> {
    let n = order.len();
    let centre = (world(n) * FP) as f64 / 2.0;
    let radius = centre - FP as f64;
    let mut out = vec![(0, 0); n];
    for (k, &i) in order.iter().enumerate() {
        let (s, c) = sin_cos(2.0 * std::f64::consts::PI * k as f64 / n as f64);
        out[i as usize] = ((centre + radius * c).round() as i64, (centre + radius * s).round() as i64);
    }
    out
}

/// Crossings of every edge when the points are in convex position in the
/// given order: for a chord (l, r), the chords with exactly one end strictly
/// between l and r and the other strictly outside. Edges must be distinct.
fn interleaved(ends: &[(u32, u32)], order: &[u32]) -> Vec<u32> {
    let n = order.len();
    crate::work::tick(n + ends.len());
    let mut place = vec![0u32; n];
    for (k, &i) in order.iter().enumerate() {
        place[i as usize] = k as u32;
    }
    // Chord ends at places before k.
    let mut before = vec![0u32; n + 1];
    let mut chords: Vec<(u32, u32, u32)> = Vec::with_capacity(ends.len());
    for (e, &(a, b)) in ends.iter().enumerate() {
        let (a, b) = (place[a as usize], place[b as usize]);
        before[a as usize + 1] += 1;
        before[b as usize + 1] += 1;
        chords.push((a.min(b), a.max(b), e as u32));
    }
    for k in 0..n {
        before[k + 1] += before[k];
    }
    let mut cross: Vec<u32> = vec![0; ends.len()];
    for &(l, r, e) in &chords {
        cross[e as usize] = before[r as usize] - before[l as usize + 1];
    }
    // Those sharing an end with (l, r), the other end strictly between.
    chords.sort_unstable_by_key(|&(l, r, _)| (r, std::cmp::Reverse(l)));
    for same in chords.chunk_by(|a, b| a.1 == b.1) {
        for (k, c) in same.iter().enumerate() {
            cross[c.2 as usize] -= k as u32;
        }
    }
    chords.sort_unstable();
    for same in chords.chunk_by(|a, b| a.0 == b.0) {
        for (k, c) in same.iter().enumerate() {
            cross[c.2 as usize] -= k as u32;
        }
    }
    // Those strictly inside (l, r) have both ends there: a Fenwick tree over
    // right ends, filled from the last left end backwards.
    let mut tree = vec![0u32; n + 1];
    for same in chords.chunk_by(|a, b| a.0 == b.0).rev() {
        for &(_, r, e) in same {
            let (mut k, mut inside) = (r as usize, 0);
            while k > 0 {
                inside += tree[k];
                k &= k - 1;
            }
            cross[e as usize] -= 2 * inside;
        }
        for &(_, r, _) in same {
            let mut k = r as usize + 1;
            while k <= n {
                tree[k] += 1;
                k += k & k.wrapping_neg();
            }
        }
    }
    cross
}

// ---------------------------------------------------------------- play

enum TMove {
    Point(u32, Pt),
    All(Box<Layout>),
}

/// Where the points are, with the crossings that gives.
#[derive(Clone)]
struct Layout {
    pos: Vec<Pt>,
    /// Crossings per edge and in total, and the number of edges with any.
    cross: Vec<u32>,
    total: u64,
    crossed: usize,
}

/// Radius of the keyboard's ring where the view is close enough.
const RING: f32 = 0.38;

struct Tangle {
    /// The world's side in fixed-point steps.
    wf: i64,
    /// Whether the space has no borders.
    open: bool,
    ends: Vec<(u32, u32)>,
    /// Edges at each point, compressed: `inc[off[p]..off[p + 1]]`.
    off: Vec<u32>,
    inc: Vec<u32>,
    sol: Vec<Pt>,
    /// The points in order around the circle they start on.
    order: Vec<u32>,
    now: Layout,
    /// Between [`Rules::batch`]es: where each point moved was before, in the
    /// order of the moves. The crossings and `pg` are still those of then.
    late: Option<Vec<(u32, Pt)>>,
    /// Points by place.
    pg: Points,
    /// Edges by place, for the boards [`INDEX_FROM`] is about: made when a
    /// view first needs it, then kept up to date.
    edges: OnceCell<Edges>,
    /// That index while it is being made. A move starts it over.
    building: RefCell<Option<Building>>,
    /// The point being dragged, its preview position and the grab offset.
    drag: Option<(u32, Pt, Pt)>,
    /// The point the keys are at, and whether its ring is shown.
    chosen: u32,
    ring: bool,
    /// A point picked up with Enter: where it was, and where the keys have it.
    held: Option<(u32, Pt, Pt)>,
    /// The scale it is drawn at, for the grab radius.
    scale: f32,
    /// The least grab radius in units: [`OLD_GRAB`] while an old journal is replayed.
    grab: f64,
    /// Whether the journal has the mark of the larger grab area.
    marked: bool,
}

/// An edge index part made.
struct Building {
    edges: Edges,
    /// The first edge not yet in it.
    next: usize,
    /// The last row sorted.
    sorted: Option<(u32, i64)>,
}

/// `p` on the grid moved points land on.
fn snapped(p: Pt) -> Pt {
    let s = |v: i64| (v + SNAP / 2).div_euclid(SNAP) * SNAP;
    (s(p.0), s(p.1))
}

impl Tangle {
    fn new(ends: Vec<(u32, u32)>, sol: &[Pt], order: &[u32], open: bool) -> Tangle {
        let n = order.len();
        let mut off = vec![0u32; n + 1];
        for &(a, b) in &ends {
            off[a as usize + 1] += 1;
            off[b as usize + 1] += 1;
        }
        for i in 0..n {
            off[i + 1] += off[i];
        }
        let mut next = off.clone();
        let mut inc = vec![0u32; ends.len() * 2];
        for (e, &(a, b)) in ends.iter().enumerate() {
            for p in [a, b] {
                inc[next[p as usize] as usize] = e as u32;
                next[p as usize] += 1;
            }
        }
        let cross = interleaved(&ends, order);
        let total = cross.iter().map(|&k| k as u64).sum::<u64>() / 2;
        let crossed = cross.iter().filter(|&&k| k > 0).count();
        let pos = circle(order);
        let wf = world(n) * FP;
        let pg = Points::new(Tangle::bucket(n), &pos);
        let now = Layout { pos, cross, total, crossed };
        Tangle {
            wf,
            open,
            ends,
            off,
            inc,
            sol: stretch(sol),
            order: order.to_vec(),
            now,
            late: None,
            pg,
            edges: OnceCell::new(),
            building: RefCell::new(None),
            drag: None,
            chosen: 0,
            ring: false,
            held: None,
            scale: 32.0,
            grab: GRAB,
            marked: false,
        }
    }

    /// Side of the point buckets: about as many buckets as points.
    fn bucket(n: usize) -> i64 {
        world(n) * FP / (n as f64).sqrt() as i64
    }

    /// The least and most a coordinate of a moved point can be.
    fn limits(&self) -> (i64, i64) {
        let out = if self.open { OUT * self.wf } else { 0 };
        (-out, self.wf + out)
    }

    fn edges_at(&self, p: u32) -> &[u32] {
        &self.inc[self.off[p as usize] as usize..self.off[p as usize + 1] as usize]
    }

    fn end_pts(&self, e: u32) -> (Pt, Pt) {
        let (a, b) = self.ends[e as usize];
        (self.now.pos[a as usize], self.now.pos[b as usize])
    }

    /// The edge index, after at most `most` more edges have been put into it
    /// or sorted: `None` while it is not yet whole.
    fn index(&self, most: usize) -> Option<&Edges> {
        if self.edges.get().is_none() {
            let mut building = self.building.borrow_mut();
            let b = building.get_or_insert_with(|| Building {
                edges: Edges { b: SHORT * self.pg.b, origin: self.wf / 2, groups: BTreeMap::new() },
                next: 0,
                sorted: None,
            });
            let end = self.ends.len().min(b.next.saturating_add(most));
            let mut left = most - (end - b.next);
            crate::work::tick(end - b.next);
            for e in b.next..end {
                let (a, c) = self.end_pts(e as u32);
                b.edges.put(e as u32, a, c);
            }
            b.next = end;
            if end < self.ends.len() {
                return None;
            }
            let from = b.sorted.map_or(Bound::Unbounded, Bound::Excluded);
            for (&group, row) in b.edges.groups.range_mut((from, Bound::Unbounded)) {
                if left == 0 {
                    return None;
                }
                crate::work::tick(row.len());
                row.sort_unstable();
                left = left.saturating_sub(row.len());
                b.sorted = Some(group);
            }
            let whole = building.take()?.edges;
            return Some(self.edges.get_or_init(|| whole));
        }
        self.edges.get()
    }

    /// Take the edges at point `i` out of the index, or put them back.
    fn index_point(&mut self, i: u32, add: bool) {
        let Some(edges) = self.edges.get_mut() else {
            *self.building.get_mut() = None;
            return;
        };
        for &e in &self.inc[self.off[i as usize] as usize..self.off[i as usize + 1] as usize] {
            let (a, b) = self.ends[e as usize];
            let (a, b) = (self.now.pos[a as usize], self.now.pos[b as usize]);
            if add { edges.add(e, a, b) } else { edges.remove(e, a, b) }
        }
    }

    /// The edges to look at for those crossing the rectangle, in order: all of
    /// them, or for a small one of a large board those the index names.
    fn candidates(&self, lo: Pt, hi: Pt) -> Option<Vec<u32>> {
        let small = (hi.0 - lo.0).max(hi.1 - lo.1) < self.wf / 16;
        if self.ends.len() <= INDEX_FROM || !small {
            return None;
        }
        let mut ids = self.index(INDEX_PART)?.near(lo, hi, self.ends.len() / 16)?;
        ids.sort_unstable();
        Some(ids)
    }

    /// Add `up` and take away `down` crossings of edge `e`.
    fn bump(&mut self, e: u32, up: u32, down: u32) {
        let k = &mut self.now.cross[e as usize];
        let was = *k > 0;
        crate::work::tick(1);
        *k = *k + up - down;
        let is = *k > 0;
        self.now.crossed = self.now.crossed + is as usize - was as usize;
    }

    /// Put point `i` at `to`, testing its edges against every other edge
    /// before and after.
    fn shift(&mut self, i: u32, to: Pt) {
        let from = self.now.pos[i as usize];
        let mine: Vec<u32> = self.edges_at(i).to_vec();
        // The far end of each edge, and its crossings gained and lost.
        let far = |t: &Tangle, e: u32| {
            let (a, b) = t.ends[e as usize];
            if a == i { b } else { a }
        };
        let fars: Vec<(u32, Pt)> = mine.iter().map(|&e| far(self, e)).map(|o| (o, self.now.pos[o as usize])).collect();
        let mut change = vec![(0u32, 0u32); mine.len()];
        for f in 0..self.ends.len() {
            let (c, d) = self.ends[f];
            crate::work::tick(mine.len().max(1));
            if c == i || d == i {
                continue;
            }
            let (pc, pd) = (self.now.pos[c as usize], self.now.pos[d as usize]);
            let (side_from, side_to) = (orient(pc, pd, from), orient(pc, pd, to));
            let (mut up, mut down) = (0, 0);
            for (&(o, po), ch) in fars.iter().zip(&mut change) {
                let side = orient(pc, pd, po);
                let meets = |p: Pt, side_p: i32| {
                    if o == c || o == d {
                        // Sharing `o`: only when one runs along the other.
                        let q = if o == c { pd } else { pc };
                        along(po, p, q)
                    } else {
                        sides_meet(side_p, side, p, po, pc, pd)
                    }
                };
                let (old, new) = (meets(from, side_from) as u32, meets(to, side_to) as u32);
                up += new;
                down += old;
                ch.0 += new;
                ch.1 += old;
            }
            if up != down {
                self.bump(f as u32, up, down);
            }
        }
        for &(up, down) in &change {
            self.now.total = self.now.total + up as u64 - down as u64;
        }
        for (&e, &(up, down)) in mine.iter().zip(&change) {
            self.bump(e, up, down);
        }
        // Its own edges among each other.
        for up in [false, true] {
            if up {
                self.index_point(i, false);
                self.now.pos[i as usize] = to;
                self.index_point(i, true);
            }
            for (k, &e) in mine.iter().enumerate() {
                crate::work::tick(k);
                for &f in &mine[..k] {
                    if edges_cross(&self.now.pos, self.ends[e as usize], self.ends[f as usize]) {
                        self.bump(e, up as u32, !up as u32);
                        self.bump(f, up as u32, !up as u32);
                        self.now.total = if up { self.now.total + 1 } else { self.now.total - 1 };
                    }
                }
            }
        }
        self.pg.shift(i, from, to);
    }

    /// Bring the crossings and buckets up to date with the points moved in a
    /// batch: from the layout before it, the solution or the start, whichever
    /// has the fewest points elsewhere, those are moved one by one.
    fn settle(&mut self) {
        let Some(late) = self.late.as_mut().map(std::mem::take).filter(|late| !late.is_empty()) else { return };
        let mut old = self.now.pos.clone();
        for &(i, from) in late.iter().rev() {
            old[i as usize] = from;
        }
        let to = std::mem::take(&mut self.now.pos);
        let off = |base: &[Pt]| {
            crate::work::tick(base.len());
            base.iter().zip(&to).filter(|(a, b)| a != b).count()
        };
        let from_old = off(&old);
        let mut base = (old, None);
        // A few moves are cheaper than looking for another way.
        if from_old > 4 {
            let from_sol = off(&self.sol);
            if from_sol < from_old {
                base = (self.sol.clone(), Some(vec![0; self.ends.len()]));
            }
            let start = circle(&self.order);
            if off(&start) < from_old.min(from_sol) {
                base = (start, Some(interleaved(&self.ends, &self.order)));
            }
        }
        // Many points are indexed anew, when next needed.
        if base.1.is_some() || late.len() > 1000 {
            self.edges.take();
            *self.building.get_mut() = None;
        }
        self.now.pos = base.0;
        if let Some(cross) = base.1 {
            self.now.total = cross.iter().map(|&k| k as u64).sum::<u64>() / 2;
            self.now.crossed = cross.iter().filter(|&&k| k > 0).count();
            self.now.cross = cross;
            self.pg = Points::new(self.pg.b, &self.now.pos);
        }
        for (i, &p) in to.iter().enumerate() {
            if self.now.pos[i] != p {
                self.shift(i as u32, p);
            }
        }
    }

    /// The ends of two lines that cross, if any do.
    fn witness(&self) -> Option<[u32; 4]> {
        let e = self.ends[self.now.cross.iter().position(|&k| k > 0)?];
        let f = self.ends.iter().find(|&&f| f != e && edges_cross(&self.now.pos, e, f))?;
        Some([e.0, e.1, f.0, f.1])
    }

    /// The points not at their place in the solution, in an order in which a
    /// place is free when its point comes, as far as there is one; those of
    /// `last` at the end.
    fn astray(&self, last: &[u32]) -> Vec<u32> {
        let wrong = |i: u32| self.now.pos[i as usize] != self.sol[i as usize];
        let all = || (0..self.sol.len() as u32).filter(|&i| wrong(i));
        // Places of the solution are on the grid, points of the circle hardly ever.
        let at = |i: u32| self.now.pos[i as usize];
        let in_way: HashMap<Pt, u32> = all().filter(|&i| at(i) == snapped(at(i))).map(|i| (at(i), i)).collect();
        let mut seen = vec![false; self.sol.len()];
        for &i in last {
            seen[i as usize] = true;
        }
        let (mut out, mut chain) = (Vec::new(), Vec::new());
        for i in all() {
            let mut next = Some(i);
            while let Some(j) = next.filter(|&j| !std::mem::replace(&mut seen[j as usize], true)) {
                chain.push(j);
                next = in_way.get(&self.sol[j as usize]).copied();
            }
            out.extend(chain.drain(..).rev());
        }
        let mut last: Vec<u32> = last.iter().copied().filter(|&i| wrong(i)).collect();
        last.sort_unstable();
        last.dedup();
        out.extend(last);
        out
    }

    /// Where the dragged point goes with the pointer at (x, y).
    fn target(&self, i: u32, grab: Pt, x: f32, y: f32) -> Pt {
        let q = self.snap(x, y);
        let (lo, hi) = self.limits();
        let to = ((q.0 + grab.0).clamp(lo, hi), (q.1 + grab.1).clamp(lo, hi));
        let at = self.now.pos[i as usize];
        // Points of the circle are off the grid; not moved is not moved.
        if to == snapped(at) { at } else { to }
    }

    fn snap(&self, x: f32, y: f32) -> Pt {
        let (lo, hi) = self.limits();
        let s = |v: f32| ((v as f64 * FP as f64) as i64).clamp(lo, hi);
        snapped((s(x), s(y)))
    }

    fn point_at(&self, p: Pt) -> Option<u32> {
        self.pg.at(p).iter().copied().find(|&i| self.now.pos[i as usize] == p)
    }

    /// The nearest point within the grab radius of (x, y).
    fn nearest(&self, x: f32, y: f32) -> Option<u32> {
        let r = (self.grab.max(GRAB_PX / self.scale.max(1e-5) as f64) * FP as f64) as i64;
        let (px, py) = ((x as f64 * FP as f64) as i64, (y as f64 * FP as f64) as i64);
        let mut best: Option<(i128, u32)> = None;
        self.pg.rect(px - r, py - r, px + r, py + r, |ids| {
            for &i in ids {
                let q = self.now.pos[i as usize];
                let d = ((q.0 - px) as i128).pow(2) + ((q.1 - py) as i128).pow(2);
                if d <= (r as i128).pow(2) && best.is_none_or(|b| (d, i) < b) {
                    best = Some((d, i));
                }
            }
        });
        best.map(|b| b.1)
    }

    /// The point held by the keys, unless undo or Solve has since moved it.
    fn carried(&self) -> Option<(u32, Pt, Pt)> {
        self.held.filter(|&(i, from, _)| self.now.pos[i as usize] == from)
    }

    /// The nearest point to point `i` within 45 degrees of the direction `d`
    /// (a unit step along an axis). Looks at buckets close by first, and at all
    /// that way only when there is none close.
    fn toward(&self, i: u32, d: (i64, i64)) -> Option<u32> {
        let p = self.now.pos[i as usize];
        let (lo, hi) = self.limits();
        // Farther than any two points are apart.
        let all = 2 * (hi - lo);
        let mut r = 2 * self.pg.b;
        loop {
            let far = |at: i64, d: i64| (at + if d < 0 { -r } else { 0 }, at + if d > 0 { r } else { 0 });
            let wide = |at: i64| (at - r, at + r);
            let (x, y) = if d.0 != 0 { (far(p.0, d.0), wide(p.1)) } else { (wide(p.0), far(p.1, d.1)) };
            let mut best: Option<(i128, u32)> = None;
            self.pg.rect(x.0, y.0, x.1, y.1, |ids| {
                crate::work::tick(ids.len());
                for &j in ids {
                    let q = self.now.pos[j as usize];
                    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
                    let (along, across) = (dx * d.0 + dy * d.1, (dx * d.1 - dy * d.0).abs());
                    let far = (dx as i128).pow(2) + (dy as i128).pow(2);
                    if along > 0 && across <= along && best.is_none_or(|b| (far, j) < b) {
                        best = Some((far, j));
                    }
                }
            });
            // Only within `r` is every point of the cone in the rectangle.
            match best {
                Some((far, j)) if far <= (r as i128).pow(2) || r >= all => return Some(j),
                None if r >= all => return None,
                _ => r = if r < 16 * self.pg.b { 4 * r } else { all },
            }
        }
    }

    fn key(&mut self, code: u32) -> Act<TMove> {
        let arrow = match code {
            key::LEFT => Some((-1, 0)),
            key::RIGHT => Some((1, 0)),
            key::UP => Some((0, -1)),
            key::DOWN => Some((0, 1)),
            _ => None,
        };
        let held = self.carried();
        let letter = char::from_u32(code).map(|c| c.to_ascii_lowercase());
        // W, A, S and D only move a point that is held.
        let leap = match letter {
            Some('a') => Some((-1, 0)),
            Some('d') => Some((1, 0)),
            Some('w') => Some((0, -1)),
            Some('s') => Some((0, 1)),
            _ => None,
        }
        .filter(|_| held.is_some());
        let drop = letter == Some('x');
        if self.drag.is_some() || (arrow.is_none() && leap.is_none() && !drop && code != key::ENTER) {
            return Act::None;
        }
        if !self.ring {
            self.ring = true;
            return Act::Redraw;
        }
        let Some((i, from, at)) = held else {
            if code == key::ENTER {
                let p = self.now.pos[self.chosen as usize];
                self.held = Some((self.chosen, p, p));
                return Act::Redraw;
            }
            let Some(j) = arrow.and_then(|d| self.toward(self.chosen, d)) else { return Act::None };
            self.chosen = j;
            return Act::Redraw;
        };
        if drop {
            self.held = None;
            return Act::Redraw;
        }
        if code == key::ENTER {
            if at != from && self.point_at(at).is_some() {
                return Act::None;
            }
            self.held = None;
            return if at == from { Act::Redraw } else { Act::Move(TMove::Point(i, at)) };
        }
        let Some((d, steps)) = arrow.map(|d| (d, 1)).or(leap.map(|d| (d, 4))) else { return Act::None };
        let step = steps * snapped((self.pg.b / STEPS, 0)).0.max(SNAP);
        let (lo, hi) = self.limits();
        let on = |v: i64, d: i64| if d == 0 { v } else { (v + d * step).clamp(lo, hi) };
        let to = snapped((on(at.0, d.0), on(at.1, d.1)));
        let to = if to == snapped(from) { from } else { to };
        if to == at {
            return Act::None;
        }
        self.held = Some((i, from, to));
        Act::Redraw
    }
}

impl Tangle {
    /// Shade the view with the lines of `sample`, each standing for `weight`
    /// lines, and give back those to draw singly over it (crossed, others),
    /// whose share the shading leaves out.
    fn shade(
        &self,
        v: &View,
        t: &Theme,
        c: &mut Canvas,
        sample: &[u32],
        dragged: Option<u32>,
        weight: f64,
    ) -> (Vec<u32>, Vec<u32>) {
        let (mut red, mut ink) = (Vec::new(), Vec::new());
        // Pixels per unit. (The page's full detail views name a larger scale
        // than theirs, but are too small to hold [`MAX_LINES`].)
        let scale = v.scale.max(1e-6) as f64;
        // Squares are fixed on the board, so panning does not move them.
        let side = CELL / scale;
        // An open space has lines anywhere, a box only on the board.
        let (low, w) = if self.open { (f64::MIN, f64::MAX) } else { (0.0, (self.wf / FP) as f64) };
        let first = |v: f32| ((v as f64).max(low) / side).floor();
        let (x0, y0) = (first(v.x0), first(v.y0));
        let count = |to: f32, from: f64| (((to as f64).min(w) / side).ceil() - from).clamp(0.0, 1024.0) as usize;
        let (cols, rows) = (count(v.x1, x0), count(v.y1, y0));
        if cols == 0 || rows == 0 {
            return (red, ink);
        }
        let fp = side * FP as f64;
        let lo = ((x0 * fp) as i64, (y0 * fp) as i64);
        let hi = (((x0 + cols as f64) * fp) as i64, ((y0 + rows as f64) * fp) as i64);

        // Pixels of line in each square: crossed lines and others.
        let mut len = vec![[0f32; 2]; cols * rows];
        // And which quarters of it lines have been in, and (16, 32) whether
        // long ones and others.
        let mut quarters = vec![0u8; cols * rows];
        let mut add = |a: Pt, b: Pt, red: usize, by: f64| {
            let Some((t0, t1)) = clip(a, b, lo, hi) else { return 0.0 };
            let at = |t: f64| {
                let x = (a.0 as f64 + t * (b.0 - a.0) as f64) / fp - x0;
                let y = (a.1 as f64 + t * (b.1 - a.1) as f64) / fp - y0;
                (x, y)
            };
            let ((ax, ay), (bx, by_)) = (at(t0), at(t1));
            let squares = (bx - ax).hypot(by_ - ay);
            let steps = squares.ceil().max(1.0);
            let (dx, dy) = ((bx - ax) / steps, (by_ - ay) / steps);
            let each = (squares / steps * CELL * by) as f32;
            let (mut x, mut y) = (ax + dx / 2.0, ay + dy / 2.0);
            let long = if squares > LONG { 16 } else { 32 };
            for _ in 0..steps as usize {
                crate::work::tick(1);
                let k = (y as usize).min(rows - 1) * cols + (x as usize).min(cols - 1);
                len[k][red] += each;
                quarters[k] |= long | 1 << ((x.fract() >= 0.5) as u8 + 2 * (y.fract() >= 0.5) as u8);
                x += dx;
                y += dy;
            }
            squares * CELL
        };
        let mut left = TEXTURE_COVER * (cols * rows) as f64 * CELL * CELL;
        for &e in sample {
            let (a, b) = self.end_pts(e);
            let crossed = self.now.cross[e as usize] > 0;
            let drawn = left > 0.0 && red.len() + ink.len() < TEXTURE;
            let added = add(a, b, crossed as usize, if drawn { weight - 1.0 } else { weight });
            if drawn {
                left -= added;
                if crossed { red.push(e) } else { ink.push(e) }
            }
        }

        // Lines at random places leave exp(-length / area) of a square bare
        // (a hairline is a pixel wide). Crossed lines lie over the others.
        // 64 shades of each, and runs of a shade in one rectangle.
        let area = (CELL * CELL) as f32;
        let shade = |l: f32, part: f32| ((1.0 - (-l / part / area).exp()) * 64.0).round() as u32;
        let channel = |colour: u32, shift: u32| ((colour >> shift) & 255) as f32;
        let blend = |from: u32, to: u32, by: f32| {
            [16, 8, 0].iter().fold(0, |out, &k| {
                let v = channel(from, k) * (1.0 - by) + channel(to, k) * by;
                out | ((v.round() as u32) << k)
            })
        };
        // Crossed lines cover their part, the others that part of the rest.
        let mix = |(red, ink): (u32, u32)| {
            let r = red as f32 / 64.0;
            let i = ink as f32 / 64.0 * (1.0 - r);
            [16, 8, 0].iter().fold(0, |out, &k| {
                let v = channel(t.cell, k) * (1.0 - r - i) + channel(t.err, k) * r + channel(t.ink, k) * i;
                out | ((v.round() as u32) << k)
            })
        };
        // The squares at the rim of where the lines are, drawn in quarters of
        // a side where the points there show where the rim runs.
        let filled = Filled::new(&len, cols);
        let rim = self.rim(&len, &filled, dragged, (x0 * fp, y0 * fp), fp);
        // A line by itself would be a staircase of squares: where lines are
        // few, the squares of long lines alone are left out here and the lines
        // drawn as they run.
        let mut lone: Vec<bool> = quarters.iter().enumerate().map(|(k, &q)| q & 48 == 16 && filled.lone(k)).collect();
        // A few squares alone are no stair, and not worth going through the lines.
        if lone.iter().filter(|&&l| l).count() < LONE_LEAST {
            lone.fill(false);
        }
        let side = side as f32;
        // Sizes as differences of edges, so that neighbours meet.
        let edge = |from: f64, k: usize, of: f32| (from + k as f64) as f32 * of;
        let mut fine: Vec<(usize, [f32; 16])> = Vec::new();
        let mut rim = rim.into_iter().peekable();
        for (y, row) in len.chunks(cols).enumerate() {
            let shades: Vec<(u32, u32)> = row
                .iter()
                .enumerate()
                .map(|(x, l)| {
                    let k = y * cols + x;
                    let cut = rim.next_if(|r| r.0 == k);
                    if lone[k] {
                        return (0, 0);
                    }
                    let Some((_, inside)) = cut else {
                        return (shade(l[1], 1.0), shade(l[0], 1.0));
                    };
                    // A quarter with lines in it cannot be all well outside (a sliver
                    // at a corner of one can).
                    let outside = |q: usize| {
                        let at = 8 * (q / 2) + 2 * (q % 2);
                        [at, at + 1, at + 4, at + 5].iter().all(|&s| inside[s] < -1.0)
                    };
                    // Half a pixel to each side of the rim.
                    let cover = inside.map(|d| (d + 0.5).clamp(0.0, 1.0));
                    let part = cover.iter().sum::<f32>() / 16.0;
                    if (0..4).any(|q| quarters[k] & (1 << q) != 0 && outside(q)) || part >= 1.0 {
                        return (shade(l[1], 1.0), shade(l[0], 1.0));
                    }
                    fine.push((k, cover));
                    (0, 0)
                })
                .collect();
            let mut x = 0;
            for run in shades.chunk_by(|a, b| a == b) {
                if run[0] != (0, 0) {
                    let (px, py) = (edge(x0, x, side), edge(y0, y, side));
                    c.rect(px, py, edge(x0, x + run.len(), side) - px, edge(y0, y + 1, side) - py, mix(run[0]));
                }
                x += run.len();
            }
        }
        for (k, cover) in fine {
            // The lines of the square are all in its covered part.
            let part = (cover.iter().sum::<f32>() / 16.0).max(0.25);
            let full = mix((shade(len[k][1], part), shade(len[k][0], part)));
            let small = side / 4.0;
            let (sx, sy) = (4.0 * (x0 + (k % cols) as f64), 4.0 * (y0 + (k / cols) as f64));
            for (j, row) in cover.chunks(4).enumerate() {
                let steps = row.iter().map(|&v| (v * 8.0).round() as u32).collect::<Vec<_>>();
                let mut x = 0;
                for run in steps.chunk_by(|a, b| a == b) {
                    if run[0] != 0 {
                        let (px, py) = (edge(sx, x, small), edge(sy, j, small));
                        let (w, h) = (edge(sx, x + run.len(), small) - px, edge(sy, j + 1, small) - py);
                        c.rect(px, py, w, h, blend(t.cell, full, run[0] as f32 / 8.0));
                    }
                    x += run.len();
                }
            }
        }
        // The stretches of the sampled lines through those squares, those not
        // drawn singly anyway. Most lines pass no such square.
        if lone.iter().any(|&l| l) {
            let lones: Vec<[f32; 2]> = lone.iter().map(|&l| [l as u8 as f32, 0.0]).collect();
            let lones = Filled::new(&lones, cols);
            let mut singly: Vec<u32> = red.iter().chain(&ink).copied().collect();
            singly.sort_unstable();
            for crossed in [false, true] {
                let colour = if crossed { t.err } else { t.ink };
                for &e in sample {
                    if (self.now.cross[e as usize] > 0) != crossed || singly.binary_search(&e).is_ok() {
                        continue;
                    }
                    let (a, b) = self.end_pts(e);
                    let Some((t0, t1)) = clip(a, b, lo, hi) else { continue };
                    let at = |t: f64| {
                        let x = (a.0 as f64 + t * (b.0 - a.0) as f64) / fp - x0;
                        let y = (a.1 as f64 + t * (b.1 - a.1) as f64) / fp - y0;
                        (x, y)
                    };
                    let ((ax, ay), (bx, by_)) = (at(t0), at(t1));
                    if (bx - ax).hypot(by_ - ay) <= LONG {
                        continue;
                    }
                    let square = |x: f64, y: f64| (y as usize).min(rows - 1) * cols + (x as usize).min(cols - 1);
                    let steps = (bx - ax).hypot(by_ - ay).ceil().max(1.0) as usize;
                    let along = |s: usize| {
                        let part = s as f64 / steps as f64;
                        (ax + (bx - ax) * part, ay + (by_ - ay) * part)
                    };
                    // Whether the box of the stretch of steps holding `s` has
                    // one of them: most have none and are passed over.
                    let mut near = false;
                    let mut run = None;
                    for s in 0..=steps {
                        if s % 16 == 0 {
                            let ((px, py), (qx, qy)) = (along(s), along((s + 16).min(steps)));
                            near = lones.any_between(square(px.min(qx), py.min(qy)), square(px.max(qx), py.max(qy)));
                        }
                        let is = near && s < steps && {
                            crate::work::tick(1);
                            let part = (s as f64 + 0.5) / steps as f64;
                            lone[square(ax + (bx - ax) * part, ay + (by_ - ay) * part)]
                        };
                        match (run, is) {
                            (None, true) => run = Some(s),
                            (Some(from), false) => {
                                let end = |s: usize| {
                                    let part = s as f64 / steps as f64;
                                    let x = (x0 + ax + (bx - ax) * part) as f32 * side;
                                    (x, (y0 + ay + (by_ - ay) * part) as f32 * side)
                                };
                                let ((x1, y1), (x2, y2)) = (end(from), end(s));
                                c.line(x1, y1, x2, y2, 0.0, colour);
                                run = None;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        (red, ink)
    }

    /// For the squares of `len` at the edge of the filled ones: how far each of the
    /// 4 by 4 parts is inside the rim there, in pixels, the rim taken as the line through the
    /// points of the square and those around it. `at` is the first square's
    /// corner and `fp` a square's side, both in fixed-point steps.
    fn rim(
        &self,
        len: &[[f32; 2]],
        filled: &Filled,
        dragged: Option<u32>,
        at: (f64, f64),
        fp: f64,
    ) -> Vec<(usize, [f32; 16])> {
        let (cols, rows) = (filled.cols, filled.rows);
        let empty = |k: usize| len[k][0] + len[k][1] == 0.0;
        let around = move |k: usize, r: usize| {
            let (x, y) = (k % cols, k / cols);
            (y.saturating_sub(r)..(y + r + 1).min(rows))
                .flat_map(move |j| (x.saturating_sub(r)..(x + r + 1).min(cols)).map(move |i| j * cols + i))
        };
        // The outermost filled square of each row and column, and those around
        // them that touch an empty one. Further in, those a few squares
        // from a block of 9 by 9 empty ones, as in a bay of the rim: the
        // narrow gaps between lines are not a rim, and there are far too many
        // of them.
        let mut outer = Vec::new();
        for y in 0..rows {
            let row = y * cols..(y + 1) * cols;
            outer.extend(row.clone().find(|&k| !empty(k)));
            outer.extend(row.rev().find(|&k| !empty(k)));
        }
        for x in 0..cols {
            let column = (x..len.len()).step_by(cols);
            outer.extend(column.clone().find(|&k| !empty(k)));
            outer.extend(column.rev().find(|&k| !empty(k)));
        }
        let mut rim: Vec<usize> =
            outer.into_iter().flat_map(|k| around(k, 1)).filter(|&k| !empty(k) && around(k, 1).any(empty)).collect();
        // Empty blocks of 9 by 9, looked for at every third square each way.
        let across = cols.div_ceil(3);
        let open: Vec<[f32; 2]> = (0..across * rows.div_ceil(3))
            .map(|c| {
                let (x, y) = ((c % across * 3 + 1).min(cols - 1), (c / across * 3 + 1).min(rows - 1));
                [(filled.around(y * cols + x, 4).0 == 0) as u8 as f32, 0.0]
            })
            .collect();
        let open = Filled::new(&open, across);
        let bay: Vec<bool> = (0..across * rows.div_ceil(3)).map(|c| open.around(c, 2).0 > 0).collect();
        for y in 0..rows {
            let near = &bay[y / 3 * across..][..across];
            for x in (0..cols).filter(|&x| near[x / 3]) {
                let k = y * cols + x;
                if !empty(k) && {
                    let (some, all) = filled.around(k, 1);
                    (some as usize) < all
                } {
                    rim.push(k);
                }
            }
        }
        rim.sort_unstable();
        rim.dedup();
        if rim.is_empty() {
            return Vec::new();
        }
        // Of the points of each square near one of those: how many, and the
        // sums of x, y, xx, yy and xy in squares.
        let mut slot = vec![u32::MAX; len.len()];
        let mut sums: Vec<[f64; 6]> = Vec::new();
        for &k in &rim {
            for j in around(k, 1) {
                if slot[j] == u32::MAX {
                    slot[j] = sums.len() as u32;
                    sums.push([0.0; 6]);
                }
            }
        }
        // Only the points there are looked up, not all those in view: a run of
        // such squares in a row at a time.
        let mut from = 0;
        while from < len.len() {
            if slot[from] == u32::MAX {
                from += 1;
                continue;
            }
            let (x, y) = (from % cols, from / cols);
            let run = slot[from..(y + 1) * cols].iter().take_while(|&&s| s != u32::MAX).count();
            let place = |v: usize, from: f64| (from + v as f64 * fp) as i64;
            let (x0, y0, x1, y1) = (place(x, at.0), place(y, at.1), place(x + run, at.0), place(y + 1, at.1));
            let ((cy0, cx0), (cy1, cx1)) = (self.pg.key((x0, y0)), self.pg.key((x1, y1)));
            for cy in cy0..=cy1 {
                for (_, ids) in self.pg.cells.range((cy, cx0)..=(cy, cx1)) {
                    for &i in ids {
                        crate::work::tick(1);
                        let p = self.now.pos[i as usize];
                        if Some(i) == dragged || p.0 < x0 || p.0 >= x1 || p.1 < y0 || p.1 >= y1 {
                            continue;
                        }
                        let (px, py) = ((p.0 as f64 - at.0) / fp, (p.1 as f64 - at.1) / fp);
                        let k = y * cols + (px as usize).clamp(x, x + run - 1);
                        for (s, v) in sums[slot[k] as usize].iter_mut().zip([1.0, px, py, px * px, py * py, px * py]) {
                            *s += v;
                        }
                    }
                }
            }
            from += run;
        }
        let cover = |k: usize| {
            let mut s = [0.0; 6];
            for j in around(k, 1) {
                for (s, v) in s.iter_mut().zip(sums[slot[j] as usize]) {
                    *s += v;
                }
            }
            if s[0] < 4.0 {
                return None;
            }
            let (mx, my) = (s[1] / s[0], s[2] / s[0]);
            let (xx, yy, xy) = (s[3] / s[0] - mx * mx, s[4] / s[0] - my * my, s[5] / s[0] - mx * my);
            // Outwards: towards the empty squares.
            let (mut ox, mut oy) = (0.0, 0.0);
            for j in around(k, 2).filter(|&j| empty(j)) {
                ox += (j % cols) as f64 - (k % cols) as f64;
                oy += (j / cols) as f64 - (k / cols) as f64;
            }
            // Across the points where they lie along a line.
            let mid = (xx + yy) / 2.0;
            let dev = ((xx - yy) / 2.0).hypot(xy);
            let (mut nx, mut ny) = (ox, oy);
            if mid - dev < 0.15 * (mid + dev) {
                let angle = (2.0 * xy).atan2(xx - yy) / 2.0;
                (nx, ny) = (-angle.sin(), angle.cos());
                if nx * ox + ny * oy < 0.0 {
                    (nx, ny) = (-nx, -ny);
                }
            }
            let norm = nx.hypot(ny);
            if norm == 0.0 {
                return None;
            }
            let (nx, ny) = (nx / norm, ny / norm);
            // The mean, out to the edge of points spread evenly.
            let var = (nx * nx * xx + ny * ny * yy + 2.0 * nx * ny * xy).max(0.0);
            let d = nx * mx + ny * my + (3.0 * var).sqrt();
            let (x, y) = ((k % cols) as f64, (k / cols) as f64);
            Some(std::array::from_fn(|q| {
                let (cx, cy) = (x + ((q % 4) as f64 + 0.5) / 4.0, y + ((q / 4) as f64 + 0.5) / 4.0);
                ((d - nx * cx - ny * cy) * CELL) as f32
            }))
        };
        rim.iter().filter_map(|&k| Some((k, cover(k)?))).collect()
    }
}

impl Rules for Tangle {
    type Move = TMove;

    /// The point, by its number from 1, and which way it went. What that did
    /// to the crossings is not known before the move is made.
    fn label(&self, mv: &TMove) -> Option<String> {
        let TMove::Point(i, to) = *mv else { return None };
        let from = *self.now.pos.get(i as usize)?;
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        // Within about 27 degrees of an axis is along it.
        let across = if 2 * dx.abs() < dy.abs() {
            ""
        } else if dx < 0 {
            "left"
        } else {
            "right"
        };
        let along = if 2 * dy.abs() < dx.abs() {
            ""
        } else if dy < 0 {
            "up"
        } else {
            "down"
        };
        // No move leaves a point where it was.
        let way = match (along, across) {
            ("", one) | (one, "") => one.into(),
            (a, b) => format!("{a}-{b}"),
        };
        Some(format!("point {} {way}", i + 1))
    }

    /// Its red is for the crossings there are to undo: the board begins full of them.
    fn is_mistake(&self, _: [f32; 4]) -> bool {
        false
    }

    fn size(&self) -> (f32, f32) {
        let w = (self.wf / FP) as f32;
        (w, w)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        if !self.ring {
            return None;
        }
        let at = self.carried().map_or(self.now.pos[self.chosen as usize], |h| h.2);
        let (x, y) = ((at.0 as f64 / FP as f64) as f32, (at.1 as f64 / FP as f64) as f32);
        Some([x - RING, y - RING, x + RING, y + RING])
    }

    /// In an open space: the square and every point outside it, with a unit
    /// around each.
    fn extent(&self) -> Option<[f32; 4]> {
        if !self.open {
            return None;
        }
        let (mut lo, mut hi) = ((0, 0), (self.wf, self.wf));
        for p in &self.now.pos {
            lo = (lo.0.min(p.0 - FP), lo.1.min(p.1 - FP));
            hi = (hi.0.max(p.0 + FP), hi.1.max(p.1 + FP));
        }
        let u = |v: i64| (v as f64 / FP as f64) as f32;
        Some([u(lo.0), u(lo.1), u(hi.0), u(hi.1)])
    }

    fn input(&mut self, input: &Input) -> Act<TMove> {
        match *input {
            Input::Key(NEW_DRAGS) => {
                self.grab = GRAB;
                Act::None.or_redraw(!std::mem::replace(&mut self.marked, true))
            }
            Input::Key(OLD_DRAGS) => {
                self.grab = OLD_GRAB;
                Act::None
            }
            Input::Down { x, y, button } if button != Button::Middle => {
                // The pointer takes over: the ring goes, and what the keys held.
                let hidden = std::mem::replace(&mut self.ring, false);
                self.held = None;
                let Some(i) = self.nearest(x, y) else { return Act::None.or_redraw(hidden) };
                self.chosen = i;
                let p = self.now.pos[i as usize];
                let home = snapped(p);
                let grab = self.snap(x, y);
                self.drag = Some((i, p, (home.0 - grab.0, home.1 - grab.1)));
                Act::Redraw
            }
            Input::Drag { x, y, .. } => {
                let Some((i, at, d)) = self.drag else { return Act::None };
                let to = self.target(i, d, x, y);
                if to == at {
                    return Act::None;
                }
                self.drag = Some((i, to, d));
                Act::Redraw
            }
            Input::Up { x, y, .. } => {
                let Some((i, _, d)) = self.drag.take() else { return Act::None };
                let to = self.target(i, d, x, y);
                if to == self.now.pos[i as usize] || self.point_at(to).is_some() {
                    return Act::Redraw;
                }
                Act::Move(TMove::Point(i, to))
            }
            Input::Key(code) => self.key(code),
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: TMove) -> TMove {
        match mv {
            TMove::Point(i, to) => {
                let from = self.now.pos[i as usize];
                if let Some(late) = &mut self.late {
                    late.push((i, from));
                    self.now.pos[i as usize] = to;
                } else if from != to {
                    self.shift(i, to);
                }
                TMove::Point(i, from)
            }
            TMove::All(mut new) => {
                // The layout given back goes with its crossings.
                self.settle();
                std::mem::swap(&mut self.now, &mut new);
                self.pg = Points::new(self.pg.b, &self.now.pos);
                self.edges.take();
                *self.building.get_mut() = None;
                TMove::All(new)
            }
        }
    }

    fn solved(&self) -> bool {
        self.now.total == 0
    }

    fn solve_move(&self) -> TMove {
        // `decode` has checked that the solution has no crossings.
        let cross = vec![0; self.ends.len()];
        TMove::All(Box::new(Layout { pos: self.sol.clone(), cross, total: 0, crossed: 0 }))
    }

    /// Each point that is not at its place in the solution, up to the first
    /// layout without crossings. Two lines that cross now are left for last:
    /// until one of their ends moves, nothing has to be looked at. `None`
    /// where undoing one entry would take too long to count, see [`MAX_RECOUNT`].
    fn solve_steps(&self) -> Option<Vec<TMove>> {
        let last = self.witness()?;
        let mut steps = self.astray(&last);
        if steps.len().div_ceil(SOLVE_ENTRIES) * self.ends.len() > MAX_RECOUNT {
            return None;
        }
        let sure = steps.len() - steps.iter().rev().take_while(|i| last.contains(i)).count();
        let mut pos = self.sol.clone();
        for &i in &steps[sure..] {
            pos[i as usize] = self.now.pos[i as usize];
        }
        for k in sure..steps.len() {
            let i = steps[k] as usize;
            pos[i] = self.sol[i];
            // All other lines are those of the solution.
            let moving = steps[k + 1..].iter().flat_map(|&i| self.edges_at(i));
            let crossed = |&e: &u32| {
                let e = self.ends[e as usize];
                crate::work::tick(self.ends.len());
                self.ends.iter().any(|&f| f != e && edges_cross(&pos, e, f))
            };
            if !moving.into_iter().any(crossed) {
                steps.truncate(k + 1);
                break;
            }
        }
        Some(steps.into_iter().map(|i| TMove::Point(i, self.sol[i as usize])).collect())
    }

    fn batch(&mut self, on: bool) {
        self.settle();
        self.late = on.then(Vec::new);
    }

    fn status(&self) -> String {
        match self.now.total {
            0 => "No crossings: untangled.".into(),
            1 => "1 crossing.".into(),
            k => format!("{k} crossings."),
        }
    }

    fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let s = v.scale.max(1e-6);
        // Sizes are chosen in the pixels seen, which full detail paints
        // smaller than `s`.
        let p = if c.shown > 0.0 { c.shown } else { s };
        let room = roominess(p);
        let dot = point_radius(p);
        let f = FP as f64;
        let w = (self.wf / FP) as f32;
        if self.open {
            c.rect(v.x0, v.y0, v.x1 - v.x0, v.y1 - v.y0, t.cell);
        } else {
            c.rect(0.0, 0.0, w, w, t.cell);
        }
        let pad = 0.12f32.max(7.0 / s).max(if room > 0.0 { DOT / p } else { 0.0 });
        let to_fp = |v: f32| (v as f64 * f) as i64;
        let (vx0, vy0, vx1, vy1) = (to_fp(v.x0 - pad), to_fp(v.y0 - pad), to_fp(v.x1 + pad), to_fp(v.y1 + pad));
        let in_view = |p: Pt| p.0 >= vx0 && p.0 <= vx1 && p.1 >= vy0 && p.1 <= vy1;
        let unit = |p: Pt| ((p.0 as f64 / f) as f32, (p.1 as f64 / f) as f32);
        // The point off its place: the pointer's, or the one the keys hold.
        let moving = self.drag.map(|d| (d.0, d.1)).or_else(|| self.carried().map(|h| (h.0, h.2)));
        let dragged = moving.map(|d| d.0);

        let mut pts: Vec<u32> = Vec::new();
        self.pg.rect(vx0, vy0, vx1, vy1, |ids| {
            let ids = ids.iter().copied();
            pts.extend(ids.filter(|&i| Some(i) != dragged && in_view(self.now.pos[i as usize])));
        });

        // Lines: all those of the points in view when these are few, then
        // the others passing through, or a sample of them.
        let (mut red, mut ink) = (Vec::new(), Vec::new());
        let close = pts.len() <= ALL_LINES;
        if close {
            for &i in &pts {
                for &e in self.edges_at(i) {
                    crate::work::tick(1);
                    let (a, b) = self.ends[e as usize];
                    let o = if a == i { b } else { a };
                    if Some(o) != dragged && (i < o || !in_view(self.now.pos[o as usize])) {
                        if self.now.cross[e as usize] > 0 { red.push(e) } else { ink.push(e) }
                    }
                }
            }
        }
        let mut others: Vec<u32> = Vec::new();
        // Edges gone through, counting from the first: those the index leaves
        // out do not cross the view, so they count as looked at.
        let mut scanned = self.ends.len();
        let mut look = |e: u32| {
            crate::work::tick(1);
            let (a, b) = self.ends[e as usize];
            if Some(a) == dragged || Some(b) == dragged {
                return true;
            }
            let (pa, pb) = (self.now.pos[a as usize], self.now.pos[b as usize]);
            if close && (in_view(pa) || in_view(pb)) {
                return true;
            }
            if clip(pa, pb, (vx0, vy0), (vx1, vy1)).is_some() {
                others.push(e);
                if others.len() == SAMPLE {
                    scanned = e as usize + 1;
                    return false;
                }
            }
            true
        };
        match self.candidates((vx0, vy0), (vx1, vy1)) {
            Some(ids) => ids.into_iter().all(&mut look),
            None => (0..self.ends.len() as u32).all(&mut look),
        };
        if scanned < self.ends.len() || others.len() > MAX_LINES {
            let weight = self.ends.len() as f64 / scanned as f64;
            let (textured_red, textured_ink) = self.shade(v, t, c, &others, dragged, weight);
            red.extend(textured_red);
            ink.extend(textured_ink);
        } else {
            for &e in &others {
                if self.now.cross[e as usize] > 0 { red.push(e) } else { ink.push(e) }
            }
        }
        // Nothing is wider than a pixel of the screen (0) where points are
        // close or lines many.
        let lines = (red.len() + ink.len()) as f32;
        let few = ((MANY_LINES - lines) / (MANY_LINES - FEW_LINES)).clamp(0.0, 1.0);
        let width = WIDE * room * few / p;
        for (ids, colour) in [(ink, t.ink), (red, t.err)] {
            for e in ids {
                let (a, b) = self.end_pts(e);
                let ((x1, y1), (x2, y2)) = (unit(a), unit(b));
                c.line(x1, y1, x2, y2, width, colour);
            }
        }

        // A point leaves room for its nearest neighbour. Small ones, and all
        // when there are many, are squares of three pixels, one per such place.
        let sized = pts.len() <= MAX_SIZED;
        let radius = |i: u32| {
            let p0 = self.now.pos[i as usize];
            // Closer in than the large size covers, a point grows with the board.
            let want = (dot / p).max(0.12);
            let most = want as f64 * f;
            let reach = (most / 0.4) as i64;
            let mut near = reach as f64;
            self.pg.rect(p0.0 - reach, p0.1 - reach, p0.0 + reach, p0.1 + reach, |ids| {
                for &j in ids.iter().filter(|&&j| j != i && Some(j) != dragged) {
                    let q = self.now.pos[j as usize];
                    let (dx, dy) = ((p0.0 - q.0) as f64, (p0.1 - q.1) as f64);
                    near = near.min((dx * dx + dy * dy).sqrt());
                }
            });
            ((0.4 * near / f) as f32).max(0.12)
        };
        let px = 3.0 / s;
        let (cols, rows) =
            (((v.x1 - v.x0 + 2.0 * pad) / px) as usize + 2, ((v.y1 - v.y0 + 2.0 * pad) / px) as usize + 2);
        let mut taken = vec![false; if cols.saturating_mul(rows) <= 1 << 22 { cols * rows } else { 0 }];
        for i in pts {
            let r = if sized { radius(i) } else { 0.0 };
            let (x, y) = unit(self.now.pos[i as usize]);
            if r > 0.7 * px {
                c.disc(x, y, r, t.accent);
                continue;
            }
            let k = ((y - v.y0 + pad) / px) as usize * cols + ((x - v.x0 + pad) / px) as usize;
            if !taken.get_mut(k).is_some_and(|k| std::mem::replace(k, true)) {
                c.rect(x - px / 2.0, y - px / 2.0, px, px, t.accent);
            }
        }

        if let Some((i, at)) = moving {
            let (x, y) = unit(at);
            for &e in self.edges_at(i) {
                let (a, b) = self.ends[e as usize];
                let other = if a == i { b } else { a };
                let (ox, oy) = unit(self.now.pos[other as usize]);
                c.line(x, y, ox, oy, WIDE / p, t.accent);
            }
            // Larger than the points around it.
            c.disc(x, y, (7.0 / s).clamp(0.12, 0.3).max(4.0 / s).max((dot / p).max(0.12) + 2.0 / p), t.good);
        }

        if self.ring {
            let at = self.carried().map_or(self.now.pos[self.chosen as usize], |h| h.2);
            if in_view(at) {
                let (x, y) = unit(at);
                let r = (12.0 / p).max(RING);
                let corner = |k: usize| {
                    let (sin, cos) = sin_cos(k as f64 / 24.0 * std::f64::consts::TAU);
                    (x + r * cos as f32, y + r * sin as f32)
                };
                for k in 0..24 {
                    let ((x1, y1), (x2, y2)) = (corner(k), corner(k + 1));
                    c.line(x1, y1, x2, y2, 2.5 / p, t.accent);
                }
            }
        }
    }
}

/// The part of segment ab inside the rectangle from `lo` to `hi`, as the
/// fractions of the way from a to b where it begins and ends.
fn clip(a: Pt, b: Pt, lo: Pt, hi: Pt) -> Option<(f64, f64)> {
    if a.0.max(b.0) < lo.0 || a.0.min(b.0) > hi.0 || a.1.max(b.1) < lo.1 || a.1.min(b.1) > hi.1 {
        return None;
    }
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q, l, h) in [(a.0, b.0, lo.0, hi.0), (a.1, b.1, lo.1, hi.1)] {
        if p != q {
            let d = (q - p) as f64;
            let (u, v) = ((l - p) as f64 / d, (h - p) as f64 / d);
            t0 = t0.max(u.min(v));
            t1 = t1.min(u.max(v));
        }
    }
    (t1 > t0).then_some((t0, t1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::{Play, Saved};
    use crate::{Button, Input};

    fn make(n: usize, seed: &str) -> Parts {
        let desc = crate::generate("untangle", &format!("n={n}"), seed).unwrap();
        decode(&desc).unwrap()
    }

    #[test]
    fn a_new_game_grabs_farther_and_an_old_journal_as_it_did() {
        let desc = crate::generate("untangle", "n=10", "grab").unwrap();
        let start = circle(&decode(&desc).unwrap().2);
        let mid = world(10) as f32 / 2.0;
        // 0.9 units outward from a point of the circle: no other point is near.
        let (px, py) = (start[0].0 as f32 / FP as f32, start[0].1 as f32 / FP as f32);
        let out = 0.9 / (px - mid).hypot(py - mid);
        let (x, y) = (px + (px - mid) * out, py + (py - mid) * out);
        let button = Button::Left;
        let pull = |play: &mut Play| {
            let before = play.game().epoch();
            play.input(&Input::Down { x, y, button });
            play.input(&Input::Drag { x: mid, y: mid, button });
            play.input(&Input::Up { x: mid, y: mid, button });
            play.game().epoch() - before
        };
        let resume = |save: &[u8]| Saved::parse(save).unwrap().resume(&desc).unwrap();

        let mut new = Play::new("untangle", "n=10", "grab", &desc).unwrap();
        assert_eq!(pull(&mut new), 1);
        let again = resume(&new.save());
        assert_eq!((again.save(), again.game().status()), (new.save(), new.game().status()));

        let mut old = Play::new("untangle", "n=10", "grab", &desc).unwrap();
        old.as_before_release_drags();
        assert_eq!(pull(&mut old), 0);
        let mut back = resume(&old.save());
        assert_eq!((back.game().epoch(), back.save()), (0, old.save()));
        // Played on, the next press takes the mark and the larger area.
        assert_eq!(pull(&mut back), 1);
        let again = resume(&back.save());
        assert_eq!((again.save(), again.game().status()), (back.save(), back.game().status()));
    }

    #[test]
    fn a_move_is_named_by_its_point_and_way() {
        let desc = crate::generate("untangle", "n=10", "label").unwrap();
        let mut game = crate::load("untangle", &desc).unwrap();
        assert_eq!(game.node_label(0), "Start");
        let start = circle(&decode(&desc).unwrap().2);
        let world = game.size().0;
        let step = 1.0 / FP as f32;
        // Drag point 3 to a place beside where it is.
        for (dx, dy, way) in [(0.0, -1.0, "up"), (1.0, 1.0, "down-right"), (-1.0, 0.1, "left")] {
            let (x, y) = (start[2].0 as f32 * step, start[2].1 as f32 * step);
            let (x2, y2) = ((x + dx).clamp(0.0, world), (y + dy).clamp(0.0, world));
            let button = Button::Left;
            game.input(&Input::Down { x, y, button });
            game.input(&Input::Drag { x: x2, y: y2, button });
            game.input(&Input::Up { x: x2, y: y2, button });
            let head = game.history().iter().find(|r| r.flags & crate::history::Row::HEAD != 0).unwrap().node;
            assert_eq!(game.node_label(head), format!("point 3 {way}"));
            assert!(game.undo());
        }
    }

    /// Independent count per edge: every pair of edges, closed segments in
    /// i128, endpoints shared by index excused, plus every point lying on an
    /// edge it is not an end of.
    fn brute(ends: &[(u32, u32)], pos: &[Pt]) -> Vec<u32> {
        let cr = |o: Pt, a: Pt, b: Pt| -> i128 {
            (a.0 - o.0) as i128 * (b.1 - o.1) as i128 - (a.1 - o.1) as i128 * (b.0 - o.0) as i128
        };
        let on = |a: Pt, b: Pt, p: Pt| {
            cr(a, b, p) == 0 && p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1)
        };
        let mut k = vec![0; ends.len()];
        for (i, &(a, b)) in ends.iter().enumerate() {
            for (j, &(c, d)) in ends.iter().enumerate().skip(i + 1) {
                let (pa, pb, pc, pd) = (pos[a as usize], pos[b as usize], pos[c as usize], pos[d as usize]);
                let hit = if a == c || a == d || b == c || b == d {
                    // Shared end: a crossing only if the far end of one lies on the other.
                    let far = |x: u32| x != c && x != d;
                    let far2 = |x: u32| x != a && x != b;
                    (far(a) && on(pc, pd, pa))
                        || (far(b) && on(pc, pd, pb))
                        || (far2(c) && on(pa, pb, pc))
                        || (far2(d) && on(pa, pb, pd))
                } else {
                    let (d1, d2, d3, d4) = (cr(pc, pd, pa), cr(pc, pd, pb), cr(pa, pb, pc), cr(pa, pb, pd));
                    ((d1 > 0) != (d2 > 0) && d1 != 0 && d2 != 0 && (d3 > 0) != (d4 > 0) && d3 != 0 && d4 != 0)
                        || on(pc, pd, pa)
                        || on(pc, pd, pb)
                        || on(pa, pb, pc)
                        || on(pa, pb, pd)
                };
                k[i] += hit as u32;
                k[j] += hit as u32;
            }
        }
        k
    }

    #[test]
    fn solutions_are_planar_and_starts_tangled() {
        for n in [4, 5, 6, 10, 15, 25, 50, 200, 300] {
            for seed in ["a", "b", "c", "d"] {
                let (ends, sol, order, _) = make(n, seed);
                let sol = stretch(&sol);
                assert!(brute(&ends, &sol).iter().all(|&k| k == 0), "n={n} {seed}: solution has crossings");
                let start = circle(&order);
                // No point lies on an edge it does not end on, home or at the start.
                for pos in [&sol, &start] {
                    for (i, &p) in pos.iter().enumerate() {
                        for &(a, b) in &ends {
                            if a as usize != i && b as usize != i {
                                let (pa, pb) = (pos[a as usize], pos[b as usize]);
                                assert!(!(orient(pa, pb, p) == 0 && within(pa, pb, p)), "n={n}: point on a line");
                            }
                        }
                    }
                }
                let count = brute(&ends, &start);
                let sum = count.iter().map(|&k| k as u64).sum::<u64>() / 2;
                assert!(sum > 0, "n={n} {seed}: starts untangled");
                let m = ends.len();
                let g = Tangle::new(ends, &make(n, seed).1, &order, true);
                assert_eq!((&g.now.cross, g.now.total), (&count, sum), "n={n}");
                if n >= 10 {
                    assert!(m >= n, "n={n}: only {m} edges");
                }
            }
        }
    }

    #[test]
    fn the_start_is_a_circle_in_random_order() {
        for n in [4, 10, 500, 5000, 200_000] {
            let (ends, sol, order, _) = make(n, "ring");
            let g = Tangle::new(ends, &sol, &order, true);
            let pos = &g.now.pos;
            let mut places = pos.clone();
            places.sort_unstable();
            places.dedup();
            assert_eq!(places.len(), n, "n={n}: points share a place");
            let (centre, radius) = (g.wf as f64 / 2.0, g.wf as f64 / 2.0 - FP as f64);
            for p in pos {
                let d = (p.0 as f64 - centre).hypot(p.1 as f64 - centre);
                assert!((d - radius).abs() < 2.0, "n={n}: {p:?} is off the circle");
            }
            let at = |k: usize| pos[order[k % n] as usize];
            for k in 0..n {
                // Strictly convex, so no three points are in line.
                assert_eq!(orient(at(k), at(k + 1), at(k + 2)), 1, "n={n}: flat at {k}");
                let (p, q) = (at(k), at(k + 1));
                let gap = ((p.0 - q.0) as f64).hypot((p.1 - q.1) as f64) / FP as f64;
                assert!(gap > 1.9, "n={n}: gap of {gap}");
                assert!(n < 100 || gap < 2.1, "n={n}: gap of {gap}");
            }
            if n >= 500 {
                // Joined points are as far apart around the circle as random
                // ones (a quarter of the way on average), and so are points
                // with neighbouring numbers.
                let mut place = vec![0usize; n];
                for (k, &i) in order.iter().enumerate() {
                    place[i as usize] = k;
                }
                let apart = |a: usize, b: usize| {
                    let d = place[a].abs_diff(place[b]);
                    d.min(n - d) as f64 / n as f64
                };
                let joined =
                    g.ends.iter().map(|e| apart(e.0 as usize, e.1 as usize)).sum::<f64>() / g.ends.len() as f64;
                let next = (1..n).map(|i| apart(i - 1, i)).sum::<f64>() / (n - 1) as f64;
                assert!((joined - 0.25).abs() < 0.03 && (next - 0.25).abs() < 0.03, "n={n}: {joined} {next}");
            }
            // The count from the order is the count from the places.
            for e in (0..g.ends.len()).step_by(g.ends.len() / 5) {
                let k = g.ends.iter().enumerate().filter(|&(f, &fe)| f != e && edges_cross(pos, g.ends[e], fe)).count();
                assert_eq!(g.now.cross[e] as usize, k, "n={n}: edge {e}");
            }
        }
    }

    #[test]
    fn orientation_is_exact_where_floats_are_not() {
        let k = 1i64 << 33;
        assert_eq!(orient((0, 0), (k + 1, k), (k, k - 1)), -1);
        assert_eq!(orient((0, 0), (k, k - 1), (k + 1, k)), 1);
        assert_eq!(orient((1, 1), (k + 1, k + 1), (2 * k + 1, 2 * k + 1)), 0);
    }

    /// Move every point to its solution through `Game::input`; points whose
    /// target is still occupied wait for a later round.
    fn play_to_solution(n: usize, seed: &str) {
        let desc = crate::generate("untangle", &format!("n={n}"), seed).unwrap();
        let (_, sol, order, _) = decode(&desc).unwrap();
        let (sol, start) = (stretch(&sol), circle(&order));
        let mut game = crate::load("untangle", &desc).unwrap();
        let mut pos = start.clone();
        let u = |v: i64| (v as f64 / FP as f64) as f32;
        let button = Button::Left;
        let mut left: Vec<usize> = (0..n).filter(|&i| pos[i] != sol[i]).collect();
        assert!(!game.solved());
        while !left.is_empty() {
            let before = left.len();
            left.retain(|&i| {
                let (p, q) = (pos[i], sol[i]);
                game.input(&Input::Down { x: u(p.0), y: u(p.1), button });
                game.input(&Input::Drag { x: (u(p.0) + u(q.0)) / 2.0, y: (u(p.1) + u(q.1)) / 2.0, button });
                game.input(&Input::Drag { x: u(q.0), y: u(q.1), button });
                game.input(&Input::Up { x: u(q.0), y: u(q.1), button });
                if pos.contains(&q) {
                    return true;
                }
                pos[i] = q;
                false
            });
            assert!(left.len() < before, "no progress");
        }
        assert!(game.solved(), "n={n}: {}", game.status());
        assert!(game.restart() && !game.solved());
    }

    #[test]
    fn dragging_every_point_home_wins() {
        play_to_solution(10, "x");
        play_to_solution(50, "y");
        play_to_solution(700, "z");
    }

    /// Send a key and make the move it gives.
    fn press(g: &mut Tangle, code: u32) -> bool {
        match g.input(&Input::Key(code)) {
            Act::None => false,
            Act::Redraw => true,
            Act::Move(mv) => {
                g.apply(mv);
                true
            }
        }
    }

    /// The arrows that take the ring from the chosen point to point `to`.
    fn way(g: &Tangle, to: u32) -> Option<Vec<u32>> {
        let mut seen = BTreeMap::from([(g.chosen, Vec::new())]);
        let mut queue = vec![g.chosen];
        let mut k = 0;
        while let Some(&i) = queue.get(k) {
            k += 1;
            for (code, d) in [(key::LEFT, (-1, 0)), (key::RIGHT, (1, 0)), (key::UP, (0, -1)), (key::DOWN, (0, 1))] {
                if let Some(j) = g.toward(i, d).filter(|j| !seen.contains_key(j)) {
                    let mut path = seen[&i].clone();
                    path.push(code);
                    seen.insert(j, path);
                    queue.push(j);
                }
            }
        }
        seen.remove(&to)
    }

    fn fresh(params: &str, seed: &str) -> Tangle {
        let desc = crate::generate("untangle", params, seed).unwrap();
        let (ends, sol, order, open) = decode(&desc).unwrap();
        Tangle::new(ends, &sol, &order, open)
    }

    #[test]
    fn keys_alone_win() {
        let mut g = fresh("", "keys");
        assert!(press(&mut g, key::RIGHT) && !g.solved());
        let step = snapped((g.pg.b / STEPS, 0)).0;
        for i in 0..g.sol.len() as u32 {
            for code in way(&g, i).expect("every point can be chosen") {
                assert!(press(&mut g, code));
            }
            assert!(press(&mut g, key::ENTER));
            // To within half a step of home.
            let (from, home) = (g.now.pos[i as usize], g.sol[i as usize]);
            for (from, home, less, more) in [(from.0, home.0, 'a', 'd'), (from.1, home.1, 'w', 's')] {
                let steps = (home - from + step / 2).div_euclid(step);
                let (leap, one) = match (less, steps < 0) {
                    ('a', true) => (less, key::LEFT),
                    ('a', false) => (more, key::RIGHT),
                    (_, true) => (less, key::UP),
                    (_, false) => (more, key::DOWN),
                };
                for _ in 0..steps.abs() / 4 {
                    assert!(press(&mut g, leap as u32));
                }
                for _ in 0..steps.abs() % 4 {
                    assert!(press(&mut g, one));
                }
            }
            assert!(press(&mut g, key::ENTER), "point {i} cannot be put down");
        }
        assert!(g.solved(), "{}", g.status());
    }

    #[test]
    fn x_puts_a_held_point_back_and_the_pointer_hides_the_ring() {
        let mut g = fresh("", "keys");
        let start = g.now.pos.clone();
        let picture = |g: &Tangle| {
            let mut c = Canvas::default();
            g.draw(&View { x0: 0.0, y0: 0.0, x1: 20.0, y1: 20.0, scale: 32.0 }, &Theme::LIGHT, &mut c);
            c.cmds
        };
        let bare = picture(&g);
        assert!(!press(&mut g, 'd' as u32) && press(&mut g, key::ENTER) && g.held.is_none());
        let ringed = picture(&g);
        assert!(ringed.len() > bare.len());
        assert!(press(&mut g, key::ENTER) && press(&mut g, key::DOWN) && press(&mut g, 'd' as u32));
        assert_ne!(picture(&g), ringed);
        assert!(matches!(g.input(&Input::Key('X' as u32)), Act::Redraw));
        assert_eq!((&g.now.pos, picture(&g)), (&start, ringed));
        let press_beside = Input::Down { x: -30.0, y: -30.0, button: Button::Left };
        assert!(matches!(g.input(&press_beside), Act::Redraw));
        assert_eq!(picture(&g), bare);
    }

    #[test]
    fn every_point_can_be_chosen() {
        for n in [10, 50, 300] {
            let mut g = fresh(&format!("n={n}"), "reach");
            for solved in [false, true] {
                if solved {
                    let mv = g.solve_move();
                    g.apply(mv);
                }
                for i in 0..n {
                    assert!(way(&g, i).is_some(), "n={n} solved={solved}: point {i}");
                }
            }
        }
    }

    #[test]
    fn a_game_played_with_keys_is_saved_and_a_box_keeps_the_point() {
        let desc = crate::generate("untangle", "n=10,space=box", "kept").unwrap();
        let mut play = crate::Play::new("untangle", "n=10,space=box", "kept", &desc).unwrap();
        for code in [key::ENTER, key::ENTER].into_iter().chain(['a' as u32; 40]).chain([key::ENTER]) {
            play.input(&Input::Key(code));
        }
        assert!(play.game().can_undo());
        let back = crate::Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
        assert_eq!((back.save(), back.game().status()), (play.save(), play.game().status()));
    }

    #[test]
    fn incremental_count_matches_scratch() {
        for (n, seed) in [(25, 1u64), (120, 2), (300, 3)] {
            let (ends, sol, order, _) = make(n, &format!("inc{seed}"));
            let mut g = Tangle::new(ends.clone(), &sol, &order, seed != 2);
            for solved in [false, true] {
                if solved {
                    let mv = g.solve_move();
                    g.apply(mv);
                }
                let start = g.now.clone();
                let buckets = g.pg.cells.clone();
                let mut rng = Rng::new(seed);
                let mut undo = Vec::new();
                for step in 0..300 {
                    let i = rng.below(n) as u32;
                    let to = match rng.below(if g.open { 6 } else { 4 }) {
                        // Next to another point.
                        0 => {
                            let p = g.now.pos[rng.below(n)];
                            (p.0 + rng.below(3) as i64 - 1, p.1)
                        }
                        // Onto the middle of a line.
                        1 => {
                            let (p, q) = g.end_pts(rng.below(ends.len()) as u32);
                            ((p.0 + q.0) / 2, (p.1 + q.1) / 2)
                        }
                        // Onto a coarse lattice, where much is in line.
                        2 => (rng.below(9) as i64 * g.wf / 8, rng.below(9) as i64 * g.wf / 8),
                        3 => (rng.below(g.wf as usize + 1) as i64, rng.below(g.wf as usize + 1) as i64),
                        // Anywhere an open space reaches, or just outside the square.
                        k => {
                            let (lo, hi) = if k == 4 { g.limits() } else { (-g.wf, 2 * g.wf) };
                            let mut any = || lo + rng.below((hi - lo) as usize + 1) as i64;
                            (any(), any())
                        }
                    };
                    if g.point_at(to).is_some() {
                        continue;
                    }
                    undo.push(g.apply(TMove::Point(i, to)));
                    if step % 10 == 0 || n < 200 {
                        let scratch = brute(&ends, &g.now.pos);
                        assert_eq!(g.now.cross, scratch, "n={n} step {step}");
                        assert_eq!(
                            g.now.total,
                            scratch.iter().map(|&k| k as u64).sum::<u64>() / 2,
                            "n={n} step {step}"
                        );
                        assert_eq!(g.now.crossed, scratch.iter().filter(|&&k| k > 0).count(), "n={n} step {step}");
                    }
                }
                while let Some(mv) = undo.pop() {
                    g.apply(mv);
                }
                assert_eq!(g.now.pos, start.pos);
                assert_eq!(g.now.cross, start.cross);
                assert_eq!((g.now.total, g.now.crossed), (start.total, start.crossed));
                assert_eq!(g.pg.cells, buckets);
            }
        }
    }

    #[test]
    fn open_lets_points_leave_and_a_box_keeps_them() {
        for (space, open) in [("open", true), ("box", false)] {
            let desc = crate::generate("untangle", &format!("n=25,space={space}"), "far").unwrap();
            let (ends, sol, order, is_open) = decode(&desc).unwrap();
            assert_eq!(is_open, open);
            let mut g = Tangle::new(ends.clone(), &sol, &order, open);
            let start = g.now.clone();
            let side = (g.wf / FP) as f32;
            let drag = |g: &mut Tangle, i: u32, x: f32, y: f32| {
                let p = g.now.pos[i as usize];
                let button = Button::Left;
                let (px, py) = ((p.0 as f64 / FP as f64) as f32, (p.1 as f64 / FP as f64) as f32);
                g.input(&Input::Down { x: px, y: py, button });
                g.input(&Input::Drag { x, y, button });
                match g.input(&Input::Up { x, y, button }) {
                    Act::Move(mv) => g.apply(mv),
                    _ => panic!("{space}: no move"),
                }
            };
            let far = drag(&mut g, 3, -10.0 * side, 5.0 * side);
            let at = g.now.pos[3];
            let past = drag(&mut g, 7, 1e9, 1e9);
            let edge = g.now.pos[7];
            if open {
                // Within a unit of where they were let go (the grab offset).
                assert!((at.0 + 10 * g.wf).abs() < FP && (at.1 - 5 * g.wf).abs() < FP, "{at:?}");
                assert_eq!(edge, (g.limits().1, g.limits().1));
                let e = g.extent().unwrap();
                assert!(e[0] < -10.0 * side && e[2] > 64.0 * side && e[1] == 0.0, "{e:?}");
            } else {
                assert_eq!((at.0, edge), (0, (g.wf, g.wf)));
                assert_eq!(g.extent(), None);
            }
            assert_eq!(g.now.cross, brute(&ends, &g.now.pos), "{space}");
            // Far points are found again.
            assert_eq!(g.point_at(at), Some(3));
            g.apply(past);
            g.apply(far);
            assert_eq!((&g.now.pos, &g.now.cross, g.now.total), (&start.pos, &start.cross, start.total));
        }
    }

    #[test]
    fn largest_preset_is_quick() {
        let (desc, made) = crate::work::counted(|| crate::generate("untangle", "n=200000", "big").unwrap());
        let (mut g, load) = crate::work::counted(|| {
            let (ends, sol, order, _) = decode(&desc).unwrap();
            Tangle::new(ends, &sol, &order, true)
        });
        let (m, total) = (g.ends.len(), g.now.total);
        println!("n=200000: {m} edges, {total} crossings");
        crate::work::within(made, 100, 200_000);
        crate::work::within(load, 30, 200_000);
        // Of the order of m², more than fits in u32.
        assert!(total > m as u64 * m as u64 / 10);

        let moves = |g: &mut Tangle, what: &str| {
            let ((), done) = crate::work::counted(|| {
                for k in 0..20u32 {
                    let i = k * 9973;
                    let p = g.now.pos[i as usize];
                    g.apply(TMove::Point(i, (g.wf - p.1, p.0 / 2)));
                }
            });
            println!("moves, {what}:");
            crate::work::within(done, 8, 20 * g.ends.len());
        };
        let views = |g: &Tangle, what: &str| {
            let w = g.size().0;
            for zoom in [1.0, 10.0, 100.0, 1000.0, 10000.0] {
                // The right edge of the circle, at the height of its centre.
                let (side, scale) = (w / zoom, 1000.0 * zoom / w);
                let v = View { x0: w - side, y0: (w - side) / 2.0, x1: w, y1: (w + side) / 2.0, scale };
                let mut c = Canvas::default();
                let ((), done) = crate::work::counted(|| g.draw(&v, &Theme::LIGHT, &mut c));
                println!("frame, {what}, zoom {zoom}: {} numbers", c.cmds.len());
                crate::work::within(done, 12, g.ends.len());
                assert!(c.cmds.len() < 1_000_000, "{what}, zoom {zoom}: {}", c.cmds.len());
            }
        };
        views(&g, "start");
        let arrows = |g: &Tangle, what: &str| {
            let ((), done) = crate::work::counted(|| {
                for k in 0..20u32 {
                    g.toward(k * 9973, (1, 0));
                }
            });
            println!("arrows, {what}:");
            crate::work::within(done, 1, 20 * g.sol.len());
        };
        arrows(&g, "start");
        moves(&mut g, "start");
        // Too many to undo in runs; with few out of place it goes by steps.
        assert!(g.solve_steps().is_none());
        let mv = g.solve_move();
        g.apply(mv);
        views(&g, "solved");
        arrows(&g, "solved");
        moves(&mut g, "solved");
    }

    /// Every edge crossing the rectangle, by looking at all of them.
    fn crossing(g: &Tangle, lo: Pt, hi: Pt, ids: impl Iterator<Item = u32>) -> Vec<u32> {
        ids.filter(|&e| {
            let (a, b) = g.end_pts(e);
            clip(a, b, lo, hi).is_some()
        })
        .collect()
    }

    #[test]
    fn a_close_view_looks_at_edges_near_it() {
        let (ends, sol, order, _) = make(200_000, "big");
        let mut g = Tangle::new(ends, &sol, &order, true);
        for solved in [false, true] {
            if solved {
                let mv = g.solve_move();
                g.apply(mv);
            }
            let w = g.size().0;
            let scale = if solved { 1920.0 / (8.0 * w / 447.0) } else { 24.0 };
            let (hw, hh) = (960.0 / scale, 540.0 / scale);
            // The index is made over several frames.
            g.index(usize::MAX);
            for k in [0, 28_571, 66_666] {
                let p = g.now.pos[k];
                let (x, y) = ((p.0 as f64 / FP as f64) as f32, (p.1 as f64 / FP as f64) as f32);
                let v = View { x0: x - hw, y0: y - hh, x1: x + hw, y1: y + hh, scale };
                let mut c = Canvas::default();
                g.draw(&v, &Theme::LIGHT, &mut c);
                let mut again = Canvas::default();
                let ((), work) = crate::work::counted(|| g.draw(&v, &Theme::LIGHT, &mut again));
                assert_eq!(c.cmds, again.cmds);
                // Of 400,000 edges.
                println!("solved={solved} at {k}: {work} units");
                assert!(work > 0 && work < 20_000, "solved={solved} at {k}: {work}");
            }
        }
    }

    #[test]
    fn the_edge_index_follows_moves_and_undo() {
        let n = 12_000;
        let (ends, sol, order, _) = make(n, "index");
        assert!(ends.len() > INDEX_FROM);
        let mut g = Tangle::new(ends, &sol, &order, true);
        let mut rng = Rng::new(7);
        for solved in [false, true] {
            if solved {
                let mv = g.solve_move();
                g.apply(mv);
            }
            g.index(usize::MAX);
            let mut undo = Vec::new();
            for round in 0..3 {
                for step in 0..40 {
                    // To somewhere on the board, far outside it, or next to
                    // another point (a short edge or one of middle length).
                    let i = rng.below(n) as u32;
                    let to = match step % 3 {
                        0 => (rng.below(g.wf as usize) as i64, rng.below(g.wf as usize) as i64),
                        1 => (-(rng.below(g.wf as usize) as i64) * 8, rng.below(g.wf as usize) as i64 * 8),
                        _ => {
                            let p = g.now.pos[rng.below(n)];
                            (p.0 + 1 + rng.below(1000) as i64, p.1)
                        }
                    };
                    if step < 30 {
                        undo.push(g.apply(TMove::Point(i, to)));
                    } else if let Some(mv) = undo.pop() {
                        g.apply(mv);
                    }
                }
                let kept = g.edges.get().unwrap();
                let fresh = Edges::new(kept.b, kept.origin, &g.ends, &g.now.pos);
                assert_eq!(kept.groups, fresh.groups, "solved={solved} round {round}");
                for k in 0..60 {
                    let p = g.now.pos[rng.below(n)];
                    let r = (g.wf / 2000) << (k % 8);
                    let (lo, hi) = ((p.0 - r, p.1 - r / 2), (p.0 + r, p.1 + r / 2));
                    let mut near = kept.near(lo, hi, usize::MAX).unwrap();
                    near.sort_unstable();
                    let all = crossing(&g, lo, hi, 0..g.ends.len() as u32);
                    assert_eq!(crossing(&g, lo, hi, near.into_iter()), all, "solved={solved} rectangle {k}");
                }
            }
        }
        // A batch of moves, then one that replaces the layout.
        g.batch(true);
        for i in 0..50 {
            g.apply(TMove::Point(i, (i as i64 * FP, -FP)));
        }
        g.batch(false);
        let kept = g.index(usize::MAX).unwrap();
        assert_eq!(kept.groups, Edges::new(kept.b, kept.origin, &g.ends, &g.now.pos).groups);
    }

    #[test]
    fn the_edge_index_is_made_in_parts() {
        let (ends, sol, order, _) = make(12_000, "parts");
        let mut g = Tangle::new(ends, &sol, &order, true);
        let part = g.ends.len() / 3;
        assert!(g.index(part).is_none() && g.index(part).is_none());
        // A move starts it over.
        g.apply(TMove::Point(0, (FP, FP)));
        assert!(g.building.borrow().is_none());
        let mut parts = 1;
        while g.index(part).is_none() {
            parts += 1;
        }
        assert!(parts > 3, "{parts}");
        let kept = g.edges.get().unwrap();
        assert_eq!(kept.groups, Edges::new(kept.b, kept.origin, &g.ends, &g.now.pos).groups);
    }

    #[test]
    fn the_rim_is_cut_in_a_bay_too() {
        // Squares filled but for a bay in the middle, open to the top, with
        // points to fit the rim by in every filled square.
        let (cols, rows) = (40, 30);
        let bay = |k: usize| (15..25).contains(&(k % cols)) && k / cols < 20;
        let len: Vec<[f32; 2]> = (0..cols * rows).map(|k| [if bay(k) { 0.0 } else { 1.0 }, 0.0]).collect();
        let (ends, sol, order, _) = make(2000, "bay");
        let mut g = Tangle::new(ends, &sol, &order, true);
        let fp = g.wf as f64 / 50.0;
        let filled: Vec<usize> = (0..cols * rows).filter(|&k| !bay(k)).collect();
        for (i, p) in g.now.pos.iter_mut().enumerate() {
            let k = filled[i % filled.len()];
            let part = |n: usize| (n as f64 + 0.5) / 2.0;
            let place = |v: usize, q: usize| ((v as f64 + part(q)) * fp) as i64;
            *p = (place(k % cols, i / filled.len() % 2), place(k / cols, i / filled.len() / 2 % 2));
        }
        g.pg = Points::new(g.pg.b, &g.now.pos);
        let rim = g.rim(&len, &Filled::new(&len, cols), None, (0.0, 0.0), fp);
        let cut = |x: usize, y: usize| rim.iter().any(|r| r.0 == y * cols + x);
        // Its sides and floor are neither first nor last in a row or column.
        assert!(cut(14, 10) && cut(25, 10) && cut(20, 20));
        assert!(!cut(8, 10) && !cut(20, 25));
    }

    #[test]
    fn a_line_alone_in_the_shading_runs_as_it_is() {
        let (ends, sol, order, _) = make(5000, "lone");
        let mut g = Tangle::new(ends, &sol, &order, true);
        let mv = g.solve_move();
        g.apply(mv);
        // One point far to the right: its lines cross empty space.
        let w = g.size().0;
        g.apply(TMove::Point(0, (2 * g.wf, g.wf / 2)));
        let v = View { x0: 0.0, y0: 0.0, x1: 2.1 * w, y1: w, scale: 1600.0 / (2.1 * w) };
        let mut c = Canvas::default();
        g.draw(&v, &Theme::LIGHT, &mut c);
        let (mut i, mut through, mut squares) = (0, 0, 0);
        while i < c.cmds.len() {
            let f = &c.cmds[i..];
            i += match f[0] as u32 {
                1 => {
                    squares += (f[1] > 1.2 * w && f[1] + f[3] < 1.8 * w) as usize;
                    6
                }
                2 => {
                    through += (f[1].min(f[3]) < 1.2 * w && f[1].max(f[3]) > 1.8 * w) as usize;
                    7
                }
                3 => 5,
                op => panic!("command {op}"),
            };
        }
        assert!(through > 0 && squares == 0, "{through} lines, {squares} squares");
    }

    #[test]
    fn lines_and_points_grow_with_the_room_between_points() {
        let drawn = |n: usize, scale: f32, shown: f32| {
            let (ends, sol, order, open) = make(n, "demo");
            let g = Tangle::new(ends, &sol, &order, open);
            let w = g.size().0;
            let mut c = Canvas { shown, ..Canvas::default() };
            g.draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: w, scale }, &Theme::LIGHT, &mut c);
            let (mut width, mut radius, mut i) = (0.0f32, 0.0f32, 0);
            while i < c.cmds.len() {
                let f = &c.cmds[i..];
                i += match f[0] as u32 {
                    1 => 6,
                    2 => {
                        width = width.max(f[5]);
                        7
                    }
                    3 => {
                        radius = radius.max(f[3]);
                        5
                    }
                    op => panic!("command {op}"),
                };
            }
            let px = if shown > 0.0 { shown } else { scale };
            (width * px, radius * px)
        };
        // Roomy: the same on the screen, also where full detail draws at 48.
        for (scale, shown) in [(25.0, 0.0), (48.0, 25.0), (48.0, 12.0), (36.0, 0.0)] {
            let (width, radius) = drawn(10, scale, shown);
            assert!((width - WIDE).abs() < 0.01 && (radius - DOT).abs() < 0.01, "{scale} {shown}: {width} {radius}");
        }
        // Closer in still, a point is 0.12 units.
        let (width, radius) = drawn(10, 100.0, 0.0);
        assert!((width - WIDE).abs() < 0.01 && (radius - 12.0).abs() < 0.01, "{width} {radius}");
        // Close: a pixel of the screen, and points of 0.12 units.
        let (width, radius) = drawn(200, 48.0, 3.0);
        assert!(width == 0.0 && (radius - 0.36).abs() < 0.01, "{width} {radius}");
        // No jump in between.
        let mut last = (0.0, 0.0);
        for k in 0..=200 {
            let px = 1.0 + k as f32 * 0.1;
            let now = (WIDE * roominess(px), point_radius(px));
            assert!(now.0 >= last.0 && now.1 >= last.1, "{px}");
            assert!(k == 0 || (now.0 - last.0 < 0.05 && now.1 - last.1 < 0.1), "{px}: {now:?} {last:?}");
            last = now;
        }
    }

    /// Frame times of a 1920x1080 window: fitted, and zoomed in on points at
    /// the rim. `cargo test --release -p efpc-core untangle_frame_times -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn untangle_frame_times() {
        let time = |g: &Tangle, v: View, what: &str| {
            let mut c = Canvas::default();
            g.draw(&v, &Theme::LIGHT, &mut c);
            let start = std::time::Instant::now();
            for _ in 0..30 {
                c.cmds.clear();
                g.draw(&v, &Theme::LIGHT, &mut c);
            }
            println!("{what}: {:.3} ms, {} numbers", start.elapsed().as_secs_f64() * 1000.0 / 30.0, c.cmds.len());
        };
        for n in [5000, 20000, 200_000] {
            let (ends, sol, order, _) = make(n, "demo");
            let mut g = Tangle::new(ends, &sol, &order, true);
            let w = g.size().0;
            for solved in [false, true] {
                if solved {
                    let mv = g.solve_move();
                    g.apply(mv);
                }
                let scale = 1080.0 / (1.05 * w);
                let (hw, hh) = (960.0 / scale, 540.0 / scale);
                let fitted = View { x0: w / 2.0 - hw, y0: w / 2.0 - hh, x1: w / 2.0 + hw, y1: w / 2.0 + hh, scale };
                time(&g, fitted, &format!("n={n} solved={solved} fitted"));
                for k in [0, n / 7, n / 3] {
                    let p = g.now.pos[k];
                    let (x, y) = ((p.0 as f64 / FP as f64) as f32, (p.1 as f64 / FP as f64) as f32);
                    let scale = if solved { 1920.0 / (8.0 * w / (n as f32).sqrt()) } else { 24.0 };
                    let (hw, hh) = (960.0 / scale, 540.0 / scale);
                    let v = View { x0: x - hw, y0: y - hh, x1: x + hw, y1: y + hh, scale };
                    let seen = g.now.pos.iter().filter(|q| {
                        let (qx, qy) = ((q.0 as f64 / FP as f64) as f32, (q.1 as f64 / FP as f64) as f32);
                        (qx - x).abs() <= hw && (qy - y).abs() <= hh
                    });
                    let seen = seen.count();
                    time(&g, v, &format!("n={n} solved={solved} zoomed at {k} ({seen} points)"));
                }
            }
            let start = std::time::Instant::now();
            for k in 0..20usize {
                let i = (k * 9973 % n) as u32;
                let p = g.now.pos[i as usize];
                g.apply(TMove::Point(i, (g.wf - p.1, p.0 / 2)));
            }
            println!("n={n} a move: {:.3} ms", start.elapsed().as_secs_f64() * 50.0);
        }
    }

    /// How dark the commands of a view of `px` pixels a side make it, on
    /// average: rectangles and hairlines painted a pixel at a time.
    fn darkness(g: &Tangle, px: usize) -> f64 {
        let w = g.size().0;
        let scale = px as f32 / w;
        let mut c = Canvas::default();
        g.draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: w, scale }, &Theme::LIGHT, &mut c);
        let dark = |colour: f32| 1.0 - ((colour as u32 >> 8) & 255) as f64 / 255.0;
        let mut shown = vec![0.0; px * px];
        let at = |v: f32| ((v * scale).round().max(0.0) as usize).min(px);
        let mut i = 0;
        while i < c.cmds.len() {
            let f = &c.cmds[i..];
            match f[0] as u32 {
                1 => {
                    for y in at(f[2])..at(f[2] + f[4]) {
                        shown[y * px + at(f[1])..y * px + at(f[1] + f[3])].fill(dark(f[5]));
                    }
                    i += 6;
                }
                2 => {
                    let (x, y, dx, dy) = (f[1] * scale, f[2] * scale, (f[3] - f[1]) * scale, (f[4] - f[2]) * scale);
                    let steps = dx.abs().max(dy.abs()).ceil().max(1.0);
                    for k in 0..=steps as usize {
                        let t = k as f32 / steps;
                        let (x, y) = ((x + t * dx) as usize, (y + t * dy) as usize);
                        shown[y.min(px - 1) * px + x.min(px - 1)] = dark(f[6]);
                    }
                    i += 7;
                }
                3 => i += 5,
                op => panic!("command {op}"),
            }
        }
        shown.iter().sum::<f64>() / shown.len() as f64
    }

    #[test]
    fn more_lines_are_darker() {
        let shades: Vec<f64> = [1000, 5000, 20000]
            .into_iter()
            .map(|n| {
                let (ends, sol, order, _) = make(n, "ink");
                darkness(&Tangle::new(ends, &sol, &order, true), 2000)
            })
            .collect();
        println!("darkness at 1000, 5000, 20000 points: {shades:.3?}");
        assert!(shades[0] + 0.05 < shades[1] && shades[1] + 0.02 < shades[2], "{shades:?}");
    }

    /// Solve adds `steps` entries, which undone give the state it was pressed
    /// in, and a save made after it comes back as the same game.
    fn solve_takes(play: &mut crate::Play, desc: &[u8], steps: usize) {
        let look = |p: &crate::Play| {
            let mut c = Canvas::default();
            let (w, h) = p.game().size();
            p.game().draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 32.0 }, &Theme::LIGHT, &mut c);
            (format!("{:?}", c.cmds), p.game().status())
        };
        let before = look(play);
        assert!(!play.game().solved() && play.command(crate::Command::Solve) && play.game().solved());
        let solved = look(play);
        let mut back = crate::Saved::parse(&play.save()).unwrap().resume(desc).unwrap();
        for p in [play, &mut back] {
            assert!(p.game().solved() && look(p) == solved);
            for _ in 0..steps {
                assert!(look(p) != before && p.command(crate::Command::Undo));
            }
            assert!(look(p) == before, "not {steps} steps");
        }
        // A save made before there were steps: the solve in it is one move.
        assert!(back.command(crate::Command::SolveAtOnce) && back.game().solved());
        let mut old = crate::Saved::parse(&back.save()).unwrap().resume(desc).unwrap();
        assert!(look(&old) == look(&back) && old.game().epoch() == back.game().epoch());
        assert!(old.command(crate::Command::Undo) && look(&old) == before);
    }

    /// Drag the point at `from` to `to`.
    fn carry(play: &mut crate::Play, from: Pt, to: Pt) {
        let u = |v: i64| (v as f64 / FP as f64) as f32;
        let button = Button::Left;
        // The pointer is kept rounded down to the grid, a point is taken to
        // the nearest place on it: let go as far off as it was taken.
        let off = |v: i64| snapped((v, 0)).0 - v.div_euclid(SNAP) * SNAP;
        let to = (to.0 - off(from.0), to.1 - off(from.1));
        assert!(play.input(&Input::Down { x: u(from.0), y: u(from.1), button }));
        play.input(&Input::Up { x: u(to.0), y: u(to.1), button });
    }

    #[test]
    fn solving_is_a_step_for_each_point_out_of_place() {
        let desc = crate::generate("untangle", "n=50", "steps").unwrap();
        let mut play = crate::Play::new("untangle", "n=50", "steps", &desc).unwrap();
        let (_, sol, order, _) = decode(&desc).unwrap();
        let (sol, start) = (stretch(&sol), circle(&order));
        for i in 0..20 {
            carry(&mut play, start[i], sol[i]);
        }
        // Three of those wrong again, and one of the others elsewhere.
        for i in [2, 5, 11] {
            carry(&mut play, sol[i], (sol[i].0 - 100 * FP, sol[i].1));
        }
        carry(&mut play, start[30], (200 * FP, 200 * FP));
        solve_takes(&mut play, &desc, 30 + 3);
    }

    /// Each state on the way, forward and back, has the crossings it has when
    /// counted anew, and only the last has none.
    #[test]
    fn every_step_of_the_way_counts_right() {
        let count = |g: &Tangle| {
            let mut k = vec![0; g.ends.len()];
            for i in 0..k.len() {
                for j in 0..i {
                    let hit = edges_cross(&g.now.pos, g.ends[i], g.ends[j]) as u32;
                    k[i] += hit;
                    k[j] += hit;
                }
            }
            k
        };
        let right = |g: &Tangle| {
            let k = count(g);
            assert_eq!(g.now.cross, k);
            assert_eq!(g.now.total, k.iter().map(|&k| k as u64).sum::<u64>() / 2);
            assert_eq!(g.now.crossed, k.iter().filter(|&&k| k > 0).count());
            assert_eq!(g.pg.cells, Points::new(g.pg.b, &g.now.pos).cells);
        };
        for seed in 0..60 {
            let n = [4, 6, 10, 40][seed % 4];
            let (ends, sol, order, _) = make(n, &format!("way{seed}"));
            let mut g = Tangle::new(ends, &sol, &order, true);
            let mut rng = Rng::new(seed as u64);
            // Every third one with points at each other's places.
            if seed % 3 == 0 {
                let to = g.sol.clone();
                for i in 0..n {
                    g.apply(TMove::Point(i as u32, to[(i + 1) % n]));
                }
                right(&g);
            }
            if g.solved() {
                continue;
            }
            let (start, off) = (g.now.clone(), (0..n).filter(|&i| g.now.pos[i] != g.sol[i]).count());
            let steps = g.solve_steps().unwrap();
            assert!(steps.len() <= off);
            let mut back = Vec::new();
            for mv in steps {
                assert!(!g.solved(), "seed {seed}");
                back.push(g.apply(mv));
                right(&g);
            }
            assert!(g.solved(), "seed {seed}");
            // Back in runs of any length, the counting put off.
            while !back.is_empty() {
                g.batch(true);
                for _ in 0..1 + rng.below(back.len()) {
                    g.apply(back.pop().unwrap());
                }
                g.batch(false);
                right(&g);
            }
            assert_eq!((&g.now.pos, &g.now.cross), (&start.pos, &start.cross));
            // And there in one batch, with the old move of a whole layout in it.
            let steps = g.solve_steps().unwrap();
            g.batch(true);
            let mut back: Vec<TMove> = steps.into_iter().map(|mv| g.apply(mv)).collect();
            let mv = g.solve_move();
            back.push(g.apply(mv));
            g.batch(false);
            right(&g);
            g.batch(true);
            while let Some(mv) = back.pop() {
                g.apply(mv);
            }
            g.batch(false);
            right(&g);
            assert_eq!(g.now.pos, start.pos);
        }
    }
}
