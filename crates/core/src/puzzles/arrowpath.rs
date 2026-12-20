//! Arrow Path: number the cells 1 to w×h so that each number's successor
//! lies somewhere along its cell's arrow.
//!
//! Generation:
//! 1. A random Hamiltonian path whose consecutive cells share a row, column
//!    or diagonal (any distance apart). A walk jumps to unvisited cells along
//!    the eight directions, preferring cells with few onward options (counted
//!    in O(1) from per-line counters of unvisited cells). When it is stuck it
//!    "backbites": it joins its end to an earlier cell on a line through the
//!    end and reverses the tail, which gives it a new end. Boards wider or
//!    taller than [`SINGLE_SIDE`] are cut into blocks of about [`BLOCK`]
//!    cells a side, walked one after another in a serpentine order, each
//!    block's start aligned with the previous block's end.
//! 2. Each cell's arrow points at its successor; the last cell gets a star.
//! 3. Up to [`DEDUCE_LIMIT`] cells, numbers are revealed only where a
//!    solver stalls. It links cells that have one possible successor or one
//!    possible predecessor, with number arithmetic between known numbers and
//!    chains, so the shown numbers force exactly one solution. Above the
//!    limit every [`SHOW_EVERY`]-th number is shown and any numbering that
//!    follows the arrows and the shown numbers wins, unless unique solution
//!    is asked for: then the same solver reveals where it stalls at any
//!    size, finding candidates through [`Far`] and hiding none again.
//!
//! Play is by links (successor pointers). A link is accepted only along the
//! arrow, never into the first cell, and never closing a loop; a cell has at
//! most one link in and one out. So `w×h − 1` links make one chain from the
//! first cell to the starred one, and it is a solution exactly when no
//! chain's shown numbers disagree, which is kept as a counter.
//!
//! Chains are kept with a slot per chain and an offset per cell, so the
//! number of any cell on a chain holding a shown number is known in O(1).
//! A link merges the smaller chain into the larger, an unlink moves the
//! smaller side to a new slot.

use std::collections::BTreeSet;

use crate::cursor::{Cursor, Keyed};
use crate::draw::tint;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct ArrowPath;

const MAX_SIDE: usize = 2000;
/// Sides up to this length are walked in one piece.
const SINGLE_SIDE: usize = 64;
/// The side of a block on boards that are cut into blocks.
const BLOCK: usize = 40;
/// Up to this many cells the shown numbers are proven to force the solution.
const DEDUCE_LIMIT: usize = 20_000;
/// Above [`DEDUCE_LIMIT`], every this-many-th number is shown.
const SHOW_EVERY: usize = 4;
/// Shown numbers that are not needed are hidden again while the number of
/// them times the solver's size (cells plus arrow-to-cell pairs) stays below this.
const PRUNE_WORK: usize = 12_000_000;
const NONE: u32 = u32::MAX;
const STAR: u8 = 8;
/// Below this many pixels per cell no text is drawn.
const TEXT_SCALE: f32 = 9.0;
/// Below this many pixels per cell no arrows are drawn.
const ARROW_SCALE: f32 = 6.0;

/// East, south-east, south, south-west, west, north-west, north, north-east; then the star.
const DIRS: [(isize, isize); 9] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1), (0, 0)];

static ENDS: [&str; 2] = ["corners", "anywhere"];
static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 5),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 5),
    ParamSpec::choice("ends", "Ends", &ENDS, 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for ArrowPath {
    fn id(&self) -> &'static str {
        "arrowpath"
    }
    fn name(&self) -> &'static str {
        "Arrow Path"
    }
    fn blurb(&self) -> &'static str {
        "Number the cells in order so that each number's successor lies somewhere along its arrow."
    }
    fn help(&self) -> &'static str {
        "Drag from a cell to a cell along its arrow (any distance) to link them; the new link replaces links \
         it conflicts with. Right-click a cell to remove its links. Linked chains share a tint, and chains \
         holding a shown number are numbered; a chain whose numbers disagree turns red. Link every cell into \
         one chain from 1 to the star. With unique solution on the shown numbers allow exactly one solution at \
         any size, found by reasoning alone; on boards of thousands of cells more than half of the numbers are shown. With it \
         off that holds up to 20000 cells, while on larger boards every fourth number is shown and any chain \
         that follows the arrows and the shown numbers wins. Keys: the arrows move a frame; Enter picks up its cell, and Enter \
         on another cell along that arrow links the two and goes on from there (on the same cell it puts it \
         down, on a cell it cannot link to it picks that one up instead). X removes the links of the frame's \
         cell."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4x4", "w=4,h=4,ends=corners,unique=on"),
            ("5x5", "w=5,h=5,ends=corners,unique=on"),
            ("6x6", "w=6,h=6,ends=corners,unique=on"),
            ("7x7", "w=7,h=7,ends=anywhere,unique=on"),
            ("10x8", "w=10,h=8,ends=anywhere,unique=on"),
            ("20x15", "w=20,h=15,ends=anywhere,unique=on"),
            ("100x70", "w=100,h=70,ends=anywhere,unique=on"),
            ("1000x700", "w=1000,h=700,ends=anywhere,unique=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let n = w * h;
        let path = hamiltonian(w, h, p.get("ends") == 0, rng)?;
        let mut dir = vec![STAR; n];
        let mut sol = vec![0u32; n];
        for (k, pair) in path.windows(2).enumerate() {
            let (a, b) = (pair[0] as usize, pair[1] as usize);
            let (dx, dy) = ((b % w) as isize - (a % w) as isize, (b / w) as isize - (a / w) as isize);
            dir[a] = DIRS.iter().position(|&d| d == (dx.signum(), dy.signum())).unwrap() as u8;
            sol[a] = k as u32 + 1;
        }
        sol[path[n - 1] as usize] = n as u32;
        let shown = if n <= DEDUCE_LIMIT {
            deduce(w, h, &dir, &sol, rng)
        } else if p.get("unique") == 1 {
            deduce_far(w, h, &dir, &sol, rng)
        } else {
            sol.iter().map(|&k| k as usize % SHOW_EVERY == 1 || k as usize == n).collect()
        };

        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        for pair in dir.chunks(2) {
            out.u8(pair[0] | pair.get(1).map_or(0, |d| d << 4));
        }
        for &k in &sol {
            out.var(k as u64);
        }
        for bits in shown.chunks(8) {
            out.u8(bits.iter().enumerate().fold(0, |b, (i, &s)| b | (s as u8) << i));
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(ArrowGame::new(parse(desc)?)))
    }
}

/// The cells along direction `d` from `c`, nearest first.
fn ray(w: usize, h: usize, c: usize, d: u8) -> impl Iterator<Item = usize> {
    let (dx, dy) = DIRS[d as usize];
    let (mut x, mut y) = ((c % w) as isize, (c / w) as isize);
    std::iter::from_fn(move || {
        if dx == 0 && dy == 0 {
            return None;
        }
        x += dx;
        y += dy;
        (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h).then(|| y as usize * w + x as usize)
    })
}

/// Whether `b` lies along direction `d` from `a`.
fn along(w: usize, a: usize, b: usize, d: u8) -> bool {
    let (ux, uy) = DIRS[d as usize];
    let (dx, dy) = ((b % w) as isize - (a % w) as isize, (b / w) as isize - (a / w) as isize);
    let t = if ux != 0 {
        dx / ux
    } else if uy != 0 {
        dy / uy
    } else {
        return false;
    };
    t > 0 && dx == t * ux && dy == t * uy
}

struct Parsed {
    w: usize,
    h: usize,
    dir: Vec<u8>,
    sol: Vec<u32>,
    shown: Vec<bool>,
}

fn parse(desc: &[u8]) -> Result<Parsed, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(2, MAX_SIDE)?;
    let h = r.range(2, MAX_SIDE)?;
    let n = w * h;
    let mut dir = Vec::with_capacity(n);
    for &b in r.take(n.div_ceil(2))? {
        dir.push(b & 15);
        dir.push(b >> 4);
    }
    dir.truncate(n);
    if dir.iter().any(|&d| d > STAR) {
        return Err(corrupt());
    }
    let mut sol = Vec::with_capacity(n);
    let mut cell = vec![NONE; n + 1];
    for c in 0..n {
        let k = r.range(1, n)?;
        if cell[k] != NONE {
            return Err(corrupt());
        }
        cell[k] = c as u32;
        sol.push(k as u32);
    }
    let bits = r.take(n.div_ceil(8))?;
    let shown: Vec<bool> = (0..n).map(|c| bits[c / 8] >> (c % 8) & 1 == 1).collect();
    for k in 1..n {
        let (a, b) = (cell[k] as usize, cell[k + 1] as usize);
        if !along(w, a, b, dir[a]) {
            return Err(corrupt());
        }
    }
    if dir[cell[n] as usize] != STAR || !shown[cell[1] as usize] || !shown[cell[n] as usize] {
        return Err(corrupt());
    }
    Ok(Parsed { w, h, dir, sol, shown })
}

// ---------------------------------------------------------------------------
// The path.

/// Block boundaries along one side.
fn splits(len: usize) -> Vec<usize> {
    let k = if len <= SINGLE_SIDE { 1 } else { len.div_ceil(BLOCK) };
    (0..=k).map(|i| i * len / k).collect()
}

