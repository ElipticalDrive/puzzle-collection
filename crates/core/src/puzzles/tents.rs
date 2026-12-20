//! Tents: pair every tree with its own tent.
//!
//! Some cells hold trees. Tents go on empty cells so that every tent has a
//! tree of its own next to it (sideways, not diagonally), every tree has a
//! tent, no two tents touch, even at a corner, and the numbers at the edge
//! give the tents in each row and column.
//!
//! Generation: random tents with a tree beside each, no two touching; the
//! row and column counts follow. Up to [`SOLVE_LIMIT`] cells a solver using
//! the deductions a player would (grass away from trees, finished lines,
//! lines that need every free cell, a tree with one place left for its tent,
//! no touching; "hard" also lists every way to fill a line) must finish the
//! board, otherwise the part it could not decide is thrown away and laid
//! out again. Above that size any valid layout is accepted.
//!
//! With the setting `unique` on every board is proved, at every size. Up to
//! [`SOLVE_LIMIT`] cells the layout above is kept only if the solver finished
//! it. Otherwise (and above that size) [`grow_forced`] builds the board in an
//! order the solver can follow: one edge line has no tents, and each new tree
//! has one place left for its tent, given the tents laid before.
//!
//! Winning is by the rules: counters of lines with the wrong number and of
//! touching pairs, and, when they are zero, a matching of trees and tents.

use crate::cursor::{Cursor, Keyed};
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View, Writer,
};

pub struct Tents;

const MAX_SIDE: usize = 2000;
/// Up to this many cells the generator proves the solution unique.
const SOLVE_LIMIT: usize = 2_400;
/// Rounds of "lay out the unresolved area again" before starting over.
/// Work (cells solved) allowed for laying the board out again and again.
const WORK_EASY: usize = 100_000_000;
const WORK_HARD: usize = 15_000_000;
/// Space for the counts, above and left of the board.
const M: f32 = 1.0;
const NONE: u32 = u32::MAX;

static DIFF: [&str; 2] = ["easy", "hard"];
static UNIQUE: [&str; 2] = ["off", "on"];
/// Layouts tried for a solved one, up to [`SOLVE_LIMIT`] cells, before the
/// board is grown instead.
const TRIES: usize = 4;
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Tents {
    fn id(&self) -> &'static str {
        "tents"
    }
    fn name(&self) -> &'static str {
        "Tents"
    }
    fn blurb(&self) -> &'static str {
        "Give every tree its own tent next to it, with no two tents touching, and match the counts on the edges."
    }
    fn help(&self) -> &'static str {
        "Left-click a cell to place or remove a tent; right-click marks grass (no tent), and dragging with the \
         right button paints grass. Every tree needs one tent directly beside it (not diagonally) and every tent \
         one tree, no two tents may touch even at a corner, and the numbers give the tents in each row and \
         column. Any answer that keeps these rules wins. With unique solution on there is exactly one, at every size, \
         found by the deductions of the difficulty (above 2400 cells those of easy are enough, starting from a \
         line without tents). With it off that is usual up to 2400 cells but not promised. Keys: the arrows \
         move a frame, Enter clicks its cell, X right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("8x8", "w=8,h=8,diff=easy,unique=on"),
            ("10x10", "w=10,h=10,diff=easy,unique=on"),
            ("15x15", "w=15,h=15,diff=hard,unique=on"),
            ("20x20", "w=20,h=20,diff=hard,unique=on"),
            ("50x40", "w=50,h=40,diff=easy,unique=on"),
            ("300x200", "w=300,h=200,diff=easy,unique=on"),
            ("2000x1400", "w=2000,h=1400,diff=easy,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, hard) = (p.usize("w"), p.usize("h"), p.get("diff") == 1);
        let l = if p.get("unique") == 1 { make_unique(w, h, hard, rng) } else { make(w, h, hard, rng) };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(&l.tree));
        out.bytes(&pack(&l.tent));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let bytes = (w * h).div_ceil(8);
        let tree = unpack(r.take(bytes)?, w * h);
        let sol = unpack(r.take(bytes)?, w * h);
        if tree.iter().zip(&sol).any(|(a, b)| *a && *b) {
            return Err("puzzle description is corrupt".into());
        }
        let trees = tree.iter().filter(|b| **b).count();
        if trees == 0 {
            return Err("puzzle description is corrupt".into());
        }
        let (mut need_r, mut need_c) = (vec![0u32; h], vec![0u32; w]);
        for i in (0..w * h).filter(|&i| sol[i]) {
            need_r[i / w] += 1;
            need_c[i % w] += 1;
        }
        let mut g = TentsGame {
            w,
            h,
            tree,
            sol,
            need_r,
            need_c,
            st: vec![0; w * h],
            cnt_r: vec![0; h],
            cnt_c: vec![0; w],
            off: 0,
            touch: 0,
            tents: 0,
            trees,
            paired: false,
            stroke: None,
            cursor: Cursor::new(w, h).corner(M, M),
        };
        g.recount();
        Ok(Session::boxed(g))
    }
}

fn pack(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, _) in bits.iter().enumerate().filter(|(_, b)| **b) {
        out[i / 8] |= 1 << (i % 8);
    }
    out
}

fn unpack(bytes: &[u8], n: usize) -> Vec<bool> {
    (0..n).map(|i| bytes[i / 8] >> (i % 8) & 1 != 0).collect()
}

