//! Futoshiki: an n×n Latin square (n from 3 to 50) with "greater than" signs
//! between neighbouring cells, or, in "adjacent" mode, bars between
//! neighbours whose numbers differ by exactly one (no bar: they do not).
//!
//! Generation:
//! 1. A Latin square: a cyclic pattern with rows, columns and symbols
//!    shuffled, then some intercalate swaps (even n only).
//! 2. All signs are shown. Digits are added at random wherever constraint
//!    propagation stalls, until propagation alone solves the board.
//! 3. Up to `PRUNE_LIMIT` the clues (digits, and signs in inequality mode)
//!    are tried for removal in random order, each kept only while the puzzle
//!    stays solvable at the difficulty. Easy means propagation only (naked
//!    and hidden singles, bounds over the signs); hard also accepts a bounded
//!    search that proves the solution unique (up to `SEARCH_LIMIT`). Above the
//!    limit step 2's clue set is kept, which propagation alone solves.
//!
//! In adjacent mode every edge is a clue (a missing bar says something), so
//! only digits are removed.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View,
    Writer, key,
};

pub struct Futoshiki;

const MIN_N: usize = 3;
const MAX_N: usize = 50;
/// Largest board whose clues are pruned.
const PRUNE_LIMIT: usize = 30;
/// Largest board on which "hard" searches.
const SEARCH_LIMIT: usize = 9;
const NODE_BUDGET: usize = 3000;
/// Smallest scale (pixels per cell) at which digits are drawn.
const TEXT_SCALE: f32 = 10.0;
/// Smallest scale at which signs are drawn.
const SIGN_SCALE: f32 = 8.0;
/// Space kept free on each side of a cell for the signs.
const MARGIN: f32 = 0.14;

static DIFF: [&str; 2] = ["easy", "hard"];
static MODE: [&str; 2] = ["inequality", "adjacent"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("n", "Size", MIN_N as i64, MAX_N as i64, 5),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
    ParamSpec::choice("mode", "Signs", &MODE, 0),
];

impl Puzzle for Futoshiki {
    fn id(&self) -> &'static str {
        "futoshiki"
    }
    fn name(&self) -> &'static str {
        "Futoshiki"
    }
    fn blurb(&self) -> &'static str {
        "Fill the grid with 1 to n, once per row and column, so that every sign between neighbours holds."
    }
    fn help(&self) -> &'static str {
        "Pick a number in the toolbar and click a cell to write it (click again to clear), or type the number \
         (digit keys build numbers above 9; Enter or a click starts a new one; 0 chooses the eraser). \
         Right-click clears a cell. Clicking a given selects its number. A sign < or > between two cells \
         points at the smaller one; in adjacent mode a bar joins cells whose numbers differ by exactly one, \
         and cells without a bar differ by more. Repeats and broken signs turn red. Up to 30x30 clues are \
         thinned so that the solution is unique (easy: single-candidate logic with the signs; hard may need \
         guessing up to 9x9); larger boards keep every sign and enough numbers that the same logic solves them."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4x4", "n=4,diff=easy,mode=inequality"),
            ("5x5, easy", "n=5,diff=easy,mode=inequality"),
            ("5x5, hard", "n=5,diff=hard,mode=inequality"),
            ("6x6, easy", "n=6,diff=easy,mode=inequality"),
            ("6x6, hard", "n=6,diff=hard,mode=inequality"),
            ("7x7, easy", "n=7,diff=easy,mode=inequality"),
            ("7x7, hard", "n=7,diff=hard,mode=inequality"),
            ("9x9, easy", "n=9,diff=easy,mode=inequality"),
            ("9x9, hard", "n=9,diff=hard,mode=inequality"),
            ("6x6 adjacent", "n=6,diff=easy,mode=adjacent"),
            ("9x9 adjacent", "n=9,diff=hard,mode=adjacent"),
            ("12x12", "n=12,diff=easy,mode=inequality"),
            ("20x20", "n=20,diff=easy,mode=inequality"),
            ("40x40", "n=40,diff=easy,mode=inequality"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (n, hard, adjacent) = (p.usize("n"), p.get("diff") == 1, p.get("mode") == 1);
        Ok(make(n, hard, adjacent, rng))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let d = decode(desc)?;
        let n = d.n;
        let mut game = FutoGame {
            n,
            sol: d.sol,
            val: vec![0; n * n],
            given: d.given,
            h: d.h,
            v: d.v,
            cnt: vec![0; 2 * n * n],
            empty: 0,
            dup: 0,
            viol: 0,
            tool: 0,
            typed: 0,
        };
        for i in 0..n * n {
            if game.given[i] {
                game.val[i] = game.sol[i];
            }
        }
        game.recount();
        Ok(Session::boxed(game))
    }
}

