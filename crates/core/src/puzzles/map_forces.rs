//! Where the holes and the planted regions of a Map Coloring board on a
//! surface lie, found by forces.
//!
//! A [`Pattern`] says what there is and what touches what on both faces; its
//! shape is not kept. Each of its cells is a body, and so is each hole. Bodies
//! that touch are joined by springs, holes push each other and the walls away,
//! and bodies at the board's edge slide along it ([`Bodies::settle`]). Then a hole
//! is cut round its body. What a region hangs together by is drawn along the
//! springs, on either face, and every other cell goes to the nearest one drawn
//! ([`laid_out`]).
//!
//! Springs also lie across the squares of four bodies, so the net resists being
//! sheared as it does being squeezed, and no step is taken that would turn one
//! of its triangles over: so it stays the same map, whatever the forces do.
//! Where a region is too narrow for the cells, the caller's check finds it.
//!
//! Only + - * / and square roots are used, which come out the same everywhere.

use super::map_relief::nearest;
use super::map_surface::{FREE, GAP, HOLE, Pattern, beside, is_rim};
use crate::Rng;

const SWEEPS: usize = 90;
/// The least radius of a hole, in cells.
const LEAST_RADIUS: f64 = 1.2;
/// The least height of a triangle between bodies, as a part of how far apart bodies are.
const LEAST_HEIGHT: f64 = 0.35;
/// The most a hole drifts in one sweep, as a part of how far apart bodies are.
const DRIFT: f64 = 0.12;
/// How much higher it is where a corner is a hole.
const HOLE_HEIGHT: f64 = 2.0;
/// The least height in cells: lines nearer to each other may take each other's cells.
const LEAST_WIDTH: f64 = 1.6;
const DIAGONAL: f64 = 1.414;
const NOBODY: u32 = u32::MAX;

type Point = (f64, f64);

/// A number from `from` up to `to`.
fn between(from: f64, to: f64, rng: &mut Rng) -> f64 {
    from + (to - from) * rng.below(1 << 20) as f64 / (1 << 20) as f64
}

fn distance(a: Point, b: Point) -> f64 {
    ((a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)).sqrt()
}

/// How far `p` is from the line from `a` to `b`.
fn from_line(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let part = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(0.01);
    let part = part.clamp(0.0, 1.0);
    distance(p, (a.0 + dx * part, a.1 + dy * part))
}

struct Spring {
    to: u32,
    /// How long it is at first, and how long it should be.
    was: f64,
    rest: f64,
}

struct Bodies {
    at: Vec<Point>,
    /// Whether it stays in its column, and in its row: at the walls.
    held: Vec<(bool, bool)>,
    /// The springs of body i are `springs[first[i]..first[i + 1]]`.
    springs: Vec<Spring>,
    first: Vec<usize>,
    /// The corners of the triangles round body i besides itself, turning right:
    /// `triangles[corners[i]..corners[i + 1]]`.
    triangles: Vec<(u32, u32)>,
    corners: Vec<usize>,
    /// The body of each cell of the pattern; all cells of a hole have one.
    of: Vec<u32>,
    /// The holes: the body, how far from it the bodies round it should be, and
    /// those beside it (without the ones at its corners).
    holes: Vec<(u32, f64, Vec<u32>)>,
    /// A push of its own for each hole, so that they leave their rows.
    drift: Vec<Point>,
}

