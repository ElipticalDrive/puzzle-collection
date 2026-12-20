//! Star Battle: put `k` stars in every row, column and region of an n×n
//! grid so that no two stars touch, not even at a corner.
//!
//! Generation:
//! 1. Place the stars: one column per star from a shuffled multiset (`k` of
//!    each), then swap columns between stars until none touch.
//! 2. Grow one connected territory around every star until the grid is full,
//!    then join neighbouring territories into regions of `k`.
//! 3. Up to [`PROVE_LIMIT`], look for a second solution and move one of its
//!    stars into the neighbouring region, which rules it out and keeps the
//!    stored one, until a bounded search proves there is only one left.
//!
//! Every step before the proof is linear in the number of cells. Winning is by
//! the rules, so larger boards accept any valid arrangement.

use crate::cursor::{Cursor, Keyed};
use crate::draw;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct StarBattle;

const MIN_N: usize = 4;
const MAX_N: usize = 1000;
const MAX_K: usize = 4;

/// Largest side, per `k`, whose boards are proven to have one solution
/// (0 for none). Beyond these a proof rarely comes.
const PROVE_LIMIT: [usize; MAX_K] = [18, 12, 13, 0];
/// Search nodes one uniqueness check may visit.
const NODE_LIMIT: usize = 1000;

static SPEC: [ParamSpec; 2] = [
    ParamSpec::int("n", "Size", MIN_N as i64, MAX_N as i64, 8),
    ParamSpec::int("k", "Stars per line", 1, MAX_K as i64, 1),
];

/// The most stars a line of an `n`×`n` board is given.
fn most_stars(n: usize) -> usize {
    n / 4
}

impl Puzzle for StarBattle {
    fn id(&self) -> &'static str {
        "starbattle"
    }
    fn name(&self) -> &'static str {
        "Star Battle"
    }
    fn blurb(&self) -> &'static str {
        "Place stars so that every row, column and region holds the same number and no two touch."
    }
    fn help(&self) -> &'static str {
        "Every row, column and outlined region needs the same number of stars, and no two stars may touch, \
         not even diagonally. Click a cell to place or remove a star; right-click or right-drag to dot cells \
         that hold none. Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. There is exactly one solution with one star up to \
         18x18, two stars up to 12x12 and three stars up to 13x13; on other boards any arrangement that follows \
         the rules wins. A size under four times the stars per line lowers \
         the stars."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5, 1 star", "n=5,k=1"),
            ("6x6, 1 star", "n=6,k=1"),
            ("8x8, 1 star", "n=8,k=1"),
            ("10x10, 2 stars", "n=10,k=2"),
            ("14x14, 3 stars", "n=14,k=3"),
            ("25x25, 2 stars", "n=25,k=2"),
            ("60x60, 2 stars", "n=60,k=2"),
            ("200x200, 2 stars", "n=200,k=2"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("k", p.get("k").min(most_stars(p.usize("n")) as i64));
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn actual(&self, desc: &[u8], p: &Params) -> Params {
        let mut p = p.clone();
        let mut r = Reader::new(desc);
        if let (Ok(_), Ok(k)) = (r.range(MIN_N, MAX_N), r.range(1, MAX_K)) {
            p.set("k", k as i64);
        }
        p
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let n = p.usize("n");
        let board = build(n, p.usize("k").min(most_stars(n)), rng)?;
        let mut out = Writer::new();
        out.var(n as u64);
        out.var(board.k as u64);
        for &r in &board.region {
            out.var(r as u64);
        }
        let mut bits = vec![0u8; (n * n).div_ceil(8)];
        for (i, &s) in board.star.iter().enumerate() {
            bits[i / 8] |= (s as u8) << (i % 8);
        }
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let n = r.range(MIN_N, MAX_N)?;
        let k = r.range(1, MAX_K.min(n / 4))?;
        let mut region = Vec::with_capacity(n * n);
        for _ in 0..n * n {
            region.push(r.range(0, n - 1)? as u16);
        }
        let bits = r.take((n * n).div_ceil(8))?;
        let sol: Vec<bool> = (0..n * n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        let mut game = StarGame::new(n, k, region, sol);
        for i in 0..n * n {
            if game.sol[i] {
                game.set(i, STAR);
            }
        }
        if !game.solved() {
            return Err("puzzle description is corrupt".into());
        }
        for i in 0..n * n {
            game.set(i, EMPTY);
        }
        Ok(Session::boxed(game))
    }
}

struct Board {
    k: usize,
    region: Vec<u16>,
    star: Vec<bool>,
    /// Whether the solution was proven to be the only one.
    #[cfg_attr(not(test), allow(dead_code))]
    proven: bool,
}

fn build(n: usize, mut k: usize, rng: &mut Rng) -> Result<Board, String> {
    let mut spare = None;
    loop {
        // Very tight boards may defeat the placement; fewer stars then.
        for _ in 0..400 {
            let Some(star) = place(n, k, rng) else { continue };
            let proving = n <= PROVE_LIMIT[k - 1];
            let Some(mut region) = regions(n, k, &star, proving, rng) else { continue };
            if !proving {
                return Ok(Board { k, region, star, proven: false });
            }
            if make_unique(n, k, &mut region, &star, rng) {
                return Ok(Board { k, region, star, proven: true });
            }
            spare = Some(Board { k, region, star, proven: false });
        }
        if let Some(board) = spare.take() {
            return Ok(board);
        }
        if k == 1 {
            return Err("could not build a board of this size".into());
        }
        k -= 1;
    }
}

/// The (at most eight) cells around `i`.
fn around(n: usize, i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % n, i / n);
    (y.saturating_sub(1)..(y + 2).min(n))
        .flat_map(move |b| (x.saturating_sub(1)..(x + 2).min(n)).map(move |a| b * n + a))
        .filter(move |&j| j != i)
}

