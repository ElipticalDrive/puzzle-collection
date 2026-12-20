//! Suguru: fill each region of s cells with 1 to s so that equal numbers
//! never touch, not even diagonally.
//!
//! Generation:
//! 1. A fixed valid board: 2×2 regions numbered 1 2 / 3 4 everywhere.
//! 2. It is stirred: two neighbouring regions are joined or cut anew and
//!    numbered by bipartite matching (inside a region all numbers differ, so
//!    only the numbers around it restrict it), and the change is kept when a
//!    numbering exists. Every step is local, so this is linear and cannot
//!    fail.
//! 3. Givens. A solver (only one value left, only one place in a region, a
//!    number confined to cells that all see an outside cell) has to finish,
//!    which proves the solution unique. Up to [`PRUNE_LIMIT`] cells it also
//!    looks one step ahead and every given it can do without is removed;
//!    above that some cells are given at random and more wherever the solver
//!    stalls.
//!
//! Three numbers can never fill a 2×2 block, and four force a rigid pattern
//! in every one, so the largest region `k` runs from 5 to 9.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View,
    Writer, key,
};

pub struct Suguru;

const MAX_SIDE: usize = 1000;
/// Up to this many cells givens are pruned one by one, with look-ahead.
const PRUNE_LIMIT: usize = 2500;
/// Above [`PRUNE_LIMIT`], the share of cells given before the solver starts.
const SHARE_PERCENT: usize = 30;
const NONE: u32 = u32::MAX;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 6),
    ParamSpec::int("k", "Largest region", 5, 9, 5),
];

impl Puzzle for Suguru {
    fn id(&self) -> &'static str {
        "suguru"
    }
    fn name(&self) -> &'static str {
        "Suguru"
    }
    fn blurb(&self) -> &'static str {
        "Fill every region of s cells with 1 to s so that equal numbers never touch, even diagonally."
    }
    fn help(&self) -> &'static str {
        "Pick a number from the toolbar and click a cell to write it; right-click clears it. Typing a digit \
         also writes into the last clicked cell (0 or Backspace clears, arrows move). Clicking a given picks \
         its number. Clashing numbers turn red. Every puzzle, at every size, has exactly one solution."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5,k=5"),
            ("6×6", "w=6,h=6,k=5"),
            ("8×8", "w=8,h=8,k=5"),
            ("10×10, up to 6", "w=10,h=10,k=6"),
            ("15×12", "w=15,h=12,k=5"),
            ("25×20", "w=25,h=20,k=5"),
            ("100×70", "w=100,h=70,k=5"),
            ("1000×700", "w=1000,h=700,k=5"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, k) = (p.usize("w"), p.usize("h"), p.usize("k"));
        let (layout, sol) = build(w, h, k, rng);
        let given = givens(&layout, &sol, rng);

        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(k as u64);
        out.var(layout.regions() as u64);
        let n = w * h;
        let mut i = 0;
        while i < n {
            let mut j = i + 1;
            while j < n && layout.reg[j] == layout.reg[i] {
                j += 1;
            }
            out.var(layout.reg[i] as u64);
            out.var((j - i) as u64);
            i = j;
        }
        out.bytes(&sol);
        let mut bits = vec![0u8; n.div_ceil(8)];
        for (i, &g) in given.iter().enumerate() {
            bits[i / 8] |= (g as u8) << (i % 8);
        }
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        const CORRUPT: &str = "puzzle description is corrupt";
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let k = r.range(5, 9)?;
        let n = w * h;
        let regions = r.range(1, n)?;
        let mut reg = Vec::with_capacity(n);
        while reg.len() < n {
            let id = r.range(0, regions - 1)? as u32;
            let run = r.range(1, n - reg.len())?;
            reg.resize(reg.len() + run, id);
        }
        let sol = r.take(n)?.to_vec();
        let bits = r.take(n.div_ceil(8))?;
        let given: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        let layout = Layout::from_ids(w, h, reg, regions).filter(|l| (0..regions).all(|r| l.size(r) <= k));
        let layout = layout.ok_or(CORRUPT)?;
        if (0..n).any(|i| sol[i] == 0 || sol[i] as usize > layout.size(layout.reg[i] as usize)) {
            return Err(CORRUPT.into());
        }
        let val = (0..n).map(|i| if given[i] { sol[i] } else { 0 }).collect();
        let mut game = SuguruGame {
            k,
            layout,
            sol: sol.clone(),
            given,
            val: sol,
            count: vec![[0; 10]; regions],
            empty: 0,
            touching: 0,
            repeats: 0,
            tool: 0,
            sel: None,
        };
        game.recount();
        if !game.solved() {
            return Err(CORRUPT.into());
        }
        game.val = val;
        game.recount();
        Ok(Session::boxed(game))
    }
}

