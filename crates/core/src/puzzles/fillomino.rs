//! Fillomino: write a number in every cell so that each connected group of
//! equal numbers has exactly as many cells as its number.
//!
//! Generation:
//! 1. Cut the grid into random polyominoes of 1 to 9 cells (each grown from
//!    a free cell to a random target size, leftovers keep whatever size
//!    they reached).
//! 2. Repair: while two touching regions have the same size they would
//!    fuse into one group of the wrong size. A work list merges them, moves
//!    a cell from one to a neighbour, or splits a cell off, until no two
//!    touching regions agree. Then every region is a group, and its size is
//!    its number.
//! 3. Up to [`PRUNE_LIMIT`] cells, numbers are taken away in random order
//!    while a solver still finishes the board. The solver uses what a
//!    player would (a finished group closes its neighbours, a short group
//!    with one way out grows there, a cell no group can reach loses that
//!    number, merging may not overshoot) and, up to [`SEARCH_LIMIT`] cells,
//!    a bounded search. So those boards have exactly one solution. Above
//!    the limit about half the numbers are shown and any valid filling wins.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool,
    View, Writer,
};
use std::cell::Cell;

pub struct Fillomino;

const MAX_SIDE: usize = 2000;
/// Up to this many cells the numbers are pruned with the solver.
const PRUNE_LIMIT: usize = 400;
/// Up to this many cells the solver may also search.
const SEARCH_LIMIT: usize = 150;
const SEARCH_NODES: usize = 3000;
const MAX_NUM: usize = 9;
const NONE: u32 = u32::MAX;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7), ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7)];

impl Puzzle for Fillomino {
    fn id(&self) -> &'static str {
        "fillomino"
    }
    fn name(&self) -> &'static str {
        "Fillomino"
    }
    fn blurb(&self) -> &'static str {
        "Fill every cell with a number so that each connected group of equal numbers has exactly that many cells."
    }
    fn help(&self) -> &'static str {
        "Pick a number from the toolbar (or press 1-9; 0 is the eraser), then click or drag across cells to write it. \
         Click a cell holding that number again, or right-click it, to clear it. Shaded numbers are given. Heavy \
         lines separate different numbers; a group that has grown too big turns red. Up to 400 cells there is \
         exactly one solution; on larger boards about half the numbers are given and any valid filling wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5"),
            ("7x7", "w=7,h=7"),
            ("9x9", "w=9,h=9"),
            ("13x13", "w=13,h=13"),
            ("20x15", "w=20,h=15"),
            ("100x70", "w=100,h=70"),
            ("700x500", "w=700,h=500"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let n = w * h;
        for _ in 0..40 {
            let Some(sol) = make_solution(w, h, rng) else { continue };
            let shown =
                if n <= PRUNE_LIMIT { prune(w, h, &sol, rng) } else { (0..n).map(|_| rng.below(2) == 0).collect() };
            if shown.iter().all(|&s| s) {
                continue;
            }
            let mut out = Writer::new();
            out.var(w as u64);
            out.var(h as u64);
            let mut nib = vec![0u8; n.div_ceil(2)];
            for (i, &v) in sol.iter().enumerate() {
                nib[i / 2] |= v << (4 * (i % 2));
            }
            out.bytes(&nib);
            let mut bits = vec![0u8; n.div_ceil(8)];
            for (i, &s) in shown.iter().enumerate() {
                if s {
                    bits[i / 8] |= 1 << (i % 8);
                }
            }
            out.bytes(&bits);
            return Ok(out.0);
        }
        Err("could not build a Fillomino board".into())
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let n = w * h;
        let nib = r.take(n.div_ceil(2))?;
        let bits = r.take(n.div_ceil(8))?;
        let sol: Vec<u8> = (0..n).map(|i| (nib[i / 2] >> (4 * (i % 2))) & 15).collect();
        if sol.iter().any(|&v| v == 0 || v as usize > MAX_NUM) || !groups_ok(w, h, &sol) {
            return Err("puzzle description is corrupt".into());
        }
        let given: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        let val: Vec<u8> = sol.iter().zip(&given).map(|(&v, &g)| if g { v } else { 0 }).collect();
        let empty = val.iter().filter(|&&v| v == 0).count();
        Ok(Session::boxed(Game_ { w, h, sol, given, val, empty, ok: Cell::new(0), tool: 0, stroke: 0 }))
    }
}

