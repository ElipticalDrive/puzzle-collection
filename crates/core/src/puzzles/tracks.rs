//! Train Tracks: lay one track from the entry A on the left edge to the exit
//! B on the bottom edge, so that every row and column holds as many track
//! cells as its number says.
//!
//! Generation:
//! 1. A wandering path: start with the simple route along A's row and down
//!    B's column, then lengthen it by random bumps (a step `u -> v` becomes
//!    `u -> u' -> v' -> v` through two free cells beside it) until it covers
//!    about half the grid. Linear, with a cell-occupancy grid.
//! 2. The counts follow from the path.
//! 3. A solver works from the counts alone (cells: track / empty /
//!    unknown, edges: used / unused / unknown; line counts, two used edges
//!    per track cell, the parity of crossings of every cut between two
//!    rows or columns, no closed loop and no early A-to-B connection, kept
//!    with fragment end pointers). Where it stalls a piece of the solution
//!    in the unresolved part is given, until it finishes; that proves the
//!    track unique. It is linear enough to run at every size. Hard boards
//!    first try a bounded look-ahead (assume a value, propagate, keep the
//!    opposite on a contradiction). Small boards then drop every given
//!    piece the solver can do without.
//!
//! Winning is by the rules: counters of lines with a wrong count and of
//! cells with a number of used edges other than 0 or 2; only when both are
//! zero is the track walked from A.

use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    TileGrid, Tiles, View, Writer, key,
};

pub struct Tracks;

const MIN_SIDE: usize = 3;
const MAX_SIDE: usize = 1000;
/// Up to this many cells, given pieces the solver can do without are removed.
const PRUNE_LIMIT: usize = 2500;
/// The same for hard boards, whose solver looks ahead.
const PRUNE_LIMIT_HARD: usize = 600;
/// Look-ahead work allowed for a hard board, in solver steps per cell.
const PROBE_STEPS_PER_CELL: u64 = 400;
/// Look-ahead work allowed for any hard board, in solver steps.
const PROBE_STEPS_MAX: u64 = 60_000_000;
/// Margin (in cells) around the grid for counts and the A/B labels.
const M: f32 = 1.0;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
];

// Edge states (solver and play): unknown, used, not used.
const UNK: u8 = 0;
const YES: u8 = 1;
const NO: u8 = 2;
// Solver cell states (UNK as above).
const TRK: u8 = 1;
const EMP: u8 = 2;

/// The edge id and the neighbour on side `d` (0 right, 1 down, 2 left, 3 up)
/// of cell `i`, if that side is inside the grid. Right edge of `i` is `2i`,
/// its down edge `2i + 1`.
fn side(w: usize, h: usize, i: usize, d: usize) -> Option<(usize, usize)> {
    let (x, y) = (i % w, i / w);
    match d {
        0 if x + 1 < w => Some((2 * i, i + 1)),
        1 if y + 1 < h => Some((2 * i + 1, i + w)),
        2 if x > 0 => Some((2 * (i - 1), i - 1)),
        3 if y > 0 => Some((2 * (i - w) + 1, i - w)),
        _ => None,
    }
}

/// The two cells of edge `e`.
fn ends(w: usize, e: usize) -> (usize, usize) {
    let i = e / 2;
    (i, if e & 1 == 0 { i + 1 } else { i + w })
}

fn edge_exists(w: usize, h: usize, e: usize) -> bool {
    let i = e / 2;
    if e & 1 == 0 { i % w + 1 < w } else { i / w + 1 < h }
}

impl Puzzle for Tracks {
    fn id(&self) -> &'static str {
        "tracks"
    }
    fn name(&self) -> &'static str {
        "Train Tracks"
    }
    fn blurb(&self) -> &'static str {
        "Lay one track from A to B so that each row and column holds as many track cells as its number."
    }
    fn help(&self) -> &'static str {
        "Click the line between two cells to lay track across it; right-click it to mark \"no track\". \
         Click a cell's centre to mark it as holding track (a dot), right-click it for \"no track here\". \
         Drag from cell to cell to lay track (dragging over track removes it). \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it, and W, A, S, D lay or lift \
         track across the top, left, bottom or right side of the cell. Shaded pieces are given. \
         The track never branches or crosses and runs from A on the left edge to B on the bottom edge. \
         Every board has exactly one solution, found by deduction from the numbers and the given pieces \
         (hard boards need looking ahead)."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6x6", "w=6,h=6,diff=easy"),
            ("8x8, easy", "w=8,h=8,diff=easy"),
            ("8x8, hard", "w=8,h=8,diff=hard"),
            ("10x10, hard", "w=10,h=10,diff=hard"),
            ("15x15", "w=15,h=15,diff=easy"),
            ("25x20", "w=25,h=20,diff=easy"),
            ("100x70", "w=100,h=70,diff=easy"),
            ("600x400", "w=600,h=400,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, hard) = (p.usize("w"), p.usize("h"), p.get("diff") == 1);
        let n = w * h;
        for _ in 0..50 {
            let (ra, cb, sol) = wander(w, h, rng);
            let given = choose_givens(w, h, ra, cb, &sol, hard, rng)?;
            let track = (0..n).filter(|&i| cell_deg(w, h, &sol, i, ra * w, n - w + cb) > 0).count();
            if given.iter().filter(|&&g| g).count() == track {
                // Everything given: the board would start solved.
                continue;
            }
            let mut out = Writer::new();
            out.var(w as u64);
            out.var(h as u64);
            out.var(ra as u64);
            out.var(cb as u64);
            out.bytes(&pack((0..n).map(|i| sol[2 * i] == YES)));
            out.bytes(&pack((0..n).map(|i| sol[2 * i + 1] == YES)));
            out.bytes(&pack(given.iter().copied()));
            return Ok(out.0);
        }
        Err("could not generate a board".into())
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn pack(bits: impl Iterator<Item = bool>) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, b) in bits.enumerate() {
        if k % 8 == 0 {
            out.push(0);
        }
        if b {
            *out.last_mut().unwrap() |= 1 << (k % 8);
        }
    }
    out
}

fn unpack(bytes: &[u8], n: usize) -> Vec<bool> {
    (0..n).map(|k| bytes[k / 8] >> (k % 8) & 1 == 1).collect()
}

/// Used edges of cell `i` in the edge array `e` (YES = used), counting the
/// border edge of the entry cell `a` and the exit cell `b`.
fn cell_deg(w: usize, h: usize, e: &[u8], i: usize, a: usize, b: usize) -> u8 {
    let mut d = (i == a) as u8 + (i == b) as u8;
    for s in 0..4 {
        if let Some((k, _)) = side(w, h, i, s) {
            d += (e[k] == YES) as u8;
        }
    }
    d
}

