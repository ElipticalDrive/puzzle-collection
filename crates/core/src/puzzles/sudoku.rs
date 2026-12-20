//! Sudoku with boxes of any shape: `bw` columns wide and `bh` rows tall, on
//! an n×n grid with n = bw·bh (up to 64×64, so candidate sets fit a `u64`).
//! Every row, column and box holds each of 1..=n once, and the solution is
//! unique.
//!
//! Generation:
//! 1. A full grid from a shifted pattern, shuffled by permuting rows within
//!    bands, bands, columns within stacks, stacks and digits.
//! 2. Every cell in random order loses its clue if the puzzle can still be
//!    solved at the chosen difficulty.
//!    Easy means by naked and hidden singles alone, which also proves the
//!    solution unique; it stops at a clue target (38 of 81 on 9×9) and leaves
//!    every box a third of its side in clues.
//!    Hard digs as far as it can, also accepting a puzzle that backtracking
//!    proves unique (up to 16×16, with a node budget; over budget counts as
//!    not unique). A board that singles still solve is thrown away and another
//!    dug; after a bounded number of those, the one with the fewest clues is
//!    kept. Larger boards accept singles only, so hard is just the minimum.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View, Writer,
};

pub struct Sudoku;

const MAX_BOX: usize = 8;
/// Largest board on which "hard" searches; above it hard is the same as easy.
const SEARCH_LIMIT: usize = 16;
/// Search nodes one uniqueness check may spend.
const NODE_BUDGET: usize = 20000;
/// Boards a hard puzzle may dig in search of one that singles do not solve,
/// up to 9×9 and above.
const ATTEMPTS: [usize; 2] = [40, 4];
/// Smallest scale (pixels per cell) at which digits are drawn.
const TEXT_SCALE: f32 = 10.0;
/// Smallest pencil mark text height in pixels.
const MARK_PIXELS: f32 = 6.0;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("bw", "Box width", 2, MAX_BOX as i64, 3),
    ParamSpec::int("bh", "Box height", 2, MAX_BOX as i64, 3),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
];

impl Puzzle for Sudoku {
    fn id(&self) -> &'static str {
        "sudoku"
    }
    fn name(&self) -> &'static str {
        "Sudoku"
    }
    fn blurb(&self) -> &'static str {
        "Fill the grid so that every row, column and box holds each digit exactly once."
    }
    fn help(&self) -> &'static str {
        "Pick a digit in the toolbar (or press its key, 1-9; 0 erases), then click an empty cell to place it; \
         click a cell holding that digit again to clear it. Right-click an empty cell to toggle a pencil mark \
         of the chosen digit. Click a given cell to choose its digit. Clashing digits turn red. Every puzzle \
         has exactly one solution. Easy ones start with many clues and need only singles: a cell with one \
         possible digit, or a digit with one possible cell in a row, column or box. Hard ones keep no clue they \
         can do without and need more than singles: comparing candidates, or trying a digit and following it. \
         A small board that cannot be that hard gets as few clues as were found, and above 16x16 hard boards \
         have fewer clues but still need only singles."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("9x9, easy", "bw=3,bh=3,diff=easy"),
            ("4x4", "bw=2,bh=2,diff=easy"),
            ("6x6", "bw=3,bh=2,diff=easy"),
            ("9x9, hard", "bw=3,bh=3,diff=hard"),
            ("12x12", "bw=4,bh=3,diff=easy"),
            ("16x16", "bw=4,bh=4,diff=easy"),
            ("25x25", "bw=5,bh=5,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (bw, bh, hard) = (p.usize("bw"), p.usize("bh"), p.get("diff") == 1);
        let (sol, clue) = make(bw, bh, hard, rng);
        let mut out = Writer::new();
        out.var(bw as u64);
        out.var(bh as u64);
        for (s, given) in sol.iter().zip(&clue) {
            out.u8(*s | if *given { 0x80 } else { 0 });
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let bw = r.range(2, MAX_BOX)?;
        let bh = r.range(2, MAX_BOX)?;
        let n = bw * bh;
        let mut sol = Vec::with_capacity(n * n);
        let mut given = Vec::with_capacity(n * n);
        for &b in r.take(n * n)? {
            let v = b & 0x7F;
            if v == 0 || v as usize > n {
                return Err("puzzle description is corrupt".into());
            }
            sol.push(v);
            given.push(b & 0x80 != 0);
        }
        let val = sol.iter().zip(&given).map(|(&s, &g)| if g { s } else { 0 }).collect();
        let mut game = SudokuGame {
            n,
            bw,
            bh,
            sol,
            given,
            val,
            marks: vec![0; n * n],
            cnt: vec![0; 3 * n * n],
            filled: 0,
            to_fill: 0,
            diff: 0,
            tool: 0,
        };
        game.recount();
        game.to_fill = game.given.iter().filter(|&&g| !g).count();
        Ok(Session::boxed(game))
    }
}

