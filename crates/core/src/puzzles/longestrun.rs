//! Longest Run: colour every cell purple or yellow. A number's cell lies in
//! two straight runs of its own colour, one along its row and one along its
//! column, and the number is the length of the longer one.
//!
//! The rules are this collection's own. What makes them work is the "longer
//! of two": a number caps both runs but must be reached by only one of them,
//! so it can close a run, forbid joining two, or, when one direction is
//! blocked, demand the other.
//!
//! One number is worked out completely by [`arms`]: for each of its four
//! directions the set of distances the run can still reach, as a bit mask,
//! given the other three. [`Solver`] does this for one number at a time (and
//! for both colours where a number's colour is not known), which is all that
//! easy and normal boards need; hard ones also need [`Solver::probe`]: a cell
//! given one colour soon makes some number impossible, so it has the other.
//!
//! The generator draws a board, shows every number and takes them away in
//! batches. After a batch is gone the solver does what it still can; where it
//! is stuck, those numbers of the batch are put back that tell it something,
//! until it finishes. So the board is always one the solver finishes, which
//! proves the answer unique, and a batch costs one solve however large it is.
//! On small boards a batch is one number, and none is left that could go.

use crate::cursor::{Cursor, Keyed};
use crate::draw::{PALETTE, tint};
use crate::game::cell_at;
use crate::work::tick;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer, key,
};
use std::collections::VecDeque;

pub struct LongestRun;

const MAX_SIDE: usize = 2000;
/// The longest run the generator draws, so that every number is one digit.
const LONGEST: usize = 9;
/// How many numbers are worked out to see where a supposed colour leads.
const PROBE_LOOKS: usize = 30;
/// The most cells of a hard board: one of this size takes about 20 s to
/// generate in WebAssembly, and the time grows with the cells.
const HARD_CELLS: usize = 900_000;

const EASY: i64 = 0;
const HARD: i64 = 2;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &["easy", "normal", "hard"], EASY),
];

impl Puzzle for LongestRun {
    fn id(&self) -> &'static str {
        "longestrun"
    }
    fn name(&self) -> &'static str {
        "Longest Run"
    }
    fn blurb(&self) -> &'static str {
        "Colour every cell purple or yellow so that each number is the length of the longer of the two straight runs \
         of its colour through its cell."
    }
    fn help(&self) -> &'static str {
        "A number's cell lies in two straight runs of cells of its own colour, one along the row and one along the \
         column; the number is the length of the longer one (1: all its neighbours have the other colour). Every \
         board has exactly one answer. Easy: every number's colour is given, and looking at one number at a time is \
         enough. Normal: the numbers' colours are to be found too, from a few given cells. Hard: now and then suppose \
         a colour and see a number nearby become impossible; a hard board has at most 900,000 cells, and a larger size \
         asked for is made smaller in the same shape. Cells with a dot in the corner are given. Left click or tap \
         cycles a cell from empty to purple to yellow and back; right click goes the other way. Dragging paints what \
         the first cell got; dragging from a given cell paints its colour. A number fades when its runs are complete \
         and turns red when it can no longer be right. Keys: the arrows move a frame, Enter clicks its cell, X \
         right-clicks it, 1 and 2 colour it, Backspace clears it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6,diff=easy"),
            ("8×8", "w=8,h=8,diff=easy"),
            ("8×8 normal", "w=8,h=8,diff=normal"),
            ("10×10 hard", "w=10,h=10,diff=hard"),
            ("15×15 normal", "w=15,h=15,diff=normal"),
            ("20×20 hard", "w=20,h=20,diff=hard"),
            ("30×30 normal", "w=30,h=30,diff=normal"),
            ("100×100", "w=100,h=100,diff=easy"),
            ("1000×1000", "w=1000,h=1000,diff=easy"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        let (w, h) = sized(p.usize("w"), p.usize("h"), p.get("diff"));
        p.set("w", w as i64);
        p.set("h", h as i64);
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let diff = p.get("diff");
        let (w, h) = sized(p.usize("w"), p.usize("h"), diff);
        // A hard board should need supposing; a small one may need a few tries.
        let mut tries = if diff == HARD { 4000 / (w * h) } else { 0 };
        loop {
            let sol = picture(w, h, rng);
            let shown = prune(w, h, diff, &sol, rng);
            if tries > 0 && solves(w, h, false, &sol, &shown) {
                tries -= 1;
                continue;
            }
            let mut out = Writer::new();
            out.var(w as u64);
            out.var(h as u64);
            out.bytes(&pack(sol.iter().map(|&c| c == 2)));
            out.bytes(&pack(shown.iter().map(|s| s & NUMBER != 0)));
            out.bytes(&pack(shown.iter().map(|s| s & COLOUR != 0)));
            return Ok(out.0);
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(RunGame::parse(desc)?))
    }
}

/// The size of the board made: a hard one above [`HARD_CELLS`] is made smaller,
/// in the same shape.
fn sized(w: usize, h: usize, diff: i64) -> (usize, usize) {
    let cells = w as u64 * h as u64;
    if diff != HARD || cells <= HARD_CELLS as u64 {
        return (w, h);
    }
    let side = |s: usize| (s as u64 * s as u64 * HARD_CELLS as u64 / cells).isqrt() as usize;
    (side(w), side(h))
}

fn pack(bits: impl ExactSizeIterator<Item = bool>) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, b) in bits.enumerate() {
        out[i / 8] |= (b as u8) << (i % 8);
    }
    out
}

fn bit(bytes: &[u8], i: usize) -> bool {
    bytes[i / 8] >> (i % 8) & 1 == 1
}

// ------------------------------------------------------------------ rules

/// What is shown of a cell.
const NUMBER: u8 = 1;
const COLOUR: u8 = 2;

/// The length of the longer run through every cell of a full board.
fn numbers(w: usize, h: usize, col: &[u8]) -> Vec<u16> {
    let mut out = vec![0u16; w * h];
    let mut line = |start: usize, step: usize, len: usize| {
        let mut from = 0;
        for k in 1..=len {
            if k == len || col[start + k * step] != col[start + from * step] {
                for j in from..k {
                    let at = &mut out[start + j * step];
                    *at = (*at).max((k - from) as u16);
                }
                from = k;
            }
        }
    };
    (0..h).for_each(|y| line(y * w, 1, w));
    (0..w).for_each(|x| line(x, w, h));
    out
}

/// The four ways out of cell `i`: the step to the next cell and how many
/// cells there are, left, right, up and down.
fn ways(w: usize, h: usize, i: usize) -> [(isize, usize); 4] {
    let (x, y) = (i % w, i / w);
    [(-1, x), (1, w - 1 - x), (-(w as isize), y), (w as isize, h - 1 - y)]
}