/// Call `f` for each of the (up to 8) cells touching cell `i`.
fn around8(w: usize, h: usize, i: usize, mut f: impl FnMut(usize)) {
    let (x, y) = (i % w, i / w);
    for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
        for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
            if (nx, ny) != (x, y) {
                f(ny * w + nx);
            }
        }
    }
}

/// The side neighbours of cell `i`, `NONE` where there is none.
fn around4(w: usize, h: usize, i: usize) -> [u32; 4] {
    let (x, y) = (i % w, i / w);
    [
        if x > 0 { i as u32 - 1 } else { NONE },
        if x + 1 < w { i as u32 + 1 } else { NONE },
        if y > 0 { (i - w) as u32 } else { NONE },
        if y + 1 < h { (i + w) as u32 } else { NONE },
    ]
}

// ---------------------------------------------------------------- generation

struct Layout {
    w: usize,
    h: usize,
    tent: Vec<bool>,
    tree: Vec<bool>,
    /// For a tent its tree, for a tree its tent.
    link: Vec<u32>,
}

/// Try a tent on cell `i` with a tree beside it.
fn try_pair(l: &mut Layout, i: usize, rng: &mut Rng) {
    if l.tent[i] || l.tree[i] {
        return;
    }
    let mut ok = true;
    around8(l.w, l.h, i, |j| ok &= !l.tent[j]);
    if !ok {
        return;
    }
    let mut free = [0u32; 4];
    let mut m = 0;
    for j in around4(l.w, l.h, i) {
        if j != NONE && !l.tent[j as usize] && !l.tree[j as usize] {
            free[m] = j;
            m += 1;
        }
    }
    if m == 0 {
        return;
    }
    let j = free[rng.below(m)] as usize;
    l.tent[i] = true;
    l.tree[j] = true;
    l.link[i] = j as u32;
    l.link[j] = i as u32;
}

fn fill(l: &mut Layout, cand: &mut [u32], rng: &mut Rng) {
    rng.shuffle(cand);
    for &c in cand.iter() {
        try_pair(l, c as usize, rng);
    }
}

fn random_layout(w: usize, h: usize, rng: &mut Rng) -> Layout {
    let n = w * h;
    let mut l = Layout { w, h, tent: vec![false; n], tree: vec![false; n], link: vec![NONE; n] };
    let mut cand: Vec<u32> = (0..n as u32).collect();
    // A fifth of the cells as tents is about as many as random placement
    // reaches; the pass over every cell gets as near as it can.
    fill(&mut l, &mut cand, rng);
    l
}

/// Throw away every pair within `radius` of cell `centre` and lay that area
/// out again.
fn relayout(l: &mut Layout, centre: usize, radius: usize, rng: &mut Rng) {
    let (w, h) = (l.w, l.h);
    let (cx, cy) = (centre % w, centre / w);
    let mut cand: Vec<u32> = Vec::new();
    for y in cy.saturating_sub(radius)..=(cy + radius).min(h - 1) {
        for x in cx.saturating_sub(radius)..=(cx + radius).min(w - 1) {
            let i = y * w + x;
            cand.push(i as u32);
            if l.tent[i] || l.tree[i] {
                let j = l.link[i] as usize;
                for k in [i, j] {
                    l.tent[k] = false;
                    l.tree[k] = false;
                    l.link[k] = NONE;
                }
                cand.push(j as u32);
            }
        }
    }
    fill(l, &mut cand, rng);
}

fn undecided(l: &Layout, hard: bool) -> Vec<u32> {
    let mut s = Solver::new(l);
    s.run(hard);
    (0..s.st.len() as u32).filter(|&i| s.st[i as usize] == 0).collect()
}

/// Hill climbing: lay out a patch around an undecided cell again and keep
/// the result when the solver leaves no more cells undecided than before.
fn make(w: usize, h: usize, hard: bool, rng: &mut Rng) -> Layout {
    let mut best = random_layout(w, h, rng);
    if w * h > SOLVE_LIMIT {
        return best;
    }
    let mut open = undecided(&best, hard);
    let rounds = (if hard { WORK_HARD } else { WORK_EASY }) / (w * h);
    for _ in 0..rounds {
        if open.is_empty() {
            break;
        }
        let mut cand = Layout { w, h, tent: best.tent.clone(), tree: best.tree.clone(), link: best.link.clone() };
        let centre = open[rng.below(open.len())] as usize;
        relayout(&mut cand, centre, 1 + rng.below(3), rng);
        let now = undecided(&cand, hard);
        if now.len() <= open.len() {
            best = cand;
            open = now;
        }
    }
    best
}

// ------------------------------------------------------------- unique boards

/// A layout the solver finishes from the counts and trees alone.
fn make_unique(w: usize, h: usize, hard: bool, rng: &mut Rng) -> Layout {
    if w * h <= SOLVE_LIMIT {
        for _ in 0..TRIES {
            let l = make(w, h, hard, rng);
            if l.tree.contains(&true) && undecided(&l, hard).is_empty() {
                return l;
            }
        }
    }
    loop {
        let l = grow_forced(w, h, rng);
        if l.tree.contains(&true) {
            return l;
        }
    }
}

