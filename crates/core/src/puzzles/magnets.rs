//! Magnets: the grid is tiled with dominoes; each is a magnet (one half +,
//! the other −) or blank. Equal signs may not touch by a side, and the
//! numbers outside give how many + and − each row and column holds.
//!
//! Generation:
//! 1. A random domino tiling: rows of horizontal dominoes (with vertical
//!    pairs in the last column for odd widths), then many random rotations
//!    of two parallel dominoes sharing a 2×2 block.
//! 2. Colouring in random order: each domino becomes a magnet in an
//!    orientation compatible with what is already set (or blank).
//! 3. Up to [`EASY_PROVE`] / [`HARD_PROVE`] cells a solver proves the
//!    solution unique (easy: propagation alone; hard: propagation plus a
//!    bounded search), recolouring on failure; with `strip`, counts are
//!    removed while that still holds. Above the limit any valid answer wins
//!    and all counts are shown.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct Magnets;

const MAX_SIDE: usize = 2000;
/// Largest board (in cells) whose uniqueness is proved, per difficulty.
const EASY_PROVE: usize = 700;
const HARD_PROVE: usize = 400;
/// Nodes the hard solver may expand before giving up on a proof.
const SEARCH_BUDGET: usize = 400;
const BLANK_PERCENT: usize = 20;
const MAX_STEPS: usize = 4000;
const RESTARTS: usize = 6;
/// With few dominoes left undetermined the hard solver tries its search.
const SEARCH_SPREAD: usize = 24;
/// Width of the counts' margin around the board, in cells.
const O: f32 = 1.0;
/// Half the gap between two dominoes, and the radius of their corners.
const GAP: f32 = 0.09;
const ROUND: f32 = 0.2;
/// Most cells in view for the dominoes to be drawn with round corners.
const ROUNDED_CELLS: usize = 2500;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 5),
    ParamSpec::choice("diff", "Difficulty", &["easy", "hard"], 0),
    ParamSpec::choice("strip", "Hide some counts", &["off", "on"], 0),
];

/// The height a board is made with: dominoes fill an even number of cells.
fn height(w: usize, h: usize) -> usize {
    h + w * h % 2
}

impl Puzzle for Magnets {
    fn id(&self) -> &'static str {
        "magnets"
    }
    fn name(&self) -> &'static str {
        "Magnets"
    }
    fn blurb(&self) -> &'static str {
        "Mark each domino as a magnet (+ and −) or blank so the row and column counts match and equal poles never touch."
    }
    fn help(&self) -> &'static str {
        "Click a domino to put + on the half you clicked, click again for − there, again to clear it. \
         Right-click marks a domino blank (or clears it). Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. Equal signs must not share a side; the numbers \
         (+ top and left, − bottom and right) give the count of each sign per row and column. Up to about 700 \
         cells (400 on hard) the solution is unique and provable by logic; larger boards accept any valid \
         answer. With hidden counts, fewer numbers are shown. An odd width with an odd height is made one row taller."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Small, 6x5", "w=6,h=5,diff=easy,strip=off"),
            ("Medium, 8x7", "w=8,h=7,diff=easy,strip=on"),
            ("Larger, 10x9", "w=10,h=9,diff=easy,strip=on"),
            ("Hard, 14x12", "w=14,h=12,diff=hard,strip=on"),
            ("Wide, 30x20", "w=30,h=20,diff=easy,strip=on"),
            ("Huge, 200x140", "w=200,h=140,diff=easy,strip=off"),
            ("Enormous, 2000x1400", "w=2000,h=1400,diff=easy,strip=off"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("h", height(p.usize("w"), p.usize("h")) as i64);
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let w = p.usize("w");
        let h = height(w, p.usize("h"));
        Ok(make(w, h, p.get("diff") == 1, p.get("strip") == 1, rng))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let d = decode(desc)?;
        Ok(Session::boxed(MagGame::new(d)))
    }
}

// ---------------------------------------------------------------------
// Tiling

/// Cell values: 0 undecided / unset, 1 plus, 2 minus, 3 blank.
const PLUS: u8 = 1;
const MINUS: u8 = 2;
const BLANK: u8 = 3;

struct Tiling {
    w: usize,
    h: usize,
    /// Direction of each cell's partner: 0 right, 1 left, 2 down, 3 up.
    dir: Vec<u8>,
    /// First cell (row-major) of each domino.
    anchor: Vec<u32>,
    /// Domino of each cell.
    dom: Vec<u32>,
}

impl Tiling {
    fn new(w: usize, h: usize, dir: Vec<u8>) -> Tiling {
        let mut anchor = Vec::with_capacity(w * h / 2);
        let mut dom = vec![0u32; w * h];
        for i in 0..w * h {
            if dir[i] & 1 == 0 {
                dom[i] = anchor.len() as u32;
                let j = if dir[i] == 0 { i + 1 } else { i + w };
                dom[j] = anchor.len() as u32;
                anchor.push(i as u32);
            }
        }
        Tiling { w, h, dir, anchor, dom }
    }

    /// Validate a decoded direction array; never indexes out of range.
    fn checked(w: usize, h: usize, dir: Vec<u8>) -> Result<Tiling, String> {
        let bad = || Err("puzzle description is corrupt".to_string());
        for i in 0..w * h {
            let (x, y) = (i % w, i / w);
            let (ok, j, back) = match dir[i] {
                0 => (x + 1 < w, i + 1, 1),
                1 => (x > 0, i.wrapping_sub(1), 0),
                2 => (y + 1 < h, i + w, 3),
                _ => (y > 0, i.wrapping_sub(w), 2),
            };
            if !ok || dir[j] != back {
                return bad();
            }
        }
        Ok(Tiling::new(w, h, dir))
    }

