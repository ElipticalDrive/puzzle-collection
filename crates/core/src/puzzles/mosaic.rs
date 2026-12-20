//! Mosaic: colour cells black or white so that every shown number equals
//! the count of black cells among the (up to nine) cells around it, itself
//! included.
//!
//! Generation draws a picture from smoothed noise (about half black), shows
//! every number, and up to [`PRUNE_LIMIT`] cells removes numbers in random
//! order while a rule-based solver still finishes the board. The solver
//! keeps a trail of deductions, each noting the numbers it used, so a number
//! that no deduction used is removed at once and any other is tested by
//! rolling the trail back to its first use and solving on from there with a
//! work queue. Easy uses "all the rest white / all the rest black" for one
//! number; hard adds the difference of two overlapping numbers and a bounded
//! trial of single cells. Above the limit every number stays and any picture
//! that meets them wins.
//!
//! With `unique` on, the solver is run with all numbers shown and, where it is
//! stuck, the picture is changed until one number there decides its cells
//! ([`mend`]); changing undecided cells leaves every deduction made before
//! valid. Numbers are then removed as above, or above the limit by giving each
//! deduction another number that could have made it ([`thin`]).
//!
//! The game keeps, for each shown number, the black and undecided counts of
//! its window, and two global counters (undecided cells, numbers not met),
//! all adjusted in constant time per changed cell.

use crate::cursor::{Cursor, Keyed};
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};
use std::collections::VecDeque;

pub struct Mosaic;

const MAX_SIDE: usize = 3000;
/// Largest board (in cells) whose numbers are pruned with a uniqueness proof.
const PRUNE_LIMIT: usize = 4000;
const HIDDEN: u8 = 255;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 10),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 10),
    ParamSpec::choice("diff", "Difficulty", &["easy", "hard"], 0),
    ParamSpec::choice("unique", "Unique solution", &["off", "on"], 0).added(),
];

impl Puzzle for Mosaic {
    fn id(&self) -> &'static str {
        "mosaic"
    }
    fn name(&self) -> &'static str {
        "Mosaic"
    }
    fn blurb(&self) -> &'static str {
        "Colour cells black or white so that each number counts the black cells around it, itself included."
    }
    fn help(&self) -> &'static str {
        "Each number says how many of the cells in the 3×3 block around it (itself included, fewer at the edge) \
         are black. Left click or tap cycles a cell from undecided to black to white and back; right click goes \
         the other way. Dragging paints the state the first cell got. Numbers turn green when met with every \
         neighbour decided and red when they can no longer be met. With unique solution on, exactly one picture \
         meets the numbers and logic finds it at every size (hard may need comparing two numbers or trying \
         single cells). With it off, boards of up to 4000 cells usually have only one answer and larger boards \
         show every number, which need not force one picture. Any picture that meets the numbers wins. Keys: the \
         arrows move a frame, Enter clicks its cell, X right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5,diff=easy,unique=on"),
            ("10×10", "w=10,h=10,diff=easy,unique=on"),
            ("15×15 hard", "w=15,h=15,diff=hard,unique=on"),
            ("25×25", "w=25,h=25,diff=easy,unique=on"),
            ("50×40 hard", "w=50,h=40,diff=hard,unique=on"),
            ("300×200", "w=300,h=200,diff=easy,unique=on"),
            ("3000×2000", "w=3000,h=2000,diff=easy,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, hard) = (p.usize("w"), p.usize("h"), p.get("diff") == 1);
        let n = w * h;
        let mut sol = picture(w, h, rng);
        let mut shown = vec![true; n];
        if p.get("unique") == 1 {
            let mut s = mend(w, h, hard, &mut sol, rng);
            if n <= PRUNE_LIMIT {
                shown = prune(w, h, hard, &sol, rng).ok_or("the mended picture is not solvable")?;
            } else {
                thin(&mut s, rng);
                shown = s.shown;
            }
        } else if n <= PRUNE_LIMIT {
            for _ in 0..40 {
                if let Some(s) = prune(w, h, hard, &sol, rng) {
                    shown = s;
                    break;
                }
                sol = picture(w, h, rng);
            }
        }
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(&sol));
        let shown: Vec<u8> = shown.iter().map(|&s| s as u8).collect();
        out.bytes(&pack(&shown));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(MosaicGame::parse(desc)?))
    }
}

fn pack(v: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; v.len().div_ceil(8)];
    for (i, &b) in v.iter().enumerate() {
        out[i / 8] |= b << (i % 8);
    }
    out
}

fn unpack(bytes: &[u8], n: usize) -> Vec<u8> {
    (0..n).map(|i| (bytes[i / 8] >> (i % 8)) & 1).collect()
}

/// The 3×3 window of cell `c` as inclusive ranges `(x0, x1, y0, y1)`.
fn win(w: usize, h: usize, c: usize) -> (usize, usize, usize, usize) {
    let (x, y) = (c % w, c / w);
    (x.saturating_sub(1), (x + 1).min(w - 1), y.saturating_sub(1), (y + 1).min(h - 1))
}