/// Pairs laid one by one so that the solver can follow: a tree is put down
/// only where every side of it but its tent's is off the board, a tree, in
/// one edge line that stays empty, or touched by an earlier tent. So after
/// the empty line each tree in turn has one place for its tent, and when all
/// tents are found the counts clear the rest.
fn grow_forced(w: usize, h: usize, rng: &mut Rng) -> Layout {
    let n = w * h;
    let mut l = Layout { w, h, tent: vec![false; n], tree: vec![false; n], link: vec![NONE; n] };
    // Cells no tent can go on any more.
    let mut closed = vec![false; n];
    let edge = rng.below(4);
    for (i, c) in closed.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        *c = [x == 0, x == w - 1, y == 0, y == h - 1][edge];
    }
    // Cells to try as a tree, taken in random order; a cell comes back when
    // something near it changes.
    let mut pool: Vec<u32> = (0..n as u32).collect();
    let mut queued = vec![true; n];
    while !pool.is_empty() {
        let s = pool.swap_remove(rng.below(pool.len())) as usize;
        queued[s] = false;
        if l.tree[s] || l.tent[s] {
            continue;
        }
        let (mut open, mut count) = (0, 0);
        for j in around4(w, h, s) {
            if j == NONE {
                continue;
            }
            let j = j as usize;
            if l.tent[j] {
                count = 2;
            } else if !l.tree[j] && !closed[j] {
                open = j;
                count += 1;
            }
        }
        if count != 1 {
            continue;
        }
        let t = open;
        l.tree[s] = true;
        l.tent[t] = true;
        l.link[s] = t as u32;
        l.link[t] = s as u32;
        closed[t] = true;
        around8(w, h, t, |j| closed[j] = true);
        let mut again = |c: usize, r: usize| {
            let (x, y) = (c % w, c / w);
            for ny in y.saturating_sub(r)..=(y + r).min(h - 1) {
                for nx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                    let i = ny * w + nx;
                    if !queued[i] && !l.tree[i] && !l.tent[i] {
                        queued[i] = true;
                        pool.push(i as u32);
                    }
                }
            }
        };
        again(t, 2);
        again(s, 1);
    }
    l
}

// -------------------------------------------------------------------- solver

/// Cell states in the solver: unknown, tent, grass, tree.
struct Solver<'a> {
    l: &'a Layout,
    st: Vec<u8>,
    need_r: Vec<u32>,
    need_c: Vec<u32>,
    tents_r: Vec<u32>,
    tents_c: Vec<u32>,
    unk_r: Vec<u32>,
    unk_c: Vec<u32>,
    changed: bool,
}

impl<'a> Solver<'a> {
    fn new(l: &'a Layout) -> Self {
        let (w, h) = (l.w, l.h);
        let mut s = Solver {
            l,
            st: vec![0; w * h],
            need_r: vec![0; h],
            need_c: vec![0; w],
            tents_r: vec![0; h],
            tents_c: vec![0; w],
            unk_r: vec![0; h],
            unk_c: vec![0; w],
            changed: false,
        };
        for i in 0..w * h {
            if l.tent[i] {
                s.need_r[i / w] += 1;
                s.need_c[i % w] += 1;
            }
            if l.tree[i] {
                s.st[i] = 3;
            } else {
                s.unk_r[i / w] += 1;
                s.unk_c[i % w] += 1;
            }
        }
        for i in 0..w * h {
            if s.st[i] == 0 && !around4(w, h, i).iter().any(|&j| j != NONE && l.tree[j as usize]) {
                s.set(i, 2);
            }
        }
        s
    }

    fn set(&mut self, i: usize, v: u8) {
        let (w, h) = (self.l.w, self.l.h);
        let (x, y) = (i % w, i / w);
        self.st[i] = v;
        self.unk_r[y] -= 1;
        self.unk_c[x] -= 1;
        self.changed = true;
        if v == 1 {
            self.tents_r[y] += 1;
            self.tents_c[x] += 1;
            around8(w, h, i, |j| {
                if self.st[j] == 0 {
                    self.set(j, 2);
                }
            });
        }
    }

    fn run(&mut self, hard: bool) {
        loop {
            self.changed = false;
            self.basic();
            if !self.changed && hard {
                self.enumerate();
            }
            if !self.changed {
                break;
            }
        }
    }

    fn basic(&mut self) {
        let (w, h) = (self.l.w, self.l.h);
        for y in 0..h {
            self.line_rule(true, y);
        }
        for x in 0..w {
            self.line_rule(false, x);
        }
        for i in 0..w * h {
            if !self.l.tree[i] {
                continue;
            }
            let mut only = NONE;
            let mut count = 0;
            for j in around4(w, h, i) {
                if j != NONE && self.st[j as usize] < 2 {
                    count += 1;
                    only = j;
                }
            }
            if count == 1 && self.st[only as usize] == 0 {
                self.set(only as usize, 1);
            }
        }
    }

    fn line_cell(&self, row: bool, line: usize, k: usize) -> usize {
        if row { line * self.l.w + k } else { k * self.l.w + line }
    }

    fn line_rule(&mut self, row: bool, line: usize) {
        let n = if row { self.l.w } else { self.l.h };
        let (tents, unk, need) = if row {
            (self.tents_r[line], self.unk_r[line], self.need_r[line])
        } else {
            (self.tents_c[line], self.unk_c[line], self.need_c[line])
        };
        if unk == 0 {
            return;
        }
        let v = if tents == need {
            2
        } else if tents + unk == need {
            1
        } else {
            return;
        };
        for k in 0..n {
            let i = self.line_cell(row, line, k);
            if self.st[i] == 0 {
                self.set(i, v);
            }
        }
    }

