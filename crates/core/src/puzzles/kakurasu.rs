//! Kakurasu: shade cells so that every row and column hits its weighted sum.
//! The columns are worth 1, 2, 3, ... from the left and the rows from the
//! top; a row adds up the column values of its shaded cells, a column the row
//! values of its shaded cells.
//!
//! Generation draws a random picture and takes its sums. Up to
//! [`PROVEN_CELLS`] cells the picture is then proven to be the only answer by
//! [`Solver`]: subset-sum reasoning line by line plus a bounded search. While
//! it cannot be proven, a cell in the open part is flipped and the proof
//! retried. After [`MAX_FLIPS`] flips whole open lines are shaded or cleared
//! instead; such a line is forced by its sum alone, so this ends. Larger
//! boards are left as drawn and any picture with the right sums wins.
//!
//! With `unique` on, larger boards come from [`peel`] instead: rows and
//! columns are taken away in a random order, and what is left of each line
//! when it goes is shaded (or left clear) but for a few light cells whose sum
//! no other cells make. Line reasoning in that order solves it, which the
//! generator checks with [`Solver::solves_in_order`].

use crate::cursor::{Cursor, Keyed};
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};

pub struct Kakurasu;

const MIN_SIDE: usize = 3;
const MAX_SIDE: usize = 1000;
/// Up to this many cells the solution is proven unique.
const PROVEN_CELLS: usize = 169;
/// Search nodes allowed for one proof.
const NODE_BUDGET: usize = 400;
/// Single-cell repairs before whole lines are forced.
const MAX_FLIPS: usize = 2000;

const UNKNOWN: u8 = 0;
const SHADED: u8 = 1;
const CLEAR: u8 = 2;

/// The largest sum of the cells of a peeled line that differ from the rest.
const ODD_SUM: usize = 127;

static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 5),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 5),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Kakurasu {
    fn id(&self) -> &'static str {
        "kakurasu"
    }
    fn name(&self) -> &'static str {
        "Kakurasu"
    }
    fn blurb(&self) -> &'static str {
        "Shade cells so that every row and column adds up to its number, counting each cell by its position."
    }
    fn help(&self) -> &'static str {
        "Columns are worth 1, 2, 3, ... from the left and rows 1, 2, 3, ... from the top. The values of the \
         shaded columns in a row must add up to the number at its right; the values of the shaded rows in a \
         column to the number below it. Click to shade or clear a cell, right-click to cross out a cell that \
         is surely clear; drag to repeat. Boards of up to 169 cells have exactly one solution. With unique \
         solution on every size has exactly one, which can be reasoned out line by line; larger boards then \
         look woven, as long runs of a line are shaded or clear alike. With it off, any shading with the \
         right sums wins on boards of more than 169 cells. Keys: the arrows move a frame, Enter clicks its cell, X \
         right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4×4", "w=4,h=4,unique=on"),
            ("5×5", "w=5,h=5,unique=on"),
            ("6×6", "w=6,h=6,unique=on"),
            ("8×8", "w=8,h=8,unique=on"),
            ("10×10", "w=10,h=10,unique=on"),
            ("20×15", "w=20,h=15,unique=on"),
            ("100×70", "w=100,h=70,unique=on"),
            ("400×300", "w=400,h=300,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let pic = if p.get("unique") == 1 && w * h > PROVEN_CELLS {
            unique_by_peeling(w, h, rng)
        } else {
            let mut pic = picture(w, h, rng);
            if w * h <= PROVEN_CELLS {
                make_unique(w, h, &mut pic, rng);
            }
            pic
        };
        Ok(encode(w, h, &pic))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(MIN_SIDE, MAX_SIDE)?;
        let h = r.range(MIN_SIDE, MAX_SIDE)?;
        let bytes = r.take((w * h).div_ceil(8))?;
        let pic: Vec<bool> = (0..w * h).map(|i| bytes[i / 8] >> (i % 8) & 1 != 0).collect();
        if !pic.contains(&true) {
            return Err("puzzle description is corrupt".into());
        }
        Ok(Session::boxed(Board::new(w, h, pic)))
    }
}

fn encode(w: usize, h: usize, pic: &[bool]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    for byte in pic.chunks(8) {
        out.u8(byte.iter().enumerate().fold(0, |b, (k, &on)| b | (on as u8) << k));
    }
    out.0
}

