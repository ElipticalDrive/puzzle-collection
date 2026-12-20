//! Minesweeper: open every safe cell of a minefield without opening a mine.
//!
//! Every board, at every size, is cleared from the given opening by
//! deduction alone. Generation:
//! 1. Pick a start cell near the centre; it and its neighbours stay clear.
//!    Scatter the requested share of mines over the rest.
//! 2. Run a deduction solver from the opening, driven by work queues so it
//!    is linear in what it opens: a number whose hidden neighbours must all
//!    be mines, a number already satisfied, and the difference rule between
//!    two nearby numbers (which includes the subset rule).
//! 3. When it is stuck, repair locally instead of starting over: flip one
//!    hidden cell next to a stuck number and flip a hidden cell of the other
//!    kind far from anything opened, so the count of mines stays put. Every
//!    deduction made so far stays valid: a hidden cell next to a number that
//!    was used can only have been in the shared part of a pair of numbers,
//!    whose difference the flip leaves alone. After a bounded number of
//!    repairs, a stuck number just loses one of its hidden mines, which
//!    always lets the solver go on. Hidden cells that no opened cell touches
//!    at the end (walled in by known mines) become mines.
//!
//! So the count of mines can end up a little off the request; the status
//! shows the true count. The solver never uses the count of mines.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct Mines;

const MIN_SIDE: usize = 4;
const MAX_SIDE: usize = 3000;

/// Colour of each number 1..=8 (index into `PALETTE`), avoiding red, which marks mistakes.
const NUM_COLOUR: [usize; 8] = [1, 2, 4, 5, 8, 6, 7, 11];

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 9),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 9),
    ParamSpec::int("mines", "Mines (% of cells)", 5, 30, 16),
];

impl Puzzle for Mines {
    fn id(&self) -> &'static str {
        "mines"
    }
    fn name(&self) -> &'static str {
        "Minesweeper"
    }
    fn blurb(&self) -> &'static str {
        "Open every safe cell of the minefield without opening a mine."
    }
    fn help(&self) -> &'static str {
        "Left-click a hidden cell to open it; a number tells how many of its eight neighbours hide a mine. \
         Right-click a hidden cell to flag or unflag it. Left-click a number whose flags are all placed to \
         open the rest of its neighbours. Opening a mine can be undone. Every board, at every size, can be \
         cleared from the given opening by deduction alone, without guessing and without the mine count. \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Small 9x9", "w=9,h=9,mines=16"),
            ("Medium 16x16", "w=16,h=16,mines=16"),
            ("Dense 30x16", "w=30,h=16,mines=20"),
            ("Large 60x40", "w=60,h=40,mines=18"),
            ("Huge 200x140", "w=200,h=140,mines=18"),
            ("Vast 1000x700", "w=1000,h=700,mines=18"),
            ("Enormous 3000x3000", "w=3000,h=3000,mines=16"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, pct) = (p.usize("w"), p.usize("h"), p.usize("mines"));
        let (start, mine) = build(w, h, pct, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var((start % w) as u64);
        out.var((start / w) as u64);
        let mut bits = vec![0u8; mine.len().div_ceil(8)];
        for (i, &m) in mine.iter().enumerate() {
            if m {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, start, mine) = parse(desc)?;
        Ok(Session::boxed(MinesGame::new(w, h, start, mine)))
    }
}

/// Width, height, start cell and mine bitmap of a description.
fn parse(desc: &[u8]) -> Result<(usize, usize, usize, Vec<bool>), String> {
    let mut r = Reader::new(desc);
    let w = r.range(MIN_SIDE, MAX_SIDE)?;
    let h = r.range(MIN_SIDE, MAX_SIDE)?;
    let sx = r.range(1, w - 2)?;
    let sy = r.range(1, h - 2)?;
    let n = w * h;
    let bits = r.take(n.div_ceil(8))?;
    let mine: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
    let start = sy * w + sx;
    let mut nb = [0usize; 8];
    let m = around(w, h, start, &mut nb);
    if mine[start] || nb[..m].iter().any(|&j| mine[j]) {
        return Err("puzzle description is corrupt".into());
    }
    Ok((w, h, start, mine))
}

/// The in-bounds neighbours of cell `i`, written to `out`; returns how many.
#[inline]
fn around(w: usize, h: usize, i: usize, out: &mut [usize; 8]) -> usize {
    let (x, y) = (i % w, i / w);
    let mut n = 0;
    for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
        for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
            if nx != x || ny != y {
                out[n] = ny * w + nx;
                n += 1;
            }
        }
    }
    n
}