/// For each way out of cell `i`, how far a run of colour `k` can still go
/// there, if the longer run through `i` is `n` (1 to [`LONGEST`]) cells: bit
/// `a` is set if some way to finish both runs takes exactly `a` cells that
/// way. `None` if there is no such way. Colours: 0 undecided, 1, 2.
fn arms(w: usize, h: usize, col: &[u8], i: usize, k: u8, n: usize) -> Option<[u16; 4]> {
    let far = ways(w, h, i).map(|(step, len)| {
        let mut mask = 0u16;
        for a in 0..n {
            let next = if a < len { col[(i as isize + step * (a as isize + 1)) as usize] } else { 3 - k };
            if next != k {
                mask |= 1 << a;
            }
            if next == 3 - k {
                break;
            }
        }
        mask
    });
    fit(far, n)
}

/// [`arms`] from the distances each way allows by itself.
fn fit(far: [u16; 4], n: usize) -> Option<[u16; 4]> {
    tick(1);
    let mirror = |m: u16| m.reverse_bits() >> (16 - n);
    // Both arms of a run of exactly n, and of a shorter one.
    let exact = |a: u16, b: u16| a & mirror(b);
    let short = |a: u16, b: u16| a & ((1u16 << (n - 1).saturating_sub(b.trailing_zeros() as usize)) - 1);
    let [l, r, u, d] = far;
    let (across, down) = (exact(l, r) != 0, exact(u, d) != 0);
    let (across_short, down_short) = (short(l, r) != 0, short(u, d) != 0);
    if !(across && (down || down_short) || down && across_short) {
        return None;
    }
    let pick = |a: u16, b: u16, other: bool, other_short: bool| {
        (if other || other_short { exact(a, b) } else { 0 }) | (if other { short(a, b) } else { 0 })
    };
    Some([
        pick(l, r, down, down_short),
        pick(r, l, down, down_short),
        pick(u, d, across, across_short),
        pick(d, u, across, across_short),
    ])
}

/// The bits kept beyond each end of a line, as many as a window holds.
const EDGE: usize = 16;

/// The solver's colours once more, a bit per cell and colour along every row
/// and every column, so that the cells each way from one are read at once.
/// Beyond the ends of a line both colours are set: an edge stops either.
struct Lines {
    w: usize,
    /// Bits from one row to the next, and from one column to the next.
    row: usize,
    column: usize,
    /// Where the columns start.
    columns: usize,
    bits: [Vec<u8>; 2],
    blank: Vec<u8>,
    /// Where a number is shown.
    numbers: Vec<u8>,
}

impl Lines {
    fn new(w: usize, h: usize) -> Lines {
        // Room for the edges and for reading four bytes from the last window.
        let stride = |len: usize| ((len + 2 * EDGE).div_ceil(8) + 4) * 8;
        let (row, column) = (stride(w), stride(h));
        let columns = h * row;
        let mut blank = vec![0u8; (columns + w * column) / 8];
        let mut edges = |start: usize, len: usize| {
            for k in (0..EDGE).chain(EDGE + len..2 * EDGE + len) {
                blank[(start + k) / 8] |= 1 << ((start + k) % 8);
            }
        };
        (0..h).for_each(|y| edges(y * row, w));
        (0..w).for_each(|x| edges(columns + x * column, h));
        let numbers = vec![0; blank.len()];
        Lines { w, row, column, columns, bits: [blank.clone(), blank.clone()], blank, numbers }
    }

    fn clear(&mut self) {
        self.bits.iter_mut().for_each(|b| b.copy_from_slice(&self.blank));
        self.numbers.fill(0);
    }

    /// Where cell `i` is in its row and in its column.
    fn places(&self, i: usize) -> [usize; 2] {
        let (x, y) = (i % self.w, i / self.w);
        [y * self.row + EDGE + x, self.columns + x * self.column + EDGE + y]
    }

    /// Give cell `i` colour `v`, or take it away again.
    fn flip(&mut self, i: usize, v: u8) {
        for at in self.places(i) {
            self.bits[v as usize - 1][at / 8] ^= 1 << (at % 8);
        }
    }

    /// Show a number at cell `i`, or take it away.
    fn number(&mut self, i: usize, shown: bool) {
        for at in self.places(i) {
            let bit = 1 << (at % 8);
            self.numbers[at / 8] = self.numbers[at / 8] & !bit | if shown { bit } else { 0 };
        }
    }

    /// The sixteen bits of a plane from `at` on.
    fn window(bits: &[u8], at: usize) -> u16 {
        let four = bits[at / 8..at / 8 + 4].try_into().expect("four bytes");
        (u32::from_le_bytes(four) >> (at % 8)) as u16
    }

    /// The sixteen cells after place `at` of a line, the nearest in bit 0.
    fn after(bits: &[u8], at: usize) -> u16 {
        Self::window(bits, at + 1)
    }

    /// The sixteen cells before it, likewise.
    fn before(bits: &[u8], at: usize) -> u16 {
        Self::window(bits, at - EDGE).reverse_bits()
    }

    /// What [`arms`] reads of the board for cell `i`.
    fn sight(&self, [across, down]: [usize; 2]) -> [[u16; 2]; 4] {
        let [one, two] = &self.bits;
        [
            [Self::before(one, across), Self::before(two, across)],
            [Self::after(one, across), Self::after(two, across)],
            [Self::before(one, down), Self::before(two, down)],
            [Self::after(one, down), Self::after(two, down)],
        ]
    }

    /// What [`arms`] reads of the board for a cell of colour `k` with number
    /// `n`, from the cell's [`Lines::sight`].
    fn far(sight: &[[u16; 2]; 4], k: u8, n: usize) -> [u16; 4] {
        // Not past the first cell of the other colour, nor onto one of its own.
        let open = |own: u16, other: u16| !(own & !other) & (other ^ other.wrapping_sub(1)) & ((1 << n) - 1);
        sight.map(|way| open(way[k as usize - 1], way[2 - k as usize]))
    }

