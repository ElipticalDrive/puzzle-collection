//! Kakuro: fill the white cells of a crossword-like grid with digits 1 to 9
//! so that every run adds up to its clue and repeats no digit.
//!
//! Generation:
//! 1. A black pattern, half-turn symmetric over the area inside the black
//!    first row and column, repaired until every white run (both directions)
//!    is 2 to 9 cells long.
//! 2. Digits by randomized filling: each cell takes a digit unused in both of
//!    its runs. On a dead end the cells of both runs are cleared and refilled,
//!    so repair stays local.
//! 3. Sums follow. Up to [`PROVE_LIMIT`] cells a solver proves the solution
//!    unique: per cell a 9-bit candidate set, per run the digit sets that fit
//!    its sum and length (from a table of combinations), singles and hidden
//!    singles; "hard" adds a bounded search. Where the proof fails, the cells
//!    left ambiguous are refilled with other digits and the sums recomputed.
//!    Above the limit any valid filling is kept.
//!
//! The pattern is not forced to be one connected region.

use crate::game::cell_at;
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
const NONE: u32 = u32::MAX;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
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
         digit. Up to 800 cells the solution is unique (hard needs some trial and error); on larger boards \
         any filling that obeys the rules wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6x6", "w=6,h=6,diff=easy"),
            ("8x8", "w=8,h=8,diff=easy"),
            ("10x10, hard", "w=10,h=10,diff=hard"),
            ("14x12", "w=14,h=12,diff=easy"),
            ("25x20", "w=25,h=20,diff=easy"),
            ("100x70", "w=100,h=70,diff=easy"),
            ("600x400", "w=600,h=400,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (black, digits) = make(w, h, p.get("diff") == 1, rng)?;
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

    fn sums(&self, digits: &[u8]) -> Vec<u8> {
        (0..self.runs.len()).map(|r| self.cells(r).map(|c| digits[c]).sum()).collect()
    }
}

// ------------------------------------------------------------- generation

