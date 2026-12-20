//! Nonogram: fill cells so that every row and column shows its clue, the
//! lengths of its runs of filled cells in order.
//!
//! Generation: a picture with structure (random values smoothed once or
//! twice, thresholded at the median), clues read off it. Up to
//! [`SOLVE_LIMIT`] cells a line solver (all placements of a clue consistent
//! with what is known, by dynamic programming, lines re-queued when a cell in
//! them changes) must solve the puzzle by itself; when it stalls some of the
//! unresolved cells of the picture are flipped and it is tried again, for a
//! bounded number of rounds. Above the limit, or when the rounds run out,
//! any grid that matches all clues wins.
//!
//! With `unique` on (up to [`UNIQUE_LIMIT`] cells) the line solver must
//! finish from nothing, which proves the solution is the only one. [`mend`]
//! flips cells the solver could not decide, preferring those beside decided
//! ones, and goes on from the solver's state with the lines that changed. The
//! flips are steered so that the share of filled cells and of like neighbours
//! stay those of the picture. A picture that cannot be mended is replaced.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Nonogram;

const MAX_SIDE: usize = 2000;
/// Largest board (in cells) whose generator proves the clues solvable by lines.
const SOLVE_LIMIT: usize = 4_000;
/// Rounds of "solve, flip unresolved cells" before giving up.
const ROUNDS: usize = 400;
/// Largest board (in cells) with a unique solution: beyond it mending rarely
/// ends without changing the look of the picture.
const UNIQUE_LIMIT: usize = 4_800;
/// Longest side with a unique solution: looking again at a long line is dear,
/// and a board 2000 by 2 takes many seconds.
const UNIQUE_SIDE: usize = 1_000;
/// Flips for each cell after which [`mend`] gives the picture up.
const FLIPS: usize = 40;

static UNIQUE: [&str; 2] = ["off", "on"];

fn can_be_unique(w: usize, h: usize) -> bool {
    w * h <= UNIQUE_LIMIT && w.max(h) <= UNIQUE_SIDE
}

const UNKNOWN: u8 = 0;
const FILLED: u8 = 1;
const EMPTY: u8 = 2;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 10),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 10),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Nonogram {
    fn id(&self) -> &'static str {
        "nonogram"
    }
    fn name(&self) -> &'static str {
        "Nonogram"
    }
    fn blurb(&self) -> &'static str {
        "Fill cells so that every row and column shows the lengths of its runs of filled cells."
    }
    fn help(&self) -> &'static str {
        "The numbers beside a row or above a column give the lengths of its runs of filled cells, in order. \
         Left-click or drag fills cells, right-click or drag marks them empty; clicking a cell already in that \
         state clears it, and a drag applies the state set by its first cell. Satisfied lines turn grey. \
         Any grid that matches all the numbers wins. With unique solution on there is exactly one, found by \
         reasoning on one line at a time; it is offered up to 4800 cells (80 x 60) and 1000 a side. With it off, puzzles of up \
         to 4000 cells are usually like that too, but several grids may match. \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5 x 5", "w=5,h=5,unique=on"),
            ("10 x 10", "w=10,h=10,unique=on"),
            ("15 x 15", "w=15,h=15,unique=on"),
            ("20 x 20", "w=20,h=20,unique=on"),
            ("30 x 25", "w=30,h=25,unique=on"),
            ("100 x 80", "w=100,h=80,unique=off"),
            ("500 x 400", "w=500,h=400,unique=off"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn adjust(&self, p: &mut Params) {
        if !can_be_unique(p.usize("w"), p.usize("h")) {
            p.set("unique", 0);
        }
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        if p.get("unique") == 1 && can_be_unique(w, h) {
            return Ok(encode(w, h, &unique_picture(w, h, rng)));
        }
        let mut sol = picture(w, h, rng);
        if w * h <= SOLVE_LIMIT {
            for round in 0..ROUNDS {
                let state = solve(w, h, &Clues::of(&sol, w, h));
                let mut open: Vec<u32> = (0..w * h).filter(|&i| state[i] == UNKNOWN).map(|i| i as u32).collect();
                if open.is_empty() || round + 1 == ROUNDS {
                    break;
                }
                rng.shuffle(&mut open);
                for &i in &open[..(open.len() / 8).max(1)] {
                    sol[i as usize] ^= 1;
                }
            }
        }
        if !sol.contains(&1) {
            let i = rng.below(w * h);
            sol[i] = 1;
        }
        Ok(encode(w, h, &sol))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let bits = r.take((w * h).div_ceil(8))?;
        let sol: Vec<u8> = (0..w * h).map(|i| (bits[i / 8] >> (i % 8)) & 1).collect();
        let clues = Clues::of(&sol, w, h);
        let ok: Vec<bool> = vec![false; w + h];
        let cur = vec![UNKNOWN; w * h];
        let cursor = Cursor::new(w, h);
        let mut game =
            NonoGame { w, h, sol, cur, clues, ok, wrong: 0, stale: None, mx: 0.0, my: 0.0, stroke: 0, cursor };
        game.margins();
        game.cursor = Cursor::new(w, h).corner(game.mx, game.my);
        game.recount();
        Ok(Session::boxed(game))
    }
}