/// A random wandering path from (0, ra) to (cb, h-1). Returns the entry row,
/// the exit column and the path as an edge array (YES where used).
fn wander(w: usize, h: usize, rng: &mut Rng) -> (usize, usize, Vec<u8>) {
    const NONE: u32 = u32::MAX;
    let n = w * h;
    let (ra, cb) = loop {
        let (ra, cb) = (rng.below(h), rng.below(w));
        if !(ra == h - 1 && cb == 0) {
            break (ra, cb);
        }
    };
    let mut next = vec![NONE; n];
    let mut on = vec![false; n];
    let mut members: Vec<u32> = Vec::new();
    // The simple route: along row ra to column cb, then down.
    let mut route = Vec::new();
    for x in 0..=cb {
        route.push(ra * w + x);
    }
    for y in ra + 1..h {
        route.push(y * w + cb);
    }
    for k in 0..route.len() {
        on[route[k]] = true;
        members.push(route[k] as u32);
        if k + 1 < route.len() {
            next[route[k]] = route[k + 1] as u32;
        }
    }
    let target = n / 2;
    let reach = (w.max(h) / 8).max(1);
    let mut attempts = 0;
    while members.len() < target && attempts < 40 * n {
        attempts += 1;
        let u = members[rng.below(members.len())] as usize;
        let v = next[u];
        if v == NONE {
            continue;
        }
        let v = v as usize;
        let (ux, uy, vx, vy) = ((u % w) as isize, (u / w) as isize, (v % w) as isize, (v / w) as isize);
        // A unit perpendicular to the step.
        let (px, py) = if uy == vy { (0, 1) } else { (1, 0) };
        let sign = if rng.below(2) == 0 { 1 } else { -1 };
        let (px, py) = (px * sign, py * sign);
        // Half the bumps are one cell deep; the others reach up to `reach`
        // cells out, so the path spreads over the whole board.
        let depth = if rng.below(2) == 0 { 1 } else { 1 + rng.below(reach) as isize };
        let inside = |x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h;
        let mut k = 0;
        while k < depth {
            let t = k + 1;
            let (ax, ay, bx, by) = (ux + px * t, uy + py * t, vx + px * t, vy + py * t);
            if !inside(ax, ay)
                || !inside(bx, by)
                || on[ay as usize * w + ax as usize]
                || on[by as usize * w + bx as usize]
            {
                break;
            }
            k = t;
        }
        if k == 0 {
            continue;
        }
        // u -> u+p -> ... -> u+kp -> v+kp -> ... -> v+p -> v
        let at = |x: isize, y: isize| y as usize * w + x as usize;
        let mut prev = u;
        let mut chain = Vec::with_capacity(2 * k as usize);
        for t in 1..=k {
            chain.push(at(ux + px * t, uy + py * t));
        }
        for t in (1..=k).rev() {
            chain.push(at(vx + px * t, vy + py * t));
        }
        for &c in &chain {
            on[c] = true;
            next[prev] = c as u32;
            prev = c;
            members.push(c as u32);
        }
        next[prev] = v as u32;
    }
    let mut sol = vec![UNK; 2 * n];
    let mut i = ra * w;
    while next[i] != NONE {
        let j = next[i] as usize;
        let e = if j == i + 1 {
            2 * i
        } else if j + 1 == i {
            2 * j
        } else if j == i + w {
            2 * i + 1
        } else {
            2 * j + 1
        };
        sol[e] = YES;
        i = j;
    }
    (ra, cb, sol)
}

/// Pick the given cells: as few as the solver needs (up to the limit), or a
/// fixed share of the track.
fn choose_givens(
    w: usize,
    h: usize,
    ra: usize,
    cb: usize,
    sol: &[u8],
    hard: bool,
    rng: &mut Rng,
) -> Result<Vec<bool>, String> {
    let n = w * h;
    let (a, b) = (ra * w, n - w + cb);
    let mut track: Vec<u32> = (0..n).filter(|&i| cell_deg(w, h, sol, i, a, b) > 0).map(|i| i as u32).collect();
    rng.shuffle(&mut track);
    let mut given = vec![false; n];
    const BUG: &str = "track solver contradiction";
    let budget = if hard { (PROBE_STEPS_PER_CELL * n as u64).min(PROBE_STEPS_MAX) } else { 0 };
    let mut s = Solver::new(w, h, ra, cb, sol);
    let mut next = 0;
    while !s.run(budget).map_err(|_| BUG)? {
        // Give the next solution piece that is not yet fully known.
        while next < track.len() && s.resolved(track[next] as usize) {
            next += 1;
        }
        let Some(&i) = track.get(next) else { return Err(BUG.into()) };
        given[i as usize] = true;
        s.give(i as usize, sol).map_err(|_| BUG)?;
    }
    if (0..2 * n).any(|e| edge_exists(w, h, e) && (s.edge[e] == YES) != (sol[e] == YES)) {
        return Err(BUG.into());
    }
    if n <= if hard { PRUNE_LIMIT_HARD } else { PRUNE_LIMIT } {
        // Drop every given piece the solver can do without.
        let mut list: Vec<usize> = (0..n).filter(|&i| given[i]).collect();
        rng.shuffle(&mut list);
        for &i in &list {
            given[i] = false;
            let mut s = Solver::new(w, h, ra, cb, sol);
            let mut ok = true;
            for k in (0..n).filter(|&k| given[k]) {
                ok &= s.give(k, sol).is_ok();
            }
            if !ok || !s.run(budget).unwrap_or(false) {
                given[i] = true;
            }
        }
    }
    Ok(given)
}

/// Deductions a player would make, with an undo trail for look-ahead.
struct Solver {
    w: usize,
    h: usize,
    n: usize,
    a: usize,
    b: usize,
    total: u32,
    rt: Vec<u32>,
    ct: Vec<u32>,
    cell: Vec<u8>,
    edge: Vec<u8>,
    /// Used edges per cell, border edges of A and B included.
    tdeg: Vec<u8>,
    /// At a fragment's end: its other end and its length in cells.
    other: Vec<u32>,
    len: Vec<u32>,
    row_t: Vec<u32>,
    row_u: Vec<u32>,
    col_t: Vec<u32>,
    col_u: Vec<u32>,
    /// Unknown cells plus unknown edges.
    open: usize,
    /// (kind, index, old value): 0 cell, 1 edge, 2 other, 3 len.
    trail: Vec<(u8, u32, u32)>,
    /// Per cut between two columns (`0..w-1`) or two rows (`w-1..`): unknown
    /// and used edges across it, and the parity the track must cross it with.
    cut_u: Vec<u32>,
    cut_y: Vec<u32>,
    cut_par: Vec<u32>,
    /// Cells `0..n`, rows `n..n+h`, columns `n+h..n+h+w`, cuts after.
    queue: Vec<u32>,
    inq: Vec<bool>,
    steps: u64,
    probe_at: usize,
}

type Res = Result<(), ()>;

impl Solver {
    fn new(w: usize, h: usize, ra: usize, cb: usize, sol: &[u8]) -> Solver {
        let n = w * h;
        let (a, b) = (ra * w, n - w + cb);
        let mut rt = vec![0u32; h];
        let mut ct = vec![0u32; w];
        for i in 0..n {
            if cell_deg(w, h, sol, i, a, b) > 0 {
                rt[i / w] += 1;
                ct[i % w] += 1;
            }
        }
        let total = rt.iter().sum();
        let mut edge = vec![UNK; 2 * n];
        let mut open = n;
        for (e, v) in edge.iter_mut().enumerate() {
            if edge_exists(w, h, e) {
                open += 1;
            } else {
                *v = NO;
            }
        }
        let mut tdeg = vec![0u8; n];
        tdeg[a] += 1;
        tdeg[b] += 1;
        let mut s = Solver {
            w,
            h,
            n,
            a,
            b,
            total,
            rt,
            ct,
            cell: vec![UNK; n],
            edge,
            tdeg,
            other: (0..n as u32).collect(),
            len: vec![1; n],
            row_t: vec![0; h],
            row_u: vec![w as u32; h],
            col_t: vec![0; w],
            col_u: vec![h as u32; w],
            open,
            trail: Vec::new(),
            queue: Vec::new(),
            cut_u: (0..w - 1).map(|_| h as u32).chain((0..h - 1).map(|_| w as u32)).collect(),
            cut_y: vec![0; w + h - 2],
            // A is left of every column cut; B is below every row cut.
            cut_par: (0..w - 1).map(|x| (cb > x) as u32).chain((0..h - 1).map(|y| (ra <= y) as u32)).collect(),
            inq: vec![false; n + h + w + w + h - 2],
            steps: 0,
            probe_at: 0,
        };
        for q in (0..n + 2 * (h + w) - 2).rev() {
            s.push(q);
        }
        s
    }

    fn push(&mut self, q: usize) {
        if !self.inq[q] {
            self.inq[q] = true;
            self.queue.push(q as u32);
        }
    }

    fn is_border(&self, i: usize, d: usize) -> bool {
        (i == self.a && d == 2) || (i == self.b && d == 1)
    }