/// Mine counts around every cell.
fn counts(w: usize, h: usize, mine: &[bool]) -> Vec<u8> {
    let mut cnt = vec![0u8; w * h];
    let mut nb = [0usize; 8];
    for (i, _) in mine.iter().enumerate().filter(|(_, m)| **m) {
        let m = around(w, h, i, &mut nb);
        for &j in &nb[..m] {
            cnt[j] += 1;
        }
    }
    cnt
}

/// A layout that the solver clears from its start cell, and that start cell.
fn build(w: usize, h: usize, pct: usize, rng: &mut Rng) -> (usize, Vec<bool>) {
    let n = w * h;
    let mut last = None;
    // Tiny boards may flood open completely from the start; they get a few
    // more mines on each new attempt.
    for attempt in 0..100 {
        let (start, mine) = layout(w, h, pct, attempt / 2, rng);
        let mut s = Solver::new(w, h, mine);
        s.settle(start, false);
        let mut budget = n / 4 + 64;
        while !s.run() {
            match s.stuck(rng) {
                Some(r) => {
                    s.repair(r, budget > 0, rng);
                    budget = budget.saturating_sub(1);
                }
                None => s.fill_pockets(),
            }
        }
        if !floods_open(w, h, start, &s.mine, &s.cnt) {
            return (start, s.mine);
        }
        last = Some((start, s.mine));
    }
    last.unwrap()
}

/// A start cell near the centre and mines scattered around its clear 3x3.
fn layout(w: usize, h: usize, pct: usize, extra: usize, rng: &mut Rng) -> (usize, Vec<bool>) {
    let n = w * h;
    let sx = (w / 2 + rng.below(3)).clamp(2, w - 1) - 1;
    let sy = (h / 2 + rng.below(3)).clamp(2, h - 1) - 1;
    let zone = |i: usize| (i % w).abs_diff(sx) <= 1 && (i / w).abs_diff(sy) <= 1;
    let target = ((n * pct + 50) / 100).max(1).saturating_add(extra).min(n - 9);
    let mut mine = vec![false; n];
    let mut placed = 0;
    while placed < target {
        let i = rng.below(n);
        if !mine[i] && !zone(i) {
            mine[i] = true;
            placed += 1;
        }
    }
    (sy * w + sx, mine)
}

/// Whether the opening flood from `start` already opens every safe cell.
fn floods_open(w: usize, h: usize, start: usize, mine: &[bool], cnt: &[u8]) -> bool {
    let mut seen = vec![false; w * h];
    let mut stack = vec![start];
    seen[start] = true;
    let mut opened = 1;
    let mut nb = [0usize; 8];
    while let Some(i) = stack.pop() {
        if cnt[i] != 0 {
            continue;
        }
        let m = around(w, h, i, &mut nb);
        for &j in &nb[..m] {
            if !seen[j] {
                seen[j] = true;
                opened += 1;
                stack.push(j);
            }
        }
    }
    opened == mine.iter().filter(|m| !**m).count()
}

const UNKNOWN: u8 = 0;
const OPENED: u8 = 1;
const KNOWN_MINE: u8 = 2;

/// Deduction from an opening, as a player would: every opened cell shows its
/// number, and the solver only opens or marks what the numbers force.
struct Solver {
    w: usize,
    h: usize,
    mine: Vec<bool>,
    cnt: Vec<u8>,
    st: Vec<u8>,
    /// Unknown neighbours of each cell.
    unk: Vec<u8>,
    /// Known mines around each cell.
    known: Vec<u8>,
    /// Bit 1: in `easy`; bit 2: in `pairs`.
    queued: Vec<u8>,
    easy: Vec<u32>,
    pairs: Vec<u32>,
    /// Opened cells that may still have unknown neighbours.
    front: Vec<u32>,
    opened: usize,
    safe: usize,
    /// Cells in the order they were opened.
    order: Vec<u32>,
}

impl Solver {
    fn new(w: usize, h: usize, mine: Vec<bool>) -> Solver {
        let n = w * h;
        let cnt = counts(w, h, &mine);
        let mut nb = [0usize; 8];
        let unk = (0..n).map(|i| around(w, h, i, &mut nb) as u8).collect();
        let safe = mine.iter().filter(|m| !**m).count();
        Solver {
            w,
            h,
            mine,
            cnt,
            st: vec![UNKNOWN; n],
            unk,
            known: vec![0; n],
            queued: vec![0; n],
            easy: Vec::new(),
            pairs: Vec::new(),
            front: Vec::new(),
            opened: 0,
            safe,
            order: Vec::new(),
        }
    }

