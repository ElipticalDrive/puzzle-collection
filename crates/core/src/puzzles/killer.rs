//! Killer Sudoku: a sudoku with boxes of `bw`×`bh` cells and no given digits.
//! The grid is divided into cages that show the sum of their cells, and no
//! number repeats within a cage. The solution is unique.
//!
//! Generation:
//! 1. A full grid from a shifted pattern, shuffled.
//! 2. Random connected cages of 1 to 5 cells with no repeated digit.
//! 3. A solver (naked and hidden singles, naked pairs, the digit sets each
//!    cage sum allows, the "rule of 45" on units) must finish; on hard a
//!    bounded search may prove uniqueness instead (up to 16×16). Where it
//!    stalls, the largest cages with undecided cells are split and it starts
//!    again. A cage of one cell is in effect a given, so this always ends.
//! 4. Neighbouring cages are joined again wherever it still solves.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View, Writer,
};

pub struct Killer;

const MAX_BOX: usize = 5;
/// Cells in the largest cage, real or derived by the rule of 45.
const MAX_CAGE: usize = 5;
/// Largest side on which "hard" may rest on a search.
const SEARCH_LIMIT: usize = 16;
/// Guesses one uniqueness search may try.
const NODE_BUDGET: usize = 300;
/// Merges tried after splitting, times the cells of the board.
const MERGE_CELLS: usize = 400_000;
/// Smallest scale (pixels per cell) at which digits are drawn.
const TEXT_SCALE: f32 = 10.0;
/// Smallest scale at which cage outlines and sums are drawn.
const CAGE_SCALE: f32 = 14.0;
/// Smallest pencil mark text height in pixels.
const MARK_PIXELS: f32 = 6.0;
/// Distance of the cage outline from the cell edge.
const INSET: f32 = 0.09;
/// Width of the cage outline.
const OUTLINE: f32 = 0.04;
/// Left and top of the cage sum: just outside the outline, so that the sum
/// breaks its corner.
const SUM_AT: f32 = 0.05;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("bw", "Box width", 2, MAX_BOX as i64, 3),
    ParamSpec::int("bh", "Box height", 2, MAX_BOX as i64, 3),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
];