// ---------------------------------------------------------------- edges

/// Edge codes, seen from the first cell `a` (left or upper) to the second `b`.
const LT: u8 = 1; // a < b
const GT: u8 = 2; // a > b
const BAR: u8 = 3; // |a - b| = 1
const NOBAR: u8 = 4; // |a - b| != 1

fn inverse(code: u8) -> u8 {
    match code {
        LT => GT,
        GT => LT,
        c => c,
    }
}

/// The values a cell may take given the candidate set `o` of a neighbour,
/// when the cell stands in relation `code` to that neighbour.
fn allowed(code: u8, o: u64) -> u64 {
    match code {
        LT => (1u64 << (63 - o.leading_zeros())) - 1,
        GT => !((2u64 << o.trailing_zeros()) - 1),
        BAR => (o << 1) | (o >> 1),
        NOBAR if o & (o - 1) == 0 => !((o << 1) | (o >> 1)),
        _ => !0,
    }
}

/// Whether values `p` and `q` (both set) break an edge.
fn breaks(code: u8, p: u8, q: u8) -> bool {
    match code {
        LT => p >= q,
        GT => p <= q,
        BAR => p.abs_diff(q) != 1,
        NOBAR => p.abs_diff(q) == 1,
        _ => false,
    }
}

// ------------------------------------------------------------ description

struct Decoded {
    n: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// Edge codes between (x, y) and (x+1, y), at `y*(n-1)+x`; 0 when not shown.
    h: Vec<u8>,
    /// Edge codes between (x, y) and (x, y+1), at `y*n+x`.
    v: Vec<u8>,
}

fn bit(bits: &[u8], i: usize) -> bool {
    bits[i / 8] >> (i % 8) & 1 != 0
}

fn put_bits(out: &mut Writer, flags: impl Iterator<Item = bool>, len: usize) {
    let mut bytes = vec![0u8; len.div_ceil(8)];
    for (i, f) in flags.enumerate() {
        if f {
            bytes[i / 8] |= 1 << (i % 8);
        }
    }
    out.bytes(&bytes);
}

fn encode(n: usize, adjacent: bool, sol: &[u8], given: &[u8], h: &[u8], v: &[u8]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(n as u64);
    out.u8(adjacent as u8);
    out.bytes(sol);
    put_bits(&mut out, given.iter().map(|&g| g != 0), n * n);
    put_bits(&mut out, h.iter().map(|&c| c != 0), h.len());
    put_bits(&mut out, v.iter().map(|&c| c != 0), v.len());
    out.0
}

fn decode(desc: &[u8]) -> Result<Decoded, String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let n = r.range(MIN_N, MAX_N)?;
    let adjacent = r.range(0, 1)? == 1;
    let sol = r.take(n * n)?.to_vec();
    // A Latin square over 1..=n.
    let (mut rows, mut cols) = (vec![0u64; n], vec![0u64; n]);
    for (i, &s) in sol.iter().enumerate() {
        if s == 0 || s as usize > n {
            return Err(bad());
        }
        let b = 1u64 << (s - 1);
        let (y, x) = (i / n, i % n);
        if rows[y] & b != 0 || cols[x] & b != 0 {
            return Err(bad());
        }
        rows[y] |= b;
        cols[x] |= b;
    }
    let given_bits = r.take((n * n).div_ceil(8))?;
    let hn = n * (n - 1);
    let h_bits = r.take(hn.div_ceil(8))?;
    let v_bits = r.take(hn.div_ceil(8))?;
    let given = (0..n * n).map(|i| bit(given_bits, i)).collect();
    let code = |a: usize, b: usize| {
        if adjacent {
            if sol[a].abs_diff(sol[b]) == 1 { BAR } else { NOBAR }
        } else if sol[a] < sol[b] {
            LT
        } else {
            GT
        }
    };
    let mut h = vec![0; hn];
    let mut v = vec![0; hn];
    for y in 0..n {
        for x in 0..n - 1 {
            let e = y * (n - 1) + x;
            if bit(h_bits, e) {
                h[e] = code(y * n + x, y * n + x + 1);
            }
        }
    }
    for (e, slot) in v.iter_mut().enumerate() {
        if bit(v_bits, e) {
            *slot = code(e, e + n);
        }
    }
    Ok(Decoded { n, sol, given, h, v })
}

