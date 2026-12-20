//! Slitherlink: draw one closed loop along the grid lines so that every
//! number counts the loop's edges around its cell.
//!
//! Generation: the loop is the boundary of a random simply connected set of
//! cells. The set grows from a seed by random frontier cells; a cell joins
//! only if the cells around it that stay outside remain locally connected
//! (one run round its eight neighbours that touches its four sides), which
//! keeps the set and its complement connected and the boundary a single loop
//! without touching corners. Cells touching the region on one side are
//! preferred, so it branches and few numbers are 0. Growth stops at half
//! the cells.
//!
//! Up to [`PRUNE_LIMIT`] cells the numbers are then thinned in random order
//! while a solver that reasons like a player still finds every edge: numbers
//! (all lines or all crosses left), vertices (degree 0 or 2), corners of a
//! cell where a pair of edges is "both or neither" / "exactly one", and "do
//! not close a loop early" from chain ends kept in step with the lines. A
//! board the solver cannot finish from all its numbers is grown again. Such
//! a board has exactly one solution. Larger boards show every number and any
//! single loop meeting them wins.
//!
//! With `unique` on every board is proved. Up to [`PRUNE_LIMIT`] cells it is
//! made as above, growing again for as long as it takes. Larger boards start
//! with no number; [`reveal`] shows one wherever the solver, going on from
//! where it is, still has an open edge (0s first, then 3s, 1s and 2s).
//!
//! Play keeps counters (unmet numbers, vertices of degree 1, 3 or 4, lines)
//! and walks the loop only when no vertex is bad and the lines changed.
//!
//! Edges: `w*(h+1)` horizontal ones first (index `y*w + x`, from vertex
//! (x, y) to (x+1, y)), then `(w+1)*h` vertical ones (from (x, y) to
//! (x, y+1)). Vertices are `y*(w+1) + x`.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer, key,
};

pub struct Slither;

const MAX_SIDE: usize = 1500;
/// Up to this many cells the numbers are thinned while the solver still finishes.
const PRUNE_LIMIT: usize = 2500;
/// Grow a new region this many times before keeping one the solver cannot finish.
const ATTEMPTS: usize = 200;
/// No number in this cell.
const NONE: u8 = 255;
const UNK: u8 = 0;
const LINE: u8 = 1;
const CROSS: u8 = 2;
const NO: usize = usize::MAX;
/// A frontier cell touching the region on k sides joins 1 time in `SKIP[k]` it is drawn.
const SKIP: [usize; 5] = [1, 1, 8, 40, 40];
/// How far from an edge (in cells) a click still hits it.
const HIT: f32 = 0.4;
/// How far from a vertex a drag counts as reaching it.
const VERTEX_HIT: f32 = 0.3;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;
const LINE_WIDTH: f32 = 0.11;

static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 7),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Slither {
    fn id(&self) -> &'static str {
        "slither"
    }
    fn name(&self) -> &'static str {
        "Slitherlink"
    }
    fn blurb(&self) -> &'static str {
        "Draw one closed loop along the grid lines; each number tells how many of its cell's four sides the loop uses."
    }
    fn help(&self) -> &'static str {
        "Click an edge between two dots to draw a line, again to remove it; right-click to mark it with a cross \
         (no line). Drag from dot to dot to draw several. The loop may not cross or branch. Any single loop \
         that meets every number wins. With unique solution on there is exactly one, at any size, and it \
         can be found by reasoning alone. With it off that holds for boards of up to 2500 cells (but for \
         a rare board that could not be proved); larger boards show every number and may have several. \
         Keys: the arrows move a frame; W, A, S and D draw or remove the line on that side of its cell, Enter \
         does as D and X as S. Crosses and drags need the pointer."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,unique=on"),
            ("7x7", "w=7,h=7,unique=on"),
            ("10x10", "w=10,h=10,unique=on"),
            ("15x15", "w=15,h=15,unique=on"),
            ("30x20", "w=30,h=20,unique=on"),
            ("100x70", "w=100,h=70,unique=on"),
            ("700x500", "w=700,h=500,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let g = G { w: p.usize("w"), h: p.usize("h") };
        let n = g.w * g.h;
        let unique = p.get("unique") == 1;
        let mut inside = grow(&g, rng);
        let mut shown = vec![true; n];
        if unique && n > PRUNE_LIMIT {
            // With all numbers shown the solver has finished every loop tried;
            // one it cannot finish is grown again.
            shown = loop {
                if let Some(shown) = reveal(&g, &numbers(&g, &inside), rng) {
                    break shown;
                }
                inside = grow(&g, rng);
            };
        } else if n <= PRUNE_LIMIT {
            let mut clue = numbers(&g, &inside);
            let mut tries = 1;
            while !solves(&g, &clue) && (unique || tries < ATTEMPTS) {
                inside = grow(&g, rng);
                clue = numbers(&g, &inside);
                tries += 1;
            }
            if solves(&g, &clue) {
                let mut order: Vec<u32> = (0..n as u32).collect();
                rng.shuffle(&mut order);
                for &c in &order {
                    let keep = clue[c as usize];
                    clue[c as usize] = NONE;
                    if solves(&g, &clue) {
                        shown[c as usize] = false;
                    } else {
                        clue[c as usize] = keep;
                    }
                }
            }
        }
        let mut out = Writer::new();
        out.var(g.w as u64);
        out.var(g.h as u64);
        out.bytes(&pack(&inside));
        out.bytes(&pack(&shown));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(SlitherGame::from_desc(desc)?))
    }
}

fn pack(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, &b) in bits.iter().enumerate() {
        if b {
            out[i / 8] |= 1 << (i % 8);
        }
    }
    out
}

fn unpack(bytes: &[u8], n: usize) -> Vec<bool> {
    (0..n).map(|i| bytes[i / 8] >> (i % 8) & 1 != 0).collect()
}

/// Grid geometry.
#[derive(Clone, Copy)]
struct G {
    w: usize,
    h: usize,
}

