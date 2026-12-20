//! Calcudoku: fill an n×n grid with 1..=n, once per row and column, so that
//! every cage's numbers combine to its target (sum, product, difference or
//! quotient; the last two for two-cell cages only). Numbers may repeat inside
//! a cage where rows and columns allow.
//!
//! Generation:
//! 1. A random Latin square (a cyclic square mixed by row-pair cycle swaps).
//! 2. A random partition into polyominoes of 1 to 4 cells, each with an
//!    operation that the solution satisfies.
//! 3. A solver with the deductions a player has (per cage, the digit tuples
//!    that fit the candidates; hidden and naked singles in rows and columns)
//!    runs to a standstill. While cells stay open, a cage touching them gives
//!    up one cell as a single-cell cage (a given digit) and the solver goes
//!    on: the new cage plus the shrunken remainder say everything the old
//!    cage did, so earlier deductions stay valid. When everything is
//!    determined the solution is unique. "Hard" (boards up to
//!    [`SEARCH_LIMIT`]) stops earlier, as soon as a bounded search proves the
//!    solution unique, so a player may need to guess.
//!
//! Single-cell cages are shown as given digits.

#![allow(clippy::needless_range_loop)]

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View, Writer,
};

pub struct Calcudoku;

const MAX_N: usize = 30;
/// Largest board on which "hard" searches; above it hard is the same as easy.
const SEARCH_LIMIT: usize = 9;
/// Search nodes one uniqueness check may spend.
const NODE_BUDGET: usize = 300;
/// Smallest scale (pixels per cell) at which digits are drawn.
const TEXT_SCALE: f32 = 10.0;

static OPS: [&str; 3] = ["all", "add-mul", "add-only"];
static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("n", "Size", 3, MAX_N as i64, 5),
    ParamSpec::choice("ops", "Operations", &OPS, 0),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
];

impl Puzzle for Calcudoku {
    fn id(&self) -> &'static str {
        "calcudoku"
    }
    fn name(&self) -> &'static str {
        "Calcudoku"
    }
    fn blurb(&self) -> &'static str {
        "Fill the grid with 1 to n, once per row and column, so that every cage's numbers make its target."
    }
    fn help(&self) -> &'static str {
        "Pick a digit in the toolbar (or press 1-9; 0 erases), then click a cell to write it; click a cell \
         holding that digit again, or right-click, to clear it. Each cage shows a target and an operation \
         (+, \u{d7}, \u{2212} or \u{f7}, the last two for two cells); its numbers may repeat if they sit in \
         different rows and columns. Given digits are single-cell cages. Every puzzle has exactly one solution, \
         found by logic alone; hard ones (up to 9x9) may need a guess, and larger boards are always easy."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4x4", "n=4,ops=all,diff=easy"),
            ("5x5", "n=5,ops=all,diff=easy"),
            ("6x6", "n=6,ops=all,diff=easy"),
            ("8x8, easy", "n=8,ops=all,diff=easy"),
            ("8x8, hard", "n=8,ops=all,diff=hard"),
            ("9x9", "n=9,ops=all,diff=easy"),
            ("12x12", "n=12,ops=all,diff=easy"),
            ("20x20", "n=20,ops=all,diff=easy"),
            ("30x30", "n=30,ops=all,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let b = build(p.usize("n"), p.usize("ops"), p.usize("diff") == 1, rng);
        Ok(encode(&b))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let bad = || "puzzle description is corrupt".to_string();
        let mut r = Reader::new(desc);
        let n = r.range(3, MAX_N)?;
        let sol = r.take(n * n)?.to_vec();
        for line in 0..2 * n {
            let mut seen = 0u32;
            for k in 0..n {
                let i = if line < n { line * n + k } else { k * n + line - n };
                let v = sol[i] as usize;
                if v == 0 || v > n {
                    return Err(bad());
                }
                seen |= 1 << (v - 1);
            }
            if seen != (1 << n) - 1 {
                return Err(bad());
            }
        }
        let count = r.range(1, n * n)?;
        let mut cage_of = Vec::with_capacity(n * n);
        while cage_of.len() < n * n {
            let id = r.range(0, count - 1)? as u32;
            let run = r.range(1, n * n - cage_of.len())?;
            cage_of.resize(cage_of.len() + run, id);
        }
        let mut cells: Vec<Vec<u32>> = vec![Vec::new(); count];
        for (i, &c) in cage_of.iter().enumerate() {
            let list = &mut cells[c as usize];
            if list.len() == 4 {
                return Err(bad());
            }
            list.push(i as u32);
        }
        let mut cages = Vec::with_capacity(count);
        for list in cells {
            let op = Op::from_u8(r.u8()?).ok_or_else(bad)?;
            if list.is_empty() || (list.len() != 2 && matches!(op, Op::Sub | Op::Div)) {
                return Err(bad());
            }
            cages.push(Cage::new(list, op, &sol).ok_or_else(bad)?);
        }
        let mut g = CalcGame {
            n,
            sol,
            cage_of,
            cages,
            val: vec![0; n * n],
            cnt: vec![0; 2 * n * n],
            dups: 0,
            empty: 0,
            filled: Vec::new(),
            bad: Vec::new(),
            wrong: 0,
            tool: 0,
        };
        for c in &g.cages {
            if c.cells.len() == 1 {
                g.val[c.cells[0] as usize] = g.sol[c.cells[0] as usize];
            }
        }
        g.recount();
        Ok(Session::boxed(g))
    }
}