    /// Hard rule: a cell that is a tent (or grass) in every way to fill its
    /// line is one.
    fn enumerate(&mut self) {
        for row in [true, false] {
            let lines = if row { self.l.h } else { self.l.w };
            for line in 0..lines {
                self.enumerate_line(row, line);
            }
        }
    }

    fn enumerate_line(&mut self, row: bool, line: usize) {
        let n = if row { self.l.w } else { self.l.h };
        let (unk, need) =
            if row { (self.unk_r[line], self.need_r[line]) } else { (self.unk_c[line], self.need_c[line]) };
        if unk == 0 {
            return;
        }
        let need = need as usize;
        let kind: Vec<u8> = (0..n).map(|k| self.st[self.line_cell(row, line, k)]).collect();
        let at = |i: usize, k: usize, l: usize| (i * (need + 1) + k) * 2 + l;
        // fwd[i][k][l]: first i cells hold k tents, cell i-1 a tent iff l.
        let mut fwd = vec![false; (n + 1) * (need + 1) * 2];
        fwd[at(0, 0, 0)] = true;
        for i in 0..n {
            for k in 0..=need {
                for l in 0..2 {
                    if !fwd[at(i, k, l)] {
                        continue;
                    }
                    if kind[i] != 1 {
                        fwd[at(i + 1, k, 0)] = true;
                    }
                    if kind[i] != 2 && kind[i] != 3 && l == 0 && k < need {
                        fwd[at(i + 1, k + 1, 1)] = true;
                    }
                }
            }
        }
        // bwd[i][k][l]: cells i.. can hold k tents after a cell that is a tent iff l.
        let mut bwd = vec![false; (n + 1) * (need + 1) * 2];
        bwd[at(n, 0, 0)] = true;
        bwd[at(n, 0, 1)] = true;
        for i in (0..n).rev() {
            for k in 0..=need {
                for l in 0..2 {
                    let grass = kind[i] != 1 && bwd[at(i + 1, k, 0)];
                    let tent = kind[i] != 2 && kind[i] != 3 && l == 0 && k >= 1 && bwd[at(i + 1, k - 1, 1)];
                    bwd[at(i, k, l)] = grass || tent;
                }
            }
        }
        for i in 0..n {
            if kind[i] != 0 {
                continue;
            }
            let (mut can_tent, mut can_grass) = (false, false);
            for k in 0..=need {
                if fwd[at(i, k, 0)] && k < need && bwd[at(i + 1, need - 1 - k, 1)] {
                    can_tent = true;
                }
                for l in 0..2 {
                    if fwd[at(i, k, l)] && bwd[at(i + 1, need - k, 0)] {
                        can_grass = true;
                    }
                }
            }
            let cell = self.line_cell(row, line, i);
            if self.st[cell] != 0 {
                continue;
            }
            if can_tent && !can_grass {
                self.set(cell, 1);
            } else if can_grass && !can_tent {
                self.set(cell, 2);
            }
        }
    }
}

// ---------------------------------------------------------------------- play

struct TentsGame {
    w: usize,
    h: usize,
    tree: Vec<bool>,
    sol: Vec<bool>,
    need_r: Vec<u32>,
    need_c: Vec<u32>,
    /// 0 empty, 1 tent, 2 grass.
    st: Vec<u8>,
    cnt_r: Vec<u32>,
    cnt_c: Vec<u32>,
    /// Rows and columns whose count is wrong.
    off: usize,
    /// Pairs of tents that touch.
    touch: usize,
    tents: usize,
    trees: usize,
    /// Whether every tree has its own tent (kept up to date when the counters are all right).
    paired: bool,
    /// The value a right-button drag paints.
    stroke: Option<u8>,
    cursor: Cursor,
}

enum TentsMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl TentsGame {
    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        self.cnt_r.iter_mut().for_each(|c| *c = 0);
        self.cnt_c.iter_mut().for_each(|c| *c = 0);
        self.tents = 0;
        let mut twice = 0;
        for i in 0..w * h {
            if self.st[i] == 1 {
                self.tents += 1;
                self.cnt_r[i / w] += 1;
                self.cnt_c[i % w] += 1;
                around8(w, h, i, |j| twice += (self.st[j] == 1) as usize);
            }
        }
        self.touch = twice / 2;
        self.off = (0..h).filter(|&y| self.cnt_r[y] != self.need_r[y]).count()
            + (0..w).filter(|&x| self.cnt_c[x] != self.need_c[x]).count();
        self.update_paired();
    }

    fn update_paired(&mut self) {
        self.paired = self.off == 0 && self.touch == 0 && self.tents == self.trees && self.pairing();
    }

    /// Whether the tents and trees can be matched one to one over side
    /// neighbours: augmenting paths with an explicit stack.
    fn pairing(&self) -> bool {
        let (w, h) = (self.w, self.h);
        let n = w * h;
        // Owner of each tent: tree index + 1, 0 for none.
        let mut owner = vec![0u32; n];
        let mut seen = vec![0u32; n];
        let mut stamp = 0u32;
        let mut stack: Vec<(u32, u8)> = Vec::new();
        let mut chosen: Vec<u32> = Vec::new();
        for t in (0..n).filter(|&t| self.tree[t]) {
            let nb = around4(w, h, t);
            if let Some(&j) = nb.iter().find(|&&j| j != NONE && self.st[j as usize] == 1 && owner[j as usize] == 0) {
                owner[j as usize] = t as u32 + 1;
                continue;
            }
            stamp += 1;
            stack.clear();
            chosen.clear();
            stack.push((t as u32, 0));
            chosen.push(NONE);
            let mut found = false;
            while let Some(top) = stack.last_mut() {
                if top.1 == 4 {
                    stack.pop();
                    chosen.pop();
                    continue;
                }
                let j = around4(w, h, top.0 as usize)[top.1 as usize];
                top.1 += 1;
                if j == NONE || self.st[j as usize] != 1 || seen[j as usize] == stamp {
                    continue;
                }
                seen[j as usize] = stamp;
                *chosen.last_mut().unwrap() = j;
                match owner[j as usize] {
                    0 => {
                        for (frame, &c) in stack.iter().zip(&chosen) {
                            owner[c as usize] = frame.0 + 1;
                        }
                        found = true;
                        break;
                    }
                    o => {
                        stack.push((o - 1, 0));
                        chosen.push(NONE);
                    }
                }
            }
            if !found {
                return false;
            }
        }
        true
    }

    fn click(&self, i: usize, button: Button) -> Act<TentsMove> {
        if self.tree[i] {
            return Act::None;
        }
        let to = match button {
            Button::Left => (self.st[i] != 1) as u8,
            Button::Right => {
                if self.st[i] == 2 {
                    0
                } else {
                    2
                }
            }
            Button::Middle => return Act::None,
        };
        Act::Move(TentsMove::Set(i as u32, to))
    }

    fn cell(&self, x: f32, y: f32) -> Option<usize> {
        cell_at(x - M, y - M, self.w, self.h)
    }

    fn touching(&self, i: usize) -> bool {
        let mut t = false;
        around8(self.w, self.h, i, |j| t |= self.st[j] == 1);
        t
    }
}