impl G {
    fn cells(&self) -> usize {
        self.w * self.h
    }
    fn nh(&self) -> usize {
        self.w * (self.h + 1)
    }
    fn edges(&self) -> usize {
        self.nh() + (self.w + 1) * self.h
    }
    fn verts(&self) -> usize {
        (self.w + 1) * (self.h + 1)
    }
    fn hedge(&self, x: usize, y: usize) -> usize {
        y * self.w + x
    }
    fn vedge(&self, x: usize, y: usize) -> usize {
        self.nh() + y * (self.w + 1) + x
    }
    /// The two vertices of an edge.
    fn ends(&self, e: usize) -> (usize, usize) {
        let s = self.w + 1;
        if e < self.nh() {
            let (x, y) = (e % self.w, e / self.w);
            (y * s + x, y * s + x + 1)
        } else {
            let k = e - self.nh();
            (k, k + s)
        }
    }
    fn other(&self, e: usize, v: usize) -> usize {
        let (a, b) = self.ends(e);
        if a == v { b } else { a }
    }
    /// The cells on either side of an edge ([`NO`] off the board).
    fn sides(&self, e: usize) -> [usize; 2] {
        if e < self.nh() {
            let (x, y) = (e % self.w, e / self.w);
            [if y > 0 { (y - 1) * self.w + x } else { NO }, if y < self.h { y * self.w + x } else { NO }]
        } else {
            let k = e - self.nh();
            let (x, y) = (k % (self.w + 1), k / (self.w + 1));
            [if x > 0 { y * self.w + x - 1 } else { NO }, if x < self.w { y * self.w + x } else { NO }]
        }
    }
    /// Top, right, bottom, left.
    fn cell_edges(&self, c: usize) -> [usize; 4] {
        let (x, y) = (c % self.w, c / self.w);
        [self.hedge(x, y), self.vedge(x + 1, y), self.hedge(x, y + 1), self.vedge(x, y)]
    }
    /// The four corners of a cell.
    fn cell_verts(&self, c: usize) -> [usize; 4] {
        let (x, y, s) = (c % self.w, c / self.w, self.w + 1);
        let v = y * s + x;
        [v, v + 1, v + s, v + s + 1]
    }
    /// Right, down, left, up ([`NO`] off the board).
    fn vert_edges(&self, v: usize) -> [usize; 4] {
        let (x, y) = (v % (self.w + 1), v / (self.w + 1));
        [
            if x < self.w { self.hedge(x, y) } else { NO },
            if y < self.h { self.vedge(x, y) } else { NO },
            if x > 0 { self.hedge(x - 1, y) } else { NO },
            if y > 0 { self.vedge(x, y - 1) } else { NO },
        ]
    }
    /// The cell between edges `k` and `k+1` (mod 4) of [`G::vert_edges`].
    fn quadrant(&self, v: usize, k: usize) -> usize {
        let (x, y) = (v % (self.w + 1), v / (self.w + 1));
        let (cx, cy) = match k {
            0 => (x, y),
            1 => (x.wrapping_sub(1), y),
            2 => (x.wrapping_sub(1), y.wrapping_sub(1)),
            _ => (x, y.wrapping_sub(1)),
        };
        if cx < self.w && cy < self.h { cy * self.w + cx } else { NO }
    }
    /// Whether an edge is on the boundary of `inside`.
    fn boundary(&self, inside: &[bool], e: usize) -> bool {
        let [a, b] = self.sides(e);
        let side = |c: usize| c != NO && inside[c];
        side(a) != side(b)
    }
}

/// Whether adding cell `c` to the region keeps the outside locally connected:
/// round its eight neighbours (off-board counts as outside), exactly one run
/// of outside cells touches one of its four sides.
fn can_add(g: &G, inside: &[bool], c: usize) -> bool {
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let (x, y) = ((c % g.w) as isize, (c / g.w) as isize);
    let mut out = [false; 8];
    for (k, (dx, dy)) in RING.iter().enumerate() {
        let (nx, ny) = (x + dx, y + dy);
        out[k] =
            nx < 0 || ny < 0 || nx >= g.w as isize || ny >= g.h as isize || !inside[ny as usize * g.w + nx as usize];
    }
    let Some(start) = (0..8).find(|&k| !out[k]) else { return true };
    let (mut runs, mut in_run, mut touches) = (0, false, false);
    for step in 1..=8 {
        let k = (start + step) % 8;
        if out[k] {
            in_run = true;
            touches |= k % 2 == 0;
        } else {
            if in_run && touches {
                runs += 1;
            }
            in_run = false;
            touches = false;
        }
    }
    runs == 1
}

/// A random simply connected region of about half the cells.
fn grow(g: &G, rng: &mut Rng) -> Vec<bool> {
    let n = g.cells();
    let mut inside = vec![false; n];
    let seed = rng.below(n);
    inside[seed] = true;
    let mut count = 1;
    let mut frontier: Vec<u32> = Vec::new();
    // A cell's verdict changes only when one of its eight neighbours joins,
    // so every outside neighbour of a new cell is (re)considered.
    let around = |c: usize, inside: &[bool], frontier: &mut Vec<u32>| {
        let (x, y) = (c % g.w, c / g.w);
        for ny in y.saturating_sub(1)..(y + 2).min(g.h) {
            for nx in x.saturating_sub(1)..(x + 2).min(g.w) {
                if !inside[ny * g.w + nx] {
                    frontier.push((ny * g.w + nx) as u32);
                }
            }
        }
    };
    let touches = |c: usize, inside: &[bool]| {
        let (x, y) = (c % g.w, c / g.w);
        (x > 0 && inside[c - 1]) as usize
            + (x + 1 < g.w && inside[c + 1]) as usize
            + (y > 0 && inside[c - g.w]) as usize
            + (y + 1 < g.h && inside[c + g.w]) as usize
    };
    around(seed, &inside, &mut frontier);
    while count < n / 2 && !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let c = frontier[f] as usize;
        let k = touches(c, &inside);
        if inside[c] || k == 0 || !can_add(g, &inside, c) {
            frontier.swap_remove(f);
            continue;
        }
        // Cells touching the region on one side only are preferred, so the
        // region branches and few cells end up with a 0.
        if k > 1 && rng.below(SKIP[k]) != 0 {
            continue;
        }
        frontier.swap_remove(f);
        inside[c] = true;
        count += 1;
        around(c, &inside, &mut frontier);
    }
    inside
}