/// The up to eight cells around `i`.
fn around(w: usize, h: usize, i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    let xs = x.saturating_sub(1)..(x + 2).min(w);
    (y.saturating_sub(1)..(y + 2).min(h))
        .flat_map(move |yy| xs.clone().map(move |xx| yy * w + xx))
        .filter(move |&j| j != i)
}

/// The up to four orthogonal neighbours of `i`.
fn beside(w: usize, h: usize, i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)]
        .into_iter()
        .flatten()
}

/// Which region each cell is in, and the cells of each region.
struct Layout {
    w: usize,
    h: usize,
    reg: Vec<u32>,
    /// The cells of region r are `cells[off[r]..off[r + 1]]`.
    off: Vec<u32>,
    cells: Vec<u32>,
}

impl Layout {
    /// None if some id below `regions` has no cell.
    fn from_ids(w: usize, h: usize, reg: Vec<u32>, regions: usize) -> Option<Layout> {
        let mut off = vec![0u32; regions + 1];
        for &r in &reg {
            off[r as usize + 1] += 1;
        }
        if off[1..].contains(&0) {
            return None;
        }
        for r in 0..regions {
            off[r + 1] += off[r];
        }
        let mut next = off.clone();
        let mut cells = vec![0u32; reg.len()];
        for (i, &r) in reg.iter().enumerate() {
            cells[next[r as usize] as usize] = i as u32;
            next[r as usize] += 1;
        }
        Some(Layout { w, h, reg, off, cells })
    }

    fn regions(&self) -> usize {
        self.off.len() - 1
    }

    fn size(&self, r: usize) -> usize {
        (self.off[r + 1] - self.off[r]) as usize
    }

    fn members(&self, r: usize) -> &[u32] {
        &self.cells[self.off[r] as usize..self.off[r + 1] as usize]
    }
}

// ---------------------------------------------------------------- filling

/// Re-cuts tried per cell to stir the starting board.
const STIR: usize = 30;

struct Filler {
    w: usize,
    h: usize,
    k: usize,
    reg: Vec<u32>,
    members: Vec<Vec<u32>>,
    val: Vec<u8>,
}

impl Filler {
    /// A plain valid board: the numbers 1 2 / 3 4 repeat in blocks of 2×2.
    /// An odd last column or row alternates 1 and 5, each 5 joining the block
    /// beside it, so this needs regions of five.
    fn start(w: usize, h: usize, k: usize) -> Filler {
        let (bw, bh) = (w / 2, h / 2);
        let mut f = Filler { w, h, k, reg: vec![NONE; w * h], members: Vec::new(), val: vec![0; w * h] };
        f.members.resize(bw * bh, Vec::new());
        for y in 0..h {
            for x in 0..w {
                let (odd_x, odd_y) = (x == 2 * bw, y == 2 * bh);
                let mut v = 1 + (x % 2) as u8 + 2 * (y % 2) as u8;
                let mut block = (!odd_x && !odd_y).then(|| y / 2 * bw + x / 2);
                if odd_x && !odd_y && y % 2 == 1 {
                    (v, block) = (5, Some(y / 2 * bw + bw - 1));
                }
                // Beside the corner the 5 would meet its twin: it stays a 2.
                let corner = w % 2 == 1 && odd_y && x + 2 >= w;
                if odd_y && !odd_x && x % 2 == 1 && !corner {
                    (v, block) = (5, Some((bh - 1) * bw + x / 2));
                }
                let i = y * w + x;
                let id = match block {
                    Some(b) => b,
                    None if corner && x == w - 1 => f.reg[i - 1] as usize,
                    None => {
                        f.members.push(Vec::new());
                        f.members.len() - 1
                    }
                };
                f.val[i] = v;
                f.reg[i] = id as u32;
                f.members[id].push(i as u32);
            }
        }
        f
    }

    /// Number the cells 1 to their count, each once, avoiding the numbers
    /// they touch outside the set: a bipartite matching.
    fn number(&mut self, cells: &[u32], rng: &mut Rng) -> bool {
        let s = cells.len();
        let mut allowed = [0u16; 9];
        for (a, &c) in allowed.iter_mut().zip(cells) {
            *a = (1u16 << s) - 1;
            for j in around(self.w, self.h, c as usize) {
                let v = self.val[j];
                if v != 0 {
                    *a &= !(1 << (v - 1));
                }
            }
        }
        let mut owner = [usize::MAX; 9];
        for i in 0..s {
            let mut seen = 0u16;
            if !augment(i, &allowed, &mut owner, &mut seen, rng) {
                return false;
            }
        }
        for (v, &i) in owner.iter().take(s).enumerate() {
            self.val[cells[i] as usize] = v as u8 + 1;
        }
        true
    }