impl Bodies {
    /// The bodies of a pattern on a `w`×`h` board where its columns and rows
    /// begin at `xs` and `ys`, at first. With `calm` from 0 to 1 the springs
    /// differ less.
    fn new(p: &Pattern, xs: &[usize], ys: &[usize], calm: f64, rng: &mut Rng) -> Bodies {
        let (w, h) = (xs[p.w] as f64, ys[p.h] as f64);
        let (mut of, mut at, mut held) = (vec![NOBODY; p.w * p.h], Vec::new(), Vec::new());
        let places = p.holes();
        for (cols, rows) in &places {
            for y in rows.clone() {
                of[y * p.w + cols.start..y * p.w + cols.end].fill(at.len() as u32);
            }
            at.push(((xs[cols.start] + xs[cols.end]) as f64 / 2.0, (ys[rows.start] + ys[rows.end]) as f64 / 2.0));
            held.push((false, false));
        }
        for i in (0..of.len()).filter(|&i| p.top[i] != GAP) {
            let (x, y) = (i % p.w, i / p.w);
            let middle = |lines: &[usize], k: usize, end: usize, length: f64| match k {
                0 => 0.5,
                _ if k + 1 == end => length - 0.5,
                _ => (lines[k] + lines[k + 1]) as f64 / 2.0,
            };
            of[i] = at.len() as u32;
            at.push((middle(xs, x, p.w, w), middle(ys, y, p.h, h)));
            held.push((x == 0 || x + 1 == p.w, y == 0 || y + 1 == p.h));
        }

        // Round holes the bodies need their room, elsewhere less.
        let mut near = vec![false; of.len()];
        for (cols, rows) in &places {
            for y in rows.start.saturating_sub(2)..(rows.end + 2).min(p.h) {
                near[y * p.w + cols.start.saturating_sub(2)..y * p.w + (cols.end + 2).min(p.w)].fill(true);
            }
        }
        let unit = (w * h / of.len() as f64).sqrt();
        let wild = 1.0 - calm;
        let stretch: Vec<f64> = of.iter().map(|_| between(1.0 - 0.3 * wild, 1.0 + 0.5 * wild, rng)).collect();
        let mut joined: Vec<(u32, u32, f64)> = Vec::new();
        for i in (0..of.len()).filter(|&i| p.top[i] != GAP) {
            let (x, y) = (i % p.w, i / p.w);
            // To the right and down, and across both ways.
            for (dx, dy, long) in [(1, 0, 1.0), (0, 1, 1.0), (1, 1, DIAGONAL), (p.w - 1, 0, DIAGONAL)] {
                let j = i + dy * p.w + dx;
                let fits = if dx == p.w - 1 { x > 0 && y + 1 < p.h } else { x + dx < p.w && y + dy < p.h };
                if fits && p.top[j] != GAP {
                    let room = if near[i] || near[j] { 1.0 } else { 0.45 };
                    joined.push((of[i], of[j], long * unit * room * (stretch[i] + stretch[j]) / 2.0));
                }
            }
        }
        let (w, h) = (p.w as i64, p.h as i64);
        let body = |x: i64, y: i64| {
            if (0..w).contains(&x) && (0..h).contains(&y) { of[(y * w + x) as usize] } else { NOBODY }
        };
        let (mut triangles, mut corners) = (Vec::new(), vec![0]);
        let mut round = |cells: &mut dyn Iterator<Item = (i64, i64)>, own: u32| {
            let cells: Vec<u32> = cells.map(|(x, y)| body(x, y)).collect();
            let pairs = cells.iter().zip(cells.iter().cycle().skip(1)).map(|(&a, &b)| (a, b));
            triangles.extend(pairs.filter(|&(a, b)| a != b && a != NOBODY && b != NOBODY && a != own && b != own));
            corners.push(triangles.len());
        };
        for (k, (cols, rows)) in places.iter().enumerate() {
            let (x0, x1) = (cols.start as i64 - 1, cols.end as i64);
            let (y0, y1) = (rows.start as i64 - 1, rows.end as i64);
            let (over, down) = ((x0..x1).map(|x| (x, y0)), (y0..y1).map(|y| (x1, y)));
            let (back, up) = ((x0 + 1..=x1).rev().map(|x| (x, y1)), (y0 + 1..=y1).rev().map(|y| (x0, y)));
            round(&mut over.chain(down).chain(back).chain(up), k as u32);
        }
        for i in (0..of.len()).filter(|&i| p.top[i] != GAP) {
            let (x, y) = ((i % p.w) as i64, (i / p.w) as i64);
            let ring = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
            round(&mut ring.iter().map(|&(dx, dy)| (x + dx, y + dy)), of[i]);
        }
        let far = DRIFT * unit * wild;
        let drift = places.iter().map(|_| (between(-far, far, rng), between(-far, far, rng))).collect();
        let mut holes = Vec::new();
        let mut sizes = vec![0.0; of.len()];
        for (cols, rows) in &places {
            let body = of[rows.start * p.w + cols.start];
            let size = unit * between(2.0 - 0.4 * wild, 2.0 + 1.2 * wild, rng);
            let mut beside = Vec::new();
            for y in rows.start - 1..=rows.end {
                for x in cols.start - 1..=cols.end {
                    let other = of[y * p.w + x];
                    if other != body {
                        joined.push((body, other, size));
                        sizes[y * p.w + x] = size;
                        if cols.contains(&x) || rows.contains(&y) {
                            beside.push(other);
                        }
                    }
                }
            }
            holes.push((body, size, beside));
        }
        // What lies round a hole is as long as its outline needs it.
        let cells: Vec<usize> = (0..of.len()).filter(|&i| p.top[i] != GAP).collect();
        for (a, b, rest) in &mut joined {
            if *a as usize >= places.len() {
                let [a, b] = [*a, *b].map(|b| sizes[cells[b as usize - places.len()]]);
                if a > 0.0 && b > 0.0 {
                    *rest = rest.max(0.6 * a.min(b));
                }
            }
        }
        let mut first = vec![0; at.len() + 1];
        for &(a, b, _) in &joined {
            first[a as usize + 1] += 1;
            first[b as usize + 1] += 1;
        }
        for i in 0..at.len() {
            first[i + 1] += first[i];
        }
        let mut next = first.clone();
        let mut springs: Vec<Spring> = (0..2 * joined.len()).map(|_| Spring { to: 0, was: 1.0, rest: 1.0 }).collect();
        for (a, b, rest) in joined {
            for (from, to) in [(a, b), (b, a)] {
                springs[next[from as usize]] = Spring { to, was: distance(at[a as usize], at[b as usize]), rest };
                next[from as usize] += 1;
            }
        }
        Bodies { at, held, springs, first, triangles, corners, of, holes, drift }
    }