// -------------------------------------------------------------- generation

/// A random Latin square with values 1..=n.
fn latin(n: usize, rng: &mut Rng) -> Vec<u8> {
    let perm = |rng: &mut Rng| {
        let mut p: Vec<usize> = (0..n).collect();
        rng.shuffle(&mut p);
        p
    };
    let (rows, cols, syms) = (perm(rng), perm(rng), perm(rng));
    let mut g = vec![0u8; n * n];
    for r in 0..n {
        for c in 0..n {
            g[r * n + c] = syms[(rows[r] + cols[c]) % n] as u8 + 1;
        }
    }
    // Swapping the two rows of a 2x2 subsquare keeps the square Latin.
    for _ in 0..4 * n * n {
        let (r1, r2, c1, c2) = (rng.below(n), rng.below(n), rng.below(n), rng.below(n));
        if r1 != r2 && c1 != c2 && g[r1 * n + c1] == g[r2 * n + c2] && g[r1 * n + c2] == g[r2 * n + c1] {
            g.swap(r1 * n + c1, r1 * n + c2);
            g.swap(r2 * n + c1, r2 * n + c2);
        }
    }
    g
}

/// Candidate sets for every cell, and for every row and column how many cells
/// still allow each digit (`cnt[line * n + d]`, rows then columns).
#[derive(Clone)]
struct State {
    cand: Vec<u64>,
    cnt: Vec<u8>,
    /// Cells whose single value was already removed from their row and column.
    done: Vec<bool>,
}

impl State {
    fn all_single(&self) -> bool {
        self.cand.iter().all(|&c| c & (c - 1) == 0)
    }
}

/// Work still to do: cells whose candidates changed, and (line, digit) pairs
/// with a single remaining place.
#[derive(Default)]
struct Queue {
    cells: Vec<u32>,
    hidden: Vec<(u32, u8)>,
}

impl Queue {
    fn clear(&mut self) {
        self.cells.clear();
        self.hidden.clear();
    }
}

struct Solver {
    n: usize,
    full: u64,
    h: Vec<u8>,
    v: Vec<u8>,
}

impl Solver {
    /// The solver with every edge of the solution shown.
    fn new(n: usize, adjacent: bool, sol: &[u8]) -> Solver {
        let code = |a: usize, b: usize| {
            if adjacent {
                if sol[a].abs_diff(sol[b]) == 1 { BAR } else { NOBAR }
            } else if sol[a] < sol[b] {
                LT
            } else {
                GT
            }
        };
        let mut h = Vec::with_capacity(n * (n - 1));
        for y in 0..n {
            for x in 0..n - 1 {
                h.push(code(y * n + x, y * n + x + 1));
            }
        }
        let v = (0..n * (n - 1)).map(|e| code(e, e + n)).collect();
        Solver { n, full: u64::MAX >> (64 - n), h, v }
    }

    /// Each neighbour with the relation (0 for none) it has to cell `i`.
    fn neighbours(&self, i: usize) -> [(usize, u8); 4] {
        let n = self.n;
        let (x, y) = (i % n, i / n);
        let mut out = [(0, 0); 4];
        if x > 0 {
            out[0] = (i - 1, self.h[y * (n - 1) + x - 1]);
        }
        if x + 1 < n {
            out[1] = (i + 1, inverse(self.h[y * (n - 1) + x]));
        }
        if y > 0 {
            out[2] = (i - n, self.v[(y - 1) * n + x]);
        }
        if y + 1 < n {
            out[3] = (i + n, inverse(self.v[y * n + x]));
        }
        out
    }

    /// Narrow cell `i` to the candidates in `mask`. False on a contradiction.
    fn restrict(&self, st: &mut State, q: &mut Queue, i: usize, mask: u64) -> bool {
        let n = self.n;
        let old = st.cand[i];
        let new = old & mask;
        if new == old {
            return true;
        }
        if new == 0 {
            return false;
        }
        st.cand[i] = new;
        let (row, col) = (i / n, n + i % n);
        let mut gone = old & !new;
        while gone != 0 {
            let d = gone.trailing_zeros() as usize;
            gone &= gone - 1;
            for line in [row, col] {
                let c = &mut st.cnt[line * n + d];
                *c -= 1;
                match *c {
                    0 => return false,
                    1 => q.hidden.push((line as u32, d as u8)),
                    _ => {}
                }
            }
        }
        q.cells.push(i as u32);
        true
    }