/// The number at every cell: black cells in its window.
fn numbers(w: usize, h: usize, sol: &[u8]) -> Vec<u8> {
    (0..w * h)
        .map(|c| {
            let (x0, x1, y0, y1) = win(w, h, c);
            let mut k = 0;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    k += sol[y * w + x];
                }
            }
            k
        })
        .collect()
}

// ---------------------------------------------------------------- picture

/// Moving average of radius `r` along rows (clamped windows).
fn blur_rows(src: &[u16], dst: &mut [u16], w: usize, h: usize, r: usize) {
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut dst[y * w..(y + 1) * w];
        let mut sum: u32 = row[..(r + 1).min(w)].iter().map(|&v| v as u32).sum();
        for x in 0..w {
            let (lo, hi) = (x.saturating_sub(r), (x + r).min(w - 1));
            out[x] = (sum / (hi - lo + 1) as u32) as u16;
            if x + r + 1 < w {
                sum += row[x + r + 1] as u32;
            }
            if x >= r {
                sum -= row[x - r] as u32;
            }
        }
    }
}

/// Moving average of radius `r` along columns, one row at a time.
fn blur_cols(src: &[u16], dst: &mut [u16], w: usize, h: usize, r: usize) {
    let mut sums = vec![0u32; w];
    for y in 0..(r + 1).min(h) {
        for x in 0..w {
            sums[x] += src[y * w + x] as u32;
        }
    }
    for y in 0..h {
        let (lo, hi) = (y.saturating_sub(r), (y + r).min(h - 1));
        let k = (hi - lo + 1) as u32;
        for x in 0..w {
            dst[y * w + x] = (sums[x] / k) as u16;
        }
        if y + r + 1 < h {
            for x in 0..w {
                sums[x] += src[(y + r + 1) * w + x] as u32;
            }
        }
        if y >= r {
            for x in 0..w {
                sums[x] -= src[(y - r) * w + x] as u32;
            }
        }
    }
}

/// Smoothed noise cut at its median: blobs and strokes, about half black.
fn picture(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let n = w * h;
    let mut v: Vec<u16> = Vec::with_capacity(n);
    while v.len() < n {
        let x = rng.next_u64();
        for k in 0..4 {
            if v.len() < n {
                v.push((x >> (16 * k)) as u16);
            }
        }
    }
    let r = (w.min(h) / 12).clamp(1, 4);
    let mut tmp = vec![0u16; n];
    for _ in 0..2 {
        blur_rows(&v, &mut tmp, w, h, r);
        blur_cols(&tmp, &mut v, w, h, r);
    }
    let mut hist = vec![0usize; 65536];
    for &x in &v {
        hist[x as usize] += 1;
    }
    // Black are the cells above the median value; ties go by chance.
    let (mut below, mut thr) = (0, 0usize);
    while thr < 65535 && below + hist[thr] < n / 2 {
        below += hist[thr];
        thr += 1;
    }
    let mut spare = (n / 2).saturating_sub(below); // cells at `thr` that are white
    let tie = hist[thr].max(1);
    v.iter()
        .map(|&x| {
            let x = x as usize;
            if x < thr {
                0
            } else if x > thr {
                1
            } else if spare > 0 && rng.below(tie) < spare {
                spare -= 1;
                0
            } else {
                1
            }
        })
        .collect()
}

// ----------------------------------------------------------------- solver

const NONE: u32 = u32::MAX;
const PROBE: u32 = u32::MAX - 1;
const INF: u32 = u32::MAX;
const PROBE_BUDGET: usize = 200;

#[derive(Clone, Copy)]
struct Step {
    cell: u32,
    /// The numbers the deduction used (`PROBE` for a trial: depends on all).
    by: [u32; 2],
}