/// A random picture, 30% to 60% shaded, never blank.
fn picture(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let density = 30 + rng.below(31);
    let mut pic: Vec<bool> = (0..w * h).map(|_| rng.below(100) < density).collect();
    if !pic.contains(&true) {
        pic[rng.below(w * h)] = true;
    }
    pic
}

/// Row sums then column sums of the cells that are `on`.
fn sums(w: usize, h: usize, on: impl Fn(usize) -> bool) -> Vec<u32> {
    let mut out = vec![0u32; h + w];
    for y in 0..h {
        for x in 0..w {
            if on(y * w + x) {
                out[y] += x as u32 + 1;
                out[h + x] += y as u32 + 1;
            }
        }
    }
    out
}

/// Change `pic` until its sums have no other solution.
fn make_unique(w: usize, h: usize, pic: &mut [bool], rng: &mut Rng) {
    let mut solver = Solver::new(w, h);
    let mut flips = 0;
    loop {
        let open = match solver.prove(pic, NODE_BUDGET) {
            Proof::Unique if pic.contains(&true) => return,
            Proof::Unique => vec![rng.below(w * h)],
            Proof::Other(other) => (0..w * h).filter(|&i| other[i] != pic[i]).collect(),
            Proof::Unknown(open) => open,
        };
        let cell = open[rng.below(open.len())];
        if flips < MAX_FLIPS {
            flips += 1;
            pic[cell] = !pic[cell];
        } else {
            let y = cell / w;
            let on = rng.below(2) == 0;
            pic[y * w..(y + 1) * w].fill(on);
        }
    }
}

/// A picture that line reasoning solves, so it has no other. The check
/// cannot fail; a picture that is blank or did fail it is never handed out.
fn unique_by_peeling(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let mut solver = Solver::new(w, h);
    loop {
        let (pic, order) = peel(w, h, rng);
        if pic.contains(&true) && solver.solves_in_order(&pic, &order) {
            return pic;
        }
    }
}

/// A picture and the order of lines in which line reasoning solves it.
fn peel(w: usize, h: usize, rng: &mut Rng) -> (Vec<bool>, Vec<usize>) {
    let mut pic = vec![false; w * h];
    let mut order = Vec::new();
    // The lines not yet taken away, rows first as in `Solver`.
    let mut open = vec![true; h + w];
    let (mut rows, mut cols) = (h, w);
    while rows > 0 && cols > 0 {
        let is_row = rng.below(rows + cols) < rows;
        let (first, len, left) = if is_row { (0, h, &mut rows) } else { (h, w, &mut cols) };
        let pick = rng.below(*left);
        let line = (first..first + len).filter(|&l| open[l]).nth(pick).expect("a line is left");
        *left -= 1;
        open[line] = false;
        order.push(line);
        // The positions of the line's cells that are still open.
        let cross: Vec<usize> =
            if is_row { (0..w).filter(|&x| open[h + x]).collect() } else { (0..h).filter(|&y| open[y]).collect() };
        let at = |k: usize| if is_row { line * w + k } else { k * w + line - h };
        let shade = rng.below(2) == 0;
        for &k in &cross {
            pic[at(k)] = shade;
        }
        for k in odd_cells(&cross, rng) {
            pic[at(k)] = !shade;
        }
    }
    (pic, order)
}

/// Some of the lightest of the positions `open` (ascending, each worth one
/// more than itself) such that no other positions in `open` have their sum.
fn odd_cells(open: &[usize], rng: &mut Rng) -> Vec<usize> {
    let light = &open[..open.len().min(6)];
    for _ in 0..4 {
        let mask = rng.below(1 << light.len());
        let some: Vec<usize> = (0..light.len()).filter(|&j| mask >> j & 1 != 0).map(|j| light[j]).collect();
        let sum: usize = some.iter().map(|&k| k + 1).sum();
        if sum > ODD_SUM {
            continue;
        }
        // Bit `s`: some subset sums to `s`; in `twice`, more than one does.
        let (mut once, mut twice) = (1u128, 0u128);
        for &k in open.iter().take_while(|&&k| k < sum) {
            let v = k + 1;
            twice |= twice << v | (once & once << v);
            once |= once << v;
        }
        if twice >> sum & 1 == 0 {
            return some;
        }
    }
    Vec::new()
}