/// Every cell's number for the loop around `inside`.
fn numbers(g: &G, inside: &[bool]) -> Vec<u8> {
    (0..g.cells()).map(|c| g.cell_edges(c).iter().filter(|&&e| g.boundary(inside, e)).count() as u8).collect()
}

/// Length of the closed walk along lines from edge `start`, every vertex on
/// it having exactly two lines; `None` if a vertex on the way has not.
fn walk(g: &G, is_line: impl Fn(usize) -> bool, start: usize) -> Option<usize> {
    let (first, mut cur) = g.ends(start);
    let (mut prev, mut len) = (start, 1);
    while cur != first {
        let mut next = NO;
        for e in g.vert_edges(cur) {
            if e != NO && e != prev && is_line(e) {
                if next != NO {
                    return None;
                }
                next = e;
            }
        }
        if next == NO {
            return None;
        }
        cur = g.other(next, cur);
        prev = next;
        len += 1;
    }
    Some(len)
}

/// Whether the solver determines every edge from the numbers in `clue`.
fn solves(g: &G, clue: &[u8]) -> bool {
    let mut s = Solver::new(*g, clue);
    s.run();
    s.unknown == 0
}

/// Which numbers of `full` to show so that the solver finishes: none at first,
/// then, in random order with the most telling first, each cell that still has
/// an open edge when its turn comes. `None` if all of them would not do.
fn reveal(g: &G, full: &[u8], rng: &mut Rng) -> Option<Vec<bool>> {
    let mut order: Vec<u32> = (0..g.cells() as u32).collect();
    rng.shuffle(&mut order);
    // 0, 3, 1, 2.
    order.sort_by_key(|&c| [0, 2, 3, 1, 0][full[c as usize] as usize]);
    let mut s = Solver::new(*g, &vec![NONE; g.cells()]);
    s.run();
    let mut shown = vec![false; g.cells()];
    for c in order.into_iter().map(|c| c as usize) {
        if g.cell_edges(c).iter().any(|&e| s.e[e] == UNK) {
            shown[c] = true;
            s.reveal(c, full[c]);
            s.drain();
        }
    }
    // Every cell with an open edge now shows its number; what is left to find
    // are loops that would close early.
    s.run();
    (s.unknown == 0).then_some(shown)
}

/// Deduction by the rules a player uses; every step is sound, so finishing
/// proves the solution unique.
struct Solver {
    g: G,
    clue: Vec<u8>,
    e: Vec<u8>,
    /// Lines around each cell, and at each vertex.
    cnt: Vec<u8>,
    deg: Vec<u8>,
    /// For a vertex ending a chain of lines (degree 1, or 0 for an empty
    /// chain): the chain's other end and its number of lines.
    end: Vec<u32>,
    clen: Vec<u32>,
    lines: usize,
    unknown: usize,
    /// Numbered cells whose count of lines differs from the number.
    unmet: usize,
    queue: Vec<u32>,
    queued: Vec<bool>,
}

impl Solver {
    fn new(g: G, clue: &[u8]) -> Self {
        let (nc, nv) = (g.cells(), g.verts());
        let mut s = Solver {
            g,
            clue: clue.to_vec(),
            e: vec![UNK; g.edges()],
            cnt: vec![0; nc],
            deg: vec![0; nv],
            end: (0..nv as u32).collect(),
            clen: vec![0; nv],
            lines: 0,
            unknown: g.edges(),
            unmet: clue.iter().filter(|&&k| k != NONE && k != 0).count(),
            queue: Vec::with_capacity(nc + nv),
            queued: vec![false; nc + nv],
        };
        for i in (0..nc + nv).rev() {
            s.push(i);
        }
        s
    }

    fn push(&mut self, item: usize) {
        if item != NO && !self.queued[item] {
            self.queued[item] = true;
            self.queue.push(item as u32);
        }
    }

    fn push_vert(&mut self, v: usize) {
        self.push(self.g.cells() + v);
    }

    fn set(&mut self, e: usize, s: u8) {
        if self.e[e] != UNK {
            return;
        }
        self.e[e] = s;
        self.unknown -= 1;
        let g = self.g;
        let (u, v) = g.ends(e);
        if s == LINE {
            self.lines += 1;
            for c in g.sides(e) {
                if c != NO && self.clue[c] != NONE {
                    let k = self.clue[c];
                    let before = self.cnt[c] != k;
                    self.cnt[c] += 1;
                    self.unmet = self.unmet + (self.cnt[c] != k) as usize - before as usize;
                }
            }
            let (du, dv) = (self.deg[u], self.deg[v]);
            if !(du == 1 && dv == 1 && self.end[u] as usize == v) && du < 2 && dv < 2 {
                let (pu, lu) = if du == 1 { (self.end[u] as usize, self.clen[u]) } else { (u, 0) };
                let (pv, lv) = if dv == 1 { (self.end[v] as usize, self.clen[v]) } else { (v, 0) };
                let l = lu + lv + 1;
                self.end[pu] = pv as u32;
                self.end[pv] = pu as u32;
                self.clen[pu] = l;
                self.clen[pv] = l;
                self.push_vert(pu);
                self.push_vert(pv);
            }
            self.deg[u] += 1;
            self.deg[v] += 1;
        }
        self.push_vert(u);
        self.push_vert(v);
        for c in g.sides(e) {
            if c != NO {
                self.push(c);
                for cv in g.cell_verts(c) {
                    self.push_vert(cv);
                }
            }
        }
    }

    /// Show one more number; what has been deduced stays true.
    fn reveal(&mut self, c: usize, k: u8) {
        self.clue[c] = k;
        self.cnt[c] = self.g.cell_edges(c).iter().filter(|&&e| self.e[e] == LINE).count() as u8;
        self.unmet += (self.cnt[c] != k) as usize;
        self.push(c);
        for v in self.g.cell_verts(c) {
            self.push_vert(v);
        }
    }