    /// Let the forces move the bodies, on a board of this size; holes push with
    /// this `charge`.
    fn settle(&mut self, (w, h): Point, charge: f64) {
        let mut push = vec![(0.0, 0.0); self.holes.len()];
        // A hole takes those round it with it.
        let mut with = vec![NOBODY; self.at.len()];
        for k in 0..self.holes.len() {
            with[k] = k as u32;
            for s in &self.springs[self.first[k]..self.first[k + 1]] {
                with[s.to as usize] = k as u32;
            }
        }
        // How long springs are for what they should be, all in all.
        let mut usual = 1.0;
        let least = (LEAST_HEIGHT * (w * h / self.of.len() as f64).sqrt()).max(LEAST_WIDTH);
        for sweep in 0..SWEEPS {
            let mut lengths = 0.0;
            let grown = ((sweep + 1) as f64 / (SWEEPS / 2) as f64).min(1.0);
            if sweep % 4 == 0 {
                self.pushes((w, h), charge, &mut push);
            }
            for i in 0..self.at.len() {
                let here = self.at[i];
                let (mut x, mut y, mut sum) = (0.0, 0.0, 0.0);
                for s in &self.springs[self.first[i]..self.first[i + 1]] {
                    let there = self.at[s.to as usize];
                    let length = distance(here, there).max(0.01);
                    let rest = s.was + (s.rest - s.was) * grown;
                    lengths += length / rest;
                    // Where this spring alone would have the body; short ones are stiffer.
                    let (part, weight) = (rest * usual / length, 1.0 / rest);
                    x += weight * (there.0 + (here.0 - there.0) * part);
                    y += weight * (there.1 + (here.1 - there.1) * part);
                    sum += weight;
                }
                (x, y) = (x / sum, y / sum);
                if let Some(push) = push.get(with[i] as usize) {
                    (x, y) = (x + push.0, y + push.1);
                }
                let held = self.held[i];
                let (mut x, mut y) = (if held.0 { here.0 } else { x }, if held.1 { here.1 } else { y });
                for _ in 0..3 {
                    if self.may_go(i, (x, y), least) {
                        self.at[i] = (x, y);
                        break;
                    }
                    (x, y) = ((x + here.0) / 2.0, (y + here.1) / 2.0);
                }
            }
            usual = lengths / self.springs.len() as f64;
        }
    }

