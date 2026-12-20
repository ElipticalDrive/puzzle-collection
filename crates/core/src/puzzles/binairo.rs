//! Binairo: fill the grid with two colours so that no three cells in a row
//! or column running together share a colour and every line holds as many
//! of one colour as of the other. With the `unique` option no two rows and
//! no two columns are alike.
//!
//! Generation. Small grids are searched cell by cell with backtracking.
//! Large grids are tiled from small valid blocks (6 to 10 cells a side)
//! whose rows and columns start and end with two different colours, so any
//! blocks side by side or one above the other join without a triple and the
//! balance of every line is the sum of balanced pieces; the blocks come
//! from a pool made by the same search. Clues: up to `PRUNE_MAX` cells they
//! are removed one by one while a solver still finishes (easy: pairs, gaps,
//! used-up colour, and with `unique` the "this would copy another line"
//! rule; hard: also a look-ahead on a line and a bounded search that proves
//! the solution unique). Above that, 40% of the cells are revealed and the
//! easy solver adds cells where it stalls, in time linear in the cells.
//!
//! The game keeps counters (empty cells, triples, over-full lines) updated
//! from the cells a move touches; the "no two lines alike" check runs only
//! when everything else is right and is cached until the next move.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};
use std::cell::Cell;

pub struct Binairo;

const MAX_SIDE: usize = 2000;
/// Up to this many cells the whole grid is searched directly.
const DIRECT_MAX: usize = 196;
/// Up to this many cells clues are removed one at a time.
const PRUNE_MAX: usize = 8000;
/// Up to this many cells "hard" proves uniqueness with search.
const HARD_MAX: usize = 576;
const POOL: usize = 64;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 8),
    ParamSpec::choice("unique", "All lines different", &["off", "on"], 0),
    ParamSpec::choice("diff", "Difficulty", &["easy", "hard"], 0),
];

/// A side as it is made: every line holds as many of one symbol as of the other.
fn even(v: usize) -> usize {
    ((v + 1) & !1).min(MAX_SIDE)
}

/// Whether a board of `n` cells asked for as hard is made so.
fn made_hard(n: usize, hard: bool) -> bool {
    hard && n <= HARD_MAX
}