/// A Hamiltonian path of the board in which consecutive cells share a line.
fn hamiltonian(w: usize, h: usize, corners: bool, rng: &mut Rng) -> Result<Vec<u32>, String> {
    let (xs, ys) = (splits(w), splits(h));
    let (nbx, nby) = (xs.len() - 1, ys.len() - 1);
    let mut blocks = Vec::with_capacity(nbx * nby);
    for by in 0..nby {
        for i in 0..nbx {
            blocks.push((if by % 2 == 0 { i } else { nbx - 1 - i }, by));
        }
    }
    let bounds = |(bx, by): (usize, usize)| (xs[bx], ys[by], xs[bx + 1], ys[by + 1]);
    let start = if corners {
        0
    } else {
        let (x0, y0, x1, y1) = bounds(blocks[0]);
        (y0 + rng.below(y1 - y0)) * w + x0 + rng.below(x1 - x0)
    };
    let target = if corners {
        let (x0, y0, x1, y1) = bounds(*blocks.last().unwrap());
        let found: Vec<usize> = [0, w - 1, (h - 1) * w, h * w - 1]
            .into_iter()
            .filter(|&c| c != start && (x0..x1).contains(&(c % w)) && (y0..y1).contains(&(c / w)))
            .collect();
        Some(found[rng.below(found.len())])
    } else {
        None
    };

    let mut path: Vec<u32> = Vec::with_capacity(w * h);
    for (b, &block) in blocks.iter().enumerate() {
        let (x0, y0, x1, y1) = bounds(block);
        let inside = |c: usize| (x0..x1).contains(&(c % w)) && (y0..y1).contains(&(c / w));
        let last = b + 1 == blocks.len();
        let tgt = if last { target } else { None };
        let s = if b == 0 {
            start
        } else {
            let e = *path.last().unwrap() as usize;
            let options: Vec<usize> =
                (0..8).flat_map(|d| ray(w, h, e, d)).filter(|&c| inside(c) && Some(c) != tgt).collect();
            if options.is_empty() {
                return Err("could not join the blocks of the path".into());
            }
            options[rng.below(options.len())]
        };
        let (bw, bh) = (x1 - x0, y1 - y0);
        let local = |c: usize| (c / w - y0) * bw + c % w - x0;
        let part = walk_block(bw, bh, local(s), tgt.map(local), rng).ok_or("could not build the path")?;
        path.extend(part.into_iter().map(|c| ((y0 + c as usize / bw) * w + x0 + c as usize % bw) as u32));
    }
    // A random reflection, so starts and ends are spread over the corners.
    let (fx, fy) = (rng.below(2) == 1, rng.below(2) == 1);
    for c in path.iter_mut() {
        let (mut x, mut y) = (*c as usize % w, *c as usize / w);
        if fx {
            x = w - 1 - x;
        }
        if fy {
            y = h - 1 - y;
        }
        *c = (y * w + x) as u32;
    }
    Ok(path)
}

fn walk_block(bw: usize, bh: usize, start: usize, target: Option<usize>, rng: &mut Rng) -> Option<Vec<u32>> {
    (0..64).find_map(|_| Walk::new(bw, bh).run(start, target, rng))
}

/// A walk over one block, with counts of unvisited cells per line.
struct Walk {
    w: usize,
    h: usize,
    row: Vec<u32>,
    col: Vec<u32>,
    diag: Vec<u32>,
    anti: Vec<u32>,
    pos: Vec<u32>,
    path: Vec<u32>,
}

impl Walk {
    fn new(w: usize, h: usize) -> Walk {
        let mut diag = vec![0; w + h - 1];
        let mut anti = vec![0; w + h - 1];
        for y in 0..h {
            for x in 0..w {
                diag[x + h - 1 - y] += 1;
                anti[x + y] += 1;
            }
        }
        Walk { w, h, row: vec![w as u32; h], col: vec![h as u32; w], diag, anti, pos: vec![NONE; w * h], path: vec![] }
    }

    /// Onward options of an unvisited cell.
    fn degree(&self, c: usize) -> u32 {
        let (x, y) = (c % self.w, c / self.w);
        self.row[y] + self.col[x] + self.diag[x + self.h - 1 - y] + self.anti[x + y] - 4
    }

    fn visit(&mut self, c: usize) {
        let (x, y) = (c % self.w, c / self.w);
        self.row[y] -= 1;
        self.col[x] -= 1;
        self.diag[x + self.h - 1 - y] -= 1;
        self.anti[x + y] -= 1;
        self.pos[c] = self.path.len() as u32;
        self.path.push(c as u32);
    }

    fn run(mut self, start: usize, target: Option<usize>, rng: &mut Rng) -> Option<Vec<u32>> {
        let (w, h, m) = (self.w, self.h, self.w * self.h);
        let noise = 8 * w.max(h);
        let mut backbites = 0;
        let cap = 40 * (w + h) + 100;
        self.visit(start);
        let mut options: Vec<usize> = Vec::new();
        while self.path.len() < m {
            let cur = *self.path.last().unwrap() as usize;
            let last_one = self.path.len() + 1 == m;
            let mut best = (u32::MAX, NONE as usize);
            for d in 0..8 {
                for c in ray(w, h, cur, d) {
                    if self.pos[c] == NONE && (Some(c) != target || last_one) {
                        let score = self.degree(c) + rng.below(noise) as u32;
                        if score < best.0 {
                            best = (score, c);
                        }
                    }
                }
            }
            if best.1 != NONE as usize {
                self.visit(best.1);
                continue;
            }
            // Stuck: join the end to an earlier cell on one of its lines and reverse the tail.
            backbites += 1;
            if backbites > cap {
                return None;
            }
            let len = self.path.len();
            options.clear();
            options.extend(
                (0..8)
                    .flat_map(|d| ray(w, h, cur, d))
                    .filter(|&c| self.pos[c] != NONE && (self.pos[c] as usize) + 2 < len),
            );
            if options.is_empty() {
                return None;
            }
            let i = self.pos[options[rng.below(options.len())]] as usize;
            self.path[i + 1..].reverse();
            for j in i + 1..len {
                self.pos[self.path[j] as usize] = j as u32;
            }
        }
        Some(self.path)
    }
}

// ---------------------------------------------------------------------------
// The solver that chooses the shown numbers.

struct Deduce<'a> {
    w: usize,
    h: usize,
    n: usize,
    dir: &'a [u8],
    /// Cells whose arrow passes over each cell, in compressed rows.
    poff: Vec<u32>,
    plist: Vec<u32>,
    succ: Vec<u32>,
    pred: Vec<u32>,
    /// Union-find over chains (by size, no compression); roots hold the rest.
    parent: Vec<u32>,
    head: Vec<u32>,
    tail: Vec<u32>,
    len: Vec<u32>,
    num: Vec<u32>,
    cell: Vec<u32>,
    known: BTreeSet<u32>,
    queue: Vec<u32>,
    queued: Vec<bool>,
    links: usize,
    /// The index for large boards, used instead of `plist`.
    far: Option<Box<Far>>,
}

/// Choose numbers to show so that linking forced cells solves the board:
/// wherever the solver stalls, reveal a number near the middle of the
/// longest run of unknown numbers; then, where that is cheap enough
/// ([`PRUNE_WORK`]), hide again every shown number that is not needed.
fn deduce(w: usize, h: usize, dir: &[u8], sol: &[u32], rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let mut s = Deduce::new(w, h, dir);
    let mut shown = vec![false; n];
    for (c, &k) in sol.iter().enumerate() {
        shown[c] = k == 1 || k as usize == n;
    }
    let complete = s.run(&mut shown, sol, Some(rng));
    debug_assert!(complete);
    let mut order: Vec<usize> = (0..n).filter(|&c| shown[c] && sol[c] != 1 && sol[c] as usize != n).collect();
    if order.len() * (n + s.plist.len()) <= PRUNE_WORK {
        rng.shuffle(&mut order);
        for c in order {
            shown[c] = false;
            if !s.run(&mut shown, sol, None) {
                shown[c] = true;
            }
        }
    }
    shown
}

/// [`deduce`] for large boards: no shown number is hidden again, and the
/// solver's work at a cell does not grow with the board (see [`Far`]).
fn deduce_far(w: usize, h: usize, dir: &[u8], sol: &[u32], rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let mut s = Deduce::new_far(w, h, dir);
    let mut shown: Vec<bool> = sol.iter().map(|&k| k == 1 || k as usize == n).collect();
    let complete = s.run(&mut shown, sol, Some(rng));
    debug_assert!(complete);
    shown
}

impl<'a> Deduce<'a> {
    fn new_far(w: usize, h: usize, dir: &'a [u8]) -> Self {
        let mut s = Deduce::empty(w, h, dir, vec![], vec![]);
        s.far = Some(Box::new(Far::new(w, h)));
        s
    }

    fn new(w: usize, h: usize, dir: &'a [u8]) -> Self {
        let n = w * h;
        let mut poff = vec![0u32; n + 1];
        for (c, &dc) in dir.iter().enumerate() {
            for d in ray(w, h, c, dc) {
                poff[d + 1] += 1;
            }
        }
        for i in 0..n {
            poff[i + 1] += poff[i];
        }
        let mut next = poff.clone();
        let mut plist = vec![0u32; poff[n] as usize];
        for (c, &dc) in dir.iter().enumerate() {
            for d in ray(w, h, c, dc) {
                plist[next[d] as usize] = c as u32;
                next[d] += 1;
            }
        }
        Deduce::empty(w, h, dir, poff, plist)
    }