    /// Cut the union of two neighbouring regions anew (or join them) and
    /// number the result; nothing changes if that cannot be done.
    fn recut(&mut self, a: u32, b: u32, rng: &mut Rng) {
        let mut union = [0u32; 18];
        let (na, nb) = (self.members[a as usize].len(), self.members[b as usize].len());
        let n = na + nb;
        union[..na].copy_from_slice(&self.members[a as usize]);
        union[na..n].copy_from_slice(&self.members[b as usize]);
        let union = &union[..n];
        // The first part is a random connected piece; the rest must be one too.
        let mut first = [0u32; 18];
        let mut rest = [0u32; 18];
        let (mut len, mut left) = (n, 0);
        if n <= self.k {
            first[..n].copy_from_slice(union);
        } else {
            let want = n - self.k + rng.below(2 * self.k - n + 1);
            first[0] = union[rng.below(n)];
            len = 1;
            while len < want {
                let mut open = [0u32; 18];
                let mut m = 0;
                for &c in union {
                    if !first[..len].contains(&c) && self.touches_side(c, &first[..len]) {
                        open[m] = c;
                        m += 1;
                    }
                }
                first[len] = open[rng.below(m)];
                len += 1;
            }
            for &c in union {
                if !first[..len].contains(&c) {
                    rest[left] = c;
                    left += 1;
                }
            }
            let mut reached = 1;
            let mut i = 0;
            while i < reached {
                let unreached = reached;
                for j in unreached..left {
                    if self.touches_side(rest[j], &rest[i..i + 1]) {
                        rest.swap(j, reached);
                        reached += 1;
                    }
                }
                i += 1;
            }
            if reached < left {
                return;
            }
        }
        let mut old = [0u8; 18];
        for (o, &c) in old.iter_mut().zip(union) {
            *o = self.val[c as usize];
            self.val[c as usize] = 0;
        }
        if self.number(&first[..len], rng) && (left == 0 || self.number(&rest[..left], rng)) {
            for (id, part) in [(a, &first[..len]), (b, &rest[..left])] {
                for &c in part {
                    self.reg[c as usize] = id;
                }
                self.members[id as usize].clear();
                self.members[id as usize].extend_from_slice(part);
            }
        } else {
            for (&c, &o) in union.iter().zip(&old) {
                self.val[c as usize] = o;
            }
        }
    }

    fn touches_side(&self, c: u32, set: &[u32]) -> bool {
        beside(self.w, self.h, c as usize).any(|j| set.contains(&(j as u32)))
    }

    fn stir(&mut self, rng: &mut Rng) {
        let n = self.w * self.h;
        for _ in 0..n * if n > 100_000 { STIR / 2 } else { STIR } {
            crate::work::tick(1);
            let i = rng.below(n);
            let j = match rng.below(4) {
                0 if !i.is_multiple_of(self.w) => i - 1,
                1 if i % self.w + 1 < self.w => i + 1,
                2 if i >= self.w => i - self.w,
                3 if i + self.w < n => i + self.w,
                _ => continue,
            };
            if self.reg[i] != self.reg[j] {
                self.recut(self.reg[i], self.reg[j], rng);
            }
        }
    }
}

fn augment(i: usize, allowed: &[u16; 9], owner: &mut [usize; 9], seen: &mut u16, rng: &mut Rng) -> bool {
    let mut open = allowed[i] & !*seen;
    while open != 0 {
        crate::work::tick(1);
        let v = rng.bit(open as u64) as usize;
        *seen |= 1 << v;
        if owner[v] == usize::MAX || augment(owner[v], allowed, owner, seen, rng) {
            owner[v] = i;
            return true;
        }
        open = allowed[i] & !*seen;
    }
    false
}

/// Regions and a solution for them.
fn build(w: usize, h: usize, k: usize, rng: &mut Rng) -> (Layout, Vec<u8>) {
    let mut f = Filler::start(w, h, k);
    f.stir(rng);
    // Number the regions in order of first appearance.
    let mut label = vec![NONE; f.members.len()];
    let mut count = 0;
    let mut reg = f.reg;
    for r in reg.iter_mut() {
        let l = &mut label[*r as usize];
        if *l == NONE {
            *l = count;
            count += 1;
        }
        *r = *l;
    }
    let layout = Layout::from_ids(w, h, reg, count as usize).expect("every label has a cell");
    (layout, f.val)
}

