//! Kurodoko: blacken cells so that no two black cells touch by a side, the
//! white cells stay connected, and every number sees exactly that many white
//! cells along its row and column (itself included) up to the nearest black
//! cells or the border.
//!
//! Generation:
//! 1. A random black set: cells are tried in random order and blackened when
//!    no side neighbour is black and the 3x3 ring around the cell still
//!    connects its white neighbours (so the whites stay one region), until a
//!    fifth to a quarter of the board is black.
//! 2. Every white cell's number follows from the run lengths of its row and
//!    column (linear time).
//! 3. Up to [`PRUNE_LIMIT`] cells every white cell starts numbered and numbers
//!    are removed in random order while a deductive solver still finishes the
//!    board (reach bounds per direction, neighbours of blacks are white,
//!    cut cells of the connectivity graph are white). The solver's rules are
//!    sound, so a finished board is the only solution: those puzzles are
//!    unique. Above the limit a fixed share of the white cells keeps its
//!    number and any valid answer wins.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Kurodoko;

const MAX_SIDE: usize = 2000;
/// Above this many cells numbers are not pruned and uniqueness is not promised.
const PRUNE_LIMIT: usize = 1600;
/// Above the limit: the share of white cells that keeps its number.
const CLUE_PERCENT: usize = 40;
/// Unique above the limit: the share of white cells numbered at the start.
const START_PERCENT: usize = 15;
/// Unique above the limit: no two numbers shown for one stuck state are nearer than this.
const SPACING: usize = 6;
const BLACK: u8 = 1;
const DOT: u8 = 2;
const NO_STROKE: u8 = 255;

static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Kurodoko {
    fn id(&self) -> &'static str {
        "kurodoko"
    }
    fn name(&self) -> &'static str {
        "Kurodoko"
    }
    fn blurb(&self) -> &'static str {
        "Blacken cells so that no two touch, the white cells stay connected, and every number sees that many white cells."
    }
    fn help(&self) -> &'static str {
        "Click or drag to blacken cells (click a black cell again to clear it); right-click or right-drag to mark \
         a cell as surely white with a dot. A number counts the white cells it sees in its row and column, itself \
         included, up to the nearest black cells; numbered cells cannot be blackened. Black cells must not touch \
         by a side and the white cells must form one connected region. Keys: the arrows move a frame, Enter clicks its cell, \
         X right-clicks it. Numbers turn green when right and red when \
         they cannot be right any more. With Unique solution on there is exactly one solution at every size, \
         and it can be found by logic. With it off that holds up to 1600 cells; above that numbers are sparser \
         and any valid answer wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,unique=on"),
            ("7x7", "w=7,h=7,unique=on"),
            ("9x9", "w=9,h=9,unique=on"),
            ("12x12", "w=12,h=12,unique=on"),
            ("20x15", "w=20,h=15,unique=on"),
            ("100x70", "w=100,h=70,unique=on"),
            ("600x400", "w=600,h=400,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let n = w * h;
        let unique = p.get("unique") == 1;
        for _ in 0..3000 {
            let sol = gen_blacks(w, h, rng);
            let mut num = view_lens(w, h, &sol);
            let whites: Vec<u32> = (0..n as u32).filter(|&i| sol[i as usize] != BLACK).collect();
            if n <= PRUNE_LIMIT {
                if !solve(w, h, &num, &whites) {
                    continue;
                }
                let mut order = whites.clone();
                rng.shuffle(&mut order);
                for &i in &order {
                    let keep = num[i as usize];
                    num[i as usize] = 0;
                    if !solve(w, h, &num, &whites) {
                        num[i as usize] = keep;
                    }
                }
            } else if unique {
                num = unique_clues(w, h, &sol, num, rng);
            } else {
                for &i in &whites {
                    if rng.below(100) >= CLUE_PERCENT {
                        num[i as usize] = 0;
                    }
                }
            }
            // The empty board must not already be a solution.
            if !num.iter().any(|&v| v > 0 && v as usize != w + h - 1) {
                continue;
            }
            let mut out = Writer::new();
            out.var(w as u64);
            out.var(h as u64);
            out.bytes(&pack(sol.iter().map(|&v| v == BLACK)));
            out.bytes(&pack(num.iter().map(|&v| v > 0)));
            return Ok(out.0);
        }
        Err("could not generate a Kurodoko board".into())
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, sol, clue) = parse(desc)?;
        let lens = view_lens(w, h, &sol);
        let num: Vec<u16> = (0..w * h).map(|i| if clue[i] { lens[i] } else { 0 }).collect();
        let clues = num.iter().filter(|&&v| v > 0).count();
        let mut game = KGame {
            w,
            h,
            st: vec![0; w * h],
            num,
            sol,
            clues,
            pairs: 0,
            bad: 0,
            conn: false,
            batch: false,
            to: NO_STROKE,
            from: NO_STROKE,
            cursor: Cursor::new(w, h),
        };
        game.recount();
        Ok(Session::boxed(game))
    }
}

fn pack(bits: impl Iterator<Item = bool>) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, b) in bits.enumerate() {
        if i % 8 == 0 {
            out.push(0);
        }
        if b {
            *out.last_mut().unwrap() |= 1 << (i % 8);
        }
    }
    out
}