    fn touch(&mut self, i: usize) {
        if self.queued[i] & 1 == 0 {
            self.queued[i] |= 1;
            self.easy.push(i as u32);
        }
        if self.queued[i] & 2 == 0 {
            self.queued[i] |= 2;
            self.pairs.push(i as u32);
        }
    }

    fn need(&self, i: usize) -> i32 {
        self.cnt[i] as i32 - self.known[i] as i32
    }

    /// Open an unknown cell, or mark it as a mine.
    fn settle(&mut self, i: usize, as_mine: bool) {
        debug_assert!(self.st[i] == UNKNOWN && self.mine[i] == as_mine, "a wrong deduction");
        self.st[i] = if as_mine { KNOWN_MINE } else { OPENED };
        let mut nb = [0usize; 8];
        let m = around(self.w, self.h, i, &mut nb);
        for &j in &nb[..m] {
            self.unk[j] -= 1;
            self.known[j] += as_mine as u8;
            if self.st[j] == OPENED {
                self.touch(j);
            }
        }
        if !as_mine {
            self.opened += 1;
            self.order.push(i as u32);
            if self.unk[i] > 0 {
                self.front.push(i as u32);
                self.touch(i);
            }
        }
    }

    /// Deduce until stuck; true when every safe cell is open.
    fn run(&mut self) -> bool {
        loop {
            if let Some(i) = self.easy.pop() {
                self.queued[i as usize] &= !1;
                self.single(i as usize);
            } else if let Some(i) = self.pairs.pop() {
                self.queued[i as usize] &= !2;
                self.pair(i as usize);
            } else {
                return self.opened == self.safe;
            }
        }
    }

    /// A number whose unknown neighbours are all mines, or all safe.
    fn single(&mut self, i: usize) {
        let u = self.unk[i] as i32;
        let need = self.need(i);
        if u == 0 || (need != 0 && need != u) {
            return;
        }
        let mut nb = [0usize; 8];
        let m = around(self.w, self.h, i, &mut nb);
        for &j in &nb[..m] {
            if self.st[j] == UNKNOWN {
                self.settle(j, need != 0);
            }
        }
    }

    /// Unknown neighbours of the cell at offset (dx, dy) from `i`, as bits
    /// of the 7x7 window centred on `i`.
    fn mask(&self, i: usize, dx: i32, dy: i32) -> u64 {
        let (x, y) = ((i % self.w) as i32, (i / self.w) as i32);
        let mut bits = 0;
        for ey in dy - 1..=dy + 1 {
            for ex in dx - 1..=dx + 1 {
                let (nx, ny) = (x + ex, y + ey);
                if (ex, ey) == (dx, dy) || nx < 0 || ny < 0 || nx >= self.w as i32 || ny >= self.h as i32 {
                    continue;
                }
                if self.st[ny as usize * self.w + nx as usize] == UNKNOWN {
                    bits |= 1 << ((ey + 3) * 7 + ex + 3);
                }
            }
        }
        bits
    }

    fn settle_bits(&mut self, i: usize, mut bits: u64, as_mine: bool) {
        let (x, y) = ((i % self.w) as i32, (i / self.w) as i32);
        while bits != 0 {
            let b = bits.trailing_zeros() as i32;
            bits &= bits - 1;
            let (nx, ny) = (x + b % 7 - 3, y + b / 7 - 3);
            self.settle(ny as usize * self.w + nx as usize, as_mine);
        }
    }