enum Proof {
    Unique,
    /// A second picture with the same sums.
    Other(Vec<bool>),
    /// Out of budget; the cells line reasoning alone leaves open.
    Unknown(Vec<usize>),
}

/// Lines are numbered rows first (`0..h`), then columns (`h..h + w`).
struct Solver {
    w: usize,
    h: usize,
    target: Vec<u32>,
    cells: Vec<u8>,
    /// Decided cells in order, for backtracking.
    trail: Vec<usize>,
    queue: Vec<usize>,
    queued: Vec<bool>,
    // Scratch for one line.
    open: Vec<(usize, usize)>,
    prefix: Vec<u64>,
    back: Vec<u64>,
}

/// Word `i` of the bitset `a` shifted up by `by`.
fn shifted_up(a: &[u64], i: usize, by: usize) -> u64 {
    let (q, r) = (by / 64, by % 64);
    if i < q {
        return 0;
    }
    let low = if r > 0 && i > q { a[i - q - 1] >> (64 - r) } else { 0 };
    a[i - q] << r | low
}

/// Word `i` of the bitset `a` shifted down by `by`.
fn shifted_down(a: &[u64], i: usize, by: usize) -> u64 {
    let (q, r) = (by / 64, by % 64);
    let at = |k: usize| a.get(k).copied().unwrap_or(0);
    let high = if r > 0 { at(i + q + 1) << (64 - r) } else { 0 };
    at(i + q) >> r | high
}

impl Solver {
    fn new(w: usize, h: usize) -> Solver {
        Solver {
            w,
            h,
            target: vec![0; h + w],
            cells: vec![UNKNOWN; w * h],
            trail: Vec::new(),
            queue: Vec::new(),
            queued: vec![false; h + w],
            open: Vec::new(),
            prefix: Vec::new(),
            back: Vec::new(),
        }
    }

    /// The `k`-th cell of a line; it is worth `k + 1` there.
    fn cell(&self, line: usize, k: usize) -> usize {
        if line < self.h { line * self.w + k } else { k * self.w + line - self.h }
    }

    fn len(&self, line: usize) -> usize {
        if line < self.h { self.w } else { self.h }
    }

    fn push(&mut self, line: usize) {
        if !self.queued[line] {
            self.queued[line] = true;
            self.queue.push(line);
        }
    }

    fn set(&mut self, i: usize, v: u8) {
        self.cells[i] = v;
        self.trail.push(i);
        self.push(i / self.w);
        self.push(self.h + i % self.w);
    }

    /// Decide every cell of a line that all ways of reaching its sum agree
    /// on. False if there is no way.
    fn line(&mut self, line: usize) -> bool {
        let mut rest = self.target[line] as i64;
        let mut free = 0i64;
        self.open.clear();
        for k in 0..self.len(line) {
            let i = self.cell(line, k);
            match self.cells[i] {
                SHADED => rest -= k as i64 + 1,
                UNKNOWN => {
                    free += k as i64 + 1;
                    self.open.push((i, k + 1));
                }
                _ => {}
            }
        }
        if rest < 0 || rest > free {
            return false;
        }
        // Look for the shaded cells or for the clear ones, whichever have the
        // smaller sum: the answer is the same and the bitsets are shorter.
        let flip = rest > free - rest;
        let (rest, m) = (rest.min(free - rest) as usize, self.open.len());
        let n = rest / 64 + 1;
        // prefix[k]: sums reachable with the first k open cells.
        self.prefix.clear();
        self.prefix.resize((m + 1) * n, 0);
        self.prefix[0] = 1;
        for k in 0..m {
            let v = self.open[k].1;
            let (done, next) = self.prefix.split_at_mut((k + 1) * n);
            let old = &done[k * n..];
            for i in 0..n {
                next[i] = old[i] | shifted_up(old, i, v);
            }
        }
        // back[k]: sums from which the cells k.. can still reach the target.
        self.back.clear();
        self.back.resize((m + 1) * n, 0);
        self.back[m * n + rest / 64] = 1 << (rest % 64);
        for k in (0..m).rev() {
            let v = self.open[k].1;
            let (head, done) = self.back.split_at_mut((k + 1) * n);
            let old = &done[..n];
            for i in 0..n {
                head[k * n + i] = old[i] | shifted_down(old, i, v);
            }
        }
        if self.back[0] & 1 == 0 {
            return false;
        }
        for k in 0..m {
            let (i, v) = self.open[k];
            let before = &self.prefix[k * n..(k + 1) * n];
            let after = &self.back[(k + 1) * n..(k + 2) * n];
            let clear = (0..n).any(|j| before[j] & after[j] != 0);
            let shade = (0..n).any(|j| shifted_up(before, j, v) & after[j] != 0);
            let (taken, left) = if flip { (CLEAR, SHADED) } else { (SHADED, CLEAR) };
            match (shade, clear) {
                (true, true) => {}
                (true, false) => self.set(i, taken),
                (false, true) => self.set(i, left),
                (false, false) => return false,
            }
        }
        true
    }