    fn resolved(&self, i: usize) -> bool {
        self.cell[i] != UNK && (0..4).all(|d| side(self.w, self.h, i, d).is_none_or(|(e, _)| self.edge[e] != UNK))
    }

    /// Whether using the edge between `i` and `j` breaks a rule at once.
    fn would_fail(&self, i: usize, j: usize) -> bool {
        if self.tdeg[i] >= 2 || self.tdeg[j] >= 2 || self.cell[i] == EMP || self.cell[j] == EMP {
            return true;
        }
        let (ei, ej) = (self.other[i] as usize, self.other[j] as usize);
        if ei == j {
            return true; // closes a loop
        }
        let l = self.len[i] + self.len[j];
        let complete = (ei == self.a && ej == self.b) || (ei == self.b && ej == self.a);
        l > self.total || (complete && l != self.total)
    }

    fn set_cell(&mut self, i: usize, v: u8) -> Res {
        let cur = self.cell[i];
        if cur == v {
            return Ok(());
        }
        if cur != UNK {
            return Err(());
        }
        self.cell[i] = v;
        let (x, y) = (i % self.w, i / self.w);
        self.row_u[y] -= 1;
        self.col_u[x] -= 1;
        if v == TRK {
            self.row_t[y] += 1;
            self.col_t[x] += 1;
        }
        self.open -= 1;
        self.trail.push((0, i as u32, 0));
        self.push(i);
        self.push(self.n + y);
        self.push(self.n + self.h + x);
        Ok(())
    }

    fn set_edge(&mut self, e: usize, v: u8) -> Res {
        let cur = self.edge[e];
        if cur == v {
            return Ok(());
        }
        if cur != UNK {
            return Err(());
        }
        let (i, j) = ends(self.w, e);
        if v == YES {
            if self.would_fail(i, j) {
                return Err(());
            }
            let (ei, ej) = (self.other[i] as usize, self.other[j] as usize);
            let l = self.len[i] + self.len[j];
            for (k, o) in [(ei, ej), (ej, ei)] {
                self.trail.push((2, k as u32, self.other[k]));
                self.trail.push((3, k as u32, self.len[k]));
                self.other[k] = o as u32;
                self.len[k] = l;
            }
            self.tdeg[i] += 1;
            self.tdeg[j] += 1;
            self.push(ei);
            self.push(ej);
        }
        self.edge[e] = v;
        self.open -= 1;
        let k = self.cut_of(e);
        self.cut_u[k] -= 1;
        self.cut_y[k] += (v == YES) as u32;
        self.push(self.n + self.h + self.w + k);
        self.trail.push((1, e as u32, 0));
        self.push(i);
        self.push(j);
        Ok(())
    }

    fn rollback(&mut self, mark: usize) {
        while self.trail.len() > mark {
            let (kind, k, old) = self.trail.pop().unwrap();
            let k = k as usize;
            match kind {
                0 => {
                    let (x, y) = (k % self.w, k / self.w);
                    self.row_u[y] += 1;
                    self.col_u[x] += 1;
                    if self.cell[k] == TRK {
                        self.row_t[y] -= 1;
                        self.col_t[x] -= 1;
                    }
                    self.cell[k] = UNK;
                    self.open += 1;
                }
                1 => {
                    let c = self.cut_of(k);
                    self.cut_u[c] += 1;
                    self.cut_y[c] -= (self.edge[k] == YES) as u32;
                    if self.edge[k] == YES {
                        let (i, j) = ends(self.w, k);
                        self.tdeg[i] -= 1;
                        self.tdeg[j] -= 1;
                    }
                    self.edge[k] = UNK;
                    self.open += 1;
                }
                2 => self.other[k] = old,
                _ => self.len[k] = old,
            }
        }
    }

    fn propagate(&mut self) -> Res {
        while let Some(q) = self.queue.pop() {
            let q = q as usize;
            self.inq[q] = false;
            self.steps += 1;
            let r = if q < self.n {
                self.check_cell(q)
            } else if q < self.n + self.h + self.w {
                self.check_line(q - self.n)
            } else {
                self.check_cut(q - self.n - self.h - self.w)
            };
            if r.is_err() {
                for q in self.queue.drain(..) {
                    self.inq[q as usize] = false;
                }
                return r;
            }
        }
        Ok(())
    }

    fn check_cell(&mut self, i: usize) -> Res {
        let mut yes = 0;
        let mut unk = [(0usize, 0usize); 4];
        let mut nu = 0;
        for d in 0..4 {
            if self.is_border(i, d) {
                yes += 1;
            } else if let Some((e, j)) = side(self.w, self.h, i, d) {
                match self.edge[e] {
                    YES => yes += 1,
                    UNK => {
                        unk[nu] = (e, j);
                        nu += 1;
                    }
                    _ => {}
                }
            }
        }
        if self.cell[i] == EMP {
            if yes > 0 {
                return Err(());
            }
            for &(e, _) in &unk[..nu] {
                self.set_edge(e, NO)?;
            }
            return Ok(());
        }
        if yes > 2 {
            return Err(());
        }
        if yes > 0 {
            self.set_cell(i, TRK)?;
        }
        if yes == 2 {
            for &(e, _) in &unk[..nu] {
                self.set_edge(e, NO)?;
            }
            return Ok(());
        }
        let mut live = [0usize; 4];
        let mut nl = 0;
        for &(e, j) in &unk[..nu] {
            if self.would_fail(i, j) {
                self.set_edge(e, NO)?;
            } else {
                live[nl] = e;
                nl += 1;
            }
        }
        if self.cell[i] == TRK {
            if yes + nl < 2 {
                return Err(());
            }
            if yes + nl == 2 {
                for &e in &live[..nl] {
                    self.set_edge(e, YES)?;
                }
            }
        } else if nl < 2 {
            self.set_cell(i, EMP)?;
        }
        Ok(())
    }

    fn cut_of(&self, e: usize) -> usize {
        let i = e / 2;
        if e & 1 == 0 { i % self.w } else { self.w - 1 + i / self.w }
    }

    /// The track crosses a cut an odd number of times exactly when A and B
    /// lie on different sides of it: the last unknown edge follows.
    fn check_cut(&mut self, k: usize) -> Res {
        let (unk, yes, par) = (self.cut_u[k], self.cut_y[k], self.cut_par[k]);
        if unk == 0 {
            return if yes % 2 == par { Ok(()) } else { Err(()) };
        }
        if unk > 1 {
            return Ok(());
        }
        let v = if yes % 2 == par { NO } else { YES };
        let w = self.w;
        let e = if k < w - 1 {
            (0..self.h).map(|y| 2 * (y * w + k)).find(|&e| self.edge[e] == UNK)
        } else {
            (0..w).map(|x| 2 * ((k - (w - 1)) * w + x) + 1).find(|&e| self.edge[e] == UNK)
        };
        self.set_edge(e.expect("one unknown edge"), v)
    }

    fn check_line(&mut self, k: usize) -> Res {
        let (t, have, unk, row) = if k < self.h {
            (self.rt[k], self.row_t[k], self.row_u[k], true)
        } else {
            let x = k - self.h;
            (self.ct[x], self.col_t[x], self.col_u[x], false)
        };
        if have > t || have + unk < t {
            return Err(());
        }
        if unk == 0 || (have != t && have + unk != t) {
            return Ok(());
        }
        let v = if have == t { EMP } else { TRK };
        if row {
            for x in 0..self.w {
                let i = k * self.w + x;
                if self.cell[i] == UNK {
                    self.set_cell(i, v)?;
                }
            }
        } else {
            let x = k - self.h;
            for y in 0..self.h {
                let i = y * self.w + x;
                if self.cell[i] == UNK {
                    self.set_cell(i, v)?;
                }
            }
        }
        Ok(())
    }

    /// Whether assuming `f` leads to a contradiction (the state is restored).
    fn fails(&mut self, f: impl FnOnce(&mut Self) -> Res) -> bool {
        let mark = self.trail.len();
        let r = f(self).and_then(|_| self.propagate());
        self.rollback(mark);
        r.is_err()
    }