    /// Whether body i can go there without turning a triangle over, or making
    /// one lower that is under `least` high: regions need some width.
    fn may_go(&self, i: usize, to: Point, least: f64) -> bool {
        let here = self.at[i];
        self.triangles[self.corners[i]..self.corners[i + 1]].iter().all(|&corners| {
            let (a, b) = corners;
            let (a, b) = (self.at[a as usize], self.at[b as usize]);
            let square = |p: Point, q: Point| (p.0 - q.0) * (p.0 - q.0) + (p.1 - q.1) * (p.1 - q.1);
            let side = square(a, b);
            // Twice the area, and the square of the least height.
            let height = |o: Point| {
                let area = (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
                (area, area * area / side.max(square(a, o)).max(square(b, o)))
            };
            let (area, then) = height(to);
            // Beside a hole there must be room for it too.
            let holes = self.holes.len() as u32;
            let least =
                if (i as u32) < holes || corners.0 < holes || corners.1 < holes { HOLE_HEIGHT * least } else { least };
            area > 0.0 && (then >= least * least || then >= height(here).1)
        })
    }

    /// How far each hole is pushed by the others and by the walls, which push
    /// like holes as far behind them.
    fn pushes(&self, (w, h): Point, charge: f64, push: &mut [Point]) {
        let hole = |k: usize| (self.at[k], self.holes[k].1);
        for (k, push) in push.iter_mut().enumerate() {
            let ((x, y), size) = hole(k);
            let wall = |d: f64| charge * size * (size / d.max(size / 4.0)) / 4.0;
            *push = (wall(x) - wall(w - x), wall(y) - wall(h - y));
        }
        for k in 0..push.len() {
            for l in 0..k {
                let ((a, r), (b, s)) = (hole(k), hole(l));
                let (dx, dy, reach) = (a.0 - b.0, a.1 - b.1, r + s);
                let square = (dx * dx + dy * dy).max(reach * reach / 16.0);
                if square < 9.0 * reach * reach {
                    // Falls with the distance; along dx, dy.
                    let force = charge * reach * reach / square / 4.0;
                    push[k] = (push[k].0 + dx * force, push[k].1 + dy * force);
                    push[l] = (push[l].0 - dx * force, push[l].1 - dy * force);
                }
            }
        }
        for ((push, hole), drift) in push.iter_mut().zip(&self.holes).zip(&self.drift) {
            let part = (hole.1 * charge * 2.0 / distance(*push, (0.0, 0.0)).max(0.01)).min(1.0);
            *push = (push.0 * part + drift.0, push.1 * part + drift.1);
        }
    }
}

/// The cells of a roundish hole about `at`: those within `radius`, but for a
/// bulge to one side and a flattening. The outline does not meet itself.
fn outline(at: Point, radius: f64, w: usize, rng: &mut Rng) -> Vec<usize> {
    let (mut ex, mut ey) = (between(-1.0, 1.0, rng), between(-1.0, 1.0, rng));
    let length = (ex * ex + ey * ey).sqrt().max(0.01);
    (ex, ey) = (ex / length, ey / length);
    let (flat, bulge) = (between(0.0, 0.3, rng), between(-0.15, 0.15, rng));
    let cells = |round: bool| {
        let mut out = Vec::new();
        for y in (at.1 - radius).max(0.0) as usize..=(at.1 + radius) as usize {
            for x in (at.0 - radius).max(0.0) as usize..=((at.0 + radius) as usize).min(w - 1) {
                let (dx, dy) = (x as f64 + 0.5 - at.0, y as f64 + 0.5 - at.1);
                let d = (dx * dx + dy * dy).sqrt();
                // The cosine of the angle to the flattened direction.
                let c = (dx * ex + dy * ey) / d.max(0.01);
                let reach = if round { 1.0 } else { 1.0 - flat * c * c + bulge * (c * c * c - c) };
                if d < radius * reach.min(1.0) {
                    out.push(y * w + x);
                }
            }
        }
        out
    };
    if radius >= 2.5 {
        let hole = cells(false);
        if in_one_piece(&hole, w) {
            return hole;
        }
    }
    cells(true)
}

/// Whether a hole, its cells in order, is one piece that meets itself at no
/// corner and has nothing inside.
fn in_one_piece(hole: &[usize], w: usize) -> bool {
    let is = |i: usize| hole.binary_search(&i).is_ok();
    let Some(&start) = hole.first() else { return false };
    // Corners less edges plus cells: 1 for one piece with nothing inside.
    let mut count = 0i64;
    for &i in hole {
        let near = |dx: i64, dy: i64| is((i as i64 + dx + dy * w as i64) as usize);
        let (l, r, u, d) = (near(-1, 0), near(1, 0), near(0, -1), near(0, 1));
        let corners = [(l, u, near(-1, -1)), (r, u, near(1, -1)), (l, d, near(-1, 1)), (r, d, near(1, 1))];
        if corners.iter().any(|&(a, b, across)| across && !a && !b) {
            return false;
        }
        // In twelfths, as up to four cells share a corner and two an edge.
        count += 12;
        for side in [l, r, u, d] {
            count -= if side { 6 } else { 12 };
        }
        for (a, b, across) in corners {
            count += 12 / (1 + a as i64 + b as i64 + across as i64);
        }
    }
    let mut seen = vec![false; hole.len()];
    let mut stack = vec![start];
    seen[0] = true;
    let mut cells = 0;
    while let Some(i) = stack.pop() {
        cells += 1;
        for j in [i.wrapping_sub(1), i + 1, i.wrapping_sub(w), i + w] {
            if let Ok(k) = hole.binary_search(&j)
                && !std::mem::replace(&mut seen[k], true)
            {
                stack.push(j);
            }
        }
    }
    cells == hole.len() && count == 12
}

/// The top and the underside of a `w`×`h` board with the pattern `p`, for
/// regions about `width` cells wide; `xs` and `ys` are where its columns and
/// rows begin at first. The calmer (0 to 1), the surer it holds together:
/// that is for the caller to see. `None` if there is no room for the holes.
pub(super) fn laid_out(
    p: &Pattern,
    (xs, ys): (&[usize], &[usize]),
    width: f64,
    calm: f64,
    rng: &mut Rng,
) -> Option<(Vec<u32>, Vec<u32>)> {
    let (w, h) = (xs[p.w], ys[p.h]);
    let mut bodies = Bodies::new(p, xs, ys, calm, rng);
    bodies.settle((w as f64, h as f64), 0.03 * (1.0 - calm));
    let at = &bodies.at;

    // The room round each hole, up to the bodies about it, and its radius.
    let mut rooms = Vec::new();
    let mut radii = Vec::new();
    for k in 0..bodies.holes.len() {
        // To the lines between the bodies round it: regions may pass along these.
        let about = &bodies.triangles[bodies.corners[k]..bodies.corners[k + 1]];
        let room =
            about.iter().map(|&(a, b)| from_line(at[k], at[a as usize], at[b as usize])).fold(f64::MAX, f64::min);
        let wall = at[k].0.min(at[k].1).min(w as f64 - at[k].0).min(h as f64 - at[k].1);
        let most = (room - 1.0).min(wall - 1.6);
        let wanted = (room * width).sqrt() * between(0.8, 2.2, rng);
        radii.push(wanted.min(most).max(LEAST_RADIUS));
        rooms.push(room);
        if wall < LEAST_RADIUS + 1.6 {
            return None;
        }
    }
    for k in 0..radii.len() {
        for l in 0..k {
            let free = distance(at[k], at[l]) - 3.0;
            if radii[k] + radii[l] > free {
                let part = free / (radii[k] + radii[l]);
                radii[k] *= part;
                radii[l] *= part;
                if radii[k].min(radii[l]) < LEAST_RADIUS {
                    return None;
                }
            }
        }
    }

    let cell = |(x, y): Point| (y as usize).min(h - 1) * w + (x as usize).min(w - 1);
    let mut labels = vec![[FREE; 2]; at.len()];
    let joints = || {
        (0..p.w * p.h).filter(|&i| p.top[i] != GAP).flat_map(|i| {
            let next = [(i + 1) % p.w > 0, i + p.w < p.w * p.h];
            let next = [i + 1, i + p.w].into_iter().zip(next).filter(|&(j, there)| there && p.top[j] != GAP);
            next.map(move |(j, _)| (i, j)).map(|(i, j)| (bodies.of[i] as usize, bodies.of[j] as usize))
        })
    };
    // Of some cells the regions on both faces: first of the bodies' own.
    let mut drawn = vec![[FREE; 2]; w * h];
    for i in (0..bodies.of.len()).filter(|&i| p.top[i] != GAP) {
        let b = bodies.of[i] as usize;
        labels[b] = [p.top[i] as u32, p.under[i] as u32];
        drawn[cell(at[b])] = labels[b];
    }
    // Then those on the line from a to b, where there is none: for the faces
    // given a's, or b's from halfway on.
    let mut draw = |a: usize, b: usize, faces: [bool; 2], half: bool| {
        let (from, to) = (at[a], at[b]);
        let steps = (2.0 * distance(from, to)) as usize + 1;
        let mut last = cell(from);
        for k in 1..steps {
            let part = k as f64 / steps as f64;
            let c = cell((from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part));
            // Not across a corner: cells there do not touch.
            let between = if last % w != c % w && last / w != c / w { last / w * w + c % w } else { c };
            let of = if half && 2 * k >= steps { b } else { a };
            for c in [between, c] {
                for face in 0..2 {
                    if faces[face] && drawn[c][face] == FREE {
                        drawn[c][face] = labels[of][face];
                    }
                }
            }
            last = c;
        }
    };
    // What a region hangs together by on either face, also round a hole; then
    // what makes two of them touch.
    for (a, b) in joints() {
        let same = [0, 1].map(|f| labels[a][f] == labels[b][f]);
        draw(a, b, same, false);
    }
    for (hole, _, beside) in &bodies.holes {
        beside.iter().for_each(|&b| draw(b as usize, *hole as usize, [true; 2], false));
    }
    joints().for_each(|(a, b)| draw(a, b, [true; 2], true));
    let source: Vec<bool> = drawn.iter().map(|d| d[0] != FREE).collect();
    let near = nearest(w, h, &source);
    let (mut top, mut under): (Vec<u32>, Vec<u32>) = near.iter().map(|&c| drawn[c as usize].into()).unzip();

    // At the walls only the bodies there count.
    let mut sides = [const { Vec::new() }; 4];
    for (b, &(column, row)) in bodies.held.iter().enumerate() {
        let (x, y) = at[b];
        for (side, on, along) in
            [(0, row && y < 1.0, x), (1, row && y > 1.0, x), (2, column && x < 1.0, y), (3, column && x > 1.0, y)]
        {
            if on {
                sides[side].push((along, labels[b][0]));
            }
        }
    }
    for (side, mut on) in sides.into_iter().enumerate() {
        on.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut k = 0;
        for i in 0..if side < 2 { w } else { h } {
            let here = i as f64 + 0.5;
            while k + 1 < on.len() && on[k + 1].0 - here <= here - on[k].0 {
                k += 1;
            }
            let c = match side {
                0 => i,
                1 => (h - 1) * w + i,
                2 => i * w,
                _ => i * w + w - 1,
            };
            (top[c], under[c]) = (on[k].1, on[k].1);
        }
    }

    // Round a hole only those beside it, up to where they are.
    for (k, (_, _, beside)) in bodies.holes.iter().enumerate() {
        let hole = outline(at[k], radii[k], w, rng);
        let reach = (rooms[k] - 0.7).max(radii[k] + 1.0);
        let (x, y) = at[k];
        for cy in (y - reach).max(1.0) as usize..((y + reach) as usize + 1).min(h - 1) {
            for cx in (x - reach).max(1.0) as usize..((x + reach) as usize + 1).min(w - 1) {
                let here = (cx as f64 + 0.5, cy as f64 + 0.5);
                let away = distance(here, at[k]);
                // Lines drawn stay, but at the rim.
                let free = away < radii[k] + 1.0 || !source[cy * w + cx];
                if away < reach && free && top[cy * w + cx] != HOLE {
                    // The one in the direction nearest to this cell's.
                    let mut best = (f64::MIN, 0);
                    for &b in beside {
                        let to = at[b as usize];
                        let along = (to.0 - x) * (here.0 - x) + (to.1 - y) * (here.1 - y);
                        let straight = along / distance(to, at[k]);
                        if straight > best.0 {
                            best = (straight, labels[b as usize][0]);
                        }
                    }
                    (top[cy * w + cx], under[cy * w + cx]) = (best.1, best.1);
                }
            }
        }
        for i in hole {
            (top[i], under[i]) = (HOLE, HOLE);
        }
    }
    // Where the rooms of two holes meet, a rim may still have two regions.
    for i in 0..w * h {
        if top[i] != under[i] && is_rim(&top, i, w, h) {
            under[i] = top[i];
        }
    }
    // A cell at a rim that is cut off goes to the next one there.
    for i in 0..w * h {
        let alone = top[i] != HOLE && !beside(i, w, h).any(|j| top[j] == top[i] || under[j] == top[i]);
        if alone
            && is_rim(&top, i, w, h)
            && let Some(j) = beside(i, w, h).find(|&j| top[j] != HOLE && is_rim(&top, j, w, h))
        {
            (top[i], under[i]) = (top[j], top[j]);
        }
    }
    Some((top, under))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes_are_whole() {
        let w = 80;
        let mut rng = Rng::new(5);
        for _ in 0..3000 {
            let radius = between(LEAST_RADIUS, 30.0, &mut rng);
            let at = (40.0 + between(0.0, 1.0, &mut rng), 40.0 + between(0.0, 1.0, &mut rng));
            let hole = outline(at, radius, w, &mut rng);
            assert!(in_one_piece(&hole, w), "radius {radius} at {at:?}");
        }
        for (cells, whole) in [
            (vec![0, 1], true),
            (vec![0, 2], false),
            (vec![0, 81], false),
            (vec![0, 1, 2, 80, 82, 160, 161, 162], false),
        ] {
            let cells: Vec<usize> = cells.iter().map(|c| c + 165).collect();
            assert_eq!(in_one_piece(&cells, w), whole, "{cells:?}");
        }
    }
}