    fn empty(w: usize, h: usize, dir: &'a [u8], poff: Vec<u32>, plist: Vec<u32>) -> Self {
        Deduce {
            w,
            h,
            n: w * h,
            dir,
            poff,
            plist,
            succ: vec![],
            pred: vec![],
            parent: vec![],
            head: vec![],
            tail: vec![],
            len: vec![],
            num: vec![],
            cell: vec![],
            known: BTreeSet::new(),
            queue: vec![],
            queued: vec![],
            links: 0,
            far: None,
        }
    }

    /// Solve from the shown numbers. With `rng`, reveal a number (marking
    /// it shown) whenever the solver stalls; without, give up there. Returns
    /// whether every link was found.
    fn run(&mut self, shown: &mut [bool], sol: &[u32], mut rng: Option<&mut Rng>) -> bool {
        let n = self.n;
        self.succ = vec![NONE; n];
        self.pred = vec![NONE; n];
        self.parent = (0..n as u32).collect();
        self.head = (0..n as u32).collect();
        self.tail = (0..n as u32).collect();
        self.len = vec![1; n];
        self.num = vec![0; n];
        self.cell = vec![NONE; n + 2];
        self.known.clear();
        self.queue = (0..n as u32).rev().collect();
        self.queued = vec![true; n];
        self.links = 0;
        if let Some(far) = self.far.as_deref_mut() {
            far.reset(self.dir);
        }
        for c in 0..n {
            if shown[c] && self.num[c] == 0 {
                self.reveal(c, sol[c]);
            }
        }
        let mut by_number = vec![0u32; n + 1];
        for (c, &k) in sol.iter().enumerate() {
            by_number[k as usize] = c as u32;
        }
        // Runs of unknown numbers as (length, first), longest first; stale
        // entries are split by the numbers found since when they come up.
        let mut gaps = std::collections::BinaryHeap::new();
        gaps.push((n as u32 - 2, 2u32));
        loop {
            while let Some(c) = self.queue.pop() {
                self.queued[c as usize] = false;
                self.examine(c as usize);
            }
            if self.links == n - 1 {
                return true;
            }
            let Some(rng) = rng.as_deref_mut() else { return false };
            let mut pick = None;
            while let Some((len, lo)) = gaps.pop() {
                let hi = lo + len - 1;
                let inside: Vec<u32> = self.known.range(lo..=hi).copied().collect();
                if !inside.is_empty() {
                    let mut from = lo;
                    for k in inside.into_iter().chain([hi + 1]) {
                        if k > from {
                            gaps.push((k - from, from));
                        }
                        from = k + 1;
                    }
                    continue;
                }
                let third = len / 3;
                let v = lo + third + rng.below((len - 2 * third) as usize) as u32;
                if v > lo {
                    gaps.push((v - lo, lo));
                }
                if v < hi {
                    gaps.push((hi - v, v + 1));
                }
                pick = Some(by_number[v as usize] as usize);
                break;
            }
            if let Some(c) = pick {
                shown[c] = true;
                self.reveal(c, sol[c]);
            } else {
                // Every cell is numbered, so the remaining links follow by arithmetic.
                let before = self.links;
                for c in 0..n {
                    self.push(c);
                }
                while let Some(c) = self.queue.pop() {
                    self.queued[c as usize] = false;
                    self.examine(c as usize);
                }
                assert!(self.links > before, "the solver stalled on a fully numbered board");
            }
        }
    }
    fn find(&self, mut c: usize) -> usize {
        while self.parent[c] as usize != c {
            c = self.parent[c] as usize;
        }
        c
    }

    fn preds(&self, d: usize) -> &[u32] {
        &self.plist[self.poff[d] as usize..self.poff[d + 1] as usize]
    }

    fn push(&mut self, c: usize) {
        if !self.queued[c] {
            self.queued[c] = true;
            self.queue.push(c as u32);
        }
    }

    /// Whether the tail `c` may be linked to the head `d` as far as is known.
    fn compat(&self, c: usize, d: usize) -> bool {
        let (rc, rd) = (self.find(c), self.find(d));
        if rc == rd {
            return false;
        }
        match (self.num[c], self.num[d]) {
            (0, 0) => (self.len[rc] + self.len[rd]) as usize + 2 <= self.n,
            (k, 0) => {
                // d's chain takes k+1..=k+l; then k+l+1, if known, must follow its tail.
                let l = self.len[rd];
                if (k + l) as usize > self.n || self.any_known(k + 1, k + l) {
                    return false;
                }
                let e = self.cell[(k + l + 1) as usize];
                let t = self.tail[rd] as usize;
                e == NONE || along(self.w, t, e as usize, self.dir[t])
            }
            (0, m) => {
                // c's chain takes m-l..m; then m-l-1, if known, must lead to its head.
                let l = self.len[rc];
                if m <= l || self.any_known(m - l, m - 1) {
                    return false;
                }
                let e = self.cell[(m - l - 1) as usize];
                let hd = self.head[rc] as usize;
                e == NONE || along(self.w, e as usize, hd, self.dir[e as usize])
            }
            (k, m) => m == k + 1,
        }
    }

    /// Whether some number of `lo..=hi` is known. Short runs are read from
    /// `cell`, which is much faster than asking the ordered set.
    fn any_known(&self, lo: u32, hi: u32) -> bool {
        if hi - lo < 32 {
            self.cell[lo as usize..=hi as usize].iter().any(|&c| c != NONE)
        } else {
            self.known.range(lo..=hi).next().is_some()
        }
    }

    /// Number the chain through `c`, given that `c` has number `k`.
    fn number(&mut self, c: usize, k: u32) {
        let mut x = c;
        let mut v = k;
        loop {
            self.num[x] = v;
            self.cell[v as usize] = x as u32;
            self.known.insert(v);
            if let Some(far) = self.far.as_deref_mut() {
                far.numbered(x, self.dir[x]);
            }
            if self.pred[x] == NONE || (self.far.is_some() && self.num[self.pred[x] as usize] != 0) {
                break;
            }
            x = self.pred[x] as usize;
            v -= 1;
        }
        let (lo, mut x, mut v) = (v, c, k);
        while self.succ[x] != NONE && (self.far.is_none() || self.num[self.succ[x] as usize] == 0) {
            x = self.succ[x] as usize;
            v += 1;
            self.num[x] = v;
            self.cell[v as usize] = x as u32;
            self.known.insert(v);
            if let Some(far) = self.far.as_deref_mut() {
                far.numbered(x, self.dir[x]);
            }
        }
        // The nearest known numbers on either side: their candidates look
        // ahead to these numbers.
        // Through the index only the part without numbers is walked, so the
        // chain's numbers end at its ends. An end whose neighbour in number
        // is known is as good as linked: nothing else need look at it.
        let (lo, v) = if self.far.is_some() {
            let r = self.find(c);
            let (hd, tl) = (self.head[r] as usize, self.tail[r] as usize);
            let (lo, v) = (self.num[hd], self.num[tl]);
            if lo > 1 && self.cell[lo as usize - 1] != NONE {
                self.taken(self.cell[lo as usize - 1] as usize, hd);
            }
            if (v as usize) < self.n && self.cell[v as usize + 1] != NONE {
                self.taken(tl, self.cell[v as usize + 1] as usize);
            }
            (lo, v)
        } else {
            (lo, v)
        };
        let below = self.known.range(..lo).next_back().copied();
        let above = self.known.range(v + 1..).next().copied();
        if self.far.is_some() {
            // There the ends of those chains are what can be linked.
            if let Some(k) = below {
                let r = self.find(self.cell[k as usize] as usize);
                self.push(self.tail[r] as usize);
            }
            if let Some(k) = above {
                let r = self.find(self.cell[k as usize] as usize);
                self.push(self.head[r] as usize);
            }
        } else {
            for k in below.into_iter().chain(above) {
                self.push(self.cell[k as usize] as usize);
            }
        }
    }

    fn reveal(&mut self, c: usize, k: u32) {
        self.number(c, k);
        self.touch_ends(c);
    }

    /// Re-examine the ends of the chain through `c` and the cells that could link to them.
    fn touch_ends(&mut self, c: usize) {
        let r = self.find(c);
        let (hd, tl) = (self.head[r] as usize, self.tail[r] as usize);
        self.push(hd);
        self.push(tl);
        if self.far.is_some() {
            self.wake(hd, true);
            self.wake(tl, false);
            return;
        }
        for i in self.poff[hd]..self.poff[hd + 1] {
            let x = self.plist[i as usize] as usize;
            if self.succ[x] == NONE {
                self.push(x);
            }
        }
        for y in ray(self.w, self.h, tl, self.dir[tl]) {
            if self.pred[y] == NONE {
                self.push(y);
            }
        }
    }

    fn link(&mut self, c: usize, d: usize) {
        self.succ[c] = d as u32;
        self.pred[d] = c as u32;
        self.links += 1;
        let (rc, rd) = (self.find(c), self.find(d));
        let (big, small) = if self.len[rc] >= self.len[rd] { (rc, rd) } else { (rd, rc) };
        self.parent[small] = big as u32;
        self.len[big] += self.len[small];
        self.head[big] = self.head[rc];
        self.tail[big] = self.tail[rd];
        match (self.num[c], self.num[d]) {
            (k, 0) if k != 0 => self.number(d, k + 1),
            (0, m) if m != 0 => self.number(c, m - 1),
            _ => {}
        }
        if let Some(far) = self.far.as_deref_mut() {
            far.linked(c, d, self.dir[c]);
            self.wake(d, true);
            self.wake(c, false);
        } else {
            for i in self.poff[d]..self.poff[d + 1] {
                let x = self.plist[i as usize] as usize;
                if self.succ[x] == NONE {
                    self.push(x);
                }
            }
            for y in ray(self.w, self.h, c, self.dir[c]) {
                if self.pred[y] == NONE {
                    self.push(y);
                }
            }
        }
        self.touch_ends(c);
    }