// ---------------------------------------------------------------------------
// Cages

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Add,
    Mul,
    Sub,
    Div,
}

impl Op {
    fn from_u8(b: u8) -> Option<Op> {
        [Op::Add, Op::Mul, Op::Sub, Op::Div].get(b as usize).copied()
    }
    fn sym(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Mul => "\u{d7}",
            Op::Sub => "\u{2212}",
            Op::Div => "\u{f7}",
        }
    }
}

#[derive(Clone)]
struct Cage {
    /// Ascending cell indices; the first one carries the label.
    cells: Vec<u32>,
    op: Op,
    target: u64,
}

/// What `vals` make under `op`, if the operation is defined for them.
fn combine(op: Op, vals: &[u8]) -> Option<u64> {
    match op {
        Op::Add => Some(vals.iter().map(|&v| v as u64).sum()),
        Op::Mul => vals.iter().try_fold(1u64, |a, &v| a.checked_mul(v as u64)),
        Op::Sub | Op::Div if vals.len() != 2 => None,
        Op::Sub => Some((vals[0] as u64).abs_diff(vals[1] as u64)),
        Op::Div => {
            let (a, b) = (vals[0].max(vals[1]) as u64, vals[0].min(vals[1]) as u64);
            (b > 0 && a % b == 0).then_some(a / b)
        }
    }
}

impl Cage {
    fn new(cells: Vec<u32>, op: Op, sol: &[u8]) -> Option<Cage> {
        let vals: Vec<u8> = cells.iter().map(|&i| sol[i as usize]).collect();
        let target = combine(op, &vals)?;
        Some(Cage { cells, op, target })
    }

    fn label(&self) -> String {
        if self.cells.len() == 1 { String::new() } else { format!("{}{}", self.target, self.op.sym()) }
    }
}

// ---------------------------------------------------------------------------
// Solver

struct Ctx {
    n: usize,
    cages: Vec<Cage>,
    cage_of: Vec<u32>,
}

/// Candidate digits per cell (bit d-1 for digit d) and the work still to do.
#[derive(Clone)]
struct St {
    cand: Vec<u32>,
    singles: Vec<u32>,
    cdirty: Vec<bool>,
    cstack: Vec<u32>,
    ldirty: Vec<bool>,
    lstack: Vec<u32>,
}

/// Which digits each cell of a cage can take in some tuple that makes the
/// target, given the cells' candidates and that cells sharing a row or
/// column differ.
struct Support<'a> {
    cage: &'a Cage,
    n: usize,
    k: usize,
    mask: [u32; 4],
    chosen: [u8; 4],
    sup: [u32; 4],
}

impl Support<'_> {
    fn clash(&self, d: usize, v: u8) -> bool {
        let n = self.n;
        let c = self.cage.cells[d] as usize;
        (0..d).any(|e| {
            let o = self.cage.cells[e] as usize;
            self.chosen[e] == v && (o / n == c / n || o % n == c % n)
        })
    }

    /// Depth is at most 4. The last cell's digit is computed, not searched.
    fn go(&mut self, d: usize, acc: u64) {
        let (t, op) = (self.cage.target, self.cage.op);
        if d + 1 == self.k {
            let mut opts = [0u64; 2];
            let mut m = 0;
            match op {
                Op::Add if t > acc => (opts[0], m) = (t - acc, 1),
                Op::Mul if acc > 0 && t.is_multiple_of(acc) => (opts[0], m) = (t / acc, 1),
                Op::Sub => {
                    (opts[0], m) = (acc + t, 1);
                    if t > 0 && acc > t {
                        (opts[1], m) = (acc - t, 2);
                    }
                }
                Op::Div => {
                    (opts[0], m) = (acc * t, 1);
                    if t > 1 && acc.is_multiple_of(t) {
                        (opts[1], m) = (acc / t, 2);
                    }
                }
                _ => {}
            }
            for &v in &opts[..m] {
                if v >= 1 && v <= self.n as u64 && (self.mask[d] >> (v - 1)) & 1 == 1 && !self.clash(d, v as u8) {
                    self.chosen[d] = v as u8;
                    for e in 0..self.k {
                        self.sup[e] |= 1 << (self.chosen[e] - 1);
                    }
                }
            }
            return;
        }
        let mut m = self.mask[d];
        while m != 0 {
            let v = m.trailing_zeros() as u8 + 1;
            m &= m - 1;
            if self.clash(d, v) {
                continue;
            }
            let na = match op {
                Op::Add => acc + v as u64,
                Op::Mul => acc * v as u64,
                _ => v as u64,
            };
            match op {
                Op::Add if na + (self.k - d - 1) as u64 > t => break,
                Op::Mul if !t.is_multiple_of(na) => continue,
                _ => {}
            }
            self.chosen[d] = v;
            self.go(d + 1, na);
        }
    }
}

