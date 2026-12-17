//! Masyu: draw one closed loop through cell centres that passes every circle.
//!
//! At a black circle the loop turns and runs straight through the next cell
//! on both sides; at a white circle it runs straight and turns in at least one
//! of the two cells beside it. Cells without circles may be left out.
//!
//! Generation: the loop is the boundary of a random blob of "dual" squares
//! (the squares whose corners are cell centres). The blob grows one square at
//! a time, and only by squares whose neighbours in the blob form a single run
//! around them that touches a side; that keeps the blob and its complement in
//! one piece without pinch points, so its boundary is one simple loop. Every
//! loop cell that meets the black or the white condition is a candidate
//! circle. Up to [`PROVE_LIMIT`] cells a propagation solver (edge states line
//! / none / unknown, the circle rules, degree 0 or 2, no early closing of a
//! loop) must finish from all candidates, otherwise another loop is grown;
//! then circles are removed in random order while it still finishes, which
//! proves the loop unique. Above the limit all candidates are kept and any
//! valid loop wins.
//!
//! Edges are numbered `2 * cell + 0` (to the right) and `2 * cell + 1`
//! (downwards); directions are 0 right, 1 down, 2 left, 3 up.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};

pub struct Masyu;

const MAX_SIDE: usize = 1000;
/// Up to this many cells the generator proves the loop unique.
const PROVE_LIMIT: usize = 1600;
/// Loops grown before the generator gives up proving and accepts any valid loop.
const ATTEMPTS: usize = 60;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;

const WHITE: u8 = 1;
const BLACK: u8 = 2;

// Edge states in play.
const EMPTY: u8 = 0;
const LINE: u8 = 1;
const CROSS: u8 = 2;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 7), ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 7)];