/// Decode and validate a description: `(w, h, solution, clue flags)`, where the
/// solution holds `BLACK` or 0 per cell.
fn parse(desc: &[u8]) -> Result<(usize, usize, Vec<u8>, Vec<bool>), String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let n = w * h;
    let bytes = n.div_ceil(8);
    let sol: Vec<u8> = {
        let b = r.take(bytes)?;
        (0..n).map(|i| if b[i / 8] >> (i % 8) & 1 == 1 { BLACK } else { 0 }).collect()
    };
    let clue: Vec<bool> = {
        let b = r.take(bytes)?;
        (0..n).map(|i| b[i / 8] >> (i % 8) & 1 == 1).collect()
    };
    if (0..n).any(|i| clue[i] && sol[i] == BLACK) || count_pairs(w, h, &sol) != 0 || !connected(w, h, &sol) {
        return Err(bad());
    }
    Ok((w, h, sol, clue))
}

/// For every non-black cell, how many cells it sees (itself included); 0 for black cells.
fn view_lens(w: usize, h: usize, st: &[u8]) -> Vec<u16> {
    let mut v = vec![0u16; w * h];
    for y in 0..h {
        let mut x = 0;
        while x < w {
            if st[y * w + x] == BLACK {
                x += 1;
                continue;
            }
            let s = x;
            while x < w && st[y * w + x] != BLACK {
                x += 1;
            }
            for k in s..x {
                v[y * w + k] = (x - s) as u16;
            }
        }
    }
    for x in 0..w {
        let mut y = 0;
        while y < h {
            if st[y * w + x] == BLACK {
                y += 1;
                continue;
            }
            let s = y;
            while y < h && st[y * w + x] != BLACK {
                y += 1;
            }
            for k in s..y {
                v[k * w + x] += (y - s) as u16 - 1;
            }
        }
    }
    v
}

fn count_pairs(w: usize, h: usize, st: &[u8]) -> usize {
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            crate::work::tick(1);
            if st[y * w + x] == BLACK {
                n += (x + 1 < w && st[y * w + x + 1] == BLACK) as usize
                    + (y + 1 < h && st[(y + 1) * w + x] == BLACK) as usize;
            }
        }
    }
    n
}

/// Whether the non-black cells form one region (explicit stack).
fn connected(w: usize, h: usize, st: &[u8]) -> bool {
    let total = st.iter().filter(|&&v| v != BLACK).count();
    let Some(start) = st.iter().position(|&v| v != BLACK) else { return true };
    let mut seen = vec![false; w * h];
    seen[start] = true;
    let mut stack = vec![start];
    let mut count = 1;
    while let Some(u) = stack.pop() {
        crate::work::tick(1);
        let (x, y) = (u % w, u / w);
        let cand =
            [(x > 0).then(|| u - 1), (x + 1 < w).then(|| u + 1), (y > 0).then(|| u - w), (y + 1 < h).then(|| u + w)];
        for v in cand.into_iter().flatten() {
            if st[v] != BLACK && !seen[v] {
                seen[v] = true;
                count += 1;
                stack.push(v);
            }
        }
    }
    count == total
}

/// A random black set: no two touching, whites connected, a fifth to a quarter of the cells.
fn gen_blacks(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let n = w * h;
    let target = (n * (20 + rng.below(6)) / 100).max(1);
    let mut st = vec![0u8; n];
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    let mut count = 0;
    let white = |st: &[u8], x: isize, y: isize| -> bool {
        x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && st[y as usize * w + x as usize] != BLACK
    };
    // Ring around a cell, clockwise from north; even entries are side neighbours.
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    for &i in &order {
        crate::work::tick(1);
        if count >= target {
            break;
        }
        let (x, y) = ((i as usize % w) as isize, (i as usize / w) as isize);
        let inside = |dx: isize, dy: isize| {
            let (cx, cy) = (x + dx, y + dy);
            cx >= 0 && cy >= 0 && (cx as usize) < w && (cy as usize) < h
        };
        // No black side neighbour.
        if (0..4).any(|k| {
            let (dx, dy) = RING[k * 2];
            inside(dx, dy) && !white(&st, x + dx, y + dy)
        }) {
            continue;
        }
        let ws: Vec<bool> = RING.iter().map(|&(dx, dy)| white(&st, x + dx, y + dy)).collect();
        // The white side neighbours must lie in one run of the ring.
        let ok = match ws.iter().position(|&b| !b) {
            None => true,
            Some(s) => {
                let mut runs = 0;
                let mut in_run = false;
                let mut has_side = false;
                for k in 1..=8 {
                    let j = (s + k) % 8;
                    if ws[j] {
                        if !in_run {
                            in_run = true;
                            has_side = false;
                        }
                        has_side |= j % 2 == 0;
                    } else {
                        if in_run && has_side {
                            runs += 1;
                        }
                        in_run = false;
                    }
                }
                runs <= 1
            }
        };
        if ok {
            st[i as usize] = BLACK;
            count += 1;
        }
    }
    st
}

// ---------------------------------------------------------------------------
// The solver (state: 0 unknown, BLACK, 2 white)

fn put(st: &mut [u8], i: usize, v: u8) -> Option<bool> {
    if st[i] == 0 {
        st[i] = v;
        Some(true)
    } else if st[i] == v {
        Some(false)
    } else {
        None
    }
}

