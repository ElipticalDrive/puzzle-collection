//! Haunted Mirrors: diagonal mirrors fill part of a grid; every other cell
//! holds a ghost, a vampire or a zombie. A number at each end of every row
//! and column says how many monsters are seen looking in along that line,
//! following the mirrors. Vampires are seen only directly (before the sight
//! line has met a mirror), ghosts only in mirrors (after it), zombies always.
//! A monster crossed twice counts twice. The totals of each kind are given.
//!
//! Generation: random mirrors and monsters; all sight lines are traced once
//! (the cells on the path, each with a before/after-mirror flag), which gives
//! the clues and, per cell, the list of (line, flag) passes through it. Up to
//! [`PROVE_LIMIT`] cells a solver (a candidate set of three per cell, bounds
//! on every line's count, the three totals, and for "hard" a bounded search)
//! proves the solution unique, and monsters are revealed as givens where it
//! cannot (then given back one by one while the proof holds). Above that
//! limit any answer that fits the clues and totals wins, unless the setting
//! "unique" is on: then [`peel`] chooses the givens, with a [`Prover`] that
//! keeps every line's bounds up to date and so does linear work in all.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool,
    View, Writer,
};

pub struct Haunted;

const MAX_SIDE: usize = 1000;
/// Up to this many cells the generator proves the solution unique.
const PROVE_LIMIT: usize = 3000;
/// Up to this many cells "hard" adds a bounded search to the proof.
const SEARCH_LIMIT: usize = 400;
const SEARCH_NODES: usize = 400;
/// Colours of ghost, vampire, zombie.
const MONSTER: [u32; 3] = [PALETTE[1], PALETTE[0], PALETTE[2]];
const LETTER: [&str; 3] = ["G", "V", "Z"];
const NAMES: [&str; 3] = ["Ghost", "Vampire", "Zombie"];

static DIFF: [&str; 2] = ["easy", "hard"];
static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 5] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 4),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 4),
    ParamSpec::int("mirrors", "Mirrors (%)", 10, 50, 30),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Haunted {
    fn id(&self) -> &'static str {
        "haunted"
    }
    fn name(&self) -> &'static str {
        "Haunted Mirrors"
    }
    fn blurb(&self) -> &'static str {
        "Put a ghost, vampire or zombie in every empty cell so that each number counts the monsters seen along its line."
    }
    fn help(&self) -> &'static str {
        "Pick Ghost, Vampire, Zombie or Erase in the toolbar (or press g, v, z, e), then click or drag across cells; \
         right-click clears. A number counts what you see looking in along its row or column, bouncing off the \
         diagonal mirrors: vampires only before the first mirror, ghosts only after it, zombies always, and a \
         monster passed twice counts twice. The status gives the totals of each kind. Grey cells are given. \
         With unique solution on there is exactly one solution at every size, so every cell can be found by \
         reasoning; on boards of more than 3000 cells that takes about two monsters in three given. With it off \
         there is exactly one up to 3000 cells; beyond that any answer that fits the numbers and totals wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4x4", "w=4,h=4,mirrors=30,diff=easy,unique=on"),
            ("5x5", "w=5,h=5,mirrors=30,diff=easy,unique=on"),
            ("7x7", "w=7,h=7,mirrors=30,diff=easy,unique=on"),
            ("10x10", "w=10,h=10,mirrors=30,diff=easy,unique=on"),
            ("20x15", "w=20,h=15,mirrors=30,diff=easy,unique=on"),
            ("60x40", "w=60,h=40,mirrors=30,diff=easy,unique=on"),
            ("300x200", "w=300,h=200,mirrors=30,diff=easy,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, pct, hard) = (p.usize("w"), p.usize("h"), p.usize("mirrors"), p.get("diff") == 1);
        let n = w * h;
        // Up to the limit every board is proved unique as it is.
        let unique = p.get("unique") == 1;
        let (mut best_code, mut best_given): (Vec<u8>, Vec<bool>) = (Vec::new(), Vec::new());
        let mut best = usize::MAX;
        let attempts = if n > PROVE_LIMIT {
            1
        } else if n <= 100 {
            12
        } else if n <= 400 {
            3
        } else {
            1
        };
        for _ in 0..attempts {
            let code = random_code(w, h, pct, rng);
            if n > PROVE_LIMIT {
                (best_code, best_given) = if unique {
                    let t = Topo::build(w, h, code);
                    let given = peel(&t, rng);
                    (t.code, given)
                } else {
                    (code, vec![false; n])
                };
                break;
            }
            let t = Topo::build(w, h, code);
            let given = plan(&t, hard, rng);
            let g = given.iter().filter(|g| **g).count();
            if g < best {
                best = g;
                best_given = given;
                best_code = t.code;
            }
        }
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&best_code);
        let mut bits = vec![0u8; n.div_ceil(8)];
        for (i, g) in best_given.iter().enumerate() {
            if *g {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, code, given) = decode(desc)?;
        let t = Topo::build(w, h, code);
        let n = w * h;
        let cur: Vec<u8> = (0..n).map(|i| if given[i] { t.code[i] - 1 } else { 0 }).collect();
        let mut game = Hg {
            w,
            h,
            t,
            given,
            cur,
            seen: Vec::new(),
            open: Vec::new(),
            bad: 0,
            empties: 0,
            tot: [0; 3],
            tool: 0,
            stroke: 0,
        };
        game.recount();
        Ok(Session::boxed(game))
    }
}