impl Puzzle for Masyu {
    fn id(&self) -> &'static str {
        "masyu"
    }
    fn name(&self) -> &'static str {
        "Masyu"
    }
    fn blurb(&self) -> &'static str {
        "Draw one closed loop through the cell centres that passes through every circle: turning on black \
         circles, going straight on white ones."
    }
    fn help(&self) -> &'static str {
        "Click near the border between two cells to draw or remove a line across it, or drag from cell to cell \
         to draw lines; right-click (or right-drag) to mark a border with a cross. At a black circle the loop \
         turns and goes straight through the cells on both sides; at a white circle it goes straight and turns \
         in the cell before or after it. Up to 1600 cells the loop is unique and follows by reasoning; on bigger \
         boards any loop that obeys the rules wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6x6", "w=6,h=6"),
            ("7x7", "w=7,h=7"),
            ("10x10", "w=10,h=10"),
            ("15x12", "w=15,h=12"),
            ("25x20", "w=25,h=20"),
            ("100x70", "w=100,h=70"),
            ("500x350", "w=500,h=350"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let g = Grid { w: p.usize("w"), h: p.usize("h") };
        let (sol, circ) = make(g, rng);
        let n = g.w * g.h;
        let mut out = Writer::new();
        out.var(g.w as u64);
        out.var(g.h as u64);
        for bit in 0..2 {
            let mut bytes = vec![0u8; n.div_ceil(8)];
            for (i, &m) in sol.iter().enumerate() {
                bytes[i / 8] |= (m >> bit & 1) << (i % 8);
            }
            out.bytes(&bytes);
        }
        let mut bytes = vec![0u8; n.div_ceil(4)];
        for (i, &k) in circ.iter().enumerate() {
            bytes[i / 4] |= k << (i % 4 * 2);
        }
        out.bytes(&bytes);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn parse(desc: &[u8]) -> Result<MasyuGame, String> {
    const CORRUPT: &str = "puzzle description is corrupt";
    let mut r = Reader::new(desc);
    let w = r.range(4, MAX_SIDE)?;
    let h = r.range(4, MAX_SIDE)?;
    let g = Grid { w, h };
    let n = w * h;
    let mut sol = vec![0u8; n];
    for bit in 0..2 {
        let bytes = r.take(n.div_ceil(8))?;
        for (i, m) in sol.iter_mut().enumerate() {
            *m |= (bytes[i / 8] >> (i % 8) & 1) << bit;
        }
    }
    for (i, &m) in sol.iter().enumerate() {
        if (m & 1 != 0 && i % w + 1 == w) || (m & 2 != 0 && i / w + 1 == h) {
            return Err(CORRUPT.into());
        }
    }
    let bytes = r.take(n.div_ceil(4))?;
    let circ: Vec<u8> = (0..n).map(|i| bytes[i / 4] >> (i % 4 * 2) & 3).collect();
    if circ.contains(&3) {
        return Err(CORRUPT.into());
    }
    let ncirc = circ.iter().filter(|&&k| k != 0).count();
    let first = circ.iter().position(|&k| k != 0);
    Ok(MasyuGame {
        g,
        circ,
        sol,
        e: vec![EMPTY; 2 * n],
        deg: vec![0; n],
        ok: vec![false; n],
        ncirc,
        first,
        bad_deg: 0,
        bad_circ: ncirc,
        lines: 0,
        one_loop: false,
        press: None,
        drag: None,
        dragged: false,
        stroke: None,
    })
}

#[derive(Clone, Copy)]
struct Grid {
    w: usize,
    h: usize,
}

impl Grid {
    /// The neighbour of cell `i` in direction `d`.
    fn step(self, i: usize, d: usize) -> Option<usize> {
        let (x, y) = (i % self.w, i / self.w);
        match d & 3 {
            0 => (x + 1 < self.w).then(|| i + 1),
            1 => (y + 1 < self.h).then(|| i + self.w),
            2 => (x > 0).then(|| i - 1),
            _ => (y > 0).then(|| i - self.w),
        }
    }

    /// The edge leaving cell `i` in direction `d`.
    fn edge(self, i: usize, d: usize) -> Option<usize> {
        let j = self.step(i, d)?;
        Some(match d & 3 {
            0 => 2 * i,
            1 => 2 * i + 1,
            2 => 2 * j,
            _ => 2 * j + 1,
        })
    }

    /// The two cells an edge joins.
    fn ends(self, e: usize) -> (usize, usize) {
        let i = e / 2;
        (i, if e.is_multiple_of(2) { i + 1 } else { i + self.w })
    }

    /// The edge between two cells, if they are side neighbours.
    fn between(self, a: usize, b: usize) -> Option<usize> {
        (0..4).find(|&d| self.step(a, d) == Some(b)).and_then(|d| self.edge(a, d))
    }

    /// Cells within Manhattan distance 2 of `i`.
    fn near(self, i: usize, mut f: impl FnMut(usize)) {
        let (x, y) = ((i % self.w) as isize, (i / self.w) as isize);
        for dy in -2isize..=2 {
            let r = 2 - dy.abs();
            for dx in -r..=r {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 0 && ny >= 0 && (nx as usize) < self.w && (ny as usize) < self.h {
                    f(ny as usize * self.w + nx as usize);
                }
            }
        }
    }
}

/// Whether the circle of `kind` at cell `c` is satisfied by the edges for
/// which `line` is true.
fn holds(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool) -> bool {
    let on = |i: usize, d: usize| g.edge(i, d).is_some_and(&line);
    let deg = |i: usize| (0..4).filter(|&d| on(i, d)).count();
    if deg(c) != 2 {
        return false;
    }
    let straight = on(c, 0) && on(c, 2) || on(c, 1) && on(c, 3);
    // Whether the loop goes straight through the neighbour in direction d.
    let through = |d: usize| {
        let n = g.step(c, d).expect("a line leads to a neighbour");
        deg(n) == 2 && on(n, d)
    };
    let turns = |d: usize| {
        let n = g.step(c, d).expect("a line leads to a neighbour");
        deg(n) == 2 && !on(n, d)
    };
    let legs: Vec<usize> = (0..4).filter(|&d| on(c, d)).collect();
    match kind {
        BLACK => !straight && through(legs[0]) && through(legs[1]),
        _ => straight && (turns(legs[0]) || turns(legs[1])),
    }
}

/// A loop (per cell: bit 0 a line to the right, bit 1 a line downwards) and
/// its circles, proven unique up to [`PROVE_LIMIT`] cells.
fn make(g: Grid, rng: &mut Rng) -> (Vec<u8>, Vec<u8>) {
    let n = g.w * g.h;
    if n > PROVE_LIMIT {
        let sol = boundary(g, &grow_blob(g, rng));
        let circ = candidates(g, &sol);
        return (sol, circ);
    }
    let mut last = None;
    for _ in 0..ATTEMPTS {
        let mut ins = grow_blob(g, rng);
        for _ in 0..n {
            let sol = boundary(g, &ins);
            let mut circ = candidates(g, &sol);
            let mut s = Solver::new(g, &circ);
            s.run();
            if !s.bad && s.closed {
                let mut order: Vec<usize> = (0..n).filter(|&i| circ[i] != 0).collect();
                rng.shuffle(&mut order);
                for i in order {
                    let k = std::mem::replace(&mut circ[i], 0);
                    if !solve(g, &circ) {
                        circ[i] = k;
                    }
                }
                return (sol, circ);
            }
            // Change the loop where the solver got stuck: toggle a square beside an undecided loop edge.
            let open: Vec<usize> = (0..2 * n).filter(|&e| s.e[e] == UNK && sol[e / 2] >> (e % 2) & 1 == 1).collect();
            last = Some((sol, circ));
            if open.is_empty() {
                break;
            }
            // Several stuck places at once, so a round costs one solve however many there are.
            for _ in 0..(open.len() / 8).max(1) {
                let e = open[rng.below(open.len())];
                let (x, y) = ((e / 2 % g.w) as isize, (e / 2 / g.w) as isize);
                let mut sides = if e.is_multiple_of(2) { [(x, y - 1), (x, y)] } else { [(x - 1, y), (x, y)] };
                rng.shuffle(&mut sides);
                for (a, b) in sides {
                    if a >= 0 && b >= 0 && (a as usize) < g.w - 1 && (b as usize) < g.h - 1 {
                        let t = b as usize * (g.w - 1) + a as usize;
                        if simple(g, &ins, t) {
                            ins[t] = !ins[t];
                            break;
                        }
                    }
                }
            }
        }
    }
    // Not seen in tests; the loop is still valid and any valid loop wins.
    last.expect("at least one attempt")
}

/// A random tree-like blob of dual squares: it grows from one square by
/// squares that touch it along exactly one side, as long as that keeps it
/// and its complement in one piece, until nothing more can be added.
fn grow_blob(g: Grid, rng: &mut Rng) -> Vec<bool> {
    let (sw, sh) = (g.w - 1, g.h - 1);
    let mut ins = vec![false; sw * sh];
    let mut queued = vec![false; sw * sh];
    let mut front: Vec<u32> = Vec::new();
    let neighbours = |s: usize| {
        let (x, y) = (s % sw, s / sw);
        [(x + 1 < sw).then(|| s + 1), (x > 0).then(|| s - 1), (y + 1 < sh).then(|| s + sw), (y > 0).then(|| s - sw)]
    };
    let add = |s: usize, ins: &mut [bool], queued: &mut [bool], front: &mut Vec<u32>| {
        ins[s] = true;
        for t in neighbours(s).into_iter().flatten() {
            if !ins[t] && !queued[t] {
                queued[t] = true;
                front.push(t as u32);
            }
        }
    };
    add(rng.below(sw * sh), &mut ins, &mut queued, &mut front);
    while !front.is_empty() {
        let s = front.swap_remove(rng.below(front.len())) as usize;
        queued[s] = false;
        let touching = neighbours(s).into_iter().flatten().filter(|&t| ins[t]).count();
        if !ins[s] && touching == 1 && simple(g, &ins, s) {
            add(s, &mut ins, &mut queued, &mut front);
        }
    }
    ins
}

/// Whether square (x, y) of the dual grid is in the blob.
fn inside(g: Grid, ins: &[bool], x: isize, y: isize) -> bool {
    let (sw, sh) = (g.w - 1, g.h - 1);
    x >= 0 && y >= 0 && (x as usize) < sw && (y as usize) < sh && ins[y as usize * sw + x as usize]
}

/// Whether toggling square s keeps the blob and its complement each in one
/// piece without pinch points: its neighbours in the blob form one run around
/// it, and both that run and the rest include a side neighbour.
fn simple(g: Grid, ins: &[bool], s: usize) -> bool {
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let sw = g.w - 1;
    let (x, y) = ((s % sw) as isize, (s / sw) as isize);
    let b: [bool; 8] = std::array::from_fn(|k| inside(g, ins, x + RING[k].0, y + RING[k].1));
    let runs = (0..8).filter(|&k| b[k] && !b[(k + 7) % 8]).count();
    runs == 1 && (0..8).step_by(2).any(|k| b[k]) && (0..8).step_by(2).any(|k| !b[k])
}

/// The loop around a blob: per cell, bit 0 a line to the right, bit 1 a line downwards.
fn boundary(g: Grid, ins: &[bool]) -> Vec<u8> {
    let inside = |x: isize, y: isize| inside(g, ins, x, y);
    let mut sol = vec![0u8; g.w * g.h];
    for y in 0..g.h {
        for x in 0..g.w {
            let (xi, yi) = (x as isize, y as isize);
            let mut m = 0;
            if x + 1 < g.w && inside(xi, yi - 1) != inside(xi, yi) {
                m |= 1;
            }
            if y + 1 < g.h && inside(xi - 1, yi) != inside(xi, yi) {
                m |= 2;
            }
            sol[y * g.w + x] = m;
        }
    }
    sol
}

/// Every loop cell that meets the black or the white condition.
fn candidates(g: Grid, sol: &[u8]) -> Vec<u8> {
    let line = |e: usize| sol[e / 2] >> (e % 2) & 1 == 1;
    (0..sol.len())
        .map(|c| {
            if holds(g, c, BLACK, line) {
                BLACK
            } else if holds(g, c, WHITE, line) {
                WHITE
            } else {
                0
            }
        })
        .collect()
}

// Solver edge states.
const UNK: u8 = 0;
const YES: u8 = 1;
const NO: u8 = 2;

/// Whether the circles determine the loop by propagation alone.
fn solve(g: Grid, circ: &[u8]) -> bool {
    let mut s = Solver::new(g, circ);
    s.run();
    !s.bad && s.closed
}

struct Solver<'a> {
    g: Grid,
    circ: &'a [u8],
    ncirc: u32,
    e: Vec<u8>,
    /// Lines and unknown edges at each cell.
    dl: Vec<u8>,
    du: Vec<u8>,
    /// For a path's end cell: the other end, the path's lines and circles.
    end: Vec<u32>,
    plen: Vec<u32>,
    pcirc: Vec<u32>,
    lines: u32,
    closed: bool,
    bad: bool,
    queue: Vec<u32>,
    inq: Vec<bool>,
}