    /// The difference rule between `i` and an opened cell up to two steps
    /// away: if the mines `i` needs beyond the other's, `d`, equal the count
    /// of cells only `i` sees, those are mines and the cells only the other
    /// sees are safe.
    fn pair(&mut self, i: usize) {
        if self.unk[i] == 0 {
            return;
        }
        let (x, y) = ((i % self.w) as i32, (i / self.w) as i32);
        let mi = self.mask(i, 0, 0);
        let ni = self.need(i);
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (nx, ny) = (x + dx, y + dy);
                if (dx, dy) == (0, 0) || nx < 0 || ny < 0 || nx >= self.w as i32 || ny >= self.h as i32 {
                    continue;
                }
                let j = ny as usize * self.w + nx as usize;
                if self.st[j] != OPENED || self.unk[j] == 0 {
                    continue;
                }
                let mj = self.mask(i, dx, dy);
                if mi & mj == 0 || mi == mj {
                    continue;
                }
                let (a, b) = (mi & !mj, mj & !mi);
                let d = ni - self.need(j);
                let (mines, safe) = if d == a.count_ones() as i32 {
                    (a, b)
                } else if -d == b.count_ones() as i32 {
                    (b, a)
                } else {
                    continue;
                };
                self.settle_bits(i, mines, true);
                self.settle_bits(i, safe, false);
                self.touch(i);
                return;
            }
        }
    }

    /// An opened cell with unknown neighbours, at random; None if none is left.
    fn stuck(&mut self, rng: &mut Rng) -> Option<usize> {
        while !self.front.is_empty() {
            let k = rng.below(self.front.len());
            let i = self.front[k] as usize;
            if self.unk[i] > 0 {
                return Some(i);
            }
            self.front.swap_remove(k);
        }
        None
    }

    /// Toggle the mine on an unknown cell, keeping the numbers true.
    fn flip(&mut self, i: usize) {
        debug_assert_eq!(self.st[i], UNKNOWN);
        self.mine[i] = !self.mine[i];
        let add = self.mine[i];
        if add {
            self.safe -= 1;
        } else {
            self.safe += 1;
        }
        let mut nb = [0usize; 8];
        let m = around(self.w, self.h, i, &mut nb);
        for &j in &nb[..m] {
            if add {
                self.cnt[j] += 1;
            } else {
                self.cnt[j] -= 1;
            }
            if self.st[j] == OPENED {
                self.touch(j);
            }
        }
    }

    /// An unknown cell with the given content that no opened cell touches.
    fn far(&self, want_mine: bool, rng: &mut Rng) -> Option<usize> {
        let mut nb = [0usize; 8];
        for _ in 0..32 {
            let i = rng.below(self.mine.len());
            if self.st[i] == UNKNOWN && self.mine[i] == want_mine {
                let m = around(self.w, self.h, i, &mut nb);
                if nb[..m].iter().all(|&j| self.st[j] != OPENED) {
                    return Some(i);
                }
            }
        }
        None
    }

    /// Change the layout around the stuck number `r` (with 0 < need < unknown).
    fn repair(&mut self, r: usize, balanced: bool, rng: &mut Rng) {
        let mut nb = [0usize; 8];
        let m = around(self.w, self.h, r, &mut nb);
        let mut hidden = [0usize; 8];
        let mut k = 0;
        for &j in &nb[..m] {
            if self.st[j] == UNKNOWN && (balanced || self.mine[j]) {
                hidden[k] = j;
                k += 1;
            }
        }
        let c = hidden[rng.below(k)];
        self.flip(c);
        if balanced && let Some(f) = self.far(self.mine[c], rng) {
            self.flip(f);
        }
    }

    /// Unknown cells no opened cell touches are walled in by known mines:
    /// they become mines, which need not be found.
    fn fill_pockets(&mut self) {
        for i in 0..self.mine.len() {
            if self.st[i] == UNKNOWN && !self.mine[i] {
                self.flip(i);
            }
        }
    }
}

const HIDDEN: u8 = 0;
const SHOWN: u8 = 1;
const FLAG: u8 = 2;

struct MinesGame {
    w: usize,
    h: usize,
    mine: Vec<bool>,
    cnt: Vec<u8>,
    st: Vec<u8>,
    mines: usize,
    flags: usize,
    /// Safe cells not yet open.
    hidden_safe: usize,
    mines_open: usize,
    cursor: Cursor,
}

enum MinesMove {
    Open(Vec<u32>),
    Close(Vec<u32>),
    Flag(u32),
    All(Vec<u8>),
}

/// Open `from` and, through zeros, everything a click there opens. Cells
/// are marked shown and listed in `out`; the caller may hide them again.
fn flood(w: usize, h: usize, mine: &[bool], cnt: &[u8], st: &mut [u8], from: usize, out: &mut Vec<u32>) {
    if st[from] != HIDDEN {
        return;
    }
    st[from] = SHOWN;
    let mut next = out.len();
    out.push(from as u32);
    let mut nb = [0usize; 8];
    while next < out.len() {
        let i = out[next] as usize;
        next += 1;
        if mine[i] || cnt[i] != 0 {
            continue;
        }
        let m = around(w, h, i, &mut nb);
        for &j in &nb[..m] {
            if st[j] == HIDDEN {
                st[j] = SHOWN;
                out.push(j as u32);
            }
        }
    }
}

impl MinesGame {
    fn new(w: usize, h: usize, start: usize, mine: Vec<bool>) -> MinesGame {
        let cnt = counts(w, h, &mine);
        let n = w * h;
        let mut g = MinesGame {
            w,
            h,
            mine,
            cnt,
            st: vec![HIDDEN; n],
            mines: 0,
            flags: 0,
            hidden_safe: 0,
            mines_open: 0,
            cursor: Cursor::new(w, h),
        };
        let mut opened = Vec::new();
        g.flood(start, &mut opened);
        g.recount();
        g
    }