fn nbrs(w: usize, h: usize, i: usize) -> ([usize; 4], usize) {
    let (x, y) = (i % w, i / w);
    let mut out = [0usize; 4];
    let mut m = 0;
    if x > 0 {
        out[m] = i - 1;
        m += 1;
    }
    if x + 1 < w {
        out[m] = i + 1;
        m += 1;
    }
    if y > 0 {
        out[m] = i - w;
        m += 1;
    }
    if y + 1 < h {
        out[m] = i + w;
        m += 1;
    }
    (out, m)
}

/// Whether every connected group of equal numbers has its number's size.
/// Explicit stack, linear.
fn groups_ok(w: usize, h: usize, v: &[u8]) -> bool {
    let mut seen = vec![false; v.len()];
    let mut stack: Vec<usize> = Vec::new();
    for s in 0..v.len() {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        stack.push(s);
        let mut count = 0usize;
        while let Some(i) = stack.pop() {
            count += 1;
            let (nb, m) = nbrs(w, h, i);
            for &j in &nb[..m] {
                if !seen[j] && v[j] == v[s] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if count != v[s] as usize {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------- generation

struct Part {
    w: usize,
    h: usize,
    reg: Vec<u32>,
    members: Vec<Vec<u32>>,
}

const WEIGHTS: [usize; MAX_NUM] = [2, 4, 6, 7, 7, 6, 5, 4, 3];

fn grow(w: usize, h: usize, rng: &mut Rng) -> Part {
    let n = w * h;
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    let mut reg = vec![NONE; n];
    let mut members: Vec<Vec<u32>> = Vec::new();
    let total: usize = WEIGHTS.iter().sum();
    let mut cand: Vec<u32> = Vec::new();
    for &s in &order {
        if reg[s as usize] != NONE {
            continue;
        }
        let mut t = rng.below(total);
        let mut target = 1;
        for (k, &wt) in WEIGHTS.iter().enumerate() {
            if t < wt {
                target = k + 1;
                break;
            }
            t -= wt;
        }
        let id = members.len() as u32;
        let mut m = vec![s];
        reg[s as usize] = id;
        while m.len() < target {
            cand.clear();
            for &c in &m {
                let (nb, k) = nbrs(w, h, c as usize);
                for &j in &nb[..k] {
                    if reg[j] == NONE {
                        cand.push(j as u32);
                    }
                }
            }
            if cand.is_empty() {
                break;
            }
            let j = cand[rng.below(cand.len())];
            reg[j as usize] = id;
            m.push(j);
        }
        members.push(m);
    }
    Part { w, h, reg, members }
}

impl Part {
    /// Whether region `x` stays in one piece without cell `c`.
    fn connected_without(&self, x: u32, c: u32) -> bool {
        let m = &self.members[x as usize];
        if m.len() <= 2 {
            return true;
        }
        let start = if m[0] == c { m[1] } else { m[0] };
        let mut seen = [0u32; MAX_NUM];
        let mut cnt = 1;
        seen[0] = start;
        let mut head = 0;
        while head < cnt {
            let (nb, k) = nbrs(self.w, self.h, seen[head] as usize);
            head += 1;
            for &j in &nb[..k] {
                let j = j as u32;
                if j != c && self.reg[j as usize] == x && !seen[..cnt].contains(&j) {
                    seen[cnt] = j;
                    cnt += 1;
                }
            }
        }
        cnt == m.len() - 1
    }

    fn move_cell(&mut self, c: u32, from: u32, to: u32) {
        let m = &mut self.members[from as usize];
        let p = m.iter().position(|&x| x == c).unwrap();
        m.swap_remove(p);
        self.members[to as usize].push(c);
        self.reg[c as usize] = to;
    }

    /// Regions touching `r` that have the same size.
    fn clashes(&self, r: u32, out: &mut Vec<u32>) {
        out.clear();
        let size = self.members[r as usize].len();
        for &c in &self.members[r as usize] {
            let (nb, k) = nbrs(self.w, self.h, c as usize);
            for &j in &nb[..k] {
                let q = self.reg[j];
                if q != r && self.members[q as usize].len() == size && !out.contains(&q) {
                    out.push(q);
                }
            }
        }
    }

    /// Neighbouring regions (other than `x`) that could take a cell of `x`.
    fn takers(&self, x: u32, c: u32, out: &mut Vec<u32>) {
        out.clear();
        let (nb, k) = nbrs(self.w, self.h, c as usize);
        for &j in &nb[..k] {
            let q = self.reg[j];
            if q != x && self.members[q as usize].len() < MAX_NUM && !out.contains(&q) {
                out.push(q);
            }
        }
    }
}

/// Resolve clashes with a work list. False if the step budget ran out.
fn repair(p: &mut Part, rng: &mut Rng) -> bool {
    let mut work: Vec<u32> = (0..p.members.len() as u32).collect();
    rng.shuffle(&mut work);
    let mut budget = 60 * p.reg.len() + 10_000;
    let mut cl: Vec<u32> = Vec::new();
    let mut tk: Vec<u32> = Vec::new();
    while let Some(a) = work.pop() {
        if p.members[a as usize].is_empty() {
            continue;
        }
        p.clashes(a, &mut cl);
        if cl.is_empty() {
            continue;
        }
        if budget == 0 {
            return false;
        }
        budget -= 1;
        let b = cl[rng.below(cl.len())];
        let s = p.members[a as usize].len();
        if 2 * s <= MAX_NUM && rng.below(2) == 0 {
            merge(p, a, b);
            work.push(a);
            continue;
        }
        // Move a cell out of one of the two, into the other if possible.
        let (x, y) = if rng.below(2) == 0 { (a, b) } else { (b, a) };
        let mut done = false;
        'tries: for pass in 0..2 {
            for (x, y) in [(x, y), (y, x)] {
                let m = p.members[x as usize].clone();
                let start = rng.below(m.len());
                for k in 0..m.len() {
                    let c = m[(start + k) % m.len()];
                    if m.len() > 1 && !p.connected_without(x, c) {
                        continue;
                    }
                    p.takers(x, c, &mut tk);
                    let to = if pass == 0 {
                        if tk.contains(&y) { y } else { continue }
                    } else if tk.is_empty() {
                        continue;
                    } else {
                        tk[rng.below(tk.len())]
                    };
                    p.move_cell(c, x, to);
                    work.push(x);
                    work.push(to);
                    work.push(a);
                    done = true;
                    break 'tries;
                }
            }
        }
        if done {
            continue;
        }
        if 2 * s <= MAX_NUM {
            merge(p, a, b);
            work.push(a);
            continue;
        }
        // Split a cell off as its own region.
        let x = a;
        let m = p.members[x as usize].clone();
        for &c in &m {
            if p.connected_without(x, c) {
                let id = p.members.len() as u32;
                p.members.push(vec![c]);
                let mm = &mut p.members[x as usize];
                let q = mm.iter().position(|&z| z == c).unwrap();
                mm.swap_remove(q);
                p.reg[c as usize] = id;
                work.push(x);
                work.push(id);
                work.push(a);
                break;
            }
        }
    }
    true
}

fn merge(p: &mut Part, a: u32, b: u32) {
    let moved = std::mem::take(&mut p.members[b as usize]);
    for &c in &moved {
        p.reg[c as usize] = a;
    }
    p.members[a as usize].extend(moved);
}

fn make_solution(w: usize, h: usize, rng: &mut Rng) -> Option<Vec<u8>> {
    let mut part = grow(w, h, rng);
    if !repair(&mut part, rng) {
        return None;
    }
    let sol: Vec<u8> = part.reg.iter().map(|&r| part.members[r as usize].len() as u8).collect();
    groups_ok(w, h, &sol).then_some(sol)
}

// -------------------------------------------------------------------- solver

#[derive(Clone)]
struct St {
    val: Vec<u8>,
    cand: Vec<u16>,
}

const ALL: u16 = 0x3FE;

struct Work {
    gid: Vec<u32>,
    gsize: Vec<u32>,
    lib: Vec<[u32; 2]>,
    stamp: Vec<u32>,
    tick: u32,
    stack: Vec<u32>,
    sets: Vec<u32>,
}

impl Work {
    fn new(n: usize) -> Work {
        Work {
            gid: vec![NONE; n],
            gsize: Vec::new(),
            lib: Vec::new(),
            stamp: vec![0; n],
            tick: 0,
            stack: Vec::new(),
            sets: Vec::new(),
        }
    }
}

/// Can a group of `v` cells (counting known neighbours) still include `i`?
fn reach_ok(w: usize, h: usize, st: &St, wk: &mut Work, i: usize, v: u8) -> bool {
    wk.tick += 1;
    let tick = wk.tick;
    let bit = 1u16 << v;
    wk.stamp[i] = tick;
    wk.stack.clear();
    wk.stack.push(i as u32);
    let mut total = 1u32;
    while let Some(x) = wk.stack.pop() {
        let (nb, k) = nbrs(w, h, x as usize);
        for &j in &nb[..k] {
            let open = st.val[j] == v || (st.val[j] == 0 && st.cand[j] & bit != 0);
            if open && wk.stamp[j] != tick {
                wk.stamp[j] = tick;
                total += 1;
                wk.stack.push(j as u32);
            }
        }
        if total >= v as u32 {
            return true;
        }
    }
    total >= v as u32
}

/// Deduce as far as possible. False on a contradiction.
fn propagate(w: usize, h: usize, st: &mut St, wk: &mut Work) -> bool {
    let n = st.val.len();
    loop {
        let mut changed = false;
        // Label the groups of known equal numbers.
        wk.gid.iter_mut().for_each(|g| *g = NONE);
        wk.gsize.clear();
        for s in 0..n {
            if st.val[s] == 0 || wk.gid[s] != NONE {
                continue;
            }
            let g = wk.gsize.len() as u32;
            let v = st.val[s];
            wk.gid[s] = g;
            wk.stack.clear();
            wk.stack.push(s as u32);
            let mut count = 0u32;
            while let Some(i) = wk.stack.pop() {
                count += 1;
                let (nb, k) = nbrs(w, h, i as usize);
                for &j in &nb[..k] {
                    if st.val[j] == v && wk.gid[j] == NONE {
                        wk.gid[j] = g;
                        wk.stack.push(j as u32);
                    }
                }
            }
            if count > v as u32 {
                return false;
            }
            wk.gsize.push(count);
        }
        // Groups: finished ones close their neighbours; short ones need room.
        wk.lib.clear();
        wk.lib.resize(wk.gsize.len(), [NONE; 2]);
        for i in 0..n {
            let v = st.val[i];
            if v == 0 {
                continue;
            }
            let g = wk.gid[i] as usize;
            let full = wk.gsize[g] == v as u32;
            let (nb, k) = nbrs(w, h, i);
            for &j in &nb[..k] {
                if st.val[j] != 0 {
                    continue;
                }
                let bit = 1u16 << v;
                if full {
                    if st.cand[j] & bit != 0 {
                        st.cand[j] &= !bit;
                        changed = true;
                        if st.cand[j] == 0 {
                            return false;
                        }
                    }
                } else if st.cand[j] & bit != 0 {
                    let l = &mut wk.lib[g];
                    if l[0] == NONE {
                        l[0] = j as u32;
                    } else if l[0] != j as u32 && l[1] == NONE {
                        l[1] = j as u32;
                    }
                }
            }
        }
        // Dead ends and forced growth, per group, need the number: one more sweep.
        let mut checked = vec![false; wk.gsize.len()];
        for i in 0..n {
            let v = st.val[i];
            if v == 0 {
                continue;
            }
            let g = wk.gid[i] as usize;
            if checked[g] {
                continue;
            }
            checked[g] = true;
            if wk.gsize[g] == v as u32 {
                continue;
            }
            let l = wk.lib[g];
            if l[0] == NONE {
                return false;
            }
            if l[1] == NONE {
                let c = l[0] as usize;
                let bit = 1u16 << v;
                if st.cand[c] != bit {
                    st.cand[c] &= bit;
                    changed = true;
                }
            }
        }
        // Cells: merging may not overshoot, and the number must be reachable.
        wk.sets.clear();
        for i in 0..n {
            if st.val[i] != 0 {
                continue;
            }
            let (nb, k) = nbrs(w, h, i);
            for v in 1..=MAX_NUM as u8 {
                let bit = 1u16 << v;
                if st.cand[i] & bit == 0 {
                    continue;
                }
                let mut total = 1u32;
                let mut gs = [NONE; 4];
                let mut ng = 0;
                for &j in &nb[..k] {
                    if st.val[j] == v {
                        let g = wk.gid[j];
                        if !gs[..ng].contains(&g) {
                            gs[ng] = g;
                            ng += 1;
                            total += wk.gsize[g as usize];
                        }
                    }
                }
                if total > v as u32 || !reach_ok(w, h, st, wk, i, v) {
                    st.cand[i] &= !bit;
                    changed = true;
                }
            }
            if st.cand[i] == 0 {
                return false;
            }
            if st.cand[i].count_ones() == 1 {
                wk.sets.push(i as u32);
            }
        }
        for &i in &wk.sets {
            st.val[i as usize] = st.cand[i as usize].trailing_zeros() as u8;
            changed = true;
        }
        if !changed {
            return true;
        }
    }
}

/// Whether the clues (`given` numbers, 0 for none) determine the board:
/// by deduction alone, or with a bounded search when `search` is set.
fn unique(w: usize, h: usize, given: &[u8], search: bool, wk: &mut Work) -> bool {
    let start = St { val: given.to_vec(), cand: given.iter().map(|&v| if v == 0 { ALL } else { 1 << v }).collect() };
    if !search {
        let mut st = start;
        return propagate(w, h, &mut st, wk) && st.val.iter().all(|&v| v != 0);
    }
    let mut stack = vec![start];
    let (mut solutions, mut nodes) = (0, 0);
    while let Some(mut st) = stack.pop() {
        nodes += 1;
        if nodes > SEARCH_NODES {
            return false;
        }
        if !propagate(w, h, &mut st, wk) {
            continue;
        }
        let mut best = usize::MAX;
        let mut bc = 10;
        for i in 0..st.val.len() {
            if st.val[i] == 0 {
                let c = st.cand[i].count_ones();
                if c < bc {
                    bc = c;
                    best = i;
                }
            }
        }
        if best == usize::MAX {
            solutions += 1;
            if solutions > 1 {
                return false;
            }
            continue;
        }
        for v in 1..=MAX_NUM as u8 {
            if st.cand[best] & (1 << v) != 0 {
                let mut child = st.clone();
                child.val[best] = v;
                child.cand[best] = 1 << v;
                stack.push(child);
            }
        }
    }
    solutions == 1
}

/// Which numbers to show so that the board still has one solution.
fn prune(w: usize, h: usize, sol: &[u8], rng: &mut Rng) -> Vec<bool> {
    let n = sol.len();
    let mut given = sol.to_vec();
    let mut wk = Work::new(n);
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    for &i in &order {
        let i = i as usize;
        given[i] = 0;
        let ok = unique(w, h, &given, false, &mut wk) || (n <= SEARCH_LIMIT && unique(w, h, &given, true, &mut wk));
        if !ok {
            given[i] = sol[i];
        }
    }
    given.iter().map(|&v| v != 0).collect()
}

// ---------------------------------------------------------------------- game

struct Game_ {
    w: usize,
    h: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    val: Vec<u8>,
    empty: usize,
    /// Cached full-board check: 0 unknown, 1 valid, 2 not valid.
    ok: Cell<u8>,
    /// 0..=8 the numbers 1..=9, 9 the eraser.
    tool: usize,
    stroke: u8,
}

enum Mv {
    Set(u32, u8),
    All(Vec<u8>),
}

impl Game_ {
    fn paint(&self, i: usize) -> Act<Mv> {
        if self.given[i] || self.val[i] == self.stroke {
            return Act::None;
        }
        Act::Move(Mv::Set(i as u32, self.stroke))
    }

    /// Whether the group holding cell `i` has outgrown its number.
    fn too_big(&self, i: usize) -> bool {
        let v = self.val[i];
        let mut seen = [0usize; MAX_NUM + 1];
        let mut cnt = 1;
        seen[0] = i;
        let mut head = 0;
        while head < cnt {
            let (nb, k) = nbrs(self.w, self.h, seen[head]);
            head += 1;
            for &j in &nb[..k] {
                if self.val[j] == v && !seen[..cnt].contains(&j) {
                    if cnt > v as usize {
                        return true;
                    }
                    seen[cnt] = j;
                    cnt += 1;
                }
            }
        }
        cnt > v as usize
    }
}

impl Rules for Game_ {
    type Move = Mv;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let Mv::Set(i, v) = *mv else { return None };
        let (r, c) = (i as usize / self.w + 1, i as usize % self.w + 1);
        Some(if v == 0 { format!("r{r}c{c} cleared") } else { format!("r{r}c{c} = {v}") })
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x, y, self.w, self.h) else { return Act::None };
                self.stroke = match button {
                    Button::Left if self.tool < MAX_NUM && (self.given[i] || self.val[i] != self.tool as u8 + 1) => {
                        self.tool as u8 + 1
                    }
                    Button::Middle => return Act::None,
                    _ => 0,
                };
                self.paint(i)
            }
            Input::Drag { x, y, button } if button != Button::Middle => match cell_at(x, y, self.w, self.h) {
                Some(i) => self.paint(i),
                None => Act::None,
            },
            Input::Key(k) => {
                let tool = match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
                    Some(0) => MAX_NUM,
                    Some(d) => d as usize - 1,
                    None => return Act::None,
                };
                self.tool = tool;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        self.ok.set(0);
        match mv {
            Mv::Set(i, v) => {
                let old = self.val[i as usize];
                self.empty = self.empty + (v == 0) as usize - (old == 0) as usize;
                self.val[i as usize] = v;
                Mv::Set(i, old)
            }
            Mv::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.empty = self.val.iter().filter(|&&v| v == 0).count();
                Mv::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        if self.empty != 0 {
            return false;
        }
        if self.ok.get() == 0 {
            self.ok.set(if groups_ok(self.w, self.h, &self.val) { 1 } else { 2 });
        }
        self.ok.get() == 1
    }

    fn solve_move(&self) -> Mv {
        Mv::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<Mv>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| Mv::Set(i as u32, v))
    }

    fn status(&self) -> String {
        match self.empty {
            0 if self.solved() => "Solved.".into(),
            0 => "Board full, but some group has the wrong size.".into(),
            1 => "1 cell empty.".into(),
            e => format!("{e} cells empty."),
        }
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> =
            (0..MAX_NUM).map(|k| Tool { label: (k + 1).to_string(), color: Some(PALETTE[k]) }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(MAX_NUM);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let text = s == 1 && v.scale >= 9.0;
        let mut row: Vec<u32> = Vec::with_capacity((x1 - x0) / s + 1);
        for y in (y0..y1).step_by(s) {
            row.clear();
            for x in (x0..x1).step_by(s) {
                let i = y * w + x;
                let k = self.val[i];
                row.push(if k == 0 {
                    t.cell
                } else if !text {
                    PALETTE[k as usize - 1]
                } else if self.too_big(i) {
                    t.err_bg
                } else if self.given[i] {
                    t.given
                } else {
                    t.cell
                });
            }
            let mut a = 0;
            while a < row.len() {
                let mut b = a + 1;
                while b < row.len() && row[b] == row[a] {
                    b += 1;
                }
                let (xa, xb) = (x0 + a * s, (x0 + b * s).min(w));
                c.rect(xa as f32, y as f32, (xb - xa) as f32, s.min(h - y) as f32, row[a]);
                a = b;
            }
        }
        if s == 1 && v.scale >= 5.0 {
            c.grid(v, t, w, h, 0, 0);
        }
        if s == 1 && v.scale >= 3.0 {
            // Heavy lines between two different known numbers, merged into runs.
            let apart = |a: usize, b: usize| self.val[a] != 0 && self.val[b] != 0 && self.val[a] != self.val[b];
            for y in y0.max(1)..y1 {
                let mut x = x0;
                while x < x1 {
                    if !apart((y - 1) * w + x, y * w + x) {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < x1 && apart((y - 1) * w + x, y * w + x) {
                        x += 1;
                    }
                    c.line(start as f32, y as f32, x as f32, y as f32, 0.08, t.grid_bold);
                }
            }
            for x in x0.max(1)..x1 {
                let mut y = y0;
                while y < y1 {
                    if !apart(y * w + x - 1, y * w + x) {
                        y += 1;
                        continue;
                    }
                    let start = y;
                    while y < y1 && apart(y * w + x - 1, y * w + x) {
                        y += 1;
                    }
                    c.line(x as f32, start as f32, x as f32, y as f32, 0.08, t.grid_bold);
                }
            }
        }
        if text {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let k = self.val[i];
                    if k == 0 {
                        continue;
                    }
                    let colour = if self.too_big(i) {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.num(x as f32 + 0.5, y as f32 + 0.5, 0.62, colour, k as u64);
                }
            }
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    fn parse(desc: &[u8]) -> (usize, usize, Vec<u8>, Vec<bool>) {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE).unwrap();
        let h = r.range(3, MAX_SIDE).unwrap();
        let n = w * h;
        let nib = r.take(n.div_ceil(2)).unwrap();
        let bits = r.take(n.div_ceil(8)).unwrap();
        let sol = (0..n).map(|i| (nib[i / 2] >> (4 * (i % 2))) & 15).collect();
        let shown = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        (w, h, sol, shown)
    }

    fn desc(w: usize, h: usize, sol: &[u8], shown: &[bool]) -> Vec<u8> {
        let n = w * h;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        let mut nib = vec![0u8; n.div_ceil(2)];
        for (i, &v) in sol.iter().enumerate() {
            nib[i / 2] |= v << (4 * (i % 2));
        }
        out.bytes(&nib);
        let mut bits = vec![0u8; n.div_ceil(8)];
        for (i, &s) in shown.iter().enumerate() {
            if s {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        out.bytes(&bits);
        out.0
    }

    #[test]
    fn solutions_have_groups_of_their_size() {
        for (w, h) in [(3, 3), (5, 5), (7, 7), (13, 13), (20, 15), (60, 40), (3, 50)] {
            for seed in 0..6 {
                let d = generate("fillomino", &format!("w={w},h={h}"), &format!("s{seed}")).unwrap();
                let (pw, ph, sol, shown) = parse(&d);
                assert_eq!((pw, ph), (w, h));
                assert!(groups_ok(w, h, &sol), "{w}x{h} seed {seed}");
                assert!(sol.iter().all(|&v| (1..=9).contains(&v)));
                assert!(shown.iter().any(|&s| !s), "nothing hidden");
            }
        }
    }

    /// Independent count of fillings (capped), by backtracking in reading order.
    fn count(w: usize, h: usize, sol: &[u8], shown: &[bool], cap: usize) -> usize {
        fn grp(w: usize, h: usize, v: &[u8], i: usize) -> (usize, bool) {
            // Size of the group of cell i among assigned cells, and whether
            // it still touches an unassigned cell.
            let mut seen = vec![i];
            let mut open = false;
            let mut k = 0;
            while k < seen.len() {
                let c = seen[k];
                k += 1;
                let (x, y) = (c % w, c / w);
                let mut ns = Vec::new();
                if x > 0 {
                    ns.push(c - 1);
                }
                if x + 1 < w {
                    ns.push(c + 1);
                }
                if y > 0 {
                    ns.push(c - w);
                }
                if y + 1 < h {
                    ns.push(c + w);
                }
                for j in ns {
                    if v[j] == 0 {
                        open = true;
                    } else if v[j] == v[i] && !seen.contains(&j) {
                        seen.push(j);
                    }
                }
            }
            (seen.len(), open)
        }
        fn go(w: usize, h: usize, v: &mut Vec<u8>, shown: &[bool], sol: &[u8], i: usize, cap: usize) -> usize {
            if i == v.len() {
                return groups_ok(w, h, v) as usize;
            }
            let opts: Vec<u8> = if shown[i] { vec![sol[i]] } else { (1..=9).collect() };
            let mut total = 0;
            for o in opts {
                v[i] = o;
                let mut fine = true;
                let (x, y) = (i % w, i / w);
                let mut cells = vec![i];
                if x > 0 {
                    cells.push(i - 1);
                }
                if y > 0 {
                    cells.push(i - w);
                }
                for c in cells {
                    let (size, open) = grp(w, h, v, c);
                    fine &= size <= v[c] as usize && (open || size == v[c] as usize);
                }
                if fine {
                    total += go(w, h, v, shown, sol, i + 1, cap - total.min(cap));
                    if total >= cap {
                        break;
                    }
                }
            }
            v[i] = 0;
            total
        }
        let mut v = vec![0u8; w * h];
        go(w, h, &mut v, shown, sol, 0, cap)
    }

    #[test]
    fn small_boards_have_one_solution() {
        let mut hidden = 0;
        for (w, h) in [(3, 3), (3, 4), (4, 3), (4, 4), (3, 6)] {
            for seed in 0..4 {
                let d = generate("fillomino", &format!("w={w},h={h}"), &format!("u{seed}")).unwrap();
                let (_, _, sol, shown) = parse(&d);
                hidden += shown.iter().filter(|&&s| !s).count();
                assert_eq!(count(w, h, &sol, &shown, 2), 1, "{w}x{h} seed {seed}");
            }
        }
        assert!(hidden > 20);
    }

    #[test]
    fn brute_force_sees_ambiguity() {
        // Nothing shown on a 3x3 board: many fillings.
        let sol = [1, 2, 2, 3, 3, 1, 3, 2, 2];
        assert_eq!(count(3, 3, &sol, &[false; 9], 2), 2);
    }

    fn play(game: &mut dyn Game, w: usize, vals: &[u8]) {
        for (i, &v) in vals.iter().enumerate() {
            game.input(&Input::Key(('0' as u32) + v as u32));
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            game.input(&Input::Down { x, y, button: Button::Left });
            game.input(&Input::Up { x, y, button: Button::Left });
        }
    }

    #[test]
    fn typing_solutions_wins() {
        let a = [1, 2, 2, 3, 3, 1, 3, 2, 2];
        let b = [2, 2, 1, 1, 3, 3, 2, 2, 3];
        let d = desc(3, 3, &a, &[false; 9]);
        let mut g = load("fillomino", &d).unwrap();
        assert!(!g.solved());
        assert_eq!(g.status(), "9 cells empty.");
        play(&mut *g, 3, &b);
        assert!(g.solved(), "another valid filling must win");
        assert!(g.undo());
        assert!(!g.solved());
        let mut g = load("fillomino", &d).unwrap();
        play(&mut *g, 3, &a);
        assert!(g.solved());
        let mut g = load("fillomino", &d).unwrap();
        play(&mut *g, 3, &[1, 1, 1, 1, 1, 1, 1, 1, 1]);
        assert!(!g.solved());
        assert_eq!(g.status(), "Board full, but some group has the wrong size.");
        // A generated board: type the stored solution into its hidden cells.
        let d = generate("fillomino", "w=9,h=9", "typing").unwrap();
        let (w, _, sol, shown) = parse(&d);
        let mut g = load("fillomino", &d).unwrap();
        for (i, &v) in sol.iter().enumerate() {
            if !shown[i] {
                play_one(&mut *g, w, i, v);
            }
        }
        assert!(g.solved());
    }

    fn play_one(game: &mut dyn Game, w: usize, i: usize, v: u8) {
        game.input(&Input::Key(('0' as u32) + v as u32));
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button: Button::Left });
        game.input(&Input::Up { x, y, button: Button::Left });
    }

    #[test]
    fn corrupt_solution_is_refused() {
        let d = desc(3, 3, &[1, 1, 1, 1, 1, 1, 1, 1, 1], &[false; 9]);
        assert!(load("fillomino", &d).is_err());
    }

    #[test]
    fn largest_preset_is_quick() {
        let t = std::time::Instant::now();
        let d = generate("fillomino", "w=700,h=500", "timing").unwrap();
        let (w, h, sol, _) = parse(&d);
        assert!(groups_ok(w, h, &sol));
        println!("700x500: {:?}", t.elapsed());
    }
}