impl<'a> Solver<'a> {
    fn new(g: Grid, circ: &'a [u8]) -> Self {
        let n = g.w * g.h;
        let mut e = vec![NO; 2 * n];
        let mut du = vec![0u8; n];
        for i in 0..n {
            for d in 0..2 {
                if let Some(id) = g.edge(i, d) {
                    e[id] = UNK;
                    let (a, b) = g.ends(id);
                    du[a] += 1;
                    du[b] += 1;
                }
            }
        }
        Solver {
            g,
            circ,
            ncirc: circ.iter().filter(|&&k| k != 0).count() as u32,
            e,
            dl: vec![0; n],
            du,
            end: vec![0; n],
            plen: vec![0; n],
            pcirc: vec![0; n],
            lines: 0,
            closed: false,
            bad: false,
            queue: (0..n as u32).rev().collect(),
            inq: vec![true; n],
        }
    }

    fn get(&self, i: usize, d: usize) -> u8 {
        self.g.edge(i, d).map_or(NO, |e| self.e[e])
    }

    fn set_dir(&mut self, i: usize, d: usize, v: u8) {
        match self.g.edge(i, d) {
            Some(e) => self.set(e, v),
            None if v == YES => self.bad = true,
            None => {}
        }
    }

    fn set(&mut self, e: usize, v: u8) {
        if self.bad || self.e[e] == v {
            return;
        }
        if self.e[e] != UNK {
            self.bad = true;
            return;
        }
        self.e[e] = v;
        let (a, b) = self.g.ends(e);
        self.du[a] -= 1;
        self.du[b] -= 1;
        if v == YES {
            self.lines += 1;
            self.dl[a] += 1;
            self.dl[b] += 1;
            if self.dl[a] > 2 || self.dl[b] > 2 {
                self.bad = true;
                return;
            }
            self.join(a, b);
        }
        for c in [a, b] {
            self.g.near(c, |j| {
                if (j == a || j == b || self.circ[j] != 0) && !self.inq[j] {
                    self.inq[j] = true;
                    self.queue.push(j as u32);
                }
            });
        }
    }