    /// Run line reasoning until nothing changes. False on a contradiction.
    fn propagate(&mut self) -> bool {
        while let Some(line) = self.queue.pop() {
            self.queued[line] = false;
            if !self.line(line) {
                for l in self.queue.drain(..) {
                    self.queued[l] = false;
                }
                return false;
            }
        }
        true
    }

    /// The cell to guess: the dearest open cell of the line with the fewest.
    fn choose(&self) -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        for line in 0..self.h + self.w {
            let (mut count, mut last) = (0, 0);
            for k in 0..self.len(line) {
                let i = self.cell(line, k);
                if self.cells[i] == UNKNOWN {
                    count += 1;
                    last = i;
                }
            }
            if count > 0 && best.is_none_or(|(c, _)| count < c) {
                best = Some((count, last));
            }
        }
        best.map(|(_, i)| i)
    }

    fn undo_to(&mut self, mark: usize) {
        for i in self.trail.drain(mark..) {
            self.cells[i] = UNKNOWN;
        }
    }

    /// Does line reasoning, one line at a time as listed, decide every cell
    /// as `pic` has it? Then no other picture has its sums.
    fn solves_in_order(&mut self, pic: &[bool], order: &[usize]) -> bool {
        self.target = sums(self.w, self.h, |i| pic[i]);
        self.cells.fill(UNKNOWN);
        self.trail.clear();
        for &line in order {
            if !self.line(line) {
                return false;
            }
        }
        self.cells.iter().zip(pic).all(|(&c, &on)| c == if on { SHADED } else { CLEAR })
    }

    /// Is `pic` the only picture with its sums? Depth-first search that tries
    /// the value `pic` does not have first.
    fn prove(&mut self, pic: &[bool], budget: usize) -> Proof {
        self.target = sums(self.w, self.h, |i| pic[i]);
        self.cells.fill(UNKNOWN);
        self.trail.clear();
        for line in 0..self.h + self.w {
            self.push(line);
        }
        let mut ok = self.propagate();
        let open: Vec<usize> = (0..self.cells.len()).filter(|&i| self.cells[i] == UNKNOWN).collect();
        // Guesses still to be retried: (trail length, cell, other value).
        let mut stack: Vec<(usize, usize, u8)> = Vec::new();
        let mut nodes = 0;
        loop {
            if ok {
                match self.choose() {
                    Some(i) => {
                        nodes += 1;
                        if nodes > budget {
                            return Proof::Unknown(open);
                        }
                        let (first, second) = if pic[i] { (CLEAR, SHADED) } else { (SHADED, CLEAR) };
                        stack.push((self.trail.len(), i, second));
                        self.set(i, first);
                        ok = self.propagate();
                        continue;
                    }
                    None => {
                        let found: Vec<bool> = self.cells.iter().map(|&c| c == SHADED).collect();
                        if found != pic {
                            return Proof::Other(found);
                        }
                    }
                }
            }
            let Some((mark, i, v)) = stack.pop() else { return Proof::Unique };
            self.undo_to(mark);
            self.set(i, v);
            ok = self.propagate();
        }
    }
}