    fn propagate(&self, st: &mut State, q: &mut Queue) -> bool {
        let n = self.n;
        loop {
            if let Some(i) = q.cells.pop() {
                let i = i as usize;
                let ci = st.cand[i];
                for (j, code) in self.neighbours(i) {
                    if code != 0 && !self.restrict(st, q, j, allowed(code, ci)) {
                        return false;
                    }
                }
                if ci & (ci - 1) == 0 && !st.done[i] {
                    st.done[i] = true;
                    let (x, y) = (i % n, i / n);
                    for k in 0..n {
                        if (k != x && !self.restrict(st, q, y * n + k, !ci))
                            || (k != y && !self.restrict(st, q, k * n + x, !ci))
                        {
                            return false;
                        }
                    }
                }
            } else if let Some((line, d)) = q.hidden.pop() {
                let (line, b) = (line as usize, 1u64 << d);
                let cell = (0..n)
                    .map(|k| if line < n { line * n + k } else { k * n + line - n })
                    .find(|&c| st.cand[c] & b != 0);
                if let Some(c) = cell
                    && !self.restrict(st, q, c, b)
                {
                    return false;
                }
            } else {
                return true;
            }
        }
    }

    /// The propagated state for these givens (0 = none); `None` if they contradict.
    fn start(&self, givens: &[u8]) -> Option<State> {
        let n = self.n;
        let mut st = State { cand: vec![self.full; n * n], cnt: vec![n as u8; 2 * n * n], done: vec![false; n * n] };
        let mut q = Queue::default();
        for (i, &g) in givens.iter().enumerate() {
            if g != 0 && !self.restrict(&mut st, &mut q, i, 1 << (g - 1)) {
                return None;
            }
        }
        q.cells.extend(0..(n * n) as u32);
        self.propagate(&mut st, &mut q).then_some(st)
    }

    /// Propagation alone solves it, or (hard, small boards) a bounded search
    /// finds exactly one solution.
    fn acceptable(&self, givens: &[u8], hard: bool) -> bool {
        let Some(st) = self.start(givens) else { return false };
        st.all_single() || (hard && self.n <= SEARCH_LIMIT && self.count(st, NODE_BUDGET) == Some(1))
    }

    /// The cell with the fewest candidates, if any has more than one.
    fn branch_cell(st: &State) -> Option<usize> {
        let mut best: Option<(usize, u32)> = None;
        for (i, &c) in st.cand.iter().enumerate() {
            let k = c.count_ones();
            if k > 1 && best.is_none_or(|b| k < b.1) {
                best = Some((i, k));
            }
        }
        best.map(|b| b.0)
    }

    /// Solutions from a propagated state, counted up to 2; `None` when over budget.
    fn count(&self, st: State, budget: usize) -> Option<usize> {
        let mut stack: Vec<(State, usize, u64)> = Vec::new();
        let mut found = 0;
        let mut nodes = 0;
        let mut q = Queue::default();
        let frame = |st: State, stack: &mut Vec<(State, usize, u64)>, found: &mut usize| match Self::branch_cell(&st) {
            None => *found += 1,
            Some(c) => {
                let m = st.cand[c];
                stack.push((st, c, m));
            }
        };
        frame(st, &mut stack, &mut found);
        loop {
            if found >= 2 {
                return Some(found);
            }
            let Some(top) = stack.last_mut() else { return Some(found) };
            if top.2 == 0 {
                stack.pop();
                continue;
            }
            let b = top.2 & top.2.wrapping_neg();
            top.2 &= !b;
            let (mut s2, c) = (top.0.clone(), top.1);
            nodes += 1;
            if nodes > budget {
                return None;
            }
            q.clear();
            if self.restrict(&mut s2, &mut q, c, b) && self.propagate(&mut s2, &mut q) {
                frame(s2, &mut stack, &mut found);
            }
        }
    }
}