/// A full valid grid, as values 1..=n in row-major order.
fn full_grid(bw: usize, bh: usize, rng: &mut Rng) -> Vec<u8> {
    let n = bw * bh;
    // Bands of bh rows (there are bw of them) and stacks of bw columns (bh of them).
    let order = |groups: usize, size: usize, rng: &mut Rng| -> Vec<usize> {
        let mut g: Vec<usize> = (0..groups).collect();
        rng.shuffle(&mut g);
        let mut out = Vec::with_capacity(groups * size);
        for band in g {
            let mut inner: Vec<usize> = (0..size).collect();
            rng.shuffle(&mut inner);
            out.extend(inner.into_iter().map(|i| band * size + i));
        }
        out
    };
    let rows = order(bw, bh, rng);
    let cols = order(bh, bw, rng);
    let mut digits: Vec<u8> = (1..=n as u8).collect();
    rng.shuffle(&mut digits);
    let mut grid = Vec::with_capacity(n * n);
    for &r in &rows {
        for &c in &cols {
            grid.push(digits[(bw * (r % bh) + r / bh + c) % n]);
        }
    }
    grid
}

/// The geometry shared by every solve: which three units each cell is in.
struct Solver {
    n: usize,
    full: u64,
    /// Per cell: its row, column and box, as indices `0..3n` (rows, then columns, then boxes).
    units: Vec<[u16; 3]>,
}

impl Solver {
    fn new(bw: usize, bh: usize) -> Solver {
        let n = bw * bh;
        let units = (0..n * n)
            .map(|i| {
                let (r, c) = (i / n, i % n);
                [r as u16, (n + c) as u16, (2 * n + (r / bh) * bh + c / bw) as u16]
            })
            .collect();
        Solver { n, full: u64::MAX >> (64 - n), units }
    }
}

/// A partly filled board with the digits used in each unit.
#[derive(Clone)]
struct Grid<'a> {
    s: &'a Solver,
    vals: Vec<u8>,
    used: Vec<u64>,
}