/// A half-turn symmetric black pattern with every run 2 to 9 long.
fn pattern(w: usize, h: usize, density: usize, rng: &mut Rng) -> Vec<bool> {
    let mut black = vec![false; w * h];
    black[..w].fill(true);
    for y in 0..h {
        black[y * w] = true;
    }
    let mirror = |i: usize| (h - i / w) * w + (w - i % w);
    for y in 1..h {
        for x in 1..w {
            if rng.below(100) < density {
                black[y * w + x] = true;
                black[mirror(y * w + x)] = true;
            }
        }
    }
    loop {
        let mut changed = false;
        for vertical in [false, true] {
            let (outer, inner, so, si) = if vertical { (w, h, 1, w) } else { (h, w, w, 1) };
            for o in 1..outer {
                let mut i = 1;
                while i < inner {
                    if black[o * so + i * si] {
                        i += 1;
                        continue;
                    }
                    let a = i;
                    while i < inner && !black[o * so + i * si] {
                        i += 1;
                    }
                    let len = i - a;
                    let cut = if len == 1 {
                        Some(a)
                    } else if len > 9 {
                        let hi = 8.min(len - 3);
                        Some(a + 2 + rng.below(hi - 1))
                    } else {
                        None
                    };
                    if let Some(p) = cut {
                        let slot = o * so + p * si;
                        black[slot] = true;
                        black[mirror(slot)] = true;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return black;
        }
    }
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
}

impl Solver<'_> {
    /// Narrow the candidates of one run. False on a contradiction.
    fn run(&self, r: usize, cand: &mut [u16], dirty: &mut Vec<u32>, queued: &mut [bool]) -> bool {
        let run = self.lay.runs[r];
        let n = run.len as usize;
        let cells: Vec<usize> = self.lay.cells(r).collect();
        let before: Vec<u16> = cells.iter().map(|&c| cand[c]).collect();
        let valid = self.combos.get(n, self.sums[r] as usize);
        loop {
            let mut changed = false;
            let mut singles = 0u16;
            for &c in &cells {
                if cand[c].count_ones() == 1 {
                    if singles & cand[c] != 0 {
                        return false;
                    }
                    singles |= cand[c];
                }
            }
            let mut union = 0u16;
            for &c in &cells {
                if cand[c].count_ones() > 1 && cand[c] & singles != 0 {
                    cand[c] &= !singles;
                    changed = true;
                }
                union |= cand[c];
            }
            let (mut allowed, mut required) = (0u16, 0x1FFu16);
            for &m in valid {
                if m & !union == 0 && cells.iter().all(|&c| cand[c] & m != 0) {
                    allowed |= m;
                    required &= m;
                }
            }
            if allowed == 0 {
                return false;
            }
            for &c in &cells {
                if cand[c] & !allowed != 0 {
                    cand[c] &= allowed;
                    changed = true;
                }
                if cand[c] == 0 {
                    return false;
                }
            }
            for d in 0..9 {
                if required >> d & 1 != 0 {
                    let mut at = NONE;
                    let mut count = 0;
                    for &c in &cells {
                        if cand[c] >> d & 1 != 0 {
                            count += 1;
                            at = c as u32;
                        }
                    }
                    if count == 0 {
                        return false;
                    }
                    if count == 1 && cand[at as usize] != 1 << d {
                        cand[at as usize] = 1 << d;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (k, &c) in cells.iter().enumerate() {
            if cand[c] != before[k] {
                let other = if self.lay.hrun[c] as usize == r { self.lay.vrun[c] } else { self.lay.hrun[c] } as usize;
                if !queued[other] {
                    queued[other] = true;
                    dirty.push(other as u32);
                }
            }
        }
        true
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
    /// that stay open (or, with a second solution found, differ).
    fn unique(&self, digits: &[u8], search: bool) -> Result<(), Vec<u32>> {
        let n = digits.len();
        let mut cand: Vec<u16> = (0..n).map(|i| if self.lay.white(i) { 0x1FF } else { 0 }).collect();
        let all: Vec<u32> = (0..self.lay.runs.len() as u32).collect();
        if !self.propagate(&mut cand, all) {
            return Err(Vec::new());
        }
        let open =
            |cand: &[u16]| -> Vec<u32> { (0..n as u32).filter(|&i| cand[i as usize].count_ones() > 1).collect() };
        let first = open(&cand);
        if first.is_empty() {
            return Ok(());
        }
        if !search || first.len() > SEARCH_OPEN {
            return Err(first);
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
                    return Err(first);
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
                        return Err(diff);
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
    let combos = Combos::new();
    let attempts = if prove { 300 } else { 20 };
    for attempt in 0..attempts {
        let density = if attempt < attempts / 2 { 22 } else { 12 };
        let black = pattern(w, h, density, rng);
        let lay = Layout::build(w, h, &black)?;
        let whites: Vec<u32> = (0..n as u32).filter(|&i| lay.white(i as usize)).collect();
        if whites.len() * 4 < (w - 1) * (h - 1) {
            continue;
        }
        let mut digits = vec![0u8; n];
        let mut avoid = vec![0u8; n];
        if !fill(&lay, &mut digits, &whites, &avoid, bias, 200 * n + 10_000, rng) {
            continue;
        }
        if !prove {
            return Ok((black, digits));
        }
        for _ in 0..ITERS {
            let sums = lay.sums(&digits);
            let solver = Solver { lay: &lay, sums: &sums, combos: &combos };
            let Err(cells) = solver.unique(&digits, hard) else { return Ok((black, digits)) };
            if cells.is_empty() {
                break;
            }
            for &c in &cells {
                avoid[c as usize] = digits[c as usize];
                digits[c as usize] = 0;
            }
            if !fill(&lay, &mut digits, &cells, &avoid, bias, 200 * n + 10_000, rng) {
                break;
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

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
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

    #[test]
    fn runs_are_valid_in_every_size() {
        for (w, h) in [(4, 4), (5, 9), (8, 8), (14, 12), (25, 20), (60, 50)] {
            for seed in 0..4 {
                for hard in [false, true] {
                    let (black, sol) = build(w, h, hard, seed);
                    check_rules(w, h, &black, &sol);
                }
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

    #[test]
    fn largest_preset_is_quick() {
        let t = Instant::now();
        let (black, sol) = build(600, 400, false, 1);
        println!("600x400 generated in {:?}", t.elapsed());
        check_rules(600, 400, &black, &sol);
    }
}