    /// Take `c` and `d`, which are to be linked, from the open cells.
    fn taken(&mut self, c: usize, d: usize) {
        if let Some(far) = self.far.as_deref_mut() {
            far.linked(c, d, self.dir[c]);
        }
    }

    /// Re-examine the cells that had `c` as one of two candidates: as a
    /// successor with `into`, as a predecessor without.
    fn wake(&mut self, c: usize, into: bool) {
        let Some(far) = self.far.as_deref_mut() else { return };
        let watch = if into { &mut far.into } else { &mut far.out_of };
        while let Some(x) = watch.take(c) {
            if !self.queued[x] {
                self.queued[x] = true;
                self.queue.push(x as u32);
            }
        }
    }

    /// [`Deduce::examine`] through the index: two candidates are enough to
    /// wait until one of them changes.
    fn examine_far(&mut self, c: usize) {
        let n = self.n as u32;
        if self.succ[c] == NONE && self.dir[c] != STAR && self.num[c] != n {
            let k = self.num[c] as usize;
            let mut found = Two::default();
            if k != 0 && self.cell[k + 1] != NONE {
                found.add(self.cell[k + 1] as usize);
            } else {
                let far = self.far.as_deref().unwrap();
                far.heads_along(c, self.dir[c], k != 0, |y| !self.compat(c, y) || found.add(y));
            }
            debug_assert!(found.count > 0, "no successor left for cell {c}");
            if found.count == 1 {
                self.link(c, found.cells[0]);
            } else {
                self.far.as_deref_mut().unwrap().into.add(c, found.cells);
            }
        }
        if self.pred[c] == NONE && self.num[c] != 1 {
            let k = self.num[c] as usize;
            let mut found = Two::default();
            if k != 0 && self.cell[k - 1] != NONE {
                found.add(self.cell[k - 1] as usize);
            } else {
                let far = self.far.as_deref().unwrap();
                far.tails_into(c, k != 0, |x| !self.compat(x, c) || found.add(x));
            }
            debug_assert!(found.count > 0, "no predecessor left for cell {c}");
            if found.count == 1 {
                self.link(found.cells[0], c);
            } else {
                self.far.as_deref_mut().unwrap().out_of.add(c, found.cells);
            }
        }
    }

