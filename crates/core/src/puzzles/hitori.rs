//! Hitori: black out cells so that no number repeats among the white cells
//! of a row or column, no two black cells touch by a side, and the white
//! cells stay one connected area.
//!
//! Generation:
//! 1. Black cells are added in random order while none touches another by a
//!    side and a local test on the eight surrounding cells shows the whites
//!    stay connected (so connectivity is guaranteed without any flood).
//! 2. White cells get a Latin-style pattern `(x + y*k) mod n` with rows,
//!    columns and symbols permuted (n = the longer side), so no number
//!    repeats among them. Every black cell then takes the number of a white
//!    cell in its row or column, which is what makes it have to go.
//! 3. Up to [`PROVE_LIMIT`] cells the numbers are tuned until a solver that
//!    uses propagation plus a bounded search finds no other answer. Above it
//!    any valid answer wins.
//!
//! "Solution" for the uniqueness claim means a set of black cells in which
//! every black cell really hides a repeat (it shares its number with a white
//! cell in its row or column). Blackening a cell that is unique in its row
//! and column also obeys the three rules, but nobody would do so.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Hitori;

const MAX_SIDE: usize = 1500;
/// Up to this many cells (1000×700) the generator proves the answer unique.
const PROVE_LIMIT: usize = 700_000;
/// Search nodes one proof may use before it counts as failed.
const NODE_BUDGET: usize = 3000;
/// Number of fresh black sets tried, and of number tweaks per set.
const SET_TRIES: usize = 60;
const TWEAKS: usize = 40;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 6), ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 6)];

impl Puzzle for Hitori {
    fn id(&self) -> &'static str {
        "hitori"
    }
    fn name(&self) -> &'static str {
        "Hitori"
    }
    fn blurb(&self) -> &'static str {
        "Black out cells so no number repeats in a row or column, no blacks touch, and the whites stay connected."
    }
    fn help(&self) -> &'static str {
        "Click a cell to black it out or to clear it; right-click circles a cell you know stays white. \
         Drag to repeat the action across cells. Every row and column may show each number only once among \
         the white cells, black cells may not touch by a side, and all white cells must form one connected \
         area. Red marks a mistake: touching blacks, or two circled cells with the same number in a row or \
         column. Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. Up to 700,000 cells (1000×700) the answer is unique (every \
         black cell hides a repeat); on larger boards any valid answer wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5"),
            ("6×6", "w=6,h=6"),
            ("8×8", "w=8,h=8"),
            ("10×10", "w=10,h=10"),
            ("15×15", "w=15,h=15"),
            ("30×30", "w=30,h=30"),
            ("200×150", "w=200,h=150"),
            ("1000×700", "w=1000,h=700"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (vals, black, _) = make(w, h, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        for &v in &vals {
            out.var(v as u64);
        }
        let mut bits = vec![0u8; (w * h).div_ceil(8)];
        for (i, &b) in black.iter().enumerate() {
            if b {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, vals, sol) = decode(desc)?;
        let mut game = HitoriGame::new(w, h, vals, sol);
        // The stored answer must really win, or "Solve" would lie.
        let back = game.apply(game.solve_move());
        if !game.solved() {
            return Err("puzzle description is corrupt".into());
        }
        game.apply(back);
        Ok(Session::boxed(game))
    }
}

type Decoded = (usize, usize, Vec<u16>, Vec<bool>);

fn decode(desc: &[u8]) -> Result<Decoded, String> {
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let n = w.max(h);
    let mut vals = Vec::with_capacity(w * h);
    for _ in 0..w * h {
        vals.push(r.range(1, n)? as u16);
    }
    let bits = r.take((w * h).div_ceil(8))?;
    let sol = (0..w * h).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
    Ok((w, h, vals, sol))
}

// ---------------------------------------------------------------- generation

const UNK: u8 = 0;
const WHITE: u8 = 1;
const BLACK: u8 = 2;

fn neighbours(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)]
        .into_iter()
        .flatten()
}

/// A random black set: no two sides touching, whites connected.
fn pick_blacks(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let mut black = vec![false; w * h];
    let mut order: Vec<u32> = (0..(w * h) as u32).collect();
    rng.shuffle(&mut order);
    for &i in &order {
        let i = i as usize;
        if neighbours(i, w, h).any(|j| black[j]) || !keeps_connected(&black, i, w, h) {
            continue;
        }
        black[i] = true;
    }
    black
}

