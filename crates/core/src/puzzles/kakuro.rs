//! Kakuro: fill the white cells of a crossword-like grid with digits 1 to 9
//! so that every run adds up to its clue and repeats no digit.
//!
//! Generation:
//! 1. A black pattern, half-turn symmetric over the area inside the black
//!    first row and column: cells are blackened at random while every white
//!    run (both directions) stays at least 2 long, the white cells stay one
//!    region and at least [`MIN_WHITE`] percent of the area. Runs longer than
//!    9 are cut first, then cells anywhere.
//! 2. Digits by randomized filling: each cell takes a digit unused in both of
//!    its runs. On a dead end the cells of both runs are cleared and refilled,
//!    so repair stays local.
//! 3. Sums follow. Up to [`PROVE_LIMIT`] cells a solver proves the solution
//!    unique: per cell a 9-bit candidate set, per run the digit sets that fit
//!    its sum and length (from a table of combinations), singles and hidden
//!    singles; "hard" adds a bounded search. Where the proof fails, the cells
//!    left ambiguous, and one run through them, are refilled with other digits
//!    and the sums recomputed; a filling that leaves more open than the best
//!    one is taken back. Above the limit any valid filling is kept, unless
//!    the setting `unique` is on: then [`make_unique`] proves the board at any
//!    size, mending where its solver is stuck by other digits ([`Mender`])
//!    or another pattern.

use std::ops::Range;

use crate::game::cell_at;
use crate::work::tick;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View,
    Writer, key,
};

pub struct Kakuro;

const MAX_SIDE: usize = 1000;
/// Up to this many cells the generator proves the solution unique.
const PROVE_LIMIT: usize = 800;
/// Branching nodes the "hard" proof may spend.
const SEARCH_NODES: usize = 400;
/// More open cells than this after propagation are refilled before any search.
const SEARCH_OPEN: usize = 24;
const ITERS: usize = 600;
/// Patterns [`make_unique`] tries, and the rounds it goes on with one without
/// getting further.
const ATTEMPTS: usize = 100;
const PATIENCE: usize = 200;
/// Rounds without getting further before the pattern is redrawn, and the
/// percent of black held back for that.
const STALL: usize = 3;
/// Open cells [`Mender`] takes on together, and the digits it tries for them.
const CLUSTER: usize = 8;
const TRIES: usize = 30;
const SPARE: usize = 2;
/// The least share of white cells inside the black first row and column, in
/// percent.
const MIN_WHITE: usize = 55;
/// Cells visited to see that blackening one keeps the white region whole.
const WALK: usize = 64;
/// Rounds of cutting long runs before a pattern is given up.
const PASSES: usize = 100;
const NONE: u32 = u32::MAX;

