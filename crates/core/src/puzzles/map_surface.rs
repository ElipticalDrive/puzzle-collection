//! Map Coloring on a surface with handles.
//!
//! The surface is a slab with holes, seen from above: a top face, which is the
//! board, and an underside of the same shape that nobody sees, joined cell to
//! cell along the board's edge and round every hole. A slab with g holes is a
//! surface of genus g. Both faces are lattices of squares here, the cells of
//! the underside numbered on from those of the top.
//!
//! Three things hold for every board:
//! - at an edge the region on top goes on underneath: a *rim* cell, one beside
//!   a hole or the board's edge, has the same region on both faces;
//! - every region is in one piece on the whole surface;
//! - regions that touch on the underside also touch on top, so what is drawn
//!   shows all neighbours.
//!
//! Generation:
//! 1. A [`Pattern`] of `c` regions that all touch each other on top, tiny and
//!    with both faces given, is stretched over the board. It has the least
//!    number of holes a surface needs for that many ([`PATTERNS`]), or a few
//!    more ([`ladder`]).
//!    Or forces lay it out, for roundish holes anywhere ([`by_forces`]).
//! 2. The holes get their outlines ([`erode`]; the forces' have theirs).
//! 3. Of each planted region only what it cannot do without is kept: one
//!    contact with each of the others, and ways from there to a rim, where its
//!    underside holds it together.
//! 4. Along the board's edge other regions are put in, nested like brackets
//!    ([`nest`]); they go round the edge too. Where three or more meet
//!    underneath, each pair of them also meets at the rim.
//! 5. All others get a cell on top, and everything grows until top is full.

use super::map::find;
use super::map_forces::laid_out;
use crate::Rng;
use std::ops::Range;

/// In place of a region: a hole.
pub(super) const HOLE: u32 = u32::MAX;
pub(super) const FREE: u32 = u32::MAX - 1;
/// The fewest colours that need a surface with a hole.
pub(super) const LEAST_COLOURS: usize = 5;
/// The least side of a pattern's cell on the board.
const LEAST_CELL: usize = 3;
/// The same where forces lay the pattern out and have little room.
const LEAST_LAID_OUT: usize = 2;
/// A hole in a [`Pattern`].
pub(super) const GAP: u8 = u8::MAX;

/// Regions that all touch each other, as small as they go: both faces of a
/// slab, holes marked [`GAP`] and a cell apart from each other and the edge.
#[derive(Clone)]
pub(super) struct Pattern {
    pub w: usize,
    pub h: usize,
    pub top: Vec<u8>,
    pub under: Vec<u8>,
}

/// Patterns with the least number of holes there can be, ⌈(c-3)(c-4)/12⌉, found
/// by a search: top and underside.
const PATTERNS: &[(usize, &str, &str)] = &[
    (
        7,
        "EEEBEFAAF EEBBAAAAF EEBDDGGAF DCBDDEGCF DCB...GCF DCBDDFGCC DCBBBBBCF CCCCCCCCC",
        "EEEBEFAAF EEEEEFFFF EDDDEEFGF DDDDDEGGF DBB...GFF DBDDDFFFC DDDDDFCFF CCCCCCCCC",
    ),
    (
        8,
        "DBFFFFGGGCCC DBFFGGGGGCCC DBFDGGGGCCCG DDDDBBAAACCC DDB..HAFFCCC DDB..HAF..GC DDBBDDAFHCGC DDBBBEEEHGGG DDDDCCEEEEGG",
        "DBFFFFGGGCCC DBFBFFGFGGGC DBBBBFFFGGGG DBBDBHHFFGGC DBB..HFFFCGC DBB..HHF..GC DBBBDDHHHCCC DDDDDCCCCCGG DDDDCCEEEEGG",
    ),
];

fn pattern(c: usize) -> Pattern {
    let Some((_, top, under)) = PATTERNS.iter().find(|p| p.0 == c) else { return ladder(c) };
    let read = |face: &str| -> Vec<u8> {
        face.bytes().filter(|b| *b != b' ').map(|b| if b == b'.' { GAP } else { b - b'A' }).collect()
    };
    let h = top.split(' ').count();
    let (top, under) = (read(top), read(under));
    Pattern { w: top.len() / h, h, top, under }
}