    fn partner(&self, i: usize) -> usize {
        match self.dir[i] {
            0 => i + 1,
            1 => i - 1,
            2 => i + self.w,
            _ => i - self.w,
        }
    }

    /// Side neighbours of a cell, as an array with `usize::MAX` for none.
    fn nbrs(&self, i: usize) -> [usize; 4] {
        let (x, y) = (i % self.w, i / self.w);
        let n = usize::MAX;
        [
            if x > 0 { i - 1 } else { n },
            if x + 1 < self.w { i + 1 } else { n },
            if y > 0 { i - self.w } else { n },
            if y + 1 < self.h { i + self.w } else { n },
        ]
    }

    /// 0 for the first half of a domino, 1 for the second.
    fn half(&self, i: usize) -> usize {
        (self.dir[i] & 1) as usize
    }
}

fn random_tiling(w: usize, h: usize, rng: &mut Rng) -> Tiling {
    let mut dir = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            dir[y * w + x] = if w % 2 == 1 && x == w - 1 {
                if y % 2 == 0 { 2 } else { 3 }
            } else if x % 2 == 0 {
                0
            } else {
                1
            };
        }
    }
    let n = w * h;
    let tries = if n <= 100_000 { 10 * n } else { 4 * n };
    let span = (w - 1) * (h - 1);
    for _ in 0..tries {
        let k = rng.below(span);
        let i = (k / (w - 1)) * w + k % (w - 1);
        if dir[i] == 0 && dir[i + w] == 0 {
            dir[i] = 2;
            dir[i + 1] = 2;
            dir[i + w] = 3;
            dir[i + w + 1] = 3;
        } else if dir[i] == 2 && dir[i + 1] == 2 {
            dir[i] = 0;
            dir[i + 1] = 1;
            dir[i + w] = 0;
            dir[i + w + 1] = 1;
        }
    }
    Tiling::new(w, h, dir)
}

/// A random valid colouring: 1 plus, 2 minus, 3 blank for every cell.
fn colour(t: &Tiling, rng: &mut Rng) -> Vec<u8> {
    let mut val = vec![0u8; t.w * t.h];
    let mut order: Vec<u32> = (0..t.anchor.len() as u32).collect();
    rng.shuffle(&mut order);
    for &d in &order {
        let a = t.anchor[d as usize] as usize;
        let b = t.partner(a);
        let fits = |val: &[u8], c: usize, other: usize, sign: u8| {
            t.nbrs(c).iter().all(|&j| j == usize::MAX || j == other || val[j] != sign)
        };
        let first = fits(&val, a, b, PLUS) && fits(&val, b, a, MINUS);
        let second = fits(&val, a, b, MINUS) && fits(&val, b, a, PLUS);
        let (va, vb) = if rng.below(100) < BLANK_PERCENT || (!first && !second) {
            (BLANK, BLANK)
        } else if first && (!second || rng.below(2) == 0) {
            (PLUS, MINUS)
        } else {
            (MINUS, PLUS)
        };
        val[a] = va;
        val[b] = vb;
    }
    val
}

/// Line index sets: 0 row plus, 1 row minus, 2 column plus, 3 column minus.
fn counts(t: &Tiling, val: &[u8]) -> [Vec<i32>; 4] {
    let mut c = [vec![0; t.h], vec![0; t.h], vec![0; t.w], vec![0; t.w]];
    for (i, &v) in val.iter().enumerate() {
        if v == PLUS || v == MINUS {
            let k = (v - 1) as usize;
            c[k][i / t.w] += 1;
            c[2 + k][i % t.w] += 1;
        }
    }
    c
}

// ---------------------------------------------------------------------
// Solver. A domino's domain is a bitmask over its states: 0 blank,
// 1 plus on the first half, 2 minus on the first half.

/// Sign masks.
const SP: u8 = 1;
const SM: u8 = 2;
const SB: u8 = 4;
const VAL: [[u8; 3]; 2] = [[SB, SP, SM], [SB, SM, SP]];

/// States of a domino whose half `half` shows exactly `sign`.
fn states_with(half: usize, sign: u8) -> u8 {
    (0..3).filter(|&s| VAL[half][s] == sign).fold(0, |m, s| m | 1 << s)
}

struct Solver<'a> {
    t: &'a Tiling,
    target: [Vec<i32>; 4],
}

