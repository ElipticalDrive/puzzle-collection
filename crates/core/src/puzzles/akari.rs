//! Akari: place lamps so that every white cell is lit, no lamp lights
//! another, and each numbered black cell has exactly that many lamps beside it.
//!
//! Generation: random black cells, then lamps are placed greedily in random
//! order on cells that are still unlit (a cell that is unlit sees no lamp, so
//! the result is always valid), then every black cell is numbered from that
//! layout. Up to [`SOLVE_LIMIT`] cells a deduction solver (numbers that force
//! lamps or forbid them, a cell with one possible light, a lamp that would
//! leave a cell unlightable or break a number) must finish from all the
//! numbers, which proves the answer unique; then numbers are removed in
//! random order while it still finishes. Boards for which even the full set
//! of numbers does not suffice are regenerated a bounded number of times; if
//! none works the last board is kept with all its numbers and any valid
//! arrangement wins (the description's flag says so). Above the limit all
//! numbers are kept and any valid arrangement wins.
//!
//! With `unique` on, every size is proved ([`unique_board`]). Walls are added
//! where the solver is stuck with every number shown, until it finishes; then
//! numbers are hidden that the cells around them do not need, and the board is
//! solved from nothing once more, revealing numbers only where it is stuck and
//! going on from where it stood.

use std::borrow::Cow;

use crate::draw::tint;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct Akari;

const MAX_SIDE: usize = 2000;
/// Largest board (cells) on which uniqueness is proven.
const SOLVE_LIMIT: usize = 2500;
const ATTEMPTS: usize = 40;
/// Total solver work allowed while removing numbers.
const WORK_CAP: u64 = 80_000_000;
/// Solver work after which no further layout is tried for a provable one; only
/// long thin boards get near it.
const ATTEMPT_WORK: u64 = 10_000_000_000;

/// How far apart (in either direction) the walls added, and the numbers
/// revealed, in one go are.
const WALL_GAP: usize = 3;
const NUMBER_GAP: usize = 3;
/// How far from a wall the cells are that are worked out again without its
/// number.
const REACH: usize = 3;
const BLOCK: usize = 16;

static OFF_ON: [&str; 2] = ["off", "on"];

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("black", "Black cells %", 10, 40, 20),
    ParamSpec::choice("unique", "Unique solution", &OFF_ON, 0).added(),
];

/// Cell kinds: 0 white, 1 black without number, 2..=6 black with number kind-2.
const WHITE: u8 = 0;
const PLAIN: u8 = 1;

impl Puzzle for Akari {
    fn id(&self) -> &'static str {
        "akari"
    }
    fn name(&self) -> &'static str {
        "Akari"
    }
    fn blurb(&self) -> &'static str {
        "Place lamps so that every white cell is lit, no lamp lights another, and each number counts the lamps beside it."
    }
    fn help(&self) -> &'static str {
        "Left-click a white cell to place or remove a lamp; right-click to mark or unmark a cell as having no lamp. \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. \
         A lamp lights its row and column up to the next black cell. Lamps may not light each other (they turn red), \
         and a numbered black cell needs exactly that many lamps among its four neighbours. \
         Its number dims when it has them; with too many the cell turns red, and it gets a red frame when the \
         sides still open (unlit, no dot) are too few. A dark cell that nothing can light any more turns pale red. \
         With Unique solution on there is exactly one solution at every size, and it can be deduced; walls are \
         added where the deductions would stall, and only the numbers they need are shown. With it off, boards up \
         to about 2500 cells usually have one solution; where that is not proved, and on all larger boards, any \
         valid arrangement wins (the status line says so)."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("7x7", "w=7,h=7,black=20,unique=on"),
            ("10x10", "w=10,h=10,black=20,unique=on"),
            ("14x14", "w=14,h=14,black=20,unique=on"),
            ("25x25", "w=25,h=25,black=20,unique=on"),
            ("40x30", "w=40,h=30,black=20,unique=on"),
            ("Huge, 200x140", "w=200,h=140,black=20,unique=on"),
            ("Enormous, 1000x700", "w=1000,h=700,black=20,unique=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, pct) = (p.usize("w"), p.usize("h"), p.usize("black"));
        if p.get("unique") == 1 {
            let (kind, lamp) = unique_board(w, h, pct, rng);
            return Ok(encode(w, h, true, &kind, &lamp));
        }
        if w * h > SOLVE_LIMIT {
            let (kind, lamp) = make_board(w, h, pct, rng);
            return Ok(encode(w, h, false, &kind, &lamp));
        }
        let mut work = 0u64;
        let mut last = None;
        for _ in 0..ATTEMPTS {
            let (mut kind, mut lamp) = make_board(w, h, pct, rng);
            let mut solved = false;
            // While the deductions stall, wall off one undecided cell that
            // holds no lamp and repair the layout around it.
            for _ in 0..w * h / 8 {
                let mut s = Solver::new(w, h, &kind);
                solved = s.solve();
                work += s.work;
                if solved {
                    break;
                }
                let stuck: Vec<usize> = (0..w * h).filter(|&i| kind[i] == WHITE && s.st[i] == 0 && !lamp[i]).collect();
                if stuck.is_empty() {
                    break;
                }
                kind[stuck[rng.below(stuck.len())]] = PLAIN;
                complete(w, h, &mut kind, &mut lamp, rng);
            }
            if solved {
                let mut order: Vec<u32> = (0..kind.len() as u32).filter(|&i| kind[i as usize] > PLAIN).collect();
                rng.shuffle(&mut order);
                for &i in &order {
                    if work > WORK_CAP {
                        break;
                    }
                    let old = kind[i as usize];
                    kind[i as usize] = PLAIN;
                    let mut s = Solver::new(w, h, &kind);
                    let ok = s.solve();
                    work += s.work;
                    if !ok {
                        kind[i as usize] = old;
                    }
                }
                return Ok(encode(w, h, true, &kind, &lamp));
            }
            last = Some((kind, lamp));
            if work > ATTEMPT_WORK {
                break;
            }
        }
        let (kind, lamp) = last.expect("at least one attempt");
        Ok(encode(w, h, false, &kind, &lamp))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, unique, kind, lamp) = parse(desc)?;
        let sol: Vec<u8> = lamp.iter().map(|&l| l as u8).collect();
        let mut game = AkariGame::new(w, h, unique, kind, sol);
        game.mark = game.sol.clone();
        game.recount();
        if !game.solved() {
            return Err("puzzle description is corrupt".into());
        }
        game.mark.fill(0);
        game.recount();
        Ok(Session::boxed(game))
    }
}

fn encode(w: usize, h: usize, unique: bool, kind: &[u8], lamp: &[bool]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    out.u8(unique as u8);
    let byte = |i: usize| kind[i] | if lamp[i] { 0x10 } else { 0 };
    let mut i = 0;
    while i < kind.len() {
        let mut j = i + 1;
        while j < kind.len() && byte(j) == byte(i) {
            j += 1;
        }
        out.u8(byte(i));
        out.var((j - i) as u64);
        i = j;
    }
    out.0
}

type Parsed = (usize, usize, bool, Vec<u8>, Vec<bool>);