// ---------------------------------------------------------------- solving

/// Candidate sets with the deductions a player makes. Bit v−1 stands for v.
struct Solver<'a> {
    l: &'a Layout,
    cand: Vec<u16>,
    done: Vec<bool>,
    left: usize,
    /// Cells down to one candidate, and regions to look at again.
    single: Vec<u32>,
    dirty: Vec<u32>,
    is_dirty: Vec<bool>,
    /// Earlier values, kept while looking ahead.
    trail: Vec<(u32, u16, bool)>,
    probing: bool,
}

impl<'a> Solver<'a> {
    fn new(l: &'a Layout) -> Self {
        let n = l.w * l.h;
        let cand: Vec<u16> = (0..n).map(|i| (1 << l.size(l.reg[i] as usize)) - 1).collect();
        let regions = l.regions();
        let single = (0..n as u32).filter(|&i| cand[i as usize].count_ones() == 1).collect();
        Solver {
            l,
            cand,
            done: vec![false; n],
            left: n,
            single,
            dirty: (0..regions as u32).collect(),
            is_dirty: vec![true; regions],
            trail: Vec::new(),
            probing: false,
        }
    }

    fn clear_queues(&mut self) {
        self.single.clear();
        for r in self.dirty.drain(..) {
            self.is_dirty[r as usize] = false;
        }
    }

    /// Take `bits` away from cell `i`; false if nothing is left.
    fn strike(&mut self, i: usize, bits: u16) -> bool {
        let old = self.cand[i];
        crate::work::tick(1);
        if old & bits == 0 {
            return true;
        }
        if self.probing {
            self.trail.push((i as u32, old, self.done[i]));
        }
        let new = old & !bits;
        self.cand[i] = new;
        if new == 0 {
            return false;
        }
        if new.count_ones() == 1 && !self.done[i] {
            self.single.push(i as u32);
        }
        let r = self.l.reg[i] as usize;
        if !self.is_dirty[r] {
            self.is_dirty[r] = true;
            self.dirty.push(r as u32);
        }
        true
    }

    fn place(&mut self, i: usize, bit: u16) -> bool {
        if self.done[i] {
            return self.cand[i] == bit;
        }
        if self.cand[i] & bit == 0 || !self.strike(i, !bit) {
            return false;
        }
        if self.probing {
            self.trail.push((i as u32, self.cand[i], false));
        }
        self.done[i] = true;
        self.left -= 1;
        let l = self.l;
        let r = l.reg[i] as usize;
        for &j in l.members(r) {
            if j as usize != i && !self.strike(j as usize, bit) {
                return false;
            }
        }
        for j in around(l.w, l.h, i) {
            if !self.strike(j, bit) {
                return false;
            }
        }
        true
    }

    /// Every value of region `r` needs a place.
    fn region(&mut self, r: usize) -> bool {
        let l = self.l;
        let members = l.members(r);
        for v in 0..members.len() {
            let bit = 1u16 << v;
            let mut at = [0usize; 9];
            let mut m = 0;
            for &c in members {
                if self.cand[c as usize] & bit != 0 {
                    at[m] = c as usize;
                    m += 1;
                }
            }
            if m == 0 {
                return false;
            }
            if m == 1 {
                if !self.done[at[0]] && !self.place(at[0], bit) {
                    return false;
                }
                continue;
            }
            // A cell that sees every place left for v cannot hold v.
            let w = l.w;
            for j in around(w, l.h, at[0]) {
                let sees =
                    at[1..m].iter().all(|&c| c != j && (c % w).abs_diff(j % w) <= 1 && (c / w).abs_diff(j / w) <= 1);
                if sees && !self.strike(j, bit) {
                    return false;
                }
            }
        }
        true
    }

    /// Deduce until nothing moves; false on a contradiction.
    fn run(&mut self) -> bool {
        loop {
            if let Some(i) = self.single.pop() {
                let i = i as usize;
                if !self.done[i] && !self.place(i, self.cand[i]) {
                    return false;
                }
            } else if let Some(r) = self.dirty.pop() {
                self.is_dirty[r as usize] = false;
                if !self.region(r as usize) {
                    return false;
                }
            } else {
                return true;
            }
        }
    }