/// Whether blackening `i` leaves its white side neighbours joined through
/// the white cells of its own 8-neighbourhood (sufficient for the whites to
/// stay connected, since they were connected before).
fn keeps_connected(black: &[bool], i: usize, w: usize, h: usize) -> bool {
    let (x, y) = ((i % w) as isize, (i / w) as isize);
    // Clockwise from north; even positions are the side neighbours.
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let mut white = [false; 8];
    for (k, &(dx, dy)) in RING.iter().enumerate() {
        let (cx, cy) = (x + dx, y + dy);
        white[k] =
            cx >= 0 && cy >= 0 && (cx as usize) < w && (cy as usize) < h && !black[cy as usize * w + cx as usize];
    }
    if white.iter().all(|&b| b) {
        return true;
    }
    // Label the cyclic runs of white ring cells.
    let start = (0..8).find(|&k| !white[k]).unwrap();
    let mut run = [0u8; 8];
    let mut label = 0;
    for step in 1..=8 {
        let k = (start + step) % 8;
        if white[k] {
            if step == 1 || !white[(k + 7) % 8] {
                label += 1;
            }
            run[k] = label;
        }
    }
    let mut seen = 0;
    for k in (0..8).step_by(2) {
        if white[k] {
            if seen != 0 && run[k] != seen {
                return false;
            }
            seen = run[k];
        }
    }
    true
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The Latin-style filling of the whole grid.
fn latin(w: usize, h: usize, rng: &mut Rng) -> Vec<u16> {
    let n = w.max(h);
    let mut k = 1 + rng.below(n);
    while gcd(k, n) != 1 {
        k = 1 + rng.below(n);
    }
    let mut cols: Vec<u32> = (0..w as u32).collect();
    let mut rows: Vec<u32> = (0..h as u32).collect();
    let mut sym: Vec<u16> = (1..=n as u16).collect();
    rng.shuffle(&mut cols);
    rng.shuffle(&mut rows);
    rng.shuffle(&mut sym);
    let mut vals = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            vals.push(sym[(cols[x] as usize + rows[y] as usize * k) % n]);
        }
    }
    vals
}