fn encode(w: usize, h: usize, sol: &[u8]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    let mut bits = vec![0u8; (w * h).div_ceil(8)];
    for (i, &b) in sol.iter().enumerate() {
        bits[i / 8] |= b << (i % 8);
    }
    out.bytes(&bits);
    out.0
}

/// A smoothed random picture, about half of it filled (1 = filled).
fn picture(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let mut a: Vec<f32> = (0..w * h).map(|_| (rng.next_u64() >> 40) as f32 / (1u64 << 24) as f32).collect();
    let mut b = vec![0f32; w * h];
    for _ in 0..1 + rng.below(2) {
        for y in 0..h {
            for x in 0..w {
                crate::work::tick(1);
                let i = y * w + x;
                let mut sum = a[i];
                let mut n = 1.0;
                if x > 0 {
                    sum += a[i - 1];
                    n += 1.0;
                }
                if x + 1 < w {
                    sum += a[i + 1];
                    n += 1.0;
                }
                if y > 0 {
                    sum += a[i - w];
                    n += 1.0;
                }
                if y + 1 < h {
                    sum += a[i + w];
                    n += 1.0;
                }
                b[i] = sum / n;
            }
        }
        std::mem::swap(&mut a, &mut b);
    }
    // Values are non-negative, so their bit patterns order like the values.
    let mut keys: Vec<u32> = a.iter().map(|v| v.to_bits()).collect();
    let mid = keys.len() / 2;
    let median = *keys.select_nth_unstable(mid).1;
    a.iter().map(|v| (v.to_bits() > median) as u8).collect()
}

/// The clues of all lines: rows `0..h`, then columns `h..h+w`.
struct Clues {
    flat: Vec<u32>,
    off: Vec<u32>,
}

impl Clues {
    fn of(sol: &[u8], w: usize, h: usize) -> Clues {
        let mut c = Clues { flat: Vec::new(), off: vec![0] };
        for y in 0..h {
            c.push_line((0..w).map(|x| sol[y * w + x]));
        }
        for x in 0..w {
            c.push_line((0..h).map(|y| sol[y * w + x]));
        }
        c
    }

    fn runs(cells: impl Iterator<Item = u8>) -> Vec<u32> {
        let mut c = Clues { flat: Vec::new(), off: Vec::new() };
        c.push_line(cells);
        c.flat
    }

    fn push_line(&mut self, cells: impl Iterator<Item = u8>) {
        let mut run = 0;
        for c in cells {
            if c == 1 {
                run += 1;
            } else if run > 0 {
                self.flat.push(run);
                run = 0;
            }
        }
        if run > 0 {
            self.flat.push(run);
        }
        self.off.push(self.flat.len() as u32);
    }

    fn line(&self, l: usize) -> &[u32] {
        &self.flat[self.off[l] as usize..self.off[l + 1] as usize]
    }
}

/// Buffers of the single-line solver.
#[derive(Default)]
struct LineSolver {
    fwd: Vec<bool>,
    back: Vec<bool>,
    empties: Vec<u32>,
    rcells: Vec<u8>,
    rclue: Vec<u32>,
    cover: Vec<i32>,
}

/// `tab[i * (k + 1) + j]`: cells `[0, i)` can hold exactly the first `j` blocks.
fn table(cells: &[u8], clue: &[u32], empties: &mut Vec<u32>, tab: &mut Vec<bool>) {
    let (n, k) = (cells.len(), clue.len());
    let s = k + 1;
    empties.clear();
    empties.push(0);
    for &c in cells {
        empties.push(empties.last().unwrap() + (c == EMPTY) as u32);
    }
    tab.clear();
    tab.resize((n + 1) * s, false);
    tab[0] = true;
    for i in 1..=n {
        for j in 0..=k {
            let mut v = tab[(i - 1) * s + j] && cells[i - 1] != FILLED;
            if !v && j > 0 {
                let c = clue[j - 1] as usize;
                if i >= c && empties[i] == empties[i - c] {
                    v = if i == c { j == 1 } else { cells[i - c - 1] != FILLED && tab[(i - c - 1) * s + j - 1] };
                }
            }
            tab[i * s + j] = v;
        }
    }
}