struct Board {
    w: usize,
    h: usize,
    sol: Vec<bool>,
    cells: Vec<u8>,
    target: Vec<u32>,
    have: Vec<u32>,
    /// Rows and columns whose sum is off.
    off_rows: usize,
    off_cols: usize,
    /// The drag: cells in state `from` turn to `to`.
    from: u8,
    to: u8,
    cursor: Cursor,
}

enum Move {
    Set(u32, u8),
    All(Vec<u8>),
}

impl Board {
    fn new(w: usize, h: usize, sol: Vec<bool>) -> Board {
        let target = sums(w, h, |i| sol[i]);
        let mut board = Board {
            w,
            h,
            sol,
            cells: vec![UNKNOWN; w * h],
            target,
            have: Vec::new(),
            off_rows: 0,
            off_cols: 0,
            from: UNKNOWN,
            to: UNKNOWN,
            cursor: Cursor::new(w, h).corner(1.0, 1.0),
        };
        board.recount();
        board
    }

    fn recount(&mut self) {
        self.have = sums(self.w, self.h, |i| self.cells[i] == SHADED);
        let off = |r: std::ops::Range<usize>| r.filter(|&l| self.have[l] != self.target[l]).count();
        self.off_rows = off(0..self.h);
        self.off_cols = off(self.h..self.h + self.w);
    }

    /// The cell under a world position; the grid starts at (1, 1).
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        cell_at(x - 1.0, y - 1.0, self.w, self.h)
    }

    /// Left shades a cell, right crosses it out; either clears it again.
    fn click(&self, i: usize, button: Button) -> Act<Move> {
        let mark = match button {
            Button::Left => SHADED,
            Button::Right => CLEAR,
            Button::Middle => return Act::None,
        };
        Act::Move(Move::Set(i as u32, if self.cells[i] == mark { UNKNOWN } else { mark }))
    }

    fn paint(&self, x: f32, y: f32) -> Act<Move> {
        match self.hit(x, y) {
            Some(i) if self.cells[i] == self.from && self.from != self.to => Act::Move(Move::Set(i as u32, self.to)),
            _ => Act::None,
        }
    }

    /// The target of a line, in the colour that says how the line stands.
    fn clue(&self, c: &mut Canvas, t: &Theme, v: &View, line: usize, x: f32, y: f32) {
        let n = self.target[line];
        let size = text_size(n);
        if size * v.scale < 5.0 {
            return;
        }
        let colour = match self.have[line].cmp(&n) {
            std::cmp::Ordering::Less => t.ink,
            std::cmp::Ordering::Equal => t.good,
            std::cmp::Ordering::Greater => t.err,
        };
        c.num(x, y, size, colour, n as u64);
    }
}

/// Text height that fits `n` into one cell.
fn text_size(n: u32) -> f32 {
    let digits = n.checked_ilog10().unwrap_or(0) + 1;
    (1.35 / digits as f32).min(0.6)
}

