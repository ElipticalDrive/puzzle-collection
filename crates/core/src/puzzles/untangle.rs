//! Planar Untangle: drag the points until no two lines cross.
//!
//! Generation:
//! 1. Scatter `n` distinct points on an integer lattice in a square of side
//!    about 4·sqrt(n) units.
//! 2. Offer every point its few nearest neighbours as edges, shortest first,
//!    and accept an edge when it crosses no accepted edge, passes through no
//!    other point and keeps both degrees at most [`MAX_DEG`] (a point still
//!    alone afterwards may exceed that). This layout is planar by
//!    construction and is the stored solution.
//! 3. Place the points for play: evenly on a circle in shuffled order up to
//!    [`CIRCLE_MAX`] points; above that on a regular lattice in roughly their
//!    solution order, shuffled within tiles of 3×3 sites so that the tangles
//!    are local and a huge board stays playable.
//!
//! Positions are integers in 1/[`FP`] of a world unit, so every crossing test
//! is exact (i64 cross products). Two edges sharing an endpoint do not cross
//! unless one runs along the other; a point lying on a line it does not end
//! on counts as a crossing. Any layout without crossings wins.
//!
//! The crossing count is kept per edge and in total. A move removes the
//! crossings of the moved point's edges at the old place and adds those at
//! the new one, testing only against edges registered in the grid buckets the
//! moved edges pass through. Each bucket also counts its crossed edges, which
//! is what the far zoomed-out view draws.

use std::cell::Cell;

use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};

pub struct Untangle;

/// Fixed-point steps per world unit.
const FP: i64 = 64;
const MIN_N: usize = 4;
const MAX_N: usize = 200_000;
/// Up to this many points the start is a circle and one bucket holds everything.
const CIRCLE_MAX: usize = 300;
/// Degree limit while adding edges.
const MAX_DEG: usize = 4;
/// Nearest neighbours offered as edges per point.
const NEAR: usize = 6;
/// Bucket side in play, above [`CIRCLE_MAX`] points.
const BUCKET: i64 = 8 * FP;
/// Bucket side while generating (about one point per bucket).
const GEN_BUCKET: i64 = 4 * FP;
/// Side of the tiles of lattice sites shuffled for a large start.
const TILE: usize = 2;
/// Below this many pixels per unit (with more than one bucket) buckets are drawn as blocks.
const FAR_SCALE: f32 = 1.5;
/// Below this many pixels per unit lines are hairlines and points small squares.
const THIN_SCALE: f32 = 4.0;

static SPEC: [ParamSpec; 1] = [ParamSpec::int("n", "Points", MIN_N as i64, MAX_N as i64, 10)];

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
        "Press on a point, drag it and let go to move it. Lines that cross are drawn in red. Lines meeting at a \
         shared point do not cross, but a point lying on a line counts as a crossing. Every puzzle can be \
         untangled, and any layout without crossings wins, not only the one the puzzle was made from."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6 points", "n=6"),
            ("10 points", "n=10"),
            ("15 points", "n=15"),
            ("25 points", "n=25"),
            ("50 points", "n=50"),
            ("200 points", "n=200"),
            ("5000 points", "n=5000"),
            ("200000 points", "n=200000"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let n = p.usize("n").clamp(MIN_N, MAX_N);
        loop {
            let sol = scatter(n, rng);
            let ends = connect(&sol);
            // A graph whose edges all share a point never crosses; try another.
            if ends.len() < 2 {
                continue;
            }
            for _ in 0..20 {
                let start = if n <= CIRCLE_MAX { circle(n, rng) } else { lattice(&sol, rng) };
                if tangled(&ends, &start) {
                    return Ok(encode(&ends, &sol, &start));
                }
            }
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (ends, sol, pos) = decode(desc)?;
        Ok(Session::boxed(Tangle::new(ends, sol, pos)))
    }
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

/// The world's side in fixed-point steps: the square plus a unit of margin all round.
fn world(n: usize) -> i64 {
    (side(n) + 2) * FP
}

fn encode(ends: &[(u32, u32)], sol: &[Pt], pos: &[Pt]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(pos.len() as u64);
    out.var(ends.len() as u64);
    for &(a, b) in ends {
        out.var(a as u64);
        out.var(b as u64);
    }
    for p in sol.iter().chain(pos) {
        out.var(p.0 as u64);
        out.var(p.1 as u64);
    }
    out.0
}

type Parts = (Vec<(u32, u32)>, Vec<Pt>, Vec<Pt>);

fn decode(desc: &[u8]) -> Result<Parts, String> {
    let mut r = Reader::new(desc);
    let n = r.range(MIN_N, MAX_N)?;
    let m = r.range(1, 3 * n)?;
    let wf = world(n) as usize;
    let mut ends = Vec::with_capacity(m);
    for _ in 0..m {
        let a = r.range(0, n - 1)? as u32;
        let b = r.range(0, n - 1)? as u32;
        if a == b {
            return Err("puzzle description is corrupt".into());
        }
        ends.push((a, b));
    }
    let pts = |r: &mut Reader| -> Result<Vec<Pt>, String> {
        (0..n).map(|_| Ok((r.range(0, wf)? as i64, r.range(0, wf)? as i64))).collect()
    };
    let sol = pts(&mut r)?;
    let pos = pts(&mut r)?;
    Ok((ends, sol, pos))
}

// ---------------------------------------------------------------- geometry

/// Sign of the cross product (b - a) × (c - a).
fn orient(a: Pt, b: Pt, c: Pt) -> i64 {
    ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).signum()
}