    /// Follow up everything queued.
    fn drain(&mut self) {
        while let Some(item) = self.queue.pop() {
            let item = item as usize;
            self.queued[item] = false;
            if item < self.g.cells() {
                self.cell(item);
            } else {
                self.vertex(item - self.g.cells());
            }
        }
    }

    fn run(&mut self) {
        let mut scanned = usize::MAX;
        loop {
            self.drain();
            if self.unknown == 0 || self.unknown == scanned {
                return;
            }
            // Closing a loop early depends on counts far away: look again at every chain end.
            scanned = self.unknown;
            for v in 0..self.g.verts() {
                if self.deg[v] == 1 {
                    self.push_vert(v);
                }
            }
        }
    }

    /// Set every unknown edge of `edges` except those in `skip`.
    fn fill(&mut self, edges: [usize; 4], skip: [usize; 2], s: u8) {
        for e in edges {
            if e != NO && !skip.contains(&e) && self.e[e] == UNK {
                self.set(e, s);
            }
        }
    }

    fn cell(&mut self, c: usize) {
        let k = self.clue[c];
        if k == NONE {
            return;
        }
        let edges = self.g.cell_edges(c);
        let u = edges.iter().filter(|&&e| self.e[e] == UNK).count() as u8;
        if u == 0 {
            return;
        }
        let l = self.cnt[c];
        if l == k {
            self.fill(edges, [NO; 2], CROSS);
        } else if l + u == k {
            self.fill(edges, [NO; 2], LINE);
        }
    }

    fn vertex(&mut self, v: usize) {
        let g = self.g;
        let edges = g.vert_edges(v);
        let (mut unk, mut m) = ([0usize; 4], 0);
        for (k, &e) in edges.iter().enumerate() {
            if e != NO && self.e[e] == UNK {
                unk[m] = k;
                m += 1;
            }
        }
        let unk = &unk[..m];
        let l = self.deg[v];
        match (l, unk.len()) {
            (_, 0) => return,
            (2.., _) => return self.fill(edges, [NO; 2], CROSS),
            (1, 1) => return self.set(edges[unk[0]], LINE),
            (0, 1) => return self.set(edges[unk[0]], CROSS),
            _ => {}
        }
        if l == 1 {
            // Do not close a loop that leaves other lines out or numbers unmet.
            for &k in unk {
                let e = edges[k];
                let w = g.other(e, v);
                if self.deg[w] == 1 && self.end[v] as usize == w {
                    let mut unmet = self.unmet;
                    for c in g.sides(e) {
                        if c != NO && self.clue[c] != NONE {
                            let n = self.clue[c];
                            unmet = unmet + (self.cnt[c] + 1 != n) as usize - (self.cnt[c] != n) as usize;
                        }
                    }
                    if self.lines > self.clen[v] as usize || unmet > 0 {
                        self.set(e, CROSS);
                        return;
                    }
                }
            }
        }
        // Two unknown edges round a corner of a cell: both or neither (no line
        // here yet), or exactly one (one line here).
        if unk.len() == 2 && (unk[0] + 1 == unk[1] || (unk[0] == 0 && unk[1] == 3)) {
            let k = if unk[0] == 0 && unk[1] == 3 { 3 } else { unk[0] };
            let c = g.quadrant(v, k);
            if c == NO || self.clue[c] == NONE {
                return;
            }
            let pair = [edges[unk[0]], edges[unk[1]]];
            let n = self.clue[c] as i32;
            let cell_edges = g.cell_edges(c);
            let lc = self.cnt[c] as i32;
            let others = cell_edges.iter().filter(|&&e| self.e[e] == UNK && !pair.contains(&e)).count() as i32;
            if l == 0 {
                if lc + 2 > n {
                    self.set(pair[0], CROSS);
                    self.set(pair[1], CROSS);
                } else if lc + others < n {
                    self.set(pair[0], LINE);
                    self.set(pair[1], LINE);
                }
            } else {
                let rest = n - lc - 1;
                if rest == 0 {
                    self.fill(cell_edges, pair, CROSS);
                } else if rest == others {
                    self.fill(cell_edges, pair, LINE);
                }
            }
        }
    }
}

struct SlitherGame {
    g: G,
    /// Each cell's number, or [`NONE`].
    clue: Vec<u8>,
    /// Solution lines.
    sol: Vec<bool>,
    /// Edge states: [`UNK`], [`LINE`], [`CROSS`].
    e: Vec<u8>,
    cnt: Vec<u8>,
    deg: Vec<u8>,
    clues: usize,
    met: usize,
    /// Vertices with 1, 3 or 4 lines.
    bad_verts: usize,
    /// The line edges in no particular order, and each edge's place there.
    line_list: Vec<u32>,
    line_pos: Vec<u32>,
    one_loop: bool,
    /// The state a drag gives edges, the kind of mark it works on, and the last vertex reached.
    stroke: u8,
    kind: u8,
    last: usize,
    cursor: Cursor,
}

/// A list of (edge, new state).
pub struct SlitherMove(Vec<(u32, u8)>);