impl Solver<'_> {
    fn poss(&self, dom: &[u8], cell: usize) -> u8 {
        let d = dom[self.t.dom[cell] as usize];
        let half = self.t.half(cell);
        (0..3).filter(|&s| d >> s & 1 != 0).fold(0, |m, s| m | VAL[half][s])
    }

    /// Propagate to a fixpoint starting from the dominoes in `seeds` (all
    /// when empty). False when a contradiction is found.
    fn propagate(&self, dom: &mut [u8], seeds: &[u32]) -> bool {
        let t = self.t;
        let (w, h) = (t.w, t.h);
        let mut dq: Vec<u32> = if seeds.is_empty() { (0..dom.len() as u32).collect() } else { seeds.to_vec() };
        let mut inq = vec![false; dom.len()];
        for &d in &dq {
            inq[d as usize] = true;
        }
        let mut lq: Vec<u32> = Vec::new();
        let mut ldirty = vec![false; h + w];
        if seeds.is_empty() {
            lq.extend(0..(h + w) as u32);
            ldirty.fill(true);
        } else {
            for &d in seeds {
                mark_lines(t, d as usize, &mut lq, &mut ldirty);
            }
        }
        loop {
            if let Some(d) = dq.pop() {
                let d = d as usize;
                inq[d] = false;
                let a = t.anchor[d] as usize;
                for (half, &i) in [a, t.partner(a)].iter().enumerate() {
                    for j in t.nbrs(i) {
                        if j == usize::MAX || t.dom[j] as usize == d {
                            continue;
                        }
                        let pj = self.poss(dom, j);
                        if pj == SP || pj == SM {
                            let rem = states_with(half, pj);
                            if dom[d] & rem != 0 {
                                dom[d] &= !rem;
                                if dom[d] == 0 {
                                    return false;
                                }
                                if !inq[d] {
                                    inq[d] = true;
                                    dq.push(d as u32);
                                }
                                mark_lines(t, d, &mut lq, &mut ldirty);
                            }
                        }
                        let pi = self.poss(dom, i);
                        if pi == SP || pi == SM {
                            let e = t.dom[j] as usize;
                            let rem = states_with(t.half(j), pi);
                            if dom[e] & rem != 0 {
                                dom[e] &= !rem;
                                if dom[e] == 0 {
                                    return false;
                                }
                                if !inq[e] {
                                    inq[e] = true;
                                    dq.push(e as u32);
                                }
                                mark_lines(t, e, &mut lq, &mut ldirty);
                            }
                        }
                    }
                }
            } else if let Some(l) = lq.pop() {
                let l = l as usize;
                ldirty[l] = false;
                let (is_col, idx, len) = if l < h { (false, l, w) } else { (true, l - h, h) };
                for sg in 0..2 {
                    let kind = sg + if is_col { 2 } else { 0 };
                    let target = self.target[kind][idx];
                    if target < 0 {
                        continue;
                    }
                    let sign = 1u8 << sg;
                    let cell = |k: usize| if is_col { idx + k * w } else { idx * w + k };
                    let (mut known, mut maybe) = (0i32, 0i32);
                    for k in 0..len {
                        let p = self.poss(dom, cell(k));
                        known += (p == sign) as i32;
                        maybe += (p & sign != 0) as i32;
                    }
                    if known > target || maybe < target {
                        return false;
                    }
                    let (strip, force) = (known == target, maybe == target);
                    if !strip && !force {
                        continue;
                    }
                    for k in 0..len {
                        let c = cell(k);
                        let p = self.poss(dom, c);
                        if p & sign == 0 || p == sign {
                            continue;
                        }
                        let e = t.dom[c] as usize;
                        let with = states_with(t.half(c), sign);
                        let nd = if force { dom[e] & with } else { dom[e] & !with };
                        if nd == 0 {
                            return false;
                        }
                        if nd != dom[e] {
                            dom[e] = nd;
                            if !inq[e] {
                                inq[e] = true;
                                dq.push(e as u32);
                            }
                            mark_lines(t, e, &mut lq, &mut ldirty);
                        }
                    }
                }
            } else {
                return true;
            }
        }
    }

    /// Dominoes still open after propagation alone.
    fn undetermined(&self) -> usize {
        let mut dom = vec![7u8; self.t.anchor.len()];
        self.propagate(&mut dom, &[]);
        dom.iter().filter(|d| d.count_ones() > 1).count()
    }

    /// Whether the clues have exactly one solution, by propagation alone
    /// (`budget` 0) or with a bounded search of at most `budget` nodes.
    fn proves(&self, budget: usize) -> bool {
        let n = self.t.anchor.len();
        let mut dom = vec![7u8; n];
        if !self.propagate(&mut dom, &[]) {
            return false;
        }
        let pick = |dom: &[u8]| (0..n).filter(|&d| dom[d].count_ones() > 1).min_by_key(|&d| dom[d].count_ones());
        let Some(first) = pick(&dom) else { return true };
        if budget == 0 {
            return false;
        }
        struct Frame {
            dom: Vec<u8>,
            d: usize,
            rest: u8,
        }
        let mut nodes = 0;
        let mut found = 0;
        let mut stack = vec![Frame { rest: dom[first], d: first, dom }];
        while let Some(f) = stack.last_mut() {
            if f.rest == 0 {
                stack.pop();
                continue;
            }
            let s = f.rest & f.rest.wrapping_neg();
            f.rest &= !s;
            nodes += 1;
            if nodes > budget {
                return false;
            }
            let mut dom = f.dom.clone();
            let d = f.d;
            dom[d] = s;
            if !self.propagate(&mut dom, &[d as u32]) {
                continue;
            }
            match pick(&dom) {
                None => {
                    found += 1;
                    if found > 1 {
                        return false;
                    }
                }
                Some(d) => stack.push(Frame { rest: dom[d], d, dom }),
            }
        }
        found == 1
    }
}

fn mark_lines(t: &Tiling, d: usize, lq: &mut Vec<u32>, dirty: &mut [bool]) {
    let a = t.anchor[d] as usize;
    for i in [a, t.partner(a)] {
        for l in [i / t.w, t.h + i % t.w] {
            if !dirty[l] {
                dirty[l] = true;
                lq.push(l as u32);
            }
        }
    }
}