static DIFF: [&str; 2] = ["easy", "hard"];
static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Kakuro {
    fn id(&self) -> &'static str {
        "kakuro"
    }
    fn name(&self) -> &'static str {
        "Kakuro"
    }
    fn blurb(&self) -> &'static str {
        "Fill the white cells with digits 1-9 so each run adds up to its clue, with no digit repeated in a run."
    }
    fn help(&self) -> &'static str {
        "Pick a digit in the toolbar (or press 1-9) and click a white cell to write it; click again or \
         right-click to clear. Pressing a digit key also writes it to the last clicked cell; 0 or Backspace \
         clears it. Arrow keys move the selection. A black cell shows the sum of the run to its right (upper \
         right) and below it (lower left); a clue turns red when its run is full and wrong or repeats a \
         digit. Any filling that obeys the rules wins. With unique solution on there is exactly one, at every \
         size; up to 800 cells hard may need some trial and error, larger boards never do. With it off \
         only boards up to 800 cells have one solution."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6x6", "w=6,h=6,diff=easy,unique=on"),
            ("8x8", "w=8,h=8,diff=easy,unique=on"),
            ("10x10, hard", "w=10,h=10,diff=hard,unique=on"),
            ("14x12", "w=14,h=12,diff=easy,unique=on"),
            ("25x20", "w=25,h=20,diff=easy,unique=on"),
            ("100x70", "w=100,h=70,diff=easy,unique=on"),
            ("600x400", "w=600,h=400,diff=easy,unique=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let hard = p.get("diff") == 1;
        let (black, digits) = if p.get("unique") == 0 {
            make(w, h, hard, rng)?
        } else if w * h <= PROVE_LIMIT {
            // Proven already, so the same board as with the setting off.
            make(w, h, hard, rng).or_else(|_| make_unique(w, h, hard, rng))?
        } else {
            make_unique(w, h, hard, rng)?
        };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        let mut bits = vec![0u8; (w * h).div_ceil(8)];
        for (i, &b) in black.iter().enumerate() {
            if b {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        out.bytes(&bits);
        for (i, &b) in black.iter().enumerate() {
            if !b {
                out.u8(digits[i]);
            }
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(4, MAX_SIDE)?;
        let h = r.range(4, MAX_SIDE)?;
        let bits = r.take((w * h).div_ceil(8))?;
        let black: Vec<bool> = (0..w * h).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        let whites = black.iter().filter(|b| !**b).count();
        let digs = r.take(whites)?;
        let mut sol = vec![0u8; w * h];
        let mut k = 0;
        for i in 0..w * h {
            if !black[i] {
                if digs[k] == 0 || digs[k] > 9 {
                    return Err("puzzle description is corrupt".into());
                }
                sol[i] = digs[k];
                k += 1;
            }
        }
        let lay = Layout::build(w, h, &black)?;
        let sums = lay.sums(&sol);
        for r in 0..lay.runs.len() {
            let mut mask = 0u16;
            for c in lay.cells(r) {
                mask |= 1 << sol[c];
            }
            if mask.count_ones() as usize != lay.runs[r].len as usize {
                return Err("puzzle description is corrupt".into());
            }
        }
        let mut game = KakuroGame {
            w,
            h,
            bad: vec![0; lay.runs.len()],
            ent: vec![0; w * h],
            lay,
            sums,
            sol,
            empty: 0,
            dups: 0,
            wrongs: 0,
            tool: 0,
            sel: None,
        };
        game.recount();
        Ok(Session::boxed(game))
    }
}

// ---------------------------------------------------------------- layout

#[derive(Clone, Copy)]
struct Run {
    start: u32,
    len: u8,
    stride: u32,
}

/// The runs of a black pattern and which two cover each white cell.
struct Layout {
    runs: Vec<Run>,
    hrun: Vec<u32>,
    vrun: Vec<u32>,
}

impl Layout {
    fn build(w: usize, h: usize, black: &[bool]) -> Result<Layout, String> {
        let bad = || "puzzle description is corrupt".to_string();
        if (0..w).any(|x| !black[x]) || (0..h).any(|y| !black[y * w]) {
            return Err(bad());
        }
        let mut lay = Layout { runs: Vec::new(), hrun: vec![NONE; w * h], vrun: vec![NONE; w * h] };
        for vertical in [false, true] {
            let (outer, inner, so, si) = if vertical { (w, h, 1, w) } else { (h, w, w, 1) };
            for o in 0..outer {
                let mut i = 0;
                while i < inner {
                    if black[o * so + i * si] {
                        i += 1;
                        continue;
                    }
                    let a = i;
                    while i < inner && !black[o * so + i * si] {
                        i += 1;
                    }
                    if !(2..=9).contains(&(i - a)) {
                        return Err(bad());
                    }
                    let id = lay.runs.len() as u32;
                    lay.runs.push(Run { start: (o * so + a * si) as u32, len: (i - a) as u8, stride: si as u32 });
                    for j in a..i {
                        let slot = o * so + j * si;
                        if vertical { lay.vrun[slot] = id } else { lay.hrun[slot] = id }
                    }
                }
            }
        }
        Ok(lay)
    }

    fn cells(&self, r: usize) -> impl Iterator<Item = usize> {
        let run = self.runs[r];
        (0..run.len as usize).map(move |j| (run.start + j as u32 * run.stride) as usize)
    }

    fn white(&self, i: usize) -> bool {
        self.hrun[i] != NONE
    }

    /// After the pattern changed: take the digits off black cells and off
    /// runs that now repeat one. The white cells left without.
    fn tidy(&self, digits: &mut [u8]) -> Vec<u32> {
        for (i, d) in digits.iter_mut().enumerate() {
            if !self.white(i) {
                *d = 0;
            }
        }
        for r in 0..self.runs.len() {
            let mut seen = 0u16;
            let twice = self.cells(r).any(|c| {
                let bit = if digits[c] == 0 { 0 } else { 1 << digits[c] };
                let again = seen & bit != 0;
                seen |= bit;
                again
            });
            if twice {
                for c in self.cells(r) {
                    digits[c] = 0;
                }
            }
        }
        (0..digits.len() as u32).filter(|&i| self.white(i as usize) && digits[i as usize] == 0).collect()
    }

    fn sums(&self, digits: &[u8]) -> Vec<u8> {
        (0..self.runs.len()).map(|r| self.cells(r).map(|c| digits[c]).sum()).collect()
    }
}

// ------------------------------------------------------------- generation

/// The black pattern being built. White stays one region and no white run is
/// ever 1 long, so that blackening cells only has to keep it so.
struct Pattern {
    w: usize,
    h: usize,
    black: Vec<bool>,
    /// Black cells inside the black first row and column.
    count: usize,
    /// The most of them that leaves [`MIN_WHITE`] percent white.
    max: usize,
}

impl Pattern {
    fn new(w: usize, h: usize) -> Pattern {
        let mut black = vec![false; w * h];
        black[..w].fill(true);
        for y in 0..h {
            black[y * w] = true;
        }
        Pattern { w, h, black, count: 0, max: (w - 1) * (h - 1) * (100 - MIN_WHITE) / 100 }
    }

    /// Left, right, up and down of an inner cell, where on the board.
    fn around(&self, i: usize) -> [Option<usize>; 4] {
        let w = self.w;
        [Some(i - 1), (i % w + 1 < w).then(|| i + 1), Some(i - w), (i / w + 1 < self.h).then(|| i + w)]
    }

    /// Whether no white neighbour of the black cell `i` is a run of its own.
    fn leaves_no_single(&self, i: usize) -> bool {
        (0..4).all(|d| match self.around(i)[d].filter(|&n| !self.black[n]) {
            Some(n) => self.around(n)[d].is_some_and(|m| !self.black[m]),
            None => true,
        })
    }

    /// Whether the white cells of `ends` reach each other within a short walk.
    /// A longer way round counts as none.
    fn joined(&self, ends: &[usize]) -> bool {
        let Some((&from, rest)) = ends.split_first() else { return true };
        let mut missing = rest.len();
        let mut seen = vec![from];
        let mut k = 0;
        while missing > 0 && k < seen.len() && seen.len() < WALK {
            for n in self.around(seen[k]).into_iter().flatten() {
                if !self.black[n] && !seen.contains(&n) {
                    missing -= rest.contains(&n) as usize;
                    seen.push(n);
                }
            }
            k += 1;
        }
        missing == 0
    }

    /// Blacken `i` and its half-turn image, if the rules allow it.
    fn blacken(&mut self, i: usize) -> bool {
        let w = self.w;
        let m = (self.h - i / w) * w + (w - i % w);
        let added = if i == m { 1 } else { 2 };
        if self.black[i] || self.count + added > self.max {
            return false;
        }
        self.black[i] = true;
        self.black[m] = true;
        let ends = |c: usize| self.around(c).into_iter().flatten().filter(|&n| !self.black[n]);
        let ok = self.leaves_no_single(i)
            && self.leaves_no_single(m)
            && if self.around(i).contains(&Some(m)) {
                self.joined(&ends(i).chain(ends(m)).collect::<Vec<_>>())
            } else {
                self.joined(&ends(i).collect::<Vec<_>>()) && self.joined(&ends(m).collect::<Vec<_>>())
            };
        if ok {
            self.count += added;
        } else {
            self.black[i] = false;
            self.black[m] = false;
        }
        ok
    }

    /// Cut a board 3 cells wide inside and longer than 9 into blocks of 2 to
    /// 5 rows. Its middle line can only be cut by blackening a whole row
    /// across, so no pattern of it is in one piece.
    fn bar(&mut self, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        let (long, step, across) = if w == 4 { (h, w, 1) } else { (w, 1, w) };
        loop {
            let mut a = 1;
            let mut cut = false;
            while a < long {
                let len = (a..long).take_while(|&i| !self.black[i * step + across]).count();
                // Rows whose line, with its half-turn image, leaves blocks of
                // 2 or more. A middle block 6 long has none and stays whole.
                let fits = |p: &usize| {
                    let gap = p.abs_diff(long - p);
                    gap == 0 || gap > 2
                };
                let choices: Vec<usize> = (a + 2..(a + len).saturating_sub(2)).filter(fits).collect();
                if len > 5 && !choices.is_empty() {
                    let p = choices[rng.below(choices.len())];
                    for i in [p, long - p] {
                        for k in 1..4 {
                            let c = i * step + k * across;
                            self.count += !self.black[c] as usize;
                            self.black[c] = true;
                        }
                    }
                    cut = true;
                    break;
                }
                a += len + 1;
            }
            if !cut {
                return;
            }
        }
    }

    /// Whiten a block of cells and its half-turn image. A block at least 2 by
    /// 2 that holds white cells breaks no rule.
    fn clear(&mut self, xs: Range<usize>, ys: Range<usize>) {
        let (w, h) = (self.w, self.h);
        for y in ys {
            for x in xs.clone() {
                for i in [y * w + x, (h - y) * w + (w - x)] {
                    if self.black[i] {
                        self.black[i] = false;
                        self.count -= 1;
                    }
                }
            }
        }
    }

    /// Whiten the cells around `i`, then blacken some of them again.
    fn redraw(&mut self, i: usize, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        // Whitened with no white cell in it, a block would be an island.
        if self.black[i] {
            return;
        }
        let (x, y) = (i % w, i / w);
        let xs = x.saturating_sub(1).max(1)..(x + 2).min(w);
        let ys = y.saturating_sub(1).max(1)..(y + 2).min(h);
        self.clear(xs.clone(), ys.clone());
        for _ in 0..xs.len() * ys.len() {
            let at = (ys.start + rng.below(ys.len())) * w + xs.start + rng.below(xs.len());
            self.blacken(at);
        }
    }

    /// Cut every run longer than 9. Where one has no cell that may be
    /// blackened, its surroundings are whitened and cut anew. False when that
    /// does not end.
    fn cut_long(&mut self, rng: &mut Rng) -> bool {
        let (w, h) = (self.w, self.h);
        for _ in 0..PASSES {
            let mut cleared = false;
            for vertical in [false, true] {
                let (outer, inner, so, si) = if vertical { (w, h, 1, w) } else { (h, w, w, 1) };
                for o in 1..outer {
                    let mut a = 1;
                    while a < inner {
                        let len = (a..inner).take_while(|&i| !self.black[o * so + i * si]).count();
                        if len <= 9 {
                            a += len + 1;
                            continue;
                        }
                        // Leave 2 to 9 cells before the cut and 2 or more after.
                        let choices = 8.min(len - 4) + 1;
                        let first = rng.below(choices);
                        if !(0..choices).any(|k| self.blacken(o * so + (a + 2 + (first + k) % choices) * si)) {
                            let near = o.saturating_sub(2).max(1)..(o + 3).min(outer);
                            let along = a..a + len.min(12);
                            if vertical {
                                self.clear(near, along);
                            } else {
                                self.clear(along, near);
                            }
                            cleared = true;
                            a += len + 1;
                        }
                    }
                }
            }
            if !cleared {
                return true;
            }
        }
        false
    }
}

/// A half-turn symmetric black pattern with every run 2 to 9 long, at least
/// [`MIN_WHITE`] percent of the inner cells white and these connected (but for
/// long boards 4 wide, see [`Pattern::bar`]). Aims at `percent` black.
fn pattern(w: usize, h: usize, percent: usize, rng: &mut Rng) -> Option<Vec<bool>> {
    let mut p = Pattern::new(w, h);
    let mut order: Vec<usize> = (w..w * h).filter(|i| i % w != 0).collect();
    let target = order.len() * percent / 100;
    // The long runs of the empty board are cut first: among many black cells a
    // run often has no cell left that may be blackened.
    if w.min(h) == 4 && w.max(h) > 10 {
        p.bar(rng);
    } else if !p.cut_long(rng) {
        return None;
    }
    for k in 0..order.len() {
        if p.count >= target {
            break;
        }
        let j = k + rng.below(order.len() - k);
        order.swap(k, j);
        p.blacken(order[k]);
    }
    Some(p.black)
}

/// Fill the cells in `todo` (and, on dead ends, whatever shares runs with
/// them) with digits unused in both their runs. `avoid` holds a digit to
/// steer clear of per cell, where another is possible. False when `budget`
/// steps run out.
fn fill(
    lay: &Layout,
    digits: &mut [u8],
    todo: &[u32],
    avoid: &[u8],
    bias: usize,
    budget: usize,
    rng: &mut Rng,
) -> bool {
    let mut used = vec![0u16; lay.runs.len()];
    for i in 0..digits.len() {
        if digits[i] != 0 {
            used[lay.hrun[i] as usize] |= 1 << (digits[i] - 1);
            used[lay.vrun[i] as usize] |= 1 << (digits[i] - 1);
        }
    }
    let mut stack: Vec<u32> = todo.iter().rev().copied().collect();
    let mut steps = 0;
    while let Some(c) = stack.pop() {
        let c = c as usize;
        if digits[c] != 0 {
            continue;
        }
        steps += 1;
        if steps > budget {
            return false;
        }
        let (hr, vr) = (lay.hrun[c] as usize, lay.vrun[c] as usize);
        let mut mask = 0x1FF & !(used[hr] | used[vr]);
        if avoid[c] != 0 && mask & !(1 << (avoid[c] - 1)) != 0 {
            mask &= !(1 << (avoid[c] - 1));
        }
        if mask == 0 {
            // Dead end: free both runs and start over on them.
            for r in [hr, vr] {
                for o in lay.cells(r) {
                    if digits[o] != 0 {
                        let bit = 1 << (digits[o] - 1);
                        used[lay.hrun[o] as usize] &= !bit;
                        used[lay.vrun[o] as usize] &= !bit;
                        digits[o] = 0;
                        stack.push(o as u32);
                    }
                }
            }
            stack.push(c as u32);
            continue;
        }
        // Extreme digits make sums that few combinations reach, which the
        // solver can use; take the most extreme of `bias` random picks.
        let far = |d: u32| d.abs_diff(4);
        let mut d = rng.bit(mask as u64);
        for _ in 1..bias {
            let e = rng.bit(mask as u64);
            if far(e) > far(d) {
                d = e;
            }
        }
        let d = d as u8;
        digits[c] = d + 1;
        used[hr] |= 1 << d;
        used[vr] |= 1 << d;
    }
    true
}

/// The digit sets of each length and sum.
struct Combos(Vec<Vec<u16>>);

impl Combos {
    fn new() -> Combos {
        let mut t = vec![Vec::new(); 10 * 46];
        for m in 1u16..512 {
            let l = m.count_ones() as usize;
            let s: usize = (0..9).filter(|d| m >> d & 1 != 0).map(|d| d + 1).sum();
            t[l * 46 + s].push(m);
        }
        Combos(t)
    }

    fn get(&self, len: usize, sum: usize) -> &[u16] {
        &self.0[len * 46 + sum]
    }
}

struct Solver<'a> {
    lay: &'a Layout,
    sums: &'a [u8],
    combos: &'a Combos,
    /// Given: runs of 2 cells are narrowed by the partner each digit needs,
    /// which is faster and finds more.
    pairs: Option<&'a Pairs>,
}

/// For each sum of two cells and candidate set of one of them, the digits left
/// to the other.
struct Pairs(Vec<u16>);

impl Pairs {
    fn new() -> Pairs {
        let mut t = vec![0u16; 46 * 512];
        for sum in 0..46usize {
            for m in 0..512usize {
                for d in 1..=9usize {
                    if sum > d && sum - d <= 9 && sum != 2 * d && m >> (sum - d - 1) & 1 != 0 {
                        t[sum * 512 + m] |= 1 << (d - 1);
                    }
                }
            }
        }
        Pairs(t)
    }
}

impl Solver<'_> {
    /// Narrow the candidates of one run. False on a contradiction.
    fn run(&self, r: usize, cand: &mut [u16], dirty: &mut Vec<u32>, queued: &mut [bool]) -> bool {
        let run = self.lay.runs[r];
        let n = run.len as usize;
        let at = |k: usize| run.start as usize + k * run.stride as usize;
        if let (2, Some(pairs)) = (n, self.pairs) {
            tick(n);
            let row = self.sums[r] as usize * 512;
            let (a, b) = (at(0), at(1));
            let x = cand[a] & pairs.0[row + cand[b] as usize];
            let y = cand[b] & pairs.0[row + x as usize];
            for (c, new) in [(a, x), (b, y)] {
                if cand[c] != new {
                    cand[c] = new;
                    let other =
                        if self.lay.hrun[c] as usize == r { self.lay.vrun[c] } else { self.lay.hrun[c] } as usize;
                    if !queued[other] {
                        queued[other] = true;
                        dirty.push(other as u32);
                    }
                }
            }
            return x != 0 && y != 0;
        }
        let mut before = [0u16; 9];
        for (k, b) in before[..n].iter_mut().enumerate() {
            *b = cand[at(k)];
        }
        let mut now = before;
        let cells = &mut now[..n];
        tick(n);
        let valid = self.combos.get(n, self.sums[r] as usize);
        loop {
            let mut changed = false;
            let mut singles = 0u16;
            for &c in cells.iter() {
                if c & c.wrapping_sub(1) == 0 {
                    if singles & c != 0 {
                        return false;
                    }
                    singles |= c;
                }
            }
            let mut union = 0u16;
            for c in cells.iter_mut() {
                if *c & c.wrapping_sub(1) != 0 && *c & singles != 0 {
                    *c &= !singles;
                    changed = true;
                }
                union |= *c;
            }
            let (mut allowed, mut required) = (0u16, 0x1FFu16);
            for &m in valid {
                if m & !union == 0 && cells.iter().all(|&c| c & m != 0) {
                    allowed |= m;
                    required &= m;
                }
            }
            if allowed == 0 {
                return false;
            }
            for c in cells.iter_mut() {
                if *c & !allowed != 0 {
                    *c &= allowed;
                    changed = true;
                }
                if *c == 0 {
                    return false;
                }
            }
            let mut rest = required;
            while rest != 0 {
                let bit = rest & rest.wrapping_neg();
                rest ^= bit;
                let (mut at, mut count) = (0, 0);
                for (k, &c) in cells.iter().enumerate() {
                    if c & bit != 0 {
                        count += 1;
                        at = k;
                    }
                }
                if count == 0 {
                    return false;
                }
                if count == 1 && cells[at] != bit {
                    cells[at] = bit;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for k in 0..n {
            if now[k] != before[k] {
                let c = at(k);
                cand[c] = now[k];
                let other = if self.lay.hrun[c] as usize == r { self.lay.vrun[c] } else { self.lay.hrun[c] } as usize;
                if !queued[other] {
                    queued[other] = true;
                    dirty.push(other as u32);
                }
            }
        }
        true
    }

    fn fits(&self, r: usize) -> u16 {
        let run = self.combos.get(self.lay.runs[r].len as usize, self.sums[r] as usize);
        run.iter().fold(0, |a, &m| a | m)
    }

    /// The candidates and the cells that propagation alone, from the sums,
    /// leaves open. The sums are those of a filling, so there is no
    /// contradiction.
    fn stuck(&self) -> (Vec<u16>, Vec<u32>) {
        let lay = self.lay;
        let fits: Vec<u16> = (0..lay.runs.len()).map(|r| self.fits(r)).collect();
        let mut cand: Vec<u16> = (0..lay.hrun.len())
            .map(|i| if lay.white(i) { fits[lay.hrun[i] as usize] & fits[lay.vrun[i] as usize] } else { 0 })
            .collect();
        tick(cand.len());
        let held = self.propagate(&mut cand, (0..lay.runs.len() as u32).collect());
        debug_assert!(held);
        let open =
            (0..cand.len() as u32).filter(|&i| cand[i as usize] & cand[i as usize].wrapping_sub(1) != 0).collect();
        (cand, open)
    }

    fn propagate(&self, cand: &mut [u16], mut dirty: Vec<u32>) -> bool {
        let mut queued = vec![false; self.lay.runs.len()];
        for &r in &dirty {
            queued[r as usize] = true;
        }
        while let Some(r) = dirty.pop() {
            queued[r as usize] = false;
            if !self.run(r as usize, cand, &mut dirty, &mut queued) {
                return false;
            }
        }
        true
    }

    /// Whether the solution `digits` is the only one. Otherwise the cells
    /// that stay open (or, with a second solution found, differ), and how
    /// many propagation alone leaves open.
    fn unique(&self, digits: &[u8], search: bool) -> Result<(), (Vec<u32>, usize)> {
        let n = digits.len();
        let mut cand: Vec<u16> = (0..n).map(|i| if self.lay.white(i) { 0x1FF } else { 0 }).collect();
        let all: Vec<u32> = (0..self.lay.runs.len() as u32).collect();
        if !self.propagate(&mut cand, all) {
            return Err((Vec::new(), n));
        }
        let open =
            |cand: &[u16]| -> Vec<u32> { (0..n as u32).filter(|&i| cand[i as usize].count_ones() > 1).collect() };
        let first = open(&cand);
        if first.is_empty() {
            return Ok(());
        }
        if !search || first.len() > SEARCH_OPEN {
            let open = first.len();
            return Err((first, open));
        }
        let mut stack = vec![cand];
        let mut nodes = 0;
        while let Some(state) = stack.pop() {
            let Some(branch) = (0..n).filter(|&i| state[i].count_ones() > 1).min_by_key(|&i| state[i].count_ones())
            else {
                continue;
            };
            for d in 0..9 {
                if state[branch] >> d & 1 == 0 {
                    continue;
                }
                nodes += 1;
                if nodes > SEARCH_NODES {
                    let open = first.len();
                    return Err((first, open));
                }
                let mut child = state.clone();
                child[branch] = 1 << d;
                if !self.propagate(&mut child, vec![self.lay.hrun[branch], self.lay.vrun[branch]]) {
                    continue;
                }
                if child.iter().all(|c| c.count_ones() <= 1) {
                    let diff: Vec<u32> = (0..n as u32)
                        .filter(|&i| self.lay.white(i as usize) && child[i as usize] != 1 << (digits[i as usize] - 1))
                        .collect();
                    if !diff.is_empty() {
                        return Err((diff, first.len()));
                    }
                } else {
                    stack.push(child);
                }
            }
        }
        Ok(())
    }
}

fn make(w: usize, h: usize, hard: bool, rng: &mut Rng) -> Result<(Vec<bool>, Vec<u8>), String> {
    let n = w * h;
    let prove = n <= PROVE_LIMIT;
    let bias = if prove { if hard { 2 } else { 3 } } else { 1 };
    // Black cells make short runs, which the proof needs; without a proof
    // fewer of them make the better board.
    let percent = if prove { 100 - MIN_WHITE } else { 30 };
    let combos = Combos::new();
    let attempts = if prove { 300 } else { 100 };
    for _ in 0..attempts {
        let Some(black) = pattern(w, h, percent, rng) else { continue };
        let lay = Layout::build(w, h, &black)?;
        let whites: Vec<u32> = (0..n as u32).filter(|&i| lay.white(i as usize)).collect();
        let mut digits = vec![0u8; n];
        let mut avoid = vec![0u8; n];
        if !fill(&lay, &mut digits, &whites, &avoid, bias, 200 * n + 10_000, rng) {
            continue;
        }
        if !prove {
            return Ok((black, digits));
        }
        // Refill what is left open, going back whenever that leaves more open
        // than the best filling so far.
        let mut best = (usize::MAX, digits.clone());
        for _ in 0..ITERS {
            let sums = lay.sums(&digits);
            let solver = Solver { lay: &lay, sums: &sums, combos: &combos, pairs: None };
            let Err((mut cells, open)) = solver.unique(&digits, hard) else { return Ok((black, digits)) };
            if open <= best.0 {
                best = (open, digits.clone());
            } else {
                digits.copy_from_slice(&best.1);
                let Err((again, _)) =
                    Solver { lay: &lay, sums: &lay.sums(&digits), combos: &combos, pairs: None }.unique(&digits, hard)
                else {
                    return Ok((black, digits));
                };
                cells = again;
            }
            if cells.is_empty() {
                break;
            }
            // A run through one of them too, to get out of dead ends.
            let pick = cells[rng.below(cells.len())] as usize;
            let run = if rng.below(2) == 0 { lay.hrun[pick] } else { lay.vrun[pick] };
            cells.extend(lay.cells(run as usize).map(|c| c as u32));
            for &c in &cells {
                if digits[c as usize] != 0 {
                    avoid[c as usize] = digits[c as usize];
                    digits[c as usize] = 0;
                }
            }
            if !fill(&lay, &mut digits, &cells, &avoid, bias, 200 * n + 10_000, rng) {
                break;
            }
        }
    }
    Err("could not generate a Kakuro".into())
}

/// Other digits for a few open cells, judged by what solving their
/// surroundings alone then leaves open. The facts around them may no longer
/// hold, so this only proposes: the next solve from the sums judges.
struct Mender<'a> {
    lay: &'a Layout,
    combos: &'a Combos,
    pairs: &'a Pairs,
    sums: &'a mut [u8],
    queued: Vec<bool>,
}

impl Mender<'_> {
    fn mend(&mut self, from: usize, cand: &mut [u16], digits: &mut [u8], avoid: &mut [u8], bias: usize, rng: &mut Rng) {
        let lay = self.lay;
        let open = |c: u16| c & c.wrapping_sub(1) != 0;
        if !open(cand[from]) {
            return;
        }
        // The open cells joined to this one by runs, and all cells of their runs.
        let mut cluster = vec![from];
        let mut runs: Vec<u32> = Vec::new();
        let mut area: Vec<usize> = Vec::new();
        let mut k = 0;
        while k < cluster.len() {
            for r in [lay.hrun[cluster[k]], lay.vrun[cluster[k]]] {
                if !runs.contains(&r) {
                    runs.push(r);
                    for c in lay.cells(r as usize) {
                        area.push(c);
                        if open(cand[c]) && cluster.len() < CLUSTER && !cluster.contains(&c) {
                            cluster.push(c);
                        }
                    }
                }
            }
            k += 1;
        }
        area.sort_unstable();
        area.dedup();
        let mut around: Vec<u32> = area.iter().flat_map(|&c| [lay.hrun[c], lay.vrun[c]]).collect();
        around.sort_unstable();
        around.dedup();
        let saved: Vec<u16> = area.iter().map(|&c| cand[c]).collect();
        for _ in 0..TRIES {
            let before: Vec<u8> = area.iter().map(|&c| digits[c]).collect();
            let mut todo: Vec<u32> = cluster.iter().filter(|_| rng.below(2) == 0).map(|&c| c as u32).collect();
            todo.push(cluster[rng.below(cluster.len())] as u32);
            if !self.refill(&area, &todo, digits, avoid, bias, rng) {
                continue;
            }
            for &r in &around {
                self.sums[r as usize] = lay.cells(r as usize).map(|c| digits[c]).sum();
            }
            let solver = Solver { lay, sums: self.sums, combos: self.combos, pairs: Some(self.pairs) };
            for &c in &area {
                cand[c] = solver.fits(lay.hrun[c] as usize) & solver.fits(lay.vrun[c] as usize);
            }
            let mut dirty = around.clone();
            for &r in &dirty {
                self.queued[r as usize] = true;
            }
            let mut held = true;
            while let Some(r) = dirty.pop() {
                self.queued[r as usize] = false;
                held = held && solver.run(r as usize, cand, &mut dirty, &mut self.queued);
            }
            let left = area.iter().filter(|&&c| open(cand[c])).count();
            if held && left == 0 {
                return;
            }
            for (k, &c) in area.iter().enumerate() {
                cand[c] = saved[k];
                digits[c] = before[k];
            }
            for &r in &around {
                self.sums[r as usize] = lay.cells(r as usize).map(|c| digits[c]).sum();
            }
        }
        // Nothing settles it: any other digits, so that the next try differs.
        self.refill(&area, &[from as u32], digits, avoid, bias, rng);
    }

    /// [`fill`] within the runs of `area`: false, and nothing changed, where
    /// the cells of `todo` find no digits.
    fn refill(
        &self,
        area: &[usize],
        todo: &[u32],
        digits: &mut [u8],
        avoid: &mut [u8],
        bias: usize,
        rng: &mut Rng,
    ) -> bool {
        let lay = self.lay;
        let before: Vec<u8> = area.iter().map(|&c| digits[c]).collect();
        for &c in todo {
            let c = c as usize;
            if digits[c] != 0 {
                avoid[c] = digits[c];
                digits[c] = 0;
            }
        }
        for &c in todo {
            let c = c as usize;
            if digits[c] != 0 {
                continue;
            }
            let mut used = 0u16;
            for r in [lay.hrun[c], lay.vrun[c]] {
                for o in lay.cells(r as usize) {
                    used |= 1 << digits[o];
                }
            }
            let mut mask = 0x1FF & !(used >> 1);
            if avoid[c] != 0 && mask & !(1 << (avoid[c] - 1)) != 0 {
                mask &= !(1 << (avoid[c] - 1));
            }
            if mask == 0 {
                for (k, &o) in area.iter().enumerate() {
                    digits[o] = before[k];
                }
                return false;
            }
            let far = |d: u32| d.abs_diff(4);
            let mut d = rng.bit(mask as u64);
            for _ in 1..bias {
                let e = rng.bit(mask as u64);
                if far(e) > far(d) {
                    d = e;
                }
            }
            digits[c] = d as u8 + 1;
        }
        true
    }
}

/// A board with exactly one solution at any size. Digits are drawn anew, for
/// about half the cells that the solver leaves open, until it leaves none;
/// only those cells and whatever a dead end of the filling frees change, so
/// what was solved mostly stays so. The last solve, from the sums alone, is
/// the proof.
fn make_unique(w: usize, h: usize, hard: bool, rng: &mut Rng) -> Result<(Vec<bool>, Vec<u8>), String> {
    let n = w * h;
    // Small sums and large ones have few combinations. "Hard" has fewer.
    let bias = if hard { 3 } else { 8 };
    let budget = 200 * n + 10_000;
    let combos = Combos::new();
    let pairs = Pairs::new();
    for _ in 0..ATTEMPTS {
        // A little short of the most black there may be, which leaves some
        // to mend with.
        let Some(black) = pattern(w, h, 100 - MIN_WHITE - SPARE, rng) else { continue };
        let mut lay = Layout::build(w, h, &black)?;
        let count = (w..n).filter(|&i| i % w != 0 && black[i]).count();
        let mut p = Pattern { black, count, ..Pattern::new(w, h) };
        let whites: Vec<u32> = (0..n as u32).filter(|&i| lay.white(i as usize)).collect();
        let mut digits = vec![0u8; n];
        let mut avoid = vec![0u8; n];
        if !fill(&lay, &mut digits, &whites, &avoid, bias, budget, rng) {
            continue;
        }
        // Rounds since the fewest open cells last got fewer.
        let (mut best, mut since) = (usize::MAX, 0);
        while since < PATIENCE {
            let mut sums = lay.sums(&digits);
            let solver = Solver { lay: &lay, sums: &sums, combos: &combos, pairs: Some(&pairs) };
            let (mut cand, mut open) = solver.stuck();
            if open.is_empty() {
                return Ok((p.black, digits));
            }
            since = if open.len() < best { 0 } else { since + 1 };
            best = best.min(open.len());
            // Few cells that other digits do not settle: the pattern around
            // some of them is made anew.
            if since >= STALL && open.len() <= n / 2000 + 20 {
                for _ in 0..1 + open.len() / 8 {
                    p.redraw(open[rng.below(open.len())] as usize, rng);
                }
                if !p.cut_long(rng) {
                    break;
                }
                lay = Layout::build(w, h, &p.black)?;
                let zeros = lay.tidy(&mut digits);
                if !fill(&lay, &mut digits, &zeros, &avoid, bias, budget, rng) {
                    break;
                }
                since = 0;
                best = usize::MAX;
                continue;
            }
            // Few cells open: each cluster of them is tried with other
            // digits on its own, against what is solved around it.
            if open.len() <= n / 100 + 20 {
                let mut mender = Mender {
                    lay: &lay,
                    combos: &combos,
                    pairs: &pairs,
                    sums: &mut sums,
                    queued: vec![false; lay.runs.len()],
                };
                for &c in &open {
                    mender.mend(c as usize, &mut cand, &mut digits, &mut avoid, bias, rng);
                }
                continue;
            }
            let one = open[rng.below(open.len())];
            open.retain(|&c| c == one || rng.below(2) == 0);
            let before = digits.clone();
            for &c in &open {
                avoid[c as usize] = digits[c as usize];
                digits[c as usize] = 0;
            }
            if !fill(&lay, &mut digits, &open, &avoid, bias, budget, rng) {
                digits = before;
                since += 1;
            }
        }
    }
    Err("could not generate a Kakuro".into())
}

// ------------------------------------------------------------------ play

struct KakuroGame {
    w: usize,
    h: usize,
    lay: Layout,
    sums: Vec<u8>,
    sol: Vec<u8>,
    ent: Vec<u8>,
    /// Per run: 1 repeats a digit, 2 is full with the wrong sum.
    bad: Vec<u8>,
    empty: usize,
    dups: usize,
    wrongs: usize,
    /// 0..9 is the digit minus one, 9 the eraser.
    tool: usize,
    sel: Option<usize>,
}

enum KakuroMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl KakuroGame {
    fn status_of(&self, r: usize) -> u8 {
        let (mut mask, mut sum, mut filled, mut dup) = (0u16, 0u32, 0, false);
        for c in self.lay.cells(r) {
            let d = self.ent[c];
            if d != 0 {
                dup |= mask >> d & 1 != 0;
                mask |= 1 << d;
                sum += d as u32;
                filled += 1;
            }
        }
        dup as u8 | ((filled == self.lay.runs[r].len && sum != self.sums[r] as u32) as u8) << 1
    }

    fn set_status(&mut self, r: usize) {
        let old = self.bad[r];
        let new = self.status_of(r);
        self.dups = self.dups + (new & 1) as usize - (old & 1) as usize;
        self.wrongs = self.wrongs + (new >> 1) as usize - (old >> 1) as usize;
        self.bad[r] = new;
    }

    fn recount(&mut self) {
        self.empty = (0..self.w * self.h).filter(|&i| self.lay.white(i) && self.ent[i] == 0).count();
        self.dups = 0;
        self.wrongs = 0;
        for r in 0..self.bad.len() {
            self.bad[r] = self.status_of(r);
            self.dups += (self.bad[r] & 1) as usize;
            self.wrongs += (self.bad[r] >> 1) as usize;
        }
    }

    /// The move writing `d` (0 clears) to `i`, if it changes anything.
    fn write(&self, i: usize, d: u8) -> Option<KakuroMove> {
        (self.ent[i] != d).then_some(KakuroMove::Set(i as u32, d))
    }

    /// Whether `i` repeats a digit of one of its runs.
    fn repeated(&self, i: usize) -> bool {
        let d = self.ent[i];
        d != 0
            && [self.lay.hrun[i], self.lay.vrun[i]].iter().any(|&r| {
                self.bad[r as usize] & 1 != 0 && self.lay.cells(r as usize).any(|o| o != i && self.ent[o] == d)
            })
    }

    fn step(&mut self, dx: isize, dy: isize) -> Act<KakuroMove> {
        let Some(s) = self.sel else {
            self.sel = (0..self.w * self.h).find(|&i| self.lay.white(i));
            return Act::Redraw;
        };
        let (mut x, mut y) = ((s % self.w) as isize, (s / self.w) as isize);
        loop {
            x += dx;
            y += dy;
            if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
                return Act::None;
            }
            let i = y as usize * self.w + x as usize;
            if self.lay.white(i) {
                self.sel = Some(i);
                return Act::Redraw;
            }
        }
    }
}