    /// A path end (after a line to it was counted): its other end, lines and circles.
    fn path(&self, a: usize) -> (usize, u32, u32) {
        if self.dl[a] == 1 {
            (a, 0, (self.circ[a] != 0) as u32)
        } else {
            (self.end[a] as usize, self.plen[a], self.pcirc[a])
        }
    }

    fn join(&mut self, a: usize, b: usize) {
        let (ea, la, ca) = self.path(a);
        if ea == b {
            // Closes a loop: it must hold every line and every circle.
            self.closed = true;
            if la + 1 != self.lines || ca != self.ncirc {
                self.bad = true;
            }
            return;
        }
        let (eb, lb, cb) = self.path(b);
        let (l, c) = (la + lb + 1, ca + cb);
        self.end[ea] = eb as u32;
        self.end[eb] = ea as u32;
        self.plen[ea] = l;
        self.plen[eb] = l;
        self.pcirc[ea] = c;
        self.pcirc[eb] = c;
        if let Some(e) = self.g.between(ea, eb)
            && self.e[e] == UNK
            && !(l == self.lines && c == self.ncirc)
        {
            self.set(e, NO);
        }
    }

    fn run(&mut self) {
        while let Some(i) = self.queue.pop() {
            if self.bad || self.closed {
                return;
            }
            let i = i as usize;
            self.inq[i] = false;
            self.degree(i);
            match self.circ[i] {
                BLACK => self.black(i),
                WHITE => self.white(i),
                _ => {}
            }
        }
    }

    fn degree(&mut self, i: usize) {
        let (l, u) = (self.dl[i], self.du[i]);
        let fill = |s: &mut Self, v: u8| {
            for d in 0..4 {
                if s.get(i, d) == UNK {
                    s.set_dir(i, d, v);
                }
            }
        };
        match l {
            2 if u > 0 => fill(self, NO),
            1 if u == 0 => self.bad = true,
            1 if u == 1 => fill(self, YES),
            0 if self.circ[i] != 0 && u < 2 => self.bad = true,
            0 if self.circ[i] != 0 && u == 2 => fill(self, YES),
            0 if self.circ[i] == 0 && u == 1 => fill(self, NO),
            _ => {}
        }
    }

    /// Whether the black circle at `c` can send a leg in direction `d`.
    fn leg_ok(&self, c: usize, d: usize) -> bool {
        let Some(n) = self.g.step(c, d) else { return false };
        self.get(c, d) != NO
            && self.get(n, d) != NO
            && self.get(n, d + 1) != YES
            && self.get(n, d + 3) != YES
            && self.get(c, d + 2) != YES
            && self.circ[n] != BLACK
    }