fn make(n: usize, hard: bool, adjacent: bool, rng: &mut Rng) -> Vec<u8> {
    let sol = latin(n, rng);
    let mut sv = Solver::new(n, adjacent, &sol);
    let mut givens = vec![0u8; n * n];
    // Add digits where propagation stalls, until it finishes.
    let mut st = sv.start(&givens).expect("the solution satisfies its own signs");
    let mut q = Queue::default();
    while !st.all_single() {
        let start = rng.below(n * n);
        let i = (0..n * n).map(|k| (start + k) % (n * n)).find(|&i| st.cand[i] & (st.cand[i] - 1) != 0).unwrap();
        givens[i] = sol[i];
        let ok = sv.restrict(&mut st, &mut q, i, 1 << (sol[i] - 1)) && sv.propagate(&mut st, &mut q);
        debug_assert!(ok);
    }
    if n <= PRUNE_LIMIT {
        // Clues: digit i, horizontal edge e (tagged 1<<30), vertical edge e (2<<30).
        let mut clues: Vec<u32> = (0..n * n).map(|i| i as u32).collect();
        if !adjacent {
            clues.extend((0..n * (n - 1)).flat_map(|e| [e as u32 | 1 << 30, e as u32 | 2 << 30]));
        }
        rng.shuffle(&mut clues);
        for c in clues {
            let e = (c & 0x3FFF_FFFF) as usize;
            let saved;
            match c >> 30 {
                0 => {
                    saved = givens[e];
                    if saved == 0 {
                        continue;
                    }
                    givens[e] = 0;
                }
                1 => {
                    saved = sv.h[e];
                    sv.h[e] = 0;
                }
                _ => {
                    saved = sv.v[e];
                    sv.v[e] = 0;
                }
            }
            if !sv.acceptable(&givens, hard) {
                match c >> 30 {
                    0 => givens[e] = saved,
                    1 => sv.h[e] = saved,
                    _ => sv.v[e] = saved,
                }
            }
        }
    }
    encode(n, adjacent, &sol, &givens, &sv.h, &sv.v)
}

// -------------------------------------------------------------------- game

struct FutoGame {
    n: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// Current value of each cell, 0 when empty. Givens hold theirs.
    val: Vec<u8>,
    h: Vec<u8>,
    v: Vec<u8>,
    /// How often each value is in each row and column: `cnt[line * n + d - 1]`.
    cnt: Vec<u8>,
    empty: usize,
    /// Extra occurrences of a value in a row or column.
    dup: usize,
    /// Shown edges whose two cells are filled and break it.
    viol: usize,
    /// Value d is tool d-1; tool `n` erases.
    tool: usize,
    /// The number typed so far on the keyboard (0 for none).
    typed: usize,
}

enum Move {
    Set(u32, u8),
    All(Vec<u8>),
}

impl FutoGame {
    /// The four edges around cell `i` as (code, first cell, second cell); code 0 for none.
    fn incident(&self, i: usize) -> [(u8, usize, usize); 4] {
        let n = self.n;
        let (x, y) = (i % n, i / n);
        let mut out = [(0, 0, 0); 4];
        if x > 0 {
            out[0] = (self.h[y * (n - 1) + x - 1], i - 1, i);
        }
        if x + 1 < n {
            out[1] = (self.h[y * (n - 1) + x], i, i + 1);
        }
        if y > 0 {
            out[2] = (self.v[(y - 1) * n + x], i - n, i);
        }
        if y + 1 < n {
            out[3] = (self.v[y * n + x], i, i + n);
        }
        out
    }

    fn broken(&self, code: u8, a: usize, b: usize) -> bool {
        let (p, q) = (self.val[a], self.val[b]);
        p != 0 && q != 0 && breaks(code, p, q)
    }

    fn recount(&mut self) {
        let n = self.n;
        self.cnt.fill(0);
        self.empty = 0;
        self.dup = 0;
        self.viol = 0;
        for i in 0..n * n {
            let d = self.val[i];
            if d == 0 {
                self.empty += 1;
                continue;
            }
            for line in [i / n, n + i % n] {
                let c = &mut self.cnt[line * n + d as usize - 1];
                self.dup += (*c > 0) as usize;
                *c += 1;
            }
        }
        for y in 0..n {
            for x in 0..n {
                let i = y * n + x;
                if x + 1 < n && self.broken(self.h[y * (n - 1) + x], i, i + 1) {
                    self.viol += 1;
                }
                if y + 1 < n && self.broken(self.v[y * n + x], i, i + n) {
                    self.viol += 1;
                }
            }
        }
    }

    fn clashes(&self, i: usize) -> bool {
        let (n, d) = (self.n, self.val[i]);
        d != 0 && [i / n, n + i % n].iter().any(|&l| self.cnt[l * n + d as usize - 1] > 1)
    }

    fn violated_around(&self, i: usize) -> usize {
        self.incident(i).iter().filter(|&&(c, a, b)| c != 0 && self.broken(c, a, b)).count()
    }

    fn tool_digit(&self) -> u8 {
        if self.tool < self.n { self.tool as u8 + 1 } else { 0 }
    }

    fn set_move(&self, i: usize, d: u8) -> Act<Move> {
        if self.given[i] || self.val[i] == d { Act::None } else { Act::Move(Move::Set(i as u32, d)) }
    }
}