    fn recount(&mut self) {
        self.mines = self.mine.iter().filter(|m| **m).count();
        self.flags = self.st.iter().filter(|&&s| s == FLAG).count();
        self.hidden_safe = 0;
        self.mines_open = 0;
        for (&s, &m) in self.st.iter().zip(&self.mine) {
            match (s == SHOWN, m) {
                (true, true) => self.mines_open += 1,
                (false, false) => self.hidden_safe += 1,
                _ => {}
            }
        }
    }

    /// See [`flood`].
    fn flood(&mut self, from: usize, out: &mut Vec<u32>) {
        flood(self.w, self.h, &self.mine, &self.cnt, &mut self.st, from, out);
    }

    /// The move opening the floods from `cells`, if it opens anything.
    fn open(&mut self, cells: &[usize]) -> Act<MinesMove> {
        let mut out = Vec::new();
        for &c in cells {
            self.flood(c, &mut out);
        }
        for &i in &out {
            self.st[i as usize] = HIDDEN;
        }
        if out.is_empty() { Act::None } else { Act::Move(MinesMove::Open(out)) }
    }

    fn flags_around(&self, i: usize) -> usize {
        let mut nb = [0usize; 8];
        let m = around(self.w, self.h, i, &mut nb);
        nb[..m].iter().filter(|&&j| self.st[j] == FLAG).count()
    }

    fn click(&mut self, i: usize, button: Button) -> Act<MinesMove> {
        match (button, self.st[i]) {
            (Button::Left, HIDDEN) => self.open(&[i]),
            (Button::Left, SHOWN) if !self.mine[i] && self.cnt[i] > 0 => {
                if self.flags_around(i) != self.cnt[i] as usize {
                    return Act::None;
                }
                let mut nb = [0usize; 8];
                let m = around(self.w, self.h, i, &mut nb);
                self.open(&nb[..m])
            }
            (Button::Right, HIDDEN | FLAG) => Act::Move(MinesMove::Flag(i as u32)),
            _ => Act::None,
        }
    }

    fn fill(&self, i: usize, detail: bool, t: &Theme) -> u32 {
        match self.st[i] {
            HIDDEN => t.given,
            FLAG if detail => t.given,
            FLAG => t.accent,
            _ if self.mine[i] => t.err_bg,
            _ if detail && self.cnt[i] > 0 && self.flags_around(i) > self.cnt[i] as usize => t.err_bg,
            _ => t.cell,
        }
    }
}

impl Rules for MinesGame {
    type Move = MinesMove;

    /// A mine that was opened is a loss, not a mistake to find.
    fn is_mistake(&self, [x0, y0, x1, y1]: [f32; 4]) -> bool {
        cell_at((x0 + x1) / 2.0, (y0 + y1) / 2.0, self.w, self.h).is_none_or(|i| !self.mine[i])
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<MinesMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &MinesMove) -> Option<String> {
        let at = |i: u32| format!("r{}c{}", i as usize / self.w + 1, i as usize % self.w + 1);
        match mv {
            MinesMove::Open(cells) => match cells[..] {
                [i] => Some(format!("{} opened", at(i))),
                _ => Some(format!("{} cells opened", cells.len())),
            },
            MinesMove::Flag(i) if self.st.get(*i as usize) == Some(&FLAG) => Some(format!("{} unflagged", at(*i))),
            MinesMove::Flag(i) => Some(format!("{} flagged", at(*i))),
            MinesMove::Close(_) | MinesMove::All(_) => None,
        }
    }