    /// Try each candidate of each open cell and strike those that fail at
    /// once. Returns false when that gets nowhere.
    fn look_ahead(&mut self) -> bool {
        let mut progress = false;
        for i in 0..self.cand.len() {
            if self.done[i] {
                continue;
            }
            let mut bits = self.cand[i];
            while bits != 0 {
                let bit = bits & bits.wrapping_neg();
                bits &= !bit;
                if self.done[i] || self.cand[i] & bit == 0 {
                    continue;
                }
                let left = self.left;
                self.probing = true;
                let ok = self.place(i, bit) && self.run();
                self.probing = false;
                self.clear_queues();
                while let Some((c, cand, done)) = self.trail.pop() {
                    self.cand[c as usize] = cand;
                    self.done[c as usize] = done;
                }
                self.left = left;
                if !ok {
                    progress = true;
                    if !self.strike(i, bit) || !self.run() {
                        return false;
                    }
                }
            }
        }
        progress
    }

    /// Whether the givens lead to the whole solution.
    fn solves(l: &Layout, sol: &[u8], given: &[bool]) -> bool {
        let mut s = Solver::new(l);
        for i in 0..sol.len() {
            if given[i] && !s.place(i, 1 << (sol[i] - 1)) {
                return false;
            }
        }
        if !s.run() {
            return false;
        }
        while s.left > 0 {
            if !s.look_ahead() {
                return false;
            }
        }
        true
    }
}

/// Which cells to give so that the rest follows.
fn givens(l: &Layout, sol: &[u8], rng: &mut Rng) -> Vec<bool> {
    let n = sol.len();
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    if n <= PRUNE_LIMIT {
        let mut given = vec![true; n];
        for &i in &order {
            given[i as usize] = false;
            if !Solver::solves(l, sol, &given) {
                given[i as usize] = true;
            }
        }
        return given;
    }
    let mut given = vec![false; n];
    let mut s = Solver::new(l);
    let share = n * SHARE_PERCENT / 100;
    for (turn, &i) in order.iter().enumerate() {
        let i = i as usize;
        if turn < share || !s.done[i] {
            given[i] = true;
            // The solution is consistent, so this cannot fail.
            let ok = s.place(i, 1 << (sol[i] - 1));
            debug_assert!(ok);
            if turn + 1 >= share {
                let ok = s.run();
                debug_assert!(ok);
            }
        }
    }
    s.run();
    debug_assert_eq!(s.left, 0);
    given
}

// ---------------------------------------------------------------- playing

struct SuguruGame {
    k: usize,
    layout: Layout,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// Current number of each cell, 0 for empty.
    val: Vec<u8>,
    /// How often each number stands in each region.
    count: Vec<[u8; 10]>,
    empty: usize,
    /// Pairs of touching cells holding the same number.
    touching: usize,
    /// Numbers standing in a region beyond their first time.
    repeats: usize,
    /// Selected number minus one, or `k` for the eraser.
    tool: usize,
    /// The cell typed digits go to.
    sel: Option<u32>,
}

enum Mv {
    /// Cell, number, and the selection to show afterwards.
    Set(u32, u8, Option<u32>),
    All(Vec<u8>),
}

impl SuguruGame {
    fn recount(&mut self) {
        let (w, h) = (self.layout.w, self.layout.h);
        self.empty = 0;
        self.repeats = 0;
        let mut twice = 0;
        self.count.iter_mut().for_each(|c| *c = [0; 10]);
        for i in 0..self.val.len() {
            let v = self.val[i];
            if v == 0 {
                self.empty += 1;
                continue;
            }
            let c = &mut self.count[self.layout.reg[i] as usize][v as usize];
            self.repeats += (*c > 0) as usize;
            *c += 1;
            twice += around(w, h, i).filter(|&j| self.val[j] == v).count();
        }
        self.touching = twice / 2;
    }

    fn clashes(&self, i: usize) -> bool {
        let v = self.val[i];
        v != 0
            && (self.count[self.layout.reg[i] as usize][v as usize] > 1
                || around(self.layout.w, self.layout.h, i).any(|j| self.val[j] == v))
    }

    fn selected_tool(&self) -> u8 {
        if self.tool < self.k { self.tool as u8 + 1 } else { 0 }
    }

    /// Write `v` into cell `i` if that is possible, else just select it.
    fn write(&mut self, i: usize, v: u8) -> Act<Mv> {
        let fits = v as usize <= self.layout.size(self.layout.reg[i] as usize);
        if !self.given[i] && fits && self.val[i] != v {
            return Act::Move(Mv::Set(i as u32, v, Some(i as u32)));
        }
        let sel = (!self.given[i]).then_some(i as u32);
        if sel == self.sel {
            return Act::None;
        }
        self.sel = sel;
        Act::Redraw
    }
}