/// True when the numbers `num` (0 = none) on the cells `list` decide the whole board by deduction.
fn solve(w: usize, h: usize, num: &[u16], list: &[u32]) -> bool {
    run(w, h, num, list).unwrap_or(false)
}

fn run(w: usize, h: usize, num: &[u16], list: &[u32]) -> Option<bool> {
    let n = w * h;
    let mut st = vec![0u8; n];
    for &i in list {
        if num[i as usize] > 0 {
            st[i as usize] = 2;
        }
    }
    let mut cut = CutCells::new(n);
    loop {
        let mut changed = clue_pass(w, h, num, list, &mut st)?;
        for i in 0..n {
            if st[i] == BLACK {
                let (x, y) = (i % w, i / w);
                let cand = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < w).then(|| i + 1),
                    (y > 0).then(|| i - w),
                    (y + 1 < h).then(|| i + w),
                ];
                for v in cand.into_iter().flatten() {
                    changed |= put(&mut st, v, 2)?;
                }
            }
        }
        if !changed && !cut.pass(w, h, &mut st) {
            break;
        }
    }
    Some(st.iter().all(|&v| v != 0))
}

/// Reach bounds of every number; `None` on a contradiction.
fn clue_pass(w: usize, h: usize, num: &[u16], list: &[u32], st: &mut [u8]) -> Option<bool> {
    let mut changed = false;
    let step: [isize; 4] = [-1, 1, -(w as isize), w as isize];
    for &ci in list {
        let ci = ci as usize;
        if num[ci] == 0 {
            continue;
        }
        let need = num[ci] as usize - 1;
        let (x, y) = (ci % w, ci / w);
        let lim = [x, w - 1 - x, y, h - 1 - y];
        let (mut mn, mut mx) = ([0usize; 4], [0usize; 4]);
        for d in 0..4 {
            let (mut p, mut k, mut known) = (ci as isize, 0, true);
            while k < lim[d] {
                p += step[d];
                let v = st[p as usize];
                if v == BLACK {
                    break;
                }
                k += 1;
                if known {
                    if v == 2 {
                        mn[d] = k;
                    } else {
                        known = false;
                    }
                }
            }
            mx[d] = k;
        }
        let (smin, smax): (usize, usize) = (mn.iter().sum(), mx.iter().sum());
        if smin > need || smax < need {
            return None;
        }
        for d in 0..4 {
            let hi = mx[d].min(need - (smin - mn[d]));
            let lo = mn[d].max(need.saturating_sub(smax - mx[d]));
            if lo > hi {
                return None;
            }
            let mut p = ci as isize;
            for _ in 1..=lo {
                p += step[d];
                changed |= put(st, p as usize, 2)?;
            }
            if lo == hi && hi < mx[d] {
                let q = ci as isize + step[d] * (hi as isize + 1);
                changed |= put(st, q as usize, BLACK)?;
            }
        }
    }
    Some(changed)
}

// ---------------------------------------------------------------------------
// Unique boards above the limit: the same deductions, queue driven, so that
// numbers can be added where they stop and solving goes on from there.

struct Local<'a> {
    w: usize,
    h: usize,
    /// The number every white cell of the solution would show.
    views: &'a [u16],
    /// The longest view: no number is affected by a cell farther away.
    reach: usize,
    clue: Vec<bool>,
    st: Vec<u8>,
    unknown: usize,
    queued: Vec<bool>,
    queue: Vec<u32>,
    cut: CutCells,
}

impl<'a> Local<'a> {
    fn new(w: usize, h: usize, views: &'a [u16]) -> Self {
        let n = w * h;
        Local {
            w,
            h,
            views,
            reach: views.iter().copied().max().unwrap_or(0) as usize,
            clue: vec![false; n],
            st: vec![0; n],
            unknown: n,
            queued: vec![false; n],
            queue: Vec::new(),
            cut: CutCells::new(n),
        }
    }

    fn show(&mut self, i: usize) {
        self.clue[i] = true;
        self.set(i, 2);
        self.push(i);
    }

    fn push(&mut self, i: usize) {
        if self.clue[i] && !self.queued[i] {
            self.queued[i] = true;
            self.queue.push(i as u32);
        }
    }

    fn set(&mut self, i: usize, v: u8) {
        if self.st[i] == 0 {
            self.st[i] = v;
            self.changed(i);
        } else {
            debug_assert_eq!(self.st[i], v, "a deduction against the solution");
        }
    }

    /// Queues the numbers that see cell `i`, just decided; a black cell's neighbours are white.
    fn changed(&mut self, i: usize) {
        self.unknown -= 1;
        self.push(i);
        let (w, x, y) = (self.w, i % self.w, i / self.w);
        let lim = [x, w - 1 - x, y, self.h - 1 - y];
        let step: [isize; 4] = [-1, 1, -(w as isize), w as isize];
        for d in 0..4 {
            let mut p = i as isize;
            for _ in 0..lim[d].min(self.reach) {
                p += step[d];
                crate::work::tick(1);
                if self.st[p as usize] == BLACK {
                    break;
                }
                self.push(p as usize);
            }
        }
        if self.st[i] == BLACK {
            for d in 0..4 {
                if lim[d] > 0 {
                    self.set((i as isize + step[d]) as usize, 2);
                }
            }
        }
    }