    fn apply(&mut self, mv: MinesMove) -> MinesMove {
        match mv {
            MinesMove::Open(cells) => {
                for &i in &cells {
                    let i = i as usize;
                    self.st[i] = SHOWN;
                    if self.mine[i] {
                        self.mines_open += 1;
                    } else {
                        self.hidden_safe -= 1;
                    }
                }
                MinesMove::Close(cells)
            }
            MinesMove::Close(cells) => {
                for &i in &cells {
                    let i = i as usize;
                    self.st[i] = HIDDEN;
                    if self.mine[i] {
                        self.mines_open -= 1;
                    } else {
                        self.hidden_safe += 1;
                    }
                }
                MinesMove::Open(cells)
            }
            MinesMove::Flag(i) => {
                let s = &mut self.st[i as usize];
                if *s == FLAG {
                    *s = HIDDEN;
                    self.flags -= 1;
                } else {
                    *s = FLAG;
                    self.flags += 1;
                }
                MinesMove::Flag(i)
            }
            MinesMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                MinesMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.hidden_safe == 0 && self.mines_open == 0
    }

    fn solve_move(&self) -> MinesMove {
        MinesMove::All(self.mine.iter().map(|&m| if m { FLAG } else { SHOWN }).collect())
    }

    /// Wrong flags off, opened mines closed, then the safe cells in as few
    /// clicks as there are: the zeros first, since each opens its whole area.
    /// Mines are left as they are, flagged or not.
    fn solve_steps(&self) -> Option<Vec<MinesMove>> {
        let mut steps = Vec::new();
        let mut st = self.st.clone();
        for (i, s) in st.iter_mut().enumerate() {
            match (*s, self.mine[i]) {
                (FLAG, false) => steps.push(MinesMove::Flag(i as u32)),
                (SHOWN, true) => steps.push(MinesMove::Close(vec![i as u32])),
                _ => continue,
            }
            *s = HIDDEN;
        }
        for zeros in [true, false] {
            for i in 0..st.len() {
                if st[i] == HIDDEN && !self.mine[i] && (self.cnt[i] == 0) == zeros {
                    let mut out = Vec::new();
                    flood(self.w, self.h, &self.mine, &self.cnt, &mut st, i, &mut out);
                    steps.push(MinesMove::Open(out));
                }
            }
        }
        Some(steps)
    }

    fn status(&self) -> String {
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let mut s = format!(
            "Mines {}, flags {}, {} cell{} to open",
            self.mines,
            self.flags,
            self.hidden_safe,
            plural(self.hidden_safe)
        );
        if self.mines_open > 0 {
            s.push_str(&format!(", {} mine{} opened", self.mines_open, plural(self.mines_open)));
        }
        s.push('.');
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let detail = s == 1;
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = self.fill(y * w + x, detail, t);
                let start = x;
                x += s;
                while x < x1 && self.fill(y * w + x, detail, t) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        c.grid(v, t, w, h, 0, 0);
        if detail && v.scale >= 4.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let (fx, fy) = (x as f32, y as f32);
                    match self.st[i] {
                        SHOWN if self.mine[i] => c.disc(fx + 0.5, fy + 0.5, 0.3, t.err),
                        SHOWN if self.cnt[i] > 0 && v.scale >= 9.0 => {
                            let n = self.cnt[i] as usize;
                            let colour = if self.flags_around(i) > n { t.err } else { PALETTE[NUM_COLOUR[n - 1]] };
                            c.num(fx + 0.5, fy + 0.5, 0.7, colour, n as u64);
                        }
                        FLAG if v.scale >= 6.0 => {
                            let (px, top, mid) = (fx + 0.38, fy + 0.2, fy + 0.52);
                            c.line(px, top, px, fy + 0.8, 0.07, t.ink);
                            c.line(fx + 0.24, fy + 0.8, fx + 0.62, fy + 0.8, 0.07, t.ink);
                            c.line(px, top, fx + 0.76, fy + 0.36, 0.09, t.accent);
                            c.line(fx + 0.76, fy + 0.36, px, mid, 0.09, t.accent);
                            c.disc(fx + 0.5, fy + 0.36, 0.1, t.accent);
                        }
                        FLAG => c.disc(fx + 0.5, fy + 0.5, 0.3, t.accent),
                        _ => {}
                    }
                }
            }
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    fn desc(w: usize, h: usize, pct: usize, seed: &str) -> Vec<u8> {
        generate("mines", &format!("w={w},h={h},mines={pct}"), seed).unwrap()
    }

    /// The solver from scratch on a final layout: does it clear the board?
    fn solve_fresh(w: usize, h: usize, start: usize, mine: Vec<bool>) -> Solver {
        let mut s = Solver::new(w, h, mine);
        s.settle(start, false);
        assert!(s.run(), "{w}x{h}: the solver got stuck on the final layout");
        s
    }