impl LineSolver {
    /// Narrow `cells` to what every placement of `clue` agrees on. Returns
    /// whether anything changed.
    fn run(&mut self, cells: &mut [u8], clue: &[u32]) -> bool {
        let (n, k) = (cells.len(), clue.len());
        let s = k + 1;
        crate::work::tick(n * s);
        table(cells, clue, &mut self.empties, &mut self.fwd);
        self.rcells.clear();
        self.rcells.extend(cells.iter().rev());
        self.rclue.clear();
        self.rclue.extend(clue.iter().rev());
        let mut scratch = Vec::new();
        table(&self.rcells, &self.rclue, &mut scratch, &mut self.back);
        self.cover.clear();
        self.cover.resize(n + 1, 0);
        for (j, &c) in clue.iter().enumerate() {
            let c = c as usize;
            if c > n {
                continue;
            }
            for st in 0..=n - c {
                if self.empties[st + c] != self.empties[st] {
                    continue;
                }
                let left = if st == 0 { j == 0 } else { cells[st - 1] != FILLED && self.fwd[(st - 1) * s + j] };
                if !left {
                    continue;
                }
                let right = if st + c == n {
                    j == k - 1
                } else {
                    cells[st + c] != FILLED && self.back[(n - st - c - 1) * s + (k - 1 - j)]
                };
                if right {
                    self.cover[st] += 1;
                    self.cover[st + c] -= 1;
                }
            }
        }
        let mut changed = false;
        let mut run = 0;
        for (x, cell) in cells.iter_mut().enumerate() {
            run += self.cover[x];
            if *cell != UNKNOWN {
                continue;
            }
            let can_fill = run > 0;
            let can_empty = (0..=k).any(|j| self.fwd[x * s + j] && self.back[(n - x - 1) * s + (k - j)]);
            if can_fill && !can_empty {
                *cell = FILLED;
                changed = true;
            } else if can_empty && !can_fill {
                *cell = EMPTY;
                changed = true;
            }
        }
        changed
    }
}

/// The line solver and what it knows so far.
struct Solver {
    w: usize,
    h: usize,
    cur: Vec<u8>,
    /// Lines to look at again.
    stack: Vec<u32>,
    queued: Vec<bool>,
    ls: LineSolver,
    line: Vec<u8>,
    before: Vec<u8>,
}

impl Solver {
    /// Nothing known and every line to be looked at.
    fn new(w: usize, h: usize) -> Solver {
        Solver {
            w,
            h,
            cur: vec![UNKNOWN; w * h],
            stack: (0..(w + h) as u32).rev().collect(),
            queued: vec![true; w + h],
            ls: LineSolver::default(),
            line: Vec::new(),
            before: Vec::new(),
        }
    }

    fn queue(&mut self, l: usize) {
        if !self.queued[l] {
            self.queued[l] = true;
            self.stack.push(l as u32);
        }
    }

    /// Look at the queued lines, and at those they touch, until none learns
    /// anything more.
    fn run<'a>(&mut self, clue: impl Fn(usize) -> &'a [u32]) {
        let (w, h) = (self.w, self.h);
        while let Some(l) = self.stack.pop() {
            let l = l as usize;
            self.queued[l] = false;
            let (len, base, step) = if l < h { (w, l * w, 1) } else { (h, l - h, w) };
            self.line.clear();
            self.line.extend((0..len).map(|t| self.cur[base + t * step]));
            self.before.clone_from(&self.line);
            self.ls.run(&mut self.line, clue(l));
            for t in 0..len {
                if self.line[t] != self.before[t] {
                    self.cur[base + t * step] = self.line[t];
                    self.queue(if l < h { h + t } else { t });
                }
            }
        }
    }
}

/// Solve by single lines only; returns the cell states reached.
fn solve(w: usize, h: usize, clues: &Clues) -> Vec<u8> {
    let mut s = Solver::new(w, h);
    s.run(|l| clues.line(l));
    s.cur
}

/// The neighbours of cell `i` on a board of `w` columns and `n` cells.
fn around(i: usize, w: usize, n: usize) -> impl Iterator<Item = usize> {
    let x = i % w;
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), i.checked_sub(w), (i + w < n).then(|| i + w)]
        .into_iter()
        .flatten()
}

/// Neighbours of cell `i`, and how many of them are like it.
fn likeness(sol: &[u8], i: usize, w: usize) -> (i64, i64) {
    around(i, w, sol.len()).fold((0, 0), |(all, same), j| (all + 1, same + (sol[j] == sol[i]) as i64))
}

/// A picture that the line solver finishes from nothing.
fn unique_picture(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    loop {
        let mut sol = picture(w, h, rng);
        if mend(w, h, &mut sol, rng) && sol.contains(&1) {
            return sol;
        }
    }
}