    /// The reach bounds of one number, as in `clue_pass`.
    fn look(&mut self, ci: usize) {
        let w = self.w;
        let need = self.views[ci] as usize - 1;
        let (x, y) = (ci % w, ci / w);
        let lim = [x, w - 1 - x, y, self.h - 1 - y];
        let step: [isize; 4] = [-1, 1, -(w as isize), w as isize];
        let (mut mn, mut mx) = ([0usize; 4], [0usize; 4]);
        for d in 0..4 {
            let (mut p, mut k, mut known) = (ci as isize, 0, true);
            // Seeing further than `need` in one direction says nothing more.
            while k < lim[d].min(need + 1) {
                p += step[d];
                crate::work::tick(1);
                let v = self.st[p as usize];
                if v == BLACK {
                    break;
                }
                k += 1;
                if known {
                    if v == 2 {
                        mn[d] = k;
                    } else {
                        known = false;
                    }
                }
            }
            mx[d] = k;
        }
        let (smin, smax): (usize, usize) = (mn.iter().sum(), mx.iter().sum());
        for d in 0..4 {
            let hi = mx[d].min((need + mn[d]).saturating_sub(smin));
            let lo = mn[d].max(need.saturating_sub(smax - mx[d]));
            let mut p = ci as isize;
            for _ in 1..=lo {
                p += step[d];
                self.set(p as usize, 2);
            }
            if lo == hi && hi < mx[d] {
                self.set((ci as isize + step[d] * (hi as isize + 1)) as usize, BLACK);
            }
        }
    }

    /// Deduces until nothing more follows.
    fn run(&mut self) {
        loop {
            while let Some(c) = self.queue.pop() {
                self.queued[c as usize] = false;
                self.look(c as usize);
            }
            if self.unknown == 0 || !self.cut.pass(self.w, self.h, &mut self.st) {
                return;
            }
            for k in 0..self.cut.found.len() {
                let i = self.cut.found[k] as usize;
                self.changed(i);
            }
        }
    }

    /// Shows numbers where the solver is stuck until the whole board follows.
    /// It ends: with every white cell numbered every black cell follows.
    fn finish(&mut self, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        let mut taken = vec![0u32; w * h];
        let mut round = 0;
        self.run();
        while self.unknown > 0 {
            round += 1;
            let mut stuck: Vec<u32> = (0..(w * h) as u32).filter(|&i| self.st[i as usize] == 0).collect();
            rng.shuffle(&mut stuck);
            let mut shown = false;
            for &u in &stuck {
                let u = u as usize;
                if taken[u] == round || self.st[u] != 0 {
                    continue;
                }
                // A white cell shows its own number, a black one a neighbour's.
                let (x, y) = (u % w, u / w);
                let cell = if self.views[u] > 0 {
                    Some(u)
                } else {
                    let mut near = [
                        (x > 0).then(|| u - 1),
                        (x + 1 < w).then(|| u + 1),
                        (y > 0).then(|| u - w),
                        (y + 1 < h).then(|| u + w),
                    ]
                    .map(|v| v.filter(|&v| !self.clue[v]));
                    rng.shuffle(&mut near);
                    near.into_iter().flatten().next()
                };
                let Some(cell) = cell.filter(|&c| !self.clue[c]) else { continue };
                self.show(cell);
                shown = true;
                for ty in y.saturating_sub(SPACING)..(y + SPACING + 1).min(h) {
                    for tx in x.saturating_sub(SPACING)..(x + SPACING + 1).min(w) {
                        taken[ty * w + tx] = round;
                    }
                }
            }
            if !shown {
                let Some(c) = (0..w * h).find(|&c| self.views[c] > 0 && !self.clue[c]) else { return };
                self.show(c);
            }
            self.run();
        }
    }
}

/// The numbers of a board above the limit that has no other solution.
fn unique_clues(w: usize, h: usize, sol: &[u8], views: Vec<u16>, rng: &mut Rng) -> Vec<u16> {
    let mut solver = Local::new(w, h, &views);
    for (i, &v) in sol.iter().enumerate() {
        if v != BLACK && rng.below(100) < START_PERCENT {
            solver.show(i);
        }
    }
    solver.finish(rng);
    let clue = solver.clue;
    (0..w * h).map(|i| if clue[i] { views[i] } else { 0 }).collect()
}

/// Cut cells of the graph of non-black cells: an unknown cell whose
/// blackening would split the white cells into two parts must be white.
struct CutCells {
    disc: Vec<u32>,
    low: Vec<u32>,
    wc: Vec<u32>,
    sep: Vec<u32>,
    parts: Vec<u32>,
    parent: Vec<u32>,
    it: Vec<u8>,
    stack: Vec<u32>,
    tree: Vec<u32>,
    /// The cells the last pass marked.
    found: Vec<u32>,
}