    fn examine(&mut self, c: usize) {
        if self.far.is_some() {
            return self.examine_far(c);
        }
        let n = self.n as u32;
        if self.succ[c] == NONE && self.dir[c] != STAR && self.num[c] != n {
            let k = self.num[c];
            let (mut count, mut only) = (0, 0);
            if k != 0 && self.cell[k as usize + 1] != NONE {
                (count, only) = (1, self.cell[k as usize + 1] as usize);
            } else {
                for y in ray(self.w, self.h, c, self.dir[c]) {
                    if self.pred[y] == NONE && self.compat(c, y) {
                        count += 1;
                        only = y;
                        if count > 1 {
                            break;
                        }
                    }
                }
            }
            debug_assert!(count > 0, "no successor left for cell {c}");
            if count == 1 {
                self.link(c, only);
            }
        }
        if self.pred[c] == NONE && self.num[c] != 1 {
            let (mut count, mut only) = (0, 0);
            for &x in self.preds(c) {
                let x = x as usize;
                if self.succ[x] == NONE && self.compat(x, c) {
                    count += 1;
                    only = x;
                    if count > 1 {
                        break;
                    }
                }
            }
            debug_assert!(count > 0, "no predecessor left for cell {c}");
            if count == 1 {
                self.link(only, c);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The solver's index for large boards.

/// Up to two candidates of a cell.
#[derive(Default)]
struct Two {
    count: usize,
    cells: [usize; 2],
}

impl Two {
    /// Takes a candidate; whether another one is wanted.
    fn add(&mut self, c: usize) -> bool {
        self.cells[self.count] = c;
        self.count += 1;
        self.count < 2
    }
}

/// Call `f` for the set bits of `lo..hi`, upwards or downwards, while it
/// returns true; whether it always did.
fn scan(bits: &[u64], lo: usize, hi: usize, down: bool, mut f: impl FnMut(usize) -> bool) -> bool {
    if lo >= hi {
        return true;
    }
    let (first, last) = (lo / 64, (hi - 1) / 64);
    for i in 0..=last - first {
        let at = if down { last - i } else { first + i };
        let mut word = bits[at];
        if at == first {
            word &= !0 << (lo % 64);
        }
        if at == last {
            word &= !0 >> (63 - (hi - 1) % 64);
        }
        while word != 0 {
            let b = if down { 63 - word.leading_zeros() } else { word.trailing_zeros() };
            word &= !(1 << b);
            if !f(at * 64 + b as usize) {
                return false;
            }
        }
    }
    true
}

/// For each cell the cells waiting for it to change, each of them once, in
/// one pool.
struct Watch {
    first: Vec<u32>,
    /// (waiting cell, next entry); freed entries are chained from `free`.
    pool: Vec<(u32, u32)>,
    free: u32,
    /// The two cells each cell is waiting for.
    on: Vec<[u32; 2]>,
}

impl Watch {
    fn new(n: usize) -> Watch {
        Watch { first: vec![NONE; n], pool: Vec::new(), free: NONE, on: vec![[NONE; 2]; n] }
    }

    /// `who` waits for `candidates`, its first two.
    fn add(&mut self, who: usize, candidates: [usize; 2]) {
        let before = self.on[who];
        self.on[who] = candidates.map(|c| c as u32);
        for at in candidates {
            if before.contains(&(at as u32)) {
                continue;
            }
            let entry = (who as u32, self.first[at]);
            self.first[at] = if self.free != NONE {
                let i = self.free;
                self.free = self.pool[i as usize].1;
                self.pool[i as usize] = entry;
                i
            } else {
                self.pool.push(entry);
                self.pool.len() as u32 - 1
            };
        }
    }

    fn take(&mut self, at: usize) -> Option<usize> {
        let i = self.first[at];
        if i == NONE {
            return None;
        }
        let (who, next) = self.pool[i as usize];
        self.first[at] = next;
        self.pool[i as usize].1 = self.free;
        self.free = i;
        for slot in &mut self.on[who as usize] {
            if *slot == at as u32 {
                *slot = NONE;
            }
        }
        Some(who as usize)
    }
}

/// The cells still open to a link, as bit sets laid out along the four kinds
/// of line (rows, falling diagonals, columns, rising diagonals, in the order
/// of [`DIRS`]), so that a ray is read 64 places at a time. `heads` have no
/// link in; `tails[d]` have the arrow `d` and no link out. The second of each
/// pair holds only those without a number: a numbered cell can be linked to a
/// numbered one only when their numbers follow, which the solver looks up.
struct Far {
    w: usize,
    h: usize,
    heads: [[Vec<u64>; 2]; 4],
    tails: [[Vec<u64>; 2]; 8],
    into: Watch,
    out_of: Watch,
}

impl Far {
    fn new(w: usize, h: usize) -> Far {
        let set = |o: usize| {
            let bits = match o {
                0 | 2 => w * h,
                _ => (w + h) * h,
            };
            [vec![0u64; bits.div_ceil(64)], vec![0u64; bits.div_ceil(64)]]
        };
        Far {
            w,
            h,
            heads: std::array::from_fn(set),
            tails: std::array::from_fn(|d| set(d % 4)),
            into: Watch::new(w * h),
            out_of: Watch::new(w * h),
        }
    }

    /// The bit of cell `c` in the layout of the lines `o`.
    fn bit(&self, o: usize, c: usize) -> usize {
        let (x, y) = (c % self.w, c / self.w);
        match o {
            0 => c,
            1 => (x + self.h - 1 - y) * self.h + y,
            2 => x * self.h + y,
            _ => (x + y) * self.h + y,
        }
    }

    fn cell(&self, o: usize, bit: usize) -> usize {
        let (line, y) = (bit / self.h, bit % self.h);
        match o {
            0 => bit,
            1 => y * self.w + line + y + 1 - self.h,
            2 => y * self.w + line,
            _ => y * self.w + line - y,
        }
    }

    fn put(&mut self, set: fn(&mut Far, usize) -> &mut [Vec<u64>; 2], i: usize, c: usize, on: [Option<bool>; 2]) {
        let b = self.bit(i % 4, c);
        for (bits, on) in set(self, i).iter_mut().zip(on) {
            match on {
                Some(true) => bits[b / 64] |= 1 << (b % 64),
                Some(false) => bits[b / 64] &= !(1 << (b % 64)),
                None => {}
            }
        }
    }

    fn head(&mut self, c: usize, on: [Option<bool>; 2]) {
        for o in 0..4 {
            self.put(|f, o| &mut f.heads[o], o, c, on);
        }
    }

    fn tail(&mut self, c: usize, d: u8, on: [Option<bool>; 2]) {
        if d != STAR {
            self.put(|f, d| &mut f.tails[d], d as usize, c, on);
        }
    }

    /// Every cell open and without a number.
    fn reset(&mut self, dir: &[u8]) {
        for (c, &d) in dir.iter().enumerate() {
            self.head(c, [Some(true); 2]);
            self.tail(c, d, [Some(true); 2]);
        }
    }

    fn numbered(&mut self, c: usize, d: u8) {
        self.head(c, [None, Some(false)]);
        self.tail(c, d, [None, Some(false)]);
    }

    fn linked(&mut self, c: usize, d: usize, arrow: u8) {
        self.head(d, [Some(false); 2]);
        self.tail(c, arrow, [Some(false); 2]);
    }

    /// The part of `bits` beyond cell `c` in direction `d`, nearest first.
    fn beyond(&self, bits: &[u64], c: usize, d: usize, f: &mut dyn FnMut(usize) -> bool) -> bool {
        let o = d % 4;
        let stride = if o == 0 { self.w } else { self.h };
        let at = self.bit(o, c);
        let start = at - at % stride;
        let (lo, hi) = if d < 4 { (at + 1, start + stride) } else { (start, at) };
        scan(bits, lo, hi, d >= 4, |b| f(self.cell(o, b)))
    }

    /// The open heads along the arrow `d` of `c`; for a numbered `c` only
    /// those without a number.
    fn heads_along(&self, c: usize, d: u8, numbered: bool, mut f: impl FnMut(usize) -> bool) {
        self.beyond(&self.heads[d as usize % 4][numbered as usize], c, d as usize, &mut f);
    }

    /// The open tails whose arrows pass over `c`, likewise.
    fn tails_into(&self, c: usize, numbered: bool, mut f: impl FnMut(usize) -> bool) {
        for d in 0..8 {
            if !self.beyond(&self.tails[d][numbered as usize], c, (d + 4) % 8, &mut f) {
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Play.

#[derive(Clone, Copy, Default)]
struct Chain {
    head: u32,
    tail: u32,
    len: u32,
    /// Shown numbers on the chain, and the sum and sum of squares of the
    /// number each implies for offset 0. They agree when `cnt·q = s²`.
    cnt: u32,
    s: i128,
    q: i128,
}

#[derive(Clone, Copy)]
enum Op {
    Link(u32, u32),
    Unlink(u32, u32),
}

struct ArrowGame {
    w: usize,
    h: usize,
    n: usize,
    dir: Vec<u8>,
    sol: Vec<u32>,
    shown: Vec<bool>,
    /// Cell by solution number (index 0 unused).
    order: Vec<u32>,
    succ: Vec<u32>,
    pred: Vec<u32>,
    links: usize,
    slot: Vec<u32>,
    off: Vec<i64>,
    chains: Vec<Chain>,
    free: Vec<u32>,
    /// Chains whose shown numbers disagree or do not fit in 1..=n.
    bad: usize,
    /// The cell a left drag started on.
    from: Option<u32>,
    /// The cell picked up with the keyboard.
    held: Option<usize>,
    cursor: Cursor,
}

impl ArrowGame {
    fn new(p: Parsed) -> ArrowGame {
        let n = p.w * p.h;
        let mut order = vec![0u32; n + 1];
        for (c, &k) in p.sol.iter().enumerate() {
            order[k as usize] = c as u32;
        }
        let chains = (0..n)
            .map(|c| {
                let mut ch = Chain { head: c as u32, tail: c as u32, len: 1, ..Chain::default() };
                if p.shown[c] {
                    let b = p.sol[c] as i128;
                    (ch.cnt, ch.s, ch.q) = (1, b, b * b);
                }
                ch
            })
            .collect();
        ArrowGame {
            w: p.w,
            h: p.h,
            n,
            dir: p.dir,
            sol: p.sol,
            shown: p.shown,
            order,
            succ: vec![NONE; n],
            pred: vec![NONE; n],
            links: 0,
            slot: (0..n as u32).collect(),
            off: vec![0; n],
            chains,
            free: Vec::new(),
            bad: 0,
            from: None,
            held: None,
            cursor: Cursor::new(p.w, p.h),
        }
    }

    fn is_bad(&self, slot: u32) -> bool {
        let ch = &self.chains[slot as usize];
        if ch.cnt == 0 {
            return false;
        }
        if ch.cnt as i128 * ch.q != ch.s * ch.s {
            return true;
        }
        let base = ch.s / ch.cnt as i128;
        base + (self.off[ch.head as usize] as i128) < 1 || base + self.off[ch.tail as usize] as i128 > self.n as i128
    }

    /// The number shown on a cell, if its chain holds agreeing shown numbers.
    fn number(&self, c: usize) -> Option<u64> {
        if self.shown[c] {
            return Some(self.sol[c] as u64);
        }
        let ch = &self.chains[self.slot[c] as usize];
        if ch.cnt == 0 || self.is_bad(self.slot[c]) {
            return None;
        }
        Some((ch.s / ch.cnt as i128 + self.off[c] as i128) as u64)
    }

    fn give(&mut self, c: usize, slot: u32, sign: i128) {
        if self.shown[c] {
            let b = self.sol[c] as i128 - self.off[c] as i128;
            let ch = &mut self.chains[slot as usize];
            ch.cnt = (ch.cnt as i128 + sign) as u32;
            ch.s += sign * b;
            ch.q += sign * b * b;
        }
    }

    fn link(&mut self, c: usize, d: usize) {
        let (a, b) = (self.slot[c], self.slot[d]);
        self.bad -= self.is_bad(a) as usize + self.is_bad(b) as usize;
        self.succ[c] = d as u32;
        self.pred[d] = c as u32;
        self.links += 1;
        let (ca, cb) = (self.chains[a as usize], self.chains[b as usize]);
        let keep = if ca.len >= cb.len {
            let (mut x, mut o) = (d, self.off[c] + 1);
            loop {
                (self.slot[x], self.off[x]) = (a, o);
                self.give(x, a, 1);
                if x == cb.tail as usize {
                    break;
                }
                x = self.succ[x] as usize;
                o += 1;
            }
            self.chains[a as usize].tail = cb.tail;
            self.free.push(b);
            a
        } else {
            let (mut x, mut o) = (c, self.off[d] - 1);
            loop {
                (self.slot[x], self.off[x]) = (b, o);
                self.give(x, b, 1);
                if x == ca.head as usize {
                    break;
                }
                x = self.pred[x] as usize;
                o -= 1;
            }
            self.chains[b as usize].head = ca.head;
            self.free.push(a);
            b
        };
        self.chains[keep as usize].len = ca.len + cb.len;
        self.bad += self.is_bad(keep) as usize;
    }

    fn unlink(&mut self, c: usize, d: usize) {
        let s = self.slot[c];
        self.bad -= self.is_bad(s) as usize;
        self.succ[c] = NONE;
        self.pred[d] = NONE;
        self.links -= 1;
        let ch = self.chains[s as usize];
        let k1 = (self.off[c] - self.off[ch.head as usize] + 1) as u32;
        let k2 = ch.len - k1;
        let new = match self.free.pop() {
            Some(f) => f,
            None => {
                self.chains.push(Chain::default());
                self.chains.len() as u32 - 1
            }
        };
        self.chains[new as usize] = Chain::default();
        let (first, last, step_back) = if k1 <= k2 { (c, ch.head, true) } else { (d, ch.tail, false) };
        let mut x = first;
        loop {
            self.give(x, s, -1);
            self.slot[x] = new;
            self.give(x, new, 1);
            if x == last as usize {
                break;
            }
            x = if step_back { self.pred[x] } else { self.succ[x] } as usize;
        }
        let (old, moved) =
            (&mut self.chains[s as usize], if k1 <= k2 { (ch.head, c as u32, k1) } else { (d as u32, ch.tail, k2) });
        if k1 <= k2 {
            (old.head, old.len) = (d as u32, k2);
        } else {
            (old.tail, old.len) = (c as u32, k1);
        }
        let n = &mut self.chains[new as usize];
        (n.head, n.tail, n.len) = moved;
        self.bad += self.is_bad(s) as usize + self.is_bad(new) as usize;
    }

    /// The ops that link `c` to `d`, replacing conflicting links, if allowed.
    fn link_ops(&self, c: usize, d: usize) -> Option<Vec<Op>> {
        if self.succ[c] == d as u32 || !along(self.w, c, d, self.dir[c]) || d == self.order[1] as usize {
            return None;
        }
        // The same chain with d before c would close a loop.
        if self.slot[c] == self.slot[d] && self.off[d] <= self.off[c] {
            return None;
        }
        let mut ops = Vec::with_capacity(3);
        if self.succ[c] != NONE {
            ops.push(Op::Unlink(c as u32, self.succ[c]));
        }
        if self.pred[d] != NONE {
            ops.push(Op::Unlink(self.pred[d], d as u32));
        }
        ops.push(Op::Link(c as u32, d as u32));
        Some(ops)
    }

    /// What a right click does to a cell: its links are removed.
    fn unlink_cell(&self, c: usize) -> Act<Vec<Op>> {
        let mut ops = Vec::new();
        if self.pred[c] != NONE {
            ops.push(Op::Unlink(self.pred[c], c as u32));
        }
        if self.succ[c] != NONE {
            ops.push(Op::Unlink(c as u32, self.succ[c]));
        }
        if ops.is_empty() { Act::None } else { Act::Move(ops) }
    }

    /// Enter on cell `c`: the two ends of a drag, one press each. The second
    /// cell is held in turn, so a path is followed press by press.
    fn pick(&mut self, c: usize) -> Act<Vec<Op>> {
        let Some(h) = self.held.replace(c) else { return Act::Redraw };
        if h == c {
            self.held = None;
            return Act::Redraw;
        }
        match self.link_ops(h, c) {
            Some(ops) => {
                if self.dir[c] == STAR {
                    self.held = None;
                }
                Act::Move(ops)
            }
            None => Act::Redraw,
        }
    }

    fn tint_index(&self, c: usize) -> usize {
        let head = self.chains[self.slot[c] as usize].head as u64;
        (head.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize % (PALETTE.len() - 1)
    }

    fn fill(&self, c: usize, t: &Theme) -> u32 {
        let s = self.slot[c];
        if self.chains[s as usize].len < 2 {
            t.cell
        } else if self.is_bad(s) {
            t.err_bg
        } else {
            tint(PALETTE[self.tint_index(c)], t.cell, 40, 100)
        }
    }

    fn centre(&self, c: usize) -> (f32, f32) {
        ((c % self.w) as f32 + 0.5, (c / self.w) as f32 + 0.5)
    }
}

impl Rules for ArrowGame {
    type Move = Vec<Op>;

    /// The cells of its chain; of a very long one, the first stands for all.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let c = y * self.w + x;
        if x >= self.w || y >= self.h || self.chains[self.slot[c] as usize].len < 2 || !self.is_bad(self.slot[c]) {
            return Vec::new();
        }
        let chain = &self.chains[self.slot[c] as usize];
        let next = |&c: &u32| Some(self.succ[c as usize]).filter(|&d| d != NONE);
        let cells = std::iter::successors(Some(chain.head), next).take(if chain.len > 256 { 1 } else { 256 });
        cells.map(|c| (c as usize % self.w, c as usize / self.w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &Vec<Op>) -> Option<String> {
        let at = |i: u32| format!("r{}c{}", i as usize / self.w + 1, i as usize % self.w + 1);
        let link = mv.iter().find_map(|op| match *op {
            Op::Link(c, d) => Some((c, d)),
            Op::Unlink(..) => None,
        });
        match (link, mv.as_slice()) {
            (Some((c, d)), _) => Some(format!("{} to {}", at(c), at(d))),
            (None, &[Op::Unlink(c, d)]) => Some(format!("cut {}-{}", at(c), at(d))),
            (None, []) => None,
            (None, ops) => Some(format!("{} links cut", ops.len())),
        }
    }

    fn input(&mut self, input: &Input) -> Act<Vec<Op>> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                self.held = None;
                let act = match button {
                    Button::Left => {
                        self.from = cell.map(|c| c as u32);
                        if cell.is_some() { Act::Redraw } else { Act::None }
                    }
                    Button::Right => cell.map_or(Act::None, |c| self.unlink_cell(c)),
                    Button::Middle => Act::None,
                };
                act.or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(c, Button::Left) => self.pick(c),
                Keyed::Press(c, _) => self.unlink_cell(c),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Up { x, y, .. } => {
                let Some(c) = self.from.take() else { return Act::None };
                match cell_at(x, y, self.w, self.h).and_then(|d| self.link_ops(c as usize, d)) {
                    Some(ops) => Act::Move(ops),
                    None => Act::Redraw,
                }
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Vec<Op>) -> Vec<Op> {
        let mut inverse = Vec::with_capacity(mv.len());
        for op in mv {
            match op {
                Op::Link(c, d) => {
                    self.link(c as usize, d as usize);
                    inverse.push(Op::Unlink(c, d));
                }
                Op::Unlink(c, d) => {
                    self.unlink(c as usize, d as usize);
                    inverse.push(Op::Link(c, d));
                }
            }
        }
        inverse.reverse();
        inverse
    }

    fn solved(&self) -> bool {
        // No loops and no link into the first cell, so n−1 links are one
        // chain from it; it is a solution when its shown numbers agree.
        self.links + 1 == self.n && self.bad == 0
    }

    fn solve_move(&self) -> Vec<Op> {
        let mut ops: Vec<Op> =
            (0..self.n).filter(|&c| self.succ[c] != NONE).map(|c| Op::Unlink(c as u32, self.succ[c])).collect();
        ops.extend(self.order[1..].windows(2).map(|p| Op::Link(p[0], p[1])));
        ops
    }

    /// Along the solution: a step puts right the links into and out of one
    /// cell, as a right click takes both away. Everything before a link being
    /// made is right already, so none closes a loop.
    fn solve_steps(&self) -> Option<Vec<Vec<Op>>> {
        let (mut succ, mut pred) = (self.succ.clone(), self.pred.clone());
        let mut steps = Vec::new();
        let mut k = 1;
        while k < self.n {
            if succ[self.order[k] as usize] == self.order[k + 1] {
                k += 1;
                continue;
            }
            let mut ops = Vec::with_capacity(2);
            for p in self.order[k..].windows(2).take(2) {
                let (c, d) = (p[0], p[1]);
                let (s, q) = (succ[c as usize], pred[d as usize]);
                if s == d {
                    continue;
                }
                if s != NONE {
                    ops.push(Op::Unlink(c, s));
                    pred[s as usize] = NONE;
                }
                if q != NONE {
                    ops.push(Op::Unlink(q, d));
                    succ[q as usize] = NONE;
                }
                ops.push(Op::Link(c, d));
                (succ[c as usize], pred[d as usize]) = (d, c);
            }
            steps.push(ops);
            k += 2;
        }
        Some(steps)
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} links.", self.links, self.n - 1);
        if self.bad > 0 {
            s.push_str(&format!(
                " {} chain{} disagree with the numbers.",
                self.bad,
                if self.bad == 1 { "" } else { "s" }
            ));
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

impl ArrowGame {
    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s > 1 {
            let sample = |i: usize| {
                if self.succ[i] != NONE || self.pred[i] != NONE {
                    t.accent_bg
                } else if self.shown[i] {
                    t.given
                } else {
                    t.cell
                }
            };
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let colour = sample(y * w + x);
                    let start = x;
                    x += s;
                    while x < x1 && sample(y * w + x) == colour {
                        x += s;
                    }
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            c.frame(t, w, h);
            return;
        }
        for y in y0..y1 {
            let mut x = x0;
            while x < x1 {
                let colour = self.fill(y * w + x, t);
                let start = x;
                x += 1;
                while x < x1 && self.fill(y * w + x, t) == colour {
                    x += 1;
                }
                c.rect(start as f32, y as f32, (x - start) as f32, 1.0, colour);
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if self.shown[i] {
                    let m = if self.chains[self.slot[i] as usize].len > 1 { 0.12 } else { 0.0 };
                    c.rect(x as f32 + m, y as f32 + m, 1.0 - 2.0 * m, 1.0 - 2.0 * m, t.given);
                }
            }
        }
        c.grid(v, t, w, h, 0, 0);
        let visible = |i: usize| (x0..x1).contains(&(i % w)) && (y0..y1).contains(&(i / w));
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = self.centre(i);
                if self.succ[i] != NONE {
                    let (dx, dy) = self.centre(self.succ[i] as usize);
                    c.line(cx, cy, dx, dy, 0.06, PALETTE[self.tint_index(i)]);
                }
                let p = self.pred[i];
                if p != NONE && !visible(p as usize) {
                    let (px, py) = self.centre(p as usize);
                    c.line(px, py, cx, cy, 0.06, PALETTE[self.tint_index(i)]);
                }
            }
        }
        if let Some(f) = self.from.map(|f| f as usize).or(self.held) {
            let (fx, fy) = self.centre(f);
            let (ex, ey) = ray(w, h, f, self.dir[f]).last().map_or((fx, fy), |e| self.centre(e));
            c.line(fx, fy, ex, ey, 0.1, t.accent);
            c.ring(fx, fy, 0.42, 0.06, t.accent);
        }
        if v.scale < ARROW_SCALE {
            c.frame(t, w, h);
            return;
        }
        let text = v.scale >= TEXT_SCALE;
        let r2 = std::f32::consts::FRAC_1_SQRT_2;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = self.centre(i);
                let num = if text { self.number(i) } else { None };
                if self.dir[i] == STAR {
                    let (sx, sy, r) = if num.is_some() { (cx + 0.3, cy - 0.3, 0.12) } else { (cx, cy, 0.3) };
                    for k in 0..3 {
                        let a = k as f32 * std::f32::consts::PI / 3.0 + std::f32::consts::FRAC_PI_2;
                        let (ux, uy) = (a.cos() * r, a.sin() * r);
                        c.line(sx - ux, sy - uy, sx + ux, sy + uy, 0.06, t.ink_soft);
                    }
                } else {
                    let (dx, dy) = DIRS[self.dir[i] as usize];
                    let k = if dx != 0 && dy != 0 { r2 } else { 1.0 };
                    let (ux, uy) = (dx as f32 * k, dy as f32 * k);
                    let (a, b, hs) = if num.is_some() { (0.14, 0.43, 0.12) } else { (-0.32, 0.32, 0.17) };
                    let (tx, ty) = (cx + b * ux, cy + b * uy);
                    c.line(cx + a * ux, cy + a * uy, tx, ty, 0.06, t.ink_soft);
                    for sgn in [-1.0f32, 1.0] {
                        // The barbs: the direction turned by ±135°.
                        let (bx, by) = (-r2 * ux - sgn * r2 * uy, sgn * r2 * ux - r2 * uy);
                        c.line(tx, ty, tx + hs * bx, ty + hs * by, 0.06, t.ink_soft);
                    }
                }
                if let Some(k) = num {
                    let digits = k.to_string().len();
                    let size = [0.42, 0.42, 0.3, 0.24, 0.2, 0.17][digits.min(6) - 1];
                    let (nx, ny) = if self.dir[i] == STAR {
                        (cx, cy + 0.04)
                    } else {
                        let (dx, dy) = DIRS[self.dir[i] as usize];
                        (cx - 0.12 * dx as f32, cy - 0.2 * dy as f32)
                    };
                    c.num(nx, ny, size, if self.shown[i] { t.ink } else { t.accent }, k);
                }
            }
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    fn make(params: &str, seed: &str) -> Parsed {
        parse(&crate::generate("arrowpath", params, seed).unwrap()).unwrap()
    }

    /// Numberings that follow the arrows and the shown numbers, up to `limit`.
    fn count(p: &Parsed, limit: usize) -> usize {
        let n = p.w * p.h;
        let given: Vec<Option<u32>> = (0..n).map(|c| p.shown[c].then_some(p.sol[c])).collect();
        let first = (0..n).find(|&c| given[c] == Some(1)).unwrap();
        let mut used = vec![false; n];
        used[first] = true;
        // Explicit stack of (cell, its candidate successors, next index).
        let mut stack: Vec<(usize, Vec<usize>, usize)> = Vec::new();
        let options = |c: usize, k: u32, used: &[bool]| -> Vec<usize> {
            ray(p.w, p.h, c, p.dir[c])
                .filter(|&d| !used[d] && given[d].is_none_or(|g| g == k + 1))
                .filter(|&d| (0..n).all(|e| given[e] != Some(k + 1) || e == d))
                .collect()
        };
        stack.push((first, options(first, 1, &used), 0));
        let mut found = 0;
        while !stack.is_empty() {
            if stack.len() == n {
                found += 1;
                if found >= limit {
                    return found;
                }
                let (c, _, _) = stack.pop().unwrap();
                used[c] = false;
                continue;
            }
            let top = stack.last_mut().unwrap();
            if top.2 == top.1.len() {
                let (c, _, _) = stack.pop().unwrap();
                used[c] = false;
                continue;
            }
            let d = top.1[top.2];
            top.2 += 1;
            used[d] = true;
            let k = stack.len() as u32 + 1;
            let opts = options(d, k, &used);
            stack.push((d, opts, 0));
        }
        found
    }

    #[test]
    fn the_solution_is_a_path_along_the_arrows() {
        for (params, corners) in [
            ("w=2,h=2,ends=corners", true),
            ("w=2,h=9,ends=anywhere", false),
            ("w=7,h=7,ends=corners", true),
            ("w=10,h=8,ends=anywhere", false),
            ("w=100,h=70,ends=corners", true),
            ("w=300,h=90,ends=anywhere", false),
        ] {
            for seed in ["a", "b", "c"] {
                let p = make(params, seed);
                let n = p.w * p.h;
                let mut cell = vec![NONE; n + 1];
                for c in 0..n {
                    assert_eq!(cell[p.sol[c] as usize], NONE);
                    cell[p.sol[c] as usize] = c as u32;
                }
                for k in 1..n {
                    let (a, b) = (cell[k] as usize, cell[k + 1] as usize);
                    assert!(along(p.w, a, b, p.dir[a]), "{params}: {k} to {}", k + 1);
                }
                assert_eq!(p.dir.iter().filter(|&&d| d == STAR).count(), 1);
                println!("SHARE {params} {} of {}", p.shown.iter().filter(|&&s| s).count(), n);
                if corners {
                    for c in [cell[1] as usize, cell[n] as usize] {
                        assert!(c % p.w == 0 || c % p.w == p.w - 1, "{params}");
                        assert!(c / p.w == 0 || c / p.w == p.h - 1, "{params}");
                    }
                }
            }
        }
    }

    #[test]
    fn brute_force_finds_one_solution_on_small_boards() {
        for params in ["w=2,h=2,ends=corners", "w=3,h=3,ends=anywhere", "w=4,h=4,ends=corners", "w=5,h=4,ends=anywhere"]
        {
            for seed in 0..12 {
                let p = make(params, &seed.to_string());
                assert_eq!(count(&p, 2), 1, "{params} seed {seed}");
            }
        }
    }

    #[test]
    fn the_brute_force_sees_more_solutions_without_clues() {
        let mut p = make("w=4,h=4,ends=corners", "x");
        for c in 0..16 {
            p.shown[c] = p.sol[c] == 1 || p.sol[c] == 16;
        }
        // Not a requirement of the puzzle, only that the counter can count.
        assert!(count(&p, 1000) >= 1);
    }

    fn at(w: usize, c: u32) -> (f32, f32) {
        ((c as usize % w) as f32 + 0.5, (c as usize / w) as f32 + 0.5)
    }

    fn drag(game: &mut dyn Game, w: usize, a: u32, b: u32) -> bool {
        let ((ax, ay), (bx, by)) = (at(w, a), at(w, b));
        game.input(&Input::Down { x: ax, y: ay, button: Button::Left });
        game.input(&Input::Drag { x: bx, y: by, button: Button::Left });
        game.input(&Input::Up { x: bx, y: by, button: Button::Left })
    }

    #[test]
    fn dragging_the_solution_links_wins() {
        for params in ["w=5,h=5,ends=corners", "w=20,h=15,ends=anywhere"] {
            let desc = crate::generate("arrowpath", params, "drag").unwrap();
            let p = parse(&desc).unwrap();
            let n = p.w * p.h;
            let mut cell = vec![0u32; n + 1];
            for c in 0..n {
                cell[p.sol[c] as usize] = c as u32;
            }
            let mut game = crate::load("arrowpath", &desc).unwrap();
            // Link in a scrambled order so chains merge in the middle too.
            let mut ks: Vec<usize> = (1..n).collect();
            Rng::new(3).shuffle(&mut ks);
            for (i, &k) in ks.iter().enumerate() {
                assert!(!game.solved());
                assert!(drag(&mut *game, p.w, cell[k], cell[k + 1]));
                assert_eq!(game.status(), format!("{} of {} links.", i + 1, n - 1));
            }
            assert!(game.solved(), "{params}");
            // Removing one link by right click unsolves it; undo restores.
            let (x, y) = at(p.w, cell[2]);
            game.input(&Input::Down { x, y, button: Button::Right });
            game.input(&Input::Up { x, y, button: Button::Right });
            assert!(!game.solved());
            assert!(game.undo());
            assert!(game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("arrowpath", "", "keys").unwrap();
        let p = parse(&desc).unwrap();
        let mut cell = vec![0; p.w * p.h];
        for (c, &k) in p.sol.iter().enumerate() {
            cell[k as usize - 1] = c;
        }
        let mut game = crate::load("arrowpath", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for &c in &cell {
            assert!(!game.solved());
            press_at(&mut *game, p.w, &mut at, c, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn links_replace_conflicts_and_refuse_loops_and_wrong_numbers_show() {
        let desc = crate::generate("arrowpath", "w=6,h=6,ends=corners", "loops").unwrap();
        let p = parse(&desc).unwrap();
        let mut cell = [0u32; 37];
        for c in 0..36 {
            cell[p.sol[c] as usize] = c as u32;
        }
        let mut g = ArrowGame::new(parse(&desc).unwrap());
        for k in 2..6 {
            let ops = g.link_ops(cell[k] as usize, cell[k + 1] as usize).unwrap();
            g.apply(ops);
        }
        assert_eq!(g.links, 4);
        // Into the first cell, and loops, are refused.
        let d = cell[1] as usize;
        for c in 0..36 {
            assert!(g.link_ops(c, d).is_none());
        }
        let (a, b) = (cell[5] as usize, cell[2] as usize);
        if along(6, a, b, g.dir[a]) {
            assert!(g.link_ops(a, b).is_none());
        }
        // A link from cell 2 elsewhere replaces 2→3 in one move.
        let other = ray(6, 6, cell[2] as usize, g.dir[cell[2] as usize])
            .find(|&x| x != cell[3] as usize && x != cell[1] as usize);
        if let Some(o) = other {
            let had_pred = g.pred[o] != NONE;
            let ops = g.link_ops(cell[2] as usize, o).unwrap();
            let inv = g.apply(ops);
            assert_eq!(g.succ[cell[2] as usize], o as u32);
            assert_eq!(g.links, 4 - had_pred as usize);
            g.apply(inv);
            assert_eq!(g.succ[cell[2] as usize], cell[3]);
        }
        // Linking two shown numbers that do not follow each other is counted as bad.
        let wrong = (0u32..40).find_map(|seed| {
            let p = parse(&crate::generate("arrowpath", "w=6,h=6,ends=corners", &seed.to_string()).unwrap()).unwrap();
            let pair = (0..36).filter(|&c| p.shown[c]).find_map(|c| {
                ray(6, 6, c, p.dir[c])
                    .find(|&d| p.shown[d] && p.sol[d] != 1 && p.sol[d] != p.sol[c] + 1)
                    .map(|d| (c, d))
            });
            pair.map(|pair| (p, pair))
        });
        let (p, (a, b)) = wrong.expect("some board has two shown numbers on one arrow");
        let mut g = ArrowGame::new(p);
        let inv = g.apply(g.link_ops(a, b).unwrap());
        assert_eq!(g.bad, 1);
        assert!(g.status().contains("disagree"));
        g.apply(inv);
        assert_eq!(g.bad, 0);
        let mut full = ArrowGame::new(parse(&desc).unwrap());
        let ops = full.solve_move();
        full.apply(ops);
        assert!(full.solved() && full.bad == 0);
        for (k, &c) in cell.iter().enumerate().skip(1) {
            assert_eq!(full.number(c as usize), Some(k as u64));
        }
    }

    #[test]
    fn the_largest_preset_generates() {
        let start = std::time::Instant::now();
        let desc = crate::generate("arrowpath", "w=1000,h=700,ends=anywhere,unique=on", "big").unwrap();
        let mut game = crate::load("arrowpath", &desc).unwrap();
        println!("1000x700: {:.2?}, {} bytes", start.elapsed(), desc.len());
        assert!(game.solve() && game.solved());
        assert!(game.undo() && !game.solved());
    }

    /// Boards from before the setting unique existed: without it, and with it
    /// off, they are what they were.
    #[test]
    fn boards_with_unique_off_are_what_they_were() {
        #[rustfmt::skip]
        let before: [(&str, &str, u64); 16] = [
            ("w=2,h=2,ends=corners", "a", 0x52c5218932741d12), ("w=2,h=2,ends=corners", "b", 0xdd45bbe029b69c10),
            ("w=5,h=5,ends=corners", "a", 0x05c57a9ff4f033d0), ("w=5,h=5,ends=corners", "b", 0x50491a92dacc9179),
            ("w=7,h=7,ends=anywhere", "a", 0x5216c85ce0b43456), ("w=7,h=7,ends=anywhere", "b", 0xc14f2672abea050f),
            ("w=20,h=15,ends=anywhere", "a", 0xec60d9178c12cd25), ("w=20,h=15,ends=anywhere", "b", 0x9600d6e48d148be6),
            ("w=100,h=70,ends=anywhere", "a", 0x7c006c22227162d5), ("w=100,h=70,ends=anywhere", "b", 0x4a9af4dc9135e8d1),
            ("w=141,h=141,ends=corners", "a", 0xe099805a6e3c14c5), ("w=142,h=141,ends=corners", "a", 0x52a2e465a9ed8b5d),
            ("w=142,h=141,ends=corners", "b", 0x2f7cec739bbcf109), ("w=300,h=200,ends=anywhere", "a", 0x1a01fa260812fc65),
            ("w=300,h=200,ends=anywhere", "b", 0x5f48a21f117d01c8), ("w=1000,h=700,ends=anywhere", "a", 0xd072922b97ca5b22),
        ];
        for (params, seed, want) in before {
            for params in [params.to_string(), format!("{params},unique=off")] {
                let desc = crate::generate("arrowpath", &params, seed).unwrap();
                let hash = desc.iter().fold(0xcbf29ce484222325u64, |x, &b| (x ^ b as u64).wrapping_mul(0x100000001b3));
                assert_eq!(hash, want, "{params} {seed}");
            }
        }
    }

    /// Link all that follows from the shown numbers, with the solver that
    /// reads whole rays and not the index, looking at every cell again until
    /// nothing changes. Whether that is every link.
    fn proved(p: &Parsed) -> bool {
        let mut s = Deduce::new(p.w, p.h, &p.dir);
        let mut shown = p.shown.clone();
        let mut done = s.run(&mut shown, &p.sol, None);
        let mut links = 0;
        while !done && s.links > links {
            links = s.links;
            (0..s.n).for_each(|c| s.push(c));
            while let Some(c) = s.queue.pop() {
                s.queued[c as usize] = false;
                s.examine(c as usize);
            }
            done = s.links == s.n - 1;
        }
        done
    }

    #[test]
    fn unique_boards_above_the_old_limit_are_proved() {
        for (params, seed) in [
            ("w=142,h=141,ends=corners,unique=on", "a"),
            ("w=300,h=100,ends=anywhere,unique=on", "b"),
            ("w=2000,h=11,ends=anywhere,unique=on", "c"),
            ("w=11,h=1900,ends=corners,unique=on", "d"),
        ] {
            let desc = crate::generate("arrowpath", params, seed).unwrap();
            let p = parse(&desc).unwrap();
            let shown = p.shown.iter().filter(|&&s| s).count();
            assert!(p.w * p.h > DEDUCE_LIMIT && shown * 4 < p.w * p.h * 3, "{params}: {shown} shown");
            assert!(proved(&p), "{params}");
            let mut game = crate::load("arrowpath", &desc).unwrap();
            assert!(game.solve() && game.solved());
        }
    }

    /// The solver with the index, on boards small enough to count the
    /// solutions of by trying everything.
    #[test]
    fn the_index_leaves_one_solution_on_small_boards() {
        let mut rng = Rng::from_text("far");
        for (w, h) in [(2, 2), (2, 7), (7, 2), (3, 3), (4, 4), (5, 4), (5, 5), (6, 6)] {
            for seed in 0..40 {
                let mut p = make(&format!("w={w},h={h},ends=anywhere,unique=on"), &seed.to_string());
                assert_eq!(count(&p, 2), 1, "{w}x{h} seed {seed}");
                p.shown = deduce_far(w, h, &p.dir, &p.sol, &mut rng);
                assert_eq!(count(&p, 2), 1, "index, {w}x{h} seed {seed}");
                assert!(proved(&p), "index, {w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let mut desc = crate::generate("arrowpath", "w=4,h=4,ends=corners", "c").unwrap();
        assert!(parse(&desc[..desc.len() - 1]).is_err());
        // Swap two directions: the path no longer follows the arrows.
        desc[2] = desc[2].rotate_left(4) ^ 0x11;
        let _ = parse(&desc);
    }

    /// Solve adds `steps` entries, which undone give the state it was pressed
    /// in, and a save made after it comes back as the same game.
    fn solve_takes(play: &mut crate::Play, desc: &[u8], steps: usize) {
        let look = |p: &crate::Play| {
            let mut c = Canvas::default();
            let (w, h) = p.game().size();
            p.game().draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 32.0 }, &Theme::LIGHT, &mut c);
            (format!("{:?}", c.cmds), p.game().status())
        };
        let before = look(play);
        assert!(!play.game().solved() && play.command(crate::Command::Solve) && play.game().solved());
        let solved = look(play);
        let mut back = crate::Saved::parse(&play.save()).unwrap().resume(desc).unwrap();
        for p in [play, &mut back] {
            assert!(p.game().solved() && look(p) == solved);
            for _ in 0..steps {
                assert!(look(p) != before && p.command(crate::Command::Undo));
            }
            assert!(look(p) == before, "not {steps} steps");
        }
    }

    #[test]
    fn solving_is_a_step_for_each_cell_linked_wrong() {
        let desc = crate::generate("arrowpath", "w=8,h=8,ends=anywhere", "steps").unwrap();
        let mut play = crate::Play::new("arrowpath", "w=8,h=8,ends=anywhere", "steps", &desc).unwrap();
        assert!(play.command(crate::Command::Solve));
        let g = ArrowGame::new(parse(&desc).unwrap());
        let mut click = |k: usize, button| {
            let (x, y) = at(8, g.order[k]);
            assert!(play.input(&Input::Down { x, y, button }));
            play.input(&Input::Up { x, y, button });
        };
        // Both links of two cells, and the only one of the last.
        for k in [5, 20, 64] {
            click(k, Button::Right);
        }
        // A wrong link from a cell in between, in place of its right one.
        let (k, d) = (30..60)
            .find_map(|k| {
                let c = g.order[k] as usize;
                ray(8, 8, c, g.dir[c]).find(|&d| g.sol[d] as usize > k + 2 && g.sol[d] < 63).map(|d| (k, d))
            })
            .unwrap();
        let ((x, y), (to_x, to_y)) = (at(8, g.order[k]), at(8, d as u32));
        play.input(&Input::Down { x, y, button: Button::Left });
        assert!(play.input(&Input::Up { x: to_x, y: to_y, button: Button::Left }));
        // That also took away the link into `d`: two separate places.
        solve_takes(&mut play, &desc, 3 + 2);
    }

    /// From any links whatever, on a board with more than one solution too.
    #[test]
    fn the_steps_close_no_loops() {
        for seed in 0..60 {
            let desc = crate::generate("arrowpath", "w=7,h=7,ends=anywhere", &seed.to_string()).unwrap();
            let mut g = ArrowGame::new(parse(&desc).unwrap());
            let mut rng = Rng::new(seed);
            for _ in 0..150 {
                let c = rng.below(49);
                let ahead: Vec<usize> = ray(7, 7, c, g.dir[c]).collect();
                if !ahead.is_empty()
                    && let Some(ops) = g.link_ops(c, ahead[rng.below(ahead.len())])
                {
                    g.apply(ops);
                }
            }
            for ops in g.solve_steps().unwrap() {
                for op in ops {
                    if let Op::Link(c, d) = op {
                        assert!(g.slot[c as usize] != g.slot[d as usize], "seed {seed}");
                    }
                    g.apply(vec![op]);
                }
            }
            assert!(g.solved() && (1..49).all(|k| g.succ[g.order[k] as usize] == g.order[k + 1]), "seed {seed}");
        }
    }
}