impl Puzzle for Killer {
    fn id(&self) -> &'static str {
        "killer"
    }
    fn name(&self) -> &'static str {
        "Killer Sudoku"
    }
    fn blurb(&self) -> &'static str {
        "Fill the grid like a sudoku so that every dashed cage adds up to its sum without repeating a number."
    }
    fn help(&self) -> &'static str {
        "Every row, column and box holds each number once; the numbers in a dashed cage add up to the small \
         sum and do not repeat. Pick a number in the toolbar (or press its key, 1-9; 0 erases), then click a \
         cell to write it; click it again, or right-click, to clear. Pencil (or P) switches clicks to small \
         marks. Clashing numbers and the sums of wrong full cages turn red. Every puzzle has exactly one \
         solution; hard ones may need trial and error up to 16x16."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4x4", "bw=2,bh=2,diff=easy"),
            ("6x6", "bw=3,bh=2,diff=easy"),
            ("9x9, easy", "bw=3,bh=3,diff=easy"),
            ("9x9, hard", "bw=3,bh=3,diff=hard"),
            ("12x12", "bw=4,bh=3,diff=easy"),
            ("16x16", "bw=4,bh=4,diff=easy"),
            ("25x25", "bw=5,bh=5,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (bw, bh, hard) = (p.usize("bw"), p.usize("bh"), p.get("diff") == 1);
        let (sol, cage) = build(bw, bh, hard, rng);
        let mut out = Writer::new();
        out.var(bw as u64);
        out.var(bh as u64);
        out.bytes(&sol);
        for &k in &cage {
            out.var(k as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let corrupt = || String::from("puzzle description is corrupt");
        let mut r = Reader::new(desc);
        let bw = r.range(2, MAX_BOX)?;
        let bh = r.range(2, MAX_BOX)?;
        let n = bw * bh;
        let sol = r.take(n * n)?.to_vec();
        let mut used = vec![0u32; 3 * n];
        for (i, &v) in sol.iter().enumerate() {
            if v == 0 || v as usize > n {
                return Err(corrupt());
            }
            for u in units(bw, bh, i) {
                if used[u] & (1 << v) != 0 {
                    return Err(corrupt());
                }
                used[u] |= 1 << v;
            }
        }
        // Cages are numbered in the order of their first cells.
        let mut cage = Vec::with_capacity(n * n);
        let mut cages: Vec<Vec<u16>> = Vec::new();
        for i in 0..n * n {
            let k = r.range(0, cages.len())?;
            if k == cages.len() {
                cages.push(Vec::new());
            }
            if cages[k].iter().any(|&j| sol[j as usize] == sol[i]) {
                return Err(corrupt());
            }
            cages[k].push(i as u16);
            cage.push(k as u16);
        }
        let sum = cages.iter().map(|c| c.iter().map(|&i| sol[i as usize] as u16).sum()).collect();
        let bad = vec![false; cages.len()];
        Ok(Session::boxed(KillerGame {
            n,
            bw,
            bh,
            sol,
            cage,
            cages,
            sum,
            val: vec![0; n * n],
            marks: vec![0; n * n],
            cnt: vec![0; 3 * n * n],
            bad,
            empty: n * n,
            dups: 0,
            bad_cages: 0,
            tool: 0,
            pencil: false,
        }))
    }
}

/// The row, column and box of cell `i`, numbered `0..3n` in that order.
fn units(bw: usize, bh: usize, i: usize) -> [usize; 3] {
    let n = bw * bh;
    let (r, c) = (i / n, i % n);
    [r, n + c, 2 * n + (r / bh) * bh + c / bw]
}

/// A full valid grid, as values 1..=n in row-major order.
fn full_grid(bw: usize, bh: usize, rng: &mut Rng) -> Vec<u8> {
    let n = bw * bh;
    // Lines in shuffled groups, each group shuffled inside.
    let order = |groups: usize, size: usize, rng: &mut Rng| -> Vec<usize> {
        let mut g: Vec<usize> = (0..groups).collect();
        rng.shuffle(&mut g);
        let mut out = Vec::with_capacity(n);
        for band in g {
            let at = out.len();
            out.extend((0..size).map(|i| band * size + i));
            rng.shuffle(&mut out[at..]);
        }
        out
    };
    let rows = order(bw, bh, rng);
    let cols = order(bh, bw, rng);
    let mut digits: Vec<u8> = (1..=n as u8).collect();
    rng.shuffle(&mut digits);
    rows.iter()
        .flat_map(|&r| cols.iter().map(move |&c| (r, c)))
        .map(|(r, c)| digits[(bw * (r % bh) + r / bh + c) % n])
        .collect()
}

/// The orthogonal neighbours of cell `i` on an n×n grid.
fn neighbours(n: usize, i: usize) -> impl Iterator<Item = usize> {
    let (r, c) = (i / n, i % n);
    [(r > 0).then(|| i - n), (c > 0).then(|| i - 1), (c + 1 < n).then(|| i + 1), (r + 1 < n).then(|| i + n)]
        .into_iter()
        .flatten()
}

/// Random connected cages without repeated digits.
fn random_cages(n: usize, sol: &[u8], rng: &mut Rng) -> Vec<Vec<u16>> {
    let mut of = vec![usize::MAX; n * n];
    let mut cages: Vec<Vec<u16>> = Vec::new();
    let mut order: Vec<usize> = (0..n * n).collect();
    rng.shuffle(&mut order);
    for &start in &order {
        if of[start] != usize::MAX {
            continue;
        }
        let want = match rng.below(100) {
            0..40 => 2,
            40..75 => 3,
            75..93 => 4,
            _ => MAX_CAGE,
        };
        let k = cages.len();
        let mut cells = vec![start as u16];
        let mut digits = 1u32 << sol[start];
        of[start] = k;
        while cells.len() < want {
            let front: Vec<usize> = cells
                .iter()
                .flat_map(|&i| neighbours(n, i as usize))
                .filter(|&j| of[j] == usize::MAX && digits & (1 << sol[j]) == 0)
                .collect();
            if front.is_empty() {
                break;
            }
            let j = front[rng.below(front.len())];
            of[j] = k;
            digits |= 1 << sol[j];
            cells.push(j as u16);
        }
        cages.push(cells);
    }
    // Most cells left alone join a small neighbouring cage.
    for k in 0..cages.len() {
        if cages[k].len() != 1 || rng.below(10) == 0 {
            continue;
        }
        let i = cages[k][0] as usize;
        let host = neighbours(n, i).map(|j| of[j]).find(|&h| {
            h != k && !cages[h].is_empty() && cages[h].len() < 4 && cages[h].iter().all(|&c| sol[c as usize] != sol[i])
        });
        if let Some(h) = host {
            cages[h].push(i as u16);
            of[i] = h;
            cages[k].clear();
        }
    }
    cages.retain(|c| !c.is_empty());
    cages
}

/// Cut a cage in two connected parts, as even as its spanning tree allows.
fn split(n: usize, cells: &[u16]) -> (Vec<u16>, Vec<u16>) {
    let mut order = vec![cells[0]];
    let mut parent = vec![0];
    let mut at = 0;
    while at < order.len() {
        for j in neighbours(n, order[at] as usize) {
            let j = j as u16;
            if cells.contains(&j) && !order.contains(&j) {
                order.push(j);
                parent.push(at);
            }
        }
        at += 1;
    }
    let mut size = vec![1usize; order.len()];
    for k in (1..order.len()).rev() {
        size[parent[k]] += size[k];
    }
    let cut = (1..order.len()).max_by_key(|&k| size[k].min(order.len() - size[k])).unwrap();
    let mut below = vec![false; order.len()];
    for k in 1..order.len() {
        below[k] = k == cut || below[parent[k]];
    }
    let part = |side: bool| order.iter().zip(&below).filter(|&(_, &b)| b == side).map(|(&c, _)| c).collect();
    (part(false), part(true))
}

/// For every cage size and sum, the sets of distinct digits (bit d-1 for d).
struct Combos(Vec<Vec<u32>>);

impl Combos {
    fn new(n: usize) -> Combos {
        let width = MAX_CAGE * n + 1;
        let mut table = vec![Vec::new(); (MAX_CAGE + 1) * width];
        let mut stack = vec![(0u32, 0usize, 0usize, 0usize)];
        while let Some((mask, size, sum, last)) = stack.pop() {
            table[size * width + sum].push(mask);
            if size < MAX_CAGE {
                stack.extend((last + 1..=n).map(|d| (mask | 1 << (d - 1), size + 1, sum + d, d)));
            }
        }
        Combos(table)
    }

    fn get(&self, n: usize, size: usize, sum: usize) -> &[u32] {
        let width = MAX_CAGE * n + 1;
        if sum < width { &self.0[size * width + sum] } else { &[] }
    }
}

/// Cells holding distinct digits with a known sum: a cage, or what the rule
/// of 45 says about some cells of the grid.
#[derive(Clone, Copy)]
struct Sum {
    cells: [u16; MAX_CAGE],
    len: u8,
    total: u16,
}

impl Sum {
    fn new(cells: &[u16], total: usize) -> Sum {
        let mut s = Sum { cells: [0; MAX_CAGE], len: cells.len() as u8, total: total as u16 };
        s.cells[..cells.len()].copy_from_slice(cells);
        s
    }
    fn cells(&self) -> &[u16] {
        &self.cells[..self.len as usize]
    }
}

struct Solver<'a> {
    n: usize,
    combos: &'a Combos,
    /// The units of each cell.
    of: Vec<[usize; 3]>,
    /// The cells of each unit.
    unit: Vec<Vec<u16>>,
    sums: Vec<Sum>,
    /// The sums each cell is part of.
    in_sums: Vec<Vec<u32>>,
}