impl<'a> Grid<'a> {
    fn new(s: &'a Solver, vals: Vec<u8>) -> Grid<'a> {
        let mut g = Grid { s, vals: vec![0; vals.len()], used: vec![0; 3 * s.n] };
        for (i, &v) in vals.iter().enumerate() {
            if v != 0 {
                g.put(i, 1 << (v - 1));
            }
        }
        g
    }

    fn cand(&self, i: usize) -> u64 {
        let [a, b, c] = self.s.units[i];
        self.s.full & !(self.used[a as usize] | self.used[b as usize] | self.used[c as usize])
    }

    fn put(&mut self, i: usize, bit: u64) {
        self.vals[i] = bit.trailing_zeros() as u8 + 1;
        for u in self.s.units[i] {
            self.used[u as usize] |= bit;
        }
    }

    fn take(&mut self, i: usize, bit: u64) {
        self.vals[i] = 0;
        for u in self.s.units[i] {
            self.used[u as usize] &= !bit;
        }
    }

    fn empties(&self) -> Vec<u16> {
        (0..self.vals.len() as u16).filter(|&i| self.vals[i as usize] == 0).collect()
    }

    /// Fill in everything that naked and hidden singles give. True when the
    /// board ends up full (false too if the board contradicts itself).
    fn logic(&mut self) -> bool {
        let n = self.s.n;
        let mut empties = self.empties();
        let mut once = vec![0u64; 3 * n];
        let mut twice = vec![0u64; 3 * n];
        loop {
            let mut progress = false;
            // Naked singles, placed as they are found.
            let mut k = 0;
            for j in 0..empties.len() {
                let i = empties[j] as usize;
                let c = self.cand(i);
                if c == 0 {
                    return false;
                }
                if c & (c - 1) == 0 {
                    self.put(i, c);
                    progress = true;
                } else {
                    empties[k] = i as u16;
                    k += 1;
                }
            }
            empties.truncate(k);
            if empties.is_empty() {
                return true;
            }
            // Hidden singles: a digit with one candidate cell in a unit.
            once.fill(0);
            twice.fill(0);
            for &i in &empties {
                let c = self.cand(i as usize);
                for u in self.s.units[i as usize] {
                    twice[u as usize] |= once[u as usize] & c;
                    once[u as usize] |= c;
                }
            }
            for &i in &empties {
                let i = i as usize;
                let mut m = 0;
                for u in self.s.units[i] {
                    m |= once[u as usize] & !twice[u as usize];
                }
                m &= self.cand(i);
                if m != 0 {
                    if m & (m - 1) != 0 {
                        return false;
                    }
                    self.put(i, m);
                    progress = true;
                }
            }
            empties.retain(|&i| self.vals[i as usize] == 0);
            if empties.is_empty() {
                return true;
            }
            if !progress {
                return false;
            }
        }
    }

    /// Count the solutions from here, up to 2, by backtracking on the cell
    /// with the fewest candidates. `None` when the budget runs out.
    fn count(mut self, budget: usize) -> Option<usize> {
        let empties = self.empties();
        let mut stack: Vec<(usize, u64)> = Vec::new();
        let (mut found, mut nodes) = (0, 0);
        let mut descend = true;
        loop {
            if descend {
                nodes += 1;
                if nodes > budget {
                    return None;
                }
                let mut best = (usize::MAX, 0u64, u32::MAX);
                for &i in &empties {
                    let i = i as usize;
                    if self.vals[i] != 0 {
                        continue;
                    }
                    let c = self.cand(i);
                    let k = c.count_ones();
                    if k < best.2 {
                        best = (i, c, k);
                        if k <= 1 {
                            break;
                        }
                    }
                }
                if best.0 == usize::MAX {
                    found += 1;
                    if found >= 2 {
                        return Some(found);
                    }
                } else if best.2 > 0 {
                    stack.push((best.0, best.1));
                }
            }
            // Take back the top cell's digit and try its next one.
            descend = loop {
                let Some(top) = stack.last_mut() else { return Some(found) };
                let i = top.0;
                if self.vals[i] != 0 {
                    let bit = 1 << (self.vals[i] - 1);
                    self.take(i, bit);
                }
                if top.1 == 0 {
                    stack.pop();
                    continue;
                }
                let bit = top.1 & top.1.wrapping_neg();
                top.1 &= !bit;
                self.put(i, bit);
                break true;
            };
        }
    }
}

/// The puzzle with these clues after singles, and whether that solved it.
fn singles<'a>(s: &'a Solver, sol: &[u8], clue: &[bool]) -> (Grid<'a>, bool) {
    let vals = sol.iter().zip(clue).map(|(&v, &g)| if g { v } else { 0 }).collect();
    let mut g = Grid::new(s, vals);
    let solved = g.logic();
    (g, solved)
}

/// Whether the puzzle with these clues is acceptable at the difficulty.
fn acceptable(s: &Solver, sol: &[u8], clue: &[bool], hard: bool) -> bool {
    let (g, solved) = singles(s, sol, clue);
    solved || hard && s.n <= SEARCH_LIMIT && g.count(NODE_BUDGET) == Some(1)
}

/// Clues an easy puzzle stops at: 38 of 81, a little more on larger boards,
/// which cannot be dug as far.
fn easy_clues(n: usize) -> usize {
    let share = 0.47 + 0.004 * n.saturating_sub(9) as f64;
    ((n * n) as f64 * share).round() as usize
}