impl St {
    fn new(ctx: &Ctx) -> St {
        let n = ctx.n;
        St {
            cand: vec![((1u64 << n) - 1) as u32; n * n],
            singles: Vec::new(),
            cdirty: vec![true; ctx.cages.len()],
            cstack: (0..ctx.cages.len() as u32).collect(),
            ldirty: vec![false; 2 * n],
            lstack: Vec::new(),
        }
    }

    fn mark_cage(&mut self, c: usize) {
        if !self.cdirty[c] {
            self.cdirty[c] = true;
            self.cstack.push(c as u32);
        }
    }

    fn mark_line(&mut self, l: usize) {
        if !self.ldirty[l] {
            self.ldirty[l] = true;
            self.lstack.push(l as u32);
        }
    }

    /// Shrink cell `i` to `new` (a subset of its candidates); false if empty.
    fn set(&mut self, ctx: &Ctx, i: usize, new: u32) -> bool {
        if new == self.cand[i] {
            return true;
        }
        if new == 0 {
            return false;
        }
        self.cand[i] = new;
        if new.count_ones() == 1 {
            self.singles.push(i as u32);
        }
        self.mark_cage(ctx.cage_of[i] as usize);
        self.mark_line(i / ctx.n);
        self.mark_line(ctx.n + i % ctx.n);
        true
    }

    fn cage(&mut self, ctx: &Ctx, c: usize) -> bool {
        let cage = &ctx.cages[c];
        let k = cage.cells.len();
        let mut s = Support { cage, n: ctx.n, k, mask: [0; 4], chosen: [0; 4], sup: [0; 4] };
        for d in 0..k {
            s.mask[d] = self.cand[cage.cells[d] as usize];
        }
        s.go(0, if cage.op == Op::Mul { 1 } else { 0 });
        let sup = s.sup;
        for d in 0..k {
            let i = cage.cells[d] as usize;
            if !self.set(ctx, i, self.cand[i] & sup[d]) {
                return false;
            }
        }
        true
    }

    /// Hidden singles of one row (`l < n`) or column.
    fn line(&mut self, ctx: &Ctx, l: usize) -> bool {
        let n = ctx.n;
        let at = |k: usize| if l < n { l * n + k } else { k * n + l - n };
        let (mut once, mut twice) = (0u32, 0u32);
        for k in 0..n {
            let c = self.cand[at(k)];
            twice |= once & c;
            once |= c;
        }
        if once != ((1u64 << n) - 1) as u32 {
            return false;
        }
        let mut uniq = once & !twice;
        while uniq != 0 {
            let bit = uniq & uniq.wrapping_neg();
            uniq &= uniq - 1;
            // None: a cell just set was the only place for two digits.
            let Some(j) = (0..n).map(at).find(|&j| self.cand[j] & bit != 0) else { return false };
            if !self.set(ctx, j, self.cand[j] & bit) {
                return false;
            }
        }
        true
    }

    /// Propagate until nothing is left to do; false on a contradiction.
    fn run(&mut self, ctx: &Ctx) -> bool {
        let n = ctx.n;
        loop {
            if let Some(i) = self.singles.pop() {
                let i = i as usize;
                let v = self.cand[i];
                let (r, c) = (i / n, i % n);
                for k in 0..n {
                    for j in [r * n + k, k * n + c] {
                        if j != i && self.cand[j] & v != 0 && !self.set(ctx, j, self.cand[j] & !v) {
                            return false;
                        }
                    }
                }
            } else if let Some(c) = self.cstack.pop() {
                self.cdirty[c as usize] = false;
                if !self.cage(ctx, c as usize) {
                    return false;
                }
            } else if let Some(l) = self.lstack.pop() {
                self.ldirty[l as usize] = false;
                if !self.line(ctx, l as usize) {
                    return false;
                }
            } else {
                return true;
            }
        }
    }

    fn open(&self) -> usize {
        self.cand.iter().filter(|c| c.count_ones() > 1).count()
    }
}