// ---------------------------------------------------------------------
// Generation and description

/// Local search for a unique colouring: change one still-undetermined
/// domino of the solution at a time and keep the change unless it leaves
/// more dominoes undetermined by propagation. True when the full set of
/// counts proves the solution (with a search of `budget` nodes if > 0).
fn repair(t: &Tiling, val: &mut [u8], target: &mut [Vec<i32>; 4], budget: usize, rng: &mut Rng) -> bool {
    let mut solver = Solver { t, target: target.clone() };
    let mut undet = solver.undetermined();
    for _ in 0..MAX_STEPS {
        if undet == 0 || (budget > 0 && undet <= SEARCH_SPREAD && solver.proves(budget)) {
            *target = solver.target;
            return true;
        }
        let mut dom = vec![7u8; t.anchor.len()];
        solver.propagate(&mut dom, &[]);
        let open: Vec<usize> = (0..dom.len()).filter(|&d| dom[d].count_ones() > 1).collect();
        let d = open[rng.below(open.len())];
        let a = t.anchor[d] as usize;
        let b = t.partner(a);
        let fits = |val: &[u8], c: usize, other: usize, sign: u8| {
            t.nbrs(c).iter().all(|&j| j == usize::MAX || j == other || val[j] != sign)
        };
        let mut options = [(0u8, 0u8); 3];
        let mut m = 0;
        for (va, vb) in [(BLANK, BLANK), (PLUS, MINUS), (MINUS, PLUS)] {
            let ok = va == BLANK || (fits(val, a, b, va) && fits(val, b, a, vb));
            if ok && (va, vb) != (val[a], val[b]) {
                options[m] = (va, vb);
                m += 1;
            }
        }
        if m == 0 {
            continue;
        }
        let old = (val[a], val[b]);
        (val[a], val[b]) = options[rng.below(m)];
        let new_target = counts(t, val);
        let candidate = Solver { t, target: new_target };
        let u = candidate.undetermined();
        if u <= undet {
            solver = candidate;
            undet = u;
        } else {
            (val[a], val[b]) = old;
        }
    }
    *target = solver.target;
    false
}

fn make(w: usize, h: usize, hard: bool, strip: bool, rng: &mut Rng) -> Vec<u8> {
    let limit = if hard { HARD_PROVE } else { EASY_PROVE };
    let provable = w * h <= limit;
    let budget = if hard { SEARCH_BUDGET } else { 0 };
    let mut t = random_tiling(w, h, rng);
    let mut val = colour(&t, rng);
    let mut target = counts(&t, &val);
    if provable {
        for _ in 0..RESTARTS {
            if repair(&t, &mut val, &mut target, budget, rng) {
                break;
            }
            t = random_tiling(w, h, rng);
            val = colour(&t, rng);
            target = counts(&t, &val);
        }
    }
    let mut shown: [Vec<bool>; 4] = std::array::from_fn(|k| vec![true; target[k].len()]);
    if provable && strip {
        let mut order: Vec<(usize, usize)> = (0..4).flat_map(|k| (0..target[k].len()).map(move |i| (k, i))).collect();
        rng.shuffle(&mut order);
        let mut solver = Solver { t: &t, target: target.clone() };
        // The full set proves only if the loop above succeeded.
        if solver.proves(budget) {
            for (k, i) in order {
                let keep = solver.target[k][i];
                solver.target[k][i] = -1;
                if solver.proves(budget) {
                    shown[k][i] = false;
                } else {
                    solver.target[k][i] = keep;
                }
            }
        }
    }
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    pack2(&mut out, t.dir.iter().copied());
    pack2(
        &mut out,
        t.anchor.iter().map(|&a| match val[a as usize] {
            PLUS => 1,
            MINUS => 2,
            _ => 0,
        }),
    );
    for s in &shown {
        let mut byte = 0u8;
        for (i, &b) in s.iter().enumerate() {
            byte |= (b as u8) << (i % 8);
            if i % 8 == 7 {
                out.u8(byte);
                byte = 0;
            }
        }
        if s.len() % 8 != 0 {
            out.u8(byte);
        }
    }
    out.0
}

fn pack2(out: &mut Writer, it: impl Iterator<Item = u8>) {
    let mut byte = 0u8;
    let mut n = 0;
    for v in it {
        byte |= v << (2 * (n % 4));
        n += 1;
        if n % 4 == 0 {
            out.u8(byte);
            byte = 0;
        }
    }
    if n % 4 != 0 {
        out.u8(byte);
    }
}

fn unpack2(r: &mut Reader, n: usize) -> Result<Vec<u8>, String> {
    let bytes = r.take(n.div_ceil(4))?;
    Ok((0..n).map(|i| bytes[i / 4] >> (2 * (i % 4)) & 3).collect())
}

struct Decoded {
    t: Tiling,
    /// Solution value of every cell (1, 2 or 3).
    sol: Vec<u8>,
    /// Required counts, and whether each is shown.
    target: [Vec<i32>; 4],
    shown: [Vec<bool>; 4],
}