/// For `p` collinear with segment ab: whether it lies on the closed segment.
fn within(a: Pt, b: Pt, p: Pt) -> bool {
    a.0.min(b.0) <= p.0 && p.0 <= a.0.max(b.0) && a.1.min(b.1) <= p.1 && p.1 <= a.1.max(b.1)
}

/// Whether the closed segments ab and cd meet.
fn segs_meet(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let (d1, d2, d3, d4) = (orient(c, d, a), orient(c, d, b), orient(a, b, c), orient(a, b, d));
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
            orient(pa, pb, pc) == 0 && (pb.0 - pa.0) * (pc.0 - pa.0) + (pb.1 - pa.1) * (pc.1 - pa.1) > 0
        }
    }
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

/// A square grid of buckets of ids over the world.
struct Grid {
    g: usize,
    b: i64,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(wf: i64, b: i64) -> Grid {
        let g = if b > wf { 1 } else { (wf / b + 1) as usize };
        Grid { g, b, cells: vec![Vec::new(); g * g] }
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

    /// Every bucket the segment passes through (and perhaps a neighbour or
    /// two: the segment is widened by one step so that touching counts).
    fn seg(&self, a: Pt, b: Pt, mut f: impl FnMut(usize)) {
        if self.g == 1 {
            f(0);
            return;
        }
        let (xl, xh) = (a.0.min(b.0) - 1, a.0.max(b.0) + 1);
        let (yl, yh) = (a.1.min(b.1) - 1, a.1.max(b.1) + 1);
        let (c0, c1) = (self.cell(xl), self.cell(xh));
        for cx in c0..=c1 {
            let (r0, r1) = if a.0 == b.0 || c0 == c1 {
                (self.cell(yl), self.cell(yh))
            } else {
                let lo = xl.max(cx as i64 * self.b);
                let hi = xh.min((cx as i64 + 1) * self.b);
                let slope = (b.1 - a.1) as f64 / (b.0 - a.0) as f64;
                let ya = a.1 as f64 + (lo - a.0) as f64 * slope;
                let yb = a.1 as f64 + (hi - a.0) as f64 * slope;
                let y0 = (ya.min(yb).floor() as i64 - 1).max(yl);
                let y1 = (ya.max(yb).ceil() as i64 + 1).min(yh);
                (self.cell(y0), self.cell(y1))
            };
            for cy in r0..=r1 {
                f(cy * self.g + cx);
            }
        }
    }

    fn remove(&mut self, cell: usize, id: u32) {
        let v = &mut self.cells[cell];
        if let Some(k) = v.iter().position(|&x| x == id) {
            v.swap_remove(k);
        }
    }
}

// ---------------------------------------------------------------- generation

/// `n` distinct lattice points in [1, side]², in fixed point.
fn scatter(n: usize, rng: &mut Rng) -> Vec<Pt> {
    let l = side(n) as usize;
    let mut taken = vec![false; l * l];
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let k = rng.below(l * l);
        if !taken[k] {
            taken[k] = true;
            out.push((((k % l) as i64 + 1) * FP, ((k / l) as i64 + 1) * FP));
        }
    }
    out
}