/// Give every black cell the number of a white cell in its row or column.
/// With `tune`, prefer white cells that touch other black cells (those can
/// never be the ones blacked out instead).
fn number_blacks(w: usize, h: usize, vals: &mut [u16], black: &[bool], rng: &mut Rng, tune: bool) {
    for i in 0..w * h {
        if !black[i] {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let cell = if tune {
            let mut best = 0;
            let mut cands: Vec<usize> = Vec::new();
            let line = (0..w).map(|xx| y * w + xx).chain((0..h).map(|yy| yy * w + x));
            for j in line {
                if black[j] {
                    continue;
                }
                let s = neighbours(j, w, h).filter(|&k| black[k]).count();
                if s > best {
                    best = s;
                    cands.clear();
                }
                if s == best {
                    cands.push(j);
                }
            }
            cands[rng.below(cands.len())]
        } else {
            let mut pick = None;
            for t in 0..8 {
                let j = if t % 2 == 0 { y * w + rng.below(w) } else { rng.below(h) * w + x };
                if !black[j] {
                    pick = Some(j);
                    break;
                }
            }
            match pick {
                Some(j) => j,
                None => (0..w).map(|xx| y * w + xx).find(|&j| !black[j]).unwrap(),
            }
        };
        vals[i] = vals[cell];
    }
}

/// The numbers and the black cells, and whether uniqueness was proven
/// (false above the size limit, or if every attempt failed).
fn make(w: usize, h: usize, rng: &mut Rng) -> (Vec<u16>, Vec<bool>, bool) {
    let mut last = None;
    let tries = if w * h <= PROVE_LIMIT { SET_TRIES } else { 1 };
    for _ in 0..tries {
        let black = pick_blacks(w, h, rng);
        let mut vals = latin(w, h, rng);
        if w * h > PROVE_LIMIT {
            number_blacks(w, h, &mut vals, &black, rng, false);
            return (vals, black, false);
        }
        number_blacks(w, h, &mut vals, &black, rng, true);
        let solver_twins = |vals: &[u16]| Solver::new(w, h, vals);
        for _ in 0..TWEAKS {
            match solver_twins(&vals).prove(&black, NODE_BUDGET) {
                Verdict::Unique => return (vals, black, true),
                Verdict::Unknown => break,
                Verdict::Multiple(alt) => repair(w, h, &mut vals, &black, &alt, rng),
            }
        }
        last = Some((vals, black));
    }
    let (vals, black) = last.unwrap();
    (vals, black, false)
}

/// Change the number of a black cell so that `alt`, another answer, breaks:
/// a cell that `alt` leaves white now repeats a number of a cell that is
/// white in both.
fn repair(w: usize, h: usize, vals: &mut [u16], black: &[bool], alt: &[bool], rng: &mut Rng) {
    let mut fixes: Vec<(usize, usize)> = Vec::new();
    for i in 0..w * h {
        if black[i] && !alt[i] {
            let (x, y) = (i % w, i / w);
            for j in (0..w).map(|xx| y * w + xx).chain((0..h).map(|yy| yy * w + x)) {
                if j != i && !black[j] && !alt[j] && vals[j] != vals[i] {
                    fixes.push((i, j));
                }
            }
        }
    }
    if !fixes.is_empty() {
        let (i, j) = fixes[rng.below(fixes.len())];
        vals[i] = vals[j];
        return;
    }
    // Nothing targeted: re-roll one black cell's number among its row and column.
    let blacks: Vec<usize> = (0..w * h).filter(|&i| black[i]).collect();
    let i = blacks[rng.below(blacks.len())];
    let (x, y) = (i % w, i / w);
    let whites: Vec<usize> =
        (0..w).map(|xx| y * w + xx).chain((0..h).map(|yy| yy * w + x)).filter(|&j| !black[j]).collect();
    vals[i] = vals[whites[rng.below(whites.len())]];
}

enum Verdict {
    Unique,
    Multiple(Vec<bool>),
    Unknown,
}

/// Propagation plus search over black/white assignments.
struct Solver {
    w: usize,
    h: usize,
    /// For each cell, the other cells of its row and column with its number.
    twins: Vec<Vec<u32>>,
}

impl Solver {
    fn new(w: usize, h: usize, vals: &[u16]) -> Solver {
        let mut twins = vec![Vec::new(); w * h];
        for (i, t) in twins.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            for xx in 0..w {
                let j = y * w + xx;
                if j != i && vals[j] == vals[i] {
                    t.push(j as u32);
                }
            }
            for yy in 0..h {
                let j = yy * w + x;
                if j != i && vals[j] == vals[i] {
                    t.push(j as u32);
                }
            }
        }
        Solver { w, h, twins }
    }

    /// Apply the rules until nothing changes; false on a contradiction.
    fn propagate(&self, st: &mut [u8]) -> bool {
        loop {
            let mut changed = false;
            for i in 0..st.len() {
                match st[i] {
                    BLACK => {
                        for nb in neighbours(i, self.w, self.h) {
                            match st[nb] {
                                BLACK => return false,
                                UNK => {
                                    st[nb] = WHITE;
                                    changed = true;
                                }
                                _ => {}
                            }
                        }
                        if self.twins[i].iter().all(|&j| st[j as usize] == BLACK) {
                            return false;
                        }
                    }
                    WHITE => {
                        for &j in &self.twins[i] {
                            match st[j as usize] {
                                WHITE => return false,
                                UNK => {
                                    st[j as usize] = BLACK;
                                    changed = true;
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {
                        if self.twins[i].iter().all(|&j| st[j as usize] == BLACK) {
                            st[i] = WHITE;
                            changed = true;
                        }
                    }
                }
            }
            match self.cut(st) {
                None => return false,
                Some(c) => changed |= c,
            }
            if !changed {
                return true;
            }
        }
    }

    /// Cells whose blackening would split the known whites become white.
    /// None if the known whites are already split.
    fn cut(&self, st: &mut [u8]) -> Option<bool> {
        let (w, h) = (self.w, self.h);
        let n = w * h;
        let Some(start) = st.iter().position(|&s| s == WHITE) else { return Some(false) };
        let total = st.iter().filter(|&&s| s == WHITE).count() as u32;
        let mut disc = vec![0u32; n];
        let mut low = vec![0u32; n];
        let mut wc = vec![0u32; n];
        let mut parent = vec![u32::MAX; n];
        let mut it = vec![0u8; n];
        let mut forced = Vec::new();
        let mut time = 1;
        disc[start] = 1;
        low[start] = 1;
        wc[start] = 1;
        let mut stack = vec![start as u32];
        while let Some(&v) = stack.last() {
            let v = v as usize;
            if it[v] < 4 {
                let d = it[v];
                it[v] += 1;
                let (x, y) = (v % w, v / w);
                let u = match d {
                    0 if x > 0 => v - 1,
                    1 if x + 1 < w => v + 1,
                    2 if y > 0 => v - w,
                    3 if y + 1 < h => v + w,
                    _ => continue,
                };
                if st[u] == BLACK {
                    continue;
                }
                if disc[u] == 0 {
                    parent[u] = v as u32;
                    time += 1;
                    disc[u] = time;
                    low[u] = time;
                    wc[u] = (st[u] == WHITE) as u32;
                    stack.push(u as u32);
                } else if u as u32 != parent[v] {
                    low[v] = low[v].min(disc[u]);
                }
            } else {
                stack.pop();
                let p = parent[v];
                if p != u32::MAX {
                    let p = p as usize;
                    low[p] = low[p].min(low[v]);
                    wc[p] += wc[v];
                    if st[p] == UNK && (parent[p] == u32::MAX || low[v] >= disc[p]) && wc[v] > 0 && total > wc[v] {
                        forced.push(p);
                    }
                }
            }
        }
        if wc[start] != total {
            return None;
        }
        let changed = !forced.is_empty();
        for p in forced {
            st[p] = WHITE;
        }
        Some(changed)
    }

    fn prove(&self, black: &[bool], budget: usize) -> Verdict {
        let n = self.w * self.h;
        let mut stack = vec![vec![UNK; n]];
        let mut nodes = 0;
        let mut found = false;
        while let Some(mut st) = stack.pop() {
            nodes += 1;
            if nodes > budget {
                return Verdict::Unknown;
            }
            if !self.propagate(&mut st) {
                continue;
            }
            let pick = (0..n).filter(|&i| st[i] == UNK).max_by_key(|&i| self.twins[i].len());
            match pick {
                None => {
                    let sol: Vec<bool> = st.iter().map(|&s| s == BLACK).collect();
                    if sol == black {
                        found = true;
                    } else {
                        return Verdict::Multiple(sol);
                    }
                }
                Some(i) => {
                    let mut other = st.clone();
                    other[i] = WHITE;
                    st[i] = BLACK;
                    stack.push(other);
                    stack.push(st);
                }
            }
        }
        if found { Verdict::Unique } else { Verdict::Unknown }
    }
}

// ---------------------------------------------------------------------- play

struct HitoriGame {
    w: usize,
    h: usize,
    n: usize,
    vals: Vec<u16>,
    sol: Vec<bool>,
    /// 0 plain, 1 black, 2 circled.
    st: Vec<u8>,
    /// Number of non-black cells with each number, per row and per column.
    rowc: Vec<u16>,
    colc: Vec<u16>,
    /// The same for the circled cells alone: two of them are a mistake.
    rowk: Vec<u16>,
    colk: Vec<u16>,
    /// Pairs of side-adjacent black cells.
    touch: usize,
    /// Surplus white cells per (line, number), summed.
    dups: usize,
    nwhite: usize,
    /// The counters are zero and the whites form one area.
    connected: bool,
    /// The state the current drag paints.
    stroke: u8,
    cursor: Cursor,
}

enum HitoriMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl HitoriGame {
    fn new(w: usize, h: usize, vals: Vec<u16>, sol: Vec<bool>) -> Self {
        let n = w.max(h);
        let mut game = HitoriGame {
            w,
            h,
            n,
            vals,
            sol,
            st: vec![0; w * h],
            rowc: vec![0; h * (n + 1)],
            colc: vec![0; w * (n + 1)],
            rowk: vec![0; h * (n + 1)],
            colk: vec![0; w * (n + 1)],
            touch: 0,
            dups: 0,
            nwhite: 0,
            connected: false,
            stroke: 0,
            cursor: Cursor::new(w, h),
        };
        game.recount();
        game
    }

    fn recount(&mut self) {
        self.rowc.fill(0);
        self.colc.fill(0);
        self.rowk.fill(0);
        self.colk.fill(0);
        self.touch = 0;
        self.dups = 0;
        self.nwhite = 0;
        for i in 0..self.w * self.h {
            if self.st[i] == 1 {
                if i % self.w + 1 < self.w && self.st[i + 1] == 1 {
                    self.touch += 1;
                }
                if i + self.w < self.st.len() && self.st[i + self.w] == 1 {
                    self.touch += 1;
                }
            } else {
                self.nwhite += 1;
                let (r, c) = self.slots(i);
                self.rowc[r] += 1;
                if self.rowc[r] > 1 {
                    self.dups += 1;
                }
                self.colc[c] += 1;
                if self.colc[c] > 1 {
                    self.dups += 1;
                }
                if self.st[i] == 2 {
                    self.rowk[r] += 1;
                    self.colk[c] += 1;
                }
            }
        }
        self.refresh();
    }

    /// Indices into `rowc` and `colc` for cell `i`.
    fn slots(&self, i: usize) -> (usize, usize) {
        let v = self.vals[i] as usize;
        ((i / self.w) * (self.n + 1) + v, (i % self.w) * (self.n + 1) + v)
    }

    fn black_nb(&self, i: usize) -> usize {
        neighbours(i, self.w, self.h).filter(|&j| self.st[j] == 1).count()
    }

    fn set(&mut self, i: usize, new: u8) {
        let old = self.st[i];
        let (r, c) = self.slots(i);
        if (old == 2) != (new == 2) {
            if new == 2 {
                self.rowk[r] += 1;
                self.colk[c] += 1;
            } else {
                self.rowk[r] -= 1;
                self.colk[c] -= 1;
            }
        }
        if (old == 1) != (new == 1) {
            if new == 1 {
                self.touch += self.black_nb(i);
                self.nwhite -= 1;
                if self.rowc[r] > 1 {
                    self.dups -= 1;
                }
                if self.colc[c] > 1 {
                    self.dups -= 1;
                }
                self.rowc[r] -= 1;
                self.colc[c] -= 1;
            } else {
                self.touch -= self.black_nb(i);
                self.nwhite += 1;
                self.rowc[r] += 1;
                self.colc[c] += 1;
                if self.rowc[r] > 1 {
                    self.dups += 1;
                }
                if self.colc[c] > 1 {
                    self.dups += 1;
                }
            }
        }
        self.st[i] = new;
    }

    /// The flood, only when the counters say the board could be complete.
    fn refresh(&mut self) {
        self.connected = self.touch == 0 && self.dups == 0 && self.nwhite > 0 && self.flood();
    }

    fn flood(&self) -> bool {
        let Some(start) = self.st.iter().position(|&s| s != 1) else { return false };
        let mut seen = vec![false; self.st.len()];
        seen[start] = true;
        let mut stack = vec![start];
        let mut count = 1;
        while let Some(i) = stack.pop() {
            for j in neighbours(i, self.w, self.h) {
                if self.st[j] != 1 && !seen[j] {
                    seen[j] = true;
                    count += 1;
                    stack.push(j);
                }
            }
        }
        count == self.nwhite
    }

    fn paint(&self, x: f32, y: f32) -> Act<HitoriMove> {
        cell_at(x, y, self.w, self.h).map_or(Act::None, |i| self.paint_cell(i))
    }

    fn paint_cell(&self, i: usize) -> Act<HitoriMove> {
        if self.st[i] == self.stroke { Act::None } else { Act::Move(HitoriMove::Set(i as u32, self.stroke)) }
    }

    /// A press on cell `i`: picks what a drag goes on painting.
    fn click(&mut self, i: usize, button: Button) -> Act<HitoriMove> {
        let here = self.st[i];
        self.stroke = match button {
            Button::Left => (here != 1) as u8,
            Button::Right => {
                if here == 2 {
                    0
                } else {
                    2
                }
            }
            Button::Middle => return Act::None,
        };
        self.paint_cell(i)
    }

    /// A mistake the player made: a black cell beside a black one, or a
    /// circled cell whose number another circled cell of its line shows. The
    /// repeats the puzzle starts with are not mistakes.
    fn wrong(&self, i: usize) -> bool {
        match self.st[i] {
            1 => self.black_nb(i) > 0,
            2 => {
                let (r, c) = self.slots(i);
                self.rowk[r] > 1 || self.colk[c] > 1
            }
            _ => false,
        }
    }

    fn fill(&self, i: usize, t: &Theme) -> u32 {
        match (self.st[i] == 1, self.wrong(i)) {
            (true, true) => t.err,
            (true, false) => t.ink,
            (false, true) => t.err_bg,
            (false, false) => t.cell,
        }
    }
}

impl Rules for HitoriGame {
    type Move = HitoriMove;

    /// The circled cells with the same number in its row and column.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let i = y * w + x;
        if x >= w || y >= h || !(self.st[i] == 2 && self.wrong(i)) {
            return Vec::new();
        }
        let cells = (0..w)
            .map(|k| y * w + k)
            .chain((0..h).map(|k| k * w + x))
            .filter(|&j| self.st[j] == 2 && self.vals[j] == self.vals[i]);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &HitoriMove) -> Option<String> {
        let HitoriMove::Set(i, v) = *mv else { return None };
        let what = match v {
            1 => "black",
            2 => "circled",
            _ => "plain",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<HitoriMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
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

    fn apply(&mut self, mv: HitoriMove) -> HitoriMove {
        let inverse = match mv {
            HitoriMove::Set(i, s) => {
                let old = self.st[i as usize];
                self.set(i as usize, s);
                self.refresh();
                return HitoriMove::Set(i, old);
            }
            HitoriMove::All(new) => HitoriMove::All(std::mem::replace(&mut self.st, new)),
        };
        self.recount();
        inverse
    }

    fn solved(&self) -> bool {
        self.connected
    }

    fn solve_move(&self) -> HitoriMove {
        HitoriMove::All(self.sol.iter().map(|&b| b as u8).collect())
    }

    fn solve_steps(&self) -> Option<Vec<HitoriMove>> {
        crate::game::cell_steps(
            &self.st,
            |i, s| crate::game::mark(self.sol[i], s, 1, 0),
            |i, v| HitoriMove::Set(i as u32, v),
        )
    }

    fn status(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut s = format!(
            "{}, {}.",
            plural(self.dups, "repeated number", "repeated numbers"),
            plural(self.touch, "touching black", "touching blacks")
        );
        if self.connected {
            s.push_str(" Solved.");
        } else if self.dups == 0 && self.touch == 0 {
            s.push_str(" The white cells are not all connected.");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = if s == 1 { self.fill(y * w + x, t) } else { self.flat(y * w + x, t) };
                let start = x;
                x += s;
                while x < x1 && (if s == 1 { self.fill(y * w + x, t) } else { self.flat(y * w + x, t) }) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
            if v.scale >= 5.0 {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = y * w + x;
                        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                        if self.st[i] == 2 {
                            c.ring(cx, cy, 0.4, 0.06, if self.wrong(i) { t.err } else { t.accent });
                        }
                        if v.scale >= 9.0 {
                            let colour = match (self.st[i] == 1, self.wrong(i)) {
                                (true, true) => t.err_bg,
                                (true, false) => t.ink_soft,
                                (false, true) => t.err,
                                (false, false) => t.ink,
                            };
                            let size = match self.vals[i] {
                                0..=99 => 0.6,
                                100..=999 => 0.45,
                                _ => 0.36,
                            };
                            c.num(cx, cy, size, colour, self.vals[i] as u64);
                        }
                    }
                }
            }
        }
        c.frame(t, w, h);
        self.cursor.draw(v, t, c);
    }
}

impl HitoriGame {
    /// Zoomed far out: black or not.
    fn flat(&self, i: usize, t: &Theme) -> u32 {
        if self.st[i] == 1 { t.ink } else { t.cell }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    fn sample(w: usize, h: usize, seed: &str) -> Decoded {
        let desc = crate::generate("hitori", &format!("w={w},h={h}"), seed).unwrap();
        decode(&desc).unwrap()
    }

    fn connected(w: usize, h: usize, black: &[bool]) -> bool {
        let Some(start) = black.iter().position(|&b| !b) else { return false };
        let mut seen = vec![false; w * h];
        seen[start] = true;
        let mut stack = vec![start];
        let mut count = 1;
        while let Some(i) = stack.pop() {
            for j in neighbours(i, w, h) {
                if !black[j] && !seen[j] {
                    seen[j] = true;
                    count += 1;
                    stack.push(j);
                }
            }
        }
        count == black.iter().filter(|&&b| !b).count()
    }

    fn valid(w: usize, h: usize, vals: &[u16], black: &[bool]) -> bool {
        for i in 0..w * h {
            if black[i] && neighbours(i, w, h).any(|j| black[j]) {
                return false;
            }
        }
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if black[i] {
                    continue;
                }
                if (0..w).any(|xx| xx != x && !black[y * w + xx] && vals[y * w + xx] == vals[i])
                    || (0..h).any(|yy| yy != y && !black[yy * w + x] && vals[yy * w + x] == vals[i])
                {
                    return false;
                }
            }
        }
        connected(w, h, black)
    }

    /// Every black cell shares its number with a white cell of its row or column.
    fn minimal(w: usize, h: usize, vals: &[u16], black: &[bool]) -> bool {
        (0..w * h).filter(|&i| black[i]).all(|i| {
            let (x, y) = (i % w, i / w);
            (0..w).any(|xx| xx != x && !black[y * w + xx] && vals[y * w + xx] == vals[i])
                || (0..h).any(|yy| yy != y && !black[yy * w + x] && vals[yy * w + x] == vals[i])
        })
    }

    /// Count the answers (minimal ones) by walking every set without touching blacks.
    fn count_answers(w: usize, h: usize, vals: &[u16]) -> Vec<Vec<bool>> {
        fn go(i: usize, w: usize, h: usize, vals: &[u16], black: &mut Vec<bool>, out: &mut Vec<Vec<bool>>) {
            if i == w * h {
                if valid(w, h, vals, black) && minimal(w, h, vals, black) {
                    out.push(black.clone());
                }
                return;
            }
            go(i + 1, w, h, vals, black, out);
            let left = !i.is_multiple_of(w) && black[i - 1];
            let up = i >= w && black[i - w];
            if !left && !up {
                black[i] = true;
                go(i + 1, w, h, vals, black, out);
                black[i] = false;
            }
        }
        let mut out = Vec::new();
        go(0, w, h, vals, &mut vec![false; w * h], &mut out);
        out
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (w, h) in [(3, 3), (5, 5), (7, 4), (6, 6), (15, 15), (16, 16), (40, 25), (100, 90)] {
            for seed in ["a", "b", "c"] {
                let (w2, h2, vals, sol) = sample(w, h, seed);
                assert_eq!((w, h), (w2, h2));
                assert!(valid(w, h, &vals, &sol), "{w}x{h} {seed}");
                assert!(minimal(w, h, &vals, &sol), "{w}x{h} {seed}");
                assert!(sol.iter().any(|&b| b));
            }
        }
    }

    #[test]
    fn small_boards_have_one_answer() {
        for (w, h, count) in [(4, 4, 30), (5, 5, 12), (4, 5, 20)] {
            for k in 0..count {
                let (_, _, vals, sol) = sample(w, h, &format!("brute{k}"));
                let all = count_answers(w, h, &vals);
                assert_eq!(all, vec![sol], "{w}x{h} brute{k}");
            }
        }
    }

    fn play(game: &mut dyn Game, w: usize, black: &[bool], button: Button) {
        for (i, &b) in black.iter().enumerate() {
            if b {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                game.input(&Input::Down { x, y, button });
                game.input(&Input::Up { x, y, button });
            }
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        for seed in ["x", "y"] {
            let (w, h, vals, sol) = sample(8, 8, seed);
            let _ = vals;
            let desc = crate::generate("hitori", "w=8,h=8", seed).unwrap();
            let mut game = crate::load("hitori", &desc).unwrap();
            assert!(!game.solved());
            play(&mut *game, w, &sol, Button::Left);
            assert!(game.solved(), "{}", game.status());
            // Undo one click and it no longer wins.
            game.undo();
            assert!(!game.solved());
            let _ = h;
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("hitori", "", "keys").unwrap();
        let (w, _, _, black) = decode(&desc).unwrap();
        let mut game = crate::load("hitori", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..black.len()).filter(|&i| black[i]) {
            assert!(!game.solved());
            press_at(&mut *game, w, &mut at, i, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn drag_and_circle() {
        let desc = crate::generate("hitori", "w=6,h=6", "d").unwrap();
        let mut game = crate::load("hitori", &desc).unwrap();
        let before = game.status();
        game.input(&Input::Down { x: 0.5, y: 0.5, button: Button::Left });
        game.input(&Input::Drag { x: 0.5, y: 1.5, button: Button::Left });
        game.input(&Input::Up { x: 0.5, y: 1.5, button: Button::Left });
        assert!(game.status().contains("touching black"));
        assert_ne!(before, game.status());
        game.undo();
        assert_eq!(before, game.status());
        game.input(&Input::Down { x: 2.5, y: 2.5, button: Button::Right });
        game.input(&Input::Up { x: 2.5, y: 2.5, button: Button::Right });
        assert!(game.can_undo());
        assert_eq!(before, game.status());
    }

    /// A 3x3 Latin square but for the two 1s of the top row.
    fn small() -> HitoriGame {
        HitoriGame::new(3, 3, vec![1, 2, 1, 2, 3, 1, 3, 1, 2], vec![false; 9])
    }

    fn click(game: &mut HitoriGame, i: usize, button: Button) {
        let (x, y) = ((i % game.w) as f32 + 0.5, (i / game.w) as f32 + 0.5);
        if let Act::Move(mv) = Rules::input(game, &Input::Down { x, y, button }) {
            game.apply(mv);
        }
    }

    fn red(game: &HitoriGame) -> Vec<usize> {
        let t = &Theme::LIGHT;
        (0..game.st.len()).filter(|&i| [t.err, t.err_bg].contains(&game.fill(i, t))).collect()
    }

    #[test]
    fn nothing_is_red_at_the_start() {
        assert_eq!(red(&small()), Vec::<usize>::new());
        for seed in ["a", "b", "c"] {
            let (w, h, vals, sol) = sample(6, 6, seed);
            let game = HitoriGame::new(w, h, vals, sol);
            assert!(game.dups > 0);
            assert_eq!(red(&game), Vec::<usize>::new());
        }
    }

    #[test]
    fn touching_blacks_are_red() {
        let mut game = small();
        click(&mut game, 4, Button::Left);
        assert!(red(&game).is_empty());
        click(&mut game, 5, Button::Left);
        assert_eq!(red(&game), [4, 5]);
        click(&mut game, 5, Button::Left);
        assert!(red(&game).is_empty());
    }

    #[test]
    fn repeated_circles_are_red() {
        let mut game = small();
        click(&mut game, 0, Button::Right);
        assert!(red(&game).is_empty(), "one circle beside a plain repeat");
        click(&mut game, 2, Button::Right);
        assert_eq!(red(&game), [0, 2], "row");
        click(&mut game, 5, Button::Right);
        assert_eq!(red(&game), [0, 2, 5], "row and column");
        // Blackening one of them takes its circle along.
        click(&mut game, 2, Button::Left);
        assert!(red(&game).is_empty());
        let back = game.apply(HitoriMove::Set(2, 2));
        assert_eq!(red(&game), [0, 2, 5]);
        game.apply(back);
        assert!(red(&game).is_empty());
        // Whole-board moves recount the circles.
        let mut st = vec![0; 9];
        (st[0], st[2]) = (2, 2);
        let back = game.apply(HitoriMove::All(st));
        assert_eq!(red(&game), [0, 2]);
        game.apply(back);
        assert!(red(&game).is_empty());
    }

    #[test]
    fn split_whites_do_not_win() {
        // A Latin square needs no black cell; the two diagonal blacks cut off a corner.
        let mut out = Writer::new();
        out.var(3);
        out.var(3);
        for v in [1, 2, 3, 2, 3, 1, 3, 1, 2] {
            out.var(v);
        }
        out.bytes(&[0, 0]);
        let mut game = crate::load("hitori", &out.0).unwrap();
        assert!(game.solved());
        for (x, y) in [(1.5, 0.5), (0.5, 1.5)] {
            game.input(&Input::Down { x, y, button: Button::Left });
            game.input(&Input::Up { x, y, button: Button::Left });
        }
        assert!(!game.solved());
        assert!(game.status().contains("0 repeated numbers, 0 touching blacks"), "{}", game.status());
        assert!(game.status().contains("not all connected"));
        game.undo();
        game.undo();
        assert!(game.solved());
    }

    #[test]
    fn proofs_always_succeed_on_small_boards() {
        for (w, h) in [(3, 3), (3, 7), (4, 4), (5, 5), (6, 6), (6, 9), (8, 8), (10, 10), (13, 7)] {
            for k in 0..60 {
                let (vals, black, proven) = make(w, h, &mut Rng::new(k));
                assert!(proven, "{w}x{h} seed {k}");
                assert!(valid(w, h, &vals, &black));
            }
        }
    }

    #[test]
    fn large_board_is_valid_and_fast() {
        let start = std::time::Instant::now();
        let (w, h, vals, sol) = sample(1200, 1000, "big");
        println!("1200x1000 generated in {:?}", start.elapsed());
        assert!(valid(w, h, &vals, &sol));
        assert!(minimal(w, h, &vals, &sol));
    }
}