type Decoded = (usize, usize, Vec<u8>, Vec<bool>);

fn decode(desc: &[u8]) -> Result<Decoded, String> {
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let n = w * h;
    let code = r.take(n)?.to_vec();
    if code.iter().any(|&c| c > 4) {
        return Err("puzzle description is corrupt".into());
    }
    let bits = r.take(n.div_ceil(8))?;
    let given: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 == 1).collect();
    if (0..n).any(|i| given[i] && code[i] < 2) {
        return Err("puzzle description is corrupt".into());
    }
    Ok((w, h, code, given))
}

/// What a monster (0 ghost, 1 vampire, 2 zombie) adds to a line's count when
/// seen on a pass that has (`after`) or has not met a mirror yet.
fn contrib(m: usize, after: bool) -> u32 {
    match m {
        0 => after as u32,
        1 => !after as u32,
        _ => 1,
    }
}

/// Bounds of what a cell with candidate set `mask` adds on such a pass.
fn bounds(mask: u8, after: bool) -> (u32, u32) {
    let (mut lo, mut hi) = (u32::MAX, 0);
    for m in 0..3 {
        if mask >> m & 1 == 1 {
            let c = contrib(m, after);
            lo = lo.min(c);
            hi = hi.max(c);
        }
    }
    if hi == 0 && lo == u32::MAX { (0, 0) } else { (lo, hi) }
}

fn random_code(w: usize, h: usize, pct: usize, rng: &mut Rng) -> Vec<u8> {
    crate::work::tick(w * h);
    let mut code: Vec<u8> =
        (0..w * h).map(|_| if rng.below(100) < pct { rng.below(2) as u8 } else { 2 + rng.below(3) as u8 }).collect();
    if code.iter().all(|&c| c < 2) {
        code[rng.below(w * h)] = 2 + rng.below(3) as u8;
    }
    code
}

/// The traced sight lines. Cell codes: 0 `/`, 1 `\`, 2.. monster (solution).
/// Lines: columns from the top, columns from the bottom, rows from the left,
/// rows from the right.
struct Topo {
    code: Vec<u8>,
    line_off: Vec<u32>,
    /// Passes along each line in order: `cell << 1 | after`.
    line_ent: Vec<u32>,
    cell_off: Vec<u32>,
    /// Passes through each monster cell: `line << 1 | after`.
    cell_ent: Vec<u32>,
    clue: Vec<u32>,
    target: [u32; 3],
}

impl Topo {
    fn build(w: usize, h: usize, code: Vec<u8>) -> Topo {
        let nl = 2 * (w + h);
        let mut line_off = vec![0u32];
        let mut line_ent: Vec<u32> = Vec::new();
        let mut clue = Vec::with_capacity(nl);
        for l in 0..nl {
            let (mut x, mut y, mut dx, mut dy): (i64, i64, i64, i64) = if l < w {
                (l as i64, 0, 0, 1)
            } else if l < 2 * w {
                ((l - w) as i64, h as i64 - 1, 0, -1)
            } else if l < 2 * w + h {
                (0, (l - 2 * w) as i64, 1, 0)
            } else {
                (w as i64 - 1, (l - 2 * w - h) as i64, -1, 0)
            };
            let (mut after, mut sum) = (false, 0);
            while x >= 0 && y >= 0 && x < w as i64 && y < h as i64 {
                crate::work::tick(1);
                let i = y as usize * w + x as usize;
                match code[i] {
                    0 => {
                        (dx, dy) = (-dy, -dx);
                        after = true;
                    }
                    1 => {
                        (dx, dy) = (dy, dx);
                        after = true;
                    }
                    k => {
                        line_ent.push((i as u32) << 1 | after as u32);
                        sum += contrib(k as usize - 2, after);
                    }
                }
                x += dx;
                y += dy;
            }
            clue.push(sum);
            line_off.push(line_ent.len() as u32);
        }
        let n = w * h;
        let mut cell_off = vec![0u32; n + 1];
        for &e in &line_ent {
            cell_off[(e >> 1) as usize + 1] += 1;
        }
        for i in 0..n {
            cell_off[i + 1] += cell_off[i];
        }
        let mut next = cell_off.clone();
        let mut cell_ent = vec![0u32; line_ent.len()];
        for l in 0..nl {
            for &e in &line_ent[line_off[l] as usize..line_off[l + 1] as usize] {
                let c = (e >> 1) as usize;
                cell_ent[next[c] as usize] = (l as u32) << 1 | (e & 1);
                next[c] += 1;
            }
        }
        let mut target = [0u32; 3];
        for &c in &code {
            if c >= 2 {
                target[c as usize - 2] += 1;
            }
        }
        Topo { code, line_off, line_ent, cell_off, cell_ent, clue, target }
    }

    fn lines(&self) -> usize {
        self.clue.len()
    }
    fn line(&self, l: usize) -> &[u32] {
        &self.line_ent[self.line_off[l] as usize..self.line_off[l + 1] as usize]
    }
    fn cell(&self, c: usize) -> &[u32] {
        &self.cell_ent[self.cell_off[c] as usize..self.cell_off[c + 1] as usize]
    }
    fn cell_lines(&self, c: usize) -> Vec<u32> {
        self.cell(c).iter().map(|e| e >> 1).collect()
    }
    fn all_lines(&self) -> Vec<u32> {
        (0..self.lines() as u32).collect()
    }
}