    /// Calls `f` with each cell whose number can see cell `i`: near enough in
    /// its row or column, and not behind cells of both colours.
    fn seen_from(&self, i: usize, num: &[u8], mut f: impl FnMut(usize)) {
        let [across, down] = self.places(i);
        let [one, two] = &self.bits;
        let w = self.w as isize;
        let mut way = |read: fn(&[u8], usize) -> u16, at: usize, step: isize| {
            // Up to the first cell by which both colours have come by.
            let (a, b) = (read(one, at), read(two, at));
            let through = |m: u16| m ^ m.wrapping_sub(1);
            let reach = (through(a) | through(b)) as u32 & ((1 << LONGEST) - 1);
            let mut near = read(&self.numbers, at) as u32 & reach;
            while near != 0 {
                let d = near.trailing_zeros() as isize + 1;
                let j = (i as isize + step * d) as usize;
                if num[j] as isize >= d {
                    f(j);
                }
                near &= near - 1;
            }
        };
        way(Self::before, across, -1);
        way(Self::after, across, 1);
        way(Self::before, down, -w);
        way(Self::after, down, w);
    }
}

// ----------------------------------------------------------------- solver

struct Solver {
    w: usize,
    h: usize,
    hard: bool,
    /// 0 undecided, 1 or 2.
    col: Vec<u8>,
    /// The same colours by lines.
    lines: Lines,
    /// The numbers shown, 0 for none.
    num: Vec<u8>,
    left: usize,
    /// Numbers to work out.
    queue: VecDeque<u32>,
    queued: Vec<bool>,
    /// Cells to suppose a colour of (hard boards): those next to a change.
    doubts: VecDeque<u32>,
    doubted: Vec<bool>,
    /// The cells coloured while supposing, in order.
    trail: Vec<u32>,
    supposing: bool,
    found: Vec<(u32, u8)>,
}

impl Solver {
    fn new(w: usize, h: usize, hard: bool) -> Solver {
        let n = w * h;
        Solver {
            w,
            h,
            hard,
            col: vec![0; n],
            lines: Lines::new(w, h),
            num: vec![0; n],
            left: n,
            queue: VecDeque::new(),
            queued: vec![false; n],
            doubts: VecDeque::new(),
            doubted: vec![false; if hard { n } else { 0 }],
            trail: Vec::new(),
            supposing: false,
            found: Vec::new(),
        }
    }

    /// Start again with what `shown` says of the board `sol`.
    fn start(&mut self, sol: &[u8], nums: &[u8], shown: &[u8]) {
        self.left = 0;
        self.lines.clear();
        for (i, &s) in shown.iter().enumerate() {
            self.col[i] = if s & COLOUR != 0 { sol[i] } else { 0 };
            self.num[i] = if s & NUMBER != 0 { nums[i] } else { 0 };
            if self.col[i] != 0 {
                self.lines.flip(i, self.col[i]);
            }
            self.left += (self.col[i] == 0) as usize;
        }
        for (i, &s) in shown.iter().enumerate() {
            if s & NUMBER != 0 {
                self.lines.number(i, true);
                self.enqueue(i);
            }
            if s != 0 {
                self.doubt_around(i);
            }
        }
    }

    fn enqueue(&mut self, i: usize) {
        if !self.queued[i] {
            self.queued[i] = true;
            self.queue.push_back(i as u32);
        }
    }

    fn doubt_around(&mut self, i: usize) {
        if !self.hard || self.supposing {
            return;
        }
        let (x, y) = (i % self.w, i / self.w);
        for yy in y.saturating_sub(1)..=(y + 1).min(self.h - 1) {
            for xx in x.saturating_sub(1)..=(x + 1).min(self.w - 1) {
                let j = yy * self.w + xx;
                if self.col[j] == 0 && !self.doubted[j] {
                    self.doubted[j] = true;
                    self.doubts.push_back(j as u32);
                }
            }
        }
    }

    /// Suppose colours of every undecided cell again. True, for use in a chain.
    fn doubt_all(&mut self) -> bool {
        for i in 0..if self.hard { self.col.len() } else { 0 } {
            if self.col[i] == 0 && !self.doubted[i] {
                self.doubted[i] = true;
                self.doubts.push_back(i as u32);
            }
        }
        true
    }

    /// False if the cell has the other colour already.
    fn assign(&mut self, i: usize, v: u8) -> bool {
        if self.col[i] != 0 {
            return self.col[i] == v;
        }
        self.col[i] = v;
        self.lines.flip(i, v);
        self.left -= 1;
        if self.supposing {
            self.trail.push(i as u32);
        }
        let (queue, queued) = (&mut self.queue, &mut self.queued);
        let mut add = |j: usize| {
            if !queued[j] {
                queued[j] = true;
                queue.push_back(j as u32);
            }
        };
        self.lines.seen_from(i, &self.num, &mut add);
        if self.num[i] != 0 {
            add(i);
        }
        self.doubt_around(i);
        true
    }

    /// What follows for the cells around number `i` if its colour is `k`;
    /// false if it cannot be.
    fn follows(&self, i: usize, sight: &[[u16; 2]; 4], k: u8, mut f: impl FnMut(usize, u8)) -> bool {
        let n = self.num[i] as usize;
        let Some(arms) = fit(Lines::far(sight, k, n), n) else { return false };
        for ((step, len), mask) in ways(self.w, self.h, i).into_iter().zip(arms) {
            let least = mask.trailing_zeros() as usize;
            let closed = mask.is_power_of_two() && least < len;
            for d in 1..=least + closed as usize {
                let j = (i as isize + step * d as isize) as usize;
                if self.col[j] == 0 {
                    f(j, if d <= least { k } else { 3 - k });
                }
            }
        }
        true
    }

    /// Work out everything number `i` says by itself. False if it cannot hold.
    fn look(&mut self, i: usize) -> bool {
        let mut found = std::mem::take(&mut self.found);
        found.clear();
        let known = self.col[i];
        let sight = self.lines.sight(self.lines.places(i));
        let possible = if known != 0 {
            self.follows(i, &sight, known, |j, v| found.push((j as u32, v)))
        } else {
            let one = self.follows(i, &sight, 1, |j, v| found.push((j as u32, v)));
            let split = found.len();
            let two = self.follows(i, &sight, 2, |j, v| found.push((j as u32, v)));
            if one && two {
                // Only what both colours have in common.
                let mut kept = 0;
                for at in 0..split {
                    if found[split..].contains(&found[at]) {
                        found[kept] = found[at];
                        kept += 1;
                    }
                }
                found.truncate(kept);
            } else {
                found.push((i as u32, if one { 1 } else { 2 }));
            }
            one || two
        };
        let fits = possible && found.iter().all(|&(j, v)| self.assign(j as usize, v));
        self.found = found;
        fits
    }