/// The (at most four) cells sharing a side with `i`.
fn beside(n: usize, i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % n, i / n);
    [(x > 0).then(|| i - 1), (x + 1 < n).then(|| i + 1), (y > 0).then(|| i - n), (y + 1 < n).then(|| i + n)]
        .into_iter()
        .flatten()
}

/// Random stars, `k` per row and column, none touching. Star `s` stays in row
/// `s / k`; columns are swapped between stars while that does not add touches.
fn place(n: usize, k: usize, rng: &mut Rng) -> Option<Vec<bool>> {
    let m = n * k;
    let mut col: Vec<usize> = (0..m).map(|s| s % n).collect();
    rng.shuffle(&mut col);
    let mut count = vec![0u8; n * n];
    for s in 0..m {
        count[s / k * n + col[s]] += 1;
    }
    let touches =
        |count: &[u8], i: usize| around(n, i).map(|j| count[j] as usize).sum::<usize>() + count[i] as usize - 1;
    let mut bad: Vec<usize> = (0..m).collect();
    let mut steps = 200 * m + 20_000;
    while !bad.is_empty() {
        let at = rng.below(bad.len());
        let a = bad[at];
        let ia = a / k * n + col[a];
        if touches(&count, ia) == 0 {
            bad.swap_remove(at);
            continue;
        }
        steps -= 1;
        if steps == 0 {
            return None;
        }
        let b = rng.below(m);
        if col[a] == col[b] || a / k == b / k {
            continue;
        }
        let ib = b / k * n + col[b];
        let (ja, jb) = (a / k * n + col[b], b / k * n + col[a]);
        let before = touches(&count, ia) + touches(&count, ib);
        count[ia] -= 1;
        count[ib] -= 1;
        count[ja] += 1;
        count[jb] += 1;
        let after = touches(&count, ja) + touches(&count, jb);
        // Now and then accept a worse swap, to leave dead ends.
        if after <= before || rng.below(1000) == 0 {
            col.swap(a, b);
            bad.push(b);
            // Whoever the moved stars now touch is rechecked through them.
        } else {
            count[ja] -= 1;
            count[jb] -= 1;
            count[ia] += 1;
            count[ib] += 1;
        }
    }
    // A worse swap can leave an unlisted neighbour touching a listed star,
    // but touching is mutual, so an empty list means none touch.
    let mut star = vec![false; n * n];
    for s in 0..m {
        star[s / k * n + col[s]] = true;
    }
    let clean = (0..n * n).all(|i| !star[i] || around(n, i).all(|j| !star[j]));
    (clean && star.iter().filter(|&&s| s).count() == m).then_some(star)
}

/// Cut the grid into `n` connected regions of `k` stars each.
fn regions(n: usize, k: usize, star: &[bool], uneven: bool, rng: &mut Rng) -> Option<Vec<u16>> {
    const FREE: u32 = u32::MAX;
    // One territory per star, grown at random until the grid is full.
    let mut land = vec![FREE; n * n];
    let mut frontier = Vec::new();
    let mut m = 0;
    for i in 0..n * n {
        if star[i] {
            land[i] = m;
            m += 1;
            frontier.push(i);
        }
    }
    while !frontier.is_empty() {
        crate::work::tick(1);
        let f = rng.below(frontier.len());
        let i = frontier[f];
        let mut free = [0; 4];
        let mut c = 0;
        for j in beside(n, i).filter(|&j| land[j] == FREE) {
            free[c] = j;
            c += 1;
        }
        if c == 0 {
            frontier.swap_remove(f);
            continue;
        }
        // Uneven growth, rates 1 to 1/8 by territory: regions of very
        // different sizes leave far fewer second solutions. Only for boards
        // to be proven, as on large ones it strands territories.
        if uneven && rng.below(8) >= 1 << (land[i] % 4) {
            continue;
        }
        let j = free[rng.below(c)];
        land[j] = land[i];
        frontier.push(j);
    }
    let m = m as usize;
    let mut near: Vec<Vec<u32>> = vec![Vec::new(); m];
    for i in 0..n * n {
        for j in beside(n, i) {
            let (a, b) = (land[i] as usize, land[j]);
            if a as u32 != b && !near[a].contains(&b) {
                near[a].push(b);
            }
        }
    }
    let group = join(&near, k, rng)?;
    // Group ids are not dense: dissolved groups leave gaps.
    let mut label = vec![u16::MAX; group.iter().max().map_or(0, |&g| g as usize + 1)];
    let mut next = 0;
    Some(
        land.iter()
            .map(|&t| {
                let g = group[t as usize] as usize;
                if label[g] == u16::MAX {
                    label[g] = next;
                    next += 1;
                }
                label[g]
            })
            .collect(),
    )
}