/// Candidate sets: bit m set when monster m may be in the cell (mirrors: 0).
fn base(t: &Topo, given: &[bool]) -> Vec<u8> {
    (0..t.code.len())
        .map(|i| match t.code[i] {
            0 | 1 => 0,
            k if given[i] => 1 << (k - 2),
            _ => 7,
        })
        .collect()
}

/// Narrow the candidates by the bounds of the lines in `start` (and of every
/// line touched by a change) and by the totals. False on a contradiction.
fn propagate(t: &Topo, cand: &mut [u8], start: &[u32]) -> bool {
    let mut queued = vec![false; t.lines()];
    let mut stack: Vec<u32> = Vec::new();
    for &l in start {
        if !queued[l as usize] {
            queued[l as usize] = true;
            stack.push(l);
        }
    }
    loop {
        while let Some(l) = stack.pop() {
            let l = l as usize;
            queued[l] = false;
            let ents = t.line(l);
            crate::work::tick(ents.len());
            let (mut lo, mut hi) = (0u32, 0u32);
            for &e in ents {
                let (a, b) = bounds(cand[(e >> 1) as usize], e & 1 == 1);
                lo += a;
                hi += b;
            }
            let c = t.clue[l];
            if lo > c || hi < c {
                return false;
            }
            if lo == hi {
                continue;
            }
            for &e in ents {
                let cell = (e >> 1) as usize;
                let after = e & 1 == 1;
                let mask = cand[cell];
                if mask.count_ones() < 2 {
                    continue;
                }
                let (a, b) = bounds(mask, after);
                if a == b {
                    continue;
                }
                let (rl, rh) = (lo.saturating_sub(a), hi.saturating_sub(b));
                let mut nm = mask;
                for m in 0..3 {
                    if mask >> m & 1 == 1 {
                        let k = contrib(m, after);
                        if rl + k > c || rh + k < c {
                            nm &= !(1 << m);
                        }
                    }
                }
                if nm != mask {
                    if nm == 0 {
                        return false;
                    }
                    cand[cell] = nm;
                    for &le in t.cell(cell) {
                        let l2 = (le >> 1) as usize;
                        if !queued[l2] {
                            queued[l2] = true;
                            stack.push(l2 as u32);
                        }
                    }
                }
            }
        }
        // Totals.
        let (mut pc, mut fc) = ([0u32; 3], [0u32; 3]);
        crate::work::tick(cand.len());
        for &mask in cand.iter() {
            for m in 0..3 {
                if mask >> m & 1 == 1 {
                    pc[m] += 1;
                    if mask == 1 << m {
                        fc[m] += 1;
                    }
                }
            }
        }
        let mut changed = false;
        for m in 0..3 {
            if pc[m] < t.target[m] || fc[m] > t.target[m] {
                return false;
            }
            let force = pc[m] == t.target[m];
            let exclude = fc[m] == t.target[m];
            if !force && !exclude {
                continue;
            }
            for (i, slot) in cand.iter_mut().enumerate() {
                let mask = *slot;
                if mask >> m & 1 == 0 || mask == 1 << m {
                    continue;
                }
                *slot = if force { 1 << m } else { mask & !(1 << m) };
                changed = true;
                for &le in t.cell(i) {
                    let l2 = (le >> 1) as usize;
                    if !queued[l2] {
                        queued[l2] = true;
                        stack.push(l2 as u32);
                    }
                }
            }
        }
        if !changed && stack.is_empty() {
            return true;
        }
    }
}

fn complete(cand: &[u8]) -> bool {
    cand.iter().all(|m| m.count_ones() <= 1)
}

/// The undecided cell to branch on: fewest candidates, then most passes.
fn branch_cell(t: &Topo, cand: &[u8]) -> Option<usize> {
    let mut best: Option<(u32, usize, usize)> = None;
    for (i, &m) in cand.iter().enumerate() {
        if m.count_ones() > 1 {
            let key = (m.count_ones(), usize::MAX - t.cell(i).len(), i);
            if best.is_none_or(|b| key < b) {
                best = Some(key);
            }
        }
    }
    best.map(|b| b.2)
}

/// Number of solutions (capped at 2) of an already propagated state, or
/// `None` when the node budget runs out. Explicit stack, no recursion.
fn count_solutions(t: &Topo, start: Vec<u8>, budget: usize) -> Option<usize> {
    let mut count = 0;
    let mut nodes = 0;
    let mut stack: Vec<(Vec<u8>, usize, u8)> = Vec::new();
    let enter = |state: Vec<u8>, stack: &mut Vec<(Vec<u8>, usize, u8)>| -> usize {
        match branch_cell(t, &state) {
            None => 1,
            Some(c) => {
                let m = state[c];
                stack.push((state, c, m));
                0
            }
        }
    };
    count += enter(start, &mut stack);
    while let Some((state, c, rem)) = stack.pop() {
        if count >= 2 {
            break;
        }
        let b = rem & rem.wrapping_neg();
        let rest = rem & !b;
        let mut next = state.clone();
        if rest != 0 {
            stack.push((state, c, rest));
        }
        nodes += 1;
        if nodes > budget {
            return None;
        }
        next[c] = b;
        if propagate(t, &mut next, &t.cell_lines(c)) {
            count += enter(next, &mut stack);
        }
    }
    Some(count.min(2))
}