    /// Work through the queue, at most `looks` numbers. False if one cannot hold.
    fn run(&mut self, mut looks: usize) -> bool {
        while looks > 0
            && let Some(i) = self.queue.pop_front()
        {
            self.queued[i as usize] = false;
            looks -= 1;
            if !self.look(i as usize) {
                return false;
            }
        }
        true
    }

    /// Suppose colour `v` of cell `i` (with an empty queue), and take it back:
    /// true if it soon makes a number impossible.
    fn probe(&mut self, i: usize, v: u8) -> bool {
        self.supposing = true;
        let fails = !self.assign(i, v) || !self.run(PROBE_LOOKS);
        while let Some(j) = self.queue.pop_front() {
            self.queued[j as usize] = false;
        }
        self.left += self.trail.len();
        for j in self.trail.drain(..) {
            let j = j as usize;
            self.lines.flip(j, self.col[j]);
            self.col[j] = 0;
        }
        self.supposing = false;
        fails
    }

    /// Everything that can be found out; true if that is the whole board.
    fn solve(&mut self) -> bool {
        loop {
            let held = self.run(usize::MAX);
            debug_assert!(held, "a true number cannot hold");
            if self.left == 0 {
                break;
            }
            let Some(i) = self.doubts.pop_front() else { return false };
            let i = i as usize;
            self.doubted[i] = false;
            if self.col[i] == 0 {
                if self.probe(i, 1) {
                    self.assign(i, 2);
                } else if self.probe(i, 2) {
                    self.assign(i, 1);
                }
            }
        }
        for j in self.doubts.drain(..) {
            self.doubted[j as usize] = false;
        }
        true
    }
}

// -------------------------------------------------------------- generator

/// A random full board of colours 1 and 2 with no run above [`LONGEST`]. Cells
/// often take the colour of the one before them or above, for runs of all
/// lengths.
fn picture(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let mut col = vec![0u8; w * h];
    let mut above = vec![0usize; w]; // length of the run that ends above
    let mut y = 0;
    while y < h {
        let mut run = 0;
        let mut whole = true;
        for (x, &above) in above.iter().enumerate() {
            let i = y * w + x;
            let left = if x > 0 { col[i - 1] } else { 0 };
            let up = if y > 0 { col[i - w] } else { 0 };
            let mut c = match rng.below(100) {
                0..20 if left != 0 => left,
                20..40 if up != 0 => up,
                _ => 1 + rng.below(2) as u8,
            };
            let full = |c: u8| c == left && run >= LONGEST || c == up && above >= LONGEST;
            if full(c) {
                c = 3 - c;
                if full(c) {
                    whole = false; // both are ruled out: draw the row again
                    break;
                }
            }
            run = if c == left { run + 1 } else { 1 };
            col[i] = c;
        }
        if whole {
            for (x, run) in above.iter_mut().enumerate() {
                let i = y * w + x;
                *run = if y > 0 && col[i] == col[i - w] { *run + 1 } else { 1 };
            }
            y += 1;
        }
    }
    col
}

/// How many batches a board's `clues` are taken away in: one each on a small
/// board, fewer on a large one, so that the time stays in bounds. Supposing
/// makes a solve some ten times as long.
fn batches(cells: usize, clues: usize, hard: bool) -> usize {
    (if hard { 300_000 } else { 3_000_000 } / cells).clamp(3, clues.max(3))
}

/// What to show of the board `sol` so that the solver finishes it.
fn prune(w: usize, h: usize, diff: i64, sol: &[u8], rng: &mut Rng) -> Vec<u8> {
    let n = w * h;
    let nums: Vec<u8> = numbers(w, h, sol).iter().map(|&n| n as u8).collect();
    let mut s = Solver::new(w, h, false);
    let mut shown = vec![if diff == EASY { NUMBER | COLOUR } else { NUMBER }; n];
    let mut clues: Vec<(u32, u8)> = Vec::with_capacity(n);
    if diff == EASY {
        clues.extend((0..n as u32).map(|i| (i, NUMBER | COLOUR)));
    } else {
        // Give a colour wherever all the numbers together do not get on.
        let mut order: Vec<u32> = (0..n as u32).collect();
        rng.shuffle(&mut order);
        s.start(sol, &nums, &shown);
        let mut next = order.iter();
        while !s.solve() {
            let i = *next.find(|&&i| s.col[i as usize] == 0).expect("an undecided cell is left");
            shown[i as usize] |= COLOUR;
            s.assign(i as usize, sol[i as usize]);
            clues.push((i, COLOUR));
        }
        clues.extend(order.iter().map(|&i| (i, NUMBER)));
    }
    thin(&mut s, sol, &nums, &mut shown, clues, rng);
    if diff == HARD {
        // What is left is enough for one number at a time: take more away.
        let mut s = Solver::new(w, h, true);
        let clue = |i: usize, what: u8| (shown[i] & what != 0).then_some((i as u32, what));
        let clues = (0..n).flat_map(|i| [clue(i, NUMBER), clue(i, COLOUR)]).flatten().collect();
        thin(&mut s, sol, &nums, &mut shown, clues, rng);
    }
    shown
}

/// Take away those of `clues` that the solver can do without.
fn thin(s: &mut Solver, sol: &[u8], nums: &[u8], shown: &mut [u8], mut clues: Vec<(u32, u8)>, rng: &mut Rng) {
    rng.shuffle(&mut clues);
    let size = clues.len().div_ceil(batches(sol.len(), clues.len(), s.hard));
    for batch in clues.chunks(size) {
        for &(i, what) in batch {
            shown[i as usize] &= !what;
        }
        s.start(sol, nums, shown);
        let mut gone: Vec<(u32, u8)> = batch.to_vec();
        // Numbers come back before bare colours: they are the better clues.
        gone.sort_by_key(|&(_, what)| what == COLOUR);
        while !s.solve() {
            let before = gone.len();
            gone.retain(|&(i, what)| {
                let c = i as usize;
                if s.left == 0 || !s.helps(c, what, nums[c], sol[c]) {
                    return true;
                }
                shown[c] |= what;
                s.solve();
                false
            });
            if gone.len() == before {
                // None tells anything alone: put some back all the same (one of
                // a small batch). With all back, a hard board may still be
                // stuck, since how far a supposed colour is followed depends
                // on what is found first: look at every cell again, then give
                // one.
                if gone.is_empty() {
                    if s.doubt_all() && s.solve() {
                        break;
                    }
                    let open = s.col.iter().position(|&c| c == 0).expect("an undecided cell is left");
                    gone.push((open as u32, COLOUR));
                }
                for (i, what) in gone.split_off(gone.len() - gone.len().div_ceil(64)) {
                    let c = i as usize;
                    shown[c] |= what;
                    s.tell(c, what, nums[c], sol[c]);
                }
            }
        }
    }
}