struct Solver<'a> {
    w: usize,
    h: usize,
    hard: bool,
    sol: &'a [u8],
    tgt: Vec<u8>,
    shown: Vec<bool>,
    /// 0 unknown, 1 black, 2 white.
    val: Vec<u8>,
    /// Known black and unknown counts of each window.
    b: Vec<u8>,
    u: Vec<u8>,
    trail: Vec<Step>,
    first_use: Vec<u32>,
    first_probe: u32,
    queue: VecDeque<u32>,
    inq: Vec<bool>,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, hard: bool, sol: &'a [u8]) -> Self {
        let n = w * h;
        let u = (0..n)
            .map(|c| {
                let (x0, x1, y0, y1) = win(w, h, c);
                ((x1 - x0 + 1) * (y1 - y0 + 1)) as u8
            })
            .collect();
        Solver {
            w,
            h,
            hard,
            sol,
            tgt: numbers(w, h, sol),
            shown: vec![true; n],
            val: vec![0; n],
            b: vec![0; n],
            u,
            trail: Vec::new(),
            first_use: vec![INF; n],
            first_probe: INF,
            queue: VecDeque::new(),
            inq: vec![false; n],
        }
    }

    fn enqueue(&mut self, j: usize) {
        if self.shown[j] && !self.inq[j] {
            self.inq[j] = true;
            self.queue.push_back(j as u32);
        }
    }

    fn clear_queue(&mut self) {
        while let Some(j) = self.queue.pop_front() {
            self.inq[j as usize] = false;
        }
    }

    /// Decide a cell. Returns true if some number is now impossible.
    fn assign(&mut self, cell: usize, v: u8, by: [u32; 2]) -> bool {
        self.val[cell] = v;
        let mut conflict = false;
        let (x0, x1, y0, y1) = win(self.w, self.h, cell);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let j = y * self.w + x;
                self.u[j] -= 1;
                if v == 1 {
                    self.b[j] += 1;
                }
                if self.shown[j] {
                    let (b, u, t) = (self.b[j], self.u[j], self.tgt[j]);
                    conflict |= b > t || b + u < t;
                    self.enqueue(j);
                }
            }
        }
        let idx = self.trail.len() as u32;
        for k in by {
            if k == PROBE {
                self.first_probe = self.first_probe.min(idx);
            } else if k != NONE {
                self.first_use[k as usize] = self.first_use[k as usize].min(idx);
            }
        }
        self.trail.push(Step { cell: cell as u32, by });
        conflict
    }

    /// Take back every deduction from trail position `len` on.
    fn undo_to(&mut self, len: usize) {
        while self.trail.len() > len {
            let s = self.trail.pop().unwrap();
            let cell = s.cell as usize;
            let (x0, x1, y0, y1) = win(self.w, self.h, cell);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let j = y * self.w + x;
                    self.u[j] += 1;
                    if self.val[cell] == 1 {
                        self.b[j] -= 1;
                    }
                }
            }
            self.val[cell] = 0;
            for k in s.by {
                if k != NONE && k != PROBE && self.first_use[k as usize] >= len as u32 {
                    self.first_use[k as usize] = INF;
                }
            }
        }
        if self.first_probe != INF && self.first_probe >= len as u32 {
            self.first_probe = INF;
        }
    }

    fn unknown_in(&self, c: usize) -> ([usize; 9], usize) {
        let mut out = [0; 9];
        let mut k = 0;
        let (x0, x1, y0, y1) = win(self.w, self.h, c);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if self.val[y * self.w + x] == 0 {
                    out[k] = y * self.w + x;
                    k += 1;
                }
            }
        }
        (out, k)
    }

    /// One number: if it needs none / all of its unknowns, decide them.
    fn rule_simple(&mut self, a: usize) -> bool {
        let (b, u, t) = (self.b[a] as i32, self.u[a] as i32, self.tgt[a] as i32);
        let r = t - b;
        if r < 0 || r > u {
            return true;
        }
        if u == 0 || (r != 0 && r != u) {
            return false;
        }
        let v = if r == 0 { 2 } else { 1 };
        let (cells, k) = self.unknown_in(a);
        let mut conflict = false;
        for &c in &cells[..k] {
            conflict |= self.assign(c, v, [a as u32, NONE]);
        }
        conflict
    }

    /// Two overlapping numbers: the difference of what they still need is
    /// the difference of blacks among the cells only one of them sees.
    fn rule_pair(&mut self, a: usize) -> bool {
        let (w, h) = (self.w, self.h);
        let (ax, ay) = (a % w, a / w);
        let mut conflict = false;
        for by in ay.saturating_sub(2)..=(ay + 2).min(h - 1) {
            for bx in ax.saturating_sub(2)..=(ax + 2).min(w - 1) {
                let bc = by * w + bx;
                if bc == a || !self.shown[bc] || (self.u[a] == 0 && self.u[bc] == 0) {
                    continue;
                }
                let (mut da, mut db) = ([0usize; 9], [0usize; 9]);
                let (mut na, mut nb) = (0, 0);
                let (x0, x1, y0, y1) = win(w, h, a);
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        if self.val[y * w + x] == 0 && (x.abs_diff(bx) > 1 || y.abs_diff(by) > 1) {
                            da[na] = y * w + x;
                            na += 1;
                        }
                    }
                }
                let (x0, x1, y0, y1) = win(w, h, bc);
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        if self.val[y * w + x] == 0 && (x.abs_diff(ax) > 1 || y.abs_diff(ay) > 1) {
                            db[nb] = y * w + x;
                            nb += 1;
                        }
                    }
                }
                let d = (self.tgt[a] as i32 - self.b[a] as i32) - (self.tgt[bc] as i32 - self.b[bc] as i32);
                if d > na as i32 || d < -(nb as i32) {
                    return true;
                }
                if na + nb == 0 {
                    continue;
                }
                let by_ = [a as u32, bc as u32];
                if d == na as i32 {
                    for &c in &da[..na] {
                        conflict |= self.assign(c, 1, by_);
                    }
                    for &c in &db[..nb] {
                        conflict |= self.assign(c, 2, by_);
                    }
                } else if d == -(nb as i32) {
                    for &c in &db[..nb] {
                        conflict |= self.assign(c, 1, by_);
                    }
                    for &c in &da[..na] {
                        conflict |= self.assign(c, 2, by_);
                    }
                }
                if conflict {
                    return true;
                }
            }
        }
        false
    }

    /// Work through the queue. True if a contradiction showed up (only
    /// possible while trying a cell).
    fn propagate(&mut self, mut budget: usize) -> bool {
        while let Some(a) = self.queue.pop_front() {
            let a = a as usize;
            self.inq[a] = false;
            if !self.shown[a] {
                continue;
            }
            if budget == 0 {
                self.clear_queue();
                return false;
            }
            budget -= 1;
            if self.rule_simple(a) || (self.hard && self.rule_pair(a)) {
                self.clear_queue();
                return true;
            }
        }
        false
    }

    /// Try a cell both ways; if one way fails the other is forced.
    fn probe_cell(&mut self, cell: usize) -> Option<u8> {
        for v in [1u8, 2] {
            let mark = self.trail.len();
            let mut bad = self.assign(cell, v, [PROBE, NONE]);
            if !bad {
                bad = self.propagate(PROBE_BUDGET);
            }
            self.clear_queue();
            self.undo_to(mark);
            if bad {
                return Some(3 - v);
            }
        }
        None
    }

    fn probe_loop(&mut self, cands: &[usize], max_calls: usize) {
        let mut calls = 0;
        loop {
            let mut progress = false;
            for &c in cands {
                if self.val[c] != 0 {
                    continue;
                }
                if calls >= max_calls {
                    return;
                }
                calls += 1;
                if let Some(v) = self.probe_cell(c) {
                    self.assign(c, v, [PROBE, NONE]);
                    self.propagate(usize::MAX);
                    progress = true;
                }
            }
            if !progress {
                return;
            }
        }
    }

    fn complete(&self) -> bool {
        self.trail.len() == self.w * self.h
    }

    fn full_solve(&mut self) -> bool {
        for j in 0..self.w * self.h {
            self.enqueue(j);
        }
        self.propagate(usize::MAX);
        if self.hard && !self.complete() {
            let cands: Vec<usize> = (0..self.w * self.h).filter(|&c| self.val[c] == 0).collect();
            let calls = 6 * cands.len() + 200;
            self.probe_loop(&cands, calls);
        }
        self.complete()
    }

    /// Take number `c` away if the board stays solvable.
    fn try_remove(&mut self, c: usize) -> bool {
        let r = self.first_use[c].min(self.first_probe);
        if r == INF {
            self.shown[c] = false;
            return true;
        }
        let r = r as usize;
        let saved: Vec<Step> = self.trail[r..].to_vec();
        self.undo_to(r);
        self.shown[c] = false;
        for s in &saved {
            let (x0, x1, y0, y1) = win(self.w, self.h, s.cell as usize);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.enqueue(y * self.w + x);
                }
            }
        }
        self.propagate(usize::MAX);
        if self.hard && !self.complete() {
            let cands: Vec<usize> = saved.iter().map(|s| s.cell as usize).filter(|&cell| self.val[cell] == 0).collect();
            self.probe_loop(&cands, 300);
        }
        if self.complete() {
            return true;
        }
        self.undo_to(r);
        self.shown[c] = true;
        for s in &saved {
            self.assign(s.cell as usize, 2 - self.sol[s.cell as usize], s.by);
        }
        self.clear_queue();
        false
    }
}