/// Change `sol` until the line solver finishes it from nothing; false if that
/// takes too many flips. Cells are only flipped while undecided. What the
/// solver decided earlier may rest on a clue that changed since, so at the end
/// it starts again from nothing, until one such run needs no flip.
fn mend(w: usize, h: usize, sol: &mut [u8], rng: &mut Rng) -> bool {
    let n = w * h;
    let filled_wanted = sol.iter().filter(|&&c| c == 1).count();
    // Over all cells: neighbours like the cell.
    let like_wanted: i64 = (0..n).map(|i| likeness(sol, i, w).1).sum::<i64>() / 2;
    let (mut filled, mut like) = (filled_wanted, like_wanted);
    let mut flips = 0;
    let mut open: Vec<u32> = Vec::new();
    loop {
        let of = Clues::of(sol, w, h);
        let mut clues: Vec<Vec<u32>> = (0..w + h).map(|l| of.line(l).to_vec()).collect();
        let mut s = Solver::new(w, h);
        let mut proved = true;
        loop {
            s.run(|l| &clues[l]);
            open.clear();
            open.extend((0..n as u32).filter(|&i| s.cur[i as usize] == UNKNOWN));
            crate::work::tick(n);
            if open.is_empty() {
                break;
            }
            proved = false;
            if flips > FLIPS * n {
                return false;
            }
            for _ in 0..(open.len() / 64).max(1) {
                // The best of a few undecided cells: beside a decided one
                // first, then towards the picture's two shares.
                let mut best = (i64::MIN, 0);
                for _ in 0..12 {
                    let i = open[rng.below(open.len())] as usize;
                    let (all, same) = likeness(sol, i, w);
                    let gain = all - 2 * same;
                    let edge = all < 4 || around(i, w, n).any(|j| s.cur[j] != UNKNOWN);
                    let score = 100 * edge as i64
                        + 2 * if like > like_wanted { -gain } else { gain }
                        + 3 * (sol[i] == (filled > filled_wanted) as u8) as i64;
                    if score > best.0 {
                        best = (score, i);
                    }
                }
                let i = best.1;
                let (all, same) = likeness(sol, i, w);
                like += all - 2 * same;
                if sol[i] == 1 {
                    filled -= 1;
                } else {
                    filled += 1;
                }
                sol[i] ^= 1;
                flips += 1;
                let (x, y) = (i % w, i / w);
                clues[y] = Clues::runs((0..w).map(|x| sol[y * w + x]));
                clues[h + x] = Clues::runs((0..h).map(|y| sol[y * w + x]));
                s.queue(y);
                s.queue(h + x);
            }
        }
        if proved {
            return true;
        }
    }
}

struct NonoGame {
    w: usize,
    h: usize,
    sol: Vec<u8>,
    cur: Vec<u8>,
    clues: Clues,
    /// Per line (rows, then columns): do its current runs equal its clue?
    ok: Vec<bool>,
    wrong: usize,
    /// While several moves are applied: the lines to look at after the last.
    stale: Option<Vec<bool>>,
    /// Space left of and above the grid for the clues.
    mx: f32,
    my: f32,
    /// The state the current drag sets.
    stroke: u8,
    cursor: Cursor,
}

enum NonoMove {
    Set(u32, u8),
    All(Vec<u8>),
}

fn digits(n: u32) -> usize {
    n.max(1).ilog10() as usize + 1
}

/// Width of a clue number in a row's clue strip.
fn slot(n: u32) -> f32 {
    0.25 + 0.4 * digits(n) as f32
}

impl NonoGame {
    fn margins(&mut self) {
        let mut mx = 0f32;
        for y in 0..self.h {
            mx = mx.max(self.clues.line(y).iter().map(|&n| slot(n)).sum());
        }
        let mut my = 0usize;
        for x in 0..self.w {
            my = my.max(self.clues.line(self.h + x).len());
        }
        self.mx = mx.max(0.6) + 0.3;
        self.my = my.max(1) as f32 * 0.9 + 0.3;
    }

    fn cell_state(&self, l: usize, t: usize) -> u8 {
        if l < self.h { self.cur[l * self.w + t] } else { self.cur[t * self.w + (l - self.h)] }
    }

    fn line_matches(&self, l: usize) -> bool {
        let (len, clue) = (if l < self.h { self.w } else { self.h }, self.clues.line(l));
        let (mut k, mut run) = (0, 0u32);
        for t in 0..len {
            if self.cell_state(l, t) == FILLED {
                run += 1;
            } else if run > 0 {
                if clue.get(k) != Some(&run) {
                    return false;
                }
                k += 1;
                run = 0;
            }
        }
        if run > 0 {
            if clue.get(k) != Some(&run) {
                return false;
            }
            k += 1;
        }
        k == clue.len()
    }