impl CutCells {
    fn new(n: usize) -> Self {
        CutCells {
            disc: vec![0; n],
            low: vec![0; n],
            wc: vec![0; n],
            sep: vec![0; n],
            parts: vec![0; n],
            parent: vec![0; n],
            it: vec![0; n],
            stack: Vec::new(),
            tree: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Marks cut cells white; true when something changed.
    fn pass(&mut self, w: usize, h: usize, st: &mut [u8]) -> bool {
        let n = w * h;
        self.disc.fill(0);
        let mut timer = 0u32;
        let mut changed = false;
        self.found.clear();
        for r in 0..n {
            crate::work::tick(1);
            if st[r] == BLACK || self.disc[r] != 0 {
                continue;
            }
            self.tree.clear();
            self.visit(r, u32::MAX, &mut timer, st);
            while let Some(&u) = self.stack.last() {
                let u = u as usize;
                if self.it[u] < 4 {
                    let k = self.it[u];
                    self.it[u] += 1;
                    let (x, y) = (u % w, u / w);
                    let v = match k {
                        0 if x > 0 => u - 1,
                        1 if x + 1 < w => u + 1,
                        2 if y > 0 => u - w,
                        3 if y + 1 < h => u + w,
                        _ => continue,
                    };
                    if st[v] == BLACK {
                        continue;
                    }
                    if self.disc[v] == 0 {
                        self.visit(v, u as u32, &mut timer, st);
                    } else if v as u32 != self.parent[u] {
                        self.low[u] = self.low[u].min(self.disc[v]);
                    }
                } else {
                    self.stack.pop();
                    let p = self.parent[u];
                    if p != u32::MAX {
                        let p = p as usize;
                        self.low[p] = self.low[p].min(self.low[u]);
                        self.wc[p] += self.wc[u];
                        if self.low[u] >= self.disc[p] {
                            self.sep[p] += self.wc[u];
                            self.parts[p] += (self.wc[u] > 0) as u32;
                        }
                    }
                }
            }
            let total = self.wc[r];
            for &u in &self.tree {
                let u = u as usize;
                if st[u] == 0 && self.parts[u] + (total > self.sep[u]) as u32 >= 2 {
                    st[u] = 2;
                    self.found.push(u as u32);
                    changed = true;
                }
            }
        }
        changed
    }

    fn visit(&mut self, v: usize, parent: u32, timer: &mut u32, st: &[u8]) {
        *timer += 1;
        self.disc[v] = *timer;
        self.low[v] = *timer;
        self.wc[v] = (st[v] == 2) as u32;
        self.sep[v] = 0;
        self.parts[v] = 0;
        self.parent[v] = parent;
        self.it[v] = 0;
        self.stack.push(v as u32);
        self.tree.push(v as u32);
    }
}

// ---------------------------------------------------------------------------
// The game

struct KGame {
    w: usize,
    h: usize,
    /// 0 empty, `BLACK`, `DOT`.
    st: Vec<u8>,
    /// The number on a cell, 0 for none.
    num: Vec<u16>,
    sol: Vec<u8>,
    clues: usize,
    /// Pairs of black cells touching by a side.
    pairs: usize,
    /// Numbers whose view is wrong.
    bad: usize,
    /// Whether the whites are connected; only meaningful when `pairs` and `bad` are 0.
    conn: bool,
    /// Several moves are being applied: the counters are made again after the last.
    batch: bool,
    /// The state the current drag paints, and the one it replaces (`NO_STROKE`: any).
    to: u8,
    from: u8,
    cursor: Cursor,
}

enum KMove {
    Set(u32, u8),
    All(Vec<u8>),
}

const DIRS: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

impl KGame {
    fn recount(&mut self) {
        let lens = view_lens(self.w, self.h, &self.st);
        self.bad = (0..self.st.len()).filter(|&i| self.num[i] > 0 && lens[i] != self.num[i]).count();
        self.pairs = count_pairs(self.w, self.h, &self.st);
        self.conn = self.pairs == 0 && self.bad == 0 && connected(self.w, self.h, &self.st);
    }

    fn view(&self, x: usize, y: usize) -> usize {
        let (w, h, st) = (self.w, self.h, &self.st);
        let (mut a, mut b) = (x, x);
        while a > 0 && st[y * w + a - 1] != BLACK {
            a -= 1;
        }
        while b + 1 < w && st[y * w + b + 1] != BLACK {
            b += 1;
        }
        let (mut c, mut d) = (y, y);
        while c > 0 && st[(c - 1) * w + x] != BLACK {
            c -= 1;
        }
        while d + 1 < h && st[(d + 1) * w + x] != BLACK {
            d += 1;
        }
        b - a + d - c + 1
    }

    /// Wrong numbers among those that see cell (x, y) (or would, were it white).
    fn bad_around(&self, x: usize, y: usize) -> usize {
        let mut n = 0;
        for (dx, dy) in DIRS {
            let (mut cx, mut cy) = (x as isize + dx, y as isize + dy);
            while cx >= 0 && cy >= 0 && (cx as usize) < self.w && (cy as usize) < self.h {
                let i = cy as usize * self.w + cx as usize;
                if self.st[i] == BLACK {
                    break;
                }
                if self.num[i] > 0 && self.view(cx as usize, cy as usize) != self.num[i] as usize {
                    n += 1;
                }
                cx += dx;
                cy += dy;
            }
        }
        n
    }

    fn paint(&self, x: f32, y: f32) -> Act<KMove> {
        cell_at(x, y, self.w, self.h).map_or(Act::None, |i| self.paint_cell(i))
    }

    fn paint_cell(&self, i: usize) -> Act<KMove> {
        let cur = self.st[i];
        if self.to == NO_STROKE || self.num[i] > 0 || cur == self.to || (self.from != NO_STROKE && cur != self.from) {
            return Act::None;
        }
        Act::Move(KMove::Set(i as u32, self.to))
    }

    /// A press on cell `i`: picks what a drag goes on painting.
    fn click(&mut self, i: usize, button: Button) -> Act<KMove> {
        let cur = self.st[i];
        (self.to, self.from) = match button {
            Button::Left if cur == BLACK => (0, BLACK),
            Button::Left => (BLACK, NO_STROKE),
            Button::Right if cur == DOT => (0, DOT),
            Button::Right => (DOT, NO_STROKE),
            Button::Middle => (NO_STROKE, NO_STROKE),
        };
        self.paint_cell(i)
    }

    /// Smallest view the number at (x, y) can still have: its own cell plus the cells that are surely white.
    fn min_view(&self, x: usize, y: usize) -> usize {
        let mut n = 1;
        for (dx, dy) in DIRS {
            let (mut cx, mut cy) = (x as isize + dx, y as isize + dy);
            while cx >= 0 && cy >= 0 && (cx as usize) < self.w && (cy as usize) < self.h {
                let i = cy as usize * self.w + cx as usize;
                if self.st[i] != DOT && self.num[i] == 0 {
                    break;
                }
                n += 1;
                cx += dx;
                cy += dy;
            }
        }
        n
    }
}

impl Rules for KGame {
    type Move = KMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &KMove) -> Option<String> {
        let KMove::Set(i, v) = *mv else { return None };
        let what = match v {
            BLACK => "black",
            DOT => "dot",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<KMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                if cell.is_none() {
                    self.to = NO_STROKE;
                }
                cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
            }
            Input::Drag { x, y, .. } => self.paint(x, y),
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: KMove) -> KMove {
        match mv {
            KMove::Set(i, new) => {
                let i = i as usize;
                let old = self.st[i];
                if (old == BLACK) != (new == BLACK) && !self.batch {
                    let (x, y) = (i % self.w, i / self.w);
                    let touching = (x > 0 && self.st[i - 1] == BLACK) as usize
                        + (x + 1 < self.w && self.st[i + 1] == BLACK) as usize
                        + (y > 0 && self.st[i - self.w] == BLACK) as usize
                        + (y + 1 < self.h && self.st[i + self.w] == BLACK) as usize;
                    let before = self.bad_around(x, y);
                    self.st[i] = new;
                    let after = self.bad_around(x, y);
                    self.bad = self.bad + after - before;
                    if new == BLACK {
                        self.pairs += touching;
                    } else {
                        self.pairs -= touching;
                    }
                    self.conn = self.pairs == 0 && self.bad == 0 && connected(self.w, self.h, &self.st);
                } else {
                    self.st[i] = new;
                }
                KMove::Set(i as u32, old)
            }
            KMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                KMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.pairs == 0 && self.bad == 0 && self.conn
    }

    fn solve_move(&self) -> KMove {
        KMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<KMove>> {
        crate::game::cell_steps(
            &self.st,
            |i, s| crate::game::mark(self.sol[i] == BLACK, s, BLACK, 0),
            |i, v| KMove::Set(i as u32, v),
        )
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
        if !on {
            self.recount();
        }
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} numbers right", self.clues - self.bad, self.clues);
        if self.pairs > 0 {
            s.push_str(&format!(", {} touching black pair{}", self.pairs, if self.pairs == 1 { "" } else { "s" }));
        } else if self.bad == 0 && !self.conn {
            s.push_str(", white cells are not connected");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let touching = |x: usize, y: usize| {
            let i = y * w + x;
            (x > 0 && self.st[i - 1] == BLACK)
                || (x + 1 < w && self.st[i + 1] == BLACK)
                || (y > 0 && self.st[i - w] == BLACK)
                || (y + 1 < h && self.st[i + w] == BLACK)
        };
        let fill = |x: usize, y: usize| -> u32 {
            let i = y * w + x;
            if self.st[i] == BLACK {
                if s == 1 && touching(x, y) { t.err } else { t.ink }
            } else if s == 1 && self.num[i] > 0 {
                t.given
            } else {
                t.cell
            }
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = fill(x, y);
                let start = x;
                x += s;
                while x < x1 && fill(x, y) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
        }
        if s == 1 && v.scale >= 4.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    if self.st[y * w + x] == DOT {
                        c.disc(x as f32 + 0.5, y as f32 + 0.5, 0.1, t.accent);
                    }
                }
            }
        }
        if s == 1 && v.scale >= 9.0 {
            let (vw, vh) = (x1 - x0, y1 - y0);
            // Run lengths for the visible window, found by walking out to the nearest black cells.
            let mut hl = vec![0u16; vw * vh];
            let mut vl = vec![0u16; vw * vh];
            for y in y0..y1 {
                let mut x = x0;
                while x > 0 && self.st[y * w + x - 1] != BLACK {
                    x -= 1;
                }
                while x < x1 {
                    if self.st[y * w + x] == BLACK {
                        x += 1;
                        continue;
                    }
                    let a = x;
                    while x < w && self.st[y * w + x] != BLACK {
                        x += 1;
                    }
                    for k in a.max(x0)..x.min(x1) {
                        hl[(y - y0) * vw + k - x0] = (x - a) as u16;
                    }
                }
            }
            for x in x0..x1 {
                let mut y = y0;
                while y > 0 && self.st[(y - 1) * w + x] != BLACK {
                    y -= 1;
                }
                while y < y1 {
                    if self.st[y * w + x] == BLACK {
                        y += 1;
                        continue;
                    }
                    let a = y;
                    while y < h && self.st[y * w + x] != BLACK {
                        y += 1;
                    }
                    for k in a.max(y0)..y.min(y1) {
                        vl[(k - y0) * vw + x - x0] = (y - a) as u16;
                    }
                }
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let n = self.num[i] as usize;
                    if n == 0 {
                        continue;
                    }
                    let k = (y - y0) * vw + x - x0;
                    let view = (hl[k] + vl[k]) as usize - 1;
                    let colour = if view == n {
                        t.good
                    } else if view < n || self.min_view(x, y) > n {
                        t.err
                    } else {
                        t.ink
                    };
                    let size = match n {
                        0..=9 => 0.6,
                        10..=99 => 0.55,
                        100..=999 => 0.45,
                        _ => 0.36,
                    };
                    c.num(x as f32 + 0.5, y as f32 + 0.5, size, colour, n as u64);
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

    fn make_desc(id_params: &str, seed: &str) -> Vec<u8> {
        crate::generate("kurodoko", id_params, seed).unwrap()
    }

    fn numbers(desc: &[u8]) -> (usize, usize, Vec<u8>, Vec<u16>) {
        let (w, h, sol, clue) = parse(desc).unwrap();
        let lens = view_lens(w, h, &sol);
        let num = (0..w * h).map(|i| if clue[i] { lens[i] } else { 0 }).collect();
        (w, h, sol, num)
    }

    /// Independent count of boards that satisfy the rules and the numbers.
    fn count_solutions(w: usize, h: usize, num: &[u16]) -> usize {
        fn go(i: usize, w: usize, h: usize, num: &[u16], st: &mut Vec<u8>) -> usize {
            if i == w * h {
                let lens = view_lens(w, h, st);
                let ok = (0..w * h).all(|j| num[j] == 0 || lens[j] == num[j]);
                return (ok && connected(w, h, st)) as usize;
            }
            let mut total = go(i + 1, w, h, num, st);
            let (x, y) = (i % w, i / w);
            if num[i] == 0 && !(x > 0 && st[i - 1] == BLACK) && !(y > 0 && st[i - w] == BLACK) {
                st[i] = BLACK;
                total += go(i + 1, w, h, num, st);
                st[i] = 0;
            }
            total
        }
        go(0, w, h, num, &mut vec![0; w * h])
    }

    #[test]
    fn generated_boards_obey_the_rules() {
        for (w, h) in [(3, 3), (4, 7), (7, 7), (12, 12), (20, 15), (60, 40)] {
            for seed in ["a", "b", "c", "d"] {
                let desc = make_desc(&format!("w={w},h={h}"), seed);
                let (w, h, sol, num) = numbers(&desc);
                assert_eq!(count_pairs(w, h, &sol), 0);
                assert!(connected(w, h, &sol));
                assert!(sol.contains(&BLACK));
                let lens = view_lens(w, h, &sol);
                for i in 0..w * h {
                    if num[i] > 0 {
                        assert_eq!(num[i], lens[i]);
                        assert_ne!(sol[i], BLACK);
                    }
                }
            }
        }
    }

    #[test]
    fn small_boards_have_exactly_one_solution() {
        for (w, h) in [(3, 3), (3, 5), (4, 4), (5, 4), (5, 5), (6, 5), (6, 6), (7, 7)] {
            for seed in ["a", "b", "c"] {
                if w * h >= 49 && seed != "a" {
                    continue;
                }
                let desc = make_desc(&format!("w={w},h={h}"), seed);
                let (w, h, _, num) = numbers(&desc);
                assert_eq!(count_solutions(w, h, &num), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn unique_small_boards_have_exactly_one_solution() {
        for (w, h) in [(3, 3), (3, 10), (4, 7), (5, 5), (6, 5), (5, 6)] {
            for seed in 0..25 {
                // The setting as a player gets it.
                let desc = make_desc(&format!("w={w},h={h},unique=on"), &format!("u{seed}"));
                assert_eq!(count_solutions(w, h, &numbers(&desc).3), 1, "{w}x{h} seed {seed}");
                // The maker of boards above the limit, at a size that can be counted.
                let mut rng = Rng::new(seed);
                let sol = gen_blacks(w, h, &mut rng);
                let num = unique_clues(w, h, &sol, view_lens(w, h, &sol), &mut rng);
                assert_eq!(count_solutions(w, h, &num), 1, "{w}x{h} queue solver, seed {seed}");
            }
        }
    }

    #[test]
    fn unique_boards_above_the_limit_are_proved() {
        for (w, h) in [(41, 40), (100, 70), (3, 600), (900, 3)] {
            for seed in ["a", "b", "c"] {
                let desc = make_desc(&format!("w={w},h={h},unique=on"), seed);
                let (w, h, sol, num) = numbers(&desc);
                assert_eq!(count_pairs(w, h, &sol), 0);
                assert!(connected(w, h, &sol));
                // The whole-board solver, which did not make the board.
                let list: Vec<u32> = (0..(w * h) as u32).collect();
                assert!(solve(w, h, &num, &list), "{w}x{h} seed {seed}");
                let shown = num.iter().filter(|&&v| v > 0).count();
                assert!(shown * 100 < 45 * sol.iter().filter(|&&v| v != BLACK).count(), "{w}x{h}: {shown}");
            }
        }
    }

    #[test]
    fn largest_unique_preset_generates_quickly() {
        let (desc, done) = crate::work::counted(|| make_desc("w=600,h=400,unique=on", "big"));
        assert!(numbers(&desc).3.iter().any(|&v| v > 0));
        crate::work::within(done, 500, 600 * 400);
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in [
            ("", "s1", 0x8DEA_C415u32),
            ("w=5,h=5", "s2", 0x2A58_3363),
            ("w=12,h=12", "s3", 0x430D_AC21),
            ("w=40,h=40", "s4", 0xF5F0_A1FC),
            ("w=41,h=40", "s5", 0xDD29_8207),
            ("w=100,h=70", "s6", 0xF2EB_244F),
            ("w=600,h=400", "s7", 0xA915_B1C6),
        ] {
            let hash = |params: &str| {
                let d = make_desc(params, seed);
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            let off = if params.is_empty() { "unique=off".into() } else { format!("{params},unique=off") };
            assert_eq!(hash(&off), before, "{off}");
        }
    }

    #[test]
    fn solver_decides_pruned_boards() {
        let desc = make_desc("w=12,h=12", "s");
        let (w, h, _, num) = numbers(&desc);
        let list: Vec<u32> = (0..(w * h) as u32).collect();
        assert!(solve(w, h, &num, &list));
    }

    fn click(game: &mut dyn Game, x: usize, y: usize, button: Button) -> bool {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let a = game.input(&Input::Down { x: fx, y: fy, button });
        game.input(&Input::Up { x: fx, y: fy, button });
        a
    }

    #[test]
    fn clicking_the_solution_wins() {
        for params in ["w=7,h=7", "w=20,h=15", "w=40,h=30"] {
            let desc = make_desc(params, "play");
            let (w, h, sol, num) = numbers(&desc);
            let mut game = crate::load("kurodoko", &desc).unwrap();
            assert!(!game.solved());
            for (i, _) in num.iter().enumerate().filter(|(_, v)| **v > 0) {
                {
                    assert!(!click(&mut *game, i % w, i / w, Button::Left), "numbered cell blackened");
                }
            }
            let blacks: Vec<usize> = (0..w * h).filter(|&i| sol[i] == BLACK).collect();
            for (k, &i) in blacks.iter().enumerate() {
                assert!(!game.solved());
                assert!(click(&mut *game, i % w, i / w, Button::Left));
                if k + 1 < blacks.len() && w * h <= PRUNE_LIMIT {
                    assert!(!game.solved(), "solved with {k} of {} blacks", blacks.len());
                }
            }
            assert!(game.solved(), "{params}");
            assert!(game.status().starts_with(&format!("{0} of {0}", game.status().split(' ').next().unwrap())));
            // Undo one click, then a dot and a drag do not break anything.
            assert!(game.undo());
            assert!(!game.solved());
            assert!(game.redo());
            assert!(game.solved());
            let free = (0..w * h).find(|&i| sol[i] != BLACK && num[i] == 0);
            if let Some(i) = free {
                assert!(click(&mut *game, i % w, i / w, Button::Right));
                assert!(game.solved());
            }
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = make_desc("", "keys");
        let (w, _, sol, _) = numbers(&desc);
        let mut game = crate::load("kurodoko", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..sol.len()).filter(|&i| sol[i] == BLACK) {
            assert!(!game.solved());
            press_at(&mut *game, w, &mut at, i, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn counters_agree_with_recounting_after_random_play() {
        let desc = make_desc("w=12,h=12", "fuzz");
        let (w, h, _, _) = numbers(&desc);
        let mut game = crate::load("kurodoko", &desc).unwrap();
        let mut rng = Rng::new(7);
        for _ in 0..400 {
            let (x, y) = (rng.below(w), rng.below(h));
            click(&mut *game, x, y, if rng.below(4) == 0 { Button::Right } else { Button::Left });
        }
        let status = game.status();
        // Replay the same state through a fresh load by restart + recount is not possible;
        // check against the solve/undo round trip instead.
        let before = game.status();
        let moves = game.epoch();
        game.solve();
        for _ in moves..game.epoch() {
            game.undo();
        }
        assert_eq!(game.status(), before);
        assert_eq!(status, before);
    }

    #[test]
    fn largest_preset_generates_quickly() {
        let (desc, done) = crate::work::counted(|| make_desc("w=600,h=400", "big"));
        let (w, h, sol, num) = numbers(&desc);
        assert_eq!(count_pairs(w, h, &sol), 0);
        assert!(connected(w, h, &sol));
        assert!(num.iter().any(|&v| v > 0));
        crate::work::within(done, 2, 600 * 400);
    }
}