fn parse(desc: &[u8]) -> Result<Parsed, String> {
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let unique = r.u8()? != 0;
    let mut kind = Vec::with_capacity(w * h);
    let mut lamp = Vec::with_capacity(w * h);
    while kind.len() < w * h {
        let b = r.u8()?;
        let (k, l) = (b & 0x0F, b & 0x10 != 0);
        if k > 6 || b & 0xE0 != 0 || (l && k != WHITE) {
            return Err("puzzle description is corrupt".into());
        }
        let run = r.range(1, w * h - kind.len())?;
        kind.resize(kind.len() + run, k);
        lamp.resize(lamp.len() + run, l);
    }
    Ok((w, h, unique, kind, lamp))
}

/// The white run through cell `i` as `(x0, x1, y0, y1)`: columns `x0..x1` in
/// its row and rows `y0..y1` in its column.
fn extent(w: usize, h: usize, kind: &[u8], i: usize) -> (usize, usize, usize, usize) {
    let (x, y) = (i % w, i / w);
    let (mut x0, mut x1, mut y0, mut y1) = (x, x + 1, y, y + 1);
    while x0 > 0 && kind[y * w + x0 - 1] == WHITE {
        x0 -= 1;
    }
    while x1 < w && kind[y * w + x1] == WHITE {
        x1 += 1;
    }
    while y0 > 0 && kind[(y0 - 1) * w + x] == WHITE {
        y0 -= 1;
    }
    while y1 < h && kind[y1 * w + x] == WHITE {
        y1 += 1;
    }
    (x0, x1, y0, y1)
}

fn neighbours(w: usize, h: usize, i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)]
        .into_iter()
        .flatten()
}

/// Random black cells, a valid lamp layout, every black cell numbered.
fn make_board(w: usize, h: usize, pct: usize, rng: &mut Rng) -> (Vec<u8>, Vec<bool>) {
    let n = w * h;
    let mut kind: Vec<u8> = (0..n).map(|_| if rng.below(100) < pct { PLAIN } else { WHITE }).collect();
    if !kind.contains(&WHITE) {
        kind[0] = WHITE;
    }
    let mut lamp = vec![false; n];
    complete(w, h, &mut kind, &mut lamp, rng);
    (kind, lamp)
}

/// Keep the lamps already placed, add lamps (in random order) on cells that
/// are still unlit, then number every black cell from the layout. A cell
/// that is unlit sees no lamp, so the layout stays valid.
fn complete(w: usize, h: usize, kind: &mut [u8], lamp: &mut [bool], rng: &mut Rng) {
    let n = w * h;
    let mut lit = vec![false; n];
    let light = |i: usize, lit: &mut Vec<bool>, kind: &[u8]| {
        let (x0, x1, y0, y1) = extent(w, h, kind, i);
        let (x, y) = (i % w, i / w);
        for xx in x0..x1 {
            lit[y * w + xx] = true;
        }
        for yy in y0..y1 {
            lit[yy * w + x] = true;
        }
    };
    for i in (0..n).filter(|&i| lamp[i]) {
        light(i, &mut lit, kind);
    }
    let mut order: Vec<u32> = (0..n as u32).filter(|&i| kind[i as usize] == WHITE && !lit[i as usize]).collect();
    rng.shuffle(&mut order);
    for &i in &order {
        let i = i as usize;
        if !lit[i] {
            lamp[i] = true;
            light(i, &mut lit, kind);
        }
    }
    for (i, k) in kind.iter_mut().enumerate() {
        if *k != WHITE {
            *k = 2 + neighbours(w, h, i).filter(|&j| lamp[j]).count() as u8;
        }
    }
}

// ---------------------------------------------------------------- solver

fn cross(w: usize, e: [u16; 4], p: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (p % w, p / w);
    (e[0] as usize..e[1] as usize)
        .map(move |xx| y * w + xx)
        .chain((e[2] as usize..e[3] as usize).filter(move |&yy| yy != y).map(move |yy| yy * w + x))
}