/// Partition a connected-neighbour graph into connected groups of `k`. A
/// group that gets stuck dissolves the groups around it and tries again.
fn join(near: &[Vec<u32>], k: usize, rng: &mut Rng) -> Option<Vec<u32>> {
    const FREE: u32 = u32::MAX;
    let m = near.len();
    let mut group = vec![FREE; m];
    let mut members: Vec<Vec<u32>> = Vec::new();
    let mut todo: Vec<u32> = (0..m as u32).collect();
    rng.shuffle(&mut todo);
    let room = |group: &[u32], v: u32| near[v as usize].iter().filter(|&&u| group[u as usize] == FREE).count();
    let mut steps = if m > 800 { 1000 } else { 40 } * m + 200;
    while let Some(v) = todo.pop() {
        if group[v as usize] != FREE {
            continue;
        }
        steps = steps.checked_sub(1)?;
        let id = members.len() as u32;
        group[v as usize] = id;
        let mut part = vec![v];
        while part.len() < k {
            crate::work::tick(1);
            // Take the most hemmed-in free neighbour, ties at random.
            let next = part
                .iter()
                .flat_map(|&p| &near[p as usize])
                .filter(|&&u| group[u as usize] == FREE)
                .map(|&u| (room(&group, u) * 1024 + rng.below(1024), u))
                .min();
            let Some((_, u)) = next else { break };
            group[u as usize] = id;
            part.push(u);
        }
        if part.len() == k {
            members.push(part);
            continue;
        }
        let around: Vec<u32> = part.iter().flat_map(|&p| near[p as usize].iter().copied()).collect();
        for &p in &part {
            group[p as usize] = FREE;
        }
        todo.extend_from_slice(&part);
        for u in around {
            let g = group[u as usize];
            if g != FREE {
                for p in std::mem::take(&mut members[g as usize]) {
                    group[p as usize] = FREE;
                    todo.push(p);
                }
            }
        }
        // The stuck territory goes first next time.
        let top = todo.len() - 1;
        todo.swap(rng.below(top + 1), top);
        todo.push(v);
    }
    Some(group)
}

// ---- Uniqueness -----------------------------------------------------------

/// Largest side the solver handles (a row is a `u32`).
const SOLVER_N: usize = 32;

#[derive(Clone, Copy)]
struct State {
    /// Cells still undecided, and cells holding a star, one bit mask per row.
    free: [u32; SOLVER_N],
    star: [u32; SOLVER_N],
}

struct Solver {
    n: usize,
    k: u32,
    /// Rows, then columns, then regions, each as `(row, mask)` pieces.
    units: Vec<Vec<(usize, u32)>>,
}

impl Solver {
    fn new(n: usize, k: usize, region: &[u16]) -> Solver {
        let all = u32::MAX >> (32 - n);
        let mut units: Vec<Vec<(usize, u32)>> = (0..n).map(|y| vec![(y, all)]).collect();
        units.extend((0..n).map(|x| (0..n).map(|y| (y, 1 << x)).collect()));
        let mut masks = vec![[0u32; SOLVER_N]; n];
        for (i, &r) in region.iter().enumerate() {
            masks[r as usize][i / n] |= 1 << (i % n);
        }
        units.extend(masks.iter().map(|m| (0..n).filter(|&y| m[y] != 0).map(|y| (y, m[y])).collect()));
        Solver { n, k: k as u32, units }
    }

    fn start(&self) -> State {
        let mut s = State { free: [0; SOLVER_N], star: [0; SOLVER_N] };
        s.free[..self.n].fill(u32::MAX >> (32 - self.n));
        s
    }