/// Count solutions (up to 2) from a propagated state, within a node budget.
/// Depth is at most the cell count, and this runs only up to SEARCH_LIMIT.
fn search(ctx: &Ctx, st: &St, nodes: &mut usize, found: &mut usize) {
    if *found >= 2 || *nodes > NODE_BUDGET {
        return;
    }
    let pick = (0..st.cand.len()).filter(|&i| st.cand[i].count_ones() > 1).min_by_key(|&i| st.cand[i].count_ones());
    let Some(i) = pick else {
        *found += 1;
        return;
    };
    let mut m = st.cand[i];
    while m != 0 {
        let bit = m & m.wrapping_neg();
        m &= m - 1;
        *nodes += 1;
        let mut next = st.clone();
        if next.set(ctx, i, bit) && next.run(ctx) {
            search(ctx, &next, nodes, found);
        }
        if *found >= 2 || *nodes > NODE_BUDGET {
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// Generation

struct Board {
    n: usize,
    sol: Vec<u8>,
    ctx: Ctx,
}

fn latin(n: usize, rng: &mut Rng) -> Vec<u8> {
    let mut g: Vec<u8> = (0..n * n).map(|i| ((i / n + i % n) % n) as u8 + 1).collect();
    let mut pos = vec![0usize; n + 1];
    let mut cols = Vec::new();
    for _ in 0..10 * n {
        let a = rng.below(n);
        let mut b = rng.below(n - 1);
        if b >= a {
            b += 1;
        }
        for c in 0..n {
            pos[g[a * n + c] as usize] = c;
        }
        // The columns that must swap together so both rows stay permutations.
        let start = rng.below(n);
        cols.clear();
        let mut c = start;
        loop {
            cols.push(c);
            c = pos[g[b * n + c] as usize];
            if c == start {
                break;
            }
        }
        for &c in &cols {
            g.swap(a * n + c, b * n + c);
        }
    }
    g
}

fn connected(cells: &[u32], n: usize) -> bool {
    let adjacent = |a: u32, b: u32| {
        let (a, b) = (a as usize, b as usize);
        (a / n).abs_diff(b / n) + (a % n).abs_diff(b % n) == 1
    };
    let mut seen = [false; 4];
    let mut stack = vec![0usize];
    seen[0] = true;
    let mut count = 1;
    while let Some(x) = stack.pop() {
        for y in 0..cells.len() {
            if !seen[y] && adjacent(cells[x], cells[y]) {
                seen[y] = true;
                count += 1;
                stack.push(y);
            }
        }
    }
    count == cells.len()
}

fn pick_size(n: usize, rng: &mut Rng) -> usize {
    let r = rng.below(100);
    let cuts = if n <= 12 {
        [8, 48, 83]
    } else if n <= 20 {
        [20, 65, 100]
    } else {
        [30, 75, 100]
    };
    1 + cuts.iter().filter(|&&c| r >= c).count()
}

fn choose_op(cells: &[u32], sol: &[u8], ops: usize, rng: &mut Rng) -> Op {
    if cells.len() == 1 || ops == 2 {
        return Op::Add;
    }
    let mut options = vec![Op::Add, Op::Mul];
    if cells.len() == 2 && ops == 0 {
        options.push(Op::Sub);
        let (a, b) = (sol[cells[0] as usize], sol[cells[1] as usize]);
        if a.max(b).is_multiple_of(a.min(b)) {
            options.push(Op::Div);
        }
    }
    let op = options[rng.below(options.len())];
    // A product that does not fit becomes a sum.
    let vals: Vec<u8> = cells.iter().map(|&i| sol[i as usize]).collect();
    if combine(op, &vals).is_none() { Op::Add } else { op }
}

fn partition(n: usize, sol: &[u8], ops: usize, rng: &mut Rng) -> Ctx {
    let mut cage_of = vec![u32::MAX; n * n];
    let mut cages: Vec<Cage> = Vec::new();
    let mut order: Vec<u32> = (0..(n * n) as u32).collect();
    rng.shuffle(&mut order);
    let mut near: Vec<u32> = Vec::new();
    for &s in &order {
        if cage_of[s as usize] != u32::MAX {
            continue;
        }
        let id = cages.len() as u32;
        let size = pick_size(n, rng);
        let mut cells = vec![s];
        cage_of[s as usize] = id;
        while cells.len() < size {
            near.clear();
            for &c in &cells {
                let (x, y) = (c as usize % n, c as usize / n);
                let mut push = |j: usize| {
                    if cage_of[j] == u32::MAX {
                        near.push(j as u32);
                    }
                };
                if x > 0 {
                    push(c as usize - 1);
                }
                if x + 1 < n {
                    push(c as usize + 1);
                }
                if y > 0 {
                    push(c as usize - n);
                }
                if y + 1 < n {
                    push(c as usize + n);
                }
            }
            if near.is_empty() {
                break;
            }
            let j = near[rng.below(near.len())];
            cage_of[j as usize] = id;
            cells.push(j);
        }
        cells.sort_unstable();
        let op = choose_op(&cells, sol, ops, rng);
        cages.push(Cage::new(cells, op, sol).expect("operation fits the solution"));
    }
    Ctx { n, cages, cage_of }
}

/// Cage `c` gives up cells as single-cell cages, and the solver is told.
fn extract(ctx: &mut Ctx, st: &mut St, sol: &[u8], c: usize, rng: &mut Rng) {
    let cells = ctx.cages[c].cells.clone();
    let k = cells.len();
    let (take, rest): (Vec<u32>, Vec<u32>) = if k == 2 {
        (cells, Vec::new())
    } else {
        let mut idx: Vec<usize> = (0..k).collect();
        rng.shuffle(&mut idx);
        let mut chosen = None;
        for &x in &idx {
            let rest: Vec<u32> = cells.iter().enumerate().filter(|&(j, _)| j != x).map(|(_, &v)| v).collect();
            if connected(&rest, ctx.n) {
                chosen = Some((vec![cells[x]], rest));
                break;
            }
        }
        chosen.expect("a polyomino has a removable cell")
    };
    let op = ctx.cages[c].op;
    let mut singles = take.clone();
    if rest.is_empty() {
        ctx.cages[c] = Cage::new(vec![singles.remove(0)], Op::Add, sol).unwrap();
    } else {
        let op = if rest.len() == 1 { Op::Add } else { op };
        ctx.cages[c] = Cage::new(rest.clone(), op, sol).unwrap();
    }
    for &cell in &singles {
        let id = ctx.cages.len();
        ctx.cages.push(Cage::new(vec![cell], Op::Add, sol).unwrap());
        ctx.cage_of[cell as usize] = id as u32;
        st.cdirty.push(false);
    }
    for &cell in &take {
        let i = cell as usize;
        st.set(ctx, i, 1 << (sol[i] - 1));
    }
    st.mark_cage(c);
}

fn try_build(n: usize, ops: usize, hard: bool, rng: &mut Rng) -> Board {
    let sol = latin(n, rng);
    let mut ctx = partition(n, &sol, ops, rng);
    let mut st = St::new(&ctx);
    assert!(st.run(&ctx), "solution contradicts itself");
    let batch_div = if n > 12 { 30 } else { usize::MAX };
    loop {
        let open = st.open();
        if open == 0 {
            break;
        }
        if hard && n <= SEARCH_LIMIT {
            let (mut nodes, mut found) = (0, 0);
            search(&ctx, &st, &mut nodes, &mut found);
            if found == 1 && nodes <= NODE_BUDGET {
                break;
            }
        }
        let mut touched: Vec<usize> = (0..ctx.cages.len())
            .filter(|&c| ctx.cages[c].cells.iter().any(|&i| st.cand[i as usize].count_ones() > 1))
            .collect();
        rng.shuffle(&mut touched);
        touched.truncate(1 + open / batch_div);
        for c in touched {
            extract(&mut ctx, &mut st, &sol, c, rng);
        }
        assert!(st.run(&ctx), "solution contradicts itself");
    }
    Board { n, sol, ctx }
}

fn build(n: usize, ops: usize, hard: bool, rng: &mut Rng) -> Board {
    let mut attempt = 0;
    loop {
        let b = try_build(n, ops, hard, rng);
        attempt += 1;
        if b.ctx.cages.iter().any(|c| c.cells.len() > 1) || attempt >= 100 {
            return b;
        }
    }
}

fn encode(b: &Board) -> Vec<u8> {
    let n = b.n;
    let mut order: Vec<usize> = (0..b.ctx.cages.len()).collect();
    order.sort_by_key(|&c| b.ctx.cages[c].cells[0]);
    let mut new_id = vec![0u64; order.len()];
    for (k, &c) in order.iter().enumerate() {
        new_id[c] = k as u64;
    }
    let mut out = Writer::new();
    out.var(n as u64);
    out.bytes(&b.sol);
    out.var(order.len() as u64);
    let ids: Vec<u64> = b.ctx.cage_of.iter().map(|&c| new_id[c as usize]).collect();
    let mut i = 0;
    while i < ids.len() {
        let mut j = i + 1;
        while j < ids.len() && ids[j] == ids[i] {
            j += 1;
        }
        out.var(ids[i]);
        out.var((j - i) as u64);
        i = j;
    }
    for &c in &order {
        out.u8(b.ctx.cages[c].op as u8);
    }
    out.0
}

// ---------------------------------------------------------------------------
// Play

struct CalcGame {
    n: usize,
    sol: Vec<u8>,
    cage_of: Vec<u32>,
    cages: Vec<Cage>,
    /// Entries, 0 for empty; single-cell cages are filled in and fixed.
    val: Vec<u8>,
    /// Per row (0..n) and column (n..2n) and digit, how often it is entered.
    cnt: Vec<u8>,
    /// (line, digit) pairs entered more than once.
    dups: usize,
    empty: usize,
    filled: Vec<u8>,
    bad: Vec<bool>,
    /// Full cages whose arithmetic is wrong.
    wrong: usize,
    /// Digit tool 0..n-1, or n for the eraser.
    tool: usize,
}

enum CalcMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl CalcGame {
    fn recount(&mut self) {
        let n = self.n;
        self.cnt.iter_mut().for_each(|c| *c = 0);
        self.dups = 0;
        self.empty = 0;
        for i in 0..n * n {
            let v = self.val[i] as usize;
            if v == 0 {
                self.empty += 1;
                continue;
            }
            for line in [i / n, n + i % n] {
                let c = &mut self.cnt[line * n + v - 1];
                *c += 1;
                if *c == 2 {
                    self.dups += 1;
                }
            }
        }
        self.filled =
            self.cages.iter().map(|c| c.cells.iter().filter(|&&i| self.val[i as usize] != 0).count() as u8).collect();
        self.bad = (0..self.cages.len()).map(|c| self.cage_wrong(c)).collect();
        self.wrong = self.bad.iter().filter(|&&b| b).count();
    }

    fn cage_wrong(&self, c: usize) -> bool {
        let cage = &self.cages[c];
        if self.filled[c] as usize != cage.cells.len() {
            return false;
        }
        let mut vals = [0u8; 4];
        for (d, &i) in cage.cells.iter().enumerate() {
            vals[d] = self.val[i as usize];
        }
        combine(cage.op, &vals[..cage.cells.len()]) != Some(cage.target)
    }

    fn given(&self, i: usize) -> bool {
        self.cages[self.cage_of[i] as usize].cells.len() == 1
    }

    fn clash(&self, i: usize) -> bool {
        let (n, v) = (self.n, self.val[i] as usize);
        v != 0 && (self.cnt[(i / n) * n + v - 1] > 1 || self.cnt[(n + i % n) * n + v - 1] > 1)
    }

    fn tool_digit(&self) -> u8 {
        if self.tool >= self.n { 0 } else { self.tool as u8 + 1 }
    }
}

impl Rules for CalcGame {
    type Move = CalcMove;

    /// The equal digits it clashes with.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.n, self.n);
        let i = y * w + x;
        if x >= w || y >= h || !self.clash(i) {
            return Vec::new();
        }
        let cells = (0..w).map(|k| y * w + k).chain((0..h).map(|k| k * w + x)).filter(|&j| self.val[j] == self.val[i]);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.n as f32, self.n as f32)
    }

    fn label(&self, mv: &CalcMove) -> Option<String> {
        let CalcMove::Set(i, v) = *mv else { return None };
        let (r, c) = (i as usize / self.n + 1, i as usize % self.n + 1);
        Some(if v == 0 { format!("r{r}c{c} cleared") } else { format!("r{r}c{c} = {v}") })
    }

    fn input(&mut self, input: &Input) -> Act<CalcMove> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x, y, self.n, self.n) else { return Act::None };
                let v = self.val[i];
                let set = |d: u8| Act::Move(CalcMove::Set(i as u32, d));
                match button {
                    Button::Left if self.given(i) => {
                        if self.tool == v as usize - 1 {
                            return Act::None;
                        }
                        self.tool = v as usize - 1;
                        Act::Redraw
                    }
                    Button::Left => match self.tool_digit() {
                        0 if v != 0 => set(0),
                        0 => Act::None,
                        d if v == d => set(0),
                        d => set(d),
                    },
                    Button::Right if v != 0 && !self.given(i) => set(0),
                    _ => Act::None,
                }
            }
            Input::Key(k) => {
                let tool = match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
                    Some(0) => self.n,
                    Some(d) if d as usize <= self.n => d as usize - 1,
                    _ => return Act::None,
                };
                if tool == self.tool {
                    return Act::None;
                }
                self.tool = tool;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: CalcMove) -> CalcMove {
        match mv {
            CalcMove::Set(i, d) => {
                let (n, i) = (self.n, i as usize);
                let old = self.val[i];
                if old == d {
                    return CalcMove::Set(i as u32, old);
                }
                for line in [i / n, n + i % n] {
                    if old != 0 {
                        let c = &mut self.cnt[line * n + old as usize - 1];
                        if *c == 2 {
                            self.dups -= 1;
                        }
                        *c -= 1;
                    }
                    if d != 0 {
                        let c = &mut self.cnt[line * n + d as usize - 1];
                        *c += 1;
                        if *c == 2 {
                            self.dups += 1;
                        }
                    }
                }
                self.empty = self.empty + (d == 0) as usize - (old == 0) as usize;
                self.val[i] = d;
                let c = self.cage_of[i] as usize;
                self.filled[c] = self.filled[c] + (d != 0) as u8 - (old != 0) as u8;
                let now = self.cage_wrong(c);
                self.wrong = self.wrong + now as usize - self.bad[c] as usize;
                self.bad[c] = now;
                CalcMove::Set(i as u32, old)
            }
            CalcMove::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                CalcMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.dups == 0 && self.wrong == 0
    }

    fn solve_move(&self) -> CalcMove {
        CalcMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<CalcMove>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| CalcMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let plural = |k: usize| if k == 1 { "" } else { "s" };
        let mut parts = Vec::new();
        if self.empty > 0 {
            parts.push(format!("{} cell{} empty", self.empty, plural(self.empty)));
        }
        if self.wrong > 0 {
            parts.push(format!("{} cage{} wrong", self.wrong, plural(self.wrong)));
        }
        if self.dups > 0 {
            parts.push(format!("{} duplicate{} in rows or columns", self.dups, plural(self.dups)));
        }
        if parts.is_empty() { "Solved.".into() } else { format!("{}.", parts.join(", ")) }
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
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        let (x0, y0, x1, y1, s) = v.cells(n, n);
        c.rect(0.0, 0.0, n as f32, n as f32, t.cell);
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let i = y * n + x;
                let colour = if s == 1 && self.clash(i) {
                    t.err_bg
                } else if self.given(i) {
                    t.given
                } else if self.val[i] != 0 {
                    t.accent_bg
                } else {
                    t.cell
                };
                if colour != t.cell {
                    c.rect(x as f32, y as f32, s.min(n - x) as f32, s.min(n - y) as f32, colour);
                }
            }
        }
        c.grid(v, t, n, n, 0, 0);
        if s > 1 {
            return;
        }
        // Heavy borders between cages.
        let w = 0.07;
        let e = w / 2.0;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let (fx, fy) = (x as f32, y as f32);
                if x + 1 < n && self.cage_of[i] != self.cage_of[i + 1] {
                    c.line(fx + 1.0, fy - e, fx + 1.0, fy + 1.0 + e, w, t.grid_bold);
                }
                if y + 1 < n && self.cage_of[i] != self.cage_of[i + n] {
                    c.line(fx - e, fy + 1.0, fx + 1.0 + e, fy + 1.0, w, t.grid_bold);
                }
            }
        }
        if v.scale < TEXT_SCALE {
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let (fx, fy) = (x as f32, y as f32);
                let d = self.val[i];
                if d != 0 {
                    let colour = if self.clash(i) {
                        t.err
                    } else if self.given(i) {
                        t.ink
                    } else {
                        t.accent
                    };
                    let (cy, size) = if self.given(i) { (0.5, 0.6) } else { (0.62, 0.5) };
                    c.num(fx + 0.5, fy + cy, size, colour, d as u64);
                }
                let cage_id = self.cage_of[i] as usize;
                let cage = &self.cages[cage_id];
                if cage.cells[0] as usize == i && cage.cells.len() > 1 {
                    let label = cage.label();
                    let len = label.chars().count() as f32;
                    let size = 0.3f32.min(0.9 / (0.62 * len));
                    if size * v.scale >= 5.0 {
                        let colour = if self.bad[cage_id] { t.err } else { t.ink };
                        c.text(fx + 0.06 + 0.31 * size * len, fy + 0.06 + 0.55 * size, size, colour, &label);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(n: usize, ops: usize, hard: bool, seed: u64) -> Board {
        build(n, ops, hard, &mut Rng::new(seed))
    }

    fn check_rules(b: &Board, ops: usize) {
        let n = b.n;
        for line in 0..2 * n {
            let mut seen = 0u32;
            for k in 0..n {
                let i = if line < n { line * n + k } else { k * n + line - n };
                seen |= 1 << (b.sol[i] - 1);
            }
            assert_eq!(seen, (1 << n) - 1);
        }
        let mut total = 0;
        for (c, cage) in b.ctx.cages.iter().enumerate() {
            total += cage.cells.len();
            assert!((1..=4).contains(&cage.cells.len()));
            assert!(connected(&cage.cells, n));
            let vals: Vec<u8> = cage.cells.iter().map(|&i| b.sol[i as usize]).collect();
            assert_eq!(combine(cage.op, &vals), Some(cage.target), "cage {c} target");
            if ops == 2 {
                assert_eq!(cage.op, Op::Add);
            }
            if ops == 1 {
                assert!(matches!(cage.op, Op::Add | Op::Mul));
            }
            for &i in &cage.cells {
                assert_eq!(b.ctx.cage_of[i as usize] as usize, c);
            }
        }
        assert_eq!(total, n * n);
    }

    fn count(b: &Board, i: usize, vals: &mut Vec<u8>, found: &mut usize) {
        let n = b.n;
        if *found >= 2 {
            return;
        }
        if i == n * n {
            *found += 1;
            return;
        }
        for d in 1..=n as u8 {
            if (0..i % n).any(|k| vals[i - 1 - k] == d) || (0..i / n).any(|k| vals[i - n * (k + 1)] == d) {
                continue;
            }
            vals.push(d);
            let cage = &b.ctx.cages[b.ctx.cage_of[i] as usize];
            let ok = *cage.cells.last().unwrap() as usize != i || {
                let vs: Vec<u8> = cage.cells.iter().map(|&j| vals[j as usize]).collect();
                combine(cage.op, &vs) == Some(cage.target)
            };
            if ok {
                count(b, i + 1, vals, found);
            }
            vals.pop();
        }
    }

    #[test]
    fn targets_match_and_small_boards_are_unique() {
        for n in 3..=5 {
            for ops in 0..3 {
                for hard in [false, true] {
                    for seed in 0..6 {
                        let b = board(n, ops, hard, seed * 7 + n as u64);
                        check_rules(&b, ops);
                        let mut found = 0;
                        count(&b, 0, &mut Vec::new(), &mut found);
                        assert_eq!(found, 1, "n={n} ops={ops} hard={hard} seed={seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn larger_boards_follow_the_rules_and_easy_ones_are_solved_by_logic() {
        for (n, hard) in [(6, false), (8, true), (9, false), (12, false), (20, false)] {
            let b = board(n, 0, hard, 3);
            check_rules(&b, 0);
            if !hard {
                let mut st = St::new(&b.ctx);
                assert!(st.run(&b.ctx));
                assert_eq!(st.open(), 0, "n={n} left open");
                for (i, &c) in st.cand.iter().enumerate() {
                    assert_eq!(c, 1 << (b.sol[i] - 1));
                }
            }
        }
    }

    #[test]
    fn thirty_by_thirty_is_quick_and_logic_solves_it() {
        let t = std::time::Instant::now();
        let b = board(30, 0, false, 1);
        println!("n=30 generated in {:?}", t.elapsed());
        check_rules(&b, 0);
        let mut st = St::new(&b.ctx);
        assert!(st.run(&b.ctx));
        assert_eq!(st.open(), 0);
        let singles = b.ctx.cages.iter().filter(|c| c.cells.len() == 1).count();
        println!("n=30: {singles} givens of {} cages", b.ctx.cages.len());
    }

    fn click(game: &mut dyn Game, i: usize, n: usize, button: Button) {
        let (x, y) = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn typing_the_solution_wins() {
        for (n, seed) in [(4, 1), (6, 2), (9, 3), (12, 4)] {
            let b = board(n, 0, false, seed);
            let mut game = crate::load("calcudoku", &encode(&b)).unwrap();
            assert!(!game.solved());
            for i in 0..n * n {
                if b.ctx.cages[b.ctx.cage_of[i] as usize].cells.len() > 1 {
                    assert!(!game.solved());
                    game.set_tool(b.sol[i] as usize - 1);
                    click(&mut *game, i, n, Button::Left);
                }
            }
            assert!(game.solved(), "n={n}: {}", game.status());
            assert_eq!(game.status(), "Solved.");
        }
    }

    #[test]
    fn mistakes_are_counted_and_undone() {
        let b = board(5, 0, false, 9);
        let n = 5;
        let mut game = crate::load("calcudoku", &encode(&b)).unwrap();
        let free: Vec<usize> = (0..n * n).filter(|&i| b.ctx.cages[b.ctx.cage_of[i] as usize].cells.len() > 1).collect();
        let before = game.status();
        // Two equal digits in one row or column are a duplicate.
        let (a, c) = free
            .iter()
            .flat_map(|&a| free.iter().map(move |&c| (a, c)))
            .find(|&(a, c)| a < c && (a / n == c / n || a % n == c % n))
            .unwrap();
        game.set_tool(0);
        click(&mut *game, a, n, Button::Left);
        click(&mut *game, c, n, Button::Left);
        assert!(game.status().contains("duplicate"), "{}", game.status());
        click(&mut *game, c, n, Button::Right);
        assert!(!game.status().contains("duplicate"));
        game.undo();
        game.undo();
        game.undo();
        assert_eq!(game.status(), before);
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let d = encode(&board(4, 0, false, 2));
        for cut in 0..d.len() {
            let _ = crate::load("calcudoku", &d[..cut]);
        }
        let mut e = d.clone();
        e[1] = e[2];
        assert!(crate::load("calcudoku", &e).is_err());
        let mut e = d.clone();
        *e.last_mut().unwrap() = 9;
        assert!(crate::load("calcudoku", &e).is_err());
    }
}