impl SlitherGame {
    fn from_desc(desc: &[u8]) -> Result<SlitherGame, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let g = G { w, h };
        let n = g.cells();
        let inside = unpack(r.take(n.div_ceil(8))?, n);
        let shown = unpack(r.take(n.div_ceil(8))?, n);
        let sol: Vec<bool> = (0..g.edges()).map(|e| g.boundary(&inside, e)).collect();
        let lines = sol.iter().filter(|&&b| b).count();
        let start = sol.iter().position(|&b| b).ok_or("puzzle description is corrupt")?;
        if walk(&g, |e| sol[e], start) != Some(lines) {
            return Err("puzzle description is corrupt".into());
        }
        let clue: Vec<u8> = numbers(&g, &inside).iter().zip(&shown).map(|(&k, &s)| if s { k } else { NONE }).collect();
        Ok(SlitherGame::new(g, clue, sol))
    }

    fn new(g: G, clue: Vec<u8>, sol: Vec<bool>) -> SlitherGame {
        let clues = clue.iter().filter(|&&k| k != NONE).count();
        let met = clue.iter().filter(|&&k| k == 0).count();
        SlitherGame {
            g,
            clue,
            sol,
            e: vec![UNK; g.edges()],
            cnt: vec![0; g.cells()],
            deg: vec![0; g.verts()],
            clues,
            met,
            bad_verts: 0,
            line_list: Vec::new(),
            line_pos: vec![u32::MAX; g.edges()],
            one_loop: false,
            stroke: LINE,
            kind: LINE,
            last: NO,
            cursor: Cursor::new(g.w, g.h),
        }
    }

    /// Change one edge, keeping the counters. Returns whether the lines changed.
    fn set(&mut self, e: usize, s: u8) -> bool {
        let old = std::mem::replace(&mut self.e[e], s);
        if (old == LINE) == (s == LINE) {
            return false;
        }
        let add = s == LINE;
        for c in self.g.sides(e) {
            if c != NO {
                let k = self.clue[c];
                let before = self.cnt[c] == k;
                if add {
                    self.cnt[c] += 1;
                } else {
                    self.cnt[c] -= 1;
                }
                self.met = self.met + (self.cnt[c] == k) as usize - before as usize;
            }
        }
        let (u, v) = self.g.ends(e);
        for x in [u, v] {
            let bad = |d: u8| d != 0 && d != 2;
            let before = bad(self.deg[x]);
            if add {
                self.deg[x] += 1;
            } else {
                self.deg[x] -= 1;
            }
            self.bad_verts = self.bad_verts + bad(self.deg[x]) as usize - before as usize;
        }
        if add {
            self.line_pos[e] = self.line_list.len() as u32;
            self.line_list.push(e as u32);
        } else {
            let p = self.line_pos[e] as usize;
            self.line_list.swap_remove(p);
            if let Some(&moved) = self.line_list.get(p) {
                self.line_pos[moved as usize] = p as u32;
            }
            self.line_pos[e] = u32::MAX;
        }
        true
    }

    fn nearest_edge(&self, x: f32, y: f32) -> usize {
        let (w, h) = (self.g.w as f32, self.g.h as f32);
        let mut best = (HIT, NO);
        let (ry, fx) = (y.round(), x.floor());
        if (0.0..=h).contains(&ry) && (0.0..w).contains(&fx) && (y - ry).abs() <= best.0 {
            best = ((y - ry).abs(), self.g.hedge(fx as usize, ry as usize));
        }
        let (rx, fy) = (x.round(), y.floor());
        if (0.0..=w).contains(&rx) && (0.0..h).contains(&fy) && (x - rx).abs() < best.0 {
            best = ((x - rx).abs(), self.g.vedge(rx as usize, fy as usize));
        }
        best.1
    }

    fn nearest_vertex(&self, x: f32, y: f32) -> usize {
        let (rx, ry) = (x.round(), y.round());
        let ok = (0.0..=self.g.w as f32).contains(&rx)
            && (0.0..=self.g.h as f32).contains(&ry)
            && (x - rx).abs() <= VERTEX_HIT
            && (y - ry).abs() <= VERTEX_HIT;
        if ok { ry as usize * (self.g.w + 1) + rx as usize } else { NO }
    }

    /// What a click that makes `kind` marks does to edge `e`: put one, or take it away.
    fn toggled(&self, e: usize, kind: u8) -> u8 {
        if self.e[e] == kind { UNK } else { kind }
    }

    /// A key's line on side `k` of cell `c`, in the order of `cell_edges`.
    fn key_side(&self, c: usize, k: usize) -> Act<SlitherMove> {
        let e = self.g.cell_edges(c)[k];
        Act::Move(SlitherMove(vec![(e as u32, self.toggled(e, LINE))]))
    }

    /// W, A, S, D. While the cursor is hidden they only show it, as its own keys do.
    fn side_key(&mut self, code: u32) -> Act<SlitherMove> {
        let Some(k) = char::from_u32(code).and_then(|c| "wdsa".find(c.to_ascii_lowercase())) else {
            return Act::None;
        };
        let Some(c) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        self.key_side(c, k)
    }

    /// Edges along a straight run of vertices from `a` to `b`.
    fn path(&self, a: usize, b: usize) -> Vec<usize> {
        let s = self.g.w + 1;
        let (ax, ay, bx, by) = (a % s, a / s, b % s, b / s);
        if ax == bx {
            (ay.min(by)..ay.max(by)).map(|y| self.g.vedge(ax, y)).collect()
        } else if ay == by {
            (ax.min(bx)..ax.max(bx)).map(|x| self.g.hedge(x, ay)).collect()
        } else {
            Vec::new()
        }
    }
}

impl Rules for SlitherGame {
    type Move = SlitherMove;