/// A pattern for any `c` from 5 up.
///
/// On top the regions are columns, 0 to c - 1 from left to right; underneath,
/// region i comes down from the top edge below its column and turns right into
/// a row, the rows being ordered from the bottom up. So on top, column j passes
/// over the rows of all i < j. The rows come up round the right edge, beside
/// column c - 1, and row 0 round the bottom edge, below all columns: these two
/// regions touch all others. The rest go in pairs. Where the rows of one pair
/// pass under the columns of another, a hole on the line between both rows and
/// both columns lets the rows come up, each beside both columns: all touches
/// between two pairs, for one hole.
fn ladder(c: usize) -> Pattern {
    let last = c as u8 - 1;
    let middle: Vec<u8> = (1..last).collect();
    let pairs: Vec<(u8, u8)> = middle.chunks(2).map(|p| (p[0], p[p.len() - 1])).collect();
    // Of each column and row its region; of each pair but the first its first
    // column, of each but the last the row with its holes.
    let (mut cols, mut first_col) = (vec![0], vec![0]);
    cols.extend([pairs[0].0, pairs[0].1]);
    for &(a, b) in &pairs[1..] {
        first_col.push(cols.len());
        cols.extend([a, a, b, b]);
    }
    cols.extend([last, last]);
    let (mut rows, mut hole_row) = (vec![last], vec![0; pairs.len()]);
    for (k, &(a, b)) in pairs.iter().enumerate().rev() {
        if k + 1 == pairs.len() {
            rows.push(b);
            if a != b {
                rows.push(a);
            }
        } else {
            hole_row[k] = rows.len() + 1;
            rows.extend([b, b, a]);
        }
    }
    rows.push(0);
    let (w, h) = (cols.len(), rows.len());
    let (mut top, mut under) = (Vec::new(), Vec::new());
    for (y, &row) in rows.iter().enumerate() {
        for (x, &col) in cols.iter().enumerate() {
            top.push(if x + 1 == w || y + 1 == h { row.min(col) } else { col });
            under.push(row.min(col));
        }
    }
    for low in 0..pairs.len() {
        for &x in &first_col[low + 1..] {
            let (a, b) = pairs[low];
            let i = hole_row[low] * w + x;
            for x in [i + 1, i + 2] {
                top[x - w] = b;
                top[x + w] = a;
                (top[x], under[x]) = (GAP, GAP);
            }
            (under[i], under[i + 3]) = (top[i], top[i + 3]);
        }
    }
    Pattern { w, h, top, under }
}

impl Pattern {
    /// Columns and rows swapped.
    fn turned(&self) -> Pattern {
        let turn = |face: &[u8]| (0..self.w * self.h).map(|i| face[i % self.h * self.w + i / self.h]).collect();
        Pattern { w: self.h, h: self.w, top: turn(&self.top), under: turn(&self.under) }
    }

    /// Left and right swapped.
    fn mirrored(&self) -> Pattern {
        let turn = |face: &[u8]| face.chunks(self.w).flat_map(|row| row.iter().rev().copied()).collect();
        Pattern { w: self.w, h: self.h, top: turn(&self.top), under: turn(&self.under) }
    }

    /// The holes as columns and rows.
    pub fn holes(&self) -> Vec<(Range<usize>, Range<usize>)> {
        let gap = |x: usize, y: usize| x < self.w && y < self.h && self.top[y * self.w + x] == GAP;
        let mut out = Vec::new();
        for y in 1..self.h {
            for x in 1..self.w {
                if gap(x, y) && !gap(x - 1, y) && !gap(x, y - 1) {
                    let (mut x1, mut y1) = (x, y);
                    while gap(x1, y) {
                        x1 += 1;
                    }
                    while gap(x, y1) {
                        y1 += 1;
                    }
                    out.push((x..x1, y..y1));
                }
            }
        }
        out
    }
}

/// The least sides of a board with `c` colours, the longer one first, with
/// its holes laid out by forces or in rows.
pub(super) fn least_sides(c: usize, forces: bool) -> (usize, usize) {
    let p = pattern(c);
    // Forces need two and a half cells for each of the pattern's to move anything.
    let side = |cells: usize| if forces { (5 * cells).div_ceil(2) } else { LEAST_CELL * cells };
    (side(p.w.max(p.h)), side(p.w.min(p.h)))
}

/// The most regions: one for every four cells.
pub(super) fn most_regions(w: usize, h: usize) -> usize {
    w * h / 4
}

/// Where each of the `parts` of a side of `length` begins, and its end.
fn lines(length: usize, parts: usize, least: usize, rng: &mut Rng) -> Vec<usize> {
    let shares: Vec<usize> = (0..parts).map(|_| 2 + rng.below(4)).collect();
    let (total, more) = (shares.iter().sum::<usize>(), length - least * parts);
    let mut sum = 0;
    let mut out = vec![0];
    for (k, share) in shares.iter().enumerate() {
        sum += share;
        out.push(least * (k + 1) + more * sum / total);
    }
    out
}

/// The cells beside cell `i` of a `w`×`h` face.
pub(super) fn beside(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let x = i % w;
    let sides =
        [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), i.checked_sub(w), Some(i + w).filter(|&j| j < w * h)];
    sides.into_iter().flatten()
}

/// Whether cell `i` is beside a hole or the board's edge.
pub(super) fn is_rim(face: &[u32], i: usize, w: usize, h: usize) -> bool {
    let mut sides = 0;
    beside(i, w, h).any(|j| {
        sides += 1;
        face[j] == HOLE
    }) || sides < 4
}

/// Give every free cell the region of a cell beside it, beginning from those
/// in `frontier`, but to no more than `most`.
fn spread(face: &mut [u32], (w, h): (usize, usize), mut frontier: Vec<u32>, mut most: usize, rng: &mut Rng) {
    while most > 0 && !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let (mut free, mut m) = ([0; 4], 0);
        for j in beside(i, w, h).filter(|&j| face[j] == FREE) {
            free[m] = j;
            m += 1;
        }
        if m == 0 {
            frontier.swap_remove(f);
            continue;
        }
        let j = free[rng.below(m)];
        face[j] = face[i];
        most -= 1;
        frontier.push(j as u32);
    }
}