impl Solver {
    /// Add a clue to a board that is being solved.
    fn tell(&mut self, i: usize, what: u8, num: u8, colour: u8) {
        if what & NUMBER != 0 {
            self.num[i] = num;
            self.lines.number(i, true);
            self.enqueue(i);
            self.doubt_around(i);
        }
        if what & COLOUR != 0 {
            self.assign(i, colour);
        }
    }

    /// Add a clue (with an empty queue) if it tells something at once.
    fn helps(&mut self, i: usize, what: u8, num: u8, colour: u8) -> bool {
        let before = self.left;
        if what & COLOUR != 0 && self.col[i] == 0 {
            self.tell(i, what, num, colour);
            return true;
        }
        if what & NUMBER != 0 {
            self.num[i] = num;
            self.lines.number(i, true);
            self.look(i);
            if self.left == before {
                self.num[i] = 0;
                self.lines.number(i, false);
            }
        }
        self.left != before
    }
}

fn solves(w: usize, h: usize, hard: bool, sol: &[u8], shown: &[u8]) -> bool {
    let nums: Vec<u8> = numbers(w, h, sol).iter().map(|&n| n as u8).collect();
    let mut s = Solver::new(w, h, hard);
    s.start(sol, &nums, shown);
    loop {
        let before = s.left;
        if s.solve() {
            return true;
        }
        if !hard || s.left == before {
            return false;
        }
        s.doubt_all();
    }
}

// ------------------------------------------------------------------- game

#[derive(Debug)]
pub enum RunMove {
    Set(u32, u8),
    /// Several cells at once (Solve), as (cell, state).
    Many(Vec<(u32, u8)>),
}

/// How a number stands.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Open,
    /// Right, and both its runs are closed.
    Met,
    /// It can no longer be right.
    Wrong,
}

struct RunGame {
    w: usize,
    h: usize,
    /// The stored answer: a bit per cell, set for colour 2.
    sol: Vec<u8>,
    /// A bit per cell whose colour is given.
    given: Vec<u8>,
    /// Shown number per cell, 0 where none.
    num: Vec<u8>,
    /// 0 undecided, 1 purple, 2 yellow.
    st: Vec<u8>,
    mark: Vec<Mark>,
    undecided: usize,
    wrong: usize,
    paint: Option<u8>,
    cursor: Cursor,
}

impl RunGame {
    fn parse(desc: &[u8]) -> Result<RunGame, String> {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let n = w * h;
        let sol = r.take(n.div_ceil(8))?.to_vec();
        let shown = r.take(n.div_ceil(8))?.to_vec();
        let given = r.take(n.div_ceil(8))?.to_vec();
        let all: Vec<u8> = (0..n).map(|i| 1 + bit(&sol, i) as u8).collect();
        let nums = numbers(w, h, &all);
        if (0..n).any(|i| bit(&shown, i) && nums[i] as usize > LONGEST) {
            return Err("a run is too long".into());
        }
        let num = (0..n).map(|i| if bit(&shown, i) { nums[i] as u8 } else { 0 }).collect();
        let st: Vec<u8> = (0..n).map(|i| if bit(&given, i) { all[i] } else { 0 }).collect();
        let undecided = st.iter().filter(|&&s| s == 0).count();
        let mut game = RunGame {
            w,
            h,
            sol,
            given,
            num,
            st,
            mark: vec![Mark::Open; n],
            undecided,
            wrong: 0,
            paint: None,
            cursor: Cursor::new(w, h),
        };
        (0..n).for_each(|i| game.judge(i));
        Ok(game)
    }

    fn truth(&self, i: usize) -> u8 {
        1 + bit(&self.sol, i) as u8
    }

    /// See how the number of cell `i` stands, if it has one.
    fn judge(&mut self, i: usize) {
        let n = self.num[i] as usize;
        if n == 0 {
            return;
        }
        let can = |k: u8| arms(self.w, self.h, &self.st, i, k, n);
        let now = match self.st[i] {
            0 if can(1).is_some() || can(2).is_some() => Mark::Open,
            0 => Mark::Wrong,
            k => match can(k) {
                None => Mark::Wrong,
                Some(arms) if arms.iter().all(|a| a.is_power_of_two()) && self.closed(i, k, arms) => Mark::Met,
                Some(_) => Mark::Open,
            },
        };
        self.wrong = self.wrong + (now == Mark::Wrong) as usize - (self.mark[i] == Mark::Wrong) as usize;
        self.mark[i] = now;
    }

    /// Whether the cells of both runs, and those that end them, are coloured.
    fn closed(&self, i: usize, k: u8, arms: [u16; 4]) -> bool {
        ways(self.w, self.h, i).into_iter().zip(arms).all(|((step, len), arm)| {
            let a = arm.trailing_zeros() as usize;
            let at = |d: usize| self.st[(i as isize + step * d as isize) as usize];
            (1..=a).all(|d| at(d) == k) && (a == len || at(a + 1) == 3 - k)
        })
    }

    fn put(&mut self, i: usize, new: u8) {
        self.undecided = self.undecided + (new == 0) as usize - (self.st[i] == 0) as usize;
        self.st[i] = new;
    }

    fn set(&mut self, i: usize, new: u8) {
        self.put(i, new);
        self.judge(i);
        // Walls of both colours hide nothing here: a cell between may be the
        // one that changed back, so every number in reach is looked at.
        for (step, len) in ways(self.w, self.h, i) {
            for d in 1..=len.min(LONGEST) {
                let j = (i as isize + step * d as isize) as usize;
                if self.num[j] as usize >= d {
                    self.judge(j);
                }
            }
        }
    }

    /// Left cycles a cell from empty to purple to yellow and back, right the other way.
    fn click(&self, i: usize, button: Button) -> Act<RunMove> {
        if button == Button::Middle || bit(&self.given, i) {
            return Act::None;
        }
        let by = if button == Button::Left { 1 } else { 2 };
        Act::Move(RunMove::Set(i as u32, (self.st[i] + by) % 3))
    }
}