/// Planar edges between near neighbours, shortest first.
fn connect(pts: &[Pt]) -> Vec<(u32, u32)> {
    let n = pts.len();
    let mut pg = Grid::new(world(n), GEN_BUCKET);
    for (i, &p) in pts.iter().enumerate() {
        let c = pg.of(p);
        pg.cells[c].push(i as u32);
    }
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
        for &(d, j) in near.iter().take(NEAR) {
            let i = i as u32;
            cand.push((d, i.min(j), i.max(j)));
        }
    }
    cand.sort_unstable();
    cand.dedup();

    let mut eg = Grid::new(world(n), GEN_BUCKET);
    let mut ends: Vec<(u32, u32)> = Vec::new();
    let mut deg = vec![0usize; n];
    for pass in 0..2 {
        for &(_, a, b) in &cand {
            let (ua, ub) = (a as usize, b as usize);
            let fits = if pass == 0 { deg[ua] < MAX_DEG && deg[ub] < MAX_DEG } else { deg[ua] == 0 || deg[ub] == 0 };
            // In the second pass one end has no edges, so the pair is new.
            if !fits {
                continue;
            }
            let (pa, pb) = (pts[ua], pts[ub]);
            let (x0, y0, x1, y1) = (pa.0.min(pb.0), pa.1.min(pb.1), pa.0.max(pb.0), pa.1.max(pb.1));
            let mut ok = true;
            pg.rect(x0, y0, x1, y1, |c| {
                for &q in &pg.cells[c] {
                    if q != a && q != b && orient(pa, pb, pts[q as usize]) == 0 && within(pa, pb, pts[q as usize]) {
                        ok = false;
                    }
                }
            });
            if !ok {
                continue;
            }
            eg.rect(x0, y0, x1, y1, |c| {
                for &f in &eg.cells[c] {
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
            eg.rect(x0, y0, x1, y1, |c| cells.push(c));
            for c in cells {
                eg.cells[c].push(id);
            }
        }
    }
    ends
}

/// Whether any two edges cross, stopping at the first pair found.
fn tangled(ends: &[(u32, u32)], pos: &[Pt]) -> bool {
    let n = pos.len();
    let b = if n <= CIRCLE_MAX { world(n) + 1 } else { BUCKET };
    let mut eg = Grid::new(world(n), b);
    let mut cells = Vec::new();
    for (e, &(a, b)) in ends.iter().enumerate() {
        cells.clear();
        eg.seg(pos[a as usize], pos[b as usize], |c| cells.push(c));
        for &c in &cells {
            if eg.cells[c].iter().any(|&f| edges_cross(pos, (a, b), ends[f as usize])) {
                return true;
            }
        }
        for &c in &cells {
            eg.cells[c].push(e as u32);
        }
    }
    false
}

/// Points evenly on a circle in shuffled order.
fn circle(n: usize, rng: &mut Rng) -> Vec<Pt> {
    let wf = world(n);
    let centre = wf as f64 / 2.0;
    let radius = centre - FP as f64;
    let mut order: Vec<usize> = (0..n).collect();
    rng.shuffle(&mut order);
    let mut out = vec![(0, 0); n];
    for (k, &i) in order.iter().enumerate() {
        let (s, c) = sin_cos(2.0 * std::f64::consts::PI * k as f64 / n as f64);
        out[i] = ((centre + radius * c).round() as i64, (centre + radius * s).round() as i64);
    }
    out
}

/// A site (row * c + column) of the c×c lattice for every point, one point
/// per site, keeping points near each other in the solution near each other:
/// the sites and the points are halved together, splitting the points at the
/// matching share along the longer side.
fn bisect(sol: &[Pt], c: usize) -> Vec<usize> {
    let mut site = vec![0; sol.len()];
    let mut ids: Vec<u32> = (0..sol.len() as u32).collect();
    // (first id, last id + 1, column, row, columns, rows)
    let mut stack = vec![(0, ids.len(), 0, 0, c, c)];
    while let Some((lo, hi, x, y, w, h)) = stack.pop() {
        let len = hi - lo;
        if len == 0 {
            continue;
        }
        if w * h == 1 {
            site[ids[lo] as usize] = y * c + x;
            continue;
        }
        let along_x = w >= h;
        let (first, total) = if along_x { ((w / 2) * h, w * h) } else { (w * (h / 2), w * h) };
        let k = (len * first + total / 2) / total;
        let k = k.min(first).max(len.saturating_sub(total - first));
        let part = &mut ids[lo..hi];
        if k > 0 && k < len {
            if along_x {
                part.select_nth_unstable_by_key(k, |&i| (sol[i as usize].0, sol[i as usize].1, i));
            } else {
                part.select_nth_unstable_by_key(k, |&i| (sol[i as usize].1, sol[i as usize].0, i));
            }
        }
        if along_x {
            stack.push((lo, lo + k, x, y, w / 2, h));
            stack.push((lo + k, hi, x + w / 2, y, w - w / 2, h));
        } else {
            stack.push((lo, lo + k, x, y, w, h / 2));
            stack.push((lo + k, hi, x, y + h / 2, w, h - h / 2));
        }
    }
    site
}

/// Points on a regular lattice in about their solution order, shuffled
/// within tiles of `TILE`×`TILE` sites.
fn lattice(sol: &[Pt], rng: &mut Rng) -> Vec<Pt> {
    let n = sol.len();
    let mut c = (n as f64).sqrt() as usize;
    while c * c < n {
        c += 1;
    }
    let site = bisect(sol, c);
    // (tile, site) per point, sites as row * c + column.
    let tiles_per_row = c.div_ceil(TILE);
    let mut by_tile: Vec<(usize, u32, usize)> = site
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let (row, col) = (k / c, k % c);
            ((row / TILE) * tiles_per_row + col / TILE, i as u32, k)
        })
        .collect();
    by_tile.sort_unstable();
    let l = side(n);
    let at = |k: usize| FP + ((2 * k as i64 + 1) * l * FP) / (2 * c as i64);
    let mut out = vec![(0, 0); n];
    let mut sites: Vec<usize> = Vec::new();
    let mut s = 0;
    while s < by_tile.len() {
        let mut e = s;
        sites.clear();
        while e < by_tile.len() && by_tile[e].0 == by_tile[s].0 {
            sites.push(by_tile[e].2);
            e += 1;
        }
        rng.shuffle(&mut sites);
        for (t, &site) in by_tile[s..e].iter().zip(&sites) {
            out[t.1 as usize] = (at(site % c), at(site / c));
        }
        s = e;
    }
    out
}