    fn leg(&mut self, c: usize, d: usize) {
        self.set_dir(c, d, YES);
        self.set_dir(c, d + 2, NO);
        if let Some(n) = self.g.step(c, d) {
            self.set_dir(n, d, YES);
            self.set_dir(n, d + 1, NO);
            self.set_dir(n, d + 3, NO);
        }
    }

    fn black(&mut self, c: usize) {
        for d in 0..2 {
            let (p, q) = (self.leg_ok(c, d), self.leg_ok(c, d + 2));
            if !p && !q {
                self.bad = true;
            } else if !p || self.get(c, d + 2) == YES {
                self.leg(c, d + 2);
            } else if !q || self.get(c, d) == YES {
                self.leg(c, d);
            }
        }
    }

    /// Whether the white circle at `c` can run along axis `a` (0 across, 1 down).
    fn axis_ok(&self, c: usize, a: usize) -> bool {
        let (Some(p), Some(q)) = (self.g.step(c, a), self.g.step(c, a + 2)) else { return false };
        self.get(c, a) != NO
            && self.get(c, a + 2) != NO
            && self.get(c, a + 1) != YES
            && self.get(c, a + 3) != YES
            && !(self.straight(p, a) && self.straight(q, a + 2))
    }

    /// Whether a loop entering cell `p` along direction `a` must go on straight.
    fn straight(&self, p: usize, a: usize) -> bool {
        self.get(p, a) == YES || self.circ[p] == WHITE
    }

    fn white(&mut self, c: usize) {
        let (h, v) = (self.axis_ok(c, 0), self.axis_ok(c, 1));
        let a = match (h, v) {
            (false, false) => {
                self.bad = true;
                return;
            }
            (true, false) => 0,
            (false, true) => 1,
            (true, true) => return,
        };
        self.set_dir(c, a, YES);
        self.set_dir(c, a + 2, YES);
        self.set_dir(c, a + 1, NO);
        self.set_dir(c, a + 3, NO);
        let (Some(p), Some(q)) = (self.g.step(c, a), self.g.step(c, a + 2)) else { return };
        if self.straight(p, a) {
            self.set_dir(q, a + 2, NO);
        }
        if self.straight(q, a + 2) {
            self.set_dir(p, a, NO);
        }
    }
}

struct MasyuGame {
    g: Grid,
    circ: Vec<u8>,
    sol: Vec<u8>,
    /// Per edge: EMPTY, LINE or CROSS.
    e: Vec<u8>,
    /// Lines at each cell.
    deg: Vec<u8>,
    /// Per circle cell: its condition holds.
    ok: Vec<bool>,
    ncirc: usize,
    first: Option<usize>,
    /// Cells whose degree is neither 0 nor 2.
    bad_deg: usize,
    /// Circles whose condition fails.
    bad_circ: usize,
    lines: usize,
    one_loop: bool,
    // Input state, not part of the position.
    press: Option<(f32, f32, Button)>,
    drag: Option<usize>,
    dragged: bool,
    stroke: Option<u8>,
}

/// Edge changes; the inverse lists the old states in reverse order.
type MasyuMove = Vec<(u32, u8)>;

impl MasyuGame {
    fn line(&self, i: usize, d: usize) -> bool {
        self.g.edge(i, d).is_some_and(|e| self.e[e] == LINE)
    }

    fn set_edge(&mut self, e: usize, s: u8) -> u8 {
        let old = self.e[e];
        if old == s {
            return old;
        }
        self.e[e] = s;
        if (old == LINE) != (s == LINE) {
            let (a, b) = self.g.ends(e);
            let bad = |d: u8| (d != 0 && d != 2) as usize;
            for c in [a, b] {
                self.bad_deg -= bad(self.deg[c]);
                self.deg[c] = if s == LINE { self.deg[c] + 1 } else { self.deg[c] - 1 };
                self.bad_deg += bad(self.deg[c]);
            }
            if s == LINE {
                self.lines += 1;
            } else {
                self.lines -= 1;
            }
            self.g.near(a, |c| {
                if self.circ[c] != 0 {
                    let now = holds(self.g, c, self.circ[c], |e| self.e[e] == LINE);
                    if now != self.ok[c] {
                        self.ok[c] = now;
                        if now {
                            self.bad_circ -= 1;
                        } else {
                            self.bad_circ += 1;
                        }
                    }
                }
            });
        }
        old
    }

    /// The length of the loop through the first circle (all degrees are 0 or 2).
    fn walk(&self) -> usize {
        let start = match self.first {
            Some(c) => c,
            None => match (0..self.deg.len()).find(|&i| self.deg[i] > 0) {
                Some(c) => c,
                None => return 0,
            },
        };
        let (mut cur, mut from, mut len) = (start, usize::MAX, 0);
        loop {
            let Some(d) = (0..4).find(|&d| self.line(cur, d) && self.g.step(cur, d) != Some(from)) else {
                return len;
            };
            from = cur;
            cur = self.g.step(cur, d).expect("a line leads to a neighbour");
            len += 1;
            if cur == start || len > self.lines {
                return len;
            }
        }
    }