impl Rules for RunGame {
    type Move = RunMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<RunMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag paints what the first cell got, or the colour given there.
                self.paint = match (&act, cell) {
                    (Act::Move(RunMove::Set(_, new)), _) => Some(*new),
                    (_, Some(i)) if button != Button::Middle => Some(self.st[i]),
                    _ => None,
                };
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, .. } => match (self.paint, cell_at(x, y, self.w, self.h)) {
                (Some(p), Some(i)) if self.st[i] != p && !bit(&self.given, i) => Act::Move(RunMove::Set(i as u32, p)),
                _ => Act::None,
            },
            Input::Up { .. } => {
                self.paint = None;
                Act::None
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => {
                    let new = match code {
                        49 => 1,
                        50 => 2,
                        key::BACKSPACE => 0,
                        _ => return Act::None,
                    };
                    match self.cursor.cell() {
                        Some(i) if self.st[i] != new && !bit(&self.given, i) => Act::Move(RunMove::Set(i as u32, new)),
                        _ => Act::None,
                    }
                }
            },
        }
    }

    fn label(&self, mv: &RunMove) -> Option<String> {
        let RunMove::Set(i, s) = *mv else { return None };
        let what = ["cleared", "purple", "yellow"][s as usize];
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn apply(&mut self, mv: RunMove) -> RunMove {
        match mv {
            RunMove::Set(i, new) => {
                let old = self.st[i as usize];
                self.set(i as usize, new);
                RunMove::Set(i, old)
            }
            RunMove::Many(list) => {
                // Many at once: colour them all, then look at every number once.
                let bulk = list.len() > self.st.len() / 16;
                let mut back = Vec::with_capacity(list.len());
                for &(i, new) in &list {
                    back.push((i, self.st[i as usize]));
                    if bulk {
                        self.put(i as usize, new);
                    } else {
                        self.set(i as usize, new);
                    }
                }
                if bulk {
                    (0..self.st.len()).for_each(|i| self.judge(i));
                }
                RunMove::Many(back)
            }
        }
    }

    fn solved(&self) -> bool {
        self.undecided == 0 && self.wrong == 0
    }

    fn solve_move(&self) -> RunMove {
        let wrong = (0..self.st.len()).filter(|&i| self.st[i] != self.truth(i));
        RunMove::Many(wrong.map(|i| (i as u32, self.truth(i))).collect())
    }

    fn solve_steps(&self) -> Option<Vec<RunMove>> {
        let RunMove::Many(cells) = self.solve_move() else { return None };
        Some(crate::game::pieces(cells).into_iter().map(RunMove::Many).collect())
    }

    fn status(&self) -> String {
        if self.solved() {
            return "Solved.".into();
        }
        let some = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let cells = some(self.undecided, "cell");
        if self.wrong == 0 {
            format!("{cells} to colour.")
        } else {
            format!("{cells} to colour, {} wrong.", some(self.wrong, "number"))
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let own = [t.cell, PALETTE[4], PALETTE[3]];
        for y in (y0..y1).step_by(s) {
            let row = &self.st[y * w..][..w];
            let mut x = x0;
            while x < x1 {
                let start = x;
                let k = row[x];
                x += s;
                while x < x1 && row[x] == k {
                    x += s;
                }
                let (width, height) = (x.min(w) - start, s.min(h - y));
                c.rect(start as f32, y as f32, width as f32, height as f32, own[k as usize]);
            }
        }
        if s > 1 {
            c.frame(t, w, h);
            self.cursor.draw(v, t, c);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        if v.scale >= 9.0 {
            // Both colours are light enough for dark text, in either theme.
            let dark = Theme::LIGHT.ink;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let (fx, fy) = (x as f32, y as f32);
                    let k = self.st[i] as usize;
                    if bit(&self.given, i) {
                        c.disc(fx + 0.15, fy + 0.15, 0.065, dark);
                    }
                    if self.num[i] == 0 {
                        continue;
                    }
                    let ink = match self.mark[i] {
                        Mark::Wrong => {
                            c.disc(fx + 0.5, fy + 0.5, 0.36, t.err_bg);
                            t.err
                        }
                        Mark::Met => tint(own[k], dark, 40, 100),
                        Mark::Open if k == 0 => t.ink,
                        Mark::Open => dark,
                    };
                    c.num(fx + 0.5, fy + 0.5, 0.6, ink, self.num[i] as u64);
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
    use crate::work::{counted, within};
    use crate::{generate, load};

    fn parsed(params: &str, seed: &str) -> (Vec<u8>, RunGame) {
        let d = generate("longestrun", params, seed).unwrap();
        let g = RunGame::parse(&d).unwrap();
        (d, g)
    }

    fn click(game: &mut dyn Game, i: usize, w: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    /// The rule as the player reads it, counted cell by cell.
    fn longer_run(w: usize, h: usize, at: impl Fn(usize, usize) -> u8, x: usize, y: usize) -> usize {
        let c = at(x, y);
        let left = (0..x).rev().take_while(|&x| at(x, y) == c).count();
        let right = (x + 1..w).take_while(|&x| at(x, y) == c).count();
        let up = (0..y).rev().take_while(|&y| at(x, y) == c).count();
        let down = (y + 1..h).take_while(|&y| at(x, y) == c).count();
        (left + right).max(up + down) + 1
    }

    /// Boards that agree with every clue, by trying all of them.
    fn count_answers(g: &RunGame) -> usize {
        let n = g.w * g.h;
        (0..1u32 << n)
            .filter(|bits| {
                let at = |x: usize, y: usize| 1 + (bits >> (y * g.w + x) & 1) as u8;
                (0..n).all(|i| {
                    let (x, y) = (i % g.w, i / g.w);
                    (!bit(&g.given, i) || at(x, y) == g.st[i])
                        && (g.num[i] == 0 || longer_run(g.w, g.h, at, x, y) == g.num[i] as usize)
                })
            })
            .count()
    }

    #[test]
    fn small_boards_have_exactly_one_answer() {
        for (size, seeds) in [("w=3,h=3", 12), ("w=4,h=4", 12), ("w=6,h=3", 4), ("w=3,h=6", 4), ("w=5,h=4", 2)] {
            for diff in ["easy", "normal", "hard"] {
                for seed in 0..seeds {
                    let (_, g) = parsed(&format!("{size},diff={diff}"), &format!("s{seed}"));
                    assert_eq!(count_answers(&g), 1, "{size} {diff} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn numbers_tell_the_longer_run() {
        for (params, seed) in [("w=9,h=7", "a"), ("w=40,h=25,diff=normal", "b"), ("w=3,h=60,diff=easy", "c")] {
            let (_, g) = parsed(params, seed);
            let mut shown = 0;
            for i in (0..g.w * g.h).filter(|&i| g.num[i] != 0) {
                let n = longer_run(g.w, g.h, |x, y| g.truth(y * g.w + x), i % g.w, i / g.w);
                assert_eq!((g.num[i] as usize, n <= LONGEST), (n, true), "{params} cell {i}");
                shown += 1;
            }
            assert!(shown * 10 > g.w * g.h && shown * 2 < g.w * g.h, "{params}: {shown} numbers");
        }
    }

    /// What one number says is all it says: the same as trying every way to
    /// colour the cells in its row and column.
    #[test]
    fn one_number_is_worked_out_completely() {
        let (w, h) = (5, 4);
        let mut rng = Rng::new(5);
        let (mut impossible, mut told) = (0, 0);
        for _ in 0..400 {
            let i = rng.below(w * h);
            let (x, y) = (i % w, i / w);
            let mut s = Solver::new(w, h, false);
            for c in &mut s.col {
                *c = if rng.below(2) == 0 { 0 } else { 1 + rng.below(2) as u8 };
            }
            for c in 0..w * h {
                if s.col[c] != 0 {
                    s.lines.flip(c, s.col[c]);
                }
            }
            s.num[i] = 1 + rng.below(5) as u8;
            let cross: Vec<usize> = (0..w * h).filter(|c| (c % w == x || c / w == y) && s.col[*c] == 0).collect();
            let mut can = vec![0u8; w * h];
            for bits in 0..1u32 << cross.len() {
                let mut col = s.col.clone();
                cross.iter().enumerate().for_each(|(k, &c)| col[c] = 1 + (bits >> k & 1) as u8);
                if longer_run(w, h, |x, y| col[y * w + x], x, y) == s.num[i] as usize {
                    cross.iter().for_each(|&c| can[c] |= col[c]);
                }
            }
            let before = s.col.clone();
            let possible = s.look(i) && s.look(i);
            assert_eq!(possible, cross.is_empty() && s.look(i) || can.iter().any(|&c| c != 0), "{before:?} {i}");
            if !possible {
                impossible += 1;
                continue;
            }
            for &c in &cross {
                let want = if can[c] == 3 { 0 } else { can[c] };
                assert_eq!(s.col[c], want, "{before:?}: {} at {i}, cell {c}", s.num[i]);
                told += (want != 0) as usize;
            }
        }
        assert!(impossible > 20 && told > 100, "{impossible} {told}");
    }

    /// The clues of a board, as the solver takes them.
    fn clues(g: &RunGame) -> (Vec<u8>, Vec<u8>) {
        let n = g.w * g.h;
        let shown = |i| if g.num[i] != 0 { NUMBER } else { 0 } | if bit(&g.given, i) { COLOUR } else { 0 };
        ((0..n).map(|i| g.truth(i)).collect(), (0..n).map(shown).collect())
    }

    #[test]
    fn large_hard_boards_are_made_smaller_and_say_so() {
        let n = |p: &str| crate::normalize("longestrun", p).unwrap();
        assert_eq!(n("w=1000,h=1000,diff=hard"), "w=948,h=948,diff=hard");
        assert_eq!(n("w=2000,h=500,diff=hard"), "w=1897,h=474,diff=hard");
        assert_eq!(n("w=2000,h=3,diff=hard"), "w=2000,h=3,diff=hard");
        for same in ["w=900,h=1000,diff=hard", "w=2000,h=2000,diff=normal", "w=1000,h=1000,diff=easy"] {
            assert_eq!(n(same), same);
        }
        for side in [3, 4, 700, 949, 1999, 2000] {
            let (w, h) = sized(side, 2000, HARD);
            assert!(w * h <= HARD_CELLS && w >= 3 && h >= 3, "{side}: {w}x{h}");
            assert_eq!(sized(w, h, HARD), (w, h));
        }
    }

    #[test]
    fn the_solver_reads_lines_as_cells() {
        let (w, h) = (23, 14);
        let mut rng = Rng::from_text("lines");
        let col: Vec<u8> = (0..w * h).map(|_| [0, 1, 1, 1, 2, 2, 2][rng.below(7)]).collect();
        let num: Vec<u8> = (0..w * h).map(|_| rng.below(10) as u8).collect();
        let mut lines = Lines::new(w, h);
        for i in 0..w * h {
            if col[i] != 0 {
                lines.flip(i, col[i]);
            }
            lines.number(i, num[i] != 0);
        }
        for i in 0..w * h {
            let sight = lines.sight(lines.places(i));
            for (k, n) in (1..=2).flat_map(|k| (1..=LONGEST).map(move |n| (k, n))) {
                assert_eq!(fit(Lines::far(&sight, k, n), n), arms(w, h, &col, i, k, n), "cell {i}, {k}, {n}");
            }
            let mut want = Vec::new();
            for (step, len) in ways(w, h, i) {
                let mut between = 0;
                for d in 1..=len.min(LONGEST) {
                    let j = (i as isize + step * d as isize) as usize;
                    if num[j] as usize >= d {
                        want.push(j);
                    }
                    between |= col[j];
                    if between == 3 {
                        break;
                    }
                }
            }
            let mut seen = Vec::new();
            lines.seen_from(i, &num, |j| seen.push(j));
            assert_eq!(seen, want, "cell {i}");
        }
    }

    #[test]
    fn levels_need_what_they_say() {
        for seed in 0..8 {
            let seed = format!("level{seed}");
            let (_, easy) = parsed("w=9,h=9,diff=easy", &seed);
            let (sol, shown) = clues(&easy);
            assert!(shown.iter().all(|&s| s == 0 || s == NUMBER | COLOUR), "easy numbers have their colours");
            assert!(solves(9, 9, false, &sol, &shown));
            let (_, normal) = parsed("w=9,h=9,diff=normal", &seed);
            let (sol, shown) = clues(&normal);
            assert!(solves(9, 9, false, &sol, &shown));
            assert!(shown.iter().filter(|&&s| s & COLOUR != 0).count() < 15, "few colours are given");
            let (_, hard) = parsed("w=9,h=9,diff=hard", &seed);
            let (sol, shown) = clues(&hard);
            assert!(!solves(9, 9, false, &sol, &shown), "{seed}: hard needs supposing");
            assert!(solves(9, 9, true, &sol, &shown), "{seed}: and no more");
        }
    }

    /// On a small board no clue can go.
    #[test]
    fn nothing_shown_is_idle() {
        for (params, what) in [("w=7,h=7,diff=easy", NUMBER | COLOUR), ("w=7,h=7,diff=normal", NUMBER)] {
            let (_, g) = parsed(params, "idle");
            let (sol, shown) = clues(&g);
            for i in (0..49).filter(|&i| shown[i] & what == what) {
                let mut less = shown.clone();
                less[i] &= !what;
                assert!(!solves(7, 7, false, &sol, &less), "{params}: cell {i}");
            }
        }
    }

    #[test]
    fn generating_grows_with_the_board() {
        let (_, work) = counted(|| generate("longestrun", "w=600,h=600,diff=easy", "work").unwrap());
        within(work, 150, 360_000);
    }

    #[test]
    fn clicking_the_answer_wins_and_a_wrong_cell_does_not() {
        for (params, seed) in [("w=6,h=5", "a"), ("w=12,h=12,diff=hard", "b"), ("w=60,h=40,diff=normal", "c")] {
            let (d, g) = parsed(params, seed);
            let mut game = load("longestrun", &d).unwrap();
            let open: Vec<usize> = (0..g.w * g.h).filter(|&i| !bit(&g.given, i)).collect();
            for &i in &open {
                assert!(!game.solved(), "{params}: solved early");
                click(&mut *game, i, g.w, if g.truth(i) == 1 { Button::Left } else { Button::Right });
            }
            assert!(game.solved(), "{params}");
            assert_eq!(game.status(), "Solved.");
            for &i in &open[..5] {
                click(&mut *game, i, g.w, if g.truth(i) == 1 { Button::Left } else { Button::Right });
                assert!(!game.solved() && game.status().contains("wrong"), "{params}: {}", game.status());
                assert!(game.undo() && game.solved());
            }
            // A given cell stays as it is.
            let given = (0..g.w * g.h).find(|&i| bit(&g.given, i)).unwrap();
            click(&mut *game, given, g.w, Button::Left);
            assert!(game.solved());
        }
    }

    /// The marks and counts kept while playing are those of a fresh look.
    #[test]
    fn marks_are_kept_right() {
        let (_, mut g) = parsed("w=14,h=11,diff=normal", "marks");
        let mut rng = Rng::new(3);
        for step in 0..3000 {
            let i = rng.below(g.st.len());
            let v = if rng.below(3) > 0 { g.truth(i) } else { rng.below(3) as u8 };
            if !bit(&g.given, i) {
                g.apply(RunMove::Set(i as u32, v));
            }
            if step % 20 == 0 {
                let (marks, wrong) = (g.mark.clone(), g.wrong);
                (0..g.st.len()).for_each(|i| g.judge(i));
                assert!(marks == g.mark && wrong == g.wrong, "step {step}");
                assert_eq!(g.undecided, g.st.iter().filter(|&&s| s == 0).count());
            }
        }
        let all = g.solve_move();
        g.apply(all);
        assert!(g.solved() && (0..g.st.len()).all(|i| g.num[i] == 0 || g.mark[i] == Mark::Met));
    }

    #[test]
    fn keys_alone_win() {
        let (d, g) = parsed("w=7,h=6,diff=normal", "keys");
        for digits in [false, true] {
            let mut game = load("longestrun", &d).unwrap();
            game.input(&Input::Key(key::RIGHT));
            let mut at = 0;
            for i in (0..g.w * g.h).filter(|&i| !bit(&g.given, i)) {
                assert!(!game.solved());
                let code = match (digits, g.truth(i)) {
                    (false, 1) => key::ENTER,
                    (false, _) => 'x' as u32,
                    (true, k) => '0' as u32 + k as u32,
                };
                press_at(&mut *game, g.w, &mut at, i, code);
            }
            assert!(game.solved(), "{}", game.status());
        }
    }

    #[test]
    fn a_drag_paints_and_a_given_cell_lends_its_colour() {
        let (d, g) = parsed("w=9,h=9", "drag");
        let mut game = load("longestrun", &d).unwrap();
        let before = game.status();
        let row = (0..9).find(|&y| !bit(&g.given, y * 9) && !bit(&g.given, y * 9 + 1)).unwrap();
        let y = row as f32 + 0.5;
        let button = Button::Left;
        game.input(&Input::Down { x: 0.5, y, button });
        game.input(&Input::Drag { x: 1.5, y, button });
        game.input(&Input::Up { x: 1.5, y, button });
        assert_ne!(game.status(), before);
        assert!(game.undo());
        assert_eq!(game.status(), before, "one stroke is undone at once");

        let (i, j) =
            (0..80).map(|i| (i, i + 1)).find(|&(i, j)| j % 9 != 0 && bit(&g.given, i) && !bit(&g.given, j)).unwrap();
        let mut g = g;
        let at = |i: usize| ((i % 9) as f32 + 0.5, (i / 9) as f32 + 0.5);
        let ((x, y), (to, _)) = (at(i), at(j));
        assert!(matches!(g.input(&Input::Down { x, y, button }), Act::None));
        let Act::Move(RunMove::Set(c, v)) = g.input(&Input::Drag { x: to, y, button }) else { panic!("no move") };
        assert_eq!((c as usize, v), (j, g.st[i]));
    }

    #[test]
    fn a_number_too_long_is_an_error() {
        // A 12 cell run with its number shown.
        let mut out = Writer::new();
        out.var(12);
        out.var(3);
        out.bytes(&pack((0..36).map(|_| true)));
        out.bytes(&pack((0..36).map(|i| i == 4)));
        out.bytes(&pack((0..36).map(|_| false)));
        assert!(RunGame::parse(&out.0).is_err());
    }

    #[test]
    #[ignore = "how many clues boards have; run with --release -- --ignored --nocapture"]
    fn what_boards_are_like() {
        for side in [5, 8, 15, 30, 100] {
            for (diff, name) in ["easy", "normal", "hard"].iter().enumerate() {
                let rounds = if side < 30 { 10 } else { 1 };
                let mut count = [0usize; LONGEST + 1];
                let (mut colours, mut simple) = (0, 0);
                let t = std::time::Instant::now();
                for seed in 0..rounds {
                    let mut rng = Rng::new(seed);
                    let sol = picture(side, side, &mut rng);
                    let shown = prune(side, side, diff as i64, &sol, &mut rng);
                    simple += solves(side, side, false, &sol, &shown) as usize;
                    let nums = numbers(side, side, &sol);
                    for i in 0..side * side {
                        count[if shown[i] & NUMBER != 0 { nums[i] as usize } else { 0 }] += 1;
                        colours += (shown[i] & COLOUR != 0) as usize;
                    }
                }
                let all = side * side * rounds as usize;
                println!(
                    "{side} {name}: numbers {}%, colours {}%, simple {simple}/{rounds}, {:?} each, by number {:?}",
                    (all - count[0]) * 100 / all,
                    colours * 100 / all,
                    t.elapsed() / rounds as u32,
                    &count[1..]
                );
            }
        }
    }
}