// ---------------------------------------------------------------- play

enum TMove {
    Point(u32, Pt),
    All(Vec<Pt>),
}

struct Tangle {
    wf: i64,
    ends: Vec<(u32, u32)>,
    /// Edges at each point, compressed: `inc[off[p]..off[p + 1]]`.
    off: Vec<u32>,
    inc: Vec<u32>,
    sol: Vec<Pt>,
    pos: Vec<Pt>,
    /// Crossings per edge and in total.
    cross: Vec<u32>,
    total: u64,
    /// Edges registered in the buckets they pass through; points in theirs.
    eg: Grid,
    pg: Grid,
    /// Crossed edges per edge bucket.
    bad: Vec<u32>,
    stamp: Vec<u32>,
    tick: u32,
    cand: Vec<u32>,
    /// The point being dragged, its preview position and the grab offset.
    drag: Option<(u32, Pt, Pt)>,
    /// The scale last drawn at, for the grab radius.
    scale: Cell<f32>,
}

impl Tangle {
    fn new(ends: Vec<(u32, u32)>, sol: Vec<Pt>, pos: Vec<Pt>) -> Tangle {
        let n = pos.len();
        let wf = world(n);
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
        let b = if n <= CIRCLE_MAX { wf + 1 } else { BUCKET };
        let eg = Grid::new(wf, b);
        let pg = Grid::new(wf, b);
        let m = ends.len();
        let mut t = Tangle {
            wf,
            bad: vec![0; eg.cells.len()],
            ends,
            off,
            inc,
            sol,
            pos,
            cross: vec![0; m],
            total: 0,
            eg,
            pg,
            stamp: vec![0; m],
            tick: 0,
            cand: Vec::new(),
            drag: None,
            scale: Cell::new(32.0),
        };
        t.recount();
        t
    }

    fn edges_at(&self, p: u32) -> &[u32] {
        &self.inc[self.off[p as usize] as usize..self.off[p as usize + 1] as usize]
    }

    fn end_pts(&self, e: u32) -> (Pt, Pt) {
        let (a, b) = self.ends[e as usize];
        (self.pos[a as usize], self.pos[b as usize])
    }