/// The numbers to show so that rules alone find the picture; `None` if even
/// all numbers do not.
fn prune(w: usize, h: usize, hard: bool, sol: &[u8], rng: &mut Rng) -> Option<Vec<bool>> {
    let mut s = Solver::new(w, h, hard, sol);
    if !s.full_solve() {
        return None;
    }
    let mut order: Vec<usize> = (0..w * h).collect();
    rng.shuffle(&mut order);
    for c in order {
        s.try_remove(c);
    }
    Some(s.shown)
}

// ----------------------------------------------------------------- unique

/// Solve with every number shown (without trials) and change `pic` where that
/// gets stuck, until every cell is decided. A change touches only undecided
/// cells. No deduction used the numbers that change, except a comparison of
/// two that both see the cell, and their difference stays; so solving goes on
/// from where it was. Cheapest changes come first.
fn mend(w: usize, h: usize, hard: bool, pic: &mut [u8], rng: &mut Rng) -> Solver<'static> {
    // `sol` is only for taking a removal back, which is not done here.
    let mut s = Solver { sol: &[], ..Solver::new(w, h, hard, pic) };
    for j in 0..w * h {
        s.enqueue(j);
    }
    s.propagate(usize::MAX);
    let mut stuck: Vec<u32> = (0..w * h).filter(|&j| s.u[j] > 0).map(|j| j as u32).collect();
    rng.shuffle(&mut stuck);
    // A number fires after at most four changes among its nine cells.
    for limit in 1..=4 {
        for &j in &stuck {
            let j = j as usize;
            let (r, u) = (s.tgt[j] - s.b[j], s.u[j]);
            if u == 0 || r.min(u - r) > limit {
                continue;
            }
            let black = r > u - r || (r == u - r && rng.below(2) == 0);
            let (cells, k) = s.unknown_in(j);
            for &c in &cells[..k] {
                if pic[c] == black as u8 {
                    continue;
                }
                pic[c] = black as u8;
                let (x0, x1, y0, y1) = win(w, h, c);
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let q = y * w + x;
                        s.tgt[q] = if black { s.tgt[q] + 1 } else { s.tgt[q] - 1 };
                        s.enqueue(q);
                    }
                }
            }
            s.propagate(usize::MAX);
        }
    }
    s
}