    fn recount(&mut self) {
        self.wrong = 0;
        for l in 0..self.w + self.h {
            self.ok[l] = self.line_matches(l);
            self.wrong += !self.ok[l] as usize;
        }
    }

    fn refresh(&mut self, l: usize) {
        if let Some(stale) = &mut self.stale {
            stale[l] = true;
            return;
        }
        let now = self.line_matches(l);
        if now != self.ok[l] {
            self.ok[l] = now;
            if now {
                self.wrong -= 1;
            } else {
                self.wrong += 1;
            }
        }
    }

    fn paint(&self, x: f32, y: f32) -> Act<NonoMove> {
        match cell_at(x - self.mx, y - self.my, self.w, self.h) {
            Some(i) if self.cur[i] != self.stroke => Act::Move(NonoMove::Set(i as u32, self.stroke)),
            _ => Act::None,
        }
    }

    /// A click: the button's state, or unknown if the cell has it already.
    fn click(&self, i: usize, button: Button) -> Act<NonoMove> {
        let target = match button {
            Button::Left => FILLED,
            Button::Right => EMPTY,
            Button::Middle => return Act::None,
        };
        let new = if self.cur[i] == target { UNKNOWN } else { target };
        Act::Move(NonoMove::Set(i as u32, new))
    }

    fn text_size(&self, n: u32) -> f32 {
        (0.9 / (0.6 * digits(n) as f32)).min(0.65)
    }
}

impl Rules for NonoGame {
    type Move = NonoMove;