/// A hole with an irregular outline in a `w`×`h` box: true where it is. Cells
/// are taken off the full box, corners rather than sides, always so that the
/// hole stays in one piece without one inside, and meets itself at no corner.
fn erode(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let mut hole = vec![true; w * h];
    let is = |hole: &[bool], x: i64, y: i64| {
        (0..w as i64).contains(&x) && (0..h as i64).contains(&y) && hole[y as usize * w + x as usize]
    };
    let mut left = (w * h / 4).min(w * h - 4);
    for _ in 0..3 * w * h {
        let i = rng.below(w * h);
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        if left == 0 || !hole[i] {
            continue;
        }
        let ring = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
        let ring = ring.map(|(dx, dy)| is(&hole, x + dx, y + dy));
        let open = [1, 3, 5, 7].into_iter().filter(|&k| !ring[k]).count();
        let turns = (0..8).filter(|&k| ring[k] != ring[(k + 1) % 8]).count();
        // Without this cell no square of four may have just two opposite ones.
        let pinched = [0, 2, 4, 6].into_iter().any(|k: usize| !ring[k] && ring[(k + 7) % 8] && ring[k + 1]);
        if turns == 2 && !pinched && (open == 2 || open == 1 && rng.below(6) == 0) {
            hole[i] = false;
            left -= 1;
        }
    }
    hole
}

/// The pattern for `c` colours, some way round in which its cells can be
/// `least` long on a `w`×`h` board.
fn some_way_round(w: usize, h: usize, c: usize, least: usize, rng: &mut Rng) -> Pattern {
    let mut p = pattern(c);
    let fits = |p: &Pattern| least * p.w <= w && least * p.h <= h;
    let turned = p.turned();
    if !fits(&p) || (fits(&turned) && rng.below(2) == 0) {
        p = turned;
    }
    for _ in 0..rng.below(4) {
        p = p.mirrored().turned();
        if !fits(&p) {
            p = p.turned();
        }
    }
    p
}

/// A [`Pattern`] as forces lay it out on a `w`×`h` board: its top and its
/// underside. Try after try is calmer; the last one is the pattern itself.
fn by_forces(w: usize, h: usize, c: usize, width: f64, rng: &mut Rng) -> (Vec<u32>, Vec<u32>) {
    const TRIES: usize = 12;
    let (long, short) = least_sides(c, false);
    let least = if w.max(h) >= long && w.min(h) >= short { LEAST_CELL } else { LEAST_LAID_OUT };
    for k in 0..TRIES {
        let p = some_way_round(w, h, c, least, rng);
        let (xs, ys) = (lines(w, p.w, least, rng), lines(h, p.h, least, rng));
        let Some((mut top, mut under)) = laid_out(&p, (&xs, &ys), width, k as f64 / TRIES as f64, rng) else {
            continue;
        };
        if settle(&mut top, &mut under, (w, h), c, true, rng) {
            return (top, under);
        }
    }
    stretched(w, h, c, least, None, rng).expect("a pattern holds together")
}

/// A [`Pattern`] on a `w`×`h` board, its cells at least `least` long: its top and its underside. The holes are
/// made to look well with regions `width` cells wide, and with irregular
/// outlines, or (`None`) fill their place in the pattern. `None` if a region
/// is not in one piece then, or no longer touches all others.
fn stretched(
    w: usize,
    h: usize,
    c: usize,
    least: usize,
    width: Option<f64>,
    rng: &mut Rng,
) -> Option<(Vec<u32>, Vec<u32>)> {
    let size = w * h;
    let p = some_way_round(w, h, c, least, rng);
    let (xs, ys) = (lines(w, p.w, least, rng), lines(h, p.h, least, rng));
    let (mut top, mut under) = (vec![FREE; size], vec![FREE; size]);
    for y in 0..p.h {
        for x in 0..p.w {
            if p.top[y * p.w + x] != GAP {
                for row in ys[y]..ys[y + 1] {
                    top[row * w + xs[x]..row * w + xs[x + 1]].fill(p.top[y * p.w + x] as u32);
                    under[row * w + xs[x]..row * w + xs[x + 1]].fill(p.under[y * p.w + x] as u32);
                }
            }
        }
    }

    // The holes, smaller than their place on boards with small regions; what
    // is left of it goes to the regions round it, on both faces alike.
    let mut frontier = Vec::new();
    let mut places = Vec::new();
    for (cols, rows) in p.holes() {
        let (x0, x1, y0, y1) = (xs[cols.start], xs[cols.end], ys[rows.start], ys[rows.end]);
        let mut side = |room: usize| {
            let most = (room as f64 * width.unwrap_or(0.0)).sqrt() * (1.5 + rng.below(100) as f64 / 100.0);
            if width.is_some() { (most as usize).clamp(LEAST_CELL, room) } else { room }
        };
        let (hw, hh) = (side(x1 - x0), side(y1 - y0));
        let (hx, hy) = (x0 + rng.below(x1 - x0 - hw + 1), y0 + rng.below(y1 - y0 - hh + 1));
        let hole = if width.is_some() { erode(hw, hh, rng) } else { vec![true; hw * hh] };
        for (k, _) in hole.into_iter().enumerate().filter(|(_, hole)| *hole) {
            top[(hy + k / hw) * w + hx + k % hw] = HOLE;
        }
        for x in x0..x1 {
            frontier.extend([(y0 - 1) * w + x, y1 * w + x].map(|i| i as u32));
        }
        for y in y0..y1 {
            frontier.extend([y * w + x0 - 1, y * w + x1].map(|i| i as u32));
        }
        places.push((x0..x1, y0..y1));
    }
    spread(&mut top, (w, h), frontier, size, rng);
    for (cols, rows) in places {
        for y in rows {
            under[y * w + cols.start..y * w + cols.end].copy_from_slice(&top[y * w + cols.start..y * w + cols.end]);
        }
    }
    settle(&mut top, &mut under, (w, h), c, false, rng).then_some((top, under))
}