/// Take numbers away from a finished solve, in random order. A number goes if
/// every cell it decided could have been decided, at that same moment, by a
/// number that stays (hard: or by two compared), so the order of deductions
/// still proves the board. The work per number does not grow with the board.
fn thin(s: &mut Solver, rng: &mut Rng) {
    let (w, h) = (s.w, s.h);
    let mut rank = vec![0u32; w * h];
    let mut why = vec![[NONE; 2]; w * h];
    for (i, step) in s.trail.iter().enumerate() {
        rank[step.cell as usize] = i as u32;
        why[step.cell as usize] = step.by;
    }
    let mut order: Vec<u32> = (0..(w * h) as u32).collect();
    rng.shuffle(&mut order);
    let mut moved: Vec<(usize, [u32; 2])> = Vec::new();
    for c in order {
        let (c, cx, cy) = (c as usize, c as usize % w, c as usize / w);
        s.shown[c] = false;
        moved.clear();
        // A number decides cells at most three steps away.
        'cells: for y in cy.saturating_sub(3)..=(cy + 3).min(h - 1) {
            for x in cx.saturating_sub(3)..=(cx + 3).min(w - 1) {
                let cell = y * w + x;
                if !why[cell].contains(&(c as u32)) {
                    continue;
                }
                match s.another_reason(cell, &rank) {
                    Some(by) => moved.push((cell, by)),
                    None => {
                        s.shown[c] = true;
                        break 'cells;
                    }
                }
            }
        }
        if !s.shown[c] {
            for &(cell, by) in &moved {
                why[cell] = by;
            }
        }
    }
}

impl Solver<'_> {
    /// Whether the cells of `a`'s window outside `but`'s that were decided no
    /// earlier than rank `r` all have the value `v`.
    fn later_all(&self, a: usize, but: Option<usize>, r: u32, v: u8, rank: &[u32]) -> bool {
        let w = self.w;
        let (x0, x1, y0, y1) = win(w, self.h, a);
        (y0..=y1).all(|y| {
            (x0..=x1).all(|x| {
                let c = y * w + x;
                but.is_some_and(|b| x.abs_diff(b % w) <= 1 && y.abs_diff(b / w) <= 1) || rank[c] < r || self.val[c] == v
            })
        })
    }

    /// Shown numbers that decide `cell` knowing only the cells of lower rank.
    fn another_reason(&self, cell: usize, rank: &[u32]) -> Option<[u32; 2]> {
        let (w, h) = (self.w, self.h);
        let (r, v) = (rank[cell], self.val[cell]);
        let (x0, x1, y0, y1) = win(w, h, cell);
        let near = (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| y * w + x)).filter(|&a| self.shown[a]);
        if let Some(a) = near.clone().find(|&a| self.later_all(a, None, r, v, rank)) {
            return Some([a as u32, NONE]);
        }
        if !self.hard {
            return None;
        }
        for a in near {
            let (ax, ay) = (a % w, a / w);
            for by in ay.saturating_sub(2)..=(ay + 2).min(h - 1) {
                for bx in ax.saturating_sub(2)..=(ax + 2).min(w - 1) {
                    let b = by * w + bx;
                    let sees = bx.abs_diff(cell % w) <= 1 && by.abs_diff(cell / w) <= 1;
                    if self.shown[b]
                        && !sees
                        && self.later_all(a, Some(b), r, v, rank)
                        && self.later_all(b, Some(a), r, 3 - v, rank)
                    {
                        return Some([a as u32, b as u32]);
                    }
                }
            }
        }
        None
    }
}

// ------------------------------------------------------------------- game

#[derive(Debug)]
pub enum MosaicMove {
    Set(u32, u8),
    /// Several cells at once (Solve), as (cell, state).
    Many(Vec<(u32, u8)>),
}

struct MosaicGame {
    w: usize,
    h: usize,
    /// The stored picture, one bit per cell.
    sol: Vec<u8>,
    /// Shown number per cell, `HIDDEN` where none.
    t: Vec<u8>,
    /// Black and undecided cells in each window (kept for shown numbers).
    b: Vec<u8>,
    u: Vec<u8>,
    /// 0 undecided, 1 black, 2 white.
    st: Vec<u8>,
    und: usize,
    off: usize,
    paint: Option<u8>,
    cursor: Cursor,
}

impl MosaicGame {
    fn parse(desc: &[u8]) -> Result<MosaicGame, String> {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let n = w * h;
        let sol = r.take(n.div_ceil(8))?.to_vec();
        let shown = unpack(r.take(n.div_ceil(8))?, n);
        let pic = unpack(&sol, n);
        let nums = numbers(w, h, &pic);
        let mut t = vec![HIDDEN; n];
        let mut u = vec![0u8; n];
        let mut off = 0;
        for c in 0..n {
            if shown[c] != 0 {
                t[c] = nums[c];
                let (x0, x1, y0, y1) = win(w, h, c);
                u[c] = ((x1 - x0 + 1) * (y1 - y0 + 1)) as u8;
                off += (nums[c] != 0) as usize;
            }
        }
        Ok(MosaicGame {
            w,
            h,
            sol,
            t,
            b: vec![0; n],
            u,
            st: vec![0; n],
            und: n,
            off,
            paint: None,
            cursor: Cursor::new(w, h),
        })
    }