    fn click(game: &mut Box<dyn Game>, w: usize, i: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn generated_boards_clear_without_guessing() {
        let sizes = [(4, 4), (4, 9), (5, 5), (9, 9), (16, 16), (30, 16), (60, 40), (200, 140)];
        for (w, h) in sizes {
            for pct in [5, 16, 30] {
                for seed in 0..4 {
                    let d = desc(w, h, pct, &format!("g{seed}"));
                    let (_, _, start, mine) = parse(&d).unwrap();
                    let total = mine.iter().filter(|m| **m).count();
                    let s = solve_fresh(w, h, start, mine.clone());
                    assert_eq!(s.opened, w * h - total);
                    let game = load("mines", &d).unwrap();
                    assert!(!game.solved(), "{w}x{h} {pct}% starts solved");
                    let target = (w * h * pct + 50) / 100;
                    if w * h >= 400 {
                        assert!(
                            total * 100 >= target * 80 && total * 100 <= target * 120,
                            "{w}x{h} {pct}%: {total} mines for {target}"
                        );
                    }
                    if seed == 0 {
                        println!("{w}x{h} {pct}%: {total} mines for {target}");
                    }
                }
            }
        }
    }

    #[test]
    fn clicking_the_solvers_cells_wins() {
        for (w, h, pct) in [(9, 9, 16), (16, 16, 20), (30, 16, 30)] {
            for seed in 0..5 {
                let d = desc(w, h, pct, &format!("c{seed}"));
                let (_, _, start, mine) = parse(&d).unwrap();
                let s = solve_fresh(w, h, start, mine.clone());
                let mut game = load("mines", &d).unwrap();
                assert!(!game.solved());
                for &i in &s.order {
                    click(&mut game, w, i as usize, Button::Left);
                }
                assert!(game.solved(), "{w}x{h} seed {seed}");
                let mines = mine.iter().filter(|m| **m).count();
                assert_eq!(game.status(), format!("Mines {mines}, flags 0, 0 cells to open."));
            }
        }
    }

    #[test]
    fn opening_a_mine_is_not_a_win_and_undo_recovers() {
        let (w, h) = (16, 16);
        let d = desc(w, h, 20, "boom");
        let (_, _, start, mine) = parse(&d).unwrap();
        let s = solve_fresh(w, h, start, mine.clone());
        let mut game = load("mines", &d).unwrap();
        // Open everything safe but one cell, then a mine, then the last cell.
        let last = *s.order.last().unwrap() as usize;
        for &i in &s.order[..s.order.len() - 1] {
            click(&mut game, w, i as usize, Button::Left);
        }
        let m = (0..w * h).find(|&i| mine[i]).unwrap();
        click(&mut game, w, m, Button::Left);
        assert!(game.status().ends_with(", 1 mine opened."), "{}", game.status());
        click(&mut game, w, last, Button::Left);
        assert!(!game.solved(), "solved with a mine open");
        assert!(game.undo());
        assert!(game.undo());
        assert!(!game.status().contains("opened"));
        click(&mut game, w, last, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn keys_alone_win() {
        let d = generate("mines", "", "keys").unwrap();
        let (w, h, start, mine) = parse(&d).unwrap();
        let mut game = load("mines", &d).unwrap();
        // The same game on the side, to know which cells are still hidden.
        let mut twin = MinesGame::new(w, h, start, mine.clone());
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        let m = (0..w * h).find(|&i| mine[i]).unwrap();
        press_at(&mut *game, w, &mut at, m, 'x' as u32);
        assert!(game.status().contains("flags 1"), "{}", game.status());
        for i in (0..w * h).filter(|&i| !mine[i]) {
            if twin.st[i] == HIDDEN {
                press_at(&mut *game, w, &mut at, i, key::ENTER);
                if let Act::Move(mv) = twin.open(&[i]) {
                    twin.apply(mv);
                }
            }
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn flags_and_chords() {
        let (w, h) = (16, 16);
        let d = desc(w, h, 16, "chord");
        let (_, _, start, mine) = parse(&d).unwrap();
        let mut game = load("mines", &d).unwrap();
        let g = MinesGame::new(w, h, start, mine.clone());
        let mut nb = [0usize; 8];
        // An open number on the edge of the opening: flag its mines, then chord it.
        let i = (0..w * h)
            .find(|&i| {
                let m = around(w, h, i, &mut nb);
                g.st[i] == SHOWN && g.cnt[i] > 0 && nb[..m].iter().any(|&j| g.st[j] == HIDDEN && !mine[j])
            })
            .unwrap();
        let m = around(w, h, i, &mut nb);
        let before = game.status();
        click(&mut game, w, i, Button::Left);
        assert_eq!(game.status(), before, "chord without flags");
        for &j in &nb[..m] {
            if mine[j] {
                click(&mut game, w, j, Button::Right);
            }
        }
        assert!(game.status().contains(&format!("flags {}", g.cnt[i])));
        click(&mut game, w, i, Button::Left);
        assert_ne!(game.status().split(", ").nth(2), before.split(", ").nth(2), "chord opened nothing");
        assert!(!game.status().contains("opened."));
        assert!(game.undo());
        click(&mut game, w, nb[0], Button::Right);
        click(&mut game, w, nb[0], Button::Right);
        game.restart();
        assert_eq!(game.status(), before);
    }

    /// An independent check on small boards: opening only cells that are safe
    /// in every mine layout fitting the numbers seen (by enumeration) clears
    /// the board.
    #[test]
    fn brute_force_clears_small_boards() {
        for (w, h) in [(4, 4), (5, 5), (6, 5)] {
            for pct in [16, 30] {
                for seed in 0..15 {
                    let d = desc(w, h, pct, &format!("b{seed}"));
                    let (_, _, start, mine) = parse(&d).unwrap();
                    let mut g = MinesGame::new(w, h, start, mine.clone());
                    let mut nb = [0usize; 8];
                    loop {
                        let shown = |i: usize| g.st[i] == SHOWN;
                        let numbers: Vec<usize> = (0..w * h).filter(|&i| shown(i)).collect();
                        let edge: Vec<usize> = (0..w * h)
                            .filter(|&i| {
                                let m = around(w, h, i, &mut nb);
                                !shown(i) && nb[..m].iter().any(|&j| shown(j))
                            })
                            .collect();
                        assert!(edge.len() <= 20);
                        let mut ever_mine = 0u32;
                        for set in 0u32..1 << edge.len() {
                            let fits = numbers.iter().all(|&i| {
                                let m = around(w, h, i, &mut nb);
                                let k = nb[..m]
                                    .iter()
                                    .filter(|j| edge.iter().position(|e| e == *j).is_some_and(|p| set >> p & 1 != 0))
                                    .count();
                                k == g.cnt[i] as usize
                            });
                            if fits {
                                ever_mine |= set;
                            }
                        }
                        let safe: Vec<usize> =
                            edge.iter().enumerate().filter(|(p, _)| ever_mine >> p & 1 == 0).map(|(_, &c)| c).collect();
                        if safe.is_empty() {
                            break;
                        }
                        for c in safe {
                            assert!(!mine[c]);
                            let mut out = Vec::new();
                            g.flood(c, &mut out);
                        }
                    }
                    g.recount();
                    assert_eq!(g.hidden_safe, 0, "{w}x{h} {pct}% seed {seed}: brute force stuck");
                }
            }
        }
    }

    #[test]
    fn corrupt_descriptions_are_rejected() {
        let mut d = desc(9, 9, 16, "x");
        assert!(parse(&d).is_ok());
        let (_, _, start, _) = parse(&d).unwrap();
        d[4 + start / 8] |= 1 << (start % 8); // a mine on the start cell
        assert!(load("mines", &d).is_err());
        assert!(load("mines", &[9, 9, 0, 4]).is_err());
    }

    #[test]
    fn huge_board_generates_and_clears() {
        let t = std::time::Instant::now();
        let d = desc(3000, 3000, 16, "huge");
        println!("3000x3000 generated in {:?}", t.elapsed());
        let (w, h, start, mine) = parse(&d).unwrap();
        solve_fresh(w, h, start, mine);
        let game = load("mines", &d).unwrap();
        assert!(!game.solved());
        assert!(game.status().starts_with("Mines "));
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
    }

    #[test]
    fn solving_is_a_step_for_each_thing_wrong() {
        let desc = crate::generate("mines", "w=16,h=16,mines=16", "steps").unwrap();
        let mut play = crate::Play::new("mines", "w=16,h=16,mines=16", "steps", &desc).unwrap();
        let (w, h, start, mine) = parse(&desc).unwrap();
        let cnt = counts(w, h, &mine);
        // The clicks that open the rest of the board, found by playing them.
        let mut left = MinesGame::new(w, h, start, mine.clone());
        let mut clicks = Vec::new();
        for zeros in [true, false] {
            for i in (0..w * h).filter(|&i| !mine[i] && (cnt[i] == 0) == zeros) {
                if let Act::Move(mv) = left.click(i, Button::Left) {
                    left.apply(mv);
                    clicks.push(i);
                }
            }
        }
        assert!(left.solved());
        let click = |play: &mut crate::Play, i: usize, button| {
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            assert!(play.input(&Input::Down { x, y, button }));
            play.input(&Input::Up { x, y, button });
        };
        let half = clicks.len() / 2;
        for &i in &clicks[..half] {
            click(&mut play, i, Button::Left);
        }
        let mines: Vec<usize> = (0..w * h).filter(|&i| mine[i]).collect();
        click(&mut play, mines[0], Button::Left);
        click(&mut play, mines[1], Button::Left);
        click(&mut play, mines[2], Button::Right); // right
        click(&mut play, clicks[half], Button::Right);
        solve_takes(&mut play, &desc, 2 + 1 + clicks.len() - half);
    }
}