/// Where a hole does not fill its place, a region's end underneath may no
/// longer reach it: such cells go to the regions round them. False if one
/// cannot be put right so, or two of the `c` regions do not touch on top.
/// Loose cells at a rim are only put right if asked to `mend` them.
fn settle(top: &mut [u32], under: &mut [u32], (w, h): (usize, usize), c: usize, mend: bool, rng: &mut Rng) -> bool {
    let size = w * h;
    // Until no cell moves: what is freed here may have joined other cells.
    for _ in 0..4 {
        // The parts regions are in: region, cells and whether there is a rim.
        let mut part = vec![FREE; 2 * size];
        let mut parts: Vec<(u32, usize, bool)> = Vec::new();
        let mut stack = Vec::new();
        for start in 0..2 * size {
            let region = if start < size { top[start] } else { under[start - size] };
            if region == HOLE || part[start] != FREE {
                continue;
            }
            let nth = parts.len() as u32;
            parts.push((region, 0, false));
            part[start] = nth;
            stack.push(start);
            while let Some(i) = stack.pop() {
                let (at, face) = (i % size, i / size);
                let rim = is_rim(top, at, w, h);
                parts[nth as usize].1 += 1;
                parts[nth as usize].2 |= rim;
                let over = rim.then_some(at + (1 - face) * size);
                for j in beside(at, w, h).map(|j| j + face * size).chain(over) {
                    let other = if j < size { top[j] } else { under[j - size] };
                    if other == region && part[j] == FREE {
                        part[j] = nth;
                        stack.push(j);
                    }
                }
            }
        }
        let mut main = vec![(0, 0); c];
        for (nth, &(region, cells, _)) in parts.iter().enumerate() {
            main[region as usize] = main[region as usize].max((cells, nth));
        }
        let loose = |part: u32| part != FREE && main[parts[part as usize].0 as usize].1 != part as usize;
        if parts.len() == c {
            let mut touch = vec![false; c * c];
            for i in 0..size {
                for j in beside(i, w, h).filter(|&j| top[i] != HOLE && top[j] != HOLE) {
                    touch[top[i] as usize * c + top[j] as usize] = true;
                }
            }
            return touch.iter().all(|t| *t);
        }
        let scraps: Vec<usize> = if (0..parts.len() as u32).any(|p| loose(p) && parts[p as usize].2) {
            if !mend {
                return false;
            }
            (0..size).filter(|&i| loose(part[i]) && is_rim(top, i, w, h)).collect()
        } else {
            Vec::new()
        };
        for (k, face) in [&mut *top, &mut *under].into_iter().enumerate() {
            let mut frontier = Vec::new();
            for i in (0..size).filter(|&i| loose(part[k * size + i])) {
                face[i] = FREE;
                frontier.extend(beside(i, w, h).filter(|&j| !loose(part[k * size + j])).map(|j| j as u32));
            }
            frontier.retain(|&j| face[j as usize] < FREE);
            spread(face, (w, h), frontier, size, rng);
        }
        for i in scraps {
            under[i] = top[i];
        }
    }
    false
}

/// Regions side by side along the board's edge: one has the cells `from..to`
/// there, `depth` deep underneath, but for those that a later one takes.
struct Wrap {
    from: usize,
    to: usize,
    depth: usize,
    region: u32,
}