    fn next_tick(&mut self) -> u32 {
        if self.tick == u32::MAX {
            self.stamp.fill(0);
            self.tick = 0;
        }
        self.tick += 1;
        self.tick
    }

    /// Distinct edges registered in the buckets `e` passes through, into `cand`.
    fn gather(&mut self, e: u32) {
        let tick = self.next_tick();
        let (a, b) = self.end_pts(e);
        let mut cand = std::mem::take(&mut self.cand);
        cand.clear();
        let (eg, stamp) = (&self.eg, &mut self.stamp);
        eg.seg(a, b, |c| {
            for &f in &eg.cells[c] {
                if stamp[f as usize] != tick {
                    stamp[f as usize] = tick;
                    cand.push(f);
                }
            }
        });
        self.cand = cand;
    }

    fn mark_bad(&mut self, e: u32, up: bool) {
        let (a, b) = self.end_pts(e);
        let (eg, bad) = (&self.eg, &mut self.bad);
        eg.seg(a, b, |c| {
            if up {
                bad[c] += 1;
            } else {
                bad[c] -= 1;
            }
        });
    }

    fn bump(&mut self, e: u32, up: bool) {
        let k = &mut self.cross[e as usize];
        if up {
            *k += 1;
            if *k == 1 {
                self.mark_bad(e, true);
            }
        } else {
            *k -= 1;
            if *k == 0 {
                self.mark_bad(e, false);
            }
        }
    }

    /// Add (`up`) or remove the crossings of the edges at point `p`.
    fn count_at(&mut self, p: u32, up: bool) {
        for k in self.off[p as usize]..self.off[p as usize + 1] {
            let e = self.inc[k as usize];
            self.gather(e);
            for j in 0..self.cand.len() {
                let f = self.cand[j];
                let fe = self.ends[f as usize];
                if f == e || ((fe.0 == p || fe.1 == p) && f < e) {
                    continue;
                }
                if edges_cross(&self.pos, self.ends[e as usize], fe) {
                    self.bump(e, up);
                    self.bump(f, up);
                    if up {
                        self.total += 1;
                    } else {
                        self.total -= 1;
                    }
                }
            }
        }
    }

    fn register(&mut self, e: u32, add: bool) {
        let (a, b) = self.end_pts(e);
        let mut cells = Vec::new();
        self.eg.seg(a, b, |c| cells.push(c));
        for c in cells {
            if add {
                self.eg.cells[c].push(e);
            } else {
                self.eg.remove(c, e);
            }
        }
    }

    /// Everything from scratch.
    fn recount(&mut self) {
        for v in self.eg.cells.iter_mut().chain(self.pg.cells.iter_mut()) {
            v.clear();
        }
        self.bad.fill(0);
        self.cross.fill(0);
        self.total = 0;
        for e in 0..self.ends.len() as u32 {
            self.register(e, true);
        }
        for (i, &p) in self.pos.iter().enumerate() {
            let c = self.pg.of(p);
            self.pg.cells[c].push(i as u32);
        }
        for e in 0..self.ends.len() as u32 {
            self.gather(e);
            for j in 0..self.cand.len() {
                let f = self.cand[j];
                if f > e && edges_cross(&self.pos, self.ends[e as usize], self.ends[f as usize]) {
                    self.cross[e as usize] += 1;
                    self.cross[f as usize] += 1;
                    self.total += 1;
                }
            }
        }
        for e in 0..self.ends.len() as u32 {
            if self.cross[e as usize] > 0 {
                self.mark_bad(e, true);
            }
        }
    }

    fn snap(&self, x: f32, y: f32) -> Pt {
        let s = |v: f32| ((v * FP as f32).round() as i64).clamp(0, self.wf);
        (s(x), s(y))
    }

    fn point_at(&self, p: Pt) -> Option<u32> {
        self.pg.cells[self.pg.of(p)].iter().copied().find(|&i| self.pos[i as usize] == p)
    }

    /// The nearest point within the grab radius of (x, y).
    fn nearest(&self, x: f32, y: f32) -> Option<u32> {
        let r = ((0.6f32).max(14.0 / self.scale.get().max(1e-3)) * FP as f32) as i64;
        let (px, py) = ((x * FP as f32) as i64, (y * FP as f32) as i64);
        let mut best: Option<(i64, u32)> = None;
        self.pg.rect(px - r, py - r, px + r, py + r, |c| {
            for &i in &self.pg.cells[c] {
                let q = self.pos[i as usize];
                let d = (q.0 - px).pow(2) + (q.1 - py).pow(2);
                if d <= r * r && best.is_none_or(|b| (d, i) < b) {
                    best = Some((d, i));
                }
            }
        });
        best.map(|b| b.1)
    }
}