impl Rules for SuguruGame {
    type Move = Mv;

    /// The equal digits of its region; those beside it touch.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.layout.w, self.layout.h);
        let i = y * w + x;
        if x >= w || y >= h || !self.clashes(i) {
            return Vec::new();
        }
        let reg = self.layout.reg[i] as usize;
        let cells = &self.layout.cells[self.layout.off[reg] as usize..self.layout.off[reg + 1] as usize];
        let cells = cells.iter().map(|&j| j as usize).filter(|&j| self.val[j] == self.val[i]);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.layout.w as f32, self.layout.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let i = self.sel? as usize;
        let (x, y) = ((i % self.layout.w) as f32, (i / self.layout.w) as f32);
        Some([x, y, x + 1.0, y + 1.0])
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        let (w, h) = (self.layout.w, self.layout.h);
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x, y, w, h) else { return Act::None };
                match button {
                    Button::Left if self.given[i] => {
                        let tool = self.val[i] as usize - 1;
                        if tool == self.tool && self.sel.is_none() {
                            return Act::None;
                        }
                        self.tool = tool;
                        self.sel = None;
                        Act::Redraw
                    }
                    Button::Left => self.write(i, self.selected_tool()),
                    Button::Right => self.write(i, 0),
                    Button::Middle => Act::None,
                }
            }
            Input::Drag { x, y, button: Button::Right } => match cell_at(x, y, w, h) {
                Some(i) => self.write(i, 0),
                None => Act::None,
            },
            Input::Key(code) => {
                let digit = match char::from_u32(code).and_then(|ch| ch.to_digit(10)) {
                    Some(d) if d as usize <= self.k => Some(d as u8),
                    Some(_) => return Act::None,
                    None if code == key::BACKSPACE => Some(0),
                    None => None,
                };
                if let Some(d) = digit {
                    let tool = if d == 0 { self.k } else { d as usize - 1 };
                    // Backspace clears without changing the tool.
                    let changed = code != key::BACKSPACE && tool != self.tool;
                    if changed {
                        self.tool = tool;
                    }
                    let act = match self.sel {
                        Some(i) => self.write(i as usize, d),
                        None => Act::None,
                    };
                    return match act {
                        Act::None if changed => Act::Redraw,
                        act => act,
                    };
                }
                let Some(i) = self.sel.map(|i| i as usize) else { return Act::None };
                let (x, y) = (i % w, i / w);
                let next = match code {
                    key::LEFT if x > 0 => i - 1,
                    key::RIGHT if x + 1 < w => i + 1,
                    key::UP if y > 0 => i - w,
                    key::DOWN if y + 1 < h => i + w,
                    _ => return Act::None,
                };
                self.sel = Some(next as u32);
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let Mv::Set(i, v, _) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.layout.w + 1, i % self.layout.w + 1);
        Some(match v {
            0 => format!("{} cleared", at(i as usize)),
            _ => format!("{} = {v}", at(i as usize)),
        })
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        // Inverses carry no selection, so undoing leaves none behind.
        match mv {
            Mv::Set(i, v, sel) => {
                let cell = i as usize;
                let old = self.val[cell];
                let (w, h) = (self.layout.w, self.layout.h);
                let count = &mut self.count[self.layout.reg[cell] as usize];
                if old != 0 {
                    count[old as usize] -= 1;
                    self.repeats -= (count[old as usize] > 0) as usize;
                    self.touching -= around(w, h, cell).filter(|&j| self.val[j] == old).count();
                } else {
                    self.empty -= 1;
                }
                if v != 0 {
                    self.repeats += (count[v as usize] > 0) as usize;
                    count[v as usize] += 1;
                    self.touching += around(w, h, cell).filter(|&j| self.val[j] == v).count();
                } else {
                    self.empty += 1;
                }
                self.val[cell] = v;
                self.sel = sel;
                Mv::Set(i, old, None)
            }
            Mv::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                self.sel = None;
                Mv::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.touching == 0 && self.repeats == 0
    }

    fn solve_move(&self) -> Mv {
        Mv::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<Mv>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| Mv::Set(i as u32, v, None))
    }

    fn status(&self) -> String {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let mut out = format!("{} cell{} empty", self.empty, s(self.empty));
        if self.touching > 0 {
            out.push_str(&format!(", {} touching pair{}", self.touching, s(self.touching)));
        }
        if self.repeats > 0 {
            out.push_str(&format!(", {} repeat{} in a region", self.repeats, s(self.repeats)));
        }
        out.push('.');
        out
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (1..=self.k).map(|d| Tool { label: d.to_string(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.k);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.layout.w, self.layout.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let fill = |i: usize| {
            if s == 1 && self.clashes(i) {
                t.err_bg
            } else if self.given[i] {
                t.given
            } else if s > 1 && self.val[i] != 0 {
                t.accent_bg
            } else {
                t.cell
            }
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = fill(y * w + x);
                let start = x;
                x += s;
                while x < x1 && fill(y * w + x) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s == 1 && v.scale >= 5.0 {
            c.grid(v, t, w, h, 0, 0);
        }
        if s == 1 && v.scale >= 3.0 {
            // Region borders, merged into runs.
            let reg = &self.layout.reg;
            let width = 0.08;
            let e = width / 2.0;
            for y in y0.max(1)..y1 {
                let split = |x: usize| reg[(y - 1) * w + x] != reg[y * w + x];
                let mut x = x0;
                while x < x1 {
                    let start = x;
                    while x < x1 && split(x) {
                        x += 1;
                    }
                    if x > start {
                        c.line(start as f32 - e, y as f32, x as f32 + e, y as f32, width, t.grid_bold);
                    } else {
                        x += 1;
                    }
                }
            }
            for x in x0.max(1)..x1 {
                let split = |y: usize| reg[y * w + x - 1] != reg[y * w + x];
                let mut y = y0;
                while y < y1 {
                    let start = y;
                    while y < y1 && split(y) {
                        y += 1;
                    }
                    if y > start {
                        c.line(x as f32, start as f32 - e, x as f32, y as f32 + e, width, t.grid_bold);
                    } else {
                        y += 1;
                    }
                }
            }
        }
        if s == 1 && v.scale >= 9.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    if self.val[i] == 0 {
                        continue;
                    }
                    let colour = if self.clashes(i) {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.num(x as f32 + 0.5, y as f32 + 0.5, 0.62, colour, self.val[i] as u64);
                }
            }
        }
        if let Some(i) = self.sel {
            let (x, y) = ((i as usize % w) as f32, (i as usize / w) as f32);
            let (a, b) = (0.1, 0.9);
            for (x1, y1, x2, y2) in [(a, a, b, a), (b, a, b, b), (b, b, a, b), (a, b, a, a)] {
                c.line(x + x1, y + y1, x + x2, y + y2, 0.06, t.accent);
            }
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    struct Parsed {
        w: usize,
        h: usize,
        reg: Vec<u32>,
        sol: Vec<u8>,
        given: Vec<bool>,
    }

    fn parse(desc: &[u8]) -> Parsed {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE).unwrap();
        let h = r.range(3, MAX_SIDE).unwrap();
        r.range(5, 9).unwrap();
        let n = w * h;
        let regions = r.range(1, n).unwrap();
        let mut reg = Vec::new();
        while reg.len() < n {
            let id = r.range(0, regions - 1).unwrap() as u32;
            let run = r.range(1, n - reg.len()).unwrap();
            reg.resize(reg.len() + run, id);
        }
        let sol = r.take(n).unwrap().to_vec();
        let bits = r.take(n.div_ceil(8)).unwrap();
        let given = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        Parsed { w, h, reg, sol, given }
    }

    fn touches(w: usize, a: usize, b: usize) -> bool {
        a != b && (a % w).abs_diff(b % w) <= 1 && (a / w).abs_diff(b / w) <= 1
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (w, h, k) in [(3, 3, 5), (6, 6, 5), (10, 10, 6), (31, 25, 5), (20, 21, 9), (61, 41, 5)] {
            let params = format!("w={w},h={h},k={k}");
            for seed in ["a", "b", "c"] {
                let p = parse(&generate("suguru", &params, seed).unwrap());
                for i in 0..w * h {
                    let mates: Vec<usize> = (0..w * h).filter(|&j| p.reg[j] == p.reg[i]).collect();
                    assert!(mates.len() <= k, "{params}");
                    assert!((1..=mates.len()).all(|v| mates.iter().filter(|&&j| p.sol[j] as usize == v).count() == 1));
                    // Connected: a flood from i reaches all of the region.
                    let mut seen = vec![i];
                    let mut head = 0;
                    while head < seen.len() {
                        for j in beside(w, h, seen[head]) {
                            if p.reg[j] == p.reg[i] && !seen.contains(&j) {
                                seen.push(j);
                            }
                        }
                        head += 1;
                    }
                    assert_eq!(seen.len(), mates.len(), "{params}: region in pieces");
                    assert!((0..w * h).all(|j| !touches(w, i, j) || p.sol[i] != p.sol[j]), "{params}: touching");
                }
                assert!(p.given.iter().any(|g| !g));
            }
        }
    }

    /// Count fillings by plain backtracking over the cell with fewest options.
    fn count(p: &Parsed, v: &mut [u8], cap: usize) -> usize {
        let n = v.len();
        let mut best: Option<(usize, Vec<u8>)> = None;
        for i in 0..n {
            if v[i] != 0 {
                continue;
            }
            let size = p.reg.iter().filter(|&&r| r == p.reg[i]).count() as u8;
            let fits: Vec<u8> = (1..=size)
                .filter(|&d| (0..n).all(|j| v[j] != d || (p.reg[j] != p.reg[i] && !touches(p.w, i, j))))
                .collect();
            if best.as_ref().is_none_or(|(_, b)| fits.len() < b.len()) {
                best = Some((i, fits));
            }
        }
        let Some((i, fits)) = best else { return 1 };
        let mut total = 0;
        for d in fits {
            v[i] = d;
            total += count(p, v, cap - total);
            v[i] = 0;
            if total >= cap {
                break;
            }
        }
        total
    }

    #[test]
    fn small_boards_have_one_solution() {
        for (w, h, k) in [(3, 3, 5), (5, 5, 5), (6, 6, 5), (7, 6, 7)] {
            for seed in ["a", "b", "c", "d", "e"] {
                let p = parse(&generate("suguru", &format!("w={w},h={h},k={k}"), seed).unwrap());
                let mut v: Vec<u8> = (0..w * h).map(|i| if p.given[i] { p.sol[i] } else { 0 }).collect();
                assert_eq!(count(&p, &mut v, 2), 1, "{w}x{h} k={k} seed {seed}");
                assert_eq!(p.h, h);
            }
        }
    }

    #[test]
    fn the_solver_proves_boards_above_the_pruning_limit() {
        let p = parse(&generate("suguru", "w=80,h=50,k=5", "big").unwrap());
        let layout = Layout::from_ids(p.w, p.h, p.reg.clone(), *p.reg.iter().max().unwrap() as usize + 1).unwrap();
        assert!(Solver::solves(&layout, &p.sol, &p.given));
        let share = p.given.iter().filter(|&&g| g).count() * 100 / p.given.len();
        assert!(share < 60, "{share}% given");
    }

    fn click(game: &mut dyn Game, w: usize, i: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn typing_the_solution_wins() {
        let desc = generate("suguru", "w=8,h=8,k=5", "type").unwrap();
        let p = parse(&desc);
        let mut game = load("suguru", &desc).unwrap();
        let open: Vec<usize> = (0..p.sol.len()).filter(|&i| !p.given[i]).collect();
        for &i in &open {
            assert!(!game.solved());
            // Select with the eraser, then type.
            game.set_tool(5);
            click(&mut *game, p.w, i, Button::Left);
            game.input(&Input::Key(b'0' as u32 + p.sol[i] as u32));
        }
        assert!(game.solved());
        assert_eq!(game.status(), "0 cells empty.");
        click(&mut *game, p.w, open[0], Button::Right);
        assert!(!game.solved());
        assert_eq!(game.status(), "1 cell empty.");
        game.set_tool(p.sol[open[0]] as usize - 1);
        click(&mut *game, p.w, open[0], Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn counters_follow_the_moves() {
        let desc = generate("suguru", "w=6,h=6,k=5", "count").unwrap();
        let p = parse(&desc);
        let mut game = load("suguru", &desc).unwrap();
        // Writing a touching given's number is a clash and is counted.
        let size = |i: usize| p.reg.iter().filter(|&&r| r == p.reg[i]).count();
        let (i, j) = (0..36)
            .flat_map(|i| (0..36).map(move |j| (i, j)))
            .find(|&(i, j)| {
                !p.given[i] && p.given[j] && touches(6, i, j) && p.reg[i] != p.reg[j] && p.sol[j] as usize <= size(i)
            })
            .unwrap();
        game.set_tool(p.sol[j] as usize - 1);
        click(&mut *game, 6, i, Button::Left);
        assert!(game.status().contains("touching pair"), "{}", game.status());
        game.undo();
        assert!(!game.status().contains("touching"));
    }

    #[test]
    fn largest_preset_generates() {
        let ((), done) = crate::work::counted(|| {
            let desc = generate("suguru", "w=1000,h=700,k=5", "big").unwrap();
            load("suguru", &desc).unwrap();
        });
        crate::work::within(done, 130, 1000 * 700);
    }
}