/// Fill `from..to` of an edge with a region that comes up in several places,
/// and others between them, at most two side by side: these and the one round
/// them then meet in pairs at the rim. `m` cells are about what each takes.
/// Returns how deep it is, 0 if there was no region left.
fn nest(from: usize, to: usize, m: usize, regions: &mut Range<u32>, rng: &mut Rng, out: &mut Vec<Wrap>) -> usize {
    let Some(region) = regions.next() else { return 0 };
    let nth = out.len();
    out.push(Wrap { from, to, depth: 1, region });
    let stretch = |rng: &mut Rng| m / 2 + 1 + rng.below(m);
    let mut at = from + stretch(rng);
    let mut inside = 0;
    // One cell at least is left for the region's own end.
    while at + 1 + m / 2 < to && regions.start < regions.end {
        let end = (at + stretch(rng) * (1 + rng.below(5))).min(to - 1);
        let cut = if end - at > m && rng.below(3) == 0 { at + 1 + rng.below(end - at - 1) } else { end };
        inside = inside.max(nest(at, cut, m, regions, rng, out));
        if cut < end {
            inside = inside.max(nest(cut, end, m, regions, rng, out));
        }
        at = end + stretch(rng);
    }
    out[nth].depth = inside + 1;
    inside + 1
}

/// A map of at most `n` regions on a `w`×`h` slab, of which the first `c` all
/// touch each other: the cells of the top, then those of the underside, and
/// how many regions there are.
pub(super) fn grown(w: usize, h: usize, n: usize, c: usize, forces: bool, rng: &mut Rng) -> (Vec<u32>, usize) {
    let size = w * h;
    // About the width of a region.
    let width = (size as f64 / n as f64).sqrt();

    // With full holes, as the pattern has them, it always holds together.
    let (top, mut under) = if forces {
        by_forces(w, h, c, width, rng)
    } else {
        (0..8)
            .find_map(|_| stretched(w, h, c, LEAST_CELL, Some(width), rng))
            .or_else(|| stretched(w, h, c, LEAST_CELL, None, rng))
            .expect("a pattern holds together")
    };

    // One contact of each two planted regions, and the ways from there to a rim.
    let rim: Vec<u32> = (0..size).filter(|&i| top[i] != HOLE && is_rim(&top, i, w, h)).map(|i| i as u32).collect();
    let mut contacts = vec![(0usize, (0, 0)); c * c];
    for i in 0..size {
        for j in [i + 1, i + w] {
            if j >= size || (j == i + 1 && j.is_multiple_of(w)) || top[i] == top[j] || top[i] == HOLE || top[j] == HOLE
            {
                continue;
            }
            let (a, b) = (top[i].min(top[j]) as usize, top[i].max(top[j]) as usize);
            let (count, at) = &mut contacts[a * c + b];
            *count += 1;
            if rng.below(*count) == 0 {
                *at = (i, j);
            }
        }
    }
    let mut ends: Vec<(usize, usize)> = contacts.into_iter().filter(|c| c.0 > 0).map(|c| c.1).collect();
    // A region may be on top alone, with no rim: then they go to any cell of it.
    let mut goals = rim.clone();
    let mut has_goal = vec![false; c];
    rim.iter().for_each(|&i| has_goal[top[i as usize] as usize] = true);
    for i in (0..size).filter(|&i| top[i] != HOLE) {
        if !std::mem::replace(&mut has_goal[top[i] as usize], true) {
            goals.push(i as u32);
        }
    }
    let (ways, parts) = ways_to(&goals, &top, &under, (w, h), rng);
    // And of each region one way from part to part underneath, where it is
    // only on top that they hang together.
    let mut joined: Vec<u32> = (0..size as u32).collect();
    for i in 0..size {
        for j in [i + 1, i + w] {
            if j < size && (j == i + w || !j.is_multiple_of(w)) && top[i] == top[j] && top[i] != HOLE {
                let (a, b) = (find(&mut joined, parts[i]), find(&mut joined, parts[j]));
                if a != b {
                    joined[a as usize] = b;
                    ends.push((i, j));
                }
            }
        }
    }
    let mut keep = vec![false; size];
    for (i, j) in ends {
        for mut at in [i, j] {
            while !std::mem::replace(&mut keep[at], true) {
                at = ways[at] as usize;
            }
        }
    }
    drop((ways, parts, joined));

    // Rims and kept cells stay the planted regions', but for those that other
    // regions at the board's edge take.
    let mut out: Vec<u32> = top.iter().zip(&keep).map(|(&t, &k)| if k || t == HOLE { t } else { FREE }).collect();
    for &i in &rim {
        out[i as usize] = top[i as usize];
    }
    let others = c as u32..n as u32;
    let mut regions = c as u32..(c + (n - c) * 2 / 3) as u32;
    let m = (width.round() as usize).max(1);
    for side in 0..4 {
        let (length, across) = if side < 2 { (w, h) } else { (h, w) };
        // The cell at `i` along this edge, `d` cells from it.
        let cell = |i: usize, d: usize| match side {
            0 => d * w + i,
            1 => (h - 1 - d) * w + i,
            2 => i * w + d,
            _ => i * w + w - 1 - d,
        };
        let mut i = 1 + rng.below(m);
        while i + 1 < length && regions.start < regions.end {
            let own = under[cell(i - 1, 0)];
            let run = (i..length - 1).take_while(|&k| !keep[cell(k, 0)] && under[cell(k, 0)] == own).count();
            let mut long = run.min(1 + rng.below(12 * m));
            let mut placed = false;
            while long > 0 {
                let mut left = regions.clone();
                let mut wraps = Vec::new();
                let depth = nest(i, i + long, m, &mut left, rng, &mut wraps);
                // All round it stays the region's that it lies in, so that this stays in one piece.
                if depth + 1 < across / 2 && (i - 1..=i + long).all(|k| (0..=depth).all(|d| under[cell(k, d)] == own)) {
                    for wrap in wraps {
                        for k in wrap.from..wrap.to {
                            out[cell(k, 0)] = wrap.region;
                            for d in 0..wrap.depth {
                                under[cell(k, d)] = wrap.region;
                            }
                        }
                    }
                    regions = left;
                    placed = true;
                    break;
                }
                long /= 2;
            }
            i += if placed { long + 1 + rng.below(2 * m) } else { 1 + rng.below(m) };
        }
    }

    // The rest of the regions, anywhere on top.
    let mut free: Vec<u32> = (0..size).filter(|&i| out[i] == FREE).map(|i| i as u32).collect();
    let more = free.len().min((others.end - regions.start) as usize);
    for k in 0..more {
        let other = k + rng.below(free.len() - k);
        free.swap(k, other);
        out[free[k] as usize] = regions.start + k as u32;
    }
    let count = regions.start as usize + more;
    drop(free);
    // The planted regions begin with far more cells than the others, which get
    // a start before they grow too.
    let begun = |out: &[u32], least: u32| {
        (0..size).filter(|&i| (least..FREE).contains(&out[i])).map(|i| i as u32).collect::<Vec<u32>>()
    };
    let frontier = begun(&out, c as u32);
    let room = out.iter().filter(|r| **r == FREE).count();
    // In 64 bits: in WebAssembly a usize is too small for the product.
    let start = room as u64 * (count - c) as u64 / count as u64;
    spread(&mut out, (w, h), frontier, start as usize, rng);
    let frontier = begun(&out, 0);
    spread(&mut out, (w, h), frontier, size, rng);
    out.append(&mut under);
    (out, count)
}