impl Puzzle for Binairo {
    fn id(&self) -> &'static str {
        "binairo"
    }
    fn name(&self) -> &'static str {
        "Binairo"
    }
    fn blurb(&self) -> &'static str {
        "Fill the grid with two colours: no three alike in a row, and every line has as many of each."
    }
    fn help(&self) -> &'static str {
        "Left click a cell to cycle empty, first colour, second colour; right click cycles the other way; drag \
         to paint the state the first cell took. Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. Fixed cells (with a dot) cannot change. No three cells in a \
         row or column may share a colour, and every row and column holds as many of each colour. With \
         \"All lines different\" no two rows and no two columns may be alike. Mistakes (triples, a colour used \
         too often in a line) are shown in red. Sizes are made even. Up to about 8000 cells (90x90) the clues are chosen so \
         that exactly one solution follows by reasoning (hard, up to 24x24, may need a few guesses); larger \
         boards give about 45% of the cells, enough for reasoning with pairs, gaps and counts alone."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6,unique=off,diff=easy"),
            ("8×8", "w=8,h=8,unique=off,diff=easy"),
            ("8×8 all lines different", "w=8,h=8,unique=on,diff=easy"),
            ("10×10", "w=10,h=10,unique=off,diff=easy"),
            ("10×10 hard", "w=10,h=10,unique=off,diff=hard"),
            ("14×14", "w=14,h=14,unique=off,diff=easy"),
            ("20×20", "w=20,h=20,unique=off,diff=easy"),
            ("50×40", "w=50,h=40,unique=off,diff=easy"),
            ("300×200", "w=300,h=200,unique=off,diff=easy"),
            ("2000×1400", "w=2000,h=1400,unique=off,diff=easy"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("w", even(p.usize("w")) as i64);
        p.set("h", even(p.usize("h")) as i64);
        p.set("diff", made_hard(p.usize("w") * p.usize("h"), p.get("diff") == 1) as i64);
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (even(p.usize("w")), even(p.usize("h")));
        let unique = p.get("unique") == 1;
        let hard = p.get("diff") == 1;
        let sol = make_solution(w, h, unique, rng)?;
        let given = make_givens(w, h, &sol, unique, hard, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.u8(unique as u8);
        let bits: Vec<u8> = sol.iter().map(|&v| v - 1).collect();
        out.bytes(&pack(&bits));
        out.bytes(&pack(&given));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(BinairoGame::parse(desc)?))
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

/// Do two rows, or two columns, of a full `w`×`h` grid agree?
fn dup_lines(g: &[u8], w: usize, h: usize) -> bool {
    for o in 0..2 {
        let (nl, len, ls, st) = if o == 0 { (h, w, w, 1) } else { (w, h, 1, w) };
        let mut keys: Vec<(u64, u32)> = (0..nl)
            .map(|k| {
                let mut x = 0xCBF2_9CE4_8422_2325u64;
                for t in 0..len {
                    x = (x ^ g[k * ls + t * st] as u64).wrapping_mul(0x0000_0100_0000_01B3);
                }
                (x, k as u32)
            })
            .collect();
        keys.sort_unstable();
        for p in keys.windows(2) {
            if p[0].0 == p[1].0 {
                let (a, b) = (p[0].1 as usize, p[1].1 as usize);
                if (0..len).all(|t| g[a * ls + t * st] == g[b * ls + t * st]) {
                    return true;
                }
            }
        }
    }
    false
}

/// Is a full grid of 1s and 2s a valid solution?
fn solution_ok(g: &[u8], w: usize, h: usize, unique: bool) -> bool {
    if g.iter().any(|&v| v == 0 || v > 2) {
        return false;
    }
    for y in 0..h {
        let ones = (0..w).filter(|&x| g[y * w + x] == 1).count();
        if ones * 2 != w {
            return false;
        }
    }
    for x in 0..w {
        let ones = (0..h).filter(|&y| g[y * w + x] == 1).count();
        if ones * 2 != h {
            return false;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let a = y * w + x;
            if x + 2 < w && g[a] == g[a + 1] && g[a] == g[a + 2] {
                return false;
            }
            if y + 2 < h && g[a] == g[a + w] && g[a] == g[a + 2 * w] {
                return false;
            }
        }
    }
    !(unique && dup_lines(g, w, h))
}

/// Number of balanced rows of length `n` without three alike (small `n`).
#[allow(clippy::needless_range_loop)]
fn count_rows(n: usize) -> u64 {
    // dp[ones][last][run-1]
    let mut dp = vec![[[0u64; 2]; 2]; n + 1];
    dp[1][0][0] = 1;
    dp[0][1][0] = 1;
    for _ in 1..n {
        let mut nx = vec![[[0u64; 2]; 2]; n + 1];
        for ones in 0..=n {
            for last in 0..2 {
                for run in 0..2 {
                    let c = dp[ones][last][run];
                    if c == 0 {
                        continue;
                    }
                    for v in 0..2 {
                        let (r, ok) = if v == last { (run + 1, run == 0) } else { (0, true) };
                        let o = ones + v;
                        if ok && o <= n {
                            nx[o][v][r] += c;
                        }
                    }
                }
            }
        }
        dp = nx;
    }
    (0..2).flat_map(|l| (0..2).map(move |r| (l, r))).map(|(l, r)| dp[n / 2][l][r]).sum()
}

// ---------------------------------------------------------------------
// Making a full grid

/// Search a `bw`×`bh` block cell by cell, in reading order. With `need_x`
/// (`need_y`) the first two and the last two cells of every row (column)
/// differ. With `distinct` rows (and at the end columns) are all different.
/// Values are 1 and 2. `None` when the node budget runs out.
fn dfs_block(
    bw: usize,
    bh: usize,
    need_x: bool,
    need_y: bool,
    distinct: bool,
    rng: &mut Rng,
    max_nodes: usize,
) -> Option<Vec<u8>> {
    let n = bw * bh;
    let (hw, hh) = ((bw / 2) as u32, (bh / 2) as u32);
    let mut g = vec![0u8; n];
    let mut rc = vec![[0u32; 3]; bh];
    let mut cc = vec![[0u32; 3]; bw];
    let mut tried = vec![0u8; n];
    let mut pref = vec![0u8; n];
    let mut i = 0usize;
    let mut nodes = 0usize;
    loop {
        crate::work::tick(1);
        if i == n {
            if !distinct || !dup_lines(&g, bw, bh) {
                return Some(g);
            }
            i -= 1;
            let (x, y, v) = (i % bw, i / bw, g[i] as usize);
            rc[y][v] -= 1;
            cc[x][v] -= 1;
            g[i] = 0;
            continue;
        }
        nodes += 1;
        if nodes > max_nodes {
            return None;
        }
        let (x, y) = (i % bw, i / bw);
        if tried[i] == 0 {
            pref[i] = 1 + rng.below(2) as u8;
        }
        let mut chosen = 0u8;
        for v in [pref[i], 3 - pref[i]] {
            if tried[i] & (1 << v) != 0 {
                continue;
            }
            let vi = v as usize;
            if x >= 2 && g[i - 1] == v && g[i - 2] == v {
                continue;
            }
            if y >= 2 && g[i - bw] == v && g[i - 2 * bw] == v {
                continue;
            }
            if rc[y][vi] >= hw || cc[x][vi] >= hh {
                continue;
            }
            if need_x && (x == 1 || x == bw - 1) && g[i - 1] == v {
                continue;
            }
            if need_y && (y == 1 || y == bh - 1) && g[i - bw] == v {
                continue;
            }
            // Each colour must still be able to reach half of the line.
            let (rem_r, rem_c) = ((bw - 1 - x) as u32, (bh - 1 - y) as u32);
            if (1..=2usize).any(|u| {
                let add = (u == vi) as u32;
                rc[y][u] + add + rem_r < hw || cc[x][u] + add + rem_c < hh
            }) {
                continue;
            }
            if distinct && x == bw - 1 {
                let row = &g[y * bw..y * bw + bw - 1];
                if (0..y).any(|yy| &g[yy * bw..yy * bw + bw - 1] == row && g[yy * bw + bw - 1] == v) {
                    continue;
                }
            }
            chosen = v;
            break;
        }
        if chosen == 0 {
            tried[i] = 0;
            if i == 0 {
                return None;
            }
            i -= 1;
            let (x, y, v) = (i % bw, i / bw, g[i] as usize);
            rc[y][v] -= 1;
            cc[x][v] -= 1;
            g[i] = 0;
        } else {
            tried[i] |= 1 << chosen;
            g[i] = chosen;
            rc[y][chosen as usize] += 1;
            cc[x][chosen as usize] += 1;
            i += 1;
        }
    }
}

/// Even chunk sizes (6 to 10, or the whole `n` when it is at most 10).
fn chunks(n: usize) -> Vec<usize> {
    if n <= 10 {
        return vec![n];
    }
    let k = n.div_ceil(10);
    let (base, rem) = (n / 2 / k, n / 2 % k);
    (0..k).map(|j| 2 * (base + (j < rem) as usize)).collect()
}

type Pool = ((usize, usize), Vec<Vec<u8>>);

fn tiled(w: usize, h: usize, rng: &mut Rng) -> Option<Vec<u8>> {
    let (cx, cy) = (chunks(w), chunks(h));
    let (need_x, need_y) = (cx.len() > 1, cy.len() > 1);
    let mut pools: Vec<Pool> = Vec::new();
    for &bw in &cx {
        for &bh in &cy {
            if pools.iter().any(|(k, _)| *k == (bw, bh)) {
                continue;
            }
            let mut blocks = Vec::new();
            let mut fails = 0;
            while blocks.len() < POOL {
                match dfs_block(bw, bh, need_x, need_y, false, rng, 20_000) {
                    Some(b) => blocks.push(b),
                    None => {
                        fails += 1;
                        if fails > 200 {
                            return None;
                        }
                    }
                }
            }
            pools.push(((bw, bh), blocks));
        }
    }
    let mut g = vec![0u8; w * h];
    let mut y0 = 0;
    for &bh in &cy {
        let mut x0 = 0;
        for &bw in &cx {
            let pool = &pools.iter().find(|(k, _)| *k == (bw, bh)).unwrap().1;
            let b = &pool[rng.below(pool.len())];
            for r in 0..bh {
                let at = (y0 + r) * w + x0;
                g[at..at + bw].copy_from_slice(&b[r * bw..(r + 1) * bw]);
            }
            x0 += bw;
        }
        y0 += bh;
    }
    Some(g)
}

fn make_solution(w: usize, h: usize, unique: bool, rng: &mut Rng) -> Result<Vec<u8>, String> {
    if unique && ((w <= 30 && count_rows(w) < h as u64) || (h <= 30 && count_rows(h) < w as u64)) {
        return Err(
            "a grid this shape has too few different lines; make it squarer or turn off 'All lines different'".into()
        );
    }
    for _ in 0..60 {
        let g =
            if w * h <= DIRECT_MAX { dfs_block(w, h, false, false, unique, rng, 400_000) } else { tiled(w, h, rng) };
        if let Some(g) = g.filter(|g| !unique || !dup_lines(g, w, h)) {
            return Ok(g);
        }
    }
    Err("no grid found for these settings; try other sizes".into())
}

// ---------------------------------------------------------------------
// The solver (also the generator's judge of clues)

#[derive(Clone)]
struct Solver {
    w: usize,
    h: usize,
    hw: u32,
    hh: u32,
    g: Vec<u8>,
    /// Per row / column: cells in state 0 (empty), 1, 2.
    rc: Vec<[u32; 3]>,
    cc: Vec<[u32; 3]>,
    left: usize,
    stack: Vec<u32>,
    ok: bool,
}

/// Line-local consequences of putting `v` at `t`: false on a contradiction.
fn line_trial(ln: &mut [u8], half: u32, t: usize, v: u8) -> bool {
    ln[t] = v;
    loop {
        crate::work::tick(ln.len());
        let mut changed = false;
        for a in 0..ln.len().saturating_sub(2) {
            let (p, q, r) = (ln[a], ln[a + 1], ln[a + 2]);
            if p != 0 && p == q && q == r {
                return false;
            }
            if p != 0 && p == q && r == 0 {
                ln[a + 2] = 3 - p;
                changed = true;
            } else if q != 0 && q == r && p == 0 {
                ln[a] = 3 - q;
                changed = true;
            } else if p != 0 && p == r && q == 0 {
                ln[a + 1] = 3 - p;
                changed = true;
            }
        }
        let c1 = ln.iter().filter(|&&b| b == 1).count() as u32;
        let c2 = ln.iter().filter(|&&b| b == 2).count() as u32;
        if c1 > half || c2 > half {
            return false;
        }
        for (c, fill) in [(c1, 2u8), (c2, 1u8)] {
            if c == half {
                for b in ln.iter_mut().filter(|b| **b == 0) {
                    *b = fill;
                    changed = true;
                }
            }
        }
        if !changed {
            return true;
        }
    }
}

impl Solver {
    fn new(w: usize, h: usize) -> Solver {
        Solver {
            w,
            h,
            hw: (w / 2) as u32,
            hh: (h / 2) as u32,
            g: vec![0; w * h],
            rc: vec![[w as u32, 0, 0]; h],
            cc: vec![[h as u32, 0, 0]; w],
            left: w * h,
            stack: Vec::new(),
            ok: true,
        }
    }

    fn set(&mut self, i: usize, v: u8) {
        if !self.ok {
            return;
        }
        let cur = self.g[i];
        if cur == v {
            return;
        }
        if cur != 0 {
            self.ok = false;
            return;
        }
        let (x, y) = (i % self.w, i / self.w);
        self.g[i] = v;
        let vi = v as usize;
        self.rc[y][0] -= 1;
        self.rc[y][vi] += 1;
        self.cc[x][0] -= 1;
        self.cc[x][vi] += 1;
        self.left -= 1;
        if self.rc[y][vi] > self.hw || self.cc[x][vi] > self.hh {
            self.ok = false;
        }
        self.stack.push(i as u32);
    }

    fn window(&mut self, a: usize, step: usize) {
        let (p, q, r) = (self.g[a], self.g[a + step], self.g[a + 2 * step]);
        if p != 0 && p == q && q == r {
            self.ok = false;
        } else if p != 0 && p == q && r == 0 {
            self.set(a + 2 * step, 3 - p);
        } else if q != 0 && q == r && p == 0 {
            self.set(a, 3 - q);
        } else if p != 0 && p == r && q == 0 {
            self.set(a + step, 3 - p);
        }
    }

    fn visit(&mut self, i: usize) {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        let v = self.g[i];
        crate::work::tick(1);
        for s in x.saturating_sub(2)..=x {
            if s + 2 < w {
                self.window(y * w + s, 1);
            }
        }
        for s in y.saturating_sub(2)..=y {
            if s + 2 < h {
                self.window(s * w + x, w);
            }
        }
        let vi = v as usize;
        if self.rc[y][vi] == self.hw && self.rc[y][0] > 0 {
            for xx in 0..w {
                crate::work::tick(1);
                if self.g[y * w + xx] == 0 {
                    self.set(y * w + xx, 3 - v);
                }
            }
        }
        if self.cc[x][vi] == self.hh && self.cc[x][0] > 0 {
            for yy in 0..h {
                crate::work::tick(1);
                if self.g[yy * w + x] == 0 {
                    self.set(yy * w + x, 3 - v);
                }
            }
        }
    }

    fn propagate(&mut self) {
        while self.ok {
            let Some(i) = self.stack.pop() else { break };
            self.visit(i as usize);
        }
        if !self.ok {
            self.stack.clear();
        }
    }

    fn lcount(&self, o: usize, k: usize) -> [u32; 3] {
        if o == 0 { self.rc[k] } else { self.cc[k] }
    }

    /// With all lines different: a full line equal to another full line is
    /// a contradiction; a line with two empty cells that could be filled
    /// two ways loses the way that copies a full line.
    fn unique_rule(&mut self) -> bool {
        let (w, h) = (self.w, self.h);
        let mut changed = false;
        for o in 0..2 {
            let (nl, len, ls, st, half) = if o == 0 { (h, w, w, 1, self.hw) } else { (w, h, 1, w, self.hh) };
            for k in 0..nl {
                let c = self.lcount(o, k);
                if c[0] == 0 {
                    for k2 in k + 1..nl {
                        if self.lcount(o, k2)[0] == 0
                            && (0..len).all(|t| self.g[k * ls + t * st] == self.g[k2 * ls + t * st])
                        {
                            self.ok = false;
                            return false;
                        }
                    }
                } else if c[0] == 2 && c[1] < half && c[2] < half && half - c[1] == 1 && half - c[2] == 1 {
                    let mut e = [0usize; 2];
                    let mut m = 0;
                    for t in 0..len {
                        if self.g[k * ls + t * st] == 0 {
                            e[m] = t;
                            m += 1;
                        }
                    }
                    let mut bad = [false; 2];
                    for k2 in 0..nl {
                        if k2 == k || self.lcount(o, k2)[0] != 0 {
                            continue;
                        }
                        let same = (0..len)
                            .all(|t| t == e[0] || t == e[1] || self.g[k * ls + t * st] == self.g[k2 * ls + t * st]);
                        if same {
                            let a = self.g[k2 * ls + e[0] * st];
                            let b = self.g[k2 * ls + e[1] * st];
                            if a == 1 && b == 2 {
                                bad[0] = true;
                            } else if a == 2 && b == 1 {
                                bad[1] = true;
                            }
                        }
                    }
                    if bad[0] && bad[1] {
                        self.ok = false;
                        return false;
                    }
                    if bad[0] || bad[1] {
                        let (a, b) = if bad[0] { (2, 1) } else { (1, 2) };
                        self.set(k * ls + e[0] * st, a);
                        self.set(k * ls + e[1] * st, b);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Try each colour in each empty cell of each line, with the line's own
    /// rules; a colour that leads to a contradiction is ruled out.
    fn lookahead(&mut self) -> bool {
        let (w, h) = (self.w, self.h);
        let mut changed = false;
        for o in 0..2 {
            let (nl, len, ls, st, half) = if o == 0 { (h, w, w, 1, self.hw) } else { (w, h, 1, w, self.hh) };
            for k in 0..nl {
                if self.lcount(o, k)[0] == 0 {
                    continue;
                }
                let mut ln: Vec<u8> = (0..len).map(|t| self.g[k * ls + t * st]).collect();
                for t in 0..len {
                    if ln[t] != 0 {
                        continue;
                    }
                    for v in 1..=2u8 {
                        let mut trial = ln.clone();
                        if !line_trial(&mut trial, half, t, v) {
                            self.set(k * ls + t * st, 3 - v);
                            ln[t] = 3 - v;
                            changed = true;
                            break;
                        }
                    }
                }
                if !self.ok {
                    return false;
                }
            }
        }
        changed
    }

    fn run(&mut self, hard: bool, unique: bool) {
        loop {
            self.propagate();
            if !self.ok {
                return;
            }
            let mut changed = unique && self.unique_rule();
            if !changed && hard && self.ok {
                changed = self.lookahead();
            }
            if !changed || !self.ok {
                self.propagate();
                return;
            }
        }
    }
}

/// Number of solutions (at most 2) of the position, `None` when the search
/// budget ran out.
fn count_solutions(mut s: Solver, unique: bool, budget: &mut usize) -> Option<u32> {
    s.run(true, unique);
    if !s.ok {
        return Some(0);
    }
    if s.left == 0 {
        return Some(1);
    }
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    // Branch on the first empty cell of the line with the fewest empty cells.
    let mut best = (u32::MAX, 0usize, 0usize);
    for (o, lines) in [(0usize, &s.rc), (1usize, &s.cc)] {
        for (k, c) in lines.iter().enumerate() {
            if c[0] > 0 && c[0] < best.0 {
                best = (c[0], o, k);
            }
        }
    }
    let (_, o, k) = best;
    let cell = if o == 0 {
        (0..s.w).map(|t| k * s.w + t).find(|&i| s.g[i] == 0)
    } else {
        (0..s.h).map(|t| t * s.w + k).find(|&i| s.g[i] == 0)
    }
    .expect("line with an empty cell");
    let mut total = 0;
    for v in 1..=2u8 {
        let mut t = s.clone();
        t.set(cell, v);
        total += count_solutions(t, unique, budget)?;
        if total >= 2 {
            return Some(2);
        }
    }
    Some(total)
}

/// Do the clues in `given` force the solution `sol`?
fn forces(w: usize, h: usize, sol: &[u8], given: &[u8], unique: bool, hard: bool) -> bool {
    let mut s = Solver::new(w, h);
    for (i, &g) in given.iter().enumerate() {
        if g != 0 {
            s.set(i, sol[i]);
        }
    }
    if hard {
        let mut budget = 300;
        count_solutions(s, unique, &mut budget) == Some(1)
    } else {
        s.run(false, unique);
        s.ok && s.left == 0
    }
}

fn make_givens(w: usize, h: usize, sol: &[u8], unique: bool, hard: bool, rng: &mut Rng) -> Vec<u8> {
    let n = w * h;
    if n <= PRUNE_MAX {
        let hard = made_hard(n, hard);
        let mut given = vec![1u8; n];
        let mut order: Vec<u32> = (0..n as u32).collect();
        rng.shuffle(&mut order);
        for &c in &order {
            given[c as usize] = 0;
            if !forces(w, h, sol, &given, unique, hard) {
                given[c as usize] = 1;
            }
        }
        return given;
    }
    // Reveal 40% of the cells, then cells where easy reasoning stalls.
    let mut given = vec![0u8; n];
    let mut s = Solver::new(w, h);
    for i in 0..n {
        if rng.below(100) < 40 {
            given[i] = 1;
            s.set(i, sol[i]);
        }
    }
    s.propagate();
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    for &c in &order {
        if s.left == 0 {
            break;
        }
        let c = c as usize;
        if s.g[c] == 0 {
            given[c] = 1;
            s.set(c, sol[c]);
            s.propagate();
        }
    }
    given
}

// ---------------------------------------------------------------------
// The game

#[derive(Debug)]
pub enum BinairoMove {
    /// Set one cell (0 empty, 1 and 2 the colours).
    Set(u32, u8),
    /// Replace the whole board (Solve).
    All(Vec<u8>),
}

struct BinairoGame {
    w: usize,
    h: usize,
    unique: bool,
    sol: Vec<u8>,
    given: Vec<u8>,
    cur: Vec<u8>,
    rc: Vec<[u32; 3]>,
    cc: Vec<[u32; 3]>,
    empty: usize,
    triples: usize,
    over: usize,
    version: u64,
    dup: Cell<Option<(u64, bool)>>,
    paint: Option<u8>,
    cursor: Cursor,
}

impl BinairoGame {
    fn new(w: usize, h: usize, unique: bool, sol: Vec<u8>, given: Vec<u8>) -> BinairoGame {
        let cur = (0..w * h).map(|i| if given[i] != 0 { sol[i] } else { 0 }).collect();
        let mut g = BinairoGame {
            w,
            h,
            unique,
            sol,
            given,
            cur,
            rc: Vec::new(),
            cc: Vec::new(),
            empty: 0,
            triples: 0,
            over: 0,
            version: 0,
            dup: Cell::new(None),
            paint: None,
            cursor: Cursor::new(w, h),
        };
        g.recount();
        g
    }

    fn parse(desc: &[u8]) -> Result<BinairoGame, String> {
        let corrupt = || "puzzle description is corrupt".to_string();
        let mut r = Reader::new(desc);
        let w = r.range(4, MAX_SIDE)?;
        let h = r.range(4, MAX_SIDE)?;
        if w % 2 != 0 || h % 2 != 0 {
            return Err(corrupt());
        }
        let unique = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(corrupt()),
        };
        let n = w * h;
        let sol: Vec<u8> = unpack(r.take(n.div_ceil(8))?, n).into_iter().map(|b| b + 1).collect();
        let given = unpack(r.take(n.div_ceil(8))?, n);
        if !solution_ok(&sol, w, h, unique) {
            return Err(corrupt());
        }
        Ok(BinairoGame::new(w, h, unique, sol, given))
    }

    fn tri_at(&self, x: usize, y: usize) -> usize {
        let (w, h, g) = (self.w, self.h, &self.cur);
        let mut n = 0;
        for s in x.saturating_sub(2)..=x {
            if s + 2 < w {
                let a = y * w + s;
                n += (g[a] != 0 && g[a] == g[a + 1] && g[a] == g[a + 2]) as usize;
            }
        }
        for s in y.saturating_sub(2)..=y {
            if s + 2 < h {
                let a = s * w + x;
                n += (g[a] != 0 && g[a] == g[a + w] && g[a] == g[a + 2 * w]) as usize;
            }
        }
        n
    }

    fn row_over(&self, y: usize) -> bool {
        self.rc[y][1] > self.w as u32 / 2 || self.rc[y][2] > self.w as u32 / 2
    }

    fn col_over(&self, x: usize) -> bool {
        self.cc[x][1] > self.h as u32 / 2 || self.cc[x][2] > self.h as u32 / 2
    }

    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        self.rc = vec![[0; 3]; h];
        self.cc = vec![[0; 3]; w];
        self.empty = 0;
        for y in 0..h {
            for x in 0..w {
                let v = self.cur[y * w + x] as usize;
                self.rc[y][v] += 1;
                self.cc[x][v] += 1;
                self.empty += (v == 0) as usize;
            }
        }
        self.over = (0..h).filter(|&y| self.row_over(y)).count() + (0..w).filter(|&x| self.col_over(x)).count();
        let g = &self.cur;
        let mut t = 0;
        for y in 0..h {
            for x in 0..w {
                let a = y * w + x;
                t += (g[a] != 0 && x + 2 < w && g[a] == g[a + 1] && g[a] == g[a + 2]) as usize;
                t += (g[a] != 0 && y + 2 < h && g[a] == g[a + w] && g[a] == g[a + 2 * w]) as usize;
            }
        }
        self.triples = t;
        self.version += 1;
    }

    /// A cell breaking a rule: part of a triple, or of a colour used too
    /// often in its row or column.
    fn bad(&self, x: usize, y: usize) -> bool {
        let v = self.cur[y * self.w + x] as usize;
        v != 0 && (self.rc[y][v] > self.w as u32 / 2 || self.cc[x][v] > self.h as u32 / 2 || self.tri_at(x, y) > 0)
    }

    fn lines_alike(&self) -> bool {
        if let Some((_, r)) = self.dup.get().filter(|(ver, _)| *ver == self.version) {
            return r;
        }
        let r = dup_lines(&self.cur, self.w, self.h);
        self.dup.set(Some((self.version, r)));
        r
    }

    fn rules_hold(&self) -> bool {
        self.empty == 0 && self.triples == 0 && self.over == 0
    }

    fn click(&self, i: usize, button: Button) -> Act<BinairoMove> {
        let by = match button {
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => return Act::None,
        };
        if self.given[i] != 0 {
            return Act::None;
        }
        Act::Move(BinairoMove::Set(i as u32, (self.cur[i] + by) % 3))
    }

    fn flat(&self, t: &Theme, x: usize, y: usize, check: bool) -> u32 {
        match self.cur[y * self.w + x] {
            0 => t.cell,
            v => {
                if check && self.bad(x, y) {
                    t.err
                } else {
                    PALETTE[if v == 1 { 1 } else { 3 }]
                }
            }
        }
    }
}

impl Rules for BinairoGame {
    type Move = BinairoMove;

    /// The first and last cell of its colour in a line that has too many.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let i = y * w + x;
        if x >= w || y >= h || self.cur[i] == 0 {
            return Vec::new();
        }
        let v = self.cur[i];
        let half = |line: u32, side: usize| line > side as u32 / 2;
        let row = half(self.rc[y][v as usize], w).then(|| (0..w).map(|k| y * w + k));
        let col = half(self.cc[x][v as usize], h).then(|| (0..h).map(|k| k * w + x));
        let is = |j: &usize| self.cur[*j] == v;
        let ends = [
            row.clone().and_then(|mut r| r.find(is)),
            row.and_then(|mut r| r.rfind(is)),
            col.clone().and_then(|mut c| c.find(is)),
            col.and_then(|mut c| c.rfind(is)),
        ];
        let cells = ends.into_iter().flatten();
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &BinairoMove) -> Option<String> {
        let BinairoMove::Set(i, v) = *mv else { return None };
        let (r, c) = (i as usize / self.w + 1, i as usize % self.w + 1);
        Some(if v == 0 { format!("r{r}c{c} cleared") } else { format!("r{r}c{c} colour {v}") })
    }

    fn input(&mut self, input: &Input) -> Act<BinairoMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                self.paint = None;
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                if let Act::Move(BinairoMove::Set(_, s)) = act {
                    self.paint = Some(s);
                }
                act.or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, .. } => {
                let (Some(p), Some(i)) = (self.paint, cell_at(x, y, self.w, self.h)) else { return Act::None };
                if self.given[i] != 0 || self.cur[i] == p {
                    return Act::None;
                }
                Act::Move(BinairoMove::Set(i as u32, p))
            }
            Input::Up { .. } => {
                self.paint = None;
                Act::None
            }
        }
    }

    fn apply(&mut self, mv: BinairoMove) -> BinairoMove {
        match mv {
            BinairoMove::Set(c, s) => {
                let i = c as usize;
                let old = self.cur[i];
                if old == s || self.given[i] != 0 {
                    return BinairoMove::Set(c, old);
                }
                let (x, y) = (i % self.w, i / self.w);
                let before = self.tri_at(x, y);
                let over_before = self.row_over(y) as usize + self.col_over(x) as usize;
                for (lines, k) in [(&mut self.rc, y), (&mut self.cc, x)] {
                    lines[k][old as usize] -= 1;
                    lines[k][s as usize] += 1;
                }
                self.empty = self.empty + (s == 0) as usize - (old == 0) as usize;
                self.cur[i] = s;
                self.triples = self.triples + self.tri_at(x, y) - before;
                self.over = self.over + self.row_over(y) as usize + self.col_over(x) as usize - over_before;
                self.version += 1;
                BinairoMove::Set(c, old)
            }
            BinairoMove::All(v) => {
                let old = std::mem::replace(&mut self.cur, v);
                self.recount();
                BinairoMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.rules_hold() && !(self.unique && self.lines_alike())
    }

    fn solve_move(&self) -> BinairoMove {
        BinairoMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<BinairoMove>> {
        crate::game::cell_steps(&self.cur, |i, _| self.sol[i], |i, v| BinairoMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        if self.empty > 0 {
            format!("{} cell{} empty.", self.empty, if self.empty == 1 { "" } else { "s" })
        } else if self.solved() {
            "Solved.".to_string()
        } else if self.rules_hold() {
            "Two rows or two columns are alike.".to_string()
        } else {
            "0 cells empty; the red cells break a rule.".to_string()
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let detail = s == 1 && v.scale >= 10.0;
        for y in (y0..y1).step_by(s) {
            if detail {
                for x in x0..x1 {
                    let (fx, fy) = (x as f32, y as f32);
                    let st = self.cur[y * w + x];
                    let given = self.given[y * w + x] != 0;
                    let bad = self.bad(x, y);
                    let base = if bad {
                        t.err_bg
                    } else if given {
                        t.given
                    } else {
                        t.cell
                    };
                    c.rect(fx, fy, 1.0, 1.0, base);
                    if st != 0 {
                        c.rect(fx + 0.1, fy + 0.1, 0.8, 0.8, PALETTE[if st == 1 { 1 } else { 3 }]);
                        if given {
                            c.disc(fx + 0.5, fy + 0.5, 0.12, t.ink);
                        }
                        if bad {
                            c.ring(fx + 0.5, fy + 0.5, 0.36, 0.08, t.err);
                        }
                    }
                }
            } else {
                let mut x = x0;
                while x < x1 {
                    let k = self.flat(t, x, y, s == 1);
                    let start = x;
                    x += s;
                    while x < x1 && self.flat(t, x, y, s == 1) == k {
                        x += s;
                    }
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, k);
                }
            }
        }
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
        } else {
            c.frame(t, w, h);
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "binairo",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=6,h=8", 0xc236ade4f3e7e6d8), ("w=10,h=10,unique=on", 0xfa8880baf29e5235)],
            // A text over the cap and what is shown for it.
            &[("w=7,h=9", "w=8,h=10"), ("w=9,h=9,unique=on", "w=10,h=10,unique=on")],
        );
    }

    /// Count the grids (at most 2) that fit the clues, by plain backtracking
    /// over whole rows. Independent of the solver.
    fn brute(w: usize, h: usize, unique: bool, sol: &[u8], given: &[u8]) -> usize {
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for m in 0u32..(1 << w) {
            let r: Vec<u8> = (0..w).map(|x| ((m >> x) & 1) as u8 + 1).collect();
            let ones = r.iter().filter(|&&v| v == 1).count();
            if ones * 2 == w && !(0..w.saturating_sub(2)).any(|x| r[x] == r[x + 1] && r[x] == r[x + 2]) {
                rows.push(r);
            }
        }
        let mut found = 0;
        let mut pick: Vec<usize> = Vec::new();
        #[allow(clippy::too_many_arguments)]
        fn go(
            w: usize,
            h: usize,
            unique: bool,
            rows: &[Vec<u8>],
            sol: &[u8],
            given: &[u8],
            pick: &mut Vec<usize>,
            found: &mut usize,
        ) {
            let y = pick.len();
            if y == h {
                let g: Vec<u8> = pick.iter().flat_map(|&r| rows[r].clone()).collect();
                if solution_ok(&g, w, h, unique) {
                    *found += 1;
                }
                return;
            }
            for (ri, r) in rows.iter().enumerate() {
                if *found >= 2 {
                    return;
                }
                if (0..w).any(|x| given[y * w + x] != 0 && sol[y * w + x] != r[x]) {
                    continue;
                }
                if y >= 2 && (0..w).any(|x| rows[pick[y - 1]][x] == r[x] && rows[pick[y - 2]][x] == r[x]) {
                    continue;
                }
                if unique && pick.contains(&ri) {
                    continue;
                }
                pick.push(ri);
                go(w, h, unique, rows, sol, given, pick, found);
                pick.pop();
            }
        }
        go(w, h, unique, &rows, sol, given, &mut pick, &mut found);
        found
    }

    fn parts(desc: &[u8]) -> BinairoGame {
        BinairoGame::parse(desc).unwrap()
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (params, seed) in [
            ("w=4,h=4", "a"),
            ("w=6,h=10", "b"),
            ("w=8,h=8,unique=on", "c"),
            ("w=14,h=14", "d"),
            ("w=20,h=20,diff=hard", "e"),
            ("w=24,h=40,unique=on", "f"),
            ("w=300,h=200", "g"),
            ("w=4,h=100", "h"),
            ("w=7,h=9", "i"),
        ] {
            let desc = generate("binairo", params, seed).unwrap();
            let g = parts(&desc);
            assert!(solution_ok(&g.sol, g.w, g.h, g.unique), "{params}");
            assert!(g.empty > 0, "{params} starts solved");
        }
    }

    #[test]
    fn small_boards_have_exactly_one_solution() {
        for (w, h) in [(4, 4), (4, 6), (6, 4), (6, 6)] {
            for unique in [false, true] {
                for diff in ["easy", "hard"] {
                    for seed in 0..6 {
                        let p = format!("w={w},h={h},unique={},diff={diff}", if unique { "on" } else { "off" });
                        let Ok(desc) = generate("binairo", &p, &seed.to_string()) else {
                            assert!(unique, "{p} failed");
                            continue;
                        };
                        let g = parts(&desc);
                        assert_eq!(brute(w, h, unique, &g.sol, &g.given), 1, "{p} seed {seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn clues_leave_room_to_play_and_easy_ones_need_no_guessing() {
        for (params, seed) in [("w=10,h=10", "x"), ("w=8,h=8,unique=on", "y"), ("w=50,h=40", "z")] {
            let desc = generate("binairo", params, seed).unwrap();
            let g = parts(&desc);
            let clues = g.given.iter().filter(|&&v| v != 0).count();
            assert!(clues < g.w * g.h, "{params}");
            assert!(forces(g.w, g.h, &g.sol, &g.given, g.unique, false), "{params}");
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        for (params, seed) in [("w=6,h=6", "a"), ("w=10,h=8,unique=on", "b"), ("w=30,h=20", "c")] {
            let desc = generate("binairo", params, seed).unwrap();
            let g = parts(&desc);
            let mut game = load("binairo", &desc).unwrap();
            assert!(!game.solved());
            for i in 0..g.w * g.h {
                if g.given[i] != 0 {
                    continue;
                }
                let (x, y) = ((i % g.w) as f32 + 0.5, (i / g.w) as f32 + 0.5);
                for _ in 0..g.sol[i] {
                    game.input(&Input::Down { x, y, button: Button::Left });
                    game.input(&Input::Up { x, y, button: Button::Left });
                }
            }
            assert!(game.solved(), "{params}");
            assert_eq!(game.status(), "Solved.");
            assert!(game.undo());
            assert!(!game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("binairo", "w=8,h=6", "keys").unwrap();
        let g = parts(&desc);
        let mut game = load("binairo", &desc).unwrap();
        game.input(&Input::Key(key::DOWN));
        let mut at = 0;
        for i in (0..g.w * g.h).filter(|&i| g.given[i] == 0) {
            assert!(!game.solved());
            // The right click goes backwards: once from empty is the second colour.
            press_at(&mut *game, g.w, &mut at, i, if g.sol[i] == 1 { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved());
    }

    #[test]
    fn right_click_goes_backwards_and_dragging_paints() {
        let desc = generate("binairo", "w=8,h=8", "p").unwrap();
        let g = parts(&desc);
        let free: Vec<usize> = (0..g.w * g.h).filter(|&i| g.given[i] == 0 && i % g.w + 3 < g.w).collect();
        let i = free.into_iter().find(|&i| (0..4).all(|d| g.given[i + d] == 0)).expect("four free cells in a row");
        let (x, y) = ((i % g.w) as f32, (i / g.w) as f32 + 0.5);
        let mut game = load("binairo", &desc).unwrap();
        let before = game.status();
        game.input(&Input::Down { x: x + 0.5, y, button: Button::Right });
        for d in 1..4 {
            game.input(&Input::Drag { x: x + d as f32 + 0.5, y, button: Button::Right });
        }
        game.input(&Input::Up { x: x + 3.5, y, button: Button::Right });
        // Empty -> second colour on four cells; one undo reverts the stroke.
        let filled = game.status();
        assert_ne!(filled, before);
        assert!(game.undo());
        assert_eq!(game.status(), before);
    }

    #[test]
    fn counters_find_triples_overfull_lines_and_alike_lines() {
        // A valid 4x4 with all rows and columns different.
        let sol: Vec<u8> = vec![1, 1, 2, 2, 2, 1, 1, 2, 1, 2, 2, 1, 2, 2, 1, 1];
        assert!(solution_ok(&sol, 4, 4, true));
        let mut g = BinairoGame::new(4, 4, true, sol.clone(), vec![0; 16]);
        assert_eq!(g.empty, 16);
        g.apply(BinairoMove::All(sol.clone()));
        assert!(g.solved());
        // Three alike in a row.
        let inv = g.apply(BinairoMove::Set(3, 1));
        assert_eq!(g.triples, 0);
        assert!(g.over > 0);
        assert!(!g.solved());
        g.apply(inv);
        assert!(g.solved());
        g.apply(BinairoMove::Set(2, 1));
        assert_eq!(g.triples, 1);
        assert!(g.over > 0);
        assert!(g.bad(0, 0));
        g.apply(BinairoMove::Set(2, 2));
        assert_eq!((g.triples, g.over), (0, 0));
        // Valid by the counting rules but two alike rows and columns.
        let alike = [1, 2, 1, 2, 2, 1, 2, 1, 1, 2, 1, 2, 2, 1, 2, 1];
        g.apply(BinairoMove::All(alike.to_vec()));
        assert!(g.rules_hold());
        assert!(!g.solved());
        assert_eq!(g.status(), "Two rows or two columns are alike.");
        g.unique = false;
        g.version += 1;
        assert!(g.solved());
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let desc = generate("binairo", "w=6,h=6", "q").unwrap();
        assert!(load("binairo", &desc[..desc.len() - 1]).is_err());
        let mut bad = desc.clone();
        bad[0] = 5; // odd width
        assert!(load("binairo", &bad).is_err());
        let mut bad = desc.clone();
        bad[3] ^= 0xFF; // damaged solution
        assert!(load("binairo", &bad).is_err());
    }

    #[test]
    fn generation_time_of_large_boards() {
        for (params, cells, per) in [("w=300,h=200", 300 * 200, 15), ("w=50,h=40", 50 * 40, 10_000)] {
            let (_, done) = crate::work::counted(|| generate("binairo", params, "t").unwrap());
            crate::work::within(done, per, cells);
        }
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "run with --release")]
    fn the_largest_board_generates_quickly() {
        let (desc, done) = crate::work::counted(|| generate("binairo", "w=2000,h=1400,unique=on", "t").unwrap());
        crate::work::within(done, 8, 2000 * 1400);
        let g = parts(&desc);
        assert!(forces(g.w, g.h, &g.sol, &g.given, g.unique, false));
    }
}