    fn put(&self, s: &mut State, x: usize, y: usize) {
        let b = 1u32 << x;
        let wide = b | b << 1 | b >> 1;
        s.star[y] |= b;
        for free in &mut s.free[y.saturating_sub(1)..(y + 2).min(self.n)] {
            *free &= !wide;
        }
    }

    /// An upper bound on the stars that still fit in a unit: one per 2×2
    /// block, for the best of the four ways to tile the grid.
    fn room(&self, s: &State, unit: &[(usize, u32)]) -> u32 {
        let mut best = u32::MAX;
        for (ox, oy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (mut total, mut band, mut seen) = (0, usize::MAX, 0u32);
            let blocks = |bits: u32| ((bits | bits >> 1) & (0x5555_5555u32)).count_ones();
            for &(y, mask) in unit {
                let here = (y + oy) / 2;
                if here != band {
                    total += blocks(seen);
                    (band, seen) = (here, 0);
                }
                seen |= (s.free[y] & mask) << ox;
            }
            best = best.min(total + blocks(seen));
        }
        best
    }

    /// Apply the deductions until nothing changes; false on a contradiction.
    fn settle(&self, s: &mut State) -> bool {
        loop {
            let mut changed = false;
            for unit in &self.units {
                crate::work::tick(unit.len());
                let (mut have, mut open) = (0, 0);
                for &(y, mask) in unit {
                    have += (s.star[y] & mask).count_ones();
                    open += (s.free[y] & mask).count_ones();
                }
                if have > self.k {
                    return false;
                }
                let need = self.k - have;
                if need == 0 {
                    if open > 0 {
                        unit.iter().for_each(|&(y, mask)| s.free[y] &= !mask);
                        changed = true;
                    }
                    continue;
                }
                let room = if open < need { open } else { self.room(s, unit) };
                if room < need {
                    return false;
                }
                if open == need {
                    for &(y, mask) in unit {
                        while s.free[y] & mask != 0 {
                            self.put(s, (s.free[y] & mask).trailing_zeros() as usize, y);
                        }
                    }
                    // Forced stars that touched each other leave the unit short.
                    changed = true;
                }
            }
            if !changed {
                match self.claims(s, false).and_then(|a| self.claims(s, true).map(|b| a || b)) {
                    None => return false,
                    Some(false) => return true,
                    Some(true) => {}
                }
            }
        }
    }