/// Of each cell on top the next one on a way through its region to one of
/// `goals`, and the part its region has underneath there, named by a cell of it.
fn ways_to(goals: &[u32], top: &[u32], under: &[u32], (w, h): (usize, usize), rng: &mut Rng) -> (Vec<u32>, Vec<u32>) {
    let (mut ways, mut parts) = (vec![FREE; top.len()], vec![FREE; top.len()]);
    let mut stack = Vec::new();
    for start in (0..top.len()).filter(|&i| under[i] != HOLE) {
        if parts[start] == FREE {
            parts[start] = start as u32;
            stack.push(start);
        }
        while let Some(i) = stack.pop() {
            for j in beside(i, w, h).filter(|&j| under[j] == under[i]) {
                if parts[j] == FREE {
                    parts[j] = parts[i];
                    stack.push(j);
                }
            }
        }
    }
    // Underneath so far; on top it is the rim's, handed on along the ways.
    for &i in goals {
        ways[i as usize] = i;
    }
    let mut frontier = goals.to_vec();
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let mut free = beside(i, w, h).filter(|&j| ways[j] == FREE && top[j] == top[i]);
        let Some(first) = free.next() else {
            frontier.swap_remove(f);
            continue;
        };
        let j = free.fold(first, |j, k| if rng.below(2) == 0 { j } else { k });
        ways[j] = i as u32;
        parts[j] = parts[i];
        frontier.push(j as u32);
    }
    (ways, parts)
}

/// A piece of a region as it is seen on top.
pub(super) struct Piece {
    /// The cell its marks are drawn in, near its middle.
    pub cell: u32,
    pub region: u32,
    /// Regions seen in several pieces are numbered from 1; 0: this is all of it.
    pub name: u32,
}

/// The pieces of all regions on top, by their cells.
pub(super) fn pieces(top: &[u32], w: usize, h: usize, n: usize) -> Vec<Piece> {
    let mut seen = vec![false; top.len()];
    let mut out: Vec<Piece> = Vec::new();
    let mut count = vec![0u32; n];
    let mut cells = Vec::new();
    for start in 0..top.len() {
        if seen[start] || top[start] == HOLE {
            continue;
        }
        seen[start] = true;
        cells.clear();
        cells.push(start);
        let mut head = 0;
        while head < cells.len() {
            for j in beside(cells[head], w, h) {
                if top[j] == top[start] && !std::mem::replace(&mut seen[j], true) {
                    cells.push(j);
                }
            }
            head += 1;
        }
        let sum = cells.iter().fold((0u64, 0u64), |(x, y), i| (x + (i % w) as u64, y + (i / w) as u64));
        let (x, y) = ((sum.0 / cells.len() as u64) as usize, (sum.1 / cells.len() as u64) as usize);
        let far = |i: usize| (i % w).abs_diff(x).pow(2) + (i / w).abs_diff(y).pow(2);
        let cell = cells.iter().copied().min_by_key(|&i| far(i)).unwrap_or(start) as u32;
        count[top[start] as usize] += 1;
        out.push(Piece { cell, region: top[start], name: 0 });
    }
    let mut names = vec![0u32; n];
    let mut named = 0;
    for piece in &mut out {
        let r = piece.region as usize;
        if count[r] > 1 {
            if names[r] == 0 {
                named += 1;
                names[r] = named;
            }
            piece.name = names[r];
        }
    }
    out.sort_unstable_by_key(|p| p.cell);
    out
}