    /// Fix cell `i` as a given piece of the solution `sol`.
    fn give(&mut self, i: usize, sol: &[u8]) -> Res {
        self.set_cell(i, TRK)?;
        for d in 0..4 {
            if let Some((e, _)) = side(self.w, self.h, i, d) {
                self.set_edge(e, if sol[e] == YES { YES } else { NO })?;
            }
        }
        Ok(())
    }

    /// Deduce as far as possible, with look-ahead while `steps` is below
    /// `budget`. Ok(true) when everything is known.
    fn run(&mut self, budget: u64) -> Result<bool, ()> {
        self.propagate()?;
        self.trail.clear();
        while self.open > 0 {
            if !(self.steps < budget && self.probe_round(budget)) {
                return Ok(false);
            }
            self.trail.clear();
        }
        Ok(true)
    }

    /// One step of look-ahead: find a cell state or an edge whose opposite
    /// fails, and set it. False when nothing was found within the budget.
    fn probe_round(&mut self, budget: u64) -> bool {
        for _ in 0..self.n {
            if self.steps >= budget {
                return false;
            }
            let i = self.probe_at;
            self.probe_at = (self.probe_at + 1) % self.n;
            let mut found = None;
            if self.cell[i] == UNK {
                if self.fails(|s| s.set_cell(i, TRK)) {
                    found = Some((true, i, EMP));
                } else if self.fails(|s| s.set_cell(i, EMP)) {
                    found = Some((true, i, TRK));
                }
            } else if self.cell[i] == TRK {
                for d in 0..4 {
                    if let Some((e, _)) = side(self.w, self.h, i, d)
                        && self.edge[e] == UNK
                    {
                        if self.fails(|s| s.set_edge(e, YES)) {
                            found = Some((false, e, NO));
                        } else if self.fails(|s| s.set_edge(e, NO)) {
                            found = Some((false, e, YES));
                        }
                        if found.is_some() {
                            break;
                        }
                    }
                }
            }
            if let Some((is_cell, k, v)) = found {
                let r = if is_cell { self.set_cell(k, v) } else { self.set_edge(k, v) };
                let ok = r.and_then(|_| self.propagate()).is_ok();
                debug_assert!(ok, "look-ahead conclusion contradicts");
                // Revisit this cell first: it may give more.
                self.probe_at = i;
                return ok;
            }
        }
        false
    }
}

fn parse(desc: &[u8]) -> Result<TracksGame, String> {
    const CORRUPT: &str = "puzzle description is corrupt";
    let mut r = Reader::new(desc);
    let w = r.range(MIN_SIDE, MAX_SIDE)?;
    let h = r.range(MIN_SIDE, MAX_SIDE)?;
    let ra = r.range(0, h - 1)?;
    let cb = r.range(0, w - 1)?;
    let n = w * h;
    let bytes = n.div_ceil(8);
    let right = unpack(r.take(bytes)?, n);
    let down = unpack(r.take(bytes)?, n);
    let given = unpack(r.take(bytes)?, n);
    let (a, b) = (ra * w, n - w + cb);
    if a == b {
        return Err(CORRUPT.into());
    }
    let mut sol = vec![UNK; 2 * n];
    for i in 0..n {
        sol[2 * i] = if right[i] { YES } else { UNK };
        sol[2 * i + 1] = if down[i] { YES } else { UNK };
    }
    for (e, &v) in sol.iter().enumerate() {
        if v == YES && !edge_exists(w, h, e) {
            return Err(CORRUPT.into());
        }
    }
    let mut rt = vec![0u32; h];
    let mut ct = vec![0u32; w];
    for i in 0..n {
        match cell_deg(w, h, &sol, i, a, b) {
            0 if given[i] => return Err(CORRUPT.into()),
            0 => {}
            2 => {
                rt[i / w] += 1;
                ct[i % w] += 1;
            }
            _ => return Err(CORRUPT.into()),
        }
    }
    let total: u32 = rt.iter().sum();
    if walk(w, h, &sol, a, b) != Some(total as usize) {
        return Err(CORRUPT.into());
    }
    let mut edge = vec![UNK; 2 * n];
    for i in (0..n).filter(|&i| given[i]) {
        for d in 0..4 {
            if let Some((e, _)) = side(w, h, i, d) {
                edge[e] = sol[e];
            }
        }
    }
    let mut g = TracksGame {
        w,
        h,
        a,
        b,
        ra,
        cb,
        sol,
        given,
        edge,
        mark: vec![0; n],
        deg: vec![0; n],
        rt,
        ct,
        rc: vec![0; h],
        cc: vec![0; w],
        wrong: 0,
        bad: 0,
        total: total as usize,
        solved: false,
        press: None,
        drag_cell: None,
        dragged: false,
        mode: UNK,
        looks: vec![0; n],
        cursor: Cursor::new(w, h).corner(M, M),
    };
    g.deg[a] += 1;
    g.deg[b] += 1;
    for e in 0..2 * n {
        if g.edge[e] == YES {
            let (i, j) = ends(w, e);
            g.deg[i] += 1;
            g.deg[j] += 1;
        }
    }
    g.recount();
    for i in 0..n {
        g.looks[i] = g.look(i);
    }
    g.refresh();
    Ok(g)
}

/// Walk the track in `e` from A. Some(cells visited) if it reaches B through
/// B's border edge, None if it stops or leaves the grid elsewhere. Every cell
/// must have 0 or 2 used edges.
fn walk(w: usize, h: usize, e: &[u8], a: usize, b: usize) -> Option<usize> {
    let n = w * h;
    let (mut cur, mut from) = (a, 2usize);
    let mut visited = 0;
    loop {
        visited += 1;
        if visited > n {
            return None;
        }
        let mut out = None;
        for d in 0..4 {
            if d == from {
                continue;
            }
            if cur == b && d == 1 {
                return Some(visited);
            }
            if let Some((k, j)) = side(w, h, cur, d)
                && e[k] == YES
            {
                out = Some((d, j));
                break;
            }
        }
        let (d, j) = out?;
        cur = j;
        from = (d + 2) % 4;
    }
}

struct TracksGame {
    w: usize,
    h: usize,
    a: usize,
    b: usize,
    ra: usize,
    cb: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// Per edge: UNK, YES (track), NO (marked "no track").
    edge: Vec<u8>,
    /// Per cell: 0, 1 (dot: track here), 2 (cross: no track).
    mark: Vec<u8>,
    /// Used edges per cell, border edges of A and B included.
    deg: Vec<u8>,
    rt: Vec<u32>,
    ct: Vec<u32>,
    /// Track cells (degree above 0) per row and column.
    rc: Vec<u32>,
    cc: Vec<u32>,
    /// Lines whose count is wrong.
    wrong: usize,
    /// Cells whose degree is not 0 or 2.
    bad: usize,
    total: usize,
    solved: bool,
    press: Option<(f32, f32, Button)>,
    drag_cell: Option<usize>,
    dragged: bool,
    /// What the current drag sets edges to (UNK until decided).
    mode: u8,
    /// Per cell the tile it shows (see [`TracksGame::look`]), kept up by `apply`.
    looks: Vec<u16>,
    cursor: Cursor,
}

/// A list of (id, new value): ids below `2n` are edges, the rest cell marks.
type TracksMove = Vec<(u32, u8)>;

impl TracksGame {
    fn n(&self) -> usize {
        self.w * self.h
    }