    fn size(&self) -> (f32, f32) {
        (self.g.w as f32, self.g.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<SlitherMove> {
        match *input {
            Input::Down { x, y, button } if button != Button::Middle => {
                let hidden = self.cursor.pointer(cell_at(x, y, self.g.w, self.g.h));
                self.kind = if button == Button::Left { LINE } else { CROSS };
                self.last = self.nearest_vertex(x, y);
                let e = self.nearest_edge(x, y);
                if e == NO {
                    self.stroke = self.kind;
                    return Act::None.or_redraw(hidden);
                }
                self.stroke = self.toggled(e, self.kind);
                Act::Move(SlitherMove(vec![(e as u32, self.stroke)])).or_redraw(hidden)
            }
            Input::Drag { x, y, button } if button != Button::Middle => {
                let v = self.nearest_vertex(x, y);
                if v == NO || v == self.last {
                    return Act::None;
                }
                let from = std::mem::replace(&mut self.last, v);
                if from == NO {
                    return Act::None;
                }
                let changes: Vec<(u32, u8)> = self
                    .path(from, v)
                    .into_iter()
                    .filter(|&e| if self.stroke == UNK { self.e[e] == self.kind } else { self.e[e] != self.stroke })
                    .map(|e| (e as u32, self.stroke))
                    .collect();
                if changes.is_empty() { Act::None } else { Act::Move(SlitherMove(changes)) }
            }
            // A cell has no click of its own: Enter and X are its right and bottom sides.
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(c, button) => self.key_side(c, if button == Button::Left { 1 } else { 2 }),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => self.side_key(code),
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &SlitherMove) -> Option<String> {
        let [(e, s), ref rest @ ..] = mv.0[..] else { return None };
        if !rest.is_empty() {
            let done = match s {
                LINE => "lines drawn",
                CROSS => "crosses",
                _ => "edges cleared",
            };
            return Some(format!("{} {done}", mv.0.len()));
        }
        let what = match s {
            LINE => "line",
            CROSS => "cross",
            _ => "clear",
        };
        // The edge as a side of a cell: its top or left, at the far rim its bottom or right.
        let (e, w, h) = (e as usize, self.g.w, self.g.h);
        let (side, x, y) = if e < self.g.nh() {
            let (x, y) = (e % w, e / w);
            if y < h { ("above", x, y) } else { ("below", x, h - 1) }
        } else {
            let k = e - self.g.nh();
            let (x, y) = (k % (w + 1), k / (w + 1));
            if x < w { ("left of", x, y) } else { ("right of", w - 1, y) }
        };
        Some(format!("{what} {side} r{}c{}", y + 1, x + 1))
    }

    fn apply(&mut self, mv: SlitherMove) -> SlitherMove {
        let mut inverse = Vec::with_capacity(mv.0.len());
        let mut changed = false;
        for (e, s) in mv.0 {
            inverse.push((e, self.e[e as usize]));
            changed |= self.set(e as usize, s);
        }
        inverse.reverse();
        if changed {
            let e = &self.e;
            self.one_loop = self.bad_verts == 0
                && !self.line_list.is_empty()
                && walk(&self.g, |i| e[i] == LINE, self.line_list[0] as usize) == Some(self.line_list.len());
        }
        SlitherMove(inverse)
    }

    fn solved(&self) -> bool {
        self.one_loop && self.bad_verts == 0 && self.met == self.clues
    }

    fn solve_move(&self) -> SlitherMove {
        let mut changes = Vec::new();
        for (i, (&cur, &line)) in self.e.iter().zip(&self.sol).enumerate() {
            let want = if line {
                LINE
            } else if cur == LINE {
                UNK
            } else {
                cur
            };
            if want != cur {
                changes.push((i as u32, want));
            }
        }
        SlitherMove(changes)
    }

    fn solve_steps(&self) -> Option<Vec<SlitherMove>> {
        Some(crate::game::pieces(self.solve_move().0).into_iter().map(SlitherMove).collect())
    }

    fn status(&self) -> String {
        let lines = if self.line_list.is_empty() {
            "no lines yet"
        } else if self.one_loop {
            "the lines form one loop"
        } else {
            "the lines are not one loop yet"
        };
        format!("{} of {} clues met; {lines}", self.met, self.clues)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

impl SlitherGame {
    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let g = self.g;
        let (w, h) = (g.w, g.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s > 1 || v.scale < DETAIL_SCALE {
            // One flat sample per stride: shaded where a line touches the cell.
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let drawn = self.cnt[y * w + x] > 0;
                    let start = x;
                    x += s;
                    while x < x1 && (self.cnt[y * w + x] > 0) == drawn {
                        x += s;
                    }
                    let colour = if drawn { t.ink_soft } else { t.cell };
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            return;
        }
        let pad = 0.3;
        let fx0 = if x0 == 0 { -pad } else { x0 as f32 };
        let fy0 = if y0 == 0 { -pad } else { y0 as f32 };
        let fx1 = if x1 == w { w as f32 + pad } else { x1 as f32 };
        let fy1 = if y1 == h { h as f32 + pad } else { y1 as f32 };
        c.rect(fx0, fy0, fx1 - fx0, fy1 - fy0, t.cell);
        let ex = LINE_WIDTH / 2.0;
        // Crosses.
        if v.scale >= 12.0 {
            let r = 0.09;
            let mut cross = |mx: f32, my: f32| {
                c.line(mx - r, my - r, mx + r, my + r, 0.035, t.ink_soft);
                c.line(mx - r, my + r, mx + r, my - r, 0.035, t.ink_soft);
            };
            for y in y0..=y1 {
                for x in x0..x1 {
                    if self.e[g.hedge(x, y)] == CROSS {
                        cross(x as f32 + 0.5, y as f32);
                    }
                }
            }
            for y in y0..y1 {
                for x in x0..=x1 {
                    if self.e[g.vedge(x, y)] == CROSS {
                        cross(x as f32, y as f32 + 0.5);
                    }
                }
            }
        }
        // Lines, merged into straight runs.
        for y in y0..=y1 {
            let mut x = x0;
            while x < x1 {
                if self.e[g.hedge(x, y)] != LINE {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < x1 && self.e[g.hedge(x, y)] == LINE {
                    x += 1;
                }
                c.line(start as f32 - ex, y as f32, x as f32 + ex, y as f32, LINE_WIDTH, t.ink);
            }
        }
        for x in x0..=x1 {
            let mut y = y0;
            while y < y1 {
                if self.e[g.vedge(x, y)] != LINE {
                    y += 1;
                    continue;
                }
                let start = y;
                while y < y1 && self.e[g.vedge(x, y)] == LINE {
                    y += 1;
                }
                c.line(x as f32, start as f32 - ex, x as f32, y as f32 + ex, LINE_WIDTH, t.ink);
            }
        }
        if v.scale >= 6.0 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    c.disc(x as f32, y as f32, 0.06, t.ink);
                }
            }
        }
        if v.scale >= 9.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let k = self.clue[i];
                    if k != NONE {
                        let colour = match self.cnt[i].cmp(&k) {
                            std::cmp::Ordering::Greater => t.err,
                            std::cmp::Ordering::Equal => t.ink_soft,
                            std::cmp::Ordering::Less => t.ink,
                        };
                        c.num(x as f32 + 0.5, y as f32 + 0.5, 0.6, colour, k as u64);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, load};

    fn decode(desc: &[u8]) -> (G, Vec<bool>, Vec<u8>) {
        let mut r = Reader::new(desc);
        let g = G { w: r.var().unwrap() as usize, h: r.var().unwrap() as usize };
        let n = g.cells();
        let inside = unpack(r.take(n.div_ceil(8)).unwrap(), n);
        let shown = unpack(r.take(n.div_ceil(8)).unwrap(), n);
        let clue = numbers(&g, &inside).iter().zip(&shown).map(|(&k, &s)| if s { k } else { NONE }).collect();
        (g, inside, clue)
    }

    /// Whether `inside` bounds exactly one loop (every vertex of degree 0 or 2, connected).
    fn single_loop(g: &G, inside: &[bool]) -> bool {
        let line: Vec<bool> = (0..g.edges()).map(|e| g.boundary(inside, e)).collect();
        let total = line.iter().filter(|&&b| b).count();
        let degrees_ok = (0..g.verts()).all(|v| {
            let d = g.vert_edges(v).iter().filter(|&&e| e != NO && line[e]).count();
            d == 0 || d == 2
        });
        let Some(start) = line.iter().position(|&b| b) else { return false };
        degrees_ok && walk(g, |e| line[e], start) == Some(total)
    }

    #[test]
    fn generated_loops_are_single_and_pruned_boards_solve() {
        for (w, h) in [(3, 3), (5, 5), (7, 7), (10, 10), (15, 15), (30, 20), (50, 50), (100, 70)] {
            for seed in 0..4 {
                let desc = generate("slither", &format!("w={w},h={h}"), &format!("s{seed}")).unwrap();
                let (g, inside, clue) = decode(&desc);
                assert!(single_loop(&g, &inside), "{w}x{h} seed {seed}");
                let area = inside.iter().filter(|&&b| b).count();
                assert!(area * 5 >= w * h * 2, "{w}x{h}: region of {area} cells");
                let shown = clue.iter().filter(|&&k| k != NONE).count();
                if w * h <= PRUNE_LIMIT {
                    assert!(solves(&g, &clue), "{w}x{h} seed {seed}: solver does not finish");
                    assert!(shown < w * h, "{w}x{h}: nothing pruned");
                } else {
                    assert_eq!(shown, w * h);
                }
                if seed == 0 {
                    println!("{w}x{h}: {shown} of {} clues shown", w * h);
                }
            }
        }
    }

    #[test]
    fn small_boards_have_exactly_one_loop() {
        for (w, h) in [(3, 3), (3, 4), (4, 3), (4, 4)] {
            for seed in 0..8 {
                let desc = generate("slither", &format!("w={w},h={h}"), &format!("b{seed}")).unwrap();
                let (g, inside, clue) = decode(&desc);
                let n = g.cells();
                let mut found = 0;
                let mut cand = vec![false; n];
                for mask in 1u32..(1 << n) {
                    for (c, b) in cand.iter_mut().enumerate() {
                        *b = mask >> c & 1 != 0;
                    }
                    let fits = numbers(&g, &cand).iter().zip(&clue).all(|(&k, &want)| want == NONE || k == want);
                    if fits && single_loop(&g, &cand) {
                        found += 1;
                        assert_eq!(cand, inside, "{w}x{h} seed {seed}: another loop fits");
                    }
                }
                assert_eq!(found, 1, "{w}x{h} seed {seed}");
            }
        }
    }

    /// Loops meeting `clue`, up to 2, by trying each cell inside and outside in
    /// turn; a number is checked once the cell below its own is set.
    fn count_loops(g: &G, clue: &[u8], inside: &mut Vec<bool>, c: usize) -> usize {
        if c == g.cells() {
            let fits = numbers(g, inside).iter().zip(clue).all(|(&k, &want)| want == NONE || k == want);
            return (fits && single_loop(g, inside)) as usize;
        }
        let mut found = 0;
        for b in [false, true] {
            inside[c] = b;
            // The cell above has all its neighbours now.
            let fits = c.checked_sub(g.w).is_none_or(|d| {
                let (x, y) = (d % g.w, d / g.w);
                let side = |ok: bool, i: usize| ok && inside[i];
                let around = [
                    side(x > 0, d.wrapping_sub(1)),
                    side(x + 1 < g.w, d + 1),
                    side(y > 0, d.wrapping_sub(g.w)),
                    side(true, c),
                ];
                clue[d] == NONE || around.iter().filter(|&&a| a != inside[d]).count() == clue[d] as usize
            });
            if fits {
                found += count_loops(g, clue, inside, c + 1);
            }
            if found > 1 {
                break;
            }
        }
        found
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        for (w, h) in [(2, 2), (2, 3), (3, 3), (4, 4), (5, 5), (6, 5), (5, 6), (2, 14), (14, 2), (3, 9)] {
            for seed in 0..12 {
                let desc = generate("slither", &format!("w={w},h={h},unique=on"), &format!("u{seed}")).unwrap();
                let (g, _, clue) = decode(&desc);
                assert_eq!(count_loops(&g, &clue, &mut vec![false; w * h], 0), 1, "{w}x{h} seed {seed}");
            }
        }
        // The counter does find a second loop.
        assert!(count_loops(&G { w: 3, h: 3 }, &[NONE; 9], &mut vec![false; 9], 0) > 1);
    }

    /// Above [`PRUNE_LIMIT`], where the numbers are revealed: the whole-board
    /// solver, from scratch, finishes and finds the loop.
    #[test]
    fn large_unique_boards_are_proved() {
        for (w, h) in [(51, 50), (100, 70), (2, 1300), (1300, 2), (3, 900), (200, 150)] {
            for seed in 0..3 {
                let desc = generate("slither", &format!("w={w},h={h},unique=on"), &format!("l{seed}")).unwrap();
                let (g, inside, clue) = decode(&desc);
                assert!(single_loop(&g, &inside), "{w}x{h} seed {seed}");
                let mut s = Solver::new(g, &clue);
                s.run();
                assert_eq!(s.unknown, 0, "{w}x{h} seed {seed}");
                assert!((0..g.edges()).all(|e| (s.e[e] == LINE) == g.boundary(&inside, e)), "{w}x{h}");
                let shown = clue.iter().filter(|&&k| k != NONE).count();
                println!("{w}x{h}: {}% of numbers shown", shown * 100 / (w * h));
                // A strip has little room to say anything twice.
                assert!(shown * 10 < w * h * if w.min(h) > 3 { 6 } else { 8 }, "{w}x{h}: {shown} numbers shown");
            }
        }
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in [
            ("", "s1", 0x6E549300),
            ("w=2,h=2", "s2", 0xB7AF88A4),
            ("w=3,h=9", "s3", 0xB96315CB),
            ("w=15,h=15", "s4", 0x8C240B78),
            ("w=30,h=20", "s5", 0x86D467FD),
            ("w=50,h=50", "s6", 0xDE8E324A),
            ("w=51,h=50", "s7", 0x48AF1B81),
            ("w=100,h=70", "s8", 0xEC1E06EF),
            ("w=300,h=200", "s9", 0x5642927B),
        ] {
            let hash = |params: &str| {
                let d = generate("slither", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    fn click(game: &mut dyn Game, x: f32, y: f32, button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    fn midpoint(g: &G, e: usize) -> (f32, f32) {
        let s = g.w + 1;
        let (a, b) = g.ends(e);
        ((a % s + b % s) as f32 / 2.0, (a / s + b / s) as f32 / 2.0)
    }

    #[test]
    fn drawing_the_solution_wins() {
        for params in ["w=7,h=7", "w=60,h=50"] {
            let desc = generate("slither", params, "play").unwrap();
            let (g, inside, _) = decode(&desc);
            let mut game = load("slither", &desc).unwrap();
            // A stray cross and line first, taken back.
            click(&mut *game, 0.5, 0.05, Button::Right);
            click(&mut *game, 0.05, 0.5, Button::Left);
            click(&mut *game, 0.05, 0.5, Button::Left);
            let lines: Vec<usize> = (0..g.edges()).filter(|&e| g.boundary(&inside, e)).collect();
            for (i, &e) in lines.iter().enumerate() {
                assert!(!game.solved(), "{params}: solved after {i} lines");
                let (x, y) = midpoint(&g, e);
                click(&mut *game, x + 0.1, y + 0.1, Button::Left);
            }
            assert!(game.solved(), "{params}: {}", game.status());
            assert!(game.status().ends_with("one loop"));
            game.undo();
            assert!(!game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("slither", "", "keys").unwrap();
        let (g, inside, _) = decode(&desc);
        let mut game = load("slither", &desc).unwrap();
        // A side's key only shows the hidden cursor.
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        for (n, e) in (0..g.edges()).filter(|&e| g.boundary(&inside, e)).enumerate() {
            assert!(!game.solved());
            // By turns from both of the edge's cells, with every key that draws.
            let sides = g.sides(e);
            let c = if sides[n % 2] != NO { sides[n % 2] } else { sides[(n + 1) % 2] };
            let code = match g.cell_edges(c).iter().position(|&x| x == e).unwrap() {
                0 => 'w' as u32,
                1 if n % 4 < 2 => key::ENTER,
                1 => 'D' as u32,
                2 if n % 4 < 2 => 'x' as u32,
                2 => 's' as u32,
                _ => 'a' as u32,
            };
            press_at(game.as_mut(), g.w, &mut at, c, code);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn dragging_draws_a_run_of_lines() {
        let desc = generate("slither", "w=5,h=5", "drag").unwrap();
        let mut game = SlitherGame::from_desc(&desc).unwrap();
        let b = Button::Left;
        let inputs = [
            Input::Down { x: 0.5, y: 0.0, button: b },
            Input::Drag { x: 1.0, y: 0.1, button: b },
            Input::Drag { x: 3.0, y: 0.0, button: b },
            Input::Drag { x: 3.1, y: 1.0, button: b },
            Input::Up { x: 3.1, y: 1.0, button: b },
        ];
        for i in &inputs {
            if let Act::Move(mv) = game.input(i) {
                game.apply(mv);
            }
        }
        let g = game.g;
        let want = [g.hedge(0, 0), g.hedge(1, 0), g.hedge(2, 0), g.vedge(3, 0)];
        for (e, &edge) in game.e.iter().enumerate().take(g.edges()) {
            assert_eq!(edge == LINE, want.contains(&e), "edge {e}");
        }
        assert_eq!(game.bad_verts, 2);
    }

    /// A board with no numbers whose solution is the square round cell (1, 1).
    fn blank(w: usize, h: usize) -> Vec<u8> {
        let mut inside = vec![false; w * h];
        inside[w + 1] = true;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(&inside));
        out.bytes(&pack(&vec![false; w * h]));
        out.0
    }

    fn square(game: &mut dyn Game, x: f32, y: f32) {
        for (dx, dy) in [(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)] {
            click(game, x + dx, y + dy, Button::Left);
        }
    }

    #[test]
    fn two_loops_do_not_win() {
        let mut game = load("slither", &blank(6, 3)).unwrap();
        square(&mut *game, 0.0, 0.0);
        assert!(game.solved(), "one loop with no numbers wins");
        square(&mut *game, 3.0, 1.0);
        assert!(!game.solved(), "two loops");
        assert!(game.status().ends_with("not one loop yet"));
        // Remove the first square: one loop again.
        square(&mut *game, 0.0, 0.0);
        assert!(game.solved());
    }

    #[test]
    fn corrupt_solutions_are_rejected() {
        // Two separate inside cells: two loops.
        let mut inside = vec![false; 25];
        inside[6] = true;
        inside[18] = true;
        let mut out = Writer::new();
        out.var(5);
        out.var(5);
        out.bytes(&pack(&inside));
        out.bytes(&pack(&[false; 25]));
        assert!(load("slither", &out.0).is_err());
    }

    #[test]
    fn largest_preset_generates_and_loads() {
        let start = std::time::Instant::now();
        let desc = generate("slither", "w=700,h=500", "big").unwrap();
        let game = load("slither", &desc).unwrap();
        println!("700x500 in {:.2?}", start.elapsed());
        assert!(!game.solved());
        assert!(game.status().contains(" of 350000 clues met"));
        let (_, inside, _) = decode(&desc);
        assert!(inside.iter().filter(|&&b| b).count() * 5 >= 350_000 * 2);
    }
}