impl Rules for Tangle {
    type Move = TMove;

    fn size(&self) -> (f32, f32) {
        let w = (self.wf / FP) as f32;
        (w, w)
    }

    fn input(&mut self, input: &Input) -> Act<TMove> {
        match *input {
            Input::Down { x, y, button } if button != Button::Middle => {
                let Some(i) = self.nearest(x, y) else { return Act::None };
                let p = self.pos[i as usize];
                let grab = self.snap(x, y);
                self.drag = Some((i, p, (p.0 - grab.0, p.1 - grab.1)));
                Act::Redraw
            }
            Input::Drag { x, y, .. } => {
                let Some((i, at, d)) = self.drag else { return Act::None };
                let q = self.snap(x, y);
                let to = ((q.0 + d.0).clamp(0, self.wf), (q.1 + d.1).clamp(0, self.wf));
                if to == at {
                    return Act::None;
                }
                self.drag = Some((i, to, d));
                Act::Redraw
            }
            Input::Up { x, y, .. } => {
                let Some((i, _, d)) = self.drag.take() else { return Act::None };
                let q = self.snap(x, y);
                let to = ((q.0 + d.0).clamp(0, self.wf), (q.1 + d.1).clamp(0, self.wf));
                if to == self.pos[i as usize] || self.point_at(to).is_some() {
                    return Act::Redraw;
                }
                Act::Move(TMove::Point(i, to))
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: TMove) -> TMove {
        match mv {
            TMove::Point(i, to) => {
                let from = self.pos[i as usize];
                if from == to {
                    return TMove::Point(i, from);
                }
                self.count_at(i, false);
                for k in self.off[i as usize]..self.off[i as usize + 1] {
                    let e = self.inc[k as usize];
                    self.register(e, false);
                }
                let c = self.pg.of(from);
                self.pg.remove(c, i);
                self.pos[i as usize] = to;
                let c = self.pg.of(to);
                self.pg.cells[c].push(i);
                for k in self.off[i as usize]..self.off[i as usize + 1] {
                    let e = self.inc[k as usize];
                    self.register(e, true);
                }
                self.count_at(i, true);
                TMove::Point(i, from)
            }
            TMove::All(new) => {
                let old = std::mem::replace(&mut self.pos, new);
                self.recount();
                TMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.total == 0
    }

    fn solve_move(&self) -> TMove {
        TMove::All(self.sol.clone())
    }

    fn status(&self) -> String {
        match self.total {
            0 => "No crossings: untangled.".into(),
            1 => "1 crossing.".into(),
            k => format!("{k} crossings."),
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.scale.set(v.scale);
        let s = v.scale.max(1e-6);
        let w = (self.wf / FP) as f32;
        let f = FP as f32;
        c.rect(0.0, 0.0, w, w, t.cell);
        let thin = s < THIN_SCALE;
        let width = if thin { 0.0 } else { (2.0 / s).clamp(0.02, 0.1) };
        let radius = (7.0 / s).clamp(0.12, 0.3);
        let pad = radius.max(4.0 / s);
        let to_fp = |v: f32| (v * f) as i64;
        let (vx0, vy0, vx1, vy1) = (to_fp(v.x0 - pad), to_fp(v.y0 - pad), to_fp(v.x1 + pad), to_fp(v.y1 + pad));
        let unit = |p: Pt| (p.0 as f32 / f, p.1 as f32 / f);
        let dragged = self.drag.map(|d| d.0);
        let moving = |e: u32| {
            let (a, b) = self.ends[e as usize];
            dragged.is_some_and(|d| d == a || d == b)
        };

        if self.eg.g > 1 && s < FAR_SCALE {
            // One block per group of buckets: red where many registered
            // edges are crossed, pale red where a few are, grey where none.
            let bu = (self.eg.b / FP) as f32;
            let step = ((6.0 / (s * bu)).ceil() as usize).max(1);
            let g = self.eg.g;
            let (bx0, by0) = (self.eg.cell(vx0) / step * step, self.eg.cell(vy0) / step * step);
            let (bx1, by1) = (self.eg.cell(vx1), self.eg.cell(vy1));
            for by in (by0..=by1).step_by(step) {
                for bx in (bx0..=bx1).step_by(step) {
                    let (mut bad, mut all) = (0usize, 0usize);
                    for y in by..(by + step).min(g) {
                        for x in bx..(bx + step).min(g) {
                            bad += self.bad[y * g + x] as usize;
                            all += self.eg.cells[y * g + x].len();
                        }
                    }
                    let any = all > 0;
                    if any {
                        let (x0, y0) = (bx as f32 * bu, by as f32 * bu);
                        let side = step as f32 * bu;
                        let colour = match bad {
                            0 => t.ink_soft,
                            b if b * 4 >= all => t.err,
                            _ => t.err_bg,
                        };
                        c.rect(x0, y0, side.min(w - x0), side.min(w - y0), colour);
                    }
                }
            }
        } else {
            let mut ids: Vec<u32> = Vec::new();
            self.eg.rect(vx0, vy0, vx1, vy1, |k| ids.extend_from_slice(&self.eg.cells[k]));
            ids.sort_unstable();
            ids.dedup();
            for e in ids {
                if moving(e) {
                    continue;
                }
                let (a, b) = self.end_pts(e);
                if a.0.max(b.0) < vx0 || a.0.min(b.0) > vx1 || a.1.max(b.1) < vy0 || a.1.min(b.1) > vy1 {
                    continue;
                }
                let colour = if self.cross[e as usize] > 0 { t.err } else { t.ink };
                let ((x1, y1), (x2, y2)) = (unit(a), unit(b));
                c.line(x1, y1, x2, y2, width, colour);
            }
            let mut pts: Vec<u32> = Vec::new();
            self.pg.rect(vx0, vy0, vx1, vy1, |k| pts.extend_from_slice(&self.pg.cells[k]));
            pts.sort_unstable();
            for i in pts {
                let p = self.pos[i as usize];
                if Some(i) == dragged || p.0 < vx0 || p.0 > vx1 || p.1 < vy0 || p.1 > vy1 {
                    continue;
                }
                let (x, y) = unit(p);
                if thin {
                    let r = 1.5 / s;
                    c.rect(x - r, y - r, 2.0 * r, 2.0 * r, t.accent);
                } else {
                    c.disc(x, y, radius, t.accent);
                }
            }
        }

        if let Some((i, at, _)) = self.drag {
            let (x, y) = unit(at);
            for &e in self.edges_at(i) {
                let (a, b) = self.ends[e as usize];
                let other = if a == i { b } else { a };
                let (ox, oy) = unit(self.pos[other as usize]);
                c.line(x, y, ox, oy, width.max(1.5 / s), t.accent);
            }
            c.disc(x, y, radius.max(3.0 / s), t.good);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Button, Input};

    fn make(n: usize, seed: &str) -> Parts {
        let desc = crate::generate("untangle", &format!("n={n}"), seed).unwrap();
        decode(&desc).unwrap()
    }

    /// Independent count: every pair of edges, closed segments in i128,
    /// endpoints shared by index excused, plus every point lying on an edge it
    /// is not an end of.
    fn brute(ends: &[(u32, u32)], pos: &[Pt]) -> u64 {
        let cr = |o: Pt, a: Pt, b: Pt| -> i128 {
            (a.0 - o.0) as i128 * (b.1 - o.1) as i128 - (a.1 - o.1) as i128 * (b.0 - o.0) as i128
        };
        let on = |a: Pt, b: Pt, p: Pt| {
            cr(a, b, p) == 0 && p.0 >= a.0.min(b.0) && p.0 <= a.0.max(b.0) && p.1 >= a.1.min(b.1) && p.1 <= a.1.max(b.1)
        };
        let mut k = 0;
        for (i, &(a, b)) in ends.iter().enumerate() {
            for &(c, d) in &ends[i + 1..] {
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
                k += hit as u64;
            }
        }
        k
    }

    #[test]
    fn solutions_are_planar_and_starts_tangled() {
        for n in [4, 5, 6, 10, 15, 25, 50, 200, 400] {
            for seed in ["a", "b", "c", "d"] {
                let (ends, sol, start) = make(n, seed);
                assert_eq!(brute(&ends, &sol), 0, "n={n} {seed}: solution has crossings");
                // No point lies on an edge it does not end on.
                for (i, &p) in sol.iter().enumerate() {
                    for &(a, b) in &ends {
                        if a as usize != i && b as usize != i {
                            let (pa, pb) = (sol[a as usize], sol[b as usize]);
                            assert!(!(orient(pa, pb, p) == 0 && within(pa, pb, p)), "n={n}: point on a line");
                        }
                    }
                }
                let start_count = brute(&ends, &start);
                assert!(start_count > 0, "n={n} {seed}: starts untangled");
                assert_eq!(Tangle::new(ends.clone(), sol.clone(), start).total, start_count, "n={n}");
                if n >= 10 {
                    assert!(ends.len() >= n, "n={n}: only {} edges", ends.len());
                }
            }
        }
    }

    /// Move every point to its solution through `Game::input`; points whose
    /// target is still occupied wait for a later round.
    fn play_to_solution(n: usize, seed: &str) {
        let desc = crate::generate("untangle", &format!("n={n}"), seed).unwrap();
        let (_, sol, start) = decode(&desc).unwrap();
        let mut game = crate::load("untangle", &desc).unwrap();
        let mut pos = start.clone();
        let u = |v: i64| v as f32 / FP as f32;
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

    #[test]
    fn incremental_count_matches_scratch() {
        for (n, seed) in [(25, 1u64), (120, 2), (2000, 3)] {
            let (ends, sol, start) = make(n, &format!("inc{seed}"));
            let mut g = Tangle::new(ends.clone(), sol, start.clone());
            let start_cross = g.cross.clone();
            let mut rng = Rng::new(seed);
            let mut undo = Vec::new();
            for step in 0..300 {
                let i = rng.below(n) as u32;
                let to = match rng.below(3) {
                    // Onto another point's line: next to or onto a neighbour.
                    0 => {
                        let j = rng.below(n);
                        let p = g.pos[j];
                        (p.0 + rng.below(3) as i64 - 1, p.1)
                    }
                    1 => (rng.below(g.wf as usize + 1) as i64, rng.below(g.wf as usize + 1) as i64),
                    _ => {
                        let p = g.pos[i as usize];
                        (
                            (p.0 + rng.below(1025) as i64 - 512).clamp(0, g.wf),
                            (p.1 + rng.below(1025) as i64 - 512).clamp(0, g.wf),
                        )
                    }
                };
                if g.point_at(to).is_some() {
                    continue;
                }
                undo.push(g.apply(TMove::Point(i, to)));
                if step % 10 == 0 || n < 200 {
                    let mut fresh = Tangle::new(ends.clone(), Vec::new(), g.pos.clone());
                    fresh.sol = Vec::new();
                    assert_eq!(g.total, fresh.total, "n={n} step {step}");
                    assert_eq!(g.cross, fresh.cross, "n={n} step {step}");
                    assert_eq!(g.bad, fresh.bad, "n={n} step {step}");
                    if n < 200 {
                        assert_eq!(g.total, brute(&ends, &g.pos), "n={n} step {step}");
                    }
                }
            }
            while let Some(mv) = undo.pop() {
                g.apply(mv);
            }
            assert_eq!(g.pos, start);
            assert_eq!(g.cross, start_cross);
        }
    }

    #[test]
    fn largest_preset_is_quick() {
        let t = std::time::Instant::now();
        let desc = crate::generate("untangle", "n=200000", "big").unwrap();
        let made = t.elapsed();
        let t = std::time::Instant::now();
        let (ends, sol, start) = decode(&desc).unwrap();
        let mut g = Tangle::new(ends, sol, start);
        let load = t.elapsed();
        println!(
            "n=200000: generated in {made:.2?}, loaded in {load:.2?}, {} edges, {} crossings",
            g.ends.len(),
            g.total
        );
        assert!(g.total > 0);
        let t = std::time::Instant::now();
        for k in 0..1000u32 {
            let i = k * 197;
            let p = g.pos[i as usize];
            let to = ((p.0 + 300).min(g.wf), p.1);
            if g.point_at(to).is_none() {
                g.apply(TMove::Point(i, to));
            }
        }
        let moves = t.elapsed();
        println!("1000 moves in {moves:.2?}");
        assert!(moves.as_secs_f64() < 1.0, "moves too slow: {moves:?}");
    }
}