impl Rules for TentsGame {
    type Move = TentsMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + M, self.h as f32 + M)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<TentsMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = self.cell(x, y);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                self.stroke = match act {
                    Act::Move(TentsMove::Set(_, to)) if button == Button::Right => Some(to),
                    _ => None,
                };
                act.or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, button: Button::Right } => {
                let (Some(to), Some(i)) = (self.stroke, self.cell(x, y).filter(|&i| !self.tree[i])) else {
                    return Act::None;
                };
                if self.st[i] == if to == 0 { 2 } else { 0 } {
                    Act::Move(TentsMove::Set(i as u32, to))
                } else {
                    Act::None
                }
            }
            Input::Up { .. } => {
                self.stroke = None;
                Act::None
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &TentsMove) -> Option<String> {
        let TentsMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            1 => "tent",
            2 => "grass",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: TentsMove) -> TentsMove {
        match mv {
            TentsMove::Set(i, new) => {
                let i = i as usize;
                let old = self.st[i];
                if old != new {
                    let (x, y) = (i % self.w, i / self.w);
                    let was_off =
                        (self.cnt_r[y] != self.need_r[y]) as usize + (self.cnt_c[x] != self.need_c[x]) as usize;
                    let mut near = 0;
                    around8(self.w, self.h, i, |j| near += (self.st[j] == 1) as usize);
                    if old == 1 {
                        self.tents -= 1;
                        self.touch -= near;
                        self.cnt_r[y] -= 1;
                        self.cnt_c[x] -= 1;
                    }
                    if new == 1 {
                        self.tents += 1;
                        self.touch += near;
                        self.cnt_r[y] += 1;
                        self.cnt_c[x] += 1;
                    }
                    self.st[i] = new;
                    let now_off =
                        (self.cnt_r[y] != self.need_r[y]) as usize + (self.cnt_c[x] != self.need_c[x]) as usize;
                    self.off = self.off + now_off - was_off;
                    self.update_paired();
                }
                TentsMove::Set(i as u32, old)
            }
            TentsMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                TentsMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.paired
    }

    fn solve_move(&self) -> TentsMove {
        TentsMove::All(self.sol.iter().map(|&b| b as u8).collect())
    }

    fn solve_steps(&self) -> Option<Vec<TentsMove>> {
        crate::game::cell_steps(
            &self.st,
            |i, s| crate::game::mark(self.sol[i], s, 1, 0),
            |i, v| TentsMove::Set(i as u32, v),
        )
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} tents placed.", self.tents, self.trees);
        if self.touch > 0 {
            s.push_str(&format!(" {} touching.", self.touch));
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        Vec::new()
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let g = View { x0: v.x0 - M, y0: v.y0 - M, x1: v.x1 - M, y1: v.y1 - M, scale: v.scale };
        let (x0, y0, x1, y1, s) = g.cells(w, h);
        if x0 < x1 && y0 < y1 {
            c.rect(M + x0 as f32, M + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        }
        if s > 1 {
            for y in (y0..y1).step_by(s) {
                for x in (x0..x1).step_by(s) {
                    let i = y * w + x;
                    let colour = if self.tree[i] {
                        t.good
                    } else if self.st[i] == 1 {
                        t.accent
                    } else {
                        continue;
                    };
                    c.rect(
                        M + x as f32,
                        M + y as f32,
                        (x + s).min(w) as f32 - x as f32,
                        (y + s).min(h) as f32 - y as f32,
                        colour,
                    );
                }
            }
            self.frame(t, c);
            return;
        }
        // Grass, in runs.
        for y in y0..y1 {
            let mut x = x0;
            while x < x1 {
                if self.st[y * w + x] != 2 {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < x1 && self.st[y * w + x] == 2 {
                    x += 1;
                }
                c.rect(M + start as f32, M + y as f32, (x - start) as f32, 1.0, t.good_bg);
            }
        }
        if v.scale >= 5.0 {
            for x in x0..=x1 {
                c.line(M + x as f32, M + y0 as f32, M + x as f32, M + y1 as f32, 0.0, t.grid);
            }
            for y in y0..=y1 {
                c.line(M + x0 as f32, M + y as f32, M + x1 as f32, M + y as f32, 0.0, t.grid);
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = (M + x as f32 + 0.5, M + y as f32 + 0.5);
                if self.tree[i] {
                    c.line(cx, cy + 0.05, cx, cy + 0.4, 0.14, t.ink_soft);
                    c.disc(cx, cy - 0.1, 0.3, t.good);
                } else if self.st[i] == 1 {
                    let col = if self.touching(i) { t.err } else { t.accent };
                    let (ax, ay, lx, rx, by) = (cx, cy - 0.32, cx - 0.32, cx + 0.32, cy + 0.28);
                    c.line(ax, ay, lx, by, 0.09, col);
                    c.line(ax, ay, rx, by, 0.09, col);
                    c.line(lx, by, rx, by, 0.09, col);
                }
            }
        }
        if v.scale >= 9.0 {
            let size = |n: u32| {
                let d = n.to_string().len() as f32;
                (0.62f32).min(0.95 / (d * 0.55))
            };
            let colour = |cnt: u32, need: u32| {
                if cnt > need {
                    t.err
                } else if cnt == need {
                    t.ink_soft
                } else {
                    t.ink
                }
            };
            for x in x0..x1 {
                let n = self.need_c[x];
                c.num(M + x as f32 + 0.5, M * 0.5, size(n), colour(self.cnt_c[x], n), n as u64);
            }
            for y in y0..y1 {
                let n = self.need_r[y];
                c.num(M * 0.5, M + y as f32 + 0.5, size(n), colour(self.cnt_r[y], n), n as u64);
            }
        }
        self.frame(t, c);
        self.cursor.draw(v, t, c);
    }
}

impl TentsGame {
    fn frame(&self, t: &Theme, c: &mut Canvas) {
        let (w, h, width) = (self.w as f32, self.h as f32, 0.07);
        let e = width / 2.0;
        c.line(M - e, M, M + w + e, M, width, t.grid_bold);
        c.line(M - e, M + h, M + w + e, M + h, width, t.grid_bold);
        c.line(M, M - e, M, M + h + e, width, t.grid_bold);
        c.line(M + w, M - e, M + w, M + h + e, width, t.grid_bold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    struct Board {
        w: usize,
        h: usize,
        tree: Vec<bool>,
        tent: Vec<bool>,
    }

    fn board(params: &str, seed: &str) -> (Vec<u8>, Board) {
        let desc = crate::generate("tents", params, seed).unwrap();
        let mut r = Reader::new(&desc);
        let (w, h) = (r.range(3, MAX_SIDE).unwrap(), r.range(3, MAX_SIDE).unwrap());
        let tree = unpack(r.take((w * h).div_ceil(8)).unwrap(), w * h);
        let tent = unpack(r.take((w * h).div_ceil(8)).unwrap(), w * h);
        (desc, Board { w, h, tree, tent })
    }

    /// Independent perfect-matching check by plain recursion (small boards only).
    fn matchable(b: &Board, tent: &[bool]) -> bool {
        fn try_tree(b: &Board, tent: &[bool], t: usize, owner: &mut Vec<usize>, seen: &mut Vec<bool>) -> bool {
            for j in around4(b.w, b.h, t) {
                let j = j as usize;
                if j == NONE as usize || !tent[j] || seen[j] {
                    continue;
                }
                seen[j] = true;
                if owner[j] == usize::MAX || try_tree(b, tent, owner[j], owner, seen) {
                    owner[j] = t;
                    return true;
                }
            }
            false
        }
        let n = b.w * b.h;
        let mut owner = vec![usize::MAX; n];
        (0..n).filter(|&t| b.tree[t]).all(|t| try_tree(b, tent, t, &mut owner, &mut vec![false; n]))
    }

    fn obeys_rules(b: &Board, tent: &[bool]) -> bool {
        let n = b.w * b.h;
        let mut ok = tent.iter().filter(|t| **t).count() == b.tree.iter().filter(|t| **t).count();
        for i in (0..n).filter(|&i| tent[i]) {
            ok &= !b.tree[i];
            around8(b.w, b.h, i, |j| ok &= !tent[j]);
        }
        ok && matchable(b, tent)
    }

    fn counts(b: &Board, tent: &[bool]) -> (Vec<usize>, Vec<usize>) {
        let (mut r, mut c) = (vec![0; b.h], vec![0; b.w]);
        for i in (0..b.w * b.h).filter(|&i| tent[i]) {
            r[i / b.w] += 1;
            c[i % b.w] += 1;
        }
        (r, c)
    }

    /// Number of solutions (stopping at 2) by exhaustive search.
    fn solutions(b: &Board) -> usize {
        let (need_r, need_c) = counts(b, &b.tent);
        let n = b.w * b.h;
        let mut tent = vec![false; n];
        let mut cr = vec![0; b.h];
        let mut cc = vec![0; b.w];
        let mut found = 0;
        #[allow(clippy::too_many_arguments)]
        fn go(
            b: &Board,
            i: usize,
            tent: &mut Vec<bool>,
            cr: &mut Vec<usize>,
            cc: &mut Vec<usize>,
            nr: &[usize],
            nc: &[usize],
            found: &mut usize,
        ) {
            if *found >= 2 {
                return;
            }
            let (x, y) = (i % b.w, i / b.w);
            if i == b.w * b.h {
                if cc == nc && matchable(b, tent) {
                    *found += 1;
                }
                return;
            }
            if x == 0 && y > 0 && cr[y - 1] != nr[y - 1] {
                return;
            }
            go(b, i + 1, tent, cr, cc, nr, nc, found);
            if !b.tree[i] && cr[y] < nr[y] && cc[x] < nc[x] {
                let mut free = true;
                around8(b.w, b.h, i, |j| free &= !tent[j]);
                if free {
                    tent[i] = true;
                    cr[y] += 1;
                    cc[x] += 1;
                    go(b, i + 1, tent, cr, cc, nr, nc, found);
                    tent[i] = false;
                    cr[y] -= 1;
                    cc[x] -= 1;
                }
            }
        }
        go(b, 0, &mut tent, &mut cr, &mut cc, &need_r, &need_c, &mut found);
        found
    }

    #[test]
    fn solution_obeys_every_rule() {
        for params in ["w=8,h=8,diff=easy", "w=15,h=11,diff=hard", "w=30,h=30,diff=easy", "w=120,h=90,diff=easy"] {
            for seed in 0..4 {
                let (_, b) = board(params, &format!("s{seed}"));
                assert!(b.tent.iter().any(|t| *t), "{params}: no tents");
                assert!(obeys_rules(&b, &b.tent), "{params} seed {seed}");
            }
        }
    }

    #[test]
    fn small_boards_have_exactly_one_solution() {
        for (params, n) in
            [("w=5,h=5,diff=easy", 12), ("w=6,h=6,diff=easy", 12), ("w=6,h=7,diff=hard", 12), ("w=7,h=7,diff=hard", 8)]
        {
            for seed in 0..n {
                let (_, b) = board(params, &format!("u{seed}"));
                assert_eq!(solutions(&b), 1, "{params} seed {seed}");
            }
        }
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, before) in [
            ("w=3,h=3,diff=easy", [0xbedf_08c3, 0xa2c7_93b0, 0xee2e_52a7]),
            ("w=8,h=8,diff=easy", [0x1096_fa0e, 0xd66f_2dda, 0x6395_bac6]),
            ("w=15,h=15,diff=hard", [0x1b0d_8b03, 0xb685_9078, 0x4c74_a272]),
            ("w=40,h=60,diff=easy", [0xc639_2974, 0x05b7_2529, 0x4732_d204]),
            ("w=48,h=50,diff=hard", [0xb91e_f72c, 0x9772_0a53, 0x59e5_a3c3]),
            ("w=60,h=50,diff=easy", [0x70a7_ca63, 0x0764_efed, 0xa3ac_7aa4]),
            ("w=300,h=200,diff=hard", [0xb62b_c990, 0x52a9_f8f7, 0xf8d6_10a7]),
        ] {
            for (seed, before) in ["s1", "s2", "s3"].iter().zip(before) {
                for params in [params.to_string(), format!("{params},unique=off")] {
                    let (desc, _) = board(&params, seed);
                    let hash = desc.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
                    assert_eq!(hash, before, "{params} {seed}");
                }
            }
        }
    }

    fn solved_by_solver(b: &Board, hard: bool) -> bool {
        let l = Layout { w: b.w, h: b.h, tent: b.tent.clone(), tree: b.tree.clone(), link: vec![NONE; b.w * b.h] };
        let mut s = Solver::new(&l);
        s.run(hard);
        s.st.iter().zip(&b.tent).all(|(&v, &t)| v != 0 && (v == 1) == t)
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        for (w, h, n) in [(3, 3, 40), (3, 8, 20), (4, 4, 40), (5, 5, 30), (6, 5, 20), (5, 6, 10)] {
            for diff in ["easy", "hard"] {
                for seed in 0..n {
                    let params = format!("w={w},h={h},diff={diff},unique=on");
                    let (_, b) = board(&params, &format!("q{seed}"));
                    assert!(obeys_rules(&b, &b.tent), "{params} seed {seed}");
                    assert_eq!(solutions(&b), 1, "{params} seed {seed}");
                }
            }
            // The grown boards, which small sizes rarely fall back to.
            for seed in 0..n {
                let l = grow_forced(w, h, &mut Rng::new(seed));
                let b = Board { w, h, tree: l.tree, tent: l.tent };
                if b.tree.contains(&true) {
                    assert!(obeys_rules(&b, &b.tent), "{w}x{h} grown {seed}");
                    assert_eq!(solutions(&b), 1, "{w}x{h} grown {seed}");
                }
            }
        }
    }

    #[test]
    fn a_large_unique_board_is_solved_by_the_solver() {
        for (params, hard) in [
            ("w=50,h=50,diff=hard", true),
            ("w=60,h=50,diff=easy", false),
            ("w=3,h=900,diff=easy", false),
            ("w=200,h=150,diff=hard", true),
        ] {
            for seed in 0..3 {
                let (_, b) = board(&format!("{params},unique=on"), &format!("d{seed}"));
                assert!(obeys_rules(&b, &b.tent), "{params} seed {seed}");
                assert!(solved_by_solver(&b, hard), "{params} seed {seed}");
                // As many tents as a board of random pairs, near enough.
                let tents = b.tent.iter().filter(|t| **t).count();
                assert!(tents * 8 > b.w * b.h, "{params} seed {seed}: {tents} tents");
            }
        }
    }

    #[test]
    fn mid_boards_are_solved_by_the_solver() {
        for (params, hard) in
            [("w=10,h=10,diff=easy", false), ("w=20,h=20,diff=hard", true), ("w=40,h=40,diff=easy", false)]
        {
            for seed in 0..3 {
                let (_, b) = board(params, &format!("m{seed}"));
                let l =
                    Layout { w: b.w, h: b.h, tent: b.tent.clone(), tree: b.tree.clone(), link: vec![NONE; b.w * b.h] };
                let mut s = Solver::new(&l);
                s.run(hard);
                assert!(s.st.iter().all(|&v| v != 0), "{params} seed {seed}");
                for i in 0..b.w * b.h {
                    assert_eq!(s.st[i] == 1, b.tent[i]);
                }
            }
        }
    }

    fn click(game: &mut dyn Game, x: usize, y: usize, button: Button) {
        let (fx, fy) = (x as f32 + M + 0.5, y as f32 + M + 0.5);
        game.input(&Input::Down { x: fx, y: fy, button });
        game.input(&Input::Up { x: fx, y: fy, button });
    }

    #[test]
    fn clicking_the_solution_wins() {
        let (desc, b) = board("w=10,h=10,diff=easy", "play");
        let mut game = crate::load("tents", &desc).unwrap();
        let tents: Vec<usize> = (0..b.w * b.h).filter(|&i| b.tent[i]).collect();
        for (k, &i) in tents.iter().enumerate() {
            assert!(!game.solved());
            click(&mut *game, i % b.w, i / b.w, Button::Left);
            assert!(game.status().starts_with(&format!("{} of", k + 1)));
        }
        assert!(game.solved());
        // Removing one tent and putting it back.
        let i = tents[0];
        click(&mut *game, i % b.w, i / b.w, Button::Left);
        assert!(!game.solved());
        click(&mut *game, i % b.w, i / b.w, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn keys_alone_win() {
        let (desc, b) = board("", "keys");
        let mut game = crate::load("tents", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..b.w * b.h).filter(|&i| !b.tree[i]) {
            assert!(!game.solved() || !b.tent[i]);
            press_at(&mut *game, b.w, &mut at, i, if b.tent[i] { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn grass_drag_paints_and_undoes_together() {
        let (desc, b) = board("w=8,h=8,diff=easy", "grass");
        let mut game = crate::load("tents", &desc).unwrap();
        let free: Vec<usize> = (0..8).filter(|&x| !b.tree[x]).collect();
        let at = |x: usize| (x as f32 + M + 0.5, M + 0.5);
        let (x, y) = at(free[0]);
        game.input(&Input::Down { x, y, button: Button::Right });
        for &f in &free[1..] {
            let (x, y) = at(f);
            game.input(&Input::Drag { x, y, button: Button::Right });
        }
        game.input(&Input::Up { x, y, button: Button::Right });
        assert!(game.undo());
        assert!(!game.can_undo());
    }

    #[test]
    fn right_counts_but_a_tree_without_its_own_tent_does_not_win() {
        // Trees at (0,0) and (2,0); tents at (1,0), between them, and (3,3), beside no tree.
        let (w, h) = (4usize, 4usize);
        let mut tree = vec![false; 16];
        let mut tent = vec![false; 16];
        tree[0] = true;
        tree[2] = true;
        tent[1] = true;
        tent[3 * w + 3] = true;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(&tree));
        out.bytes(&pack(&tent));
        let mut game = crate::load("tents", &out.0).unwrap();
        click(&mut *game, 1, 0, Button::Left);
        click(&mut *game, 3, 3, Button::Left);
        assert!(!game.solved(), "tree without its own tent counted as solved");
        assert!(game.status().starts_with("2 of 2"));
        // Fix it: tent the tree at (2,0) from below instead.
        click(&mut *game, 3, 3, Button::Left);
        click(&mut *game, 1, 0, Button::Left);
        assert!(!game.solved());
    }

    #[test]
    fn touching_tents_are_counted() {
        let (desc, b) = board("w=8,h=8,diff=easy", "touch");
        let mut game = crate::load("tents", &desc).unwrap();
        let i = (0..64).find(|&i| b.tent[i]).unwrap();
        let j = (0..64).find(|&j| {
            !b.tree[j] && !b.tent[j] && j != i && (j % 8).abs_diff(i % 8) <= 1 && (j / 8).abs_diff(i / 8) <= 1
        });
        if let Some(j) = j {
            click(&mut *game, i % 8, i / 8, Button::Left);
            click(&mut *game, j % 8, j / 8, Button::Left);
            assert!(game.status().contains("1 touching"), "{}", game.status());
        }
    }

    #[test]
    fn biggest_preset_is_quick() {
        let start = std::time::Instant::now();
        let (desc, b) = board("w=2000,h=1400,diff=easy", "big");
        let made = start.elapsed();
        let mut game = crate::load("tents", &desc).unwrap();
        assert!(game.solve() && game.solved());
        println!("2000x1400: generated in {made:?}, total {:?}", start.elapsed());
        assert_eq!(b.tent.iter().filter(|t| **t).count(), b.tree.iter().filter(|t| **t).count());
    }
}