impl Rules for KakuroGame {
    type Move = KakuroMove;

    /// The equal digits it clashes with.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let i = y * w + x;
        if x >= w || y >= h || !(self.lay.white(i) && self.repeated(i)) {
            return Vec::new();
        }
        let cells = [self.lay.hrun[i], self.lay.vrun[i]]
            .into_iter()
            .flat_map(|r| self.lay.cells(r as usize))
            .filter(|&j| self.ent[j] == self.ent[i]);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let i = self.sel?;
        let (x, y) = ((i % self.w) as f32, (i / self.w) as f32);
        Some([x, y, x + 1.0, y + 1.0])
    }

    fn label(&self, mv: &KakuroMove) -> Option<String> {
        let KakuroMove::Set(i, v) = *mv else { return None };
        let (r, c) = (i as usize / self.w + 1, i as usize % self.w + 1);
        Some(if v == 0 { format!("r{r}c{c} cleared") } else { format!("r{r}c{c} = {v}") })
    }

    fn input(&mut self, input: &Input) -> Act<KakuroMove> {
        match *input {
            Input::Down { x, y, button } if button != Button::Middle => {
                let Some(i) = cell_at(x, y, self.w, self.h).filter(|&i| self.lay.white(i)) else { return Act::None };
                let moved = self.sel != Some(i);
                self.sel = Some(i);
                let d = match button {
                    Button::Left if self.tool < 9 && self.ent[i] != self.tool as u8 + 1 => self.tool as u8 + 1,
                    _ => 0,
                };
                match self.write(i, d) {
                    Some(mv) => Act::Move(mv),
                    None if moved => Act::Redraw,
                    None => Act::None,
                }
            }
            Input::Key(k) => {
                let d = match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
                    Some(d) => d as u8,
                    None => match k {
                        key::BACKSPACE => 0,
                        key::LEFT => return self.step(-1, 0),
                        key::RIGHT => return self.step(1, 0),
                        key::UP => return self.step(0, -1),
                        key::DOWN => return self.step(0, 1),
                        _ => return Act::None,
                    },
                };
                let tool = if d == 0 { 9 } else { d as usize - 1 };
                let changed = self.tool != tool;
                self.tool = tool;
                match self.sel {
                    Some(i) => {
                        let write = if d != 0 && self.ent[i] == d { 0 } else { d };
                        match self.write(i, write) {
                            Some(mv) => Act::Move(mv),
                            None if changed => Act::Redraw,
                            None => Act::None,
                        }
                    }
                    None if changed => Act::Redraw,
                    None => Act::None,
                }
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: KakuroMove) -> KakuroMove {
        match mv {
            KakuroMove::Set(i, d) => {
                let i = i as usize;
                let old = self.ent[i];
                self.ent[i] = d;
                self.empty = self.empty + (d == 0) as usize - (old == 0) as usize;
                self.set_status(self.lay.hrun[i] as usize);
                self.set_status(self.lay.vrun[i] as usize);
                KakuroMove::Set(i as u32, old)
            }
            KakuroMove::All(new) => {
                let old = std::mem::replace(&mut self.ent, new);
                self.recount();
                KakuroMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.dups == 0 && self.wrongs == 0
    }

    fn solve_move(&self) -> KakuroMove {
        KakuroMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<KakuroMove>> {
        crate::game::cell_steps(&self.ent, |i, _| self.sol[i], |i, v| KakuroMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let mut s = format!("{} cell{} empty.", self.empty, if self.empty == 1 { "" } else { "s" });
        let bad = self.dups + self.wrongs;
        if bad > 0 {
            s.push_str(&format!(" {bad} run{} wrong.", if bad == 1 { "" } else { "s" }));
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (1..=9).map(|d| Tool { label: d.to_string(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(9);
        self.sel = None;
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let light = t.cell > 0x808080;
        let black = if light { 0x34322E } else { 0x0B0C0E };
        let clue_ink = if light { t.cell } else { t.ink };
        let fill = |i: usize| -> u32 {
            if !self.lay.white(i) {
                black
            } else if (s > 1 && self.ent[i] != 0) || (s == 1 && self.sel == Some(i)) {
                t.accent_bg
            } else {
                t.cell
            }
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = fill(y * w + x);
                let start = x;
                x += s;
                while x < x1 && fill(y * w + x) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s == 1 && v.scale >= 5.0 {
            c.grid(v, t, w, h, 0, 0);
        } else {
            c.frame(t, w, h);
        }
        if s == 1 && v.scale >= 9.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let (fx, fy) = (x as f32, y as f32);
                    if self.lay.white(i) {
                        let d = self.ent[i];
                        if d != 0 {
                            let colour = if self.repeated(i) { t.err } else { t.accent };
                            c.num(fx + 0.5, fy + 0.52, 0.62, colour, d as u64);
                        }
                        continue;
                    }
                    let right = (x + 1 < w && self.lay.white(i + 1)).then(|| self.lay.hrun[i + 1] as usize);
                    let down = (y + 1 < h && self.lay.white(i + w)).then(|| self.lay.vrun[i + w] as usize);
                    if right.is_none() && down.is_none() {
                        continue;
                    }
                    c.line(fx, fy, fx + 1.0, fy + 1.0, 0.04, t.ink_soft);
                    if v.scale >= 14.0 {
                        let ink = |r: usize| if self.bad[r] != 0 { t.err } else { clue_ink };
                        if let Some(r) = right {
                            c.num(fx + 0.71, fy + 0.3, 0.36, ink(r), self.sums[r] as u64);
                        }
                        if let Some(r) = down {
                            c.num(fx + 0.29, fy + 0.74, 0.36, ink(r), self.sums[r] as u64);
                        }
                    }
                }
            }
            if let Some(i) = self.sel {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                c.line(x + 0.04, y + 0.04, x + 0.96, y + 0.04, 0.07, t.accent);
                c.line(x + 0.04, y + 0.96, x + 0.96, y + 0.96, 0.07, t.accent);
                c.line(x + 0.04, y + 0.04, x + 0.04, y + 0.96, 0.07, t.accent);
                c.line(x + 0.96, y + 0.04, x + 0.96, y + 0.96, 0.07, t.accent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn parse(desc: &[u8]) -> (usize, usize, Vec<bool>, Vec<u8>) {
        let mut r = Reader::new(desc);
        let (w, h) = (r.range(4, MAX_SIDE).unwrap(), r.range(4, MAX_SIDE).unwrap());
        let bits = r.take((w * h).div_ceil(8)).unwrap();
        let black: Vec<bool> = (0..w * h).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        let mut sol = vec![0u8; w * h];
        for i in 0..w * h {
            if !black[i] {
                sol[i] = r.u8().unwrap();
            }
        }
        (w, h, black, sol)
    }

    fn build(w: usize, h: usize, hard: bool, seed: u64) -> (Vec<bool>, Vec<u8>) {
        make(w, h, hard, &mut Rng::new(seed)).unwrap()
    }

    fn check_rules(w: usize, h: usize, black: &[bool], sol: &[u8]) {
        let lay = Layout::build(w, h, black).expect("runs are 2 to 9 long");
        for r in 0..lay.runs.len() {
            let mut mask = 0u16;
            for c in lay.cells(r) {
                assert!((1..=9).contains(&sol[c]));
                mask |= 1 << sol[c];
            }
            assert_eq!(mask.count_ones() as usize, lay.runs[r].len as usize, "repeated digit");
        }
        // Half-turn symmetry of the inner area.
        for y in 1..h {
            for x in 1..w {
                assert_eq!(black[y * w + x], black[(h - y) * w + (w - x)]);
            }
        }
    }

    /// Independent count of solutions (up to 2) by plain backtracking.
    fn brute(w: usize, h: usize, black: &[bool], sums: &[u8]) -> usize {
        let lay = Layout::build(w, h, black).unwrap();
        let order: Vec<usize> = (0..w * h).filter(|&i| !black[i]).collect();
        let mut d = vec![0u8; w * h];
        let mut count = 0;
        let mut k = 0;
        let mut next = vec![0u8; order.len() + 1];
        loop {
            if k == order.len() {
                count += 1;
                if count == 2 {
                    return 2;
                }
                k -= 1;
                continue;
            }
            let c = order[k];
            next[k] += 1;
            let mut v = next[k];
            let mut placed = false;
            while v <= 9 {
                d[c] = v;
                let ok = [lay.hrun[c], lay.vrun[c]].iter().all(|&r| {
                    let (mut sum, mut full, mut seen) = (0u32, true, 0u16);
                    for o in lay.cells(r as usize) {
                        if d[o] == 0 {
                            full = false;
                            continue;
                        }
                        if seen >> d[o] & 1 != 0 {
                            return false;
                        }
                        seen |= 1 << d[o];
                        sum += d[o] as u32;
                    }
                    sum <= sums[r as usize] as u32 && (!full || sum == sums[r as usize] as u32)
                });
                if ok {
                    placed = true;
                    break;
                }
                v += 1;
            }
            if placed {
                next[k] = v;
                k += 1;
                if k < order.len() {
                    next[k] = 0;
                }
            } else {
                d[c] = 0;
                next[k] = 0;
                if k == 0 {
                    return count;
                }
                k -= 1;
                d[order[k]] = 0;
            }
        }
    }

    /// At least 55% white inside, one white region.
    fn check_shape(w: usize, h: usize, black: &[bool]) {
        let white = black.iter().filter(|b| !**b).count();
        let inner = (w - 1) * (h - 1);
        assert!(white * 100 >= inner * 55, "{white} white of {inner}");
        let mut seen = black.to_vec();
        let mut stack = vec![black.iter().position(|b| !b).unwrap()];
        seen[stack[0]] = true;
        let mut reached = 0;
        while let Some(i) = stack.pop() {
            reached += 1;
            // Neighbours across the board's edge are in the black first column.
            for n in [i - 1, i + 1, i - w, i + w] {
                if n < w * h && !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            }
        }
        assert_eq!(reached, white, "white cells in pieces");
    }

    #[test]
    fn presets_are_mostly_white() {
        let puzzle = &Kakuro as &dyn Puzzle;
        for (name, params) in puzzle.presets() {
            let p = Params::parse(puzzle.params(), params).unwrap();
            let (w, h) = (p.usize("w"), p.usize("h"));
            let seeds = match *name {
                "8x8" => 20,
                "600x400" => 3,
                _ => 2,
            };
            for seed in 0..seeds {
                let desc = puzzle.generate(&p, &mut Rng::new(seed)).unwrap();
                let (_, _, black, sol) = parse(&desc);
                // The runs are 2 to 9 long, or this fails.
                check_rules(w, h, &black, &sol);
                check_shape(w, h, &black);
                // Uniqueness, by the generator's own solver up to its limit and
                // by backtracking where that is affordable.
                if w * h <= PROVE_LIMIT {
                    let lay = Layout::build(w, h, &black).unwrap();
                    let (sums, combos) = (lay.sums(&sol), Combos::new());
                    let solver = Solver { lay: &lay, sums: &sums, combos: &combos, pairs: None };
                    assert!(solver.unique(&sol, p.get("diff") == 1).is_ok(), "{name} seed {seed}");
                    if w * h <= 64 {
                        assert_eq!(brute(w, h, &black, &sums), 1, "{name} seed {seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn runs_are_valid_in_every_size() {
        for (w, h) in [(4, 4), (5, 9), (8, 8), (14, 12), (25, 20), (60, 50)] {
            for seed in 0..4 {
                for hard in [false, true] {
                    let (black, sol) = build(w, h, hard, seed);
                    check_rules(w, h, &black, &sol);
                    check_shape(w, h, &black);
                }
            }
        }
    }

    #[test]
    fn long_narrow_boards_are_made() {
        for (w, h) in [(4, 11), (11, 4), (4, 40), (41, 4), (4, 13), (4, 14), (4, 200), (1000, 4), (5, 40)] {
            for seed in 0..4 {
                let (black, sol) = build(w, h, false, seed);
                check_rules(w, h, &black, &sol);
                assert!(black.iter().filter(|b| !**b).count() * 100 >= (w - 1) * (h - 1) * 55);
            }
        }
    }

    #[test]
    fn small_boards_have_exactly_one_solution() {
        for (w, h) in [(4, 4), (5, 5), (6, 6), (6, 5), (7, 7)] {
            for seed in 0..5 {
                for hard in [false, true] {
                    let (black, sol) = build(w, h, hard, seed * 7 + w as u64);
                    let lay = Layout::build(w, h, &black).unwrap();
                    assert_eq!(brute(w, h, &black, &lay.sums(&sol)), 1, "{w}x{h} seed {seed} hard {hard}");
                }
            }
        }
    }

    #[test]
    fn brute_force_sees_ambiguity() {
        // 2x2 white block with sums 3/3 across and down: {1,2} either way.
        let (w, h) = (4, 4);
        let mut black = vec![true; w * h];
        for y in 1..3 {
            for x in 1..3 {
                black[y * w + x] = false;
            }
        }
        assert_eq!(brute(w, h, &black, &[3, 3, 3, 3]), 2);
    }

    #[test]
    fn typing_the_solution_wins() {
        let puzzle = &Kakuro as &dyn Puzzle;
        let params = Params::parse(puzzle.params(), "w=9,h=8,diff=hard").unwrap();
        let desc = puzzle.generate(&params, &mut Rng::new(5)).unwrap();
        let (w, h, black, sol) = parse(&desc);
        let mut game = puzzle.load(&desc).unwrap();
        for i in 0..w * h {
            if black[i] {
                continue;
            }
            assert!(!game.solved());
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            // A right click selects the cell and clears it; the key then writes.
            game.input(&Input::Down { x, y, button: Button::Right });
            game.input(&Input::Up { x, y, button: Button::Right });
            game.input(&Input::Key('0' as u32 + sol[i] as u32));
            assert!(game.status().contains("empty"));
        }
        assert!(game.solved(), "{}", game.status());
        assert!(game.status().starts_with("0 cells empty."));
        // A wrong digit breaks it, a right click clears it.
        let i = (0..w * h).find(|&i| !black[i]).unwrap();
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button: Button::Right });
        assert!(!game.solved());
        assert!(game.status().starts_with("1 cell empty."));
        game.undo();
        assert!(game.solved());
    }

    fn hash(params: &str, seed: &str) -> u64 {
        let d = crate::generate("kakuro", params, seed).unwrap();
        d.iter().fold(0xcbf29ce484222325, |x, &b| (x ^ b as u64).wrapping_mul(0x100000001b3))
    }

    #[test]
    fn unique_off_is_what_it_was() {
        for (params, seed, was) in [
            ("w=4,h=4,diff=easy", "a", 0xbc79f24158803084),
            ("w=6,h=6,diff=hard", "b", 0xc8b358bfb84ad9f9),
            ("w=10,h=10,diff=easy", "a", 0xb7785f9d3fcf975c),
            ("w=25,h=20,diff=hard", "a", 0x9b8c14821300df80),
            ("w=28,h=28,diff=easy", "b", 0x72c289b883af996e),
            ("w=29,h=29,diff=easy", "a", 0xdc186b104016515c),
            ("w=40,h=30,diff=hard", "b", 0xca49ab569c75b7c0),
            ("w=100,h=70,diff=easy", "a", 0xda3481f40fea1b30),
            ("w=4,h=40,diff=hard", "a", 0xa9924cdd026384fe),
        ] {
            assert_eq!(hash(params, seed), was, "{params} {seed}");
            assert_eq!(hash(&format!("{params},unique=off"), seed), was, "{params} {seed}");
        }
    }

    /// The generator of unique boards itself, and the setting, on boards
    /// small enough to count every filling.
    #[test]
    fn unique_small_boards_have_exactly_one_solution() {
        for (w, h) in [(4, 4), (4, 7), (7, 4), (5, 5), (6, 6), (6, 7), (4, 11), (11, 4)] {
            for seed in 0..12 {
                for hard in [false, true] {
                    let (black, sol) = make_unique(w, h, hard, &mut Rng::new(seed)).unwrap();
                    check_rules(w, h, &black, &sol);
                    // No long board 4 wide is in one piece, see `Pattern::bar`.
                    if w.min(h) > 4 || w.max(h) <= 10 {
                        check_shape(w, h, &black);
                    }
                    let lay = Layout::build(w, h, &black).unwrap();
                    assert_eq!(brute(w, h, &black, &lay.sums(&sol)), 1, "{w}x{h} seed {seed} hard {hard}");
                }
            }
        }
        for seed in 0..10 {
            let desc = crate::generate("kakuro", "w=6,h=6,diff=hard,unique=on", &format!("s{seed}")).unwrap();
            let (w, h, black, sol) = parse(&desc);
            let lay = Layout::build(w, h, &black).unwrap();
            assert_eq!(brute(w, h, &black, &lay.sums(&sol)), 1, "seed {seed}");
        }
    }

    /// Above [`PROVE_LIMIT`]: the sums alone settle every cell.
    #[test]
    fn unique_large_boards_are_proven() {
        for (w, h, seed) in [(29, 29, 0), (40, 30, 1), (100, 70, 2), (4, 300, 3), (300, 4, 4)] {
            let (desc, work) = crate::work::counted(|| {
                crate::generate("kakuro", &format!("w={w},h={h},unique=on"), &seed.to_string()).unwrap()
            });
            crate::work::within(work, 1000, w * h);
            let (_, _, black, sol) = parse(&desc);
            check_rules(w, h, &black, &sol);
            if w.min(h) > 4 {
                check_shape(w, h, &black);
            }
            let lay = Layout::build(w, h, &black).unwrap();
            let (sums, combos, pairs) = (lay.sums(&sol), Combos::new(), Pairs::new());
            let solver = Solver { lay: &lay, sums: &sums, combos: &combos, pairs: Some(&pairs) };
            assert_eq!(solver.stuck().1, Vec::<u32>::new(), "{w}x{h}");
        }
    }

    /// The fast rule for runs of 2 leaves each cell the digits that have a
    /// partner in the other, and no others.
    #[test]
    fn pairs_are_exact() {
        let pairs = Pairs::new();
        for sum in 3..=17 {
            for other in 0..512usize {
                let want = (1..=9)
                    .filter(|&d| (1..=9).any(|e| d != e && d + e == sum && other >> (e - 1) & 1 != 0))
                    .fold(0u16, |m, d| m | 1 << (d - 1));
                assert_eq!(pairs.0[sum * 512 + other], want, "sum {sum} other {other}");
            }
        }
    }

    #[test]
    fn largest_preset_is_quick() {
        let t = Instant::now();
        let (black, sol) = build(600, 400, false, 1);
        println!("600x400 generated in {:?}", t.elapsed());
        check_rules(600, 400, &black, &sol);
    }
}