/// Remove clues, in random order, for as long as the puzzle stays acceptable;
/// an easy one also stops at its clue target and keeps its boxes filled.
fn dig(s: &Solver, sol: &[u8], hard: bool, rng: &mut Rng) -> Vec<bool> {
    let n = s.n;
    let mut clue = vec![true; sol.len()];
    let mut order: Vec<usize> = (0..sol.len()).collect();
    rng.shuffle(&mut order);
    let (target, keep) = if hard { (0, 0) } else { (easy_clues(n), (n / 3).max(1)) };
    let mut left = sol.len();
    // Clues per box (units are numbered rows, columns, boxes).
    let mut boxes = vec![n; n];
    for i in order {
        if left <= target {
            break;
        }
        let b = s.units[i][2] as usize - 2 * n;
        if boxes[b] <= keep {
            continue;
        }
        clue[i] = false;
        if acceptable(s, sol, &clue, hard) {
            left -= 1;
            boxes[b] -= 1;
        } else {
            clue[i] = true;
        }
    }
    clue
}

/// A full grid and which of its cells are given.
fn make(bw: usize, bh: usize, hard: bool, rng: &mut Rng) -> (Vec<u8>, Vec<bool>) {
    let s = Solver::new(bw, bh);
    let attempts = match s.n {
        _ if !hard || s.n > SEARCH_LIMIT => 1,
        0..=9 => ATTEMPTS[0],
        _ => ATTEMPTS[1],
    };
    let mut best: Option<(usize, Vec<u8>, Vec<bool>)> = None;
    for _ in 0..attempts {
        let sol = full_grid(bw, bh, rng);
        let clue = dig(&s, &sol, hard, rng);
        if attempts == 1 || !singles(&s, &sol, &clue).1 {
            return (sol, clue);
        }
        let given = clue.iter().filter(|&&g| g).count();
        if best.as_ref().is_none_or(|b| given < b.0) {
            best = Some((given, sol, clue));
        }
    }
    let (_, sol, clue) = best.expect("at least one attempt");
    (sol, clue)
}

struct SudokuGame {
    n: usize,
    bw: usize,
    bh: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// Current digit of each cell, 0 for empty. Givens hold theirs.
    val: Vec<u8>,
    /// Pencil marks, bit d-1 for digit d.
    marks: Vec<u64>,
    /// How often each digit occurs in each unit: `cnt[unit * n + digit - 1]`,
    /// units numbered rows, then columns, then boxes.
    cnt: Vec<u8>,
    /// Cells filled by the player.
    filled: usize,
    to_fill: usize,
    /// Cells differing from the solution.
    diff: usize,
    /// Digit d is tool d-1; the last tool, `n`, erases.
    tool: usize,
}

enum SudokuMove {
    Set(u32, u8),
    Mark(u32, u8),
    All(Vec<u8>),
}

impl SudokuGame {
    fn units(&self, i: usize) -> [usize; 3] {
        let (n, r, c) = (self.n, i / self.n, i % self.n);
        [r, n + c, 2 * n + (r / self.bh) * self.bh + c / self.bw]
    }

    fn recount(&mut self) {
        self.cnt.fill(0);
        self.filled = 0;
        self.diff = 0;
        for i in 0..self.val.len() {
            let v = self.val[i];
            if v != 0 {
                for u in self.units(i) {
                    self.cnt[u * self.n + v as usize - 1] += 1;
                }
                if !self.given[i] {
                    self.filled += 1;
                }
            }
            if v != self.sol[i] {
                self.diff += 1;
            }
        }
    }

    /// Whether the digit in cell `i` occurs twice in one of its units.
    fn clashes(&self, i: usize) -> bool {
        let v = self.val[i];
        v != 0 && self.units(i).iter().any(|&u| self.cnt[u * self.n + v as usize - 1] > 1)
    }

    fn tool_digit(&self) -> u8 {
        if self.tool < self.n { self.tool as u8 + 1 } else { 0 }
    }
}

impl Rules for SudokuGame {
    type Move = SudokuMove;