fn decode(desc: &[u8]) -> Result<Decoded, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    if w * h % 2 == 1 {
        return Err(corrupt());
    }
    let t = Tiling::checked(w, h, unpack2(&mut r, w * h)?)?;
    let doms = unpack2(&mut r, w * h / 2)?;
    let mut sol = vec![BLANK; w * h];
    for (d, &s) in doms.iter().enumerate() {
        let a = t.anchor[d] as usize;
        let b = t.partner(a);
        match s {
            0 => {}
            1 => (sol[a], sol[b]) = (PLUS, MINUS),
            2 => (sol[a], sol[b]) = (MINUS, PLUS),
            _ => return Err(corrupt()),
        }
    }
    for i in 0..w * h {
        if sol[i] != BLANK && ((i % w + 1 < w && sol[i + 1] == sol[i]) || (i / w + 1 < h && sol[i + w] == sol[i])) {
            return Err(corrupt());
        }
    }
    let target = counts(&t, &sol);
    let mut shown: [Vec<bool>; 4] = std::array::from_fn(|k| vec![true; target[k].len()]);
    for s in shown.iter_mut() {
        let bytes = r.take(s.len().div_ceil(8))?;
        for (i, b) in s.iter_mut().enumerate() {
            *b = bytes[i / 8] >> (i % 8) & 1 != 0;
        }
    }
    Ok(Decoded { t, sol, target, shown })
}

// ---------------------------------------------------------------------
// Play

struct MagGame {
    t: Tiling,
    sol: Vec<u8>,
    /// Required count per line, -1 where hidden.
    target: [Vec<i32>; 4],
    /// Current count per line.
    cur: [Vec<i32>; 4],
    st: Vec<u8>,
    /// Undecided cells per row and per column.
    un_row: Vec<u32>,
    un_col: Vec<u32>,
    /// Undecided dominoes.
    undec: usize,
    /// Pairs of side-adjacent cells with the same sign.
    clash: usize,
    /// Shown counts that differ from the current count.
    bad: usize,
    cursor: Cursor,
}

enum MagMove {
    /// Set a domino (by its first cell) to a state: 0 undecided, 1 plus on
    /// the first half, 2 minus on the first half, 3 blank.
    Set(u32, u8),
    All(Vec<u8>),
}

impl MagGame {
    fn new(d: Decoded) -> MagGame {
        let target: [Vec<i32>; 4] = std::array::from_fn(|k| {
            d.target[k].iter().zip(&d.shown[k]).map(|(&c, &s)| if s { c } else { -1 }).collect()
        });
        let n = d.t.w * d.t.h;
        let mut g = MagGame {
            cur: std::array::from_fn(|k| vec![0; target[k].len()]),
            target,
            sol: d.sol,
            st: vec![0; n],
            un_row: Vec::new(),
            un_col: Vec::new(),
            undec: 0,
            clash: 0,
            bad: 0,
            cursor: Cursor::new(d.t.w, d.t.h).corner(O, O),
            t: d.t,
        };
        g.recount();
        g
    }

    fn recount(&mut self) {
        let (w, h) = (self.t.w, self.t.h);
        for c in self.cur.iter_mut() {
            c.fill(0);
        }
        self.un_row = vec![0; h];
        self.un_col = vec![0; w];
        self.clash = 0;
        for i in 0..w * h {
            let v = self.st[i];
            if v == 0 {
                self.un_row[i / w] += 1;
                self.un_col[i % w] += 1;
            } else if v == PLUS || v == MINUS {
                let k = (v - 1) as usize;
                self.cur[k][i / w] += 1;
                self.cur[2 + k][i % w] += 1;
                if i % w + 1 < w && self.st[i + 1] == v {
                    self.clash += 1;
                }
                if i / w + 1 < h && self.st[i + w] == v {
                    self.clash += 1;
                }
            }
        }
        self.undec = (0..self.t.anchor.len()).filter(|&d| self.st[self.t.anchor[d] as usize] == 0).count();
        self.bad = (0..4)
            .map(|k| {
                (0..self.cur[k].len())
                    .filter(|&i| self.target[k][i] >= 0 && self.target[k][i] != self.cur[k][i])
                    .count()
            })
            .sum();
    }

    fn bump(&mut self, k: usize, i: usize, delta: i32) {
        let t = self.target[k][i];
        let was = t >= 0 && t != self.cur[k][i];
        self.cur[k][i] += delta;
        let is = t >= 0 && t != self.cur[k][i];
        self.bad = self.bad + is as usize - was as usize;
    }

    fn set_cell(&mut self, i: usize, new: u8) {
        let old = self.st[i];
        if old == new {
            return;
        }
        let (w, x, y) = (self.t.w, i % self.t.w, i / self.t.w);
        let nb = self.t.nbrs(i);
        if old == PLUS || old == MINUS {
            let k = (old - 1) as usize;
            self.bump(k, y, -1);
            self.bump(2 + k, x, -1);
            self.clash -= nb.iter().filter(|&&j| j != usize::MAX && self.st[j] == old).count();
        }
        if new == PLUS || new == MINUS {
            let k = (new - 1) as usize;
            self.bump(k, y, 1);
            self.bump(2 + k, x, 1);
            self.clash += nb.iter().filter(|&&j| j != usize::MAX && self.st[j] == new).count();
        }
        if old == 0 {
            self.un_row[y] -= 1;
            self.un_col[x] -= 1;
        } else if new == 0 {
            self.un_row[y] += 1;
            self.un_col[x] += 1;
        }
        let _ = w;
        self.st[i] = new;
    }

    fn state(&self, a: usize) -> u8 {
        self.st[a]
    }

    fn clashing(&self, i: usize) -> bool {
        let v = self.st[i];
        (v == PLUS || v == MINUS) && self.t.nbrs(i).iter().any(|&j| j != usize::MAX && self.st[j] == v)
    }