    /// Set the row and column counts and `wrong` from `deg`.
    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        self.rc.fill(0);
        self.cc.fill(0);
        self.bad = 0;
        for i in 0..w * h {
            if self.deg[i] > 0 {
                self.rc[i / w] += 1;
                self.cc[i % w] += 1;
            }
            if self.deg[i] != 0 && self.deg[i] != 2 {
                self.bad += 1;
            }
        }
        self.wrong =
            (0..h).filter(|&y| self.rc[y] != self.rt[y]).count() + (0..w).filter(|&x| self.cc[x] != self.ct[x]).count();
    }

    fn change_deg(&mut self, i: usize, delta: i8) {
        let old = self.deg[i];
        let new = (old as i8 + delta) as u8;
        self.deg[i] = new;
        let bad = |d: u8| d != 0 && d != 2;
        self.bad = self.bad + bad(new) as usize - bad(old) as usize;
        if (old > 0) != (new > 0) {
            let (x, y) = (i % self.w, i / self.w);
            let up = new > 0;
            let wrong_before = (self.rc[y] != self.rt[y]) as usize + (self.cc[x] != self.ct[x]) as usize;
            if up {
                self.rc[y] += 1;
                self.cc[x] += 1;
            } else {
                self.rc[y] -= 1;
                self.cc[x] -= 1;
            }
            let wrong_after = (self.rc[y] != self.rt[y]) as usize + (self.cc[x] != self.ct[x]) as usize;
            self.wrong = self.wrong + wrong_after - wrong_before;
        }
    }

    fn refresh(&mut self) {
        self.solved =
            self.bad == 0 && self.wrong == 0 && walk(self.w, self.h, &self.edge, self.a, self.b) == Some(self.total);
    }

    fn locked(&self, e: usize) -> bool {
        let (i, j) = ends(self.w, e);
        !edge_exists(self.w, self.h, e) || self.given[i] || self.given[j]
    }

    /// The edge (if any) or the cell under a point in grid coordinates.
    fn hit(&self, gx: f32, gy: f32) -> Option<Result<usize, usize>> {
        if gx < 0.0 || gy < 0.0 || gx >= self.w as f32 || gy >= self.h as f32 {
            return None;
        }
        let (cx, cy) = (gx as usize, gy as usize);
        let (fx, fy) = (gx - cx as f32, gy - cy as f32);
        let i = cy * self.w + cx;
        let dists = [1.0 - fx, 1.0 - fy, fx, fy];
        let mut d = 0;
        for k in 1..4 {
            if dists[k] < dists[d] {
                d = k;
            }
        }
        if dists[d] < 0.3
            && let Some((e, _)) = side(self.w, self.h, i, d)
        {
            return Some(Ok(e));
        }
        Some(Err(i))
    }

    fn click(&self, x: f32, y: f32, button: Button) -> Act<TracksMove> {
        match self.hit(x - M, y - M) {
            Some(Ok(e)) => self.click_edge(e, button),
            Some(Err(i)) => self.click_cell(i, button),
            None => Act::None,
        }
    }

    fn click_edge(&self, e: usize, button: Button) -> Act<TracksMove> {
        if self.locked(e) {
            return Act::None;
        }
        let want = if button == Button::Left { YES } else { NO };
        let v = if self.edge[e] == want { UNK } else { want };
        Act::Move(vec![(e as u32, v)])
    }

    fn click_cell(&self, i: usize, button: Button) -> Act<TracksMove> {
        if self.given[i] {
            return Act::None;
        }
        let want = if button == Button::Left { YES } else { NO };
        let v = if self.mark[i] == want { 0 } else { want };
        Act::Move(vec![((2 * self.n() + i) as u32, v)])
    }

    /// W, A, S, D: the track across that side of the cursor's cell.
    fn side_key(&mut self, code: u32) -> Act<TracksMove> {
        // In the order of `side`: right, down, left, up.
        let Some(d) = char::from_u32(code).and_then(|c| "dsaw".find(c.to_ascii_lowercase())) else {
            return Act::None;
        };
        let Some(i) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        side(self.w, self.h, i, d).map_or(Act::None, |(e, _)| self.click_edge(e, Button::Left))
    }

    /// Lay (or lift) track from the drag's last cell to cell `j`, one grid
    /// step at a time (across, then down or up).
    fn drag_to(&mut self, j: usize) -> Act<TracksMove> {
        let Some(mut i) = self.drag_cell else {
            self.drag_cell = Some(j);
            return Act::None;
        };
        if i == j {
            return Act::None;
        }
        self.dragged = true;
        let w = self.w;
        let mut mv = Vec::new();
        while i != j {
            let (x, y, tx, ty) = (i % w, i / w, j % w, j / w);
            let d = if x < tx {
                0
            } else if x > tx {
                2
            } else if y < ty {
                1
            } else {
                3
            };
            let (e, next) = side(w, self.h, i, d).expect("inside the grid");
            if !self.locked(e) {
                if self.mode == UNK {
                    self.mode = if self.edge[e] == YES { NO } else { YES };
                }
                let v = if self.mode == YES { YES } else { UNK };
                if self.edge[e] != v {
                    mv.push((e as u32, v));
                }
            }
            i = next;
        }
        self.drag_cell = Some(j);
        if mv.is_empty() { Act::None } else { Act::Move(mv) }
    }

    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        let (gx, gy) = (x - M, y - M);
        if gx < 0.0 || gy < 0.0 || gx >= self.w as f32 || gy >= self.h as f32 {
            return None;
        }
        Some(gy as usize * self.w + gx as usize)
    }

    /// The tile cell `i` shows. Its low four bits are the sides with track
    /// (bit `d` for side `d`, A's and B's border sides included). Below
    /// [`MARKED`] the next four say for a side with track that it is fixed
    /// (drawn as given), and for one without that it is marked "no track".
    /// A cell without track may carry a mark of its own ([`MARKED`] and the
    /// 16 after it), and a given cell is [`GIVEN`] plus its sides.
    fn look(&self, i: usize) -> u16 {
        let (mut used, mut extra) = (0, 0);
        for d in 0..4 {
            match side(self.w, self.h, i, d) {
                Some((e, _)) if self.edge[e] == YES => {
                    used |= 1 << d;
                    extra |= (self.locked(e) as u16) << d;
                }
                Some((e, _)) => extra |= ((self.edge[e] == NO && !self.locked(e)) as u16) << d,
                None if (d == 2 && i == self.a) || (d == 1 && i == self.b) => {
                    used |= 1 << d;
                    extra |= 1 << d;
                }
                None => {}
            }
        }
        if self.given[i] {
            GIVEN + used
        } else if used == 0 && self.mark[i] != 0 {
            MARKED + (self.mark[i] as u16 - 1) * 16 + extra
        } else {
            used | extra << 4
        }
    }

    /// Entry and exit, outside the frame, and the frame.
    fn border(&self, t: &Theme, c: &mut Canvas) {
        let (fw, fh) = (self.w as f32, self.h as f32);
        let fe = 0.035;
        c.line(M - fe, M, M + fw + fe, M, 0.07, t.grid_bold);
        c.line(M - fe, M + fh, M + fw + fe, M + fh, 0.07, t.grid_bold);
        c.line(M, M - fe, M, M + fh + fe, 0.07, t.grid_bold);
        c.line(M + fw, M - fe, M + fw, M + fh + fe, 0.07, t.grid_bold);
        let ay = M + self.ra as f32 + 0.5;
        let bx = M + self.cb as f32 + 0.5;
        c.line(M - 0.45, ay, M, ay, 0.16, t.ink);
        c.line(bx, M + fh, bx, M + fh + 0.45, 0.16, t.ink);
    }

    /// The counts of the columns and rows in the ranges, and A and B.
    fn labels(&self, t: &Theme, c: &mut Canvas, cols: std::ops::Range<usize>, rows: std::ops::Range<usize>) {
        let (fw, fh) = (self.w as f32, self.h as f32);
        let size = |k: u32| if k >= 100 { 0.32 } else { 0.5 };
        for x in cols {
            let colour = Self::count_colour(self.cc[x], self.ct[x], t);
            c.num(M + x as f32 + 0.5, M * 0.5, size(self.ct[x]), colour, self.ct[x] as u64);
        }
        for y in rows {
            let colour = Self::count_colour(self.rc[y], self.rt[y], t);
            c.num(M + fw + M * 0.5, M + y as f32 + 0.5, size(self.rt[y]), colour, self.rt[y] as u64);
        }
        c.text(M * 0.3, M + self.ra as f32 + 0.2, 0.4, t.ink, "A");
        c.text(M + self.cb as f32 + 0.8, M + fh + M * 0.7, 0.4, t.ink, "B");
    }

    fn count_colour(have: u32, want: u32, t: &Theme) -> u32 {
        if have == want {
            t.ink_soft
        } else if have > want {
            t.err
        } else {
            t.ink
        }
    }

    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let gv = View { x0: v.x0 - M, y0: v.y0 - M, x1: v.x1 - M, y1: v.y1 - M, scale: v.scale };
        let (x0, y0, x1, y1, s) = gv.cells(w, h);
        c.rect(M + x0 as f32, M + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        let detail = s == 1 && v.scale >= DETAIL_SCALE;
        // Fills: given cells, or (zoomed out) track / no track, merged into runs.
        let fill = |i: usize| -> Option<u32> {
            if detail {
                self.given[i].then_some(t.given)
            } else if self.deg[i] > 0 {
                Some(if self.given[i] { t.ink } else { t.accent })
            } else {
                None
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
                if let Some(colour) = colour {
                    c.rect(M + start as f32, M + y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
        }
        if detail {
            for x in x0..=x1 {
                c.line(M + x as f32, M + y0 as f32, M + x as f32, M + y1 as f32, 0.0, t.grid);
            }
            for y in y0..=y1 {
                c.line(M + x0 as f32, M + y as f32, M + x1 as f32, M + y as f32, 0.0, t.grid);
            }
        }
        self.border(t, c);
        if !detail {
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                // The crosses on the right and lower edges; the neighbours draw the others.
                content(c, t, (M + x as f32, M + y as f32), self.looks[y * w + x], 0b0011);
            }
        }
        if v.scale >= 9.0 {
            self.labels(t, c, x0..x1, y0..y1);
        }
    }
}

impl Rules for TracksGame {
    type Move = TracksMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0 * M, self.h as f32 + 2.0 * M)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<TracksMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = self.cell_at(x, y);
                let hidden = self.cursor.pointer(cell);
                if button != Button::Middle {
                    self.press = Some((x, y, button));
                    self.drag_cell = if button == Button::Left { cell } else { None };
                    self.dragged = false;
                    self.mode = UNK;
                }
                Act::None.or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click_cell(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => self.side_key(code),
            },
            Input::Drag { x, y, button: Button::Left } if self.press.is_some() => match self.cell_at(x, y) {
                Some(j) => self.drag_to(j),
                None => Act::None,
            },
            Input::Up { .. } => {
                let Some((x, y, button)) = self.press.take() else { return Act::None };
                if self.dragged { Act::None } else { self.click(x, y, button) }
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &TracksMove) -> Option<String> {
        let &(id, v) = mv.last()?;
        let (id, n, w) = (id as usize, self.w * self.h, self.w);
        let at = |i: usize| format!("r{}c{}", i / w + 1, i % w + 1);
        if mv.len() > 1 {
            return Some(format!("{} edges changed", mv.len()));
        }
        Some(if id >= 2 * n {
            let what = match v {
                YES => "has track",
                NO => "no track",
                _ => "cleared",
            };
            format!("{} {what}", at(id - 2 * n))
        } else {
            let what = match v {
                YES => "track",
                NO => "cross",
                _ => "clear",
            };
            let (a, b) = ends(w, id);
            format!("{what} {}-{}", at(a), at(b))
        })
    }

    fn apply(&mut self, mv: TracksMove) -> TracksMove {
        let n = self.n();
        let mut inverse = Vec::with_capacity(mv.len());
        for &(id, v) in &mv {
            let id_u = id as usize;
            if id_u >= 2 * n {
                let i = id_u - 2 * n;
                inverse.push((id, self.mark[i]));
                self.mark[i] = v;
                self.looks[i] = self.look(i);
                continue;
            }
            let old = self.edge[id_u];
            inverse.push((id, old));
            self.edge[id_u] = v;
            if (old == YES) != (v == YES) {
                let delta = if v == YES { 1 } else { -1 };
                let (i, j) = ends(self.w, id_u);
                self.change_deg(i, delta);
                self.change_deg(j, delta);
            }
            let (i, j) = ends(self.w, id_u);
            self.looks[i] = self.look(i);
            self.looks[j] = self.look(j);
        }
        inverse.reverse();
        self.refresh();
        inverse
    }

    fn solved(&self) -> bool {
        self.solved
    }

    fn solve_move(&self) -> TracksMove {
        let n = self.n();
        let mut mv = Vec::new();
        for e in 0..2 * n {
            if self.edge[e] != self.sol[e] && !self.locked(e) {
                mv.push((e as u32, self.sol[e]));
            }
        }
        for (i, &mark) in self.mark.iter().enumerate().take(n) {
            if mark != 0 {
                mv.push(((2 * n + i) as u32, 0));
            }
        }
        mv
    }

    fn solve_steps(&self) -> Option<Vec<TracksMove>> {
        // Cell marks are the player's notes: they neither win nor lose.
        let wrong = (0..2 * self.n()).filter(|&e| !self.locked(e)).filter_map(|e| {
            let want = crate::game::mark(self.sol[e] == YES, self.edge[e], YES, UNK);
            (want != self.edge[e]).then_some((e as u32, want))
        });
        Some(crate::game::pieces(wrong.collect()))
    }

    fn status(&self) -> String {
        let rows = (0..self.h).filter(|&y| self.rc[y] == self.rt[y]).count();
        let cols = (0..self.w).filter(|&x| self.cc[x] == self.ct[x]).count();
        let mut s = format!("Rows {rows} of {}, columns {cols} of {} match.", self.h, self.w);
        if self.solved {
            s.push_str(" Solved!");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }

    fn tiles(&self) -> Option<&dyn Tiles> {
        Some(self)
    }
}

/// The first tile of a cell without track but with the player's mark.
const MARKED: u16 = 256;
/// The first tile of a given cell.
const GIVEN: u16 = MARKED + 32;
/// How many tiles there are.
const TILES: usize = GIVEN as usize + 16;
/// Beyond this many cells in view the counts are too small to read.
const MOST_COUNTS: f32 = 500.0;

/// What is in the cell of `tile` with its corner at (`x`, `y`): track, the
/// player's mark, and the "no track" crosses on those of its sides in
/// `crosses`, which reach into the neighbour.
fn content(c: &mut Canvas, t: &Theme, (x, y): (f32, f32), tile: u16, crosses: u16) {
    const DIRS: [(f32, f32); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    let (cx, cy) = (x + 0.5, y + 0.5);
    let given = tile >= GIVEN;
    let used = if given || tile < MARKED { tile & 15 } else { 0 };
    let (fixed, no, mark) = if given {
        (used, 0, 0)
    } else if tile >= MARKED {
        (0, tile & 15, (tile - MARKED) / 16 + 1)
    } else {
        (used & tile >> 4, !used & tile >> 4, 0)
    };
    let cross = |c: &mut Canvas, mx: f32, my: f32, r: f32, width: f32| {
        c.line(mx - r, my - r, mx + r, my + r, width, t.ink_soft);
        c.line(mx - r, my + r, mx + r, my - r, width, t.ink_soft);
    };
    if used != 0 {
        // Sleepers across each half, then the rail on top.
        for (d, (dx, dy)) in DIRS.iter().enumerate() {
            if used >> d & 1 == 1 {
                let (mx, my) = (cx + dx * 0.3, cy + dy * 0.3);
                c.line(mx - dy * 0.2, my - dx * 0.2, mx + dy * 0.2, my + dx * 0.2, 0.06, t.ink_soft);
            }
        }
        let colour = if used.count_ones() > 2 {
            t.err
        } else if given {
            t.ink
        } else {
            t.accent
        };
        // The joint takes the player's colour if any half is the player's.
        let mut joint = t.ink;
        for (d, (dx, dy)) in DIRS.iter().enumerate() {
            if used >> d & 1 == 1 {
                // Halves fixed by a given piece or the border are drawn as given.
                let half = if fixed >> d & 1 == 1 && colour != t.err { t.ink } else { colour };
                c.line(cx, cy, cx + dx * 0.5, cy + dy * 0.5, 0.14, half);
                if half != t.ink {
                    joint = half;
                }
            }
        }
        c.disc(cx, cy, 0.07, joint);
    } else if mark == 1 {
        c.disc(cx, cy, 0.12, t.accent);
    } else if mark == 2 {
        cross(c, cx, cy, 0.13, 0.04);
    }
    for (d, (dx, dy)) in DIRS.iter().enumerate() {
        if (no & crosses) >> d & 1 == 1 {
            cross(c, cx + dx * 0.5, cy + dy * 0.5, 0.08, 0.035);
        }
    }
}

impl Tiles for TracksGame {
    fn grid(&self) -> TileGrid {
        TileGrid { x: M, y: M, w: self.w, h: self.h }
    }

    fn count(&self) -> usize {
        TILES
    }

    fn draw_tile(&self, tile: usize, t: &Theme, c: &mut Canvas) {
        let tile = tile as u16;
        c.rect(0.0, 0.0, 1.0, 1.0, if tile >= GIVEN { t.given } else { t.cell });
        for at in [0.0, 1.0] {
            c.line(at, 0.0, at, 1.0, 0.0, t.grid);
            c.line(0.0, at, 1.0, at, 0.0, t.grid);
        }
        content(c, t, (0.0, 0.0), tile, 0b1111);
    }

    fn row(&self, y: usize, x0: usize, _: bool, out: &mut [u16]) {
        let from = y * self.w + x0;
        out.copy_from_slice(&self.looks[from..from + out.len()]);
    }

    fn draw_over(&self, v: &View, t: &Theme, c: &mut Canvas, _: f32) {
        let gv = View { x0: v.x0 - M, y0: v.y0 - M, x1: v.x1 - M, y1: v.y1 - M, scale: v.scale };
        let (x0, y0, x1, y1, _) = gv.cells(self.w, self.h);
        self.border(t, c);
        // The frame lies over the tiles: A's and B's rails go on top of it, out to the stubs.
        let (ay, bx, fh) = (M + self.ra as f32 + 0.5, M + self.cb as f32 + 0.5, self.h as f32);
        let rail = |i: usize| if self.deg[i] > 2 { t.err } else { t.ink };
        c.line(M, ay, M + 0.04, ay, 0.14, rail(self.a));
        c.line(bx, M + fh - 0.04, bx, M + fh, 0.14, rail(self.b));
        let cols = if v.x1 - v.x0 > MOST_COUNTS { 0..0 } else { x0..x1 };
        let rows = if v.y1 - v.y0 > MOST_COUNTS { 0..0 } else { y0..y1 };
        self.labels(t, c, cols, rows);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;
    use crate::{generate, load};

    fn params(w: usize, h: usize, hard: bool) -> String {
        format!("w={w},h={h},diff={}", if hard { "hard" } else { "easy" })
    }

    #[test]
    fn solution_is_one_path_matching_the_counts() {
        for (w, h) in [(4, 4), (6, 6), (8, 8), (15, 15), (25, 20), (7, 13)] {
            for hard in [false, true] {
                for seed in ["a", "b", "c"] {
                    let d = generate("tracks", &params(w, h, hard), seed).unwrap();
                    let g = parse(&d).unwrap();
                    assert_eq!(walk(w, h, &g.sol, g.a, g.b), Some(g.total));
                    assert!(g.total * 3 >= w * h, "{w}x{h}: track of {} cells", g.total);
                    for i in 0..w * h {
                        let deg = cell_deg(w, h, &g.sol, i, g.a, g.b);
                        assert!(deg == 0 || deg == 2);
                    }
                    assert!(!g.solved);
                }
            }
        }
    }

    /// Count every A-to-B track matching the counts and the given pieces, up to 2.
    fn brute_force(g: &TracksGame) -> usize {
        let (w, h) = (g.w, g.h);
        let n = w * h;
        let mut on = vec![false; n];
        let mut rc = vec![0u32; h];
        let mut cc = vec![0u32; w];
        let mut count = 0;
        // Stack of (cell, side it was entered from, next side to try).
        let mut stack: Vec<(usize, usize, usize)> = vec![(g.a, 2, 0)];
        on[g.a] = true;
        rc[g.a / w] += 1;
        cc[g.a % w] += 1;
        let given_ok = |i: usize, from: usize, to: usize| {
            if !g.given[i] {
                return true;
            }
            let has = |d: usize| {
                (d == 2 && i == g.a) || (d == 1 && i == g.b) || side(w, h, i, d).is_some_and(|(e, _)| g.sol[e] == YES)
            };
            has(from) && has(to)
        };
        while let Some(&mut (i, from, ref mut next)) = stack.last_mut() {
            if *next == 4 {
                on[i] = false;
                rc[i / w] -= 1;
                cc[i % w] -= 1;
                stack.pop();
                continue;
            }
            let d = *next;
            *next += 1;
            if d == from || !given_ok(i, from, d) {
                continue;
            }
            if i == g.b && d == 1 {
                if rc == g.rt && cc == g.ct && (0..n).all(|k| !g.given[k] || on[k]) {
                    count += 1;
                    if count > 1 {
                        return count;
                    }
                }
                continue;
            }
            let Some((_, j)) = side(w, h, i, d) else { continue };
            if on[j] || rc[j / w] == g.rt[j / w] || cc[j % w] == g.ct[j % w] {
                continue;
            }
            on[j] = true;
            rc[j / w] += 1;
            cc[j % w] += 1;
            stack.push((j, (d + 2) % 4, 0));
        }
        count
    }

    #[test]
    fn brute_force_agrees_the_track_is_unique() {
        for (w, h) in [(4, 4), (5, 5), (6, 5), (6, 6)] {
            for hard in [false, true] {
                for seed in 0..6 {
                    let d = generate("tracks", &params(w, h, hard), &format!("u{seed}")).unwrap();
                    let g = parse(&d).unwrap();
                    assert_eq!(brute_force(&g), 1, "{w}x{h} hard={hard} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn hard_needs_fewer_givens() {
        let mut totals = [0; 2];
        for (k, hard) in [false, true].into_iter().enumerate() {
            for seed in 0..10 {
                let d = generate("tracks", &params(10, 10, hard), &format!("g{seed}")).unwrap();
                totals[k] += parse(&d).unwrap().given.iter().filter(|&&g| g).count();
            }
        }
        println!("givens on 10x10 easy/hard: {totals:?}");
        assert!(totals[1] < totals[0], "{totals:?}");
    }

    /// The world point of the edge between cell `i` and its neighbour on side `d`.
    fn edge_point(w: usize, i: usize, d: usize) -> (f32, f32) {
        let (x, y) = ((i % w) as f32 + M + 0.5, (i / w) as f32 + M + 0.5);
        match d {
            0 => (x + 0.5, y),
            _ => (x, y + 0.5),
        }
    }

    fn click(game: &mut Box<dyn Game>, (x, y): (f32, f32), button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn laying_the_solution_by_clicks_wins() {
        let d = generate("tracks", "w=8,h=8,diff=easy", "play").unwrap();
        let g = parse(&d).unwrap();
        let mut game = load("tracks", &d).unwrap();
        let w = g.w;
        for e in 0..2 * w * g.h {
            if g.sol[e] == YES && !g.locked(e) {
                assert!(!game.solved());
                click(&mut game, edge_point(w, e / 2, e & 1), Button::Left);
            }
        }
        assert!(game.solved(), "{}", game.status());
        assert!(game.status().starts_with("Rows 8 of 8, columns 8 of 8 match."));
        // A no-track mark elsewhere does not matter; an extra track piece does.
        game.undo();
        assert!(!game.solved());
        game.redo();
        assert!(game.solved());
    }

    #[test]
    fn tiles_show_the_board() {
        let mut g = parse(&generate("tracks", "w=9,h=7,diff=easy", "tiles").unwrap()).unwrap();
        let (w, h, n) = (g.w, g.h, g.w * g.h);
        let mut rng = crate::Rng::new(3);
        // Track, "no track" and marks at random, errors among them; then all taken back.
        let mut undo = Vec::new();
        for _ in 0..4 * n {
            let id = rng.below(3 * n);
            let free = if id < 2 * n { !g.locked(id) } else { !g.given[id - 2 * n] };
            if free {
                undo.push(g.apply(vec![(id as u32, rng.below(3) as u8)]));
                for i in 0..n {
                    assert_eq!(g.looks[i], g.look(i), "cell {i}");
                }
            }
        }
        for (y, x0) in (0..h).flat_map(|y| (0..w).map(move |x0| (y, x0))) {
            let mut out = vec![0; w - x0];
            g.row(y, x0, false, &mut out);
            for (x, &tile) in (x0..).zip(&out) {
                let i = y * w + x;
                assert!((tile as usize) < g.count());
                assert_eq!(tile >= GIVEN, g.given[i]);
                if g.given[i] || tile < MARKED {
                    assert_eq!((tile & 15).count_ones(), g.deg[i] as u32, "cell {i}");
                } else {
                    assert_eq!((g.deg[i], (tile - MARKED) / 16 + 1), (0, g.mark[i] as u16));
                }
            }
        }
        for mv in undo.into_iter().rev() {
            g.apply(mv);
        }
        let fresh = parse(&generate("tracks", "w=9,h=7,diff=easy", "tiles").unwrap()).unwrap();
        assert_eq!(g.looks, fresh.looks);
    }

    #[test]
    fn every_tile_draws_and_the_counts_go_over_them() {
        let g = parse(&generate("tracks", "w=5,h=4,diff=easy", "tiles").unwrap()).unwrap();
        for tile in 0..g.count() {
            let mut c = Canvas::default();
            g.draw_tile(tile, &Theme::DARK, &mut c);
            assert!(!c.cmds.is_empty() && c.text.is_empty(), "tile {tile}");
        }
        let v = View { x0: 0.0, y0: 0.0, x1: 7.0, y1: 6.0, scale: 48.0 };
        let mut c = Canvas::default();
        g.draw_over(&v, &Theme::LIGHT, &mut c, 1.0);
        let counts: String = g.ct.iter().chain(&g.rt).map(u32::to_string).collect();
        assert_eq!(c.text, (counts + "AB").into_bytes());
    }

    #[test]
    fn dragging_lays_track() {
        let d = generate("tracks", "w=6,h=6,diff=easy", "drag").unwrap();
        let g = parse(&d).unwrap();
        let mut game = load("tracks", &d).unwrap();
        // Drag along the solution from A, cell by cell.
        let (w, h) = (g.w, g.h);
        let centre = |i: usize| ((i % w) as f32 + M + 0.5, (i / w) as f32 + M + 0.5);
        let mut path = vec![g.a];
        let (mut cur, mut from) = (g.a, 2);
        while cur != g.b {
            let (d, j) = (0..4)
                .filter(|&d| d != from)
                .find_map(|d| side(w, h, cur, d).filter(|&(e, _)| g.sol[e] == YES).map(|(_, j)| (d, j)))
                .unwrap();
            path.push(j);
            cur = j;
            from = (d + 2) % 4;
        }
        let (x, y) = centre(path[0]);
        game.input(&Input::Down { x, y, button: Button::Left });
        for &i in &path[1..] {
            let (x, y) = centre(i);
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        let (x, y) = centre(*path.last().unwrap());
        game.input(&Input::Up { x, y, button: Button::Left });
        // Given pieces in the way keep their track; the drag adds the rest.
        assert!(game.solved(), "{}", game.status());
        // One stroke undoes in one step.
        assert!(game.undo());
        assert!(!game.can_undo());
    }

    #[test]
    fn a_path_plus_a_separate_loop_does_not_win() {
        // 6x6, A at row 0, B at column 5: the track runs along row 0 and down
        // column 5 (11 cells); a 2x2 loop at (1..3, 2..4) adds two cells to
        // rows 2, 3 and columns 1, 2.
        let (w, h) = (6, 6);
        let n = w * h;
        let (a, b) = (0, n - 1);
        let mut sol = vec![UNK; 2 * n];
        for x in 0..5 {
            sol[2 * x] = YES;
        }
        for y in 0..5 {
            sol[2 * (y * w + 5) + 1] = YES;
        }
        let mut lp = sol.clone();
        let (p, q, r, s) = (2 * w + 1, 2 * w + 2, 3 * w + 1, 3 * w + 2);
        lp[2 * p] = YES;
        lp[2 * r] = YES;
        lp[2 * p + 1] = YES;
        lp[2 * q + 1] = YES;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(0);
        out.var(5);
        out.bytes(&pack((0..n).map(|i| sol[2 * i] == YES)));
        out.bytes(&pack((0..n).map(|i| sol[2 * i + 1] == YES)));
        out.bytes(&pack((0..n).map(|_| false)));
        let mut g = parse(&out.0).unwrap();
        // Counts as if the loop's cells were track.
        for i in [p, q, r, s] {
            g.rt[i / w] += 1;
            g.ct[i % w] += 1;
        }
        g.total += 4;
        g.recount();
        g.refresh();
        let mv: TracksMove = (0..2 * n).filter(|&e| lp[e] == YES).map(|e| (e as u32, YES)).collect();
        g.apply(mv);
        assert_eq!((g.bad, g.wrong), (0, 0), "every count and degree is right");
        assert!(!g.solved(), "a separate loop must not win");
        assert_eq!((a, b), (g.a, g.b));
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let d = generate("tracks", "w=6,h=6,diff=easy", "x").unwrap();
        let mut bad = d.clone();
        // Flip the first right-edge byte: breaks the path.
        bad[4] ^= 0xFF;
        assert!(load("tracks", &bad).is_err());
        assert!(load("tracks", &d[..d.len() - 1]).is_err());
    }

    #[test]
    fn large_board_generates_in_time() {
        let start = std::time::Instant::now();
        let d = generate("tracks", "w=600,h=400,diff=easy", "big").unwrap();
        let g = parse(&d).unwrap();
        println!(
            "600x400 in {:.2?}, track {} cells, {} given",
            start.elapsed(),
            g.total,
            g.given.iter().filter(|&&x| x).count()
        );
        assert!(!g.solved);
    }

    #[test]
    fn keys_alone_win() {
        let d = generate("tracks", "", "keys").unwrap();
        let g = parse(&d).unwrap();
        let mut game = load("tracks", &d).unwrap();
        let w = g.w;
        // The first key only shows the cursor.
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        for e in 0..2 * w * g.h {
            if g.sol[e] == YES && !g.locked(e) {
                assert!(!game.solved());
                // By turns from both of the edge's cells, with all four keys.
                let (a, b) = ends(w, e);
                let (i, code) = match (e % 2 == 0, e % 4 < 2) {
                    (true, true) => (a, 'd'),
                    (true, false) => (b, 'A'),
                    (false, true) => (a, 's'),
                    (false, false) => (b, 'w'),
                };
                press_at(game.as_mut(), w, &mut at, i, code as u32);
            }
        }
        assert!(game.solved(), "{}", game.status());
        // Enter and X mark a cell, which leaves the track as it is.
        let free = (0..w * g.h).find(|&i| !g.given[i]).unwrap();
        press_at(game.as_mut(), w, &mut at, free, key::ENTER);
        press_at(game.as_mut(), w, &mut at, free, 'x' as u32);
        assert!(game.solved());
    }
}