    /// The equal digits it clashes with.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.n, self.n);
        let i = y * w + x;
        if x >= w || y >= h || !self.clashes(i) {
            return Vec::new();
        }
        let units = self.units(i);
        let shares = |j: usize| self.units(j).iter().zip(&units).any(|(a, b)| a == b);
        let cells = (0..w * h).filter(|&j| self.val[j] == self.val[i] && shares(j));
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.n as f32, self.n as f32)
    }

    fn label(&self, mv: &SudokuMove) -> Option<String> {
        let at = |i: u32| format!("r{}c{}", i as usize / self.n + 1, i as usize % self.n + 1);
        match *mv {
            SudokuMove::Set(i, 0) => Some(format!("{} cleared", at(i))),
            SudokuMove::Set(i, v) => Some(format!("{} = {v}", at(i))),
            SudokuMove::Mark(i, v) => Some(format!("{} note {v}", at(i))),
            SudokuMove::All(_) => None,
        }
    }

    fn input(&mut self, input: &Input) -> Act<SudokuMove> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x, y, self.n, self.n) else { return Act::None };
                let v = self.val[i];
                match button {
                    Button::Left if self.given[i] => {
                        if self.tool == v as usize - 1 {
                            return Act::None;
                        }
                        self.tool = v as usize - 1;
                        Act::Redraw
                    }
                    Button::Left => match self.tool_digit() {
                        0 if v != 0 => Act::Move(SudokuMove::Set(i as u32, 0)),
                        0 => Act::None,
                        d if v == d => Act::Move(SudokuMove::Set(i as u32, 0)),
                        d => Act::Move(SudokuMove::Set(i as u32, d)),
                    },
                    Button::Right if v == 0 && self.tool_digit() != 0 => {
                        Act::Move(SudokuMove::Mark(i as u32, self.tool_digit()))
                    }
                    _ => Act::None,
                }
            }
            Input::Key(k) => {
                let tool = match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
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

    fn apply(&mut self, mv: SudokuMove) -> SudokuMove {
        match mv {
            SudokuMove::Set(i, d) => {
                let i = i as usize;
                let old = self.val[i];
                for u in self.units(i) {
                    if old != 0 {
                        self.cnt[u * self.n + old as usize - 1] -= 1;
                    }
                    if d != 0 {
                        self.cnt[u * self.n + d as usize - 1] += 1;
                    }
                }
                self.filled = self.filled + (d != 0) as usize - (old != 0) as usize;
                self.diff = self.diff + (d != self.sol[i]) as usize - (old != self.sol[i]) as usize;
                self.val[i] = d;
                SudokuMove::Set(i as u32, old)
            }
            SudokuMove::Mark(i, d) => {
                self.marks[i as usize] ^= 1 << (d - 1);
                SudokuMove::Mark(i, d)
            }
            SudokuMove::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                SudokuMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.diff == 0
    }

    fn solve_move(&self) -> SudokuMove {
        SudokuMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<SudokuMove>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| SudokuMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} cells filled", self.filled, self.to_fill);
        let clashing = (0..self.val.len()).filter(|&i| self.clashes(i)).count();
        if clashing > 0 {
            s.push_str(&format!(", {clashing} clashing cell{}", if clashing == 1 { "" } else { "s" }));
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (1..=self.n).map(|d| Tool { label: d.to_string(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.n);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        let (x0, y0, x1, y1, s) = v.cells(n, n);
        let tool = self.tool_digit();
        c.rect(0.0, 0.0, n as f32, n as f32, t.cell);
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let i = y * n + x;
                let colour = if self.clashes(i) {
                    t.err_bg
                } else if s > 1 {
                    if self.given[i] {
                        t.given
                    } else if self.val[i] != 0 {
                        t.accent_bg
                    } else {
                        t.cell
                    }
                } else if tool != 0 && self.val[i] == tool {
                    t.accent_bg
                } else if self.given[i] {
                    t.given
                } else {
                    t.cell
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
        let mark = 0.9 / bw.max(bh) * 0.8;
        let marks = mark * v.scale >= MARK_PIXELS;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let d = self.val[i];
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if d != 0 {
                    let colour = if self.clashes(i) {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.num(cx, cy, if d >= 10 { 0.5 } else { 0.6 }, colour, d as u64);
                } else if marks && self.marks[i] != 0 {
                    let mut m = self.marks[i];
                    while m != 0 {
                        let k = m.trailing_zeros() as usize;
                        m &= m - 1;
                        let (col, row) = ((k % self.bw) as f32, (k / self.bw) as f32);
                        let mx = x as f32 + 0.05 + (col + 0.5) * 0.9 / bw;
                        let my = y as f32 + 0.05 + (row + 0.5) * 0.9 / bh;
                        let colour = if k as u8 + 1 == tool { t.accent } else { t.ink_soft };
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

    const SHAPES: [(usize, usize); 6] = [(2, 2), (3, 2), (2, 3), (3, 3), (4, 3), (5, 5)];

    fn desc(bw: usize, bh: usize, hard: bool, seed: u64) -> (Vec<u8>, Vec<bool>, usize) {
        let (sol, clue) = make(bw, bh, hard, &mut Rng::new(seed));
        let mut d = vec![bw as u8, bh as u8];
        d.extend(sol.iter().zip(&clue).map(|(&s, &g)| s | if g { 0x80 } else { 0 }));
        (d, clue, bw * bh)
    }

    fn valid(sol: &[u8], bw: usize, bh: usize) -> bool {
        let n = bw * bh;
        let mut seen = vec![0u64; 3 * n];
        for (i, &v) in sol.iter().enumerate() {
            let (r, c) = (i / n, i % n);
            for u in [r, n + c, 2 * n + (r / bh) * bh + c / bw] {
                if v == 0 || v as usize > n || seen[u] & (1 << v) != 0 {
                    return false;
                }
                seen[u] |= 1 << v;
            }
        }
        true
    }

    /// An independent counter: plain validity checks, fewest options first.
    fn brute(cells: &mut Vec<u8>, bw: usize, bh: usize, found: &mut usize) {
        let n = bw * bh;
        let ok = |cells: &[u8], i: usize, d: u8| {
            let (r, c) = (i / n, i % n);
            (0..n).all(|k| cells[r * n + k] != d && cells[k * n + c] != d)
                && (0..n).all(|k| {
                    let (rr, cc) = (r / bh * bh + k / bw, c / bw * bw + k % bw);
                    cells[rr * n + cc] != d
                })
        };
        let mut best: Option<(usize, Vec<u8>)> = None;
        for i in (0..n * n).filter(|&i| cells[i] == 0) {
            let opts: Vec<u8> = (1..=n as u8).filter(|&d| ok(cells, i, d)).collect();
            if best.as_ref().is_none_or(|b| opts.len() < b.1.len()) {
                best = Some((i, opts));
            }
        }
        let Some((i, opts)) = best else {
            *found += 1;
            return;
        };
        for d in opts {
            cells[i] = d;
            brute(cells, bw, bh, found);
            cells[i] = 0;
            if *found >= 2 {
                return;
            }
        }
        cells[i] = 0;
    }

    #[test]
    fn solutions_are_valid_and_clues_unique() {
        for (k, &(bw, bh)) in SHAPES.iter().enumerate() {
            for hard in [false, true] {
                let (d, clue, n) = desc(bw, bh, hard, 10 + k as u64);
                let sol: Vec<u8> = d[2..].iter().map(|b| b & 0x7F).collect();
                assert!(valid(&sol, bw, bh), "{bw}x{bh}: not a sudoku");
                let given = clue.iter().filter(|&&g| g).count();
                assert!(given < n * n, "{bw}x{bh}: nothing removed");
                let s = Solver::new(bw, bh);
                let vals: Vec<u8> = sol.iter().zip(&clue).map(|(&v, &g)| if g { v } else { 0 }).collect();
                if !hard || n > SEARCH_LIMIT {
                    assert!(Grid::new(&s, vals.clone()).logic(), "{bw}x{bh}: logic cannot solve it");
                }
                if n <= 9 {
                    let mut cells: Vec<u8> = vals;
                    let mut found = 0;
                    brute(&mut cells, bw, bh, &mut found);
                    assert_eq!(found, 1, "{bw}x{bh} hard={hard}: {found} solutions");
                }
                println!("{bw}x{bh} hard={hard}: {given} clues of {}", n * n);
            }
        }
    }

    fn click(game: &mut dyn Game, i: usize, n: usize, button: Button) {
        let (x, y) = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn easy_and_hard_differ() {
        let s = Solver::new(3, 3);
        let mut mean = [0.0; 2];
        for hard in [false, true] {
            let (mut low, mut high) = (81, 0);
            for seed in 0..20 {
                let (d, clue, _) = desc(3, 3, hard, seed);
                let sol: Vec<u8> = d[2..].iter().map(|b| b & 0x7F).collect();
                let given = clue.iter().filter(|&&g| g).count();
                (low, high) = (low.min(given), high.max(given));
                mean[hard as usize] += given as f64 / 20.0;
                assert_eq!(singles(&s, &sol, &clue).1, !hard, "seed {seed} hard={hard}");
                if hard {
                    let mut cells: Vec<u8> = sol.iter().zip(&clue).map(|(&v, &g)| if g { v } else { 0 }).collect();
                    let mut found = 0;
                    brute(&mut cells, 3, 3, &mut found);
                    assert_eq!(found, 1, "seed {seed}");
                } else {
                    assert!(given >= 34, "seed {seed}: {given} clues");
                    for b in 0..9 {
                        let inside = (0..81).filter(|&i| clue[i] && s.units[i][2] == 18 + b).count();
                        assert!(inside >= 3, "seed {seed}: {inside} clues in box {b}");
                    }
                }
            }
            println!("hard={hard}: mean {} clues, {low} to {high}", mean[hard as usize]);
        }
        assert!(mean[0] - mean[1] >= 8.0, "{mean:?}");
    }

    #[test]
    fn placing_the_solution_solves_it() {
        for (bw, bh) in [(3, 2), (3, 3), (5, 5)] {
            let (d, _, n) = desc(bw, bh, true, 5);
            let mut game = crate::load("sudoku", &d).unwrap();
            assert!(!game.solved());
            for i in 0..n * n {
                if d[2 + i] & 0x80 == 0 {
                    assert!(!game.solved());
                    game.set_tool((d[2 + i] & 0x7F) as usize - 1);
                    click(&mut *game, i, n, Button::Left);
                }
            }
            assert!(game.solved(), "{bw}x{bh}");
            assert!(game.status().starts_with(&format!(
                "{} of {} cells",
                d[2..].iter().filter(|b| **b < 0x80).count(),
                d[2..].iter().filter(|b| **b < 0x80).count()
            )));
            assert!(!game.status().contains("clash"));
        }
    }

    #[test]
    fn a_duplicate_is_a_clash_and_clicks_behave() {
        let (d, _, n) = desc(3, 3, false, 3);
        let mut game = crate::load("sudoku", &d).unwrap();
        assert!(!game.status().contains("clash"));
        // An empty cell and a given in its row.
        let e = (0..n * n).find(|&i| d[2 + i] < 0x80).unwrap();
        let g = (0..n * n).find(|&i| i / n == e / n && d[2 + i] >= 0x80).unwrap();
        // Clicking the given selects its digit; clicking the empty cell places it.
        click(&mut *game, g, n, Button::Left);
        assert_eq!(game.tool(), (d[2 + g] & 0x7F) as usize - 1);
        click(&mut *game, e, n, Button::Left);
        assert!(game.status().contains("clash"), "{}", game.status());
        assert!(game.status().starts_with("1 of "));
        // Clicking again clears it; right-click marks.
        click(&mut *game, e, n, Button::Left);
        assert!(!game.status().contains("clash"));
        assert!(game.status().starts_with("0 of "));
        click(&mut *game, e, n, Button::Right);
        assert!(game.can_undo());
        assert!(game.undo());
        // Keys choose tools.
        game.input(&Input::Key('5' as u32));
        assert_eq!(game.tool(), 4);
        game.input(&Input::Key('0' as u32));
        assert_eq!(game.tool(), n);
    }

    #[test]
    fn corrupt_values_are_refused() {
        let (mut d, _, _) = desc(2, 2, false, 1);
        d[3] = 5;
        assert!(crate::load("sudoku", &d).is_err());
        d[3] = 0x80;
        assert!(crate::load("sudoku", &d).is_err());
    }
}