    /// The edge whose border is nearest to a point.
    fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        let i = cell_at(x, y, self.g.w, self.g.h)?;
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let dist = [1.0 - fx, 1.0 - fy, fx, fy];
        let d = (0..4).min_by(|&a, &b| dist[a].total_cmp(&dist[b]))?;
        self.g.edge(i, d)
    }

    /// What a stroke of `button` starting on an edge in state `s` sets edges to.
    fn stroke_for(button: Button, s: u8) -> u8 {
        match button {
            Button::Left if s == LINE => EMPTY,
            Button::Left => LINE,
            _ if s == CROSS => EMPTY,
            _ => CROSS,
        }
    }

    /// Whether a stroke setting `to` changes an edge in state `s`.
    fn stroke_changes(to: u8, button: Button, s: u8) -> bool {
        match (to, button) {
            (EMPTY, Button::Left) => s == LINE,
            (EMPTY, _) => s == CROSS,
            _ => s != to,
        }
    }

    fn drag_to(&mut self, x: f32, y: f32, button: Button) -> Act<MasyuMove> {
        let Some(to) = cell_at(x, y, self.g.w, self.g.h) else { return Act::None };
        let Some(mut cur) = self.drag else {
            self.drag = Some(to);
            return Act::None;
        };
        if cur == to {
            return Act::None;
        }
        self.dragged = true;
        let mut mv = Vec::new();
        while cur != to {
            let (cx, cy, tx, ty) = (cur % self.g.w, cur / self.g.w, to % self.g.w, to / self.g.w);
            let d = if cx < tx {
                0
            } else if cx > tx {
                2
            } else if cy < ty {
                1
            } else {
                3
            };
            let e = self.g.edge(cur, d).expect("the target is on the board");
            let to_state = *self.stroke.get_or_insert(Self::stroke_for(button, self.e[e]));
            if Self::stroke_changes(to_state, button, self.e[e]) {
                mv.push((e as u32, to_state));
            }
            cur = self.g.step(cur, d).expect("the target is on the board");
        }
        self.drag = Some(to);
        if mv.is_empty() { Act::None } else { Act::Move(mv) }
    }

    /// A circle broken beyond repair by what surrounds it.
    fn broken(&self, c: usize) -> bool {
        if self.ok[c] || self.deg[c] < 2 {
            return false;
        }
        if self.deg[c] > 2 {
            return true;
        }
        let straight = self.line(c, 0) && self.line(c, 2) || self.line(c, 1) && self.line(c, 3);
        if straight == (self.circ[c] == BLACK) {
            return true;
        }
        (0..4).filter(|&d| self.line(c, d)).all(|d| self.g.step(c, d).is_some_and(|n| self.deg[n] >= 2))
    }
}

impl Rules for MasyuGame {
    type Move = MasyuMove;

    fn size(&self) -> (f32, f32) {
        (self.g.w as f32, self.g.h as f32)
    }