    fn truth(&self, c: usize) -> u8 {
        2 - ((self.sol[c / 8] >> (c % 8)) & 1)
    }

    fn set(&mut self, c: usize, new: u8) {
        let old = self.st[c];
        if old == new {
            return;
        }
        self.st[c] = new;
        self.und = self.und + (new == 0) as usize - (old == 0) as usize;
        let (x0, x1, y0, y1) = win(self.w, self.h, c);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let j = y * self.w + x;
                let t = self.t[j];
                if t == HIDDEN {
                    continue;
                }
                let before = self.b[j] != t;
                if old == 1 {
                    self.b[j] -= 1;
                }
                if new == 1 {
                    self.b[j] += 1;
                }
                if old == 0 {
                    self.u[j] -= 1;
                }
                if new == 0 {
                    self.u[j] += 1;
                }
                self.off = self.off + (self.b[j] != t) as usize - before as usize;
            }
        }
    }
}

impl MosaicGame {
    /// Left cycles a cell from undecided to black to white and back, right the other way.
    fn click(&self, i: usize, button: Button) -> Act<MosaicMove> {
        if button == Button::Middle {
            return Act::None;
        }
        let new = match (self.st[i], button == Button::Left) {
            (0, true) | (2, false) => 1,
            (1, true) | (0, false) => 2,
            _ => 0,
        };
        Act::Move(MosaicMove::Set(i as u32, new))
    }

    /// The board without the cursor.
    fn board(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let colour = |i: usize| match self.st[i] {
            0 => t.given,
            1 => t.ink,
            _ => t.cell,
        };
        for y in (y0..y1).step_by(s) {
            let row = y * w;
            let mut x = x0;
            while x < x1 {
                let k = colour(row + x);
                let start = x;
                x += s;
                while x < x1 && colour(row + x) == k {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, k);
            }
        }
        if s > 1 {
            c.frame(t, w, h);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        if v.scale < 9.0 {
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let n = self.t[i];
                if n == HIDDEN {
                    continue;
                }
                let (b, u) = (self.b[i], self.u[i]);
                let black = self.st[i] == 1;
                let col = if b > n || b + u < n {
                    if black { t.err_bg } else { t.err }
                } else if u == 0 && b == n {
                    if black { t.good_bg } else { t.good }
                } else if black {
                    t.cell
                } else {
                    t.ink
                };
                c.num(x as f32 + 0.5, y as f32 + 0.5, 0.6, col, n as u64);
            }
        }
    }
}