    /// For every band of adjacent rows (or columns): when the regions lying
    /// inside it need as many stars as the band, the band's other cells are
    /// empty; when the regions reaching into it need no more than the band,
    /// their cells outside are empty. `None` on a contradiction.
    fn claims(&self, s: &mut State, columns: bool) -> Option<bool> {
        let n = self.n;
        // Per region: stars needed, and which lines it has free cells in.
        let mut regions = [(0u32, 0u32); SOLVER_N];
        for (r, unit) in self.units[2 * n..].iter().enumerate() {
            let (mut have, mut lines) = (0, 0u32);
            for &(y, mask) in unit {
                have += (s.star[y] & mask).count_ones();
                let free = s.free[y] & mask;
                if columns {
                    lines |= free;
                } else if free != 0 {
                    lines |= 1 << y;
                }
            }
            regions[r] = (self.k.checked_sub(have)?, lines);
        }
        for a in 0..n {
            let (mut need, mut band) = (0, 0u32);
            for b in a..n {
                crate::work::tick(1);
                let line = &self.units[if columns { n + b } else { b }];
                let have: u32 = line.iter().map(|&(y, mask)| (s.star[y] & mask).count_ones()).sum();
                need += self.k.checked_sub(have)?;
                band |= 1 << b;
                if need == 0 {
                    continue;
                }
                let (mut inside, mut reach) = (0, 0);
                for &(want, lines) in &regions[..n] {
                    if want > 0 && lines & band != 0 {
                        reach += want;
                        if lines & !band == 0 {
                            inside += want;
                        }
                    }
                }
                if inside > need || reach < need {
                    return None;
                }
                if (inside == need) == (reach == need) {
                    continue;
                }
                let mut changed = false;
                for (r, &(want, lines)) in regions[..n].iter().enumerate() {
                    let cut = if want == 0 || lines & band == 0 {
                        0
                    } else if inside == need && lines & !band != 0 {
                        band
                    } else if reach == need && lines & !band != 0 {
                        !band
                    } else {
                        0
                    };
                    if cut == 0 {
                        continue;
                    }
                    for &(y, mask) in &self.units[2 * n + r] {
                        let gone = if columns {
                            mask & cut
                        } else if cut >> y & 1 != 0 {
                            mask
                        } else {
                            0
                        };
                        changed |= s.free[y] & gone != 0;
                        s.free[y] &= !gone;
                    }
                }
                // The region summaries are stale now: start over.
                if changed {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    /// The free cell to branch on: in the unit with the fewest spare cells.
    fn pick(&self, s: &State) -> Option<(usize, usize)> {
        let mut best = None;
        let mut spare = u32::MAX;
        for unit in &self.units {
            let (mut have, mut open) = (0, 0);
            for &(y, mask) in unit {
                have += (s.star[y] & mask).count_ones();
                open += (s.free[y] & mask).count_ones();
            }
            if open > 0 && open + have - self.k.min(open + have) < spare {
                spare = open + have - self.k.min(open + have);
                best = unit
                    .iter()
                    .find(|&&(y, m)| s.free[y] & m != 0)
                    .map(|&(y, m)| ((s.free[y] & m).trailing_zeros() as usize, y));
            }
        }
        best
    }

    /// Search for a solution other than `known`. `Ok(None)` proves there is
    /// none; `Err` means the node limit ran out.
    fn other(&self, known: &State, limit: usize) -> Result<Option<State>, ()> {
        let mut stack = vec![self.start()];
        let mut nodes = 0;
        while let Some(mut s) = stack.pop() {
            nodes += 1;
            if nodes > limit {
                return Err(());
            }
            if !self.settle(&mut s) {
                continue;
            }
            let Some((x, y)) = self.pick(&s) else {
                if s.star[..self.n] != known.star[..self.n] {
                    return Ok(Some(s));
                }
                continue;
            };
            let mut with = s;
            self.put(&mut with, x, y);
            s.free[y] &= !(1 << x);
            // Go away from the known solution first.
            if known.star[y] >> x & 1 != 0 {
                stack.push(with);
                stack.push(s);
            } else {
                stack.push(s);
                stack.push(with);
            }
        }
        Ok(None)
    }
}

/// Whether region `r` stays connected without cell `gone`.
fn holds_together(n: usize, region: &[u16], r: u16, gone: usize) -> bool {
    let size = region.iter().filter(|&&q| q == r).count() - 1;
    crate::work::tick(n * n);
    let Some(first) = (0..n * n).find(|&i| region[i] == r && i != gone) else { return false };
    let mut seen = vec![false; n * n];
    seen[first] = true;
    let mut stack = vec![first];
    let mut found = 0;
    while let Some(i) = stack.pop() {
        found += 1;
        for j in beside(n, i) {
            if !seen[j] && j != gone && region[j] == r {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    found == size
}

/// Reshape regions until `star` is their only solution.
fn make_unique(n: usize, k: usize, region: &mut [u16], star: &[bool], rng: &mut Rng) -> bool {
    let mut known = State { free: [0; SOLVER_N], star: [0; SOLVER_N] };
    for (i, &s) in star.iter().enumerate() {
        known.star[i / n] |= (s as u32) << (i % n);
    }
    let mut unsure = 0;
    for _ in 0..6 * n {
        let found = Solver::new(n, k, region).other(&known, NODE_LIMIT);
        // Cells that may change region: none of them holds a real star, and
        // those where the other solution has one rule that solution out.
        let cells: Vec<usize> = match found {
            Ok(None) => return true,
            Ok(Some(s)) => (0..n * n).filter(|&i| !star[i] && s.star[i / n] >> (i % n) & 1 != 0).collect(),
            Err(()) => {
                unsure += 1;
                if unsure > 3 * n {
                    return false;
                }
                // Reshape where the deductions get stuck.
                let solver = Solver::new(n, k, region);
                let mut s = solver.start();
                solver.settle(&mut s);
                (0..n * n).filter(|&i| !star[i] && s.free[i / n] >> (i % n) & 1 != 0).collect()
            }
        };
        let mut moves: Vec<(usize, u16)> = Vec::new();
        for &i in &cells {
            for j in beside(n, i) {
                if region[j] != region[i] {
                    moves.push((i, region[j]));
                }
            }
        }
        rng.shuffle(&mut moves);
        let Some(&(i, to)) = moves.iter().find(|&&(i, _)| holds_together(n, region, region[i], i)) else {
            return false;
        };
        region[i] = to;
    }
    false
}

// ---- Play ------------------------------------------------------------------

const EMPTY: u8 = 0;
const STAR: u8 = 1;
const DOT: u8 = 2;

struct StarGame {
    n: usize,
    k: usize,
    region: Vec<u16>,
    /// Tint of each region, an index into `PALETTE`.
    tint: Vec<u8>,
    sol: Vec<bool>,
    mark: Vec<u8>,
    /// Stars in each row, column and region (three runs of `n`).
    count: Vec<u16>,
    stars: usize,
    /// Rows, columns and regions not holding exactly `k`.
    wrong: usize,
    /// Pairs of touching stars.
    touching: usize,
    /// What the current right drag paints.
    stroke: u8,
    cursor: Cursor,
}

enum StarMove {
    Set(usize, u8),
    All(Vec<u8>),
}

impl StarGame {
    fn new(n: usize, k: usize, region: Vec<u16>, sol: Vec<bool>) -> StarGame {
        // Neighbouring regions get different tints where the palette allows.
        let mut near: Vec<Vec<u16>> = vec![Vec::new(); n];
        for i in 0..n * n {
            for j in beside(n, i) {
                let (a, b) = (region[i], region[j]);
                if a != b && !near[a as usize].contains(&b) {
                    near[a as usize].push(b);
                }
            }
        }
        let colours = PALETTE.len();
        let mut tint = vec![u8::MAX; n];
        for r in 0..n {
            let first = r * 5 % colours;
            tint[r] = (0..colours)
                .map(|c| ((first + c) % colours) as u8)
                .find(|&c| near[r].iter().all(|&q| tint[q as usize] != c))
                .unwrap_or(first as u8);
        }
        StarGame {
            n,
            k,
            region,
            tint,
            sol,
            mark: vec![EMPTY; n * n],
            count: vec![0; 3 * n],
            stars: 0,
            wrong: 3 * n,
            touching: 0,
            stroke: EMPTY,
            cursor: Cursor::new(n, n),
        }
    }

    fn units(&self, i: usize) -> [usize; 3] {
        [i / self.n, self.n + i % self.n, 2 * self.n + self.region[i] as usize]
    }

    fn set(&mut self, i: usize, to: u8) {
        let was = self.mark[i] == STAR;
        self.mark[i] = to;
        let is = to == STAR;
        if was == is {
            return;
        }
        let near = around(self.n, i).filter(|&j| self.mark[j] == STAR).count();
        if is {
            self.stars += 1;
            self.touching += near;
        } else {
            self.stars -= 1;
            self.touching -= near;
        }
        for u in self.units(i) {
            let old = self.count[u] as usize;
            let new = if is { old + 1 } else { old - 1 };
            self.wrong = self.wrong + (new != self.k) as usize - (old != self.k) as usize;
            self.count[u] = new as u16;
        }
    }

    fn click(&self, i: usize, button: Button) -> Act<StarMove> {
        let to = match button {
            Button::Left => {
                if self.mark[i] == STAR {
                    EMPTY
                } else {
                    STAR
                }
            }
            Button::Right => {
                if self.mark[i] == DOT {
                    EMPTY
                } else {
                    DOT
                }
            }
            Button::Middle => return Act::None,
        };
        Act::Move(StarMove::Set(i, to))
    }

    /// A star that breaks a rule.
    fn clashes(&self, i: usize) -> bool {
        self.units(i).iter().any(|&u| self.count[u] as usize > self.k)
            || around(self.n, i).any(|j| self.mark[j] == STAR)
    }
}

fn draw_star(c: &mut Canvas, x: f32, y: f32, colour: u32) {
    // The corners of a pentagon, joined every other one.
    const P: [(f32, f32); 5] = [(0.0, -1.0), (0.951, -0.309), (0.588, 0.809), (-0.588, 0.809), (-0.951, -0.309)];
    let r = 0.36;
    for i in 0..5 {
        let (a, b) = (P[i], P[(i + 2) % 5]);
        c.line(x + a.0 * r, y + a.1 * r, x + b.0 * r, y + b.1 * r, 0.08, colour);
    }
    c.disc(x, y, r * 0.42, colour);
}

impl Rules for StarGame {
    type Move = StarMove;

    /// The stars of its lines and region that have too many; those that touch
    /// it are drawn touching.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (n, i) = (self.n, y * self.n + x);
        if x >= n || y >= n || self.mark[i] != STAR {
            return Vec::new();
        }
        let [row, col, region] = self.units(i).map(|u| self.count[u] as usize > self.k);
        let mut cells = Vec::new();
        if row {
            cells.extend((0..n).map(|k| y * n + k));
        }
        if col {
            cells.extend((0..n).map(|k| k * n + x));
        }
        if region {
            let mut seen = std::collections::HashSet::from([i]);
            let mut next = vec![i];
            while let Some(j) = next.pop() {
                cells.push(j);
                let beside = around(n, j).filter(|&k| k % n == j % n || k / n == j / n);
                next.extend(beside.filter(|&k| self.region[k] == self.region[i] && seen.insert(k)));
            }
        }
        cells.into_iter().filter(|&j| self.mark[j] == STAR).map(|j| (j % n, j / n)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.n as f32, self.n as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<StarMove> {
        let n = self.n;
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, n, n);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                if let (Button::Right, &Act::Move(StarMove::Set(_, to))) = (button, &act) {
                    self.stroke = to;
                }
                act.or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, button: Button::Right } => match cell_at(x, y, n, n) {
                // A drag never removes a star.
                Some(i) if self.mark[i] != STAR && self.mark[i] != self.stroke => {
                    Act::Move(StarMove::Set(i, self.stroke))
                }
                _ => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &StarMove) -> Option<String> {
        let StarMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.n + 1, i % self.n + 1);
        let what = match s {
            STAR => "star",
            DOT => "dot",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i)))
    }

    fn apply(&mut self, mv: StarMove) -> StarMove {
        match mv {
            StarMove::Set(i, to) => {
                let old = self.mark[i];
                self.set(i, to);
                StarMove::Set(i, old)
            }
            StarMove::All(new) => {
                let old = self.mark.clone();
                for (i, &m) in new.iter().enumerate() {
                    self.set(i, m);
                }
                StarMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.wrong == 0 && self.touching == 0
    }

    fn solve_move(&self) -> StarMove {
        StarMove::All(self.sol.iter().map(|&s| if s { STAR } else { EMPTY }).collect())
    }

    fn solve_steps(&self) -> Option<Vec<StarMove>> {
        crate::game::cell_steps(&self.mark, |i, s| crate::game::mark(self.sol[i], s, STAR, EMPTY), StarMove::Set)
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} stars", self.stars, self.n * self.k);
        if self.touching > 0 {
            s.push_str(&format!(", {} touching pair{}", self.touching, if self.touching == 1 { "" } else { "s" }));
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        let (x0, y0, x1, y1, s) = v.cells(n, n);
        let tint = |i: usize| draw::tint(PALETTE[self.tint[self.region[i] as usize] as usize], t.cell, 56, 256);
        let flat = |i: usize| if s > 1 && self.mark[i] == STAR { t.accent } else { tint(i) };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = flat(y * n + x);
                let start = x;
                x += s;
                while x < x1 && flat(y * n + x) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(n) - start) as f32, s.min(n - y) as f32, colour);
            }
        }
        if s > 1 {
            c.frame(t, n, n);
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                match self.mark[i] {
                    STAR => {
                        let bad = self.clashes(i);
                        if bad {
                            c.rect(x as f32, y as f32, 1.0, 1.0, t.err_bg);
                        }
                        let colour = if bad { t.err } else { t.accent };
                        if v.scale >= 9.0 {
                            draw_star(c, cx, cy, colour);
                        } else {
                            c.disc(cx, cy, 0.4, colour);
                        }
                    }
                    DOT if v.scale >= 6.0 => c.disc(cx, cy, 0.09, t.ink_soft),
                    _ => {}
                }
            }
        }
        if v.scale >= 5.0 {
            for x in x0.max(1)..x1 {
                c.line(x as f32, y0 as f32, x as f32, y1 as f32, 0.0, t.grid);
            }
            for y in y0.max(1)..y1 {
                c.line(x0 as f32, y as f32, x1 as f32, y as f32, 0.0, t.grid);
            }
        }
        // Region borders, merged into runs, overshooting to square the corners.
        let (width, e) = (0.09, 0.045);
        for y in y0.max(1)..y1 {
            let split = |x: usize| self.region[(y - 1) * n + x] != self.region[y * n + x];
            let mut x = x0;
            while x < x1 {
                let start = x;
                while x < x1 && split(x) {
                    x += 1;
                }
                if x > start {
                    c.line(start as f32 - e, y as f32, x as f32 + e, y as f32, width, t.grid_bold);
                } else {
                    x += 1;
                }
            }
        }
        for x in x0.max(1)..x1 {
            let split = |y: usize| self.region[y * n + x - 1] != self.region[y * n + x];
            let mut y = y0;
            while y < y1 {
                let start = y;
                while y < y1 && split(y) {
                    y += 1;
                }
                if y > start {
                    c.line(x as f32, start as f32 - e, x as f32, y as f32 + e, width, t.grid_bold);
                } else {
                    y += 1;
                }
            }
        }
        c.frame(t, n, n);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "starbattle",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("n=8,k=2", 0x1f56eee1ac0dcdd0), ("n=6,k=1", 0x43016121ba03a465)],
            // A text over the cap and what is shown for it.
            &[("n=8,k=3", "n=8,k=2"), ("n=6,k=3", "n=6,k=1")],
        );
    }

    /// The rules, checked from scratch.
    fn check(n: usize, b: &Board) {
        let mut count = vec![0; 3 * n];
        for i in 0..n * n {
            if b.star[i] {
                assert!(around(n, i).all(|j| !b.star[j]), "stars touch");
                count[i / n] += 1;
                count[n + i % n] += 1;
                count[2 * n + b.region[i] as usize] += 1;
            }
        }
        assert!(count.iter().all(|&c| c == b.k), "wrong star count");
        for r in 0..n as u16 {
            assert!(connected(n, &b.region, r), "region {r} split");
        }
    }

    fn connected(n: usize, region: &[u16], r: u16) -> bool {
        let mut left: Vec<usize> = (0..n * n).filter(|&i| region[i] == r).collect();
        let Some(first) = left.pop() else { return false };
        let mut stack = vec![first];
        while let Some(i) = stack.pop() {
            for j in beside(n, i) {
                if let Some(at) = left.iter().position(|&q| q == j) {
                    left.swap_remove(at);
                    stack.push(j);
                }
            }
        }
        left.is_empty()
    }

    /// Count solutions row by row with no deductions at all, up to two.
    fn brute(n: usize, k: usize, region: &[u16], y: usize, above: u32, count: &mut [usize], found: &mut usize) {
        if y == n {
            *found += 1;
            return;
        }
        for row in 0..1u32 << n {
            if row.count_ones() as usize != k || row & row << 1 != 0 || row & (above | above << 1 | above >> 1) != 0 {
                continue;
            }
            let cells = || (0..n).filter(move |x| row >> x & 1 != 0);
            for x in cells() {
                count[x] += 1;
                count[n + region[y * n + x] as usize] += 1;
            }
            let left = n - y - 1;
            if cells().all(|x| count[x] <= k && count[n + region[y * n + x] as usize] <= k)
                && count[..n].iter().all(|&c| c + left.div_ceil(2) >= k)
                && *found < 2
            {
                brute(n, k, region, y + 1, row, count, found);
            }
            for x in cells() {
                count[x] -= 1;
                count[n + region[y * n + x] as usize] -= 1;
            }
        }
    }

    #[test]
    fn boards_obey_the_rules() {
        for (n, k) in [(4, 1), (7, 1), (8, 2), (12, 3), (14, 3), (16, 4), (25, 2), (40, 4), (60, 2)] {
            for seed in 0..3 {
                let b = build(n, k, &mut Rng::new(seed)).unwrap();
                assert_eq!(b.k, k, "n={n}");
                check(n, &b);
            }
        }
    }

    #[test]
    fn brute_force_agrees_on_uniqueness() {
        for (n, k) in [(5, 1), (6, 1), (8, 1), (9, 1), (9, 2), (10, 2)] {
            for seed in 0..5 {
                let b = build(n, k, &mut Rng::new(seed)).unwrap();
                assert!(b.proven, "n={n} k={k} seed {seed}");
                let mut found = 0;
                brute(n, b.k, &b.region, 0, 0, &mut vec![0; 2 * n], &mut found);
                assert_eq!(found, 1, "n={n} k={k} seed {seed}");
            }
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        let b = build(10, 2, &mut Rng::new(3)).unwrap();
        let desc = crate::generate("starbattle", "n=10,k=2", "t").unwrap();
        let mut game = crate::load("starbattle", &desc).unwrap();
        let mut r = Reader::new(&desc);
        let (n, _) = (r.var().unwrap() as usize, r.var().unwrap());
        for _ in 0..n * n {
            r.var().unwrap();
        }
        let bits = r.take((n * n).div_ceil(8)).unwrap();
        for i in 0..n * n {
            if bits[i / 8] >> (i % 8) & 1 != 0 {
                assert!(!game.solved());
                let (x, y) = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
                game.input(&Input::Down { x, y, button: Button::Left });
                game.input(&Input::Up { x, y, button: Button::Left });
            }
        }
        assert!(game.solved());
        assert_eq!(game.status(), "20 of 20 stars");
        check(10, &b);
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("starbattle", "", "keys").unwrap();
        let mut game = crate::load("starbattle", &desc).unwrap();
        let mut r = Reader::new(&desc);
        let (n, _) = (r.var().unwrap() as usize, r.var().unwrap());
        for _ in 0..n * n {
            r.var().unwrap();
        }
        let bits = r.take((n * n).div_ceil(8)).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in 0..n * n {
            let star = bits[i / 8] >> (i % 8) & 1 != 0;
            assert!(!game.solved() || !star);
            press_at(&mut *game, n, &mut at, i, if star { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn counters_follow_moves() {
        let b = build(6, 1, &mut Rng::new(1)).unwrap();
        let mut g = StarGame::new(6, 1, b.region, b.star);
        g.set(0, STAR);
        g.set(7, STAR);
        assert_eq!((g.stars, g.touching), (2, 1));
        assert!(g.clashes(0));
        g.set(7, DOT);
        g.set(0, EMPTY);
        assert_eq!((g.stars, g.touching, g.wrong), (0, 0, 18));
    }

    #[test]
    fn largest_board() {
        for k in 2..=4 {
            let (b, done) = crate::work::counted(|| build(200, k, &mut Rng::new(1)).unwrap());
            assert_eq!(b.k, k);
            check(200, &b);
            crate::work::within(done, 6, 200 * 200);
        }
    }
}