/// Whether the candidates (already propagated) prove a unique answer.
fn proven(t: &Topo, cand: &[u8], hard: bool) -> bool {
    complete(cand) || (hard && cand.len() <= SEARCH_LIMIT && count_solutions(t, cand.to_vec(), SEARCH_NODES) == Some(1))
}

/// Solve from the givens; true when the solution is proven unique.
fn solves(t: &Topo, given: &[bool], hard: bool) -> bool {
    let mut cand = base(t, given);
    propagate(t, &mut cand, &t.all_lines()) && proven(t, &cand, hard)
}

/// Choose the givens: reveal monsters while the solver is stuck, then give
/// back every reveal that was not needed (the last, so none is left over:
/// at least one cell stays open to the player).
fn plan(t: &Topo, hard: bool, rng: &mut Rng) -> Vec<bool> {
    let n = t.code.len();
    let mut given = vec![false; n];
    let mut cand = base(t, &given);
    let mut seeds = t.all_lines();
    loop {
        let ok = propagate(t, &mut cand, &seeds);
        debug_assert!(ok, "the solution contradicts itself");
        if !ok || proven(t, &cand, hard) {
            break;
        }
        let free: Vec<usize> = (0..n).filter(|&i| cand[i].count_ones() > 1).collect();
        let pick = free.iter().copied().find(|&i| t.cell(i).is_empty()).unwrap_or_else(|| {
            let mut best = free[rng.below(free.len())];
            for _ in 0..2 {
                let c = free[rng.below(free.len())];
                if t.cell(c).len() > t.cell(best).len() {
                    best = c;
                }
            }
            best
        });
        given[pick] = true;
        cand[pick] = 1 << (t.code[pick] - 2);
        seeds = t.cell_lines(pick);
    }
    let mut order: Vec<usize> = (0..n).filter(|&i| given[i]).collect();
    rng.shuffle(&mut order);
    for &i in &order {
        given[i] = false;
        if !solves(t, &given, hard) {
            given[i] = true;
        }
    }
    let monsters = t.code.iter().filter(|&&c| c >= 2).count();
    if given.iter().filter(|g| **g).count() == monsters {
        // Everything given would start solved; the totals decide the last one.
        let last = (0..n).filter(|&i| given[i]).nth(rng.below(monsters)).unwrap();
        given[last] = false;
    }
    given
}

/// The same deductions as [`propagate`], kept up to date: each line's bounds
/// and the totals follow every change of a cell. A line is read only once its
/// count equals one of its bounds, and each total forces the board once.
struct Prover<'a> {
    t: &'a Topo,
    cand: Vec<u8>,
    lo: Vec<u32>,
    hi: Vec<u32>,
    /// Lines to read.
    tight: Vec<u32>,
    /// Cells that may hold each monster, and cells that must.
    may: [u32; 3],
    must: [u32; 3],
}