/// Deduction solver. Cell states: 0 unknown, 1 lamp, 2 no lamp.
struct Solver<'a> {
    w: usize,
    h: usize,
    /// Owned once a number is revealed during the deductions.
    kind: Cow<'a, [u8]>,
    st: Vec<u8>,
    /// Non-empty cells that could light each white cell (itself included).
    cnt: Vec<u16>,
    lit: Vec<bool>,
    ext: Vec<[u16; 4]>,
    stamp: Vec<u32>,
    cur: u32,
    unknown: usize,
    changed: bool,
    work: u64,
    /// Every cell decided, in order; the first `seen` have been followed up.
    log: Vec<u32>,
    seen: usize,
    /// Cells whose probe may have a new outcome, each once (`queued`).
    todo: Vec<u32>,
    queued: Vec<bool>,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, kind: &'a [u8]) -> Self {
        let n = w * h;
        let mut ext = vec![[0u16; 4]; n];
        let mut cnt = vec![0u16; n];
        let mut unknown = 0;
        for i in 0..n {
            if kind[i] == WHITE {
                let (a, b, c, d) = extent(w, h, kind, i);
                ext[i] = [a as u16, b as u16, c as u16, d as u16];
                cnt[i] = (b - a + d - c - 1) as u16;
                unknown += 1;
            }
        }
        Solver {
            w,
            h,
            kind: Cow::Borrowed(kind),
            st: vec![0; n],
            cnt,
            lit: vec![false; n],
            ext,
            stamp: vec![0; n],
            cur: 0,
            unknown,
            changed: false,
            work: 0,
            log: Vec::new(),
            seen: 0,
            todo: Vec::new(),
            queued: Vec::new(),
        }
    }

    fn set_empty(&mut self, p: usize) -> bool {
        match self.st[p] {
            1 => return false,
            2 => return true,
            _ => {}
        }
        self.st[p] = 2;
        self.unknown -= 1;
        self.changed = true;
        self.log.push(p as u32);
        for q in cross(self.w, self.ext[p], p) {
            self.cnt[q] -= 1;
        }
        self.work += 8;
        true
    }

    fn set_lamp(&mut self, p: usize) -> bool {
        match self.st[p] {
            2 => return false,
            1 => return true,
            _ => {}
        }
        self.st[p] = 1;
        self.unknown -= 1;
        self.changed = true;
        self.log.push(p as u32);
        for q in cross(self.w, self.ext[p], p) {
            self.lit[q] = true;
            if q != p && (self.st[q] == 1 || !self.set_empty(q)) {
                return false;
            }
        }
        self.lit[p] = true;
        true
    }

    /// Lamps and unknown cells beside black cell `b`.
    fn around(&self, b: usize) -> (usize, usize) {
        let (mut l, mut u) = (0, 0);
        for j in neighbours(self.w, self.h, b) {
            if self.kind[j] == WHITE {
                match self.st[j] {
                    1 => l += 1,
                    0 => u += 1,
                    _ => {}
                }
            }
        }
        (l, u)
    }

    fn cheap_round(&mut self) -> bool {
        let n = self.w * self.h;
        self.work += n as u64;
        for q in 0..n {
            if self.kind[q] == WHITE && !self.lit[q] {
                match self.cnt[q] {
                    0 => return false,
                    1 => {
                        let s = cross(self.w, self.ext[q], q).find(|&s| self.st[s] != 2).expect("one candidate");
                        if !self.set_lamp(s) {
                            return false;
                        }
                    }
                    _ => {}
                }
            }
        }
        for b in 0..n {
            if self.kind[b] < 2 {
                continue;
            }
            let need = (self.kind[b] - 2) as usize;
            let (l, u) = self.around(b);
            if l > need || l + u < need {
                return false;
            }
            if u > 0 && (l == need || l + u == need) {
                let lamps = l != need;
                for j in neighbours(self.w, self.h, b) {
                    if self.kind[j] == WHITE && self.st[j] == 0 {
                        let ok = if lamps { self.set_lamp(j) } else { self.set_empty(j) };
                        if !ok {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Would a lamp at unknown cell `p` lead to an immediate contradiction?
    fn probe_fails(&mut self, p: usize) -> bool {
        let w = self.w;
        let e: Vec<usize> = cross(w, self.ext[p], p).filter(|&q| q != p && self.st[q] == 0).collect();
        self.st[p] = 1;
        for &c in &e {
            self.st[c] = 2;
            for q in cross(w, self.ext[c], c) {
                self.cnt[q] -= 1;
            }
        }
        self.work += 4 * e.len() as u64 * (e.len() as u64 + 2);
        self.cur += 1;
        for q in cross(w, self.ext[p], p) {
            self.stamp[q] = self.cur;
        }
        self.stamp[p] = self.cur;
        let mut fail = false;
        'outer: for &c in &e {
            for q in cross(w, self.ext[c], c) {
                if !self.lit[q] && self.stamp[q] != self.cur && self.cnt[q] == 0 {
                    fail = true;
                    break 'outer;
                }
            }
        }
        if !fail {
            'nums: for &c in e.iter().chain(std::iter::once(&p)) {
                for b in neighbours(w, self.h, c) {
                    if self.kind[b] >= 2 {
                        let need = (self.kind[b] - 2) as usize;
                        let (l, u) = self.around(b);
                        if l > need || l + u < need {
                            fail = true;
                            break 'nums;
                        }
                    }
                }
            }
        }
        for &c in &e {
            self.st[c] = 0;
            for q in cross(w, self.ext[c], c) {
                self.cnt[q] += 1;
            }
        }
        self.st[p] = 0;
        fail
    }

    /// Run the deductions; true when every white cell ends up decided.
    fn solve(&mut self) -> bool {
        let n = self.w * self.h;
        loop {
            loop {
                self.changed = false;
                if !self.cheap_round() {
                    return false;
                }
                if !self.changed {
                    break;
                }
            }
            if self.unknown == 0 {
                return true;
            }
            if self.work > WORK_CAP * 2 {
                return false;
            }
            let mut any = false;
            for p in 0..n {
                if self.kind[p] == WHITE && self.st[p] == 0 && self.probe_fails(p) {
                    if !self.set_empty(p) {
                        return false;
                    }
                    any = true;
                }
            }
            if !any {
                return false;
            }
        }
    }
}

// The same deductions, following only what changed. Each returns false on a
// contradiction, which a board with a solution never gives.
impl Solver<'_> {
    /// A cell that only one cell can still light gets its lamp.
    fn check_cell(&mut self, q: usize) -> bool {
        if self.kind[q] != WHITE || self.lit[q] {
            return true;
        }
        match self.cnt[q] {
            0 => false,
            1 => {
                let s = cross(self.w, self.ext[q], q).find(|&s| self.st[s] != 2).expect("one candidate");
                self.set_lamp(s)
            }
            _ => true,
        }
    }

    /// A number that is met, or needs every side left, decides its sides.
    fn check_wall(&mut self, b: usize) -> bool {
        if self.kind[b] < 2 {
            return true;
        }
        let need = (self.kind[b] - 2) as usize;
        let (l, u) = self.around(b);
        if l > need || l + u < need {
            return false;
        }
        if u > 0 && (l == need || l + u == need) {
            let lamps = l != need;
            for j in neighbours(self.w, self.h, b) {
                if self.kind[j] == WHITE && self.st[j] == 0 {
                    let ok = if lamps { self.set_lamp(j) } else { self.set_empty(j) };
                    if !ok {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Probe again every unknown cell that sees `c`.
    fn look_again(&mut self, c: usize) {
        for p in cross(self.w, self.ext[c], c) {
            if self.st[p] == 0 && !self.queued[p] {
                self.queued[p] = true;
                self.todo.push(p as u32);
            }
        }
    }

    /// Probes read the numbers beside the cells a lamp would empty.
    fn look_around_wall(&mut self, b: usize) {
        if self.kind[b] < 2 {
            return;
        }
        for j in neighbours(self.w, self.h, b) {
            if self.kind[j] == WHITE {
                self.look_again(j);
            }
        }
    }

    /// Follow up every cell decided since the last call.
    fn drain(&mut self) -> bool {
        while self.seen < self.log.len() {
            let p = self.log[self.seen] as usize;
            self.seen += 1;
            for b in neighbours(self.w, self.h, p) {
                if !self.check_wall(b) {
                    return false;
                }
                self.look_around_wall(b);
            }
            if self.st[p] != 2 {
                continue;
            }
            for q in cross(self.w, self.ext[p], p) {
                if !self.check_cell(q) {
                    return false;
                }
                // A lamp can take away at most two of the cells that could
                // light a cell it does not see.
                if self.lit[q] || self.cnt[q] > 2 {
                    continue;
                }
                for c in cross(self.w, self.ext[q], q) {
                    if self.st[c] != 2 {
                        self.look_again(c);
                    }
                }
            }
        }
        true
    }

    /// Deduce as far as possible.
    fn push_on(&mut self) -> bool {
        loop {
            if !self.drain() {
                return false;
            }
            let Some(p) = self.todo.pop() else { return true };
            let p = p as usize;
            self.queued[p] = false;
            if self.st[p] == 0 && self.probe_fails(p) && !self.set_empty(p) {
                return false;
            }
        }
    }

    /// Start on a fresh board.
    fn begin(&mut self) {
        let n = self.w * self.h;
        self.queued = vec![false; n];
        for i in (0..n).rev() {
            if self.kind[i] == WHITE {
                self.queued[i] = true;
                self.todo.push(i as u32);
            }
        }
        let ok = (0..n).all(|i| self.check_cell(i) && self.check_wall(i)) && self.push_on();
        debug_assert!(ok, "a board with a solution contradicted itself");
    }

    fn open(&self) -> Vec<u32> {
        (0..self.st.len() as u32).filter(|&i| self.kind[i as usize] == WHITE && self.st[i as usize] == 0).collect()
    }
}

// Taking numbers back, a few cells at a time.
impl Solver<'_> {
    /// With every cell decided: hide the number of wall `b`, forget the cells
    /// `near` it and see whether the rest still settles them. If not, both are
    /// put back.
    fn try_hiding(&mut self, b: usize, near: &[usize]) {
        let number = self.kind[b];
        let was: Vec<u8> = near.iter().map(|&c| self.st[c]).collect();
        self.kind.to_mut()[b] = PLAIN;
        let after = self.again(near, &was);
        if after == 0 {
            return;
        }
        // Earlier numbers were hidden as if the rest were known, so a cell
        // here may be open with this one too.
        self.kind.to_mut()[b] = number;
        if after <= self.again(near, &was) {
            self.kind.to_mut()[b] = PLAIN;
        }
    }

    /// Forget the cells `near` and deduce them again; how many stay unknown.
    /// They are put back afterwards.
    fn again(&mut self, near: &[usize], was: &[u8]) -> usize {
        for &c in near {
            if self.st[c] == 2 {
                for q in cross(self.w, self.ext[c], c) {
                    self.cnt[q] += 1;
                }
            }
            self.st[c] = 0;
            self.unknown += 1;
        }
        let mut ok = true;
        for (&c, &v) in near.iter().zip(was) {
            if v == 1 {
                for q in cross(self.w, self.ext[c], c) {
                    self.lit[q] = cross(self.w, self.ext[q], q).any(|l| self.st[l] == 1);
                }
            }
        }
        for &c in near {
            self.queued[c] = true;
            self.todo.push(c as u32);
        }
        // Only a cell that a forgotten lamp lit can want for something new.
        for (&c, &v) in near.iter().zip(was) {
            if v == 1 {
                for q in cross(self.w, self.ext[c], c) {
                    ok &= self.check_cell(q);
                }
            }
        }
        for &c in near {
            for n in neighbours(self.w, self.h, c) {
                ok &= self.check_wall(n);
            }
        }
        ok &= self.push_on();
        debug_assert!(ok);
        let left = self.unknown;
        for v in [2, 1] {
            for (&c, _) in near.iter().zip(was).filter(|&(_, &was)| was == v) {
                let ok = if v == 2 { self.set_empty(c) } else { self.set_lamp(c) };
                debug_assert!(ok);
            }
        }
        self.log.clear();
        self.seen = 0;
        left
    }

    /// Hide, in random order, every number that the cells around it, with all
    /// further away taken as known, do not need. That can go in a circle, so
    /// the result still has to be solved from nothing.
    fn thin(&mut self, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        self.log.clear();
        self.seen = 0;
        let mut walls: Vec<u32> = (0..(w * h) as u32).filter(|&i| self.kind[i as usize] > PLAIN).collect();
        rng.shuffle(&mut walls);
        // Block by block, which is kinder to the memory cache.
        walls.sort_by_key(|&i| (i as usize / w / BLOCK, i as usize % w / BLOCK));
        let mut near = Vec::new();
        for b in walls {
            let b = b as usize;
            let (x, y) = (b % w, b / w);
            near.clear();
            for yy in y.saturating_sub(REACH)..(y + REACH + 1).min(h) {
                let row = yy * w + x.saturating_sub(REACH)..yy * w + (x + REACH + 1).min(w);
                near.extend(row.filter(|&i| self.kind[i] == WHITE));
            }
            self.try_hiding(b, &near);
        }
    }
}

/// `cells` in random order, without those within `gap` of one already kept.
fn spread(w: usize, h: usize, mut cells: Vec<u32>, gap: usize, rng: &mut Rng) -> Vec<usize> {
    rng.shuffle(&mut cells);
    let mut taken = vec![false; w * h];
    let mut out = Vec::new();
    for i in cells.into_iter().map(|i| i as usize) {
        if taken[i] {
            continue;
        }
        out.push(i);
        let (x, y) = (i % w, i / w);
        for yy in y.saturating_sub(gap)..(y + gap + 1).min(h) {
            taken[yy * w + x.saturating_sub(gap)..yy * w + (x + gap + 1).min(w)].fill(true);
        }
    }
    out
}

/// A board with exactly one solution, and the solution.
fn unique_board(w: usize, h: usize, pct: usize, rng: &mut Rng) -> (Vec<u8>, Vec<bool>) {
    let (mut kind, mut lamp) = make_board(w, h, pct, rng);
    // With every number shown, wall off cells without a lamp where the
    // deductions stall. Each round adds a wall, so this ends.
    let numbers = loop {
        let mut s = Solver::new(w, h, &kind);
        s.begin();
        if s.unknown == 0 {
            s.thin(rng);
            break s.kind.into_owned();
        }
        let mut open = s.open();
        open.retain(|&i| !lamp[i as usize]);
        assert!(!open.is_empty(), "only lamps left undecided");
        for i in spread(w, h, open, WALL_GAP, rng) {
            kind[i] = PLAIN;
        }
        complete(w, h, &mut kind, &mut lamp, rng);
    };
    (reveal(w, h, &kind, numbers, rng), lamp)
}

/// Starting from the numbers `shown`, reveal those of `full` only beside cells
/// the deductions leave undecided; the result is solved by them.
fn reveal(w: usize, h: usize, full: &[u8], shown: Vec<u8>, rng: &mut Rng) -> Vec<u8> {
    let mut s = Solver::new(w, h, &shown);
    s.begin();
    // What was deduced stays true with more numbers, so the deductions go on.
    let mut open = s.open();
    while !open.is_empty() {
        let mut beside: Vec<u32> = open
            .iter()
            .flat_map(|&i| neighbours(w, h, i as usize))
            .filter(|&b| s.kind[b] == PLAIN && full[b] > PLAIN)
            .map(|b| b as u32)
            .collect();
        beside.sort_unstable();
        beside.dedup();
        assert!(!beside.is_empty(), "every number is shown and cells are left");
        for b in spread(w, h, beside, NUMBER_GAP, rng) {
            s.kind.to_mut()[b] = full[b];
            s.look_around_wall(b);
            let ok = s.check_wall(b) && s.drain();
            debug_assert!(ok);
        }
        let ok = s.push_on();
        debug_assert!(ok);
        open.retain(|&i| s.st[i as usize] == 0);
    }
    s.kind.into_owned()
}

// ------------------------------------------------------------------ game

struct AkariGame {
    w: usize,
    h: usize,
    kind: Vec<u8>,
    /// The generator's layout, 1 for a lamp.
    sol: Vec<u8>,
    /// Player marks: 0 none, 1 lamp, 2 "no lamp" dot.
    mark: Vec<u8>,
    /// Lamps lighting each white cell (a lamp lights itself).
    lit: Vec<u16>,
    /// Lamps beside each black cell.
    have: Vec<u8>,
    unlit: usize,
    /// Lamps lit by another lamp.
    bad: usize,
    /// Numbers not met.
    open: usize,
    unique: bool,
    cursor: Cursor,
}

/// How a numbered wall stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Clue {
    /// Fewer lamps than its number, and room for the rest.
    Open,
    Done,
    /// More lamps than its number.
    Over,
    /// The lamps and the free sides together are fewer than its number.
    Short,
}

enum AkariMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl AkariGame {
    /// A board with nothing on it.
    fn new(w: usize, h: usize, unique: bool, kind: Vec<u8>, sol: Vec<u8>) -> Self {
        let n = w * h;
        let mut game = AkariGame {
            w,
            h,
            kind,
            sol,
            mark: vec![0; n],
            lit: vec![0; n],
            have: vec![0; n],
            unlit: 0,
            bad: 0,
            open: 0,
            unique,
            cursor: Cursor::new(w, h),
        };
        game.recount();
        game
    }

    /// Whether a lamp can still go here without seeing another: a white cell
    /// with no dot and no light on it.
    fn free(&self, i: usize) -> bool {
        self.kind[i] == WHITE && self.mark[i] == 0 && self.lit[i] == 0
    }

    /// The state of the numbered wall `i`. Its sides never see each other, so
    /// all the free ones can take a lamp at once.
    fn clue(&self, i: usize) -> Clue {
        let need = self.kind[i] - 2;
        match self.have[i].cmp(&need) {
            std::cmp::Ordering::Equal => Clue::Done,
            std::cmp::Ordering::Greater => Clue::Over,
            std::cmp::Ordering::Less => {
                let free = neighbours(self.w, self.h, i).filter(|&j| self.free(j)).count();
                if self.have[i] as usize + free < need as usize { Clue::Short } else { Clue::Open }
            }
        }
    }

    /// A dark cell no lamp can light any more: it is dotted, and so is or is
    /// lit every cell that sees it. Walks its row and column, only for dotted
    /// dark cells.
    fn dead(&self, i: usize) -> bool {
        if self.kind[i] != WHITE || self.lit[i] > 0 || self.mark[i] != 2 {
            return false;
        }
        let w = self.w;
        let (x0, x1, y0, y1) = extent(w, self.h, &self.kind, i);
        let (x, y) = (i % w, i / w);
        !(x0..x1).map(|xx| y * w + xx).chain((y0..y1).map(|yy| yy * w + x)).any(|q| self.free(q))
    }

    fn click(&self, i: usize, button: Button) -> Act<AkariMove> {
        if self.kind[i] != WHITE {
            return Act::None;
        }
        let target = match button {
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => return Act::None,
        };
        let new = if self.mark[i] == target { 0 } else { target };
        Act::Move(AkariMove::Set(i as u32, new))
    }

    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        self.lit.iter_mut().for_each(|v| *v = 0);
        for y in 0..h {
            let mut x = 0;
            while x < w {
                if self.kind[y * w + x] != WHITE {
                    x += 1;
                    continue;
                }
                let s = x;
                let mut c = 0u16;
                while x < w && self.kind[y * w + x] == WHITE {
                    c += (self.mark[y * w + x] == 1) as u16;
                    x += 1;
                }
                for xx in s..x {
                    self.lit[y * w + xx] += c;
                }
            }
        }
        for x in 0..w {
            let mut y = 0;
            while y < h {
                if self.kind[y * w + x] != WHITE {
                    y += 1;
                    continue;
                }
                let s = y;
                let mut c = 0u16;
                while y < h && self.kind[y * w + x] == WHITE {
                    c += (self.mark[y * w + x] == 1) as u16;
                    y += 1;
                }
                for yy in s..y {
                    self.lit[yy * w + x] += c;
                }
            }
        }
        for i in 0..w * h {
            // A lamp was counted by both its row and its column.
            self.lit[i] -= (self.mark[i] == 1) as u16;
        }
        self.unlit = 0;
        self.bad = 0;
        self.open = 0;
        for i in 0..w * h {
            if self.kind[i] == WHITE {
                self.unlit += (self.lit[i] == 0) as usize;
                self.bad += (self.mark[i] == 1 && self.lit[i] >= 2) as usize;
            } else {
                self.have[i] = neighbours(w, h, i).filter(|&j| self.mark[j] == 1).count() as u8;
                self.open += (self.kind[i] >= 2 && self.have[i] != self.kind[i] - 2) as usize;
            }
        }
    }

    fn touch_numbers(&mut self, i: usize, add: bool) {
        for j in neighbours(self.w, self.h, i) {
            if self.kind[j] >= 2 {
                let need = self.kind[j] - 2;
                self.open -= (self.have[j] != need) as usize;
                if add {
                    self.have[j] += 1;
                } else {
                    self.have[j] -= 1;
                }
                self.open += (self.have[j] != need) as usize;
            }
        }
    }

    fn add_lamp(&mut self, i: usize) {
        let w = self.w;
        let (x0, x1, y0, y1) = extent(w, self.h, &self.kind, i);
        let (x, y) = (i % w, i / w);
        let cells = (x0..x1).map(|xx| y * w + xx).chain((y0..y1).map(|yy| yy * w + x)).filter(|&q| q != i);
        for q in cells {
            self.lit[q] += 1;
            match self.lit[q] {
                1 => self.unlit -= 1,
                2 if self.mark[q] == 1 => self.bad += 1,
                _ => {}
            }
        }
        self.lit[i] += 1;
        if self.lit[i] == 1 {
            self.unlit -= 1;
        }
        self.mark[i] = 1;
        if self.lit[i] >= 2 {
            self.bad += 1;
        }
        self.touch_numbers(i, true);
    }

    fn remove_lamp(&mut self, i: usize) {
        let w = self.w;
        let (x0, x1, y0, y1) = extent(w, self.h, &self.kind, i);
        let (x, y) = (i % w, i / w);
        if self.lit[i] >= 2 {
            self.bad -= 1;
        }
        self.mark[i] = 0;
        self.lit[i] -= 1;
        if self.lit[i] == 0 {
            self.unlit += 1;
        }
        let cells = (x0..x1).map(|xx| y * w + xx).chain((y0..y1).map(|yy| yy * w + x)).filter(|&q| q != i);
        for q in cells {
            self.lit[q] -= 1;
            match self.lit[q] {
                0 => self.unlit += 1,
                1 if self.mark[q] == 1 => self.bad -= 1,
                _ => {}
            }
        }
        self.touch_numbers(i, false);
    }
}

impl Rules for AkariGame {
    type Move = AkariMove;

    /// The lamps that see it.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let i = y * w + x;
        if x >= w || y >= h || !(self.mark[i] == 1 && self.lit[i] >= 2) {
            return Vec::new();
        }
        let (x0, x1, y0, y1) = extent(w, h, &self.kind, i);
        let cells = (x0..x1).map(|k| y * w + k).chain((y0..y1).map(|k| k * w + x)).filter(|&j| self.mark[j] == 1);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &AkariMove) -> Option<String> {
        let AkariMove::Set(i, v) = *mv else { return None };
        let what = match v {
            1 => "lamp",
            2 => "dot",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<AkariMove> {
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

    fn apply(&mut self, mv: AkariMove) -> AkariMove {
        match mv {
            AkariMove::Set(i, new) => {
                let i = i as usize;
                let old = self.mark[i];
                if old == 1 {
                    self.remove_lamp(i);
                }
                self.mark[i] = new;
                if new == 1 {
                    self.add_lamp(i);
                }
                AkariMove::Set(i as u32, old)
            }
            AkariMove::All(new) => {
                let old = std::mem::replace(&mut self.mark, new);
                self.recount();
                AkariMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.unlit == 0 && self.bad == 0 && self.open == 0
    }

    fn solve_move(&self) -> AkariMove {
        AkariMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<AkariMove>> {
        crate::game::cell_steps(
            &self.mark,
            |i, s| crate::game::mark(self.sol[i] == 1, s, 1, 0),
            |i, v| AkariMove::Set(i as u32, v),
        )
    }

    fn status(&self) -> String {
        if self.solved() {
            return "Solved: every cell is lit.".into();
        }
        let mut s = format!(
            "{} cell{} unlit, {} number{} open",
            self.unlit,
            if self.unlit == 1 { "" } else { "s" },
            self.open,
            if self.open == 1 { "" } else { "s" }
        );
        if self.bad > 0 {
            s.push_str(&format!(", {} lamp{} in conflict", self.bad, if self.bad == 1 { "" } else { "s" }));
        }
        s.push('.');
        if !self.unique {
            s.push_str(" Any valid arrangement wins.");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let warm = tint(PALETTE[3], t.cell, 40, 100);
        // Wrong numbers and hopeless cells are only looked for where each
        // cell is drawn.
        let numbers = s == 1 && v.scale >= 9.0;
        let fill = |i: usize| {
            if self.kind[i] != WHITE {
                if numbers && self.kind[i] >= 2 && self.clue(i) == Clue::Over { t.err } else { t.ink }
            } else if self.lit[i] > 0 {
                warm
            } else if numbers && self.dead(i) {
                t.err_bg
            } else {
                t.cell
            }
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let col = fill(y * w + x);
                let start = x;
                x += s;
                while x < x1 && fill(y * w + x) == col {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, col);
            }
        }
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    match self.kind[i] {
                        WHITE => match self.mark[i] {
                            1 => {
                                let bad = self.lit[i] >= 2;
                                c.disc(cx, cy, 0.34, if bad { t.err } else { PALETTE[3] });
                                if v.scale >= 8.0 {
                                    c.ring(cx, cy, 0.34, 0.05, if bad { t.err } else { t.ink });
                                }
                                if bad && v.scale >= 12.0 {
                                    // Crossed, so that colour is not all that tells.
                                    for side in [-0.15, 0.15] {
                                        c.line(cx - 0.15, cy - side, cx + 0.15, cy + side, 0.08, t.cell);
                                    }
                                }
                            }
                            2 => c.disc(cx, cy, 0.09, if numbers && self.dead(i) { t.err } else { t.ink_soft }),
                            _ => {}
                        },
                        PLAIN => {}
                        k if numbers => {
                            let state = self.clue(i);
                            if state == Clue::Short {
                                // A frame inside the wall, at least 2 px thick.
                                let d = (2.0 / v.scale).max(0.11);
                                let (l, u, side) = (x as f32 + 0.04, y as f32 + 0.04, 0.92);
                                c.rect(l, u, side, d, t.err);
                                c.rect(l, u + side - d, side, d, t.err);
                                c.rect(l, u, d, side, t.err);
                                c.rect(l + side - d, u, d, side, t.err);
                            }
                            let col = if state == Clue::Done { t.ink_soft } else { t.cell };
                            c.num(cx, cy, 0.7, col, (k - 2) as u64);
                        }
                        _ => {}
                    }
                }
            }
        }
        c.frame(t, w, h);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    fn make(w: usize, h: usize, pct: usize, seed: u64) -> (Vec<u8>, Parsed) {
        let p = Params::parse(&SPEC, &format!("w={w},h={h},black={pct}")).unwrap();
        let desc = Akari.generate(&p, &mut Rng::new(seed)).unwrap();
        let parsed = parse(&desc).unwrap();
        (desc, parsed)
    }

    /// An independent check of the three rules for a lamp layout.
    fn valid(w: usize, h: usize, kind: &[u8], lamp: &[bool]) -> bool {
        let at = |x: usize, y: usize| y * w + x;
        let mut hits = vec![0u32; w * h];
        for y in 0..h {
            for x in 0..w {
                if !lamp[at(x, y)] {
                    continue;
                }
                for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                    let (mut cx, mut cy) = (x as i32, y as i32);
                    loop {
                        if !(0..w as i32).contains(&cx) || !(0..h as i32).contains(&cy) {
                            break;
                        }
                        let i = at(cx as usize, cy as usize);
                        if kind[i] != WHITE {
                            break;
                        }
                        if (cx, cy) != (x as i32, y as i32) && lamp[i] {
                            return false;
                        }
                        hits[i] += 1;
                        cx += dx;
                        cy += dy;
                    }
                }
            }
        }
        for i in 0..w * h {
            if kind[i] == WHITE && !lamp[i] && hits[i] == 0 {
                return false;
            }
            if kind[i] >= 2 {
                let n = neighbours(w, h, i).filter(|&j| lamp[j]).count();
                if n != (kind[i] - 2) as usize {
                    return false;
                }
            }
        }
        true
    }

    fn brute(w: usize, h: usize, kind: &[u8]) -> usize {
        let whites: Vec<usize> = (0..w * h).filter(|&i| kind[i] == WHITE).collect();
        let mut count = 0;
        for mask in 0u32..1 << whites.len() {
            let mut lamp = vec![false; w * h];
            for (b, &i) in whites.iter().enumerate() {
                lamp[i] = mask >> b & 1 == 1;
            }
            count += valid(w, h, kind, &lamp) as usize;
        }
        count
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (w, h, pct) in [(7, 7, 20), (10, 10, 30), (14, 9, 40), (25, 25, 10), (60, 60, 20)] {
            for seed in 0..4 {
                let (_, (w, h, _, kind, lamp)) = make(w, h, pct, seed);
                assert!(valid(w, h, &kind, &lamp), "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn solver_agrees_with_brute_force() {
        let mut proven = 0;
        for seed in 0..120u64 {
            let mut rng = Rng::new(seed);
            let (w, h) = (4 + (seed % 2) as usize, 4);
            let (mut kind, _) = make_board(w, h, 25 + (seed % 3) as usize * 5, &mut rng);
            // Thin out the numbers at random so that both outcomes occur.
            for k in kind.iter_mut() {
                if *k > PLAIN && rng.below(3) == 0 {
                    *k = PLAIN;
                }
            }
            if kind.iter().filter(|&&k| k == WHITE).count() > 16 {
                continue;
            }
            let count = brute(w, h, &kind);
            assert!(count >= 1);
            let mut s = Solver::new(w, h, &kind);
            if s.solve() {
                proven += 1;
                assert_eq!(count, 1, "solver finished but board has {count} solutions: {kind:?}");
            }
        }
        assert!(proven > 10, "only {proven} boards were deduced");
    }

    #[test]
    fn flagged_unique_boards_have_one_solution() {
        let mut unique = 0;
        for seed in 0..60 {
            let (_, (w, h, flag, kind, lamp)) = make(5, 4, 30, seed);
            if kind.iter().filter(|&&k| k == WHITE).count() > 18 {
                continue;
            }
            let count = brute(w, h, &kind);
            assert!(count >= 1 && valid(w, h, &kind, &lamp));
            if flag {
                unique += 1;
                assert_eq!(count, 1);
            }
        }
        assert!(unique > 5);
    }

    #[test]
    fn unique_flag_is_common_and_numbers_are_thinned() {
        let mut flagged = 0;
        for seed in 0..10 {
            let (_, (_, _, flag, kind, _)) = make(14, 14, 20, seed);
            flagged += flag as usize;
            if flag {
                let numbered = kind.iter().filter(|&&k| k > PLAIN).count();
                let blacks = kind.iter().filter(|&&k| k != WHITE).count();
                assert!(numbered < blacks, "no number was removed");
            }
        }
        assert!(flagged >= 9, "only {flagged} of 10 14x14 boards proven unique");
    }

    fn click(game: &mut Box<dyn Game>, x: usize, y: usize, button: Button) {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        game.input(&Input::Down { x: fx, y: fy, button });
        game.input(&Input::Up { x: fx, y: fy, button });
    }

    #[test]
    fn clicking_the_solution_wins() {
        let (desc, (w, _, _, _, lamp)) = make(10, 10, 20, 5);
        let mut game = crate::load("akari", &desc).unwrap();
        assert!(!game.solved());
        let lamps: Vec<usize> = (0..lamp.len()).filter(|&i| lamp[i]).collect();
        for (n, &i) in lamps.iter().enumerate() {
            assert!(!game.solved());
            click(&mut game, i % w, i / w, Button::Left);
            if n == 0 {
                // A dot, then taking it back, changes nothing.
                click(&mut game, (i + 1) % w, (i + 1) / w, Button::Right);
            }
        }
        assert!(game.solved(), "{}", game.status());
        click(&mut game, lamps[0] % w, lamps[0] / w, Button::Left);
        assert!(!game.solved());
    }

    #[test]
    fn keys_alone_win() {
        let (desc, (w, _, _, kind, lamp)) = make(8, 6, 20, 3);
        let mut game = crate::load("akari", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..lamp.len()).filter(|&i| kind[i] == WHITE) {
            assert!(!game.solved() || !lamp[i]);
            press_at(&mut *game, w, &mut at, i, if lamp[i] { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn another_arrangement_wins_without_numbers() {
        let kind = vec![WHITE; 9];
        let lamp = [true, false, false, false, false, true, false, true, false];
        let desc = encode(3, 3, false, &kind, &lamp);
        let mut game = crate::load("akari", &desc).unwrap();
        for (x, y) in [(2, 0), (0, 1), (1, 2)] {
            assert!(!game.solved());
            click(&mut game, x, y, Button::Left);
        }
        assert!(game.solved());
        game.undo();
        click(&mut game, 1, 0, Button::Left);
        assert!(!game.solved(), "two lamps in a row must not win");
    }

    #[test]
    fn corrupt_solution_is_rejected() {
        let kind = vec![WHITE; 9];
        let lamp = vec![true; 9];
        assert!(crate::load("akari", &encode(3, 3, false, &kind, &lamp)).is_err());
    }

    /// Every wall's state and every hopeless cell, worked out from the marks
    /// alone.
    fn from_scratch(g: &AkariGame) -> (Vec<Option<Clue>>, Vec<bool>) {
        let (w, h) = (g.w as i32, g.h as i32);
        let at = |x: i32, y: i32| (y * w + x) as usize;
        let white = |x: i32, y: i32| (0..w).contains(&x) && (0..h).contains(&y) && g.kind[at(x, y)] == WHITE;
        let sides = [(1, 0), (-1, 0), (0, 1), (0, -1)];
        // The cell and all it sees.
        let sight = |x: i32, y: i32| {
            let mut out = vec![at(x, y)];
            for (dx, dy) in sides {
                let (mut cx, mut cy) = (x + dx, y + dy);
                while white(cx, cy) {
                    out.push(at(cx, cy));
                    (cx, cy) = (cx + dx, cy + dy);
                }
            }
            out
        };
        let cells = || (0..h).flat_map(move |y| (0..w).map(move |x| (x, y)));
        let lit: Vec<bool> = cells().map(|(x, y)| white(x, y) && sight(x, y).iter().any(|&q| g.mark[q] == 1)).collect();
        let free = |q: usize| g.kind[q] == WHITE && g.mark[q] == 0 && !lit[q];
        let clues = cells()
            .map(|(x, y)| {
                let need = (g.kind[at(x, y)] as usize).checked_sub(2)?;
                let near: Vec<usize> =
                    sides.iter().filter(|(dx, dy)| white(x + dx, y + dy)).map(|(dx, dy)| at(x + dx, y + dy)).collect();
                let have = near.iter().filter(|&&q| g.mark[q] == 1).count();
                let room = near.iter().filter(|&&q| free(q)).count();
                Some(match have.cmp(&need) {
                    std::cmp::Ordering::Equal => Clue::Done,
                    std::cmp::Ordering::Greater => Clue::Over,
                    _ if have + room < need => Clue::Short,
                    _ => Clue::Open,
                })
            })
            .collect();
        let dead = cells().map(|(x, y)| white(x, y) && !lit[at(x, y)] && !sight(x, y).into_iter().any(free)).collect();
        (clues, dead)
    }

    fn shown(g: &AkariGame) -> (Vec<Option<Clue>>, Vec<bool>) {
        let n = g.w * g.h;
        ((0..n).map(|i| (g.kind[i] >= 2).then(|| g.clue(i))).collect(), (0..n).map(|i| g.dead(i)).collect())
    }

    #[test]
    fn each_state_is_reached_and_undone() {
        // A wall numbered 2 in the middle of a 3x3 board.
        let mut kind = vec![WHITE; 9];
        kind[4] = 2 + 2;
        let mut g = AkariGame::new(3, 3, false, kind, vec![0; 9]);
        let mut back = Vec::new();
        let mut states = vec![g.clue(4)];
        // Three dots leave one side, too few; then lamps in place of the dots.
        for (i, v) in [(1, 2), (3, 2), (5, 2), (1, 1), (3, 1), (5, 1)] {
            back.push(g.apply(AkariMove::Set(i, v)));
            states.push(g.clue(4));
            assert_eq!(shown(&g), from_scratch(&g));
        }
        use Clue::*;
        assert_eq!(states, [Open, Open, Open, Short, Open, Done, Over]);
        for (n, mv) in back.into_iter().enumerate().rev() {
            g.apply(mv);
            assert_eq!(g.clue(4), states[n]);
            assert_eq!(shown(&g), from_scratch(&g));
        }
    }

    #[test]
    fn a_dotted_corner_is_hopeless_until_something_sees_it() {
        let mut g = AkariGame::new(3, 3, false, vec![WHITE; 9], vec![0; 9]);
        for i in [0, 1, 2, 3] {
            g.apply(AkariMove::Set(i, 2));
            assert!(!g.dead(0));
        }
        let back = g.apply(AkariMove::Set(6, 2));
        assert!(g.dead(0) && !g.dead(1));
        g.apply(back);
        assert!(!g.dead(0));
    }

    #[test]
    fn states_match_a_recount_in_random_play() {
        let (mut clues, mut hopeless) = (Vec::new(), 0);
        for seed in 0..20 {
            let (_, (w, h, unique, kind, _)) = make(7, 6, 30, seed);
            let mut g = AkariGame::new(w, h, unique, kind, vec![0; w * h]);
            let mut rng = Rng::new(seed);
            for _ in 0..200 {
                let i = rng.below(w * h);
                if g.kind[i] != WHITE {
                    continue;
                }
                let mv = [0, 1, 2, 2][rng.below(4)];
                g.apply(AkariMove::Set(i as u32, mv));
                let now = shown(&g);
                assert_eq!(now, from_scratch(&g));
                for c in now.0.into_iter().flatten() {
                    if !clues.contains(&c) {
                        clues.push(c);
                    }
                }
                hopeless += now.1.iter().filter(|&&d| d).count();
            }
        }
        assert!(clues.len() == 4 && hopeless > 0);
    }

    #[test]
    fn largest_preset_is_quick() {
        let start = std::time::Instant::now();
        let (_, (_, _, flag, kind, lamp)) = make(1000, 700, 20, 1);
        println!("1000x700 generated in {:?}", start.elapsed());
        assert!(!flag);
        assert!(kind.iter().filter(|&&k| k > PLAIN).count() > 0 && lamp.iter().any(|&l| l));
    }

    fn make_unique(w: usize, h: usize, pct: usize, seed: u64) -> Parsed {
        let p = Params::parse(&SPEC, &format!("w={w},h={h},black={pct},unique=on")).unwrap();
        parse(&Akari.generate(&p, &mut Rng::new(seed)).unwrap()).unwrap()
    }

    /// Solutions, up to two: cell by cell, lamp or not, giving up a branch as
    /// soon as two lamps see each other, a number cannot be met or a cell can
    /// no longer be lit. Knows nothing of the solver.
    fn count(w: usize, h: usize, kind: &[u8]) -> usize {
        let runs: Vec<Vec<usize>> = (0..w * h)
            .map(|i| {
                let mut run = vec![i];
                for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                    let (mut x, mut y) = ((i % w) as isize + dx, (i / w) as isize + dy);
                    while kind[i] == WHITE && x >= 0 && y >= 0 && x < w as isize && y < h as isize {
                        let j = y as usize * w + x as usize;
                        if kind[j] != WHITE {
                            break;
                        }
                        run.push(j);
                        (x, y) = (x + dx, y + dy);
                    }
                }
                run
            })
            .collect();
        fn go(w: usize, h: usize, kind: &[u8], runs: &[Vec<usize>], lamp: &mut Vec<Option<bool>>) -> usize {
            let at = lamp.len();
            let fine = (0..w * h).all(|i| match kind[i] {
                WHITE => runs[i].iter().any(|&j| lamp.get(j) != Some(&Some(false))),
                PLAIN => true,
                k => {
                    let (need, mut has, mut may) = ((k - 2) as usize, 0, 0);
                    for j in neighbours(w, h, i).filter(|&j| kind[j] == WHITE) {
                        match lamp.get(j) {
                            Some(&Some(true)) => has += 1,
                            None => may += 1,
                            _ => {}
                        }
                    }
                    has <= need && need <= has + may
                }
            });
            if !fine {
                return 0;
            }
            if at == w * h {
                return 1;
            }
            let mut found = 0;
            let free = kind[at] == WHITE && runs[at].iter().all(|&j| lamp.get(j) != Some(&Some(true)));
            for v in [false, true] {
                if found < 2 && (!v || free) {
                    lamp.push((kind[at] == WHITE).then_some(v));
                    found += go(w, h, kind, runs, lamp);
                    lamp.pop();
                }
            }
            found
        }
        go(w, h, kind, &runs, &mut Vec::new())
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        for (w, h) in [(3, 3), (4, 4), (5, 4), (5, 5), (6, 5), (3, 10), (10, 3)] {
            for pct in [10, 20, 40] {
                for seed in 0..25 {
                    let (w, h, flag, kind, lamp) = make_unique(w, h, pct, seed);
                    assert!(flag && valid(w, h, &kind, &lamp));
                    assert_eq!(count(w, h, &kind), 1, "{w}x{h} {pct}% seed {seed}");
                }
            }
        }
        // The counter does find a second solution.
        assert_eq!(count(3, 3, &[WHITE; 9]), 2);
    }

    #[test]
    fn a_large_unique_board_is_proved() {
        for (w, h, pct) in [(60, 60, 20), (100, 70, 10), (80, 80, 40), (3, 1000, 10), (200, 140, 20)] {
            let (w, h, flag, kind, lamp) = make_unique(w, h, pct, 1);
            assert!(flag && valid(w, h, &kind, &lamp));
            let mut s = Solver::new(w, h, &kind);
            assert!(s.solve(), "{w}x{h} {pct}% is not proved");
            assert!((0..w * h).all(|i| kind[i] != WHITE || (s.st[i] == 1) == lamp[i]));
        }
    }

    #[test]
    fn off_is_what_it_was() {
        #[rustfmt::skip]
        let before: [(usize, usize, usize, [u32; 3]); 8] = [
            (3, 3, 20, [0x10e1e80c, 0xee486ae1, 0x10e1e80c]),
            (7, 7, 20, [0xa022fe9e, 0xa2b153ba, 0x16836452]),
            (14, 14, 30, [0x26466ac9, 0x258679ce, 0x4e32450c]),
            (40, 30, 10, [0x35772eaa, 0x216cfb7a, 0x06d57f7a]),
            (50, 50, 20, [0x4f0269d7, 0x3c12ecbb, 0x849083ed]),
            (51, 50, 20, [0x1603594c, 0xebdbe893, 0xe55d25b2]),
            (200, 140, 20, [0x47d6eabf, 0xf7bc8124, 0x515b5cf4]),
            (3, 900, 40, [0xb4cba9bb, 0x36db6dba, 0xc0136c2a]),
        ];
        for (w, h, pct, hashes) in before {
            for (seed, was) in hashes.into_iter().enumerate() {
                for extra in ["", ",unique=off"] {
                    let p = Params::parse(&SPEC, &format!("w={w},h={h},black={pct}{extra}")).unwrap();
                    let d = Akari.generate(&p, &mut Rng::new(seed as u64)).unwrap();
                    let now = d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
                    assert_eq!(now, was, "{w}x{h} {pct}% seed {seed}{extra}");
                }
            }
        }
    }

    /// Run with `--release -- --ignored --nocapture unique_shares`.
    #[test]
    #[ignore = "a measurement"]
    fn unique_shares() {
        for (w, h) in [(7, 7), (25, 25), (200, 140), (1000, 700), (2000, 2000)] {
            for pct in [10, 20, 40] {
                if w == 2000 && pct != 10 {
                    continue;
                }
                for unique in ["off", "on"] {
                    let p = Params::parse(&SPEC, &format!("w={w},h={h},black={pct},unique={unique}")).unwrap();
                    let start = std::time::Instant::now();
                    let d = Akari.generate(&p, &mut Rng::new(3)).unwrap();
                    let t = start.elapsed();
                    let (_, _, _, kind, _) = parse(&d).unwrap();
                    let walls = kind.iter().filter(|&&k| k != WHITE).count();
                    let shown = kind.iter().filter(|&&k| k > PLAIN).count();
                    let share = |a: usize, b: usize| 100.0 * a as f64 / b as f64;
                    println!(
                        "{w}x{h} {pct}% {unique}: {t:?}, walls {:.1}%, numbered {:.1}% of walls",
                        share(walls, w * h),
                        share(shown, walls)
                    );
                }
            }
        }
    }
}