impl Rules for Board {
    type Move = Move;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0, self.h as f32 + 2.0)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &Move) -> Option<String> {
        let Move::Set(i, v) = *mv else { return None };
        let what = match v {
            SHADED => "shaded",
            CLEAR => "marked clear",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        match *input {
            Input::Down { x, y, button } => {
                // A stroke that starts off the grid paints nothing.
                (self.from, self.to) = (UNKNOWN, UNKNOWN);
                let cell = self.hit(x, y);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag repeats what the first cell got, on cells that were like it.
                if let Act::Move(Move::Set(i, to)) = act {
                    (self.from, self.to) = (self.cells[i as usize], to);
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

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Set(i, v) => {
                let i = i as usize;
                let (x, y) = (i % self.w, i / self.w);
                let old = std::mem::replace(&mut self.cells[i], v);
                if (old == SHADED) != (v == SHADED) {
                    for (line, value, is_row) in [(y, x + 1, true), (self.h + x, y + 1, false)] {
                        let was = self.have[line] != self.target[line];
                        if v == SHADED {
                            self.have[line] += value as u32;
                        } else {
                            self.have[line] -= value as u32;
                        }
                        let is = self.have[line] != self.target[line];
                        let off = if is_row { &mut self.off_rows } else { &mut self.off_cols };
                        *off = *off + is as usize - was as usize;
                    }
                }
                Move::Set(i as u32, old)
            }
            Move::All(new) => {
                let old = std::mem::replace(&mut self.cells, new);
                self.recount();
                Move::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.off_rows == 0 && self.off_cols == 0
    }

    fn solve_move(&self) -> Move {
        Move::All(self.sol.iter().map(|&on| if on { SHADED } else { CLEAR }).collect())
    }

    fn solve_steps(&self) -> Option<Vec<Move>> {
        crate::game::cell_steps(
            &self.cells,
            |i, s| crate::game::mark(self.sol[i], s, SHADED, UNKNOWN),
            |i, v| Move::Set(i as u32, v),
        )
    }

    fn status(&self) -> String {
        format!(
            "Rows {} of {}, columns {} of {} match.",
            self.h - self.off_rows,
            self.h,
            self.w - self.off_cols,
            self.w
        )
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        // The view in grid coordinates.
        let inner = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let (x0, y0, x1, y1, s) = inner.cells(w, h);
        let fill = |i: usize| if self.cells[i] == SHADED { t.ink } else { t.cell };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = fill(y * w + x);
                let start = x;
                x += s;
                while x < x1 && fill(y * w + x) == colour {
                    x += s;
                }
                c.rect(start as f32 + 1.0, y as f32 + 1.0, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        let (right, bottom) = (w as f32 + 1.0, h as f32 + 1.0);
        if s == 1 && v.scale >= 5.0 {
            // Every fifth line is heavier, to help counting positions.
            let style = |i: usize| if i.is_multiple_of(5) { (0.06, t.grid_bold) } else { (0.0, t.grid) };
            for x in x0..=x1 {
                let (width, colour) = style(x);
                let at = x as f32 + 1.0;
                c.line(at, y0 as f32 + 1.0, at, y1 as f32 + 1.0, width, colour);
            }
            for y in y0..=y1 {
                let (width, colour) = style(y);
                let at = y as f32 + 1.0;
                c.line(x0 as f32 + 1.0, at, x1 as f32 + 1.0, at, width, colour);
            }
        }
        if s == 1 && v.scale >= 8.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    if self.cells[y * w + x] == CLEAR {
                        let (cx, cy, r) = (x as f32 + 1.5, y as f32 + 1.5, 0.16);
                        c.line(cx - r, cy - r, cx + r, cy + r, 0.06, t.ink_soft);
                        c.line(cx - r, cy + r, cx + r, cy - r, 0.06, t.ink_soft);
                    }
                }
            }
        }
        // Positions along the top and left, targets along the bottom and right.
        if s == 1 {
            for x in x0..x1 {
                let at = x as f32 + 1.5;
                let value = x as u32 + 1;
                if text_size(value) * v.scale >= 5.0 {
                    c.num(at, 0.55, text_size(value) * 0.8, t.ink_soft, value as u64);
                }
                self.clue(c, t, v, h + x, at, bottom + 0.5);
            }
            for y in y0..y1 {
                let at = y as f32 + 1.5;
                let value = y as u32 + 1;
                if text_size(value) * v.scale >= 5.0 {
                    c.num(0.55, at, text_size(value) * 0.8, t.ink_soft, value as u64);
                }
                self.clue(c, t, v, y, right + 0.5, at);
            }
        }
        let e = 0.035;
        for y in [1.0, bottom] {
            c.line(1.0 - e, y, right + e, y, 0.07, t.grid_bold);
        }
        for x in [1.0, right] {
            c.line(x, 1.0 - e, x, bottom + e, 0.07, t.grid_bold);
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    fn decode(desc: &[u8]) -> (usize, usize, Vec<bool>) {
        let mut r = Reader::new(desc);
        let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
        let bytes = r.take((w * h).div_ceil(8)).unwrap();
        (w, h, (0..w * h).map(|i| bytes[i / 8] >> (i % 8) & 1 != 0).collect())
    }

    /// How many of all pictures have these sums.
    fn count(w: usize, h: usize, target: &[u32]) -> usize {
        (0u32..1 << (w * h)).filter(|&m| sums(w, h, |i| m >> i & 1 != 0) == target).count()
    }

    /// The same count row by row, over the patterns each row's sum allows.
    fn count_by_rows(w: usize, h: usize, target: &[u32]) -> usize {
        fn go(rows: &[Vec<u32>], y: usize, left: &mut [i64]) -> usize {
            if y == rows.len() {
                return left.iter().all(|&l| l == 0) as usize;
            }
            let mut n = 0;
            for &m in &rows[y] {
                let value = y as i64 + 1;
                if left.iter().enumerate().all(|(x, &l)| m >> x & 1 == 0 || l >= value) {
                    left.iter_mut().enumerate().for_each(|(x, l)| *l -= value * (m >> x & 1) as i64);
                    n += go(rows, y + 1, left);
                    left.iter_mut().enumerate().for_each(|(x, l)| *l += value * (m >> x & 1) as i64);
                }
            }
            n
        }
        let rows: Vec<Vec<u32>> = (0..h)
            .map(|y| (0u32..1 << w).filter(|&m| sums(w, 1, |x| m >> x & 1 != 0)[0] == target[y]).collect())
            .collect();
        let mut left: Vec<i64> = target[h..].iter().map(|&t| t.into()).collect();
        go(&rows, 0, &mut left)
    }

    fn click(game: &mut dyn Game, w: usize, i: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 1.5, (i / w) as f32 + 1.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn small_boards_have_exactly_one_solution() {
        for (w, h) in [(3, 3), (4, 4), (5, 3), (3, 5)] {
            for seed in 0..5 {
                let desc = generate("kakurasu", &format!("w={w},h={h}"), &seed.to_string()).unwrap();
                let (_, _, pic) = decode(&desc);
                assert_eq!(count(w, h, &sums(w, h, |i| pic[i])), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn solver_agrees_with_brute_force() {
        let mut rng = Rng::new(3);
        let mut solver = Solver::new(4, 4);
        for _ in 0..40 {
            let pic = picture(4, 4, &mut rng);
            let n = count(4, 4, &sums(4, 4, |i| pic[i]));
            match solver.prove(&pic, 100_000) {
                Proof::Unique => assert_eq!(n, 1),
                Proof::Other(other) => {
                    assert!(n > 1 && other != pic);
                    assert_eq!(sums(4, 4, |i| other[i]), sums(4, 4, |i| pic[i]));
                }
                Proof::Unknown(_) => panic!("budget"),
            }
        }
        // Two pictures with one set of sums; random ones rarely are such.
        let pic: Vec<bool> = [1, 1, 0, 1, 1, 0, 0, 0, 1].map(|b| b == 1).to_vec();
        assert!(count(3, 3, &sums(3, 3, |i| pic[i])) > 1);
        assert!(matches!(Solver::new(3, 3).prove(&pic, 100_000), Proof::Other(_)));
    }

    #[test]
    fn forcing_lines_ends_with_a_proof() {
        let mut rng = Rng::new(1);
        // With no repair left to single cells, only whole lines are changed.
        let mut pic = picture(8, 8, &mut rng);
        let mut solver = Solver::new(8, 8);
        for y in 0..8 {
            pic[y * 8..y * 8 + 8].fill(y % 2 == 0);
        }
        assert!(matches!(solver.prove(&pic, 0), Proof::Unique));
    }

    #[test]
    fn clicking_the_solution_wins() {
        for seed in ["a", "b"] {
            let desc = generate("kakurasu", "w=8,h=6", seed).unwrap();
            let (w, _, pic) = decode(&desc);
            let mut game = load("kakurasu", &desc).unwrap();
            let last = pic.iter().rposition(|&on| on).unwrap();
            for (i, &on) in pic.iter().enumerate() {
                if on {
                    assert!(!game.solved());
                    click(&mut *game, w, i, Button::Left);
                    assert_eq!(game.solved(), i == last);
                } else {
                    click(&mut *game, w, i, Button::Right);
                }
            }
            assert_eq!(game.status(), "Rows 6 of 6, columns 8 of 8 match.");
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("kakurasu", "", "keys").unwrap();
        let (w, _, pic) = decode(&desc);
        let mut game = load("kakurasu", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for (i, &on) in pic.iter().enumerate() {
            press_at(&mut *game, w, &mut at, i, if on { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn another_picture_with_the_same_sums_wins() {
        // In the top left 3×3, weights (1, 1, -1) add to nothing both ways.
        let w = 20;
        let at = |x: usize, y: usize| y * w + x;
        let first = [at(0, 0), at(1, 0), at(0, 1), at(1, 1), at(2, 2)];
        let second = [at(2, 0), at(2, 1), at(0, 2), at(1, 2)];
        let mut pic = vec![false; w * w];
        for i in first {
            pic[i] = true;
        }
        let mut game = load("kakurasu", &encode(w, w, &pic)).unwrap();
        for i in second {
            assert!(!game.solved());
            click(&mut *game, w, i, Button::Left);
        }
        assert!(game.solved());
    }

    #[test]
    fn dragging_paints_and_undoes_as_one() {
        let desc = generate("kakurasu", "w=5,h=5", "drag").unwrap();
        let mut game = load("kakurasu", &desc).unwrap();
        click(&mut *game, 5, 1, Button::Right);
        game.input(&Input::Down { x: 1.5, y: 1.5, button: Button::Left });
        game.input(&Input::Drag { x: 2.5, y: 1.5, button: Button::Left });
        game.input(&Input::Drag { x: 3.5, y: 1.5, button: Button::Left });
        game.input(&Input::Up { x: 3.5, y: 1.5, button: Button::Left });
        // The cross in the middle of the stroke is kept, so two cells shaded.
        assert!(game.undo());
        assert!(game.undo());
        assert!(!game.can_undo());
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in [
            ("", "s1", 0xE0B3_C723u32),
            ("w=4,h=4", "s2", 0x2730_4810),
            ("w=10,h=10", "s3", 0x0CBF_151D),
            ("w=13,h=13", "s4", 0x31DA_A987),
            ("w=56,h=3", "s5", 0xC411_6602),
            ("w=17,h=10", "s6", 0xC639_62F4),
            ("w=20,h=15", "s7", 0x42BF_7717),
            ("w=100,h=70", "s8", 0xCA16_EDEA),
            ("w=400,h=300", "s9", 0x545E_51D4),
        ] {
            let hash = |params: &str| {
                let d = generate("kakurasu", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    /// Counted over all pictures, for the peeled boards (at sizes where the
    /// generator would search instead) and for boards asked for as unique.
    #[test]
    fn a_unique_board_has_one_solution() {
        let mut rng = Rng::new(7);
        for (w, h) in [(3, 3), (4, 4), (5, 3), (3, 5), (5, 5), (9, 3), (3, 9), (6, 5)] {
            for seed in 0..10 {
                let pic = unique_by_peeling(w, h, &mut rng);
                assert_eq!(count_by_rows(w, h, &sums(w, h, |i| pic[i])), 1, "peeled {w}x{h} {seed}");
                let desc = generate("kakurasu", &format!("w={w},h={h},unique=on"), &seed.to_string()).unwrap();
                let pic = decode(&desc).2;
                assert_eq!(count_by_rows(w, h, &sums(w, h, |i| pic[i])), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proved() {
        for (w, h) in [(14, 13), (57, 3), (3, 57), (20, 15), (100, 70), (200, 9)] {
            for seed in 0..3 {
                let desc = generate("kakurasu", &format!("w={w},h={h},unique=on"), &seed.to_string()).unwrap();
                let pic = decode(&desc).2;
                // No guess allowed: line reasoning alone, in any order.
                let proof = Solver::new(w, h).prove(&pic, 0);
                assert!(matches!(proof, Proof::Unique), "{w}x{h} seed {seed}");
                let shaded = pic.iter().filter(|&&on| on).count();
                assert!((w * h / 5..=w * h * 4 / 5).contains(&shaded), "{w}x{h} seed {seed}: {shaded} shaded");
            }
        }
    }

    /// Run with `--release -- --ignored --nocapture shading`.
    #[test]
    #[ignore = "a measurement"]
    fn shading() {
        for (_, params) in Kakurasu.presets().iter().chain(&[("", "w=1000,h=1000,unique=on")]) {
            for params in [params.replace("unique=on", "unique=off"), params.to_string()] {
                let start = std::time::Instant::now();
                let pic = decode(&generate("kakurasu", &params, "m").unwrap()).2;
                let shaded = pic.iter().filter(|&&on| on).count() * 100 / pic.len();
                println!("{params}: {shaded}% shaded, {:.2?}", start.elapsed());
            }
        }
    }
}