/// Candidates, and what has to be looked at again.
struct Work {
    cand: Vec<u32>,
    singles: Vec<u16>,
    dirty_unit: Vec<bool>,
    dirty_sum: Vec<bool>,
    /// Units are `0..3n`, sums follow.
    queue: Vec<u32>,
}

impl<'a> Solver<'a> {
    fn new(bw: usize, bh: usize, combos: &'a Combos, sol: &[u8], cages: &[Vec<u16>]) -> Solver<'a> {
        let n = bw * bh;
        let of: Vec<[usize; 3]> = (0..n * n).map(|i| units(bw, bh, i)).collect();
        let mut unit = vec![Vec::with_capacity(n); 3 * n];
        for (i, us) in of.iter().enumerate() {
            for &u in us {
                unit[u].push(i as u16);
            }
        }
        let total = |cells: &[u16]| cells.iter().map(|&i| sol[i as usize] as usize).sum::<usize>();
        let mut sums: Vec<Sum> = cages.iter().map(|c| Sum::new(c, total(c))).collect();
        let mut cage_of = vec![0; n * n];
        for (k, c) in cages.iter().enumerate() {
            for &i in c {
                cage_of[i as usize] = k;
            }
        }
        let shared =
            |cells: &[u16]| (0..3).any(|a| cells.iter().all(|&i| of[i as usize][a] == of[cells[0] as usize][a]));
        let whole = n * (n + 1) / 2;
        for (u, cells) in unit.iter().enumerate() {
            let mut touching: Vec<usize> = cells.iter().map(|&i| cage_of[i as usize]).collect();
            touching.sort_unstable();
            touching.dedup();
            let inside = |i: u16| of[i as usize].contains(&u);
            // Innies: what the cages wholly inside leave over.
            let (mut rest, mut rest_total) = (cells.clone(), whole);
            // Outies: what the touching cages stick out by.
            let (mut out, mut all) = (Vec::new(), 0);
            for &k in &touching {
                all += total(&cages[k]);
                if cages[k].iter().all(|&i| inside(i)) {
                    rest.retain(|i| !cages[k].contains(i));
                    rest_total -= total(&cages[k]);
                } else {
                    out.extend(cages[k].iter().copied().filter(|&i| !inside(i)));
                }
            }
            if (1..=MAX_CAGE).contains(&rest.len()) && rest.len() < n {
                sums.push(Sum::new(&rest, rest_total));
            }
            if (1..=MAX_CAGE).contains(&out.len()) && shared(&out) {
                sums.push(Sum::new(&out, all - whole));
            }
        }
        let mut in_sums = vec![Vec::new(); n * n];
        for (k, s) in sums.iter().enumerate() {
            for &i in s.cells() {
                in_sums[i as usize].push(k as u32);
            }
        }
        Solver { n, combos, of, unit, sums, in_sums }
    }

    fn start(&self) -> Work {
        let n = self.n;
        Work {
            cand: vec![u32::MAX >> (32 - n); n * n],
            singles: Vec::new(),
            dirty_unit: vec![true; 3 * n],
            dirty_sum: vec![true; self.sums.len()],
            queue: (0..(3 * n + self.sums.len()) as u32).rev().collect(),
        }
    }

    /// Keep only `mask` in cell `i`; false when nothing is left.
    fn keep(&self, w: &mut Work, i: usize, mask: u32) -> bool {
        let old = w.cand[i];
        let new = old & mask;
        if new == old {
            return true;
        }
        w.cand[i] = new;
        if new == 0 {
            return false;
        }
        if new & (new - 1) == 0 {
            w.singles.push(i as u16);
        }
        for &u in &self.of[i] {
            if !w.dirty_unit[u] {
                w.dirty_unit[u] = true;
                w.queue.push(u as u32);
            }
        }
        for &k in &self.in_sums[i] {
            if !w.dirty_sum[k as usize] {
                w.dirty_sum[k as usize] = true;
                w.queue.push(3 * self.n as u32 + k);
            }
        }
        true
    }

    /// Deduce until nothing changes. False on a contradiction.
    fn propagate(&self, w: &mut Work) -> bool {
        loop {
            if let Some(i) = w.singles.pop() {
                let bit = w.cand[i as usize];
                for &u in &self.of[i as usize] {
                    for &j in &self.unit[u] {
                        if j != i && !self.keep(w, j as usize, !bit) {
                            return false;
                        }
                    }
                }
                continue;
            }
            let Some(job) = w.queue.pop() else { return true };
            let job = job as usize;
            let ok = if job < 3 * self.n {
                w.dirty_unit[job] = false;
                self.look_unit(w, job)
            } else {
                w.dirty_sum[job - 3 * self.n] = false;
                self.look_sum(w, job - 3 * self.n)
            };
            if !ok {
                return false;
            }
        }
    }

    /// Hidden singles and naked pairs.
    fn look_unit(&self, w: &mut Work, u: usize) -> bool {
        let (mut once, mut twice) = (0u32, 0u32);
        for &i in &self.unit[u] {
            let c = w.cand[i as usize];
            twice |= once & c;
            once |= c;
        }
        if once != u32::MAX >> (32 - self.n) {
            return false;
        }
        for &i in &self.unit[u] {
            let m = w.cand[i as usize] & once & !twice;
            if m != 0 && (m & (m - 1) != 0 || !self.keep(w, i as usize, m)) {
                return false;
            }
        }
        for a in 0..self.n {
            let i = self.unit[u][a] as usize;
            let pair = w.cand[i];
            if pair.count_ones() != 2 {
                continue;
            }
            let Some(&j) = self.unit[u][a + 1..].iter().find(|&&j| w.cand[j as usize] == pair) else { continue };
            for &k in &self.unit[u] {
                if k as usize != i && k != j && !self.keep(w, k as usize, !pair) {
                    return false;
                }
            }
        }
        // A digit whose places all share a second unit leaves the rest of it.
        let mut open = once & twice;
        while open != 0 {
            let bit = open & open.wrapping_neg();
            open &= !bit;
            let Some(&first) = self.unit[u].iter().find(|&&i| w.cand[i as usize] & bit != 0) else { return false };
            for a in 0..3 {
                let other = self.of[first as usize][a];
                let outside = |&i: &u16| w.cand[i as usize] & bit != 0 && self.of[i as usize][a] != other;
                if other == u || self.unit[u].iter().any(outside) {
                    continue;
                }
                for &j in &self.unit[other] {
                    if !self.of[j as usize].contains(&u) && !self.keep(w, j as usize, !bit) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Restrict a sum's cells to the digit sets that still fit it.
    fn look_sum(&self, w: &mut Work, k: usize) -> bool {
        let s = self.sums[k];
        let (mut placed, mut union) = (0u32, 0u32);
        let mut open = [0usize; MAX_CAGE];
        let mut m = 0;
        for &i in s.cells() {
            let c = w.cand[i as usize];
            if c & (c - 1) == 0 {
                if placed & c != 0 {
                    return false;
                }
                placed |= c;
            } else {
                open[m] = i as usize;
                m += 1;
                union |= c;
            }
        }
        let open = &open[..m];
        let (mut allowed, mut needed, mut any) = (0u32, u32::MAX, false);
        for &set in self.combos.get(self.n, s.len as usize, s.total as usize) {
            let rest = set & !placed;
            if set & placed != placed || rest & !union != 0 || open.iter().any(|&i| w.cand[i] & rest == 0) {
                continue;
            }
            any = true;
            allowed |= rest;
            needed &= rest;
        }
        if !any {
            return false;
        }
        for &i in open {
            if !self.keep(w, i, allowed) {
                return false;
            }
        }
        if open.len() == 2 {
            // The other cell must hold exactly what is missing.
            let have: u32 = s
                .cells()
                .iter()
                .map(|&i| i as usize)
                .filter(|i| !open.contains(i))
                .fold(0, |a, i| a + w.cand[i].trailing_zeros() + 1);
            let Some(left) = (s.total as u32).checked_sub(have) else { return false };
            for (a, b) in [(open[0], open[1]), (open[1], open[0])] {
                let (mut fit, mut c) = (0u32, w.cand[b]);
                while c != 0 {
                    let d = c.trailing_zeros() + 1;
                    c &= c - 1;
                    if left > d && left - d <= self.n as u32 && left - d != d {
                        fit |= 1 << (left - d - 1);
                    }
                }
                if !self.keep(w, a, fit) {
                    return false;
                }
            }
        }
        // A digit the sum needs cannot appear elsewhere in a unit that holds
        // all of its places.
        while needed != 0 && !open.is_empty() {
            let bit = needed & needed.wrapping_neg();
            needed &= !bit;
            let mut places = [0usize; MAX_CAGE];
            let mut p = 0;
            for &i in open {
                if w.cand[i] & bit != 0 {
                    places[p] = i;
                    p += 1;
                }
            }
            if p == 0 {
                // Already placed by an earlier digit's pass, or impossible.
                if s.cells().iter().any(|&i| w.cand[i as usize] == bit) {
                    continue;
                }
                return false;
            }
            if p == 1 && !self.keep(w, places[0], bit) {
                return false;
            }
            for a in 0..3 {
                let u = self.of[places[0]][a];
                if places[..p].iter().any(|&i| self.of[i][a] != u) {
                    continue;
                }
                for &j in &self.unit[u] {
                    if !s.cells().contains(&j) && !self.keep(w, j as usize, !bit) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Whether a search within the budget shows there is just one solution.
    /// `w` is a propagated, consistent position.
    fn search_proves(&self, w: &Work) -> bool {
        let mut stack = vec![w.cand.clone()];
        let (mut found, mut nodes) = (0, 0);
        let mut work = self.start();
        work.queue.clear();
        work.dirty_unit.fill(false);
        work.dirty_sum.fill(false);
        while let Some(cand) = stack.pop() {
            let best = (0..cand.len()).filter(|&i| cand[i].count_ones() > 1).min_by_key(|&i| cand[i].count_ones());
            let Some(i) = best else {
                found += 1;
                if found > 1 {
                    return false;
                }
                continue;
            };
            let mut m = cand[i];
            while m != 0 {
                let bit = m & m.wrapping_neg();
                m &= !bit;
                nodes += 1;
                if nodes > NODE_BUDGET {
                    return false;
                }
                work.cand.clone_from(&cand);
                work.singles.clear();
                for job in work.queue.drain(..) {
                    let job = job as usize;
                    if job < 3 * self.n {
                        work.dirty_unit[job] = false;
                    } else {
                        work.dirty_sum[job - 3 * self.n] = false;
                    }
                }
                if self.keep(&mut work, i, bit) && self.propagate(&mut work) {
                    stack.push(work.cand.clone());
                }
            }
        }
        found == 1
    }
}

/// Whether these cages leave only one solution, as far as the difficulty
/// lets the solver go. If not, the cells the deductions leave undecided.
fn solve(bw: usize, bh: usize, combos: &Combos, sol: &[u8], cages: &[Vec<u16>], hard: bool) -> Result<(), Vec<bool>> {
    let solver = Solver::new(bw, bh, combos, sol, cages);
    let mut w = solver.start();
    let consistent = solver.propagate(&mut w);
    debug_assert!(consistent, "the solution satisfies every constraint");
    let open: Vec<bool> = w.cand.iter().map(|c| c.count_ones() > 1).collect();
    if !open.contains(&true) || (hard && bw * bh <= SEARCH_LIMIT && solver.search_proves(&w)) {
        Ok(())
    } else {
        Err(open)
    }
}

/// Join neighbouring cages again, in random order, smallest first, for as
/// long as the board still solves. Undoes what splitting overdid.
fn merge(bw: usize, bh: usize, combos: &Combos, sol: &[u8], cages: &mut Vec<Vec<u16>>, hard: bool, rng: &mut Rng) {
    let n = bw * bh;
    let mut of = vec![0; n * n];
    for (k, c) in cages.iter().enumerate() {
        for &i in c {
            of[i as usize] = k;
        }
    }
    let mut edges: Vec<(usize, usize)> =
        (0..n * n).flat_map(|i| neighbours(n, i).filter(move |&j| j > i).map(move |j| (i, j))).collect();
    rng.shuffle(&mut edges);
    edges.sort_by_key(|&(i, j)| cages[of[i]].len().min(cages[of[j]].len()));
    let mut tries = MERGE_CELLS / (n * n);
    for (i, j) in edges {
        let (a, b) = (of[i], of[j]);
        let size = cages[a].len() + cages[b].len();
        let repeats = || cages[a].iter().any(|&x| cages[b].iter().any(|&y| sol[x as usize] == sol[y as usize]));
        if a == b || size > MAX_CAGE || (size == MAX_CAGE && rng.below(4) != 0) || repeats() {
            continue;
        }
        if tries == 0 {
            break;
        }
        tries -= 1;
        let (keep, gone) = (cages[a].len(), std::mem::take(&mut cages[b]));
        cages[a].extend_from_slice(&gone);
        if solve(bw, bh, combos, sol, cages, hard).is_ok() {
            for &x in &gone {
                of[x as usize] = a;
            }
        } else {
            cages[a].truncate(keep);
            cages[b] = gone;
        }
    }
    cages.retain(|c| !c.is_empty());
}

/// A solution and the cage of each cell, numbered by first cell.
fn build(bw: usize, bh: usize, hard: bool, rng: &mut Rng) -> (Vec<u8>, Vec<u16>) {
    let n = bw * bh;
    let sol = full_grid(bw, bh, rng);
    let combos = Combos::new(n);
    let mut cages = random_cages(n, &sol, rng);
    while let Err(open) = solve(bw, bh, &combos, &sol, &cages, hard) {
        let mut stuck: Vec<usize> =
            (0..cages.len()).filter(|&k| cages[k].len() > 1 && cages[k].iter().any(|&i| open[i as usize])).collect();
        rng.shuffle(&mut stuck);
        stuck.sort_by_key(|&k| std::cmp::Reverse(cages[k].len()));
        // A few at a time: fewer retries on big boards, few extra splits.
        let take = (stuck.len() / 12).max(1);
        for &k in stuck.iter().take(take) {
            let (a, b) = split(n, &cages[k]);
            cages[k] = a;
            cages.push(b);
        }
    }
    merge(bw, bh, &combos, &sol, &mut cages, hard, rng);
    let mut of = vec![0; n * n];
    for (k, c) in cages.iter().enumerate() {
        for &i in c {
            of[i as usize] = k;
        }
    }
    let mut id = vec![u16::MAX; cages.len()];
    let mut next = 0;
    let cage = of
        .iter()
        .map(|&k| {
            if id[k] == u16::MAX {
                id[k] = next;
                next += 1;
            }
            id[k]
        })
        .collect();
    (sol, cage)
}

struct KillerGame {
    n: usize,
    bw: usize,
    bh: usize,
    sol: Vec<u8>,
    cage: Vec<u16>,
    /// The cells of each cage, the first being its top-left one.
    cages: Vec<Vec<u16>>,
    sum: Vec<u16>,
    /// Current number of each cell, 0 for empty.
    val: Vec<u8>,
    /// Pencil marks, bit d-1 for number d.
    marks: Vec<u32>,
    /// How often each number occurs in each unit: `cnt[unit * n + d - 1]`.
    cnt: Vec<u8>,
    /// Full cages with a wrong sum or a repeat.
    bad: Vec<bool>,
    empty: usize,
    /// (unit, number) pairs occurring more than once.
    dups: usize,
    bad_cages: usize,
    /// Number d is tool d-1; tool `n` erases.
    tool: usize,
    /// Left click writes pencil marks. Its toggle is tool `n + 1`.
    pencil: bool,
}

enum KillerMove {
    /// Cell, number, marks.
    Cell(u32, u8, u32),
    All(Vec<u8>),
}

impl KillerGame {
    fn set(&mut self, i: usize, d: u8) {
        let old = std::mem::replace(&mut self.val[i], d);
        if old == d {
            return;
        }
        self.empty = self.empty + (d == 0) as usize - (old == 0) as usize;
        for u in units(self.bw, self.bh, i) {
            let base = u * self.n;
            if old != 0 {
                let c = &mut self.cnt[base + old as usize - 1];
                *c -= 1;
                self.dups -= (*c == 1) as usize;
            }
            if d != 0 {
                let c = &mut self.cnt[base + d as usize - 1];
                *c += 1;
                self.dups += (*c == 2) as usize;
            }
        }
        self.check_cage(self.cage[i] as usize);
    }

    fn check_cage(&mut self, k: usize) {
        let (mut seen, mut total, mut full, mut repeat) = (0u32, 0, true, false);
        for &i in &self.cages[k] {
            let v = self.val[i as usize];
            full &= v != 0;
            repeat |= v != 0 && seen & (1 << v) != 0;
            seen |= 1 << v;
            total += v as u16;
        }
        let bad = full && (repeat || total != self.sum[k]);
        let was = std::mem::replace(&mut self.bad[k], bad);
        self.bad_cages = self.bad_cages + bad as usize - was as usize;
    }

    /// Whether the number in cell `i` occurs twice in a unit or its cage.
    fn clashes(&self, i: usize) -> bool {
        let v = self.val[i];
        v != 0
            && (units(self.bw, self.bh, i).iter().any(|&u| self.cnt[u * self.n + v as usize - 1] > 1)
                || self.cages[self.cage[i] as usize].iter().any(|&j| j as usize != i && self.val[j as usize] == v))
    }

    fn digit(&self) -> u8 {
        if self.tool < self.n { self.tool as u8 + 1 } else { 0 }
    }

    /// Text height of the cage sums, larger in small cells to stay readable.
    fn sum_size(scale: f32) -> f32 {
        (10.0 / scale).clamp(0.32, 0.4)
    }

    /// The dashed outline and sum of cell (x, y).
    fn draw_cage(&self, x: usize, y: usize, scale: f32, t: &Theme, c: &mut Canvas) {
        let n = self.n as isize;
        let (cx, cy) = (x as isize, y as isize);
        let k = self.cage[y * self.n + x];
        let same = |dx: isize, dy: isize| {
            let (a, b) = (cx + dx, cy + dy);
            a >= 0 && b >= 0 && a < n && b < n && self.cage[(b * n + a) as usize] == k
        };
        let ink = mix(t.ink, t.cell, 0.75);
        // Each side: outward direction and the direction along it.
        for (ox, oy, ax, ay) in [(0, -1, 1, 0), (0, 1, 1, 0), (-1, 0, 0, 1), (1, 0, 0, 1)] {
            if same(ox, oy) {
                continue;
            }
            // Where the outline starts and ends along this side: held back
            // at a corner, carried into the neighbour round an inner one.
            let end = |s: isize| {
                if !same(s * ax, s * ay) {
                    -INSET
                } else if same(s * ax + ox, s * ay + oy) {
                    INSET
                } else {
                    0.0
                }
            };
            let (lo, hi) = (-end(-1), 1.0 + end(1));
            let across = 0.5 + (0.5 - INSET) * (ox + oy) as f32;
            // Three dashes a cell, joining evenly along a straight run.
            for (a, b) in [(lo, (lo + 0.1).max(0.1)), (0.233, 0.433), (0.567, 0.767), ((hi - 0.1).min(0.9), hi)] {
                let (fx, fy) = (x as f32, y as f32);
                if ax == 1 {
                    c.line(fx + a, fy + across, fx + b, fy + across, OUTLINE, ink);
                } else {
                    c.line(fx + across, fy + a, fx + across, fy + b, OUTLINE, ink);
                }
            }
        }
        let k = k as usize;
        if self.cages[k][0] as usize == y * self.n + x {
            let size = Self::sum_size(scale);
            let digits = self.sum[k].checked_ilog10().unwrap_or(0) + 1;
            let width = size * 0.6 * digits as f32 + 0.04;
            let (fx, fy) = (x as f32 + SUM_AT, y as f32 + SUM_AT);
            let back = if self.clashes(y * self.n + x) { t.err_bg } else { self.shade(y * self.n + x, t) };
            c.rect(fx, fy, width, size, back);
            let colour = if self.bad[k] { t.err } else { t.ink };
            c.num(fx + width / 2.0, fy + size / 2.0, size, colour, self.sum[k] as u64);
        }
    }

    /// The background of a cell that does not clash.
    fn shade(&self, i: usize, t: &Theme) -> u32 {
        if self.digit() != 0 && self.val[i] == self.digit() { t.accent_bg } else { t.cell }
    }
}

/// The colour `share` of the way from `under` to `over`.
fn mix(over: u32, under: u32, share: f32) -> u32 {
    [16, 8, 0].iter().fold(0, |out, &at| {
        let (a, b) = ((under >> at & 0xFF) as f32, (over >> at & 0xFF) as f32);
        out | ((a + (b - a) * share).round() as u32) << at
    })
}

impl Rules for KillerGame {
    type Move = KillerMove;

    /// The equal digits it clashes with.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.n, self.n);
        let i = y * w + x;
        if x >= w || y >= h || !self.clashes(i) {
            return Vec::new();
        }
        let its = units(self.bw, self.bh, i);
        let shares =
            |j: usize| self.cage[j] == self.cage[i] || units(self.bw, self.bh, j).iter().zip(&its).any(|(a, b)| a == b);
        let cells = (0..w * h).filter(|&j| self.val[j] == self.val[i] && shares(j));
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.n as f32, self.n as f32)
    }

    fn label(&self, mv: &KillerMove) -> Option<String> {
        let KillerMove::Cell(i, v, marks) = *mv else { return None };
        let at = i as usize;
        let (r, c) = (at / self.n + 1, at % self.n + 1);
        let (&old, &old_marks) = (self.val.get(at)?, self.marks.get(at)?);
        let changed = old_marks ^ marks;
        Some(if v != old && v != 0 {
            format!("r{r}c{c} = {v}")
        } else if v != old {
            format!("r{r}c{c} cleared")
        } else if changed.count_ones() == 1 {
            format!("r{r}c{c} note {}", changed.trailing_zeros() + 1)
        } else {
            format!("r{r}c{c} notes")
        })
    }

    fn input(&mut self, input: &Input) -> Act<KillerMove> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x, y, self.n, self.n) else { return Act::None };
                let (v, marks, d) = (self.val[i], self.marks[i], self.digit());
                let cell = |v: u8, m: u32| Act::Move(KillerMove::Cell(i as u32, v, m));
                let clear = || match (v, marks) {
                    (0, 0) => Act::None,
                    (0, _) => cell(0, 0),
                    _ => cell(0, marks),
                };
                match button {
                    Button::Left if d == 0 => clear(),
                    Button::Left if self.pencil => {
                        if v == 0 {
                            cell(0, marks ^ (1 << (d - 1)))
                        } else {
                            Act::None
                        }
                    }
                    Button::Left if v == d => cell(0, marks),
                    Button::Left => cell(d, marks),
                    Button::Right => clear(),
                    Button::Middle => Act::None,
                }
            }
            Input::Key(k) => {
                let Some(ch) = char::from_u32(k) else { return Act::None };
                if ch == 'p' || ch == 'P' {
                    self.pencil = !self.pencil;
                    return Act::Redraw;
                }
                let tool = match ch.to_digit(10) {
                    Some(0) => self.n,
                    Some(d) if d as usize <= self.n => d as usize - 1,
                    _ => return Act::None,
                };
                if tool == self.tool {
                    return Act::None;
                }
                self.tool = tool;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: KillerMove) -> KillerMove {
        match mv {
            KillerMove::Cell(i, d, marks) => {
                let at = i as usize;
                let old = self.val[at];
                let old_marks = std::mem::replace(&mut self.marks[at], marks);
                self.set(at, d);
                KillerMove::Cell(i, old, old_marks)
            }
            KillerMove::All(new) => {
                let old = self.val.clone();
                for (i, d) in new.into_iter().enumerate() {
                    self.set(i, d);
                }
                KillerMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.dups == 0 && self.bad_cages == 0
    }

    fn solve_move(&self) -> KillerMove {
        KillerMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<KillerMove>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| KillerMove::Cell(i as u32, v, self.marks[i]))
    }

    fn status(&self) -> String {
        let mut s = format!("{} cell{} empty.", self.empty, if self.empty == 1 { "" } else { "s" });
        if self.pencil && self.digit() != 0 {
            s.push_str(&format!(" Pencil: {}.", self.digit()));
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (1..=self.n).map(|d| Tool { label: d.to_string(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools.push(Tool { label: "Pencil".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        if self.pencil { self.n + 1 } else { self.tool }
    }

    fn set_tool(&mut self, tool: usize) {
        if tool == self.n + 1 {
            self.pencil = !self.pencil;
        } else {
            self.tool = tool.min(self.n);
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        let (x0, y0, x1, y1, s) = v.cells(n, n);
        c.rect(0.0, 0.0, n as f32, n as f32, t.cell);
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let i = y * n + x;
                let colour = if s > 1 {
                    if self.val[i] != 0 { t.accent_bg } else { t.cell }
                } else if self.clashes(i) {
                    t.err_bg
                } else {
                    self.shade(i, t)
                };
                if colour != t.cell {
                    c.rect(x as f32, y as f32, s.min(n - x) as f32, s.min(n - y) as f32, colour);
                }
            }
        }
        c.grid(v, t, n, n, self.bw, self.bh);
        if s > 1 || v.scale < TEXT_SCALE {
            return;
        }
        let (bw, bh) = (self.bw as f32, self.bh as f32);
        // Digits and marks sit below the cage sum, in the lower part of the cell.
        let top = SUM_AT + Self::sum_size(v.scale);
        let (left, wide, high) = (0.12, 0.76, 0.9 - top);
        let mark = (wide / bw).min(high / bh);
        let marks = mark * v.scale >= MARK_PIXELS;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                if v.scale >= CAGE_SCALE {
                    self.draw_cage(x, y, v.scale, t, c);
                }
                let d = self.val[i];
                if d != 0 {
                    let colour = if self.clashes(i) { t.err } else { t.accent };
                    c.num(x as f32 + 0.5, y as f32 + 0.6, if d >= 10 { 0.46 } else { 0.54 }, colour, d as u64);
                } else if marks && self.marks[i] != 0 {
                    let mut m = self.marks[i];
                    while m != 0 {
                        let k = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let (col, row) = ((k % self.bw) as f32, (k / self.bw) as f32);
                        let mx = x as f32 + left + (col + 0.5) * wide / bw;
                        let my = y as f32 + top + (row + 0.5) * high / bh;
                        let colour = if k as u8 + 1 == self.digit() { t.accent } else { t.ink_soft };
                        c.num(mx, my, mark, colour, k as u64 + 1);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (solution, cage of each cell, description).
    fn made(bw: usize, bh: usize, hard: bool, seed: u64) -> (Vec<u8>, Vec<u16>, Vec<u8>) {
        let (sol, cage) = build(bw, bh, hard, &mut Rng::new(seed));
        let mut out = Writer::new();
        out.var(bw as u64);
        out.var(bh as u64);
        out.bytes(&sol);
        cage.iter().for_each(|&k| out.var(k as u64));
        (sol, cage, out.0)
    }

    fn check_rules(bw: usize, bh: usize, sol: &[u8], cage: &[u16]) {
        let n = bw * bh;
        let mut seen = vec![0u32; 3 * n];
        for (i, &v) in sol.iter().enumerate() {
            for u in units(bw, bh, i) {
                assert_eq!(seen[u] & (1 << v), 0, "repeat in a unit");
                seen[u] |= 1 << v;
            }
        }
        let count = *cage.iter().max().unwrap() as usize + 1;
        for k in 0..count {
            let cells: Vec<usize> = (0..n * n).filter(|&i| cage[i] as usize == k).collect();
            assert!((1..=MAX_CAGE).contains(&cells.len()));
            let digits: std::collections::BTreeSet<u8> = cells.iter().map(|&i| sol[i]).collect();
            assert_eq!(digits.len(), cells.len(), "repeat in a cage");
            let mut reach = vec![cells[0]];
            let mut at = 0;
            while at < reach.len() {
                for j in neighbours(n, reach[at]) {
                    if cells.contains(&j) && !reach.contains(&j) {
                        reach.push(j);
                    }
                }
                at += 1;
            }
            assert_eq!(reach.len(), cells.len(), "cage in pieces");
        }
    }

    /// An independent count of solutions, up to 2.
    fn brute(vals: &mut [u8], i: usize, bw: usize, bh: usize, cage: &[u16], sum: &[usize]) -> usize {
        let n = bw * bh;
        if i == n * n {
            return 1;
        }
        let mut found = 0;
        for d in 1..=n as u8 {
            let here = units(bw, bh, i);
            if (0..i).any(|j| vals[j] == d && (cage[j] == cage[i] || units(bw, bh, j).iter().any(|u| here.contains(u))))
            {
                continue;
            }
            vals[i] = d;
            let k = cage[i];
            let so_far: usize = (0..=i).filter(|&j| cage[j] == k).map(|j| vals[j] as usize).sum();
            let complete = !(i + 1..n * n).any(|j| cage[j] == k);
            if so_far > sum[k as usize] || (complete && so_far != sum[k as usize]) {
                continue;
            }
            found += brute(vals, i + 1, bw, bh, cage, sum);
            if found > 1 {
                break;
            }
        }
        found
    }

    #[test]
    fn rules_hold_and_small_boards_are_unique() {
        for (bw, bh, seeds) in [(2, 2, 40), (3, 2, 10), (2, 3, 5), (3, 3, 3), (4, 3, 1)] {
            for seed in 0..seeds {
                for hard in [false, true] {
                    let (sol, cage, _) = made(bw, bh, hard, seed);
                    check_rules(bw, bh, &sol, &cage);
                    let n = bw * bh;
                    if n <= 6 {
                        let mut sum = vec![0; n * n];
                        sol.iter().zip(&cage).for_each(|(&v, &k)| sum[k as usize] += v as usize);
                        assert_eq!(brute(&mut vec![0; n * n], 0, bw, bh, &cage, &sum), 1, "{bw}x{bh} seed {seed}");
                    }
                }
            }
        }
    }

    fn click(game: &mut dyn Game, i: usize, n: usize, button: Button) {
        let (x, y) = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn typing_the_solution_wins() {
        for (bw, bh) in [(2, 2), (3, 3), (4, 3)] {
            let (sol, _, d) = made(bw, bh, true, 7);
            let n = bw * bh;
            let mut game = crate::load("killer", &d).unwrap();
            for (i, &v) in sol.iter().enumerate() {
                assert!(!game.solved());
                game.set_tool(v as usize - 1);
                click(&mut *game, i, n, Button::Left);
            }
            assert!(game.solved(), "{bw}x{bh}");
            assert_eq!(game.status(), "0 cells empty.");
        }
    }

    #[test]
    fn clicks_pencil_and_mistakes() {
        let (sol, _, d) = made(3, 3, false, 2);
        let mut game = crate::load("killer", &d).unwrap();
        // A wrong grid that is full does not win.
        for (i, &v) in sol.iter().enumerate() {
            game.set_tool(if i == 0 { v as usize % 9 } else { v as usize - 1 });
            click(&mut *game, i, 9, Button::Left);
        }
        assert!(!game.solved());
        click(&mut *game, 0, 9, Button::Right);
        assert_eq!(game.status(), "1 cell empty.");
        game.input(&Input::Key('5' as u32));
        game.input(&Input::Key('p' as u32));
        assert_eq!(game.tool(), 10);
        click(&mut *game, 0, 9, Button::Left);
        assert_eq!(game.status(), "1 cell empty. Pencil: 5.");
        game.set_tool(10);
        assert_eq!(game.tool(), 4);
        game.set_tool(sol[0] as usize - 1);
        click(&mut *game, 0, 9, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn largest_boards_generate() {
        let start = std::time::Instant::now();
        let (sol, cage, d) = made(5, 5, false, 1);
        println!("25x25 in {:?}, {} cages", start.elapsed(), *cage.iter().max().unwrap() + 1);
        check_rules(5, 5, &sol, &cage);
        assert!(crate::load("killer", &d).is_ok());
    }
}