    fn size(&self) -> (f32, f32) {
        (self.mx + self.w as f32, self.my + self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &NonoMove) -> Option<String> {
        let NonoMove::Set(i, state) = *mv else { return None };
        let what = match state {
            FILLED => "filled",
            EMPTY => "marked empty",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<NonoMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x - self.mx, y - self.my, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                if let Act::Move(NonoMove::Set(_, state)) = act {
                    self.stroke = state;
                }
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, button } if button != Button::Middle => self.paint(x, y),
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: NonoMove) -> NonoMove {
        match mv {
            NonoMove::Set(i, s) => {
                let i = i as usize;
                let old = std::mem::replace(&mut self.cur[i], s);
                self.refresh(i / self.w);
                self.refresh(self.h + i % self.w);
                NonoMove::Set(i as u32, old)
            }
            NonoMove::All(new) => {
                let old = std::mem::replace(&mut self.cur, new);
                self.recount();
                NonoMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.wrong == 0
    }

    fn solve_move(&self) -> NonoMove {
        NonoMove::All(self.sol.iter().map(|&b| if b == 1 { FILLED } else { UNKNOWN }).collect())
    }

    fn solve_steps(&self) -> Option<Vec<NonoMove>> {
        crate::game::cell_steps(
            &self.cur,
            |i, s| crate::game::mark(self.sol[i] == 1, s, FILLED, UNKNOWN),
            |i, v| NonoMove::Set(i as u32, v),
        )
    }

    fn batch(&mut self, on: bool) {
        if on {
            self.stale = Some(vec![false; self.w + self.h]);
        } else if let Some(stale) = self.stale.take() {
            (0..stale.len()).filter(|&l| stale[l]).for_each(|l| self.refresh(l));
        }
    }

    fn status(&self) -> String {
        let n = self.w + self.h;
        format!("{} of {} lines match.", n - self.wrong, n)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (mx, my) = (self.mx, self.my);
        let gv = View { x0: v.x0 - mx, y0: v.y0 - my, x1: v.x1 - mx, y1: v.y1 - my, scale: v.scale };
        let (x0, y0, x1, y1, s) = gv.cells(w, h);

        c.rect(mx + x0 as f32, my + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        // Filled cells: one rectangle per horizontal run.
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                if self.sample(x, y, s) {
                    let start = x;
                    while x < x1 && self.sample(x, y, s) {
                        x += s;
                    }
                    c.rect(mx + start as f32, my + y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, t.ink);
                } else {
                    x += s;
                }
            }
        }
        if s == 1 {
            if v.scale >= 8.0 {
                for y in y0..y1 {
                    for x in x0..x1 {
                        if self.cur[y * w + x] == EMPTY {
                            c.disc(mx + x as f32 + 0.5, my + y as f32 + 0.5, 0.09, t.ink_soft);
                        }
                    }
                }
            }
            // Grid lines, heavy every 5 cells.
            let (fx0, fy0, fx1, fy1) = (mx + x0 as f32, my + y0 as f32, mx + x1 as f32, my + y1 as f32);
            if v.scale >= 5.0 {
                for x in x0..=x1 {
                    if x % 5 != 0 && x != w {
                        c.line(mx + x as f32, fy0, mx + x as f32, fy1, 0.0, t.grid);
                    }
                }
                for y in y0..=y1 {
                    if y % 5 != 0 && y != h {
                        c.line(fx0, my + y as f32, fx1, my + y as f32, 0.0, t.grid);
                    }
                }
            }
            if v.scale >= 2.5 {
                for x in x0..=x1 {
                    if x % 5 == 0 && x != 0 && x != w {
                        c.line(mx + x as f32, fy0, mx + x as f32, fy1, 0.05, t.grid_bold);
                    }
                }
                for y in y0..=y1 {
                    if y % 5 == 0 && y != 0 && y != h {
                        c.line(fx0, my + y as f32, fx1, my + y as f32, 0.05, t.grid_bold);
                    }
                }
            }
            if v.scale >= 9.0 {
                self.draw_clues(&gv, t, c);
            }
        }
        // The heavy frame, shifted by the margin.
        let (fw, fh, width) = (w as f32, h as f32, 0.07);
        let e = width / 2.0;
        c.line(mx - e, my, mx + fw + e, my, width, t.grid_bold);
        c.line(mx - e, my + fh, mx + fw + e, my + fh, width, t.grid_bold);
        c.line(mx, my - e, mx, my + fh + e, width, t.grid_bold);
        c.line(mx + fw, my - e, mx + fw, my + fh + e, width, t.grid_bold);
        self.cursor.draw(v, t, c);
    }
}

impl NonoGame {
    /// Whether the sample cell at (x, y) is drawn filled.
    fn sample(&self, x: usize, y: usize, s: usize) -> bool {
        if s == 1 {
            return self.cur[y * self.w + x] == FILLED;
        }
        // Zoomed out: filled if any cell of the sample block is. Looking at a
        // few cells is enough for a picture this coarse.
        let (x1, y1) = ((x + s).min(self.w), (y + s).min(self.h));
        let mut n = 0;
        let mut total = 0;
        let step = (s / 3).max(1);
        let mut yy = y;
        while yy < y1 {
            let mut xx = x;
            while xx < x1 {
                total += 1;
                n += (self.cur[yy * self.w + xx] == FILLED) as usize;
                xx += step;
            }
            yy += step;
        }
        n * 2 >= total && n > 0
    }

    fn draw_clues(&self, gv: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (mx, my) = (self.mx, self.my);
        let colour = |l: usize| if self.ok[l] { t.ink_soft } else { t.ink };
        let vy0 = (gv.y0.floor().max(0.0) as usize).min(h);
        let vy1 = (gv.y1.ceil().max(0.0) as usize).min(h);
        if gv.x0 < 0.0 {
            for y in vy0..vy1 {
                let mut cursor = mx - 0.2;
                for &n in self.clues.line(y).iter().rev() {
                    let wd = slot(n);
                    c.num(cursor - wd / 2.0, my + y as f32 + 0.5, 0.65, colour(y), n as u64);
                    cursor -= wd;
                }
            }
        }
        let vx0 = (gv.x0.floor().max(0.0) as usize).min(w);
        let vx1 = (gv.x1.ceil().max(0.0) as usize).min(w);
        if gv.y0 < 0.0 {
            for x in vx0..vx1 {
                let mut cursor = my - 0.15;
                for &n in self.clues.line(h + x).iter().rev() {
                    c.num(mx + x as f32 + 0.5, cursor - 0.45, self.text_size(n), colour(h + x), n as u64);
                    cursor -= 0.9;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    fn decode(desc: &[u8]) -> (usize, usize, Vec<u8>) {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE).unwrap();
        let h = r.range(2, MAX_SIDE).unwrap();
        let bits = r.take((w * h).div_ceil(8)).unwrap();
        (w, h, (0..w * h).map(|i| (bits[i / 8] >> (i % 8)) & 1).collect())
    }

    /// Centre of cell (x, y) in world coordinates.
    fn at(game: &dyn Game, w: usize, h: usize, x: usize, y: usize) -> (f32, f32) {
        let (sw, sh) = game.size();
        (sw - w as f32 + x as f32 + 0.5, sh - h as f32 + y as f32 + 0.5)
    }

    fn click(game: &mut dyn Game, w: usize, h: usize, x: usize, y: usize, button: Button) {
        let (px, py) = at(game, w, h, x, y);
        game.input(&Input::Down { x: px, y: py, button });
        game.input(&Input::Up { x: px, y: py, button });
    }

    #[test]
    fn clues_match_the_solution() {
        for seed in 0..5 {
            let desc = generate("nonogram", "w=13,h=9", &format!("c{seed}")).unwrap();
            let (w, h, sol) = decode(&desc);
            let clues = Clues::of(&sol, w, h);
            for y in 0..h {
                let runs: Vec<u32> = sol[y * w..(y + 1) * w]
                    .split(|&b| b == 0)
                    .filter(|r| !r.is_empty())
                    .map(|r| r.len() as u32)
                    .collect();
                assert_eq!(clues.line(y), &runs[..]);
            }
            for x in 0..w {
                let col: Vec<u8> = (0..h).map(|y| sol[y * w + x]).collect();
                let runs: Vec<u32> = col.split(|&b| b == 0).filter(|r| !r.is_empty()).map(|r| r.len() as u32).collect();
                assert_eq!(clues.line(h + x), &runs[..]);
            }
            let filled = sol.iter().filter(|&&b| b == 1).count();
            assert!(filled > w * h / 4 && filled < w * h * 3 / 4, "{filled} of {} filled", w * h);
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("nonogram", "", "keys").unwrap();
        let (w, _, sol) = decode(&desc);
        let mut game = load("nonogram", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..sol.len()).filter(|&i| sol[i] == 1) {
            assert!(!game.solved());
            press_at(&mut *game, w, &mut at, i, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn line_solver_solves_generated_puzzles() {
        for params in ["w=5,h=5", "w=10,h=10", "w=15,h=15", "w=20,h=20", "w=30,h=25", "w=60,h=50"] {
            for seed in 0..4 {
                let desc = generate("nonogram", params, &format!("s{seed}")).unwrap();
                let (w, h, sol) = decode(&desc);
                let state = solve(w, h, &Clues::of(&sol, w, h));
                for i in 0..w * h {
                    assert_eq!(state[i], if sol[i] == 1 { FILLED } else { EMPTY }, "{params} seed {seed} cell {i}");
                }
            }
        }
    }

    #[test]
    fn another_grid_with_the_same_clues_wins() {
        // Clues 1,1 / 1,1 are met by both diagonals.
        let desc = encode(2, 2, &[1, 0, 0, 1]);
        let mut game = load("nonogram", &desc).unwrap();
        assert!(!game.solved());
        click(&mut *game, 2, 2, 1, 0, Button::Left);
        click(&mut *game, 2, 2, 0, 1, Button::Left);
        assert!(game.solved());
        assert!(game.status().starts_with("4 of 4"));
        // Back to nothing and then to the stored diagonal.
        assert!(game.restart());
        assert!(!game.solved());
        click(&mut *game, 2, 2, 0, 0, Button::Left);
        click(&mut *game, 2, 2, 1, 1, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn marks_drags_and_clearing() {
        let desc = encode(5, 3, &[1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1]);
        let mut game = load("nonogram", &desc).unwrap();
        // A drag along the top row fills it.
        let (a, b) = (at(&*game, 5, 3, 0, 0), at(&*game, 5, 3, 2, 0));
        game.input(&Input::Down { x: a.0, y: a.1, button: Button::Left });
        game.input(&Input::Drag { x: a.0 + 1.0, y: a.1, button: Button::Left });
        game.input(&Input::Drag { x: b.0, y: b.1, button: Button::Left });
        game.input(&Input::Up { x: b.0, y: b.1, button: Button::Left });
        assert!(game.status().starts_with("2 of 8"), "{}", game.status());
        // A right click marks, again clears; marks do not count as filled.
        click(&mut *game, 5, 3, 4, 0, Button::Right);
        click(&mut *game, 5, 3, 4, 0, Button::Right);
        // A drag starting on a filled cell clears what it crosses.
        game.input(&Input::Down { x: a.0, y: a.1, button: Button::Left });
        game.input(&Input::Drag { x: a.0 + 1.0, y: a.1, button: Button::Left });
        game.input(&Input::Drag { x: b.0, y: b.1, button: Button::Left });
        game.input(&Input::Up { x: b.0, y: b.1, button: Button::Left });
        assert!(game.status().starts_with("1 of 8"), "{}", game.status());
        assert!(game.undo() && game.undo());
        for x in 0..5 {
            click(&mut *game, 5, 3, x, 2, Button::Left);
        }
        assert!(game.undo());
        assert!(game.solve());
        assert!(game.solved());
    }

    /// Grids matching the clues, counted up to 2: every picture row by row.
    fn count(w: usize, h: usize, sol: &[u8]) -> usize {
        fn runs(cells: impl Iterator<Item = bool>) -> Vec<usize> {
            let all: Vec<bool> = cells.collect();
            all.split(|&f| !f).map(|r| r.len()).filter(|&n| n > 0).collect()
        }
        let rows: Vec<_> = (0..h).map(|y| runs((0..w).map(|x| sol[y * w + x] == 1))).collect();
        let cols: Vec<_> = (0..w).map(|x| runs((0..h).map(|y| sol[y * w + x] == 1))).collect();
        let fitting: Vec<Vec<u32>> = rows
            .iter()
            .map(|c| (0..1u32 << w).filter(|m| runs((0..w).map(|x| m >> x & 1 == 1)) == *c).collect())
            .collect();
        fn go(fitting: &[Vec<u32>], cols: &[Vec<usize>], grid: &mut Vec<u32>, found: &mut usize) {
            if grid.len() == fitting.len() {
                let ok = (0..cols.len()).all(|x| runs(grid.iter().map(|m| m >> x & 1 == 1)) == cols[x]);
                *found += ok as usize;
                return;
            }
            for &m in &fitting[grid.len()] {
                if *found < 2 {
                    grid.push(m);
                    go(fitting, cols, grid, found);
                    grid.pop();
                }
            }
        }
        let mut found = 0;
        go(&fitting, &cols, &mut Vec::new(), &mut found);
        found
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        // The count does find a second solution where there is one.
        assert_eq!(count(2, 2, &[1, 0, 0, 1]), 2);
        for (w, h) in [(2, 2), (3, 2), (4, 4), (5, 5), (6, 5), (2, 12), (12, 2)] {
            for seed in 0..25 {
                let params = format!("w={w},h={h},unique=on");
                let (_, _, sol) = decode(&generate("nonogram", &params, &format!("u{seed}")).unwrap());
                assert!(sol.contains(&1), "{params} seed {seed}");
                assert_eq!(count(w, h, &sol), 1, "{params} seed {seed}");
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proved_and_look_alike() {
        // The share of filled cells and of neighbours that are alike.
        let shares = |w: usize, sol: &[u8]| {
            let (all, same) = (0..sol.len()).map(|i| likeness(sol, i, w)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            (sol.iter().filter(|&&c| c == 1).count() as f64 / sol.len() as f64, same as f64 / all as f64)
        };
        for (w, h) in [(50, 40), (80, 60), (60, 80), (480, 10), (10, 480), (1000, 4), (4, 1000)] {
            let params = format!("w={w},h={h},unique=on");
            let (desc, done) = crate::work::counted(|| generate("nonogram", &params, "large").unwrap());
            let (_, _, sol) = decode(&desc);
            let state = solve(w, h, &Clues::of(&sol, w, h));
            assert!((0..w * h).all(|i| state[i] == if sol[i] == 1 { FILLED } else { EMPTY }), "{params}");
            let (filled, same) = shares(w, &sol);
            let (_, _, off) = decode(&generate("nonogram", &format!("w={w},h={h}"), "large").unwrap());
            println!("{params}: {done} work, filled {filled:.3}, alike {same:.3} (off {:?})", shares(w, &off));
            assert!((0.4..0.6).contains(&filled), "{params}: {filled}");
            assert!(same < 0.8, "{params}: {same}");
        }
    }

    #[test]
    fn unique_is_switched_off_above_its_cap() {
        let norm = |p: &str| crate::normalize("nonogram", p).unwrap();
        assert_eq!(norm("w=80,h=60,unique=on"), "w=80,h=60,unique=on");
        assert_eq!(norm("w=81,h=60,unique=on"), "w=81,h=60,unique=off");
        assert_eq!(norm("w=1000,h=4,unique=on"), "w=1000,h=4,unique=on");
        assert_eq!(norm("w=1001,h=4,unique=on"), "w=1001,h=4,unique=off");
    }

    #[test]
    fn boards_with_unique_off_are_unchanged() {
        for (params, seed, before) in [
            ("w=2,h=2", "a", 0xeaa6d61875e4f6c5u64),
            ("w=5,h=5", "b", 0x70165ed32ac3fa8b),
            ("w=10,h=10", "c", 0xeac44bbfdb26f63c),
            ("w=30,h=25", "a", 0x074811ac0b61e927),
            ("w=80,h=50", "a", 0xa537a39da81f2430),
            ("w=80,h=50", "c", 0x3bc8e243501200f1),
            ("w=81,h=50", "b", 0x6970c3b5db1b40db),
            ("w=100,h=80", "c", 0xd057d491088a5763),
            ("w=500,h=400", "a", 0x2666121c5f129633),
        ] {
            for p in [params.to_string(), format!("{params},unique=off")] {
                let desc = generate("nonogram", &p, seed).unwrap();
                let hash = desc.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
                assert_eq!(hash, before, "{p} {seed}");
            }
        }
    }

    #[test]
    fn largest_preset_is_fast() {
        let ((), done) = crate::work::counted(|| {
            let desc = generate("nonogram", "w=500,h=400", "big").unwrap();
            let mut game = load("nonogram", &desc).unwrap();
            assert!(game.solve() && game.solved());
        });
        crate::work::within(done, 4, 500 * 400);
    }
}