    /// A click on cell `i`: it acts on the domino there.
    fn click(&self, i: usize, button: Button) -> Act<MagMove> {
        let a = if self.t.dir[i] & 1 == 0 { i } else { self.t.partner(i) };
        let s = self.state(a);
        let new = match button {
            Button::Left => {
                let plus_here = if i == a { PLUS } else { MINUS };
                let minus_here = 3 - plus_here;
                if s == plus_here {
                    minus_here
                } else if s == minus_here {
                    0
                } else {
                    plus_here
                }
            }
            Button::Right => {
                if s == BLANK {
                    0
                } else {
                    BLANK
                }
            }
            Button::Middle => return Act::None,
        };
        Act::Move(MagMove::Set(a as u32, new))
    }

    fn line_colour(&self, kind: usize, idx: usize, th: &Theme) -> u32 {
        let (cur, target) = (self.cur[kind][idx], self.target[kind][idx]);
        let undecided = if kind < 2 { self.un_row[idx] } else { self.un_col[idx] };
        if cur > target || (undecided == 0 && cur != target) {
            th.err
        } else if cur == target {
            th.good
        } else {
            th.ink
        }
    }
}

/// One cell of a domino: the rectangle `(left, top, right, bottom)` with the
/// two corners away from the partner (in direction `dir`) rounded.
fn half_tile(c: &mut Canvas, (l, t, r, b): (f32, f32, f32, f32), dir: u8, round: f32, colour: u32) {
    if round <= 0.0 {
        c.rect(l, t, r - l, b - t, colour);
        return;
    }
    // Pieces overlap a little so that no seam shows between them.
    let e = 0.02;
    let (near, far) = (round - e, round + e);
    let (body, strip, ends) = match dir {
        0 => ((l + near, t, r + e, b), (l, t + round, l + far, b - round), [(l, t), (l, b)]),
        1 => ((l - e, t, r - near, b), (r - far, t + round, r, b - round), [(r, t), (r, b)]),
        2 => ((l, t + near, r, b + e), (l + round, t, r - round, t + far), [(l, t), (r, t)]),
        _ => ((l, t - e, r, b - near), (l + round, b - far, r - round, b), [(l, b), (r, b)]),
    };
    for (x0, y0, x1, y1) in [body, strip] {
        c.rect(x0, y0, x1 - x0, y1 - y0, colour);
    }
    for (x, y) in ends {
        let cx = if x == l { x + round } else { x - round };
        let cy = if y == t { y + round } else { y - round };
        c.disc(cx, cy, round, colour);
    }
}

impl Rules for MagGame {
    type Move = MagMove;

    fn size(&self) -> (f32, f32) {
        (self.t.w as f32 + 2.0 * O, self.t.h as f32 + 2.0 * O)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<MagMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x - O, y - O, self.t.w, self.t.h);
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