impl<'a> Prover<'a> {
    fn new(t: &'a Topo) -> Prover<'a> {
        let cand = base(t, &vec![false; t.code.len()]);
        let (mut lo, mut hi) = (vec![0; t.lines()], vec![0; t.lines()]);
        for l in 0..t.lines() {
            crate::work::tick(t.line(l).len());
            for &e in t.line(l) {
                let (a, b) = bounds(cand[(e >> 1) as usize], e & 1 == 1);
                lo[l] += a;
                hi[l] += b;
            }
        }
        let tight = (0..t.lines()).filter(|&l| lo[l] == t.clue[l] || hi[l] == t.clue[l]).map(|l| l as u32).collect();
        let monsters = t.code.iter().filter(|&&c| c >= 2).count() as u32;
        let mut p = Prover { t, cand, lo, hi, tight, may: [monsters; 3], must: [0; 3] };
        p.drain();
        p
    }

    fn open(&self, c: usize) -> bool {
        self.cand[c].count_ones() > 1
    }

    fn narrow(&mut self, c: usize, mask: u8) {
        let old = self.cand[c];
        if mask == old {
            return;
        }
        debug_assert!(mask & old == mask && self.t.code[c] >= 2 && mask >> (self.t.code[c] - 2) & 1 == 1);
        self.cand[c] = mask;
        for m in 0..3 {
            if old >> m & 1 == 1 && mask >> m & 1 == 0 {
                self.may[m] -= 1;
            }
            if mask == 1 << m {
                self.must[m] += 1;
            }
        }
        crate::work::tick(self.t.cell(c).len() + 1);
        for &e in self.t.cell(c) {
            let (l, after) = ((e >> 1) as usize, e & 1 == 1);
            let ((a, b), (x, y)) = (bounds(old, after), bounds(mask, after));
            if a == x && b == y {
                continue;
            }
            self.lo[l] = self.lo[l] + x - a;
            self.hi[l] = self.hi[l] + y - b;
            if self.lo[l] == self.t.clue[l] || self.hi[l] == self.t.clue[l] {
                self.tight.push(l as u32);
            }
        }
    }

    /// Deduce all that follows.
    fn drain(&mut self) {
        loop {
            while let Some(l) = self.tight.pop() {
                let (t, l) = (self.t, l as usize);
                if self.lo[l] == self.hi[l] {
                    continue;
                }
                let low = self.lo[l] == t.clue[l];
                crate::work::tick(t.line(l).len());
                for &e in t.line(l) {
                    let (c, after) = ((e >> 1) as usize, e & 1 == 1);
                    let (a, b) = bounds(self.cand[c], after);
                    if a != b {
                        let want = if low { a } else { b };
                        let keep = (0..3).filter(|&m| contrib(m, after) == want).fold(0, |k, m| k | 1 << m);
                        self.narrow(c, self.cand[c] & keep);
                    }
                }
            }
            let Some((m, force)) = (0..3).find_map(|m| {
                let want = self.t.target[m];
                (self.may[m] == want && self.must[m] < want)
                    .then_some((m, true))
                    .or((self.must[m] == want && self.may[m] > want).then_some((m, false)))
            }) else {
                return;
            };
            crate::work::tick(self.cand.len());
            for c in 0..self.cand.len() {
                let mask = self.cand[c];
                if mask >> m & 1 == 1 && mask != 1 << m {
                    self.narrow(c, if force { 1 << m } else { mask & !(1 << m) });
                }
            }
        }
    }

    fn reveal(&mut self, c: usize, given: &mut [bool]) {
        if self.open(c) {
            given[c] = true;
            self.narrow(c, 1 << (self.t.code[c] - 2));
        }
    }
}

/// The givens of a large board with a unique solution. A ghost and a zombie
/// met only after mirrors look alike to every line, so one of the two kinds
/// is shown (the rarer). Then lines are taken, the most lopsided first: of the
/// cells still adding an unknown amount to a line, the smaller group (those
/// that add, or those that do not) is revealed, and the count settles the rest.
fn peel(t: &Topo, rng: &mut Rng) -> Vec<bool> {
    let n = t.code.len();
    let mut given = vec![false; n];
    let mut p = Prover::new(t);
    let rare = if t.target[0] <= t.target[2] { 0 } else { 2 };
    for (c, &code) in t.code.iter().enumerate() {
        if code == 2 + rare {
            p.reveal(c, &mut given);
            p.drain();
        }
    }
    let mut lines = t.all_lines();
    rng.shuffle(&mut lines);
    let (mut adds, mut not): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    // The smaller group's largest share of the line's unknowns, in tenths.
    for share in 1..=5 {
        for &l in &lines {
            adds.clear();
            not.clear();
            crate::work::tick(t.line(l as usize).len());
            for &e in t.line(l as usize) {
                let (c, after) = ((e >> 1) as usize, e & 1 == 1);
                let (a, b) = bounds(p.cand[c], after);
                if a != b {
                    let group = if contrib(t.code[c] as usize - 2, after) == b { &mut adds } else { &mut not };
                    group.push(c);
                }
            }
            let small = if adds.len() < not.len() { &adds } else { &not };
            if small.len() * 10 <= (adds.len() + not.len()) * share {
                for &c in small {
                    p.reveal(c, &mut given);
                }
                p.drain();
            }
        }
    }
    // Whatever no line settles: cells on none, and those lines cannot tell apart.
    let mut rest: Vec<usize> = (0..n).filter(|&i| p.open(i)).collect();
    rng.shuffle(&mut rest);
    for c in rest {
        p.reveal(c, &mut given);
        p.drain();
    }
    let monsters = t.code.iter().filter(|&&c| c >= 2).count();
    if given.iter().filter(|g| **g).count() == monsters {
        // Everything given would start solved; the totals decide the last one.
        let last = (0..n).filter(|&i| given[i]).nth(rng.below(monsters)).unwrap();
        given[last] = false;
    }
    given
}

struct Hg {
    w: usize,
    h: usize,
    t: Topo,
    given: Vec<bool>,
    /// 0 empty, 1..=3 ghost, vampire, zombie (mirror cells stay 0).
    cur: Vec<u8>,
    /// Current count of each line.
    seen: Vec<u32>,
    /// Passes of each line through still empty cells.
    open: Vec<u32>,
    /// Lines whose count differs from their clue.
    bad: usize,
    empties: usize,
    tot: [u32; 3],
    /// 0..3 monsters, 3 the eraser.
    tool: usize,
    stroke: u8,
}

enum Mv {
    Set(u32, u8),
    All(Vec<u8>),
}

impl Hg {
    fn recount(&mut self) {
        let nl = self.t.lines();
        self.seen = vec![0; nl];
        self.open = vec![0; nl];
        for l in 0..nl {
            for &e in self.t.line(l) {
                crate::work::tick(1);
                match self.cur[(e >> 1) as usize] {
                    0 => self.open[l] += 1,
                    k => self.seen[l] += contrib(k as usize - 1, e & 1 == 1),
                }
            }
        }
        self.bad = (0..nl).filter(|&l| self.seen[l] != self.t.clue[l]).count();
        self.tot = [0; 3];
        self.empties = 0;
        for i in 0..self.cur.len() {
            if self.t.code[i] >= 2 {
                match self.cur[i] {
                    0 => self.empties += 1,
                    k => self.tot[k as usize - 1] += 1,
                }
            }
        }
    }

    fn paint(&self, x: f32, y: f32) -> Act<Mv> {
        let Some(i) = cell_at(x - 1.0, y - 1.0, self.w, self.h) else { return Act::None };
        if self.t.code[i] < 2 || self.given[i] || self.cur[i] == self.stroke {
            return Act::None;
        }
        Act::Move(Mv::Set(i as u32, self.stroke))
    }