    fn input(&mut self, input: &Input) -> Act<MasyuMove> {
        match *input {
            Input::Down { x, y, button } if button != Button::Middle => {
                self.press = Some((x, y, button));
                self.drag = cell_at(x, y, self.g.w, self.g.h);
                self.dragged = false;
                self.stroke = None;
                Act::None
            }
            Input::Drag { x, y, button } if self.press.is_some_and(|p| p.2 == button) => self.drag_to(x, y, button),
            Input::Up { .. } => {
                let Some((px, py, button)) = self.press.take() else { return Act::None };
                if self.dragged {
                    return Act::None;
                }
                let Some(e) = self.nearest(px, py) else { return Act::None };
                Act::Move(vec![(e as u32, Self::stroke_for(button, self.e[e]))])
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: MasyuMove) -> MasyuMove {
        let mut inv: MasyuMove = mv.into_iter().map(|(e, s)| (e, self.set_edge(e as usize, s))).collect();
        inv.reverse();
        self.one_loop = self.bad_deg == 0 && self.bad_circ == 0 && self.lines > 0 && self.walk() == self.lines;
        inv
    }

    fn solved(&self) -> bool {
        self.one_loop
    }

    fn solve_move(&self) -> MasyuMove {
        let mut mv = Vec::new();
        for (e, &s) in self.e.iter().enumerate() {
            let want = if self.sol[e / 2] >> (e % 2) & 1 == 1 {
                LINE
            } else if s == LINE {
                EMPTY
            } else {
                s
            };
            if want != s {
                mv.push((e as u32, want));
            }
        }
        mv
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} circles satisfied; ", self.ncirc - self.bad_circ, self.ncirc);
        s.push_str(if self.lines == 0 {
            "no lines yet"
        } else if self.bad_deg > 0 {
            "the lines have loose ends or branches"
        } else if self.one_loop {
            "one loop, solved"
        } else if self.bad_circ == 0 {
            "the lines form more than one loop"
        } else {
            "the lines form closed loops"
        });
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.g.w, self.g.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        if s > 1 || v.scale < DETAIL_SCALE {
            // Flat samples: cells on a line, else circles shaded by kind, merged into runs.
            let colour = |i: usize| match (self.deg[i] > 0, self.circ[i]) {
                (true, _) => t.accent,
                (_, BLACK) => t.ink_soft,
                (_, WHITE) => t.grid,
                _ => t.cell,
            };
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let k = colour(y * w + x);
                    let start = x;
                    x += s;
                    while x < x1 && colour(y * w + x) == k {
                        x += s;
                    }
                    if k != t.cell {
                        c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, k);
                    }
                }
            }
            c.frame(t, w, h);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let ink = if self.circ[i] != 0 && self.broken(i) { t.err } else { t.ink };
                match self.circ[i] {
                    BLACK => c.disc(cx, cy, 0.33, ink),
                    WHITE => {
                        c.disc(cx, cy, 0.33, t.cell);
                        c.ring(cx, cy, 0.3, 0.07, ink);
                    }
                    _ => {}
                }
            }
        }
        const WIDTH: f32 = 0.15;
        // Lines, merged into straight runs; they may start off screen.
        for y in y0..y1 {
            let mut x = x0.saturating_sub(1);
            while x < x1 {
                if self.e[2 * (y * w + x)] != LINE {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < x1 && self.e[2 * (y * w + x)] == LINE {
                    x += 1;
                }
                let fy = y as f32 + 0.5;
                c.line(start as f32 + 0.5, fy, x as f32 + 0.5, fy, WIDTH, t.accent);
            }
        }
        for x in x0..x1 {
            let mut y = y0.saturating_sub(1);
            while y < y1 {
                if self.e[2 * (y * w + x) + 1] != LINE {
                    y += 1;
                    continue;
                }
                let start = y;
                while y < y1 && self.e[2 * (y * w + x) + 1] == LINE {
                    y += 1;
                }
                let fx = x as f32 + 0.5;
                c.line(fx, start as f32 + 0.5, fx, y as f32 + 0.5, WIDTH, t.accent);
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                // Round off corners and line ends.
                if self.deg[i] > 0 && !(self.line(i, 0) && self.line(i, 2) || self.line(i, 1) && self.line(i, 3)) {
                    c.disc(cx, cy, WIDTH / 2.0, t.accent);
                }
                const ARM: f32 = 0.1;
                for d in 0..2 {
                    if self.e[2 * i + d] == CROSS {
                        let (mx, my) = if d == 0 { (cx + 0.5, cy) } else { (cx, cy + 0.5) };
                        c.line(mx - ARM, my - ARM, mx + ARM, my + ARM, 0.04, t.ink_soft);
                        c.line(mx - ARM, my + ARM, mx + ARM, my - ARM, 0.04, t.ink_soft);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    fn parsed(w: usize, h: usize, seed: &str) -> MasyuGame {
        parse(&generate("masyu", &format!("w={w},h={h}"), seed).unwrap()).unwrap()
    }

    /// The number of loop cells reached from one loop cell, and all loop cells.
    fn loop_cells(g: Grid, sol: &[u8]) -> (usize, usize) {
        let line = |i: usize, d: usize| g.edge(i, d).is_some_and(|e| sol[e / 2] >> (e % 2) & 1 == 1);
        let n = g.w * g.h;
        let deg: Vec<usize> = (0..n).map(|i| (0..4).filter(|&d| line(i, d)).count()).collect();
        assert!(deg.iter().all(|&d| d == 0 || d == 2), "a cell of degree other than 0 or 2");
        let start = (0..n).find(|&i| deg[i] == 2).expect("a loop");
        let (mut cur, mut from, mut len) = (start, usize::MAX, 0);
        loop {
            let d = (0..4).find(|&d| line(cur, d) && g.step(cur, d) != Some(from)).unwrap();
            from = cur;
            cur = g.step(cur, d).unwrap();
            len += 1;
            if cur == start {
                break;
            }
        }
        (len, deg.iter().filter(|&&d| d == 2).count())
    }

    #[test]
    fn generated_loop_is_one_loop_through_every_circle() {
        for (w, h) in [(4, 4), (6, 6), (7, 7), (10, 10), (15, 12), (25, 20), (60, 40), (4, 30)] {
            for seed in 0..6 {
                let game = parsed(w, h, &format!("l{seed}"));
                let (len, cells) = loop_cells(game.g, &game.sol);
                assert_eq!(len, cells, "{w}x{h}: more than one loop");
                assert!(game.ncirc > 0);
                let line = |e: usize| game.sol[e / 2] >> (e % 2) & 1 == 1;
                for c in 0..w * h {
                    if game.circ[c] != 0 {
                        assert!(holds(game.g, c, game.circ[c], line), "{w}x{h}: circle {c} broken");
                    }
                }
                if w * h <= PROVE_LIMIT {
                    assert!(solve(game.g, &game.circ), "{w}x{h} seed {seed}: not proven");
                }
            }
        }
    }

    /// All loops obeying the circles, by brute force over edges in cell order.
    fn count_solutions(g: Grid, circ: &[u8], limit: usize) -> usize {
        fn rec(g: Grid, circ: &[u8], e: &mut Vec<u8>, k: usize, found: &mut usize, limit: usize) {
            if *found >= limit {
                return;
            }
            let n = g.w * g.h;
            let deg = |e: &[u8], i: usize| (0..4).filter(|&d| g.edge(i, d).is_some_and(|x| e[x] == 1)).count();
            if k == 2 * n {
                let line = |x: usize| e[x] == 1;
                let lines = e.iter().filter(|&&s| s == 1).count();
                if lines == 0 || (0..n).any(|c| circ[c] != 0 && !holds(g, c, circ[c], line)) {
                    return;
                }
                let sol: Vec<u8> = (0..n).map(|i| e[2 * i] | e[2 * i + 1] << 1).collect();
                if loop_cells(g, &sol).0 == lines {
                    *found += 1;
                }
                return;
            }
            // Cell k/2 is complete once its right and down edges are chosen.
            let cell = k / 2;
            for v in [0, 1] {
                if v == 1 && g.edge(cell, k % 2).is_none_or(|x| x != k) {
                    continue;
                }
                e[k] = v;
                let done = k % 2 == 1;
                let fine = !done || {
                    let d = deg(e, cell);
                    (d == 0 && circ[cell] == 0) || d == 2
                };
                if fine && deg(e, cell) <= 2 {
                    rec(g, circ, e, k + 1, found, limit);
                }
                e[k] = 0;
            }
        }
        let mut e = vec![0u8; 2 * g.w * g.h];
        let mut found = 0;
        rec(g, circ, &mut e, 0, &mut found, limit);
        found
    }

    #[test]
    fn brute_force_agrees_the_loop_is_unique() {
        for (w, h) in [(4, 4), (5, 4), (5, 5)] {
            for seed in 0..5 {
                let game = parsed(w, h, &format!("u{seed}"));
                assert_eq!(count_solutions(game.g, &game.circ, 2), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    fn click(game: &mut Box<dyn Game>, x: f32, y: f32, button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn drawing_the_solution_wins() {
        let (w, h) = (7, 7);
        for seed in 0..5 {
            let s = format!("d{seed}");
            let sol = parsed(w, h, &s).sol;
            let mut game = load("masyu", &generate("masyu", "w=7,h=7", &s).unwrap()).unwrap();
            // A cross and its removal first.
            click(&mut game, 0.95, 0.5, Button::Right);
            click(&mut game, 0.95, 0.5, Button::Right);
            for (i, &m) in sol.iter().enumerate() {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                if m & 1 != 0 {
                    click(&mut game, x + 0.97, y + 0.5, Button::Left);
                }
                if m & 2 != 0 {
                    assert!(!game.solved());
                    click(&mut game, x + 0.5, y + 0.97, Button::Left);
                }
            }
            assert!(game.solved(), "seed {seed}: {}", game.status());
            assert!(game.status().contains("solved"));
            assert!(game.undo());
            assert!(!game.solved());
        }
    }

    #[test]
    fn dragging_draws_lines_and_two_loops_do_not_win() {
        // Two separate squares, no circles: every degree is fine but the loops are two.
        let mut game = parse(&{
            let mut out = Writer::new();
            out.var(6);
            out.var(4);
            out.bytes(&[0; 3]);
            out.bytes(&[0; 3]);
            out.bytes(&[0; 6]);
            out.0
        })
        .unwrap();
        let drag = |game: &mut MasyuGame, pts: &[(f32, f32)]| {
            let mut moves = Vec::new();
            let (x, y) = pts[0];
            assert!(matches!(game.input(&Input::Down { x, y, button: Button::Left }), Act::None));
            for &(x, y) in &pts[1..] {
                if let Act::Move(m) = game.input(&Input::Drag { x, y, button: Button::Left }) {
                    moves.push(m);
                }
            }
            game.input(&Input::Up { x, y, button: Button::Left });
            for m in moves {
                game.apply(m);
            }
        };
        drag(&mut game, &[(0.5, 0.5), (1.5, 0.5), (1.5, 1.5), (0.5, 1.5), (0.5, 0.5)]);
        assert_eq!(game.lines, 4);
        assert!(game.solved(), "one square with no circles is one loop");
        drag(&mut game, &[(3.5, 1.5), (4.5, 1.5), (4.5, 2.5), (3.5, 2.5), (3.5, 1.5)]);
        assert_eq!(game.lines, 8);
        assert_eq!(game.bad_deg, 0);
        assert!(!game.solved(), "two loops win");
        assert!(game.status().contains("more than one loop"));
    }

    #[test]
    fn largest_preset_generates() {
        let start = std::time::Instant::now();
        let game = parsed(500, 350, "big");
        let (len, cells) = loop_cells(game.g, &game.sol);
        assert_eq!(len, cells);
        println!("500x350: {:?}, {} circles, loop of {len}", start.elapsed(), game.ncirc);
    }
}