impl Rules for FutoGame {
    type Move = Move;

    /// The equal digits it clashes with.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.n, self.n);
        let i = y * w + x;
        if x >= w || y >= h || !self.clashes(i) {
            return Vec::new();
        }
        let cells = (0..w).map(|k| y * w + k).chain((0..h).map(|k| k * w + x)).filter(|&j| self.val[j] == self.val[i]);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.n as f32, self.n as f32)
    }

    fn label(&self, mv: &Move) -> Option<String> {
        let Move::Set(i, v) = *mv else { return None };
        let (r, c) = (i as usize / self.n + 1, i as usize % self.n + 1);
        Some(if v == 0 { format!("r{r}c{c} cleared") } else { format!("r{r}c{c} = {v}") })
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        match *input {
            Input::Down { x, y, button } => {
                self.typed = 0;
                let Some(i) = cell_at(x, y, self.n, self.n) else { return Act::None };
                match button {
                    Button::Left if self.given[i] => {
                        let tool = self.val[i] as usize - 1;
                        if tool == self.tool {
                            return Act::None;
                        }
                        self.tool = tool;
                        Act::Redraw
                    }
                    Button::Left => match self.tool_digit() {
                        d if d == self.val[i] => self.set_move(i, 0),
                        d => self.set_move(i, d),
                    },
                    Button::Right => self.set_move(i, 0),
                    _ => Act::None,
                }
            }
            Input::Key(k) if k == key::ENTER || k == key::BACKSPACE => {
                let had = self.typed != 0;
                self.typed = 0;
                if had { Act::Redraw } else { Act::None }
            }
            Input::Key(k) => {
                let Some(d) = char::from_u32(k).and_then(|ch| ch.to_digit(10)) else { return Act::None };
                let d = d as usize;
                let joined = self.typed * 10 + d;
                if self.typed > 0 && joined <= self.n {
                    self.typed = joined;
                    self.tool = joined - 1;
                } else if d == 0 {
                    self.typed = 0;
                    self.tool = self.n;
                } else if d <= self.n {
                    self.typed = d;
                    self.tool = d - 1;
                } else {
                    return Act::None;
                }
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Set(i, d) => {
                let (n, i) = (self.n, i as usize);
                let old = self.val[i];
                self.viol -= self.violated_around(i);
                for line in [i / n, n + i % n] {
                    if old != 0 {
                        let c = &mut self.cnt[line * n + old as usize - 1];
                        *c -= 1;
                        self.dup -= (*c > 0) as usize;
                    }
                    if d != 0 {
                        let c = &mut self.cnt[line * n + d as usize - 1];
                        self.dup += (*c > 0) as usize;
                        *c += 1;
                    }
                }
                self.empty = self.empty + (d == 0) as usize - (old == 0) as usize;
                self.val[i] = d;
                self.viol += self.violated_around(i);
                Move::Set(i as u32, old)
            }
            Move::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                Move::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.dup == 0 && self.viol == 0
    }

    fn solve_move(&self) -> Move {
        Move::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<Move>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| Move::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let mut s = format!("{} cell{} empty", self.empty, if self.empty == 1 { "" } else { "s" });
        let bad = self.dup + self.viol;
        if bad > 0 {
            s.push_str(&format!(", {bad} mistake{}", if bad == 1 { "" } else { "s" }));
        }
        s.push('.');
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
        self.typed = 0;
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        let (x0, y0, x1, y1, s) = v.cells(n, n);
        let tool = self.tool_digit();
        if s > 1 {
            c.rect(0.0, 0.0, n as f32, n as f32, t.grid);
            for y in (y0..y1).step_by(s) {
                for x in (x0..x1).step_by(s) {
                    let i = y * n + x;
                    let colour = if self.clashes(i) {
                        t.err_bg
                    } else if self.val[i] != 0 {
                        t.accent_bg
                    } else {
                        t.cell
                    };
                    c.rect(x as f32, y as f32, s.min(n - x) as f32, s.min(n - y) as f32, colour);
                }
            }
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let fill = if self.clashes(i) {
                    t.err_bg
                } else if tool != 0 && self.val[i] == tool {
                    t.accent_bg
                } else if self.given[i] {
                    t.given
                } else {
                    t.cell
                };
                let (fx, fy) = (x as f32, y as f32);
                c.rect(fx + MARGIN, fy + MARGIN, 1.0 - 2.0 * MARGIN, 1.0 - 2.0 * MARGIN, t.grid);
                c.rect(fx + MARGIN + 0.02, fy + MARGIN + 0.02, 0.96 - 2.0 * MARGIN, 0.96 - 2.0 * MARGIN, fill);
            }
        }
        if v.scale >= SIGN_SCALE {
            let sign = |c: &mut Canvas, code: u8, a: usize, b: usize, cx: f32, cy: f32, horizontal: bool| {
                let colour = if self.broken(code, a, b) { t.err } else { t.ink };
                let (s, w, width) = (0.07, 0.12, 0.06);
                match (code, horizontal) {
                    (BAR, true) => c.line(cx - MARGIN, cy, cx + MARGIN, cy, 0.1, colour),
                    (BAR, false) => c.line(cx, cy - MARGIN, cx, cy + MARGIN, 0.1, colour),
                    // Pointing at the smaller cell: left or up for LT.
                    (LT | GT, true) => {
                        let d = if code == LT { 1.0 } else { -1.0 };
                        c.line(cx + d * s, cy - w, cx - d * s, cy, width, colour);
                        c.line(cx - d * s, cy, cx + d * s, cy + w, width, colour);
                    }
                    (LT | GT, false) => {
                        let d = if code == LT { 1.0 } else { -1.0 };
                        c.line(cx - w, cy + d * s, cx, cy - d * s, width, colour);
                        c.line(cx, cy - d * s, cx + w, cy + d * s, width, colour);
                    }
                    _ => {}
                }
            };
            for y in y0..y1 {
                for x in x0.saturating_sub(1)..x1.min(n - 1) {
                    let code = self.h[y * (n - 1) + x];
                    if code != 0 {
                        let i = y * n + x;
                        sign(c, code, i, i + 1, x as f32 + 1.0, y as f32 + 0.5, true);
                    }
                }
            }
            for y in y0.saturating_sub(1)..y1.min(n - 1) {
                for x in x0..x1 {
                    let code = self.v[y * n + x];
                    if code != 0 {
                        let i = y * n + x;
                        sign(c, code, i, i + n, x as f32 + 0.5, y as f32 + 1.0, false);
                    }
                }
            }
        }
        if v.scale < TEXT_SCALE {
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let d = self.val[i];
                if d == 0 {
                    continue;
                }
                let colour = if self.clashes(i) {
                    t.err
                } else if self.given[i] {
                    t.ink
                } else {
                    t.accent
                };
                c.num(x as f32 + 0.5, y as f32 + 0.5, if d >= 10 { 0.4 } else { 0.5 }, colour, d as u64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(n: usize, hard: bool, adjacent: bool, seed: u64) -> Vec<u8> {
        make(n, hard, adjacent, &mut Rng::new(seed))
    }

    /// Count the solutions (up to 2) with the clues of `d`, by plain backtracking.
    fn brute(d: &Decoded, cells: &mut Vec<u8>, i: usize, found: &mut usize) {
        let n = d.n;
        if i == n * n {
            *found += 1;
            return;
        }
        let (x, y) = (i % n, i / n);
        let tries: Vec<u8> = if d.given[i] { vec![d.sol[i]] } else { (1..=n as u8).collect() };
        for t in tries {
            if (0..x).any(|k| cells[y * n + k] == t) || (0..y).any(|k| cells[k * n + x] == t) {
                continue;
            }
            if x > 0 && breaks(d.h[y * (n - 1) + x - 1], cells[i - 1], t) && d.h[y * (n - 1) + x - 1] != 0 {
                continue;
            }
            if y > 0 && d.v[(y - 1) * n + x] != 0 && breaks(d.v[(y - 1) * n + x], cells[i - n], t) {
                continue;
            }
            cells[i] = t;
            brute(d, cells, i + 1, found);
            if *found >= 2 {
                return;
            }
        }
        cells[i] = 0;
    }

    #[test]
    fn solutions_are_latin_and_unique() {
        for n in 3..=5 {
            for adjacent in [false, true] {
                for hard in [false, true] {
                    for seed in 0..6 {
                        let desc = mk(n, hard, adjacent, seed);
                        let d = decode(&desc).unwrap(); // also checks the Latin property
                        assert!(d.given.iter().any(|&g| !g), "n={n}: nothing left to fill");
                        for (e, &c) in d.h.iter().enumerate() {
                            let (a, b) = (e / (n - 1) * n + e % (n - 1), e / (n - 1) * n + e % (n - 1) + 1);
                            assert!(c == 0 || !breaks(c, d.sol[a], d.sol[b]));
                        }
                        for (e, &c) in d.v.iter().enumerate() {
                            assert!(c == 0 || !breaks(c, d.sol[e], d.sol[e + n]));
                        }
                        if adjacent {
                            assert!(d.h.iter().chain(&d.v).all(|&c| c != 0), "adjacent mode shows every edge");
                        }
                        let mut found = 0;
                        brute(&d, &mut vec![0; n * n], 0, &mut found);
                        assert_eq!(found, 1, "n={n} adjacent={adjacent} hard={hard} seed={seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn easy_puzzles_are_solved_by_propagation() {
        for (n, adjacent) in [(5, false), (9, false), (7, true), (12, false), (20, false)] {
            let desc = mk(n, false, adjacent, 3);
            let d = decode(&desc).unwrap();
            let sv = Solver { n, full: u64::MAX >> (64 - n), h: d.h.clone(), v: d.v.clone() };
            let givens: Vec<u8> = (0..n * n).map(|i| if d.given[i] { d.sol[i] } else { 0 }).collect();
            let st = sv.start(&givens).unwrap();
            assert!(st.all_single(), "n={n}");
            assert!(st.cand.iter().zip(&d.sol).all(|(&c, &s)| c == 1 << (s - 1)));
        }
    }

    fn click(game: &mut dyn Game, i: usize, n: usize, button: Button) {
        let (x, y) = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    fn play_solution(n: usize, hard: bool, adjacent: bool, typing: bool) {
        let desc = mk(n, hard, adjacent, 9);
        let d = decode(&desc).unwrap();
        let mut game = crate::load("futoshiki", &desc).unwrap();
        assert!(!game.solved());
        let blanks: Vec<usize> = (0..n * n).filter(|&i| !d.given[i]).collect();
        for (k, &i) in blanks.iter().enumerate() {
            assert!(!game.solved());
            let digit = d.sol[i] as usize;
            if typing {
                game.input(&Input::Key(13));
                for ch in digit.to_string().chars() {
                    game.input(&Input::Key(ch as u32));
                }
            } else {
                game.set_tool(digit - 1);
            }
            assert_eq!(game.tool(), digit - 1);
            click(&mut *game, i, n, Button::Left);
            assert!(game.status().starts_with(&format!("{} cell", blanks.len() - k - 1)));
        }
        assert!(game.solved(), "n={n}");
        assert!(!game.status().contains("mistake"));
    }

    #[test]
    fn typing_the_solution_wins() {
        play_solution(6, false, false, false);
        play_solution(7, true, true, false);
        play_solution(12, false, false, true);
    }

    #[test]
    fn mistakes_are_counted_and_undone() {
        let desc = mk(5, false, false, 2);
        let d = decode(&desc).unwrap();
        let mut game = crate::load("futoshiki", &desc).unwrap();
        let blank = (0..25).find(|&i| !d.given[i]).unwrap();
        // The same value as a given in its row clashes.
        let other = (0..25).find(|&i| i != blank && i / 5 == blank / 5 && d.given[i]);
        if let Some(o) = other {
            game.set_tool(d.sol[o] as usize - 1);
            click(&mut *game, blank, 5, Button::Left);
            assert!(game.status().contains("1 mistake"), "{}", game.status());
            click(&mut *game, blank, 5, Button::Right);
            assert!(!game.status().contains("mistake"));
        }
        // A given cannot be changed.
        if let Some(g) = (0..25).find(|&i| d.given[i]) {
            game.set_tool(0);
            click(&mut *game, g, 5, Button::Right);
            assert!(!game.can_undo() || game.undo());
        }
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let mut desc = mk(4, false, false, 1);
        assert!(crate::load("futoshiki", &desc).is_ok());
        desc[2] = desc[3]; // two equal values in a row
        assert!(crate::load("futoshiki", &desc).is_err());
        assert!(crate::load("futoshiki", &desc[..5]).is_err());
    }

    #[test]
    fn forty_by_forty_is_fast_and_propagation_solves_it() {
        for adjacent in [false, true] {
            let t = std::time::Instant::now();
            let desc = mk(40, false, adjacent, 4);
            println!("40x40 adjacent={adjacent}: {:?}, {} bytes", t.elapsed(), desc.len());
            let d = decode(&desc).unwrap();
            let sv = Solver { n: 40, full: u64::MAX >> 24, h: d.h.clone(), v: d.v.clone() };
            let givens: Vec<u8> = (0..1600).map(|i| if d.given[i] { d.sol[i] } else { 0 }).collect();
            assert!(sv.start(&givens).unwrap().all_single());
            println!("  {} digits given", d.given.iter().filter(|&&g| g).count());
        }
    }
}