/// A, B, ... Z, AA, AB, ...: the name on each piece of a region.
pub(super) fn letters(mut name: u32) -> String {
    let mut out = Vec::new();
    while name > 0 {
        name -= 1;
        out.insert(0, (b'A' + (name % 26) as u8) as char);
        name /= 26;
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reader;
    use std::collections::HashSet;

    /// A description, read without the game's help.
    struct Slab {
        w: usize,
        h: usize,
        n: usize,
        top: Vec<u32>,
        under: Vec<u32>,
        sol: Vec<u8>,
    }

    fn read(desc: &[u8]) -> Slab {
        let mut r = Reader::new(desc);
        assert_eq!((r.var().unwrap(), r.var().unwrap()), (0, 1), "the mark of a surface");
        let mut next = || r.var().unwrap() as usize;
        let (w, h, _, n) = (next(), next(), next(), next());
        let face = |r: &mut Reader| {
            let mut cells = Vec::new();
            while cells.len() < w * h {
                let id = r.var().unwrap() as u32;
                let run = r.var().unwrap() as usize;
                cells.resize(cells.len() + run, if id as usize == n { HOLE } else { id });
            }
            assert_eq!(cells.len(), w * h);
            cells
        };
        let top = face(&mut r);
        let sol = r.take(n).unwrap().iter().map(|b| b & 0x7F).collect();
        let under = face(&mut r);
        Slab { w, h, n, top, under, sol }
    }

    /// The genus, from the corners, edges and cells of both faces glued at the rims.
    fn genus(s: &Slab) -> usize {
        let is = |x: usize, y: usize| x < s.w && y < s.h && s.top[y * s.w + x] != HOLE;
        let (mut corners, mut edges, mut cells) = (0i64, 0i64, 0i64);
        for y in 0..=s.h {
            for x in 0..=s.w {
                let (here, left, up) = (is(x, y), is(x.wrapping_sub(1), y), is(x, y.wrapping_sub(1)));
                let across = is(x.wrapping_sub(1), y.wrapping_sub(1));
                cells += 2 * here as i64;
                // An edge inside is there on both faces, one at a rim once.
                edges += (here as i64 + left as i64) + (here as i64 + up as i64);
                let round = [here, left, across, up];
                let sides = (0..4).filter(|&k| round[k] != round[(k + 1) % 4]).count();
                assert!(sides <= 2, "the rim meets itself at {x}, {y}");
                corners += match round.iter().filter(|r| **r).count() {
                    0 => 0,
                    4 => 2,
                    _ => 1,
                };
            }
        }
        let euler = corners - edges + cells;
        assert!(euler <= 2 && euler % 2 == 0);
        (1 - euler / 2) as usize
    }

    /// Whether `c` regions all touch each other, given all touching pairs.
    fn has_clique(c: usize, s: &Slab, touch: &HashSet<(u32, u32)>) -> bool {
        let mut near = vec![Vec::new(); s.n];
        for &(a, b) in touch {
            near[a as usize].push(b);
            near[b as usize].push(a);
        }
        // Those with the most neighbours first, one of each colour.
        let mut of = vec![Vec::new(); c];
        for r in (0..s.n).filter(|&r| near[r].len() + 1 >= c) {
            of[s.sol[r] as usize - 1].push(r as u32);
        }
        of.iter_mut().for_each(|o| o.sort_by_key(|&r| std::cmp::Reverse(near[r as usize].len())));
        of.sort_by_key(|o| o.len());
        fn go(of: &[Vec<u32>], chosen: &mut Vec<u32>, touch: &HashSet<(u32, u32)>) -> bool {
            let Some(options) = of.get(chosen.len()) else { return true };
            for &r in options {
                if chosen.iter().all(|&o| touch.contains(&(r.min(o), r.max(o)))) {
                    chosen.push(r);
                    if go(of, chosen, touch) {
                        return true;
                    }
                    chosen.pop();
                }
            }
            false
        }
        go(&of, &mut Vec::new(), touch)
    }

    /// All that holds for a map on a surface; returns its genus.
    fn check(desc: &[u8], c: usize, what: &str) -> usize {
        let s = read(desc);
        let size = s.w * s.h;
        // Both faces as one lattice: the underside's cells follow the top's.
        let cells: Vec<u32> = s.top.iter().chain(&s.under).copied().collect();
        let mut touch = [HashSet::new(), HashSet::new()];
        for i in 0..2 * size {
            let face = i / size;
            for j in beside(i % size, s.w, s.h).map(|j| j + face * size) {
                let (a, b) = (cells[i], cells[j]);
                if a < b && b != HOLE {
                    touch[face].insert((a, b));
                }
            }
        }
        let mut pieces = 0;
        let mut seen: Vec<bool> = cells.iter().map(|&r| r == HOLE).collect();
        for i in 0..size {
            assert_eq!(s.top[i] == HOLE, s.under[i] == HOLE, "{what}: the faces differ in shape");
            if s.top[i] != HOLE && is_rim(&s.top, i, s.w, s.h) {
                assert_eq!(s.top[i], s.under[i], "{what}: a region ends at the rim");
            }
        }
        for start in 0..2 * size {
            if std::mem::replace(&mut seen[start], true) {
                continue;
            }
            // Beginning on top, so each region has cells there.
            assert!(start < size, "{what}: region {} is hidden", cells[start]);
            pieces += 1;
            let mut stack = vec![start];
            while let Some(i) = stack.pop() {
                let (at, face) = (i % size, i / size);
                let over = is_rim(&s.top, at, s.w, s.h).then_some(at + (1 - face) * size);
                for j in beside(at, s.w, s.h).map(|j| j + face * size).chain(over) {
                    if cells[j] == cells[start] && !std::mem::replace(&mut seen[j], true) {
                        stack.push(j);
                    }
                }
            }
        }
        assert_eq!(pieces, s.n, "{what}: regions in pieces");
        let hidden: Vec<_> = touch[1].difference(&touch[0]).collect();
        assert!(hidden.is_empty(), "{what}: {hidden:?} touch only underneath");
        assert!(touch[0].iter().all(|&(a, b)| s.sol[a as usize] != s.sol[b as usize]), "{what}: not proper");
        assert!(has_clique(c, &s, &touch[0]), "{what}: fewer than {c} regions all touch each other");
        genus(&s)
    }

    fn least_genus(c: usize) -> usize {
        ((c - 3) * (c - 4)).div_ceil(12)
    }

    fn holes_for(c: usize) -> usize {
        if PATTERNS.iter().any(|p| p.0 == c) {
            least_genus(c)
        } else {
            let pairs = (c - 2).div_ceil(2);
            pairs * (pairs - 1) / 2
        }
    }

    /// Boards of all kinds with the holes laid out so.
    fn all_boards_hold(surface: &str, forces: bool) {
        for c in (5..=16).chain([21, 64]) {
            let (long, short) = least_sides(c, forces);
            for seed in 0..if c < 10 {
                40
            } else if c < 20 {
                10
            } else {
                2
            } {
                let (w, h) = match seed % 4 {
                    0 => (long, short),
                    1 => (short, long),
                    2 => (long + seed, 2 * short + 3 * seed),
                    _ => (2 * long, short + seed),
                };
                for n in [c, c + 7, w * h / 20, w * h / 8, w * h / 4] {
                    let n = n.max(c);
                    let params = format!("w={w},h={h},n={n},c={c},surface={surface}");
                    let what = format!("{params} seed {seed}");
                    let desc = crate::generate("map", &params, &seed.to_string()).unwrap();
                    let genus = check(&desc, c, &what);
                    assert_eq!(genus, holes_for(c), "{what}");
                    assert!(genus >= least_genus(c));
                    let s = read(&desc);
                    assert_eq!((s.w, s.h), (w, h), "{what}");
                    assert!(s.n <= n && s.n * 10 >= n * 9, "{what}: {} regions", s.n);
                    if n <= w * h / 8 {
                        assert_eq!(s.n, n, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn maps_on_surfaces_are_whole_show_all_touches_and_need_their_colours() {
        all_boards_hold("holes", false);
    }

    #[test]
    fn maps_laid_out_by_forces_are_whole_show_all_touches_and_need_their_colours() {
        all_boards_hold("round-holes", true);
    }

    /// What is left when forces find no way: it must hold on every board.
    #[test]
    fn patterns_hold_on_the_least_boards() {
        for c in 5..=64 {
            let (w, h) = least_sides(c, true);
            for seed in 0..4 {
                let (w, h) = if seed % 2 == 0 { (w, h) } else { (h, w) };
                assert!(stretched(w, h, c, LEAST_LAID_OUT, None, &mut Rng::new(seed)).is_some(), "c={c} seed {seed}");
            }
        }
    }

    #[test]
    fn patterns_are_maps_themselves() {
        for c in 5..=64 {
            let p = pattern(c);
            assert_eq!(p.holes().len(), holes_for(c), "c={c}");
            let at = |face: &[u8]| face.iter().map(|&r| if r == GAP { HOLE } else { r as u32 }).collect();
            let s = Slab { w: p.w, h: p.h, n: c, top: at(&p.top), under: at(&p.under), sol: (1..=c as u8).collect() };
            let mut out = crate::Writer::new();
            for v in [0, 1, s.w, s.h, c, c] {
                out.var(v as u64);
            }
            for (face, colours) in [(&s.top, &s.sol[..]), (&s.under, &[])] {
                for &r in face {
                    out.var(if r == HOLE { c as u64 } else { r as u64 });
                    out.var(1);
                }
                colours.iter().for_each(|&k| out.u8(k));
            }
            assert_eq!(check(&out.0, c, &format!("pattern {c}")), holes_for(c));
        }
    }

    #[test]
    fn pieces_have_letters() {
        assert_eq!([1, 26, 27, 52, 53, 703].map(letters), ["A", "Z", "AA", "AZ", "BA", "AAA"]);
    }
}