    fn label(&self, mv: &MagMove) -> Option<String> {
        let MagMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.t.w + 1, i % self.t.w + 1);
        let what = match s {
            1 => "+",
            2 => "-",
            3 => "blank",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: MagMove) -> MagMove {
        match mv {
            MagMove::Set(a, s) => {
                let a = a as usize;
                let b = self.t.partner(a);
                let old = self.state(a);
                let (ca, cb) = match s {
                    1 => (PLUS, MINUS),
                    2 => (MINUS, PLUS),
                    3 => (BLANK, BLANK),
                    _ => (0, 0),
                };
                self.undec = self.undec + (s == 0) as usize - (old == 0) as usize;
                self.set_cell(a, ca);
                self.set_cell(b, cb);
                MagMove::Set(a as u32, old)
            }
            MagMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                MagMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.undec == 0 && self.clash == 0 && self.bad == 0
    }

    fn solve_move(&self) -> MagMove {
        MagMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<MagMove>> {
        let first = (0..self.st.len()).filter(|&a| self.t.partner(a) > a && self.st[a] != self.sol[a]);
        Some(first.map(|a| MagMove::Set(a as u32, self.sol[a])).collect())
    }

    fn status(&self) -> String {
        if self.solved() {
            return "Solved.".into();
        }
        let mut s = format!("{} domino{} undecided.", self.undec, if self.undec == 1 { "" } else { "es" });
        if self.clash > 0 {
            s.push_str(&format!(" {} clash{}.", self.clash, if self.clash == 1 { "" } else { "es" }));
        }
        if self.undec == 0 && self.bad > 0 {
            s.push_str(&format!(" {} count{} off.", self.bad, if self.bad == 1 { "" } else { "s" }));
        }
        s
    }

    fn draw(&self, v: &View, th: &Theme, c: &mut Canvas) {
        let (w, h) = (self.t.w, self.t.h);
        let lv = View { x0: v.x0 - O, y0: v.y0 - O, x1: v.x1 - O, y1: v.y1 - O, scale: v.scale };
        let (x0, y0, x1, y1, s) = lv.cells(w, h);
        let fill = |st: u8| match st {
            PLUS => PALETTE[0],
            MINUS => PALETTE[1],
            BLANK => th.given,
            _ => th.cell,
        };
        // Sign bars along the board's sides, always.
        let (fx0, fy0, fx1, fy1) = (x0 as f32 + O, y0 as f32 + O, x1 as f32 + O, y1 as f32 + O);
        let (bw, bh) = (w as f32, h as f32);
        c.rect(0.84, fy0, 0.06, fy1 - fy0, PALETTE[0]);
        c.rect(O + bw + 0.1, fy0, 0.06, fy1 - fy0, PALETTE[1]);
        c.rect(fx0, 0.84, fx1 - fx0, 0.06, PALETTE[0]);
        c.rect(fx0, O + bh + 0.1, fx1 - fx0, 0.06, PALETTE[1]);
        if s > 1 {
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let colour = fill(self.st[y * w + x]);
                    let start = x;
                    x += s;
                    while x < x1 && fill(self.st[y * w + x]) == colour {
                        x += s;
                    }
                    c.rect(start as f32 + O, y as f32 + O, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            self.cursor.draw(v, th, c);
            return;
        }
        // Each domino is a tile of its own, set into a darker bed, `g` being
        // half the gap between two; nothing marks its middle. The page rounds
        // edges to whole pixels, and with full detail it asks for a large scale
        // where cells are small, so the gap is wide enough in cells by itself
        // to last down to cells of 6 pixels.
        let g = if v.scale >= 4.0 { GAP.max(0.6 / v.scale) } else { 0.0 };
        if g > 0.0 {
            c.rect(fx0 - g, fy0 - g, fx1 - fx0 + 2.0 * g, fy1 - fy0 + 2.0 * g, th.ink_soft);
        }
        // Round corners cost discs, which are slow to paint in thousands.
        let round = if v.scale >= 12.0 && (x1 - x0) * (y1 - y0) <= ROUNDED_CELLS { ROUND } else { 0.0 };
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let dir = self.t.dir[i];
                let clash = self.clashing(i);
                let colour = if clash && v.scale < 4.0 { th.err } else { fill(self.st[i]) };
                let l = x as f32 + O + if dir == 1 { 0.0 } else { g };
                let r = x as f32 + O + 1.0 - if dir == 0 { 0.0 } else { g };
                let tp = y as f32 + O + if dir == 3 { 0.0 } else { g };
                let bt = y as f32 + O + 1.0 - if dir == 2 { 0.0 } else { g };
                half_tile(c, (l, tp, r, bt), dir, round, colour);
                if v.scale < 8.0 {
                    continue;
                }
                if clash {
                    let (l, tp, r, bt) = (l + 0.05, tp + 0.05, r - 0.05, bt - 0.05);
                    for (ax, ay, bx, by) in [(l, tp, r, tp), (l, bt, r, bt), (l, tp, l, bt), (r, tp, r, bt)] {
                        c.line(ax, ay, bx, by, 0.09, th.err);
                    }
                }
                let (cx, cy) = (x as f32 + 0.5 + O, y as f32 + 0.5 + O);
                match self.st[i] {
                    PLUS => {
                        c.line(cx - 0.22, cy, cx + 0.22, cy, 0.09, th.ink);
                        c.line(cx, cy - 0.22, cx, cy + 0.22, 0.09, th.ink);
                    }
                    MINUS => c.line(cx - 0.22, cy, cx + 0.22, cy, 0.09, th.ink),
                    BLANK => {
                        c.line(cx - 0.18, cy - 0.18, cx + 0.18, cy + 0.18, 0.06, th.ink_soft);
                        c.line(cx - 0.18, cy + 0.18, cx + 0.18, cy - 0.18, 0.06, th.ink_soft);
                    }
                    _ => {}
                }
            }
        }
        if v.scale >= 9.0 {
            let size = 0.6;
            for y in y0..y1 {
                for (kind, px) in [(0, 0.45), (1, bw + O + 0.55)] {
                    let t = self.target[kind][y];
                    if t >= 0 {
                        c.num(px, y as f32 + O + 0.5, size, self.line_colour(kind, y, th), t as u64);
                    }
                }
            }
            for x in x0..x1 {
                for (kind, py) in [(2, 0.45), (3, bh + O + 0.55)] {
                    let t = self.target[kind][x];
                    if t >= 0 {
                        c.num(x as f32 + O + 0.5, py, size, self.line_colour(kind, x, th), t as u64);
                    }
                }
            }
        }
        self.cursor.draw(v, th, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{Button, Input, key};

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "magnets",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=6,h=5", 0x3e99859d9bd08e34), ("w=5,h=6", 0x9b57e4360fb4fef4)],
            // A text over the cap and what is shown for it.
            &[("w=5,h=5", "w=5,h=6")],
        );
    }

    fn mk(w: usize, h: usize, hard: bool, strip: bool, seed: u64) -> Vec<u8> {
        make(w, h, hard, strip, &mut Rng::new(seed))
    }

    /// Independent count of the assignments meeting the rules and the shown counts.
    fn brute(d: &Decoded) -> usize {
        let t = &d.t;
        let (w, h) = (t.w, t.h);
        let n = t.anchor.len();
        let mut val = vec![0u8; w * h];
        let mut count = 0;
        fn rec(k: usize, n: usize, d: &Decoded, val: &mut Vec<u8>, count: &mut usize) {
            let t = &d.t;
            if k == n {
                let mut c = [vec![0; t.h], vec![0; t.h], vec![0; t.w], vec![0; t.w]];
                for (i, &v) in val.iter().enumerate() {
                    if v == PLUS || v == MINUS {
                        c[(v - 1) as usize][i / t.w] += 1;
                        c[2 + (v - 1) as usize][i % t.w] += 1;
                    }
                }
                if c != d.target && (0..4).any(|q| (0..c[q].len()).any(|i| d.shown[q][i] && c[q][i] != d.target[q][i]))
                {
                    return;
                }
                *count += 1;
                return;
            }
            let a = t.anchor[k] as usize;
            let b = t.partner(a);
            for (va, vb) in [(BLANK, BLANK), (PLUS, MINUS), (MINUS, PLUS)] {
                let ok = |c: usize, v: u8, val: &[u8]| {
                    v == BLANK || t.nbrs(c).iter().all(|&j| j == usize::MAX || val[j] != v)
                };
                if ok(a, va, val) && ok(b, vb, val) {
                    val[a] = va;
                    val[b] = vb;
                    rec(k + 1, n, d, val, count);
                    val[a] = 0;
                    val[b] = 0;
                }
            }
        }
        rec(0, n, d, &mut val, &mut count);
        count
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (w, h, hard, strip) in
            [(6, 5, false, false), (9, 8, false, true), (14, 12, true, true), (31, 30, false, false)]
        {
            for seed in 0..4 {
                let d = decode(&mk(w, h, hard, strip, seed)).unwrap();
                let t = &d.t;
                for (i, &v) in d.sol.iter().enumerate() {
                    let j = t.partner(i);
                    assert!(matches!((v, d.sol[j]), (BLANK, BLANK) | (PLUS, MINUS) | (MINUS, PLUS)));
                    for nb in t.nbrs(i) {
                        if nb != usize::MAX && v != BLANK && nb != j {
                            assert_ne!(d.sol[nb], v, "equal signs touch at {i}");
                        }
                    }
                }
                assert_eq!(d.target, counts(t, &d.sol));
                if strip && w * h <= EASY_PROVE {
                    assert!(d.shown.iter().any(|s| s.iter().any(|b| !b)), "nothing hidden");
                }
            }
        }
    }

    #[test]
    fn brute_force_agrees_with_uniqueness() {
        for (w, h) in [(3, 4), (4, 4), (5, 4), (4, 5), (6, 4), (3, 6), (6, 3)] {
            for hard in [false, true] {
                for strip in [false, true] {
                    for seed in 0..4 {
                        let d = decode(&mk(w, h, hard, strip, seed * 7 + 1)).unwrap();
                        assert_eq!(brute(&d), 1, "{w}x{h} hard={hard} strip={strip} seed {seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        for (w, h, strip) in [(6, 5, false), (10, 9, true), (7, 8, true)] {
            let desc = mk(w, h, false, strip, 5);
            let d = decode(&desc).unwrap();
            let mut game = crate::load("magnets", &desc).unwrap();
            let mut clicks = Vec::new();
            for (k, &a) in d.t.anchor.iter().enumerate() {
                let a = a as usize;
                let b = d.t.partner(a);
                match d.sol[a] {
                    PLUS => clicks.push((a, Button::Left, 1)),
                    MINUS => clicks.push((b, Button::Left, 1)),
                    _ => clicks.push((a, Button::Right, 1)),
                }
                let _ = k;
            }
            let last = clicks.len() - 1;
            for (n, (cell, button, _)) in clicks.into_iter().enumerate() {
                assert!(!game.solved(), "solved early");
                let (x, y) = ((cell % w) as f32 + 1.5, (cell / w) as f32 + 1.5);
                assert!(game.input(&Input::Down { x, y, button }));
                game.input(&Input::Up { x, y, button });
                if n == last {
                    assert!(game.solved(), "all clicked, not solved ({w}x{h})");
                }
            }
            assert!(game.undo() && !game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("magnets", "", "keys").unwrap();
        let d = decode(&desc).unwrap();
        let mut game = crate::load("magnets", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for &a in &d.t.anchor {
            let a = a as usize;
            let (cell, press) = match d.sol[a] {
                PLUS => (a, key::ENTER),
                MINUS => (d.t.partner(a), key::ENTER),
                _ => (a, 'x' as u32),
            };
            assert!(!game.solved());
            press_at(&mut *game, d.t.w, &mut at, cell, press);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn clicks_cycle_and_clash_is_counted() {
        let desc = mk(6, 5, false, false, 2);
        let d = decode(&desc).unwrap();
        let mut game = crate::load("magnets", &desc).unwrap();
        let a = d.t.anchor[0] as usize;
        let b = d.t.partner(a);
        let click = |g: &mut Box<dyn Game>, cell: usize, button| {
            let (x, y) = ((cell % 6) as f32 + 1.5, (cell / 6) as f32 + 1.5);
            g.input(&Input::Down { x, y, button });
        };
        let undec = |g: &dyn Game| g.status();
        let before = undec(&*game);
        click(&mut game, b, Button::Left);
        click(&mut game, b, Button::Left);
        click(&mut game, b, Button::Left);
        assert_eq!(before, undec(&*game), "three clicks return to undecided");
        click(&mut game, a, Button::Right);
        assert_ne!(before, undec(&*game));
        click(&mut game, a, Button::Right);
        assert_eq!(before, undec(&*game));
    }

    #[test]
    #[ignore = "slow in debug; run with --release -- --ignored"]
    fn enormous_board_is_timed() {
        let start = std::time::Instant::now();
        let desc = mk(2000, 1400, false, false, 1);
        println!("2000x1400 generated in {:?}, {} bytes", start.elapsed(), desc.len());
        let mut game = crate::load("magnets", &desc).unwrap();
        assert!(!game.solved());
        assert!(game.solve() && game.solved());
    }
}