    /// A line's count is wrong for good (too many, or the line is full).
    fn line_wrong(&self, l: usize) -> bool {
        self.seen[l] > self.t.clue[l] || (self.open[l] == 0 && self.seen[l] != self.t.clue[l])
    }
}

impl Rules for Hg {
    type Move = Mv;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0, self.h as f32 + 2.0)
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let Mv::Set(i, k) = *mv else { return None };
        let what = match k {
            1 => "ghost",
            2 => "vampire",
            3 => "zombie",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x - 1.0, y - 1.0, self.w, self.h) else { return Act::None };
                self.stroke = match button {
                    Button::Left if self.tool < 3 && self.cur[i] != self.tool as u8 + 1 => self.tool as u8 + 1,
                    Button::Middle => return Act::None,
                    _ => 0,
                };
                self.paint(x, y)
            }
            Input::Drag { x, y, button } if button != Button::Middle => self.paint(x, y),
            Input::Key(k) => {
                let tool = match char::from_u32(k).map(|c| c.to_ascii_lowercase()) {
                    Some('g') => 0,
                    Some('v') => 1,
                    Some('z') => 2,
                    Some('e') | Some('0') => 3,
                    _ => return Act::None,
                };
                self.tool = tool;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        match mv {
            Mv::Set(c, k) => {
                let i = c as usize;
                let old = self.cur[i];
                for &e in self.t.cell(i) {
                    let l = (e >> 1) as usize;
                    let after = e & 1 == 1;
                    let was_ok = self.seen[l] == self.t.clue[l];
                    if old == 0 {
                        self.open[l] -= 1;
                    } else {
                        self.seen[l] -= contrib(old as usize - 1, after);
                    }
                    if k == 0 {
                        self.open[l] += 1;
                    } else {
                        self.seen[l] += contrib(k as usize - 1, after);
                    }
                    let is_ok = self.seen[l] == self.t.clue[l];
                    self.bad = self.bad + (was_ok && !is_ok) as usize - (!was_ok && is_ok) as usize;
                }
                if old == 0 {
                    self.empties -= 1;
                } else {
                    self.tot[old as usize - 1] -= 1;
                }
                if k == 0 {
                    self.empties += 1;
                } else {
                    self.tot[k as usize - 1] += 1;
                }
                self.cur[i] = k;
                Mv::Set(c, old)
            }
            Mv::All(new) => {
                let old = std::mem::replace(&mut self.cur, new);
                self.recount();
                Mv::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empties == 0 && self.bad == 0 && self.tot == self.t.target
    }

    fn solve_move(&self) -> Mv {
        Mv::All(self.t.code.iter().map(|&c| if c >= 2 { c - 1 } else { 0 }).collect())
    }

    fn solve_steps(&self) -> Option<Vec<Mv>> {
        crate::game::cell_steps(&self.cur, |i, _| self.t.code[i].saturating_sub(1), |i, k| Mv::Set(i as u32, k))
    }

    fn status(&self) -> String {
        let t = self.t.target;
        format!(
            "Ghosts {} of {}, vampires {} of {}, zombies {} of {}.",
            self.tot[0], t[0], self.tot[1], t[1], self.tot[2], t[2]
        )
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> =
            (0..3).map(|m| Tool { label: NAMES[m].to_string(), color: Some(MONSTER[m]) }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(3);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let sv = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let (x0, y0, x1, y1, s) = sv.cells(w, h);
        c.rect(1.0, 1.0, w as f32, h as f32, t.grid);
        let detail = s == 1 && v.scale >= 9.0;
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let i = y * w + x;
                let k = self.cur[i];
                let mirror = self.t.code[i] < 2;
                let fill = if detail {
                    if self.given[i] { t.given } else { t.cell }
                } else if mirror {
                    t.ink_soft
                } else if k == 0 {
                    t.cell
                } else {
                    MONSTER[k as usize - 1]
                };
                let (fx, fy) = (x as f32 + 1.0, y as f32 + 1.0);
                if s == 1 && v.scale >= 5.0 {
                    c.rect(fx + 0.02, fy + 0.02, 0.96, 0.96, fill);
                } else {
                    c.rect(fx, fy, s.min(w - x) as f32, s.min(h - y) as f32, fill);
                }
                if s != 1 {
                    continue;
                }
                if mirror {
                    let (a, b) = (0.18, 0.82);
                    if self.t.code[i] == 0 {
                        c.line(fx + a, fy + b, fx + b, fy + a, 0.14, t.ink);
                    } else {
                        c.line(fx + a, fy + a, fx + b, fy + b, 0.14, t.ink);
                    }
                } else if k != 0 && detail {
                    let col = MONSTER[k as usize - 1];
                    c.ring(fx + 0.5, fy + 0.5, 0.4, 0.06, col);
                    c.text(fx + 0.5, fy + 0.52, 0.62, col, LETTER[k as usize - 1]);
                }
            }
        }
        if v.scale >= 9.0 {
            let (nw, nh) = (w, h);
            let clue = |l: usize, x: f32, y: f32, c: &mut Canvas| {
                let col = if self.line_wrong(l) {
                    t.err
                } else if self.open[l] == 0 {
                    t.ink_soft
                } else {
                    t.ink
                };
                c.num(x, y, 0.6, col, self.t.clue[l] as u64);
            };
            for x in x0..x1 {
                clue(x, x as f32 + 1.5, 0.5, c);
                clue(nw + x, x as f32 + 1.5, h as f32 + 1.5, c);
            }
            for y in y0..y1 {
                clue(2 * nw + y, 0.5, y as f32 + 1.5, c);
                clue(2 * nw + nh + y, w as f32 + 1.5, y as f32 + 1.5, c);
            }
        }
        let (fw, fh, e) = (w as f32 + 1.0, h as f32 + 1.0, 0.035);
        c.line(1.0 - e, 1.0, fw + e, 1.0, 0.07, t.grid_bold);
        c.line(1.0 - e, fh, fw + e, fh, 0.07, t.grid_bold);
        c.line(1.0, 1.0 - e, 1.0, fh + e, 0.07, t.grid_bold);
        c.line(fw, 1.0 - e, fw, fh + e, 0.07, t.grid_bold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    /// Independent tracer: directions as indices (0 right, 1 down, 2 left, 3 up).
    fn trace_clue(w: usize, h: usize, code: &[u8], start: (usize, usize), dir0: usize) -> u32 {
        const D: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
        // '/' : right->up, down->left, left->down, up->right.  '\': right->down, down->right, left->up, up->left.
        const SLASH: [usize; 4] = [3, 2, 1, 0];
        const BACK: [usize; 4] = [1, 0, 3, 2];
        let (mut x, mut y, mut d, mut mirrored, mut sum) = (start.0 as i32, start.1 as i32, dir0, false, 0);
        while x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            match code[y as usize * w + x as usize] {
                0 => {
                    d = SLASH[d];
                    mirrored = true;
                }
                1 => {
                    d = BACK[d];
                    mirrored = true;
                }
                2 => sum += mirrored as u32,
                3 => sum += !mirrored as u32,
                _ => sum += 1,
            }
            x += D[d].0;
            y += D[d].1;
        }
        sum
    }

    fn all_clues(w: usize, h: usize, code: &[u8]) -> Vec<u32> {
        let mut v = Vec::new();
        v.extend((0..w).map(|x| trace_clue(w, h, code, (x, 0), 1)));
        v.extend((0..w).map(|x| trace_clue(w, h, code, (x, h - 1), 3)));
        v.extend((0..h).map(|y| trace_clue(w, h, code, (0, y), 0)));
        v.extend((0..h).map(|y| trace_clue(w, h, code, (w - 1, y), 2)));
        v
    }

    fn make(w: usize, h: usize, pct: usize, diff: &str, seed: &str) -> Decoded {
        decode(&generate("haunted", &format!("w={w},h={h},mirrors={pct},diff={diff}"), seed).unwrap()).unwrap()
    }

    #[test]
    fn clues_match_an_independent_trace() {
        for (w, h, pct) in [(4, 4, 30), (7, 5, 50), (10, 10, 10), (30, 20, 40)] {
            for seed in ["a", "b", "c"] {
                let (w, h, code, _) = make(w, h, pct, "easy", seed);
                assert_eq!(Topo::build(w, h, code.clone()).clue, all_clues(w, h, &code));
            }
        }
    }

    #[test]
    fn a_monster_seen_twice_counts_twice() {
        // The centre is passed from the right, from the top, from the bottom, and from the bottom via the mirror.
        let code = vec![2, 2, 2, 0, 3, 4, 2, 2, 2];
        let t = Topo::build(3, 3, code.clone());
        assert_eq!(t.clue, all_clues(3, 3, &code));
        assert_eq!(t.cell(4).len(), 4);
    }

    fn solutions(w: usize, h: usize, code: &[u8], given: &[bool]) -> usize {
        let clues = all_clues(w, h, code);
        let empties: Vec<usize> = (0..w * h).filter(|&i| code[i] >= 2 && !given[i]).collect();
        let mut trial = code.to_vec();
        let mut target = [0u32; 3];
        for &c in code {
            if c >= 2 {
                target[c as usize - 2] += 1;
            }
        }
        let total = 3usize.pow(empties.len() as u32);
        let mut found = 0;
        for mut k in 0..total {
            for &i in &empties {
                trial[i] = 2 + (k % 3) as u8;
                k /= 3;
            }
            let mut t = [0u32; 3];
            for &c in &trial {
                if c >= 2 {
                    t[c as usize - 2] += 1;
                }
            }
            if t == target && all_clues(w, h, &trial) == clues {
                found += 1;
            }
        }
        found
    }

    #[test]
    fn brute_force_agrees_with_uniqueness() {
        let mut checked = 0;
        for diff in ["easy", "hard"] {
            for (w, h) in [(3, 3), (4, 3), (4, 4), (5, 3), (5, 4)] {
                for seed in 0..6 {
                    let (w, h, code, given) = make(w, h, 40, diff, &format!("bf{seed}"));
                    let open = (0..w * h).filter(|&i| code[i] >= 2 && !given[i]).count();
                    assert!(open >= 1);
                    if open <= 11 {
                        assert_eq!(solutions(w, h, &code, &given), 1, "{w}x{h} {diff} seed {seed}");
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked >= 30, "only {checked} boards checked");
    }

    #[test]
    fn givens_are_few_and_prove_larger_boards() {
        for (w, h, diff) in [(7, 7, "easy"), (10, 10, "easy"), (10, 10, "hard"), (20, 15, "easy")] {
            let (_, _, code, given) = make(w, h, 30, diff, "g");
            let monsters = code.iter().filter(|&&c| c >= 2).count();
            let g = given.iter().filter(|g| **g).count();
            println!("{w}x{h} {diff}: {g} givens of {monsters} monsters");
            let t = Topo::build(w, h, code);
            assert!(solves(&t, &given, diff == "hard"));
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        for (w, h) in [(4, 4), (8, 6), (30, 20), (70, 50)] {
            let desc = generate("haunted", &format!("w={w},h={h}"), "play").unwrap();
            let (_, _, code, given) = decode(&desc).unwrap();
            let mut game = load("haunted", &desc).unwrap();
            assert!(!game.solved());
            let mut left = 0;
            for i in 0..w * h {
                if code[i] >= 2 && !given[i] {
                    left += 1;
                    game.set_tool(code[i] as usize - 2);
                    let (x, y) = ((i % w) as f32 + 1.5, (i / w) as f32 + 1.5);
                    game.input(&Input::Down { x, y, button: Button::Left });
                    game.input(&Input::Up { x, y, button: Button::Left });
                    // The last cell completes it, and not before.
                    assert_eq!(game.solved(), left == (0..w * h).filter(|&j| code[j] >= 2 && !given[j]).count());
                }
            }
            assert!(game.solved(), "{w}x{h}");
            assert!(game.status().starts_with("Ghosts "));
            // Clicking a placed monster with its own tool clears it again.
            let i = (0..w * h).find(|&i| code[i] >= 2 && !given[i]).unwrap();
            let (x, y) = ((i % w) as f32 + 1.5, (i / w) as f32 + 1.5);
            game.input(&Input::Down { x, y, button: Button::Left });
            game.input(&Input::Up { x, y, button: Button::Left });
            assert!(!game.solved());
            assert!(game.undo() && game.solved());
        }
    }

    #[test]
    fn any_answer_fitting_clues_wins_on_big_boards() {
        let (w, h) = (60, 40);
        let desc = generate("haunted", "w=60,h=40", "big").unwrap();
        let (_, _, code, _) = decode(&desc).unwrap();
        let t = Topo::build(w, h, code.clone());
        assert!(t.target.iter().all(|&c| c > 0));
        // Game with every monster placed as in the solution: solved.
        let mut game = load("haunted", &desc).unwrap();
        assert!(game.solve() && game.solved());
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        let mut checked = 0;
        for diff in ["easy", "hard"] {
            for pct in [10, 30, 50] {
                for (w, h) in [(3, 3), (4, 3), (4, 4), (5, 4), (6, 5)] {
                    for seed in 0..7 {
                        let params = format!("w={w},h={h},mirrors={pct},diff={diff},unique=on");
                        let desc = generate("haunted", &params, &format!("u{seed}")).unwrap();
                        let (w, h, code, given) = decode(&desc).unwrap();
                        if (0..w * h).filter(|&i| code[i] >= 2 && !given[i]).count() <= 11 {
                            assert_eq!(solutions(w, h, &code, &given), 1, "{params} u{seed}");
                            checked += 1;
                        }
                        // The large boards' choice of givens, on the same board.
                        let t = Topo::build(w, h, code.clone());
                        let given = peel(&t, &mut Rng::new(seed));
                        let open = (0..w * h).filter(|&i| code[i] >= 2 && !given[i]).count();
                        assert!(open >= 1);
                        if open <= 11 {
                            assert_eq!(solutions(w, h, &code, &given), 1, "peel {params} {seed}");
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked >= 200, "only {checked} boards checked");
    }

    #[test]
    fn large_unique_boards_are_proved() {
        for (w, h, pct) in [(61, 50, 30), (4, 1000, 10), (1000, 4, 50), (100, 100, 10), (100, 100, 50), (300, 200, 30)]
        {
            let params = format!("w={w},h={h},mirrors={pct},unique=on");
            let (desc, done) = crate::work::counted(|| generate("haunted", &params, "big").unwrap());
            crate::work::within(done, 40, w * h);
            let (_, _, code, given) = decode(&desc).unwrap();
            let monsters = code.iter().filter(|&&c| c >= 2).count();
            let shown = given.iter().filter(|g| **g).count();
            println!("{params}: {shown} given of {monsters}");
            assert!(shown < monsters && shown * 10 <= monsters * 8, "{params}: {shown} of {monsters}");
            let t = Topo::build(w, h, code);
            assert!(solves(&t, &given, false), "{params}");
        }
    }

    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in BEFORE {
            let hash = |params: &str| {
                let d = generate("haunted", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    const BEFORE: [(&str, &str, u32); 7] = [
        ("", "s1", 0xa4b18c79),
        ("w=7,h=7,diff=hard", "s2", 0x8fe4e9e9),
        ("w=20,h=15,mirrors=45", "s3", 0x52b90de3),
        ("w=60,h=50,diff=hard", "s4", 0xb15133a5),
        ("w=61,h=50", "s5", 0x75bda7bb),
        ("w=300,h=200", "s6", 0x8c95ce2b),
        ("w=3,h=1000,mirrors=10", "s7", 0x0a9b55ee),
    ];

    #[test]
    fn largest_board_generates_quickly() {
        let (mut game, done) = crate::work::counted(|| {
            let desc = generate("haunted", "w=300,h=200", "huge").unwrap();
            load("haunted", &desc).unwrap()
        });
        crate::work::within(done, 15, 300 * 200);
        assert!(!game.solved() && game.solve() && game.solved());
    }
}