impl Rules for MosaicGame {
    type Move = MosaicMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<MosaicMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag paints what the first cell got.
                self.paint = match act {
                    Act::Move(MosaicMove::Set(_, new)) => Some(new),
                    _ => None,
                };
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, .. } => match (self.paint, cell_at(x, y, self.w, self.h)) {
                (Some(p), Some(c)) if self.st[c] != p => Act::Move(MosaicMove::Set(c as u32, p)),
                _ => Act::None,
            },
            Input::Up { .. } => {
                self.paint = None;
                Act::None
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
        }
    }

    fn label(&self, mv: &MosaicMove) -> Option<String> {
        let MosaicMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            1 => "black",
            2 => "white",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: MosaicMove) -> MosaicMove {
        match mv {
            MosaicMove::Set(c, new) => {
                let old = self.st[c as usize];
                self.set(c as usize, new);
                MosaicMove::Set(c, old)
            }
            MosaicMove::Many(list) => {
                let mut back = Vec::with_capacity(list.len());
                for &(c, new) in &list {
                    back.push((c, self.st[c as usize]));
                    self.set(c as usize, new);
                }
                MosaicMove::Many(back)
            }
        }
    }

    fn solved(&self) -> bool {
        self.und == 0 && self.off == 0
    }

    fn solve_move(&self) -> MosaicMove {
        MosaicMove::Many(
            (0..self.w * self.h).filter(|&c| self.st[c] != self.truth(c)).map(|c| (c as u32, self.truth(c))).collect(),
        )
    }

    fn solve_steps(&self) -> Option<Vec<MosaicMove>> {
        let MosaicMove::Many(cells) = self.solve_move() else { return None };
        Some(crate::game::pieces(cells).into_iter().map(MosaicMove::Many).collect())
    }

    fn status(&self) -> String {
        if self.solved() {
            return "Solved.".into();
        }
        format!(
            "{} cell{} undecided, {} number{} off.",
            self.und,
            if self.und == 1 { "" } else { "s" },
            self.off,
            if self.off == 1 { "" } else { "s" }
        )
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.board(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    fn parsed(params: &str, seed: &str) -> (Vec<u8>, MosaicGame) {
        let d = generate("mosaic", params, seed).unwrap();
        let g = MosaicGame::parse(&d).unwrap();
        (d, g)
    }

    fn click(game: &mut dyn Game, c: usize, w: usize, button: Button) {
        let (x, y) = ((c % w) as f32 + 0.5, (c / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn numbers_match_the_solution() {
        for (params, seed) in [("w=5,h=5", "a"), ("w=12,h=9,diff=hard", "b"), ("w=30,h=20", "c"), ("w=3,h=3", "d")] {
            let (_, g) = parsed(params, seed);
            let pic = unpack(&g.sol, g.w * g.h);
            let mut shown = 0;
            for y in 0..g.h {
                for x in 0..g.w {
                    let mut k = 0;
                    for yy in y.saturating_sub(1)..=(y + 1).min(g.h - 1) {
                        for xx in x.saturating_sub(1)..=(x + 1).min(g.w - 1) {
                            k += pic[yy * g.w + xx];
                        }
                    }
                    let t = g.t[y * g.w + x];
                    if t != HIDDEN {
                        shown += 1;
                        assert_eq!(t, k, "{params}");
                    }
                }
            }
            assert!(shown > 0 && g.und == g.w * g.h);
            let blacks = pic.iter().filter(|&&b| b == 1).count();
            assert!(blacks * 5 > pic.len() && blacks * 5 < pic.len() * 4, "{params}: {blacks} black");
        }
    }

    /// Pictures meeting every shown number, by trying them all.
    fn count_pictures(g: &MosaicGame) -> usize {
        let n = g.w * g.h;
        let masks: Vec<(u32, u32)> = (0..n)
            .filter(|&c| g.t[c] != HIDDEN)
            .map(|c| {
                let (x0, x1, y0, y1) = win(g.w, g.h, c);
                let mut m = 0u32;
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        m |= 1 << (y * g.w + x);
                    }
                }
                (m, g.t[c] as u32)
            })
            .collect();
        (0..1u32 << n).filter(|&p| masks.iter().all(|&(m, t)| (p & m).count_ones() == t)).count()
    }

    #[test]
    fn small_boards_have_exactly_one_picture() {
        let mut hidden = 0;
        for (params, n) in
            [("w=3,h=3", 9), ("w=4,h=4", 16), ("w=5,h=4", 20), ("w=4,h=5,diff=hard", 20), ("w=3,h=6,diff=hard", 18)]
        {
            for seed in 0..6 {
                let (_, g) = parsed(params, &format!("s{seed}"));
                assert_eq!(g.w * g.h, n);
                hidden += g.t.iter().filter(|&&t| t == HIDDEN).count();
                assert_eq!(count_pictures(&g), 1, "{params} seed {seed}");
            }
        }
        assert!(hidden > 0, "nothing was pruned");
    }

    #[test]
    fn pruned_boards_keep_some_but_not_all_numbers() {
        let (_, easy) = parsed("w=20,h=20,diff=easy", "p");
        let (_, hard) = parsed("w=20,h=20,diff=hard", "p");
        let shown = |g: &MosaicGame| g.t.iter().filter(|&&t| t != HIDDEN).count();
        assert!(shown(&easy) < 400 && shown(&easy) > 20);
        assert!(shown(&hard) < 400 && shown(&hard) > 10);
    }

    #[test]
    fn clicking_the_solution_wins_and_a_wrong_cell_does_not() {
        for (params, seed) in [("w=6,h=5", "a"), ("w=15,h=15,diff=hard", "b"), ("w=80,h=60", "c")] {
            let (d, g) = parsed(params, seed);
            let mut game = load("mosaic", &d).unwrap();
            let n = g.w * g.h;
            for c in 0..n {
                if g.truth(c) == 1 {
                    click(&mut *game, c, g.w, Button::Left);
                } else {
                    click(&mut *game, c, g.w, Button::Left);
                    click(&mut *game, c, g.w, Button::Left);
                }
                if c + 1 < n {
                    assert!(!game.solved(), "{params}: solved early at {c}");
                }
            }
            assert!(game.solved(), "{params}");
            assert_eq!(game.status(), "Solved.");
            // Flip one cell: not solved any more.
            click(&mut *game, 0, g.w, Button::Right);
            assert!(!game.solved());
            assert!(game.status().contains("number"));
        }
    }

    #[test]
    fn keys_alone_win() {
        let (d, g) = parsed("", "keys");
        let mut game = load("mosaic", &d).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for c in 0..g.w * g.h {
            assert!(!game.solved());
            press_at(&mut *game, g.w, &mut at, c, if g.truth(c) == 1 { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn clicks_cycle_and_drag_paints() {
        let (d, g) = parsed("w=8,h=8", "z");
        let mut game = load("mosaic", &d).unwrap();
        let before = game.status();
        click(&mut *game, 10, g.w, Button::Left);
        assert!(game.status().starts_with("63 cells undecided"));
        click(&mut *game, 10, g.w, Button::Left);
        click(&mut *game, 10, g.w, Button::Left);
        assert_eq!(game.status(), before);
        // Right click goes the other way: white first, then black.
        click(&mut *game, 10, g.w, Button::Right);
        click(&mut *game, 10, g.w, Button::Right);
        click(&mut *game, 10, g.w, Button::Right);
        assert_eq!(game.status(), before);
        // Paint a row of three black cells in one stroke, undone together.
        let b = Button::Left;
        game.input(&Input::Down { x: 0.5, y: 3.5, button: b });
        game.input(&Input::Drag { x: 1.5, y: 3.5, button: b });
        game.input(&Input::Drag { x: 2.5, y: 3.5, button: b });
        game.input(&Input::Up { x: 2.5, y: 3.5, button: b });
        assert!(game.status().starts_with("61 cells undecided"));
        assert!(game.undo());
        assert_eq!(game.status(), before);
    }

    #[test]
    fn solve_move_is_undoable_after_play() {
        let (d, g) = parsed("w=9,h=7", "q");
        let mut game = load("mosaic", &d).unwrap();
        click(&mut *game, 4, g.w, Button::Left);
        click(&mut *game, 20, g.w, Button::Right);
        assert!(game.solve() && game.solved());
        assert!(game.undo() && !game.solved());
    }

    #[test]
    #[ignore = "timing of the largest preset; run with --release -- --ignored --nocapture"]
    fn largest_preset_time() {
        let t = std::time::Instant::now();
        let d = generate("mosaic", "w=3000,h=2000,diff=easy", "big").unwrap();
        println!("generated in {:?}", t.elapsed());
        let mut game = load("mosaic", &d).unwrap();
        println!("loaded in {:?}", t.elapsed());
        assert!(game.solve() && game.solved());
    }

    fn hash(params: &str) -> u64 {
        let mut x = 0xcbf2_9ce4_8422_2325u64;
        for seed in ["a", "b", "c"] {
            for b in generate("mosaic", params, seed).unwrap() {
                x = (x ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        x
    }

    #[test]
    fn boards_without_unique_are_the_ones_of_before() {
        for (params, before) in [
            ("w=3,h=3,diff=easy", 0xb27397fc0384d6de),
            ("w=5,h=5,diff=easy", 0xc062d9e6f037089f),
            ("w=10,h=10,diff=hard", 0xe1a4e41dfbb304c7),
            ("w=15,h=15,diff=hard", 0x3ce9eaa133e9d233),
            ("w=50,h=40,diff=hard", 0xc6bb3dd2c0123ee3),
            ("w=80,h=50,diff=easy", 0x92fcb4e491dfd0ea),
            ("w=81,h=50,diff=easy", 0x6c40e2aa43f68eb5),
            ("w=100,h=70,diff=hard", 0x73f28271a7f259a0),
            ("w=300,h=200,diff=easy", 0x40ef16a988d4dd29),
        ] {
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    /// Pictures meeting every shown number, up to two, deciding cell by cell.
    fn search(g: &MosaicGame, cell: usize, pic: &mut Vec<u8>, found: &mut usize) {
        if *found > 1 {
            return;
        }
        if cell == g.w * g.h {
            *found += 1;
            return;
        }
        for v in [0, 1] {
            pic.push(v);
            let (x0, x1, y0, y1) = win(g.w, g.h, cell);
            let fits = (y0..=y1).all(|y| {
                (x0..=x1).all(|x| {
                    let j = y * g.w + x;
                    let (a0, a1, b0, b1) = win(g.w, g.h, j);
                    let seen = (b0..=b1).flat_map(|y| (a0..=a1).map(move |x| y * g.w + x));
                    let black = seen.clone().filter(|&c| c <= cell && pic[c] == 1).count();
                    let open = seen.filter(|&c| c > cell).count();
                    g.t[j] == HIDDEN || (black <= g.t[j] as usize && black + open >= g.t[j] as usize)
                })
            });
            if fits {
                search(g, cell + 1, pic, found);
            }
            pic.pop();
        }
    }

    #[test]
    fn small_unique_boards_have_exactly_one_picture() {
        for size in ["w=3,h=3", "w=4,h=3", "w=5,h=5", "w=6,h=5", "w=3,h=10", "w=7,h=4"] {
            for diff in ["easy", "hard"] {
                for seed in 0..40 {
                    let (_, g) = parsed(&format!("{size},diff={diff},unique=on"), &format!("u{seed}"));
                    let mut found = 0;
                    search(&g, 0, &mut Vec::new(), &mut found);
                    assert_eq!(found, 1, "{size} {diff} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proved_and_not_full_of_numbers() {
        for (params, hard) in [
            ("w=81,h=50,diff=easy", false),
            ("w=81,h=50,diff=hard", true),
            ("w=200,h=150,diff=easy", false),
            ("w=200,h=150,diff=hard", true),
            ("w=3,h=2000,diff=hard", true),
        ] {
            let (_, g) = parsed(&format!("{params},unique=on"), "big");
            let pic = unpack(&g.sol, g.w * g.h);
            let mut s = Solver::new(g.w, g.h, hard, &pic);
            s.shown = g.t.iter().map(|&t| t != HIDDEN).collect();
            assert!(s.full_solve(), "{params}");
            assert!(s.trail.iter().all(|step| s.val[step.cell as usize] == 2 - pic[step.cell as usize]), "{params}");
            let shown = g.t.iter().filter(|&&t| t != HIDDEN).count();
            let black = pic.iter().filter(|&&b| b == 1).count();
            println!("{params}: {}% shown, {}% black", 100 * shown / pic.len(), 100 * black / pic.len());
            assert!(shown * 2 < pic.len(), "{params}");
        }
    }
}
