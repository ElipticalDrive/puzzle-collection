//! Number Path: fill the grid with 1 to w×h so that consecutive numbers are
//! neighbours, by sides only (`rook`) or by sides and corners (`king`).
//!
//! Generation:
//! 1. A random Hamiltonian path: a snake path shaken by "backbite" moves
//!    (join an end to a neighbour, reverse the piece that falls off). Boards
//!    up to [`WHOLE_LIMIT`] cells are shaken as a whole; larger ones are cut
//!    into blocks of about 12×12 threaded one after the other, which keeps
//!    the work linear.
//! 2. Up to [`PRUNE_LIMIT`] cells, givens are revealed until [`Solver`]
//!    finishes the board, then every given it can spare is taken away again
//!    (never the first and the last number). The solver only uses sound
//!    deductions, so a board it finishes has exactly one solution.
//! 3. Above that, about every third number is given and any valid path wins,
//!    unless `unique` is on: then [`local_givens`] gives numbers until
//!    [`Prover`], which works with the same deductions on short lists of
//!    cells, finishes the board.

use crate::game::{cell_at, key};
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View, Writer,
};

pub struct NumberPath;

const MAX_SIDE: usize = 2000;
/// Up to this many cells the solution is proven unique.
const PRUNE_LIMIT: usize = 400;
/// Up to this many cells the path is shaken as one piece.
const WHOLE_LIMIT: usize = 1500;
/// Side length the blocks of a large board aim at.
const BLOCK: usize = 12;

static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 6),
    ParamSpec::choice("mode", "Neighbours", &["king", "rook"], 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

/// Grid steps: the four sides first, then the four corners.
const STEPS: [(isize, isize); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)];

fn dirs(king: bool) -> usize {
    if king { 8 } else { 4 }
}

fn adjacent(w: usize, king: bool, a: usize, b: usize) -> bool {
    let dx = (a % w).abs_diff(b % w);
    let dy = (a / w).abs_diff(b / w);
    if king { dx.max(dy) == 1 } else { dx + dy == 1 }
}

impl Puzzle for NumberPath {
    fn id(&self) -> &'static str {
        "numberpath"
    }
    fn name(&self) -> &'static str {
        "Number Path"
    }
    fn blurb(&self) -> &'static str {
        "Fill the grid with the numbers from 1 upwards so that each number touches the next."
    }
    fn help(&self) -> &'static str {
        "Every cell gets one number from 1 to the number of cells, and consecutive numbers must be neighbours: \
         by sides or corners in king mode, by sides only in rook mode. Click a cell to select it; then clicking \
         or dragging onto an empty neighbour writes the next number. Or type a number and press Enter (or click \
         elsewhere). Backspace edits, arrows move, right-click clears. Numbers on shaded cells are given. With \
         unique solution on there is exactly one solution at every size. With it off, that is so up to 400 \
         cells, and on larger boards any valid path wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5 king", "w=5,h=5,mode=king,unique=on"),
            ("5×5 rook", "w=5,h=5,mode=rook,unique=on"),
            ("6×6 king", "w=6,h=6,mode=king,unique=on"),
            ("6×6 rook", "w=6,h=6,mode=rook,unique=on"),
            ("8×8 king", "w=8,h=8,mode=king,unique=on"),
            ("8×8 rook", "w=8,h=8,mode=rook,unique=on"),
            ("10×10 king", "w=10,h=10,mode=king,unique=on"),
            ("10×10 rook", "w=10,h=10,mode=rook,unique=on"),
            ("15×15 king", "w=15,h=15,mode=king,unique=on"),
            ("40×30 king", "w=40,h=30,mode=king,unique=on"),
            ("200×150 king", "w=200,h=150,mode=king,unique=on"),
            ("600×400 king", "w=600,h=400,mode=king,unique=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, king) = (p.usize("w"), p.usize("h"), p.get("mode") == 0);
        let n = w * h;
        let path = random_path(w, h, king, rng);
        let mut sol = vec![0u32; n];
        for (k, &c) in path.iter().enumerate() {
            sol[c as usize] = k as u32 + 1;
        }
        let given = if n <= PRUNE_LIMIT {
            proven_givens(w, h, king, &path, rng)
        } else if p.get("unique") == 1 {
            local_givens(w, h, king, &path, rng)
        } else {
            sparse_givens(n, rng)
        };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.u8(!king as u8);
        for &v in &sol {
            out.var(v as u64);
        }
        let mut bits = vec![0u8; n.div_ceil(8)];
        for (c, &v) in sol.iter().enumerate() {
            if given[v as usize - 1] {
                bits[c / 8] |= 1 << (c % 8);
            }
        }
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn parse(desc: &[u8]) -> Result<PathGame, String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let king = match r.u8()? {
        0 => true,
        1 => false,
        _ => return Err(bad()),
    };
    let n = w * h;
    let mut sol = Vec::with_capacity(n);
    let mut at = vec![u32::MAX; n + 1];
    for c in 0..n {
        let v = r.range(1, n)?;
        if at[v] != u32::MAX {
            return Err(bad());
        }
        at[v] = c as u32;
        sol.push(v as u32);
    }
    if (1..n).any(|k| !adjacent(w, king, at[k] as usize, at[k + 1] as usize)) {
        return Err(bad());
    }
    let bits = r.take(n.div_ceil(8))?;
    let given: Vec<bool> = (0..n).map(|c| bits[c / 8] >> (c % 8) & 1 == 1).collect();
    Ok(PathGame::new(w, h, king, sol, given))
}

// ---------------------------------------------------------------- the path

/// A path through every cell of a `w`×`h` block, with the index of each cell.
struct Snake {
    w: usize,
    h: usize,
    king: bool,
    path: Vec<u32>,
    pos: Vec<u32>,
}

impl Snake {
    fn new(w: usize, h: usize, king: bool) -> Snake {
        let path: Vec<u32> =
            (0..h).flat_map(|y| (0..w).map(move |x| (y * w + if y % 2 == 0 { x } else { w - 1 - x }) as u32)).collect();
        let mut pos = vec![0; w * h];
        for (i, &c) in path.iter().enumerate() {
            pos[c as usize] = i as u32;
        }
        Snake { w, h, king, path, pos }
    }

    fn reverse(&mut self, from: usize, to: usize) {
        self.path[from..to].reverse();
        for i in from..to {
            self.pos[self.path[i] as usize] = i as u32;
        }
    }

    /// One backbite move at the last cell (`tail`) or the first.
    fn bite(&mut self, tail: bool, rng: &mut Rng) {
        let len = self.path.len();
        let end = self.path[if tail { len - 1 } else { 0 }] as usize;
        let (dx, dy) = STEPS[rng.below(dirs(self.king))];
        let (x, y) = ((end % self.w) as isize + dx, (end / self.w) as isize + dy);
        if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
            return;
        }
        let j = self.pos[y as usize * self.w + x as usize] as usize;
        if tail {
            if j + 2 < len {
                self.reverse(j + 1, len);
            }
        } else if j > 1 {
            self.reverse(0, j);
        }
    }
}

/// Split `d` into pieces near [`BLOCK`], all even except that an odd `d`
/// leaves one odd last piece.
fn chunks(d: usize) -> Vec<usize> {
    let k = (d / BLOCK).max(1);
    let half = d / 2;
    let mut out: Vec<usize> = (0..k).map(|i| 2 * (half / k + (i < half % k) as usize)).collect();
    out[k - 1] += d % 2;
    out
}

/// The cells of a random Hamiltonian path, in order.
fn random_path(w: usize, h: usize, king: bool, rng: &mut Rng) -> Vec<u32> {
    let n = w * h;
    if n <= WHOLE_LIMIT {
        let mut s = Snake::new(w, h, king);
        for _ in 0..20 * n {
            let tail = rng.below(2) == 0;
            s.bite(tail, rng);
        }
        return s.path;
    }
    for _ in 0..20 {
        if let Some(p) = threaded_path(w, h, king, rng) {
            return p;
        }
    }
    Snake::new(w, h, king).path
}

/// A path made block by block, the blocks visited row by row, to and fro.
fn threaded_path(w: usize, h: usize, king: bool, rng: &mut Rng) -> Option<Vec<u32>> {
    let (cw, ch) = (chunks(w), chunks(h));
    let starts = |c: &[usize]| {
        c.iter()
            .scan(0, |a, &s| {
                *a += s;
                Some(*a - s)
            })
            .collect::<Vec<_>>()
    };
    let (xs, ys) = (starts(&cw), starts(&ch));
    let order: Vec<(usize, usize)> = (0..ch.len())
        .flat_map(|r| {
            let cols = cw.len();
            (0..cols).map(move |c| (if r % 2 == 0 { c } else { cols - 1 - c }, r))
        })
        .collect();
    let mut out = Vec::with_capacity(w * h);
    // Where the next block has to start, in board coordinates.
    let mut entry: Option<(usize, usize)> = None;
    for (i, &(bx, by)) in order.iter().enumerate() {
        let (x0, y0, bw, bh) = (xs[bx], ys[by], cw[bx], ch[by]);
        let m = bw * bh;
        let mut s = Snake::new(bw, bh, king);
        if let Some((ex, ey)) = entry {
            let e = ((ey - y0) * bw + ex - x0) as u32;
            let mut tries = 0;
            while s.path[0] != e {
                if s.path[m - 1] == e {
                    s.reverse(0, m);
                    break;
                }
                let tail = rng.below(2) == 0;
                s.bite(tail, rng);
                tries += 1;
                if tries > 200 * m {
                    return None;
                }
            }
        } else {
            for _ in 0..10 * m {
                s.bite(false, rng);
            }
        }
        for _ in 0..10 * m {
            s.bite(true, rng);
        }
        if let Some(&(nx, ny)) = order.get(i + 1) {
            // The cell across the border from the block's last cell.
            let across = |c: u32| {
                let (x, y) = (c as usize % bw, c as usize / bw);
                let to = if ny > by {
                    (y == bh - 1).then(|| (x0 + x, y0 + bh))
                } else if nx > bx {
                    (x == bw - 1).then(|| (x0 + bw, y0 + y))
                } else {
                    (x == 0).then(|| (x0 - 1, y0 + y))
                };
                // An odd block on a chequerboard must start on its majority colour.
                to.filter(|&(x, y)| king || cw[nx] * ch[ny] % 2 == 0 || (x + y) % 2 == (xs[nx] + ys[ny]) % 2)
            };
            let mut tries = 0;
            entry = loop {
                if let Some(to) = across(s.path[m - 1]) {
                    break Some(to);
                }
                s.bite(true, rng);
                tries += 1;
                if tries > 200 * m {
                    return None;
                }
            };
        }
        out.extend(s.path.iter().map(|&c| ((y0 + c as usize / bw) * w + x0 + c as usize % bw) as u32));
    }
    Some(out)
}

// ------------------------------------------------------------------ givens

/// About every third number, and the first and last. Indexed by number - 1.
fn sparse_givens(n: usize, rng: &mut Rng) -> Vec<bool> {
    let mut given = vec![false; n];
    let mut k = 0;
    while k < n {
        given[k] = true;
        k += 2 + rng.below(3);
    }
    given[n - 1] = true;
    given
}

/// Givens (indexed by number - 1) from which [`Solver`] finishes the board.
fn proven_givens(w: usize, h: usize, king: bool, path: &[u32], rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let solver = Solver::new(w, h, king);
    let mut given = vec![false; n];
    given[0] = true;
    given[n - 1] = true;
    let mut state = solver.start(path, &given);
    while !solver.solve(&mut state) {
        // Reveal the middle of the longest run of open numbers.
        let (mut best, mut len, mut run, mut ties) = (0, 0, 0, 0);
        for k in 0..n {
            run = if solver.count(&state, k) > 1 { run + 1 } else { 0 };
            if run > len {
                (best, len, ties) = (k, run, 1);
            } else if run == len && run > 0 {
                ties += 1;
                if rng.below(ties) == 0 {
                    best = k;
                }
            }
        }
        let k = best - len / 2;
        given[k] = true;
        solver.fix(&mut state, k, path[k] as usize);
    }
    let mut spare: Vec<usize> = (1..n - 1).filter(|&k| given[k]).collect();
    rng.shuffle(&mut spare);
    for k in spare {
        given[k] = false;
        if !solver.solve(&mut solver.start(path, &given)) {
            given[k] = true;
        }
    }
    given
}

/// Where each number can still be: one bit set of cells per number. Rows of
/// the bit sets are `w + 1` bits apart, so that shifting a set by a grid step
/// cannot wrap from one row into the next.
#[derive(Clone)]
struct State {
    dom: Vec<u64>,
    /// The number has one cell, and that cell is struck from all others.
    taken: Vec<bool>,
    queue: Vec<u32>,
    queued: Vec<bool>,
    failed: bool,
}

struct Solver {
    n: usize,
    stride: usize,
    words: usize,
    shifts: Vec<isize>,
    board: Vec<u64>,
}

impl Solver {
    fn new(w: usize, h: usize, king: bool) -> Solver {
        let stride = w + 1;
        let words = (stride * h).div_ceil(64);
        let mut board = vec![0u64; words];
        for y in 0..h {
            for x in 0..w {
                let b = y * stride + x;
                board[b / 64] |= 1 << (b % 64);
            }
        }
        let shifts = STEPS[..dirs(king)].iter().map(|&(dx, dy)| dy * stride as isize + dx).collect();
        Solver { n: w * h, stride, words, shifts, board }
    }

    fn bit(&self, cell: usize) -> usize {
        cell + cell / (self.stride - 1)
    }

    fn dom<'a>(&self, s: &'a State, k: usize) -> &'a [u64] {
        &s.dom[k * self.words..(k + 1) * self.words]
    }

    fn count(&self, s: &State, k: usize) -> u32 {
        self.dom(s, k).iter().map(|v| v.count_ones()).sum()
    }

    fn start(&self, path: &[u32], given: &[bool]) -> State {
        let mut s = State {
            dom: self.board.repeat(self.n),
            taken: vec![false; self.n],
            queue: Vec::new(),
            queued: vec![false; self.n],
            failed: false,
        };
        for (k, _) in given.iter().enumerate().filter(|g| *g.1) {
            self.fix(&mut s, k, path[k] as usize);
        }
        s
    }

    fn push(s: &mut State, k: usize) {
        if !s.queued[k] {
            s.queued[k] = true;
            s.queue.push(k as u32);
        }
    }

    /// Put number `k + 1` into `cell`.
    fn fix(&self, s: &mut State, k: usize, cell: usize) {
        let b = self.bit(cell);
        let d = &mut s.dom[k * self.words..(k + 1) * self.words];
        if d[b / 64] >> (b % 64) & 1 == 0 {
            s.failed = true;
        }
        d.fill(0);
        d[b / 64] = 1 << (b % 64);
        Self::push(s, k);
    }

    /// All neighbours of the cells in `from`.
    fn spread(&self, from: &[u64], out: &mut [u64]) {
        out.fill(0);
        let len = self.words as isize;
        for &shift in &self.shifts {
            let (words, bits) = (shift.div_euclid(64), shift.rem_euclid(64) as u32);
            for (i, &v) in from.iter().enumerate() {
                if v == 0 {
                    continue;
                }
                let j = i as isize + words;
                if j >= 0 && j < len {
                    out[j as usize] |= v << bits;
                }
                if bits > 0 && j + 1 >= 0 && j + 1 < len {
                    out[(j + 1) as usize] |= v >> (64 - bits);
                }
            }
        }
        for (o, b) in out.iter_mut().zip(&self.board) {
            *o &= b;
        }
    }

    /// Consecutive numbers must be neighbours, and a placed number's cell is
    /// closed to the others. Runs until nothing changes.
    fn settle(&self, s: &mut State) {
        let words = self.words;
        let mut near = vec![0u64; words];
        while let Some(k) = s.queue.pop() {
            let k = k as usize;
            s.queued[k] = false;
            if s.failed {
                continue;
            }
            let count = self.count(s, k);
            if count == 0 {
                s.failed = true;
                continue;
            }
            if count == 1 && !s.taken[k] {
                s.taken[k] = true;
                let i = self.dom(s, k).iter().position(|&v| v != 0).unwrap_or(0);
                let v = s.dom[k * words + i];
                for j in 0..self.n {
                    if j != k && s.dom[j * words + i] & v != 0 {
                        s.dom[j * words + i] &= !v;
                        Self::push(s, j);
                    }
                }
            }
            self.spread(self.dom(s, k), &mut near);
            for j in [k.wrapping_sub(1), k + 1] {
                if j >= self.n {
                    continue;
                }
                let mut changed = false;
                for (d, &m) in s.dom[j * words..(j + 1) * words].iter_mut().zip(&near) {
                    changed |= *d & !m != 0;
                    *d &= m;
                }
                if changed {
                    Self::push(s, j);
                }
            }
        }
    }

    /// A cell that only one number can still take gets it.
    fn lone_cells(&self, s: &mut State) {
        let words = self.words;
        let (mut once, mut twice) = (vec![0u64; words], vec![0u64; words]);
        for d in s.dom.chunks_exact(words) {
            for i in 0..words {
                twice[i] |= once[i] & d[i];
                once[i] |= d[i];
            }
        }
        if once != self.board {
            s.failed = true;
            return;
        }
        for k in 0..self.n {
            if s.taken[k] {
                continue;
            }
            for i in 0..words {
                let lone = s.dom[k * words + i] & !twice[i];
                if lone != 0 {
                    // Two lone cells for one number cannot both be filled.
                    s.failed |= lone.count_ones() > 1;
                    let d = &mut s.dom[k * words..(k + 1) * words];
                    d.fill(0);
                    d[i] = lone & lone.wrapping_neg();
                    Self::push(s, k);
                    break;
                }
            }
        }
    }

    fn propagate(&self, s: &mut State) {
        loop {
            self.settle(s);
            if s.failed {
                return;
            }
            self.lone_cells(s);
            if s.queue.is_empty() {
                return;
            }
        }
    }

    /// The bounded search: suppose a number with two or three places sits in
    /// one of them, and strike that place if a contradiction follows.
    fn suppose(&self, s: &mut State) -> bool {
        let mut progress = false;
        for size in 2..=3 {
            for k in 0..self.n {
                if self.count(s, k) != size {
                    continue;
                }
                for i in 0..self.words {
                    let mut left = s.dom[k * self.words + i];
                    while left != 0 {
                        let v = left & left.wrapping_neg();
                        left &= !v;
                        if s.dom[k * self.words + i] & v == 0 {
                            continue;
                        }
                        let mut t = s.clone();
                        let d = &mut t.dom[k * self.words..(k + 1) * self.words];
                        d.fill(0);
                        d[i] = v;
                        Self::push(&mut t, k);
                        self.propagate(&mut t);
                        if t.failed {
                            s.dom[k * self.words + i] &= !v;
                            Self::push(s, k);
                            self.propagate(s);
                            progress = true;
                        }
                    }
                }
            }
            if progress {
                break;
            }
        }
        progress
    }

    /// Deduce as far as possible; true if every number has its cell.
    fn solve(&self, s: &mut State) -> bool {
        loop {
            self.propagate(s);
            if s.failed {
                return false;
            }
            if s.taken.iter().all(|&t| t) {
                return true;
            }
            if !self.suppose(s) {
                return false;
            }
        }
    }
}

// ------------------------------------------------------- the local prover

/// Gaps between the numbers [`local_givens`] starts from: 2 to this.
const START_GAP: usize = 5;
/// Removals after which a supposition is given up as not refuted.
const PROBE: usize = 100;

/// The deductions of [`Solver`] for boards of any size: each number keeps a
/// short list of cells and each cell the numbers it can take, so that a step
/// costs what it changes, not the size of the board. A list is shortened by
/// moving the struck entry behind its end, and [`Prover::undo`] gives it back.
struct Prover {
    w: usize,
    h: usize,
    steps: &'static [(isize, isize)],
    /// Number `k + 1` can be in `dom[from[k]..][..len[k]]`.
    dom: Vec<u32>,
    from: Vec<usize>,
    len: Vec<u32>,
    /// Cell `c` can take `hold[held[c]..][..holds[c]]`.
    hold: Vec<u32>,
    held: Vec<usize>,
    holds: Vec<u32>,
    trail: Vec<(u32, u32)>,
    numbers: Vec<u32>,
    cells: Vec<u32>,
    stamp: Vec<u64>,
    time: u64,
    failed: bool,
}

impl Prover {
    /// Every number between two givens starts with the cells that are near
    /// enough to both, going round the given cells.
    fn new(w: usize, h: usize, king: bool, path: &[u32], given: &[bool]) -> Prover {
        let n = w * h;
        let steps = &STEPS[..dirs(king)];
        let mut p = Prover {
            w,
            h,
            steps,
            dom: Vec::new(),
            from: Vec::with_capacity(n),
            len: Vec::with_capacity(n),
            hold: Vec::new(),
            held: vec![0; n],
            holds: vec![0; n],
            trail: Vec::new(),
            numbers: (0..n as u32).collect(),
            cells: (0..n as u32).collect(),
            stamp: vec![0; n],
            time: 0,
            failed: false,
        };
        let mut closed = vec![false; n];
        for k in (0..n).filter(|&k| given[k]) {
            closed[path[k] as usize] = true;
        }
        // The distance from either end, valid where the mark is this gap's.
        let mut ends = [(vec![0u32; n], vec![0u32; n], Vec::new()), (vec![0u32; n], vec![0u32; n], Vec::new())];
        let mut a = 0;
        for b in 1..n {
            if !given[b] {
                continue;
            }
            p.push_number(&path[a..=a]);
            let gap = b - a;
            if gap > 1 {
                let mark = a as u32 + 1;
                for (side, (seen, dist, found)) in ends.iter_mut().enumerate() {
                    let start = path[if side == 0 { a } else { b }] as usize;
                    found.clear();
                    found.push(start as u32);
                    (seen[start], dist[start]) = (mark, 0);
                    let mut i = 0;
                    while i < found.len() {
                        let c = found[i] as usize;
                        i += 1;
                        if dist[c] as usize + 1 >= gap {
                            continue;
                        }
                        for d in around(w, h, steps, c) {
                            if seen[d] != mark && !closed[d] {
                                (seen[d], dist[d]) = (mark, dist[c] + 1);
                                found.push(d as u32);
                            }
                        }
                    }
                }
                for k in 1..gap {
                    let start = p.dom.len();
                    for &c in &ends[0].2[1..] {
                        let c = c as usize;
                        if ends[1].0[c] != mark {
                            continue;
                        }
                        let (x, y) = (ends[0].1[c] as usize, ends[1].1[c] as usize);
                        // By sides only, the colour of the cell fixes the parity.
                        if x <= k && y <= gap - k && (king || (k - x) % 2 == 0) {
                            p.dom.push(c as u32);
                        }
                    }
                    p.from.push(start);
                    p.len.push((p.dom.len() - start) as u32);
                    p.failed |= p.dom.len() == start;
                }
            }
            a = b;
        }
        p.push_number(&path[n - 1..]);
        for k in 0..n {
            for &c in &p.dom[p.from[k]..][..p.len[k] as usize] {
                p.holds[c as usize] += 1;
            }
        }
        let mut at = 0;
        for c in 0..n {
            p.held[c] = at;
            at += p.holds[c] as usize;
            p.failed |= p.holds[c] == 0;
            p.holds[c] = 0;
        }
        p.hold = vec![0; at];
        for k in 0..n {
            for i in p.from[k]..p.from[k] + p.len[k] as usize {
                let c = p.dom[i] as usize;
                p.hold[p.held[c] + p.holds[c] as usize] = k as u32;
                p.holds[c] += 1;
            }
        }
        p
    }

    fn push_number(&mut self, cells: &[u32]) {
        self.from.push(self.dom.len());
        self.len.push(cells.len() as u32);
        self.dom.extend_from_slice(cells);
    }

    /// Strike `cell` from number `k + 1`.
    fn strike(&mut self, k: usize, cell: usize) {
        let d = &mut self.dom[self.from[k]..][..self.len[k] as usize];
        let Some(i) = d.iter().position(|&c| c as usize == cell) else { return };
        d.swap(i, d.len() - 1);
        self.len[k] -= 1;
        let hold = &mut self.hold[self.held[cell]..][..self.holds[cell] as usize];
        if let Some(i) = hold.iter().position(|&j| j as usize == k) {
            hold.swap(i, hold.len() - 1);
            self.holds[cell] -= 1;
        }
        self.failed |= self.len[k] == 0 || self.holds[cell] == 0;
        self.trail.push((k as u32, cell as u32));
        self.numbers.push(k as u32);
        self.cells.push(cell as u32);
    }

    /// Put number `k + 1` into `cell`.
    fn fix(&mut self, k: usize, cell: usize) {
        let mut i = 0;
        while i < self.len[k] as usize {
            let c = self.dom[self.from[k] + i] as usize;
            if c == cell {
                i += 1;
            } else {
                self.strike(k, c);
            }
        }
        self.failed |= self.len[k] == 0;
    }

    /// The deductions of [`Solver::propagate`]. False if `limit` removals
    /// were not enough to finish.
    fn propagate(&mut self, limit: usize) -> bool {
        let stop = self.trail.len().saturating_add(limit);
        let mut done = true;
        while !self.failed && done {
            if let Some(k) = self.numbers.pop() {
                self.look_at_number(k as usize);
            } else if let Some(c) = self.cells.pop() {
                let c = c as usize;
                if self.holds[c] == 1 {
                    self.fix(self.hold[self.held[c]] as usize, c);
                }
            } else {
                break;
            }
            done = self.trail.len() <= stop;
        }
        self.numbers.clear();
        self.cells.clear();
        done
    }

    /// A placed number's cell is closed to the others, and the numbers before
    /// and after must be beside one of this one's cells.
    fn look_at_number(&mut self, k: usize) {
        if self.len[k] == 1 {
            let c = self.dom[self.from[k]] as usize;
            while self.holds[c] > 1 {
                let hold = &self.hold[self.held[c]..][..2];
                let other = if hold[0] as usize == k { hold[1] } else { hold[0] };
                self.strike(other as usize, c);
            }
        }
        self.time += 1;
        for i in self.from[k]..self.from[k] + self.len[k] as usize {
            for d in around(self.w, self.h, self.steps, self.dom[i] as usize) {
                self.stamp[d] = self.time;
            }
        }
        for j in [k.wrapping_sub(1), k + 1] {
            if j >= self.len.len() {
                continue;
            }
            // From the end: a struck entry trades places with the last.
            for i in (0..self.len[j] as usize).rev() {
                let c = self.dom[self.from[j] + i] as usize;
                if self.stamp[c] != self.time {
                    self.strike(j, c);
                }
            }
        }
    }

    fn undo(&mut self, mark: usize) {
        for (k, c) in self.trail.drain(mark..).rev() {
            self.len[k as usize] += 1;
            self.holds[c as usize] += 1;
        }
        self.failed = false;
    }

    /// As [`Solver::suppose`], for every number with two or three places.
    fn suppose(&mut self) -> bool {
        let mut progress = false;
        for k in 0..self.len.len() {
            if !(2..=3).contains(&self.len[k]) {
                continue;
            }
            let mut places = [0u32; 3];
            let count = self.len[k] as usize;
            places[..count].copy_from_slice(&self.dom[self.from[k]..][..count]);
            for &c in &places[..count] {
                let c = c as usize;
                if !self.dom[self.from[k]..][..self.len[k] as usize].contains(&(c as u32)) {
                    continue;
                }
                let mark = self.trail.len();
                self.fix(k, c);
                self.propagate(PROBE);
                let refuted = self.failed;
                self.undo(mark);
                if refuted {
                    self.strike(k, c);
                    self.propagate(usize::MAX);
                    self.trail.clear();
                    progress = true;
                }
            }
        }
        progress
    }

    fn open(&self, k: usize) -> bool {
        self.len[k] > 1
    }

    /// Deduce; where that ends, give the middle of every run of open numbers,
    /// until every number has its cell.
    fn finish(&mut self, path: &[u32], given: &mut [bool]) {
        self.propagate(usize::MAX);
        self.trail.clear();
        loop {
            while self.suppose() {}
            let (n, mut k, mut any) = (self.len.len(), 0, false);
            while k < n {
                if !self.open(k) {
                    k += 1;
                    continue;
                }
                let end = (k..n).find(|&j| !self.open(j)).unwrap_or(n);
                let m = k + (end - k) / 2;
                if self.open(m) {
                    given[m] = true;
                    self.fix(m, path[m] as usize);
                    self.propagate(usize::MAX);
                    self.trail.clear();
                    any = true;
                }
                k = end;
            }
            debug_assert!(!self.failed, "the path itself satisfies every deduction");
            if !any {
                return;
            }
        }
    }

    /// True if the deductions alone give every number its cell.
    #[cfg(test)]
    fn proves(&mut self) -> bool {
        self.propagate(usize::MAX);
        while !self.failed && self.suppose() {}
        !self.failed && self.len.iter().all(|&l| l == 1)
    }
}

/// The cells beside `c`.
fn around(w: usize, h: usize, steps: &'static [(isize, isize)], c: usize) -> impl Iterator<Item = usize> {
    let (x, y) = ((c % w) as isize, (c / w) as isize);
    steps.iter().filter_map(move |&(dx, dy)| {
        let (x, y) = (x + dx, y + dy);
        (x >= 0 && y >= 0 && x < w as isize && y < h as isize).then(|| y as usize * w + x as usize)
    })
}

/// Givens (indexed by number - 1) that make the solution the only one, on
/// boards of any size.
fn local_givens(w: usize, h: usize, king: bool, path: &[u32], rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let mut given = vec![false; n];
    let mut k = 0;
    while k < n {
        given[k] = true;
        k += 2 + rng.below(START_GAP - 1);
    }
    given[n - 1] = true;
    Prover::new(w, h, king, path, &given).finish(path, &mut given);
    given
}

// -------------------------------------------------------------------- play

struct PathGame {
    w: usize,
    h: usize,
    king: bool,
    sol: Vec<u32>,
    given: Vec<bool>,
    /// The number in each cell, 0 for none.
    val: Vec<u32>,
    /// How many cells hold each number.
    uses: Vec<u32>,
    /// The exclusive or of those cells: the cell itself when used once.
    at: Vec<u32>,
    filled: usize,
    /// Numbers in more than one cell.
    doubled: usize,
    /// Pairs k, k+1 each used once and in neighbouring cells.
    links: usize,
    sel: Option<usize>,
    /// The selection to take up once the move being made is applied.
    next_sel: Option<usize>,
    /// Digits typed into the selected cell but not yet entered.
    typed: Option<u32>,
}

enum Mv {
    Set(u32, u32),
    All(Vec<u32>),
}

impl PathGame {
    fn new(w: usize, h: usize, king: bool, sol: Vec<u32>, given: Vec<bool>) -> PathGame {
        let val = sol.iter().zip(&given).map(|(&v, &g)| if g { v } else { 0 }).collect();
        let mut game = PathGame {
            w,
            h,
            king,
            sol,
            given,
            val,
            uses: Vec::new(),
            at: Vec::new(),
            filled: 0,
            doubled: 0,
            links: 0,
            sel: None,
            next_sel: None,
            typed: None,
        };
        game.recount();
        game
    }

    fn recount(&mut self) {
        let n = self.val.len();
        self.uses = vec![0; n + 1];
        self.at = vec![0; n + 1];
        for (c, &v) in self.val.iter().enumerate() {
            if v != 0 {
                self.uses[v as usize] += 1;
                self.at[v as usize] ^= c as u32;
            }
        }
        self.filled = self.val.iter().filter(|&&v| v != 0).count();
        self.doubled = self.uses.iter().filter(|&&u| u > 1).count();
        self.links = (1..n).filter(|&k| self.linked(k)).count();
    }

    /// Whether `k` and `k + 1` are properly joined.
    fn linked(&self, k: usize) -> bool {
        k >= 1
            && k < self.val.len()
            && self.uses[k] == 1
            && self.uses[k + 1] == 1
            && adjacent(self.w, self.king, self.at[k] as usize, self.at[k + 1] as usize)
    }

    fn set(&mut self, c: usize, new: u32) -> u32 {
        let old = self.val[c];
        if old == new {
            return old;
        }
        let (o, v) = (old as usize, new as usize);
        let mut touched = [o.saturating_sub(1), o, v.saturating_sub(1), v];
        touched.sort_unstable();
        let each: [bool; 4] = std::array::from_fn(|i| i == 0 || touched[i] != touched[i - 1]);
        let joined = |g: &PathGame| (0..4).filter(|&i| each[i] && g.linked(touched[i])).count();
        self.links -= joined(self);
        if o != 0 {
            self.uses[o] -= 1;
            self.at[o] ^= c as u32;
            self.doubled -= (self.uses[o] == 1) as usize;
            self.filled -= 1;
        }
        if v != 0 {
            self.uses[v] += 1;
            self.at[v] ^= c as u32;
            self.doubled += (self.uses[v] == 2) as usize;
            self.filled += 1;
        }
        self.val[c] = new;
        self.links += joined(self);
        old
    }

    /// Enter the typed number, if any, and then select `to`.
    fn commit(&mut self, to: usize) -> Act<Mv> {
        if let (Some(v), Some(s)) = (self.typed.take(), self.sel)
            && self.val[s] != v
        {
            self.next_sel = Some(to);
            return Act::Move(Mv::Set(s as u32, v));
        }
        self.sel = Some(to);
        Act::Redraw
    }

    /// Write the number after the selected one into the empty neighbour `c`.
    fn extend(&mut self, c: usize) -> Option<Act<Mv>> {
        let s = self.sel?;
        let next = self.val[s] as usize + 1;
        if next == 1
            || next > self.val.len()
            || self.val[c] != 0
            || self.uses[next] != 0
            || !adjacent(self.w, self.king, s, c)
        {
            return None;
        }
        self.next_sel = Some(c);
        Some(Act::Move(Mv::Set(c as u32, next as u32)))
    }

    fn key(&mut self, k: u32) -> Act<Mv> {
        let Some(s) = self.sel else {
            if (key::LEFT..=key::DOWN).contains(&k) {
                self.sel = Some(0);
                return Act::Redraw;
            }
            return Act::None;
        };
        let (x, y) = (s % self.w, s / self.w);
        match k {
            key::LEFT => self.commit(y * self.w + x.saturating_sub(1)),
            key::RIGHT => self.commit(y * self.w + (x + 1).min(self.w - 1)),
            key::UP => self.commit(y.saturating_sub(1) * self.w + x),
            key::DOWN => self.commit((y + 1).min(self.h - 1) * self.w + x),
            key::ENTER if self.typed.is_some() => self.commit(s),
            _ if self.given[s] => Act::None,
            key::BACKSPACE => match self.typed.unwrap_or(self.val[s]) {
                0 if self.typed.is_none() => Act::None,
                v => {
                    self.typed = Some(v / 10);
                    Act::Redraw
                }
            },
            _ => {
                let Some(d) = char::from_u32(k).and_then(|c| c.to_digit(10)) else { return Act::None };
                let longer = self.typed.unwrap_or(0) as usize * 10 + d as usize;
                let v = if longer <= self.val.len() { longer } else { d as usize };
                if v == 0 {
                    return Act::None;
                }
                self.typed = Some(v as u32);
                Act::Redraw
            }
        }
    }
}

impl Rules for PathGame {
    type Move = Mv;

    /// The other cell with its number; of three or more each is on its own.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let i = y * w + x;
        if x >= w || y >= h || !(self.val[i] != 0 && self.uses[self.val[i] as usize] == 2) {
            return Vec::new();
        }
        let cells = std::iter::once(self.at[self.val[i] as usize] as usize ^ i);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let i = self.sel?;
        let (x, y) = ((i % self.w) as f32, (i / self.w) as f32);
        Some([x, y, x + 1.0, y + 1.0])
    }

    /// A single tool, so that choosing it (the client and the harness do on a
    /// restart) drops the selection, which is not part of any move.
    fn tools(&self) -> Vec<Tool> {
        vec![Tool { label: "Number".into(), color: None }]
    }

    fn set_tool(&mut self, _tool: usize) {
        self.sel = None;
        self.typed = None;
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(c) = cell_at(x, y, self.w, self.h) else { return Act::None };
                if button == Button::Middle {
                    return Act::None;
                }
                if self.typed.is_some() && self.sel != Some(c) {
                    return self.commit(c);
                }
                if button == Button::Right {
                    self.typed = None;
                    if !self.given[c] && self.val[c] != 0 {
                        self.next_sel = Some(c);
                        return Act::Move(Mv::Set(c as u32, 0));
                    }
                } else if let Some(act) = self.extend(c) {
                    return act;
                }
                self.sel = Some(c);
                Act::Redraw
            }
            Input::Drag { x, y, button: Button::Left } => {
                let Some(c) = cell_at(x, y, self.w, self.h) else { return Act::None };
                self.extend(c).unwrap_or(Act::None)
            }
            Input::Key(k) => self.key(k),
            _ => Act::None,
        }
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let Mv::Set(i, v) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        Some(match v {
            0 => format!("{} cleared", at(i as usize)),
            _ => format!("{} = {v}", at(i as usize)),
        })
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        self.typed = None;
        self.sel = self.next_sel.take();
        match mv {
            Mv::Set(c, v) => Mv::Set(c, self.set(c as usize, v)),
            Mv::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                Mv::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        let n = self.val.len();
        self.filled == n && self.doubled == 0 && self.links == n - 1
    }

    fn solve_move(&self) -> Mv {
        Mv::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<Mv>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| Mv::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let n = self.val.len();
        // Every number counts once, however often it is written.
        let extra: usize =
            if self.doubled == 0 { 0 } else { self.uses.iter().map(|&u| (u as usize).saturating_sub(1)).sum() };
        let mut s = format!("{} of {} numbers placed.", self.filled - extra, n);
        if self.doubled > 0 {
            s.push_str(&format!(" {} used more than once.", self.doubled));
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let digits = w.checked_mul(h).map_or(1, |n| n.ilog10() + 1);
        let size = (0.82 / (digits as f32 * 0.6)).min(0.5);
        let text = s == 1 && v.scale >= 9.0 && size * v.scale >= 5.0;
        let fill = |i: usize| {
            if text {
                if self.sel == Some(i) {
                    t.accent_bg
                } else if self.val[i] != 0 && self.uses[self.val[i] as usize] > 1 {
                    t.err_bg
                } else if self.given[i] {
                    t.given
                } else {
                    t.cell
                }
            } else if self.val[i] == 0 {
                t.cell
            } else if self.given[i] {
                t.ink_soft
            } else {
                t.accent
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
        c.grid(v, t, w, h, 0, 0);
        if !text {
            return;
        }
        // The path: each pair is drawn from its upper or left cell, so look one
        // cell beyond the view.
        for y in y0.saturating_sub(1)..(y1 + 1).min(h) {
            for x in x0.saturating_sub(1)..(x1 + 1).min(w) {
                let a = self.val[y * w + x];
                if a == 0 {
                    continue;
                }
                for &(dx, dy) in &[(1isize, 0isize), (0, 1), (1, 1), (-1, 1)][..dirs(self.king) / 2] {
                    let (nx, ny) = (x as isize + dx, y as isize + dy);
                    if nx < 0 || nx >= w as isize || ny >= h as isize {
                        continue;
                    }
                    let b = self.val[ny as usize * w + nx as usize];
                    if b != 0 && a.abs_diff(b) == 1 {
                        let (ax, ay) = (x as f32 + 0.5, y as f32 + 0.5);
                        c.line(ax, ay, nx as f32 + 0.5, ny as f32 + 0.5, 0.12, t.ink_soft);
                    }
                }
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let typed = self.typed.filter(|_| self.sel == Some(i));
                let n = typed.unwrap_or(self.val[i]);
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if n != 0 {
                    // A bead in the cell's colour keeps the number clear of the path.
                    c.disc(cx, cy, 0.34, fill(i));
                    let colour = if typed.is_none() && self.uses[n as usize] > 1 {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.num(cx, cy, size, colour, n as u64);
                }
                if self.sel == Some(i) {
                    c.ring(cx, cy, 0.42, 0.06, t.accent);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(w: usize, h: usize, mode: &str, seed: &str) -> (Box<dyn Game>, PathGame) {
        let params = format!("w={w},h={h},mode={mode}");
        let desc = crate::generate("numberpath", &params, seed).unwrap();
        (crate::load("numberpath", &desc).unwrap(), parse(&desc).unwrap())
    }

    fn check_path(w: usize, h: usize, king: bool, path: &[u32]) {
        assert_eq!(path.len(), w * h);
        let mut seen = vec![false; w * h];
        for &c in path {
            assert!(!std::mem::replace(&mut seen[c as usize], true));
        }
        assert!(path.windows(2).all(|p| adjacent(w, king, p[0] as usize, p[1] as usize)));
    }

    #[test]
    fn paths_visit_every_cell() {
        let mut rng = Rng::new(1);
        for (w, h) in [(3, 3), (7, 5), (3, 600), (600, 3), (41, 39), (45, 45), (101, 37), (600, 400)] {
            for king in [true, false] {
                let path = random_path(w, h, king, &mut rng);
                check_path(w, h, king, &path);
                if w * h > WHOLE_LIMIT {
                    assert!(threaded_path(w, h, king, &mut rng).is_some(), "{w}x{h}");
                }
            }
        }
    }

    /// Plain backtracking: the number of paths that agree with the givens, up to 2.
    fn brute(g: &PathGame) -> usize {
        fn go(g: &PathGame, at: &[u32], used: &mut [bool], c: usize, k: usize) -> usize {
            let n = g.val.len();
            if k == n {
                return 1;
            }
            let mut found = 0;
            for d in 0..n {
                if found < 2
                    && !used[d]
                    && adjacent(g.w, g.king, c, d)
                    && (at[k + 1] == u32::MAX || at[k + 1] == d as u32)
                    && (g.val[d] == 0 || g.val[d] as usize == k + 1)
                {
                    used[d] = true;
                    found += go(g, at, used, d, k + 1);
                    used[d] = false;
                }
            }
            found
        }
        let mut at = vec![u32::MAX; g.val.len() + 1];
        for (c, &v) in g.val.iter().enumerate() {
            if v != 0 {
                at[v as usize] = c as u32;
            }
        }
        let first = at[1] as usize;
        let mut used = vec![false; g.val.len()];
        used[first] = true;
        go(g, &at, &mut used, first, 1)
    }

    #[test]
    fn small_boards_have_one_solution() {
        for mode in ["king", "rook"] {
            for (w, h) in [(3, 3), (4, 4), (5, 4), (5, 5), (6, 6)] {
                for seed in ["a", "b", "c", "d"] {
                    let (_, g) = game(w, h, mode, seed);
                    assert_eq!(brute(&g), 1, "{w}x{h} {mode} {seed}");
                }
            }
        }
    }

    fn click(game: &mut dyn Game, w: usize, c: usize, button: Button) {
        let (x, y) = ((c % w) as f32 + 0.5, (c / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    fn type_number(game: &mut dyn Game, n: u32) {
        for d in n.to_string().bytes() {
            game.input(&Input::Key(d as u32));
        }
        game.input(&Input::Key(key::ENTER));
    }

    #[test]
    fn typing_the_solution_wins() {
        for mode in ["king", "rook"] {
            let (mut play, g) = game(8, 7, mode, "type");
            for c in (0..g.val.len()).filter(|&c| !g.given[c]) {
                assert!(!play.solved());
                // Backspace away whatever the click itself wrote.
                click(&mut *play, g.w, c, Button::Left);
                for _ in 0..3 {
                    play.input(&Input::Key(key::BACKSPACE));
                }
                type_number(&mut *play, g.sol[c]);
            }
            assert!(play.solved());
            assert!(play.status().starts_with("56 of 56"), "{}", play.status());
        }
    }

    #[test]
    fn clicking_along_the_path_wins() {
        let (mut play, g) = game(50, 40, "king", "walk");
        let mut path = vec![0; g.val.len()];
        for (c, &v) in g.sol.iter().enumerate() {
            path[v as usize - 1] = c;
        }
        for &c in &path {
            // A given is selected; the cell after it gets the next number.
            click(&mut *play, g.w, c, Button::Left);
        }
        assert!(play.solved(), "{}", play.status());
        click(&mut *play, g.w, path[1], Button::Right);
        assert!(!play.solved() || g.given[path[1]]);
    }

    #[test]
    fn repeats_and_links_are_counted() {
        let (_, mut g) = game(6, 6, "rook", "count");
        let mut rng = Rng::new(3);
        for _ in 0..3000 {
            let c = rng.below(36);
            let v = if rng.below(2) == 0 { g.sol[c] } else { rng.below(8) as u32 };
            g.set(c, v);
            let now = (g.filled, g.doubled, g.links, g.uses.clone(), g.at.clone());
            g.recount();
            assert!(now == (g.filled, g.doubled, g.links, g.uses.clone(), g.at.clone()));
        }
    }

    #[test]
    fn large_boards_generate() {
        let (mut play, g) = game(600, 400, "rook", "big");
        assert!(!play.solved());
        assert!(play.solve() && play.solved());
        assert!(g.given.iter().filter(|&&g| g).count() < 100_000);
    }

    #[test]
    fn boards_without_the_setting_are_as_before() {
        let before: [(usize, usize, &str, &str, u64); 32] = [
            (3, 3, "king", "a", 0xd0b1d9ab2300c3ae),
            (3, 3, "king", "b", 0x5703968118335e49),
            (3, 3, "rook", "a", 0x88deff63c3411f23),
            (3, 3, "rook", "b", 0xc2e30f560a737332),
            (6, 6, "king", "a", 0x804c36bdd23d0213),
            (6, 6, "king", "b", 0xe4e94efd7cdb5a9f),
            (6, 6, "rook", "a", 0x6c9032e9bdcdef2c),
            (6, 6, "rook", "b", 0x6f50ff3e639e4aab),
            (10, 10, "king", "a", 0x4583b1112fbcccb9),
            (10, 10, "king", "b", 0xff426e03dd3f5b93),
            (10, 10, "rook", "a", 0x0e4be75a57c3fecf),
            (10, 10, "rook", "b", 0xa1faa7157386b8f9),
            (20, 20, "king", "a", 0x7c9176c17401d472),
            (20, 20, "king", "b", 0x6e1f6dad79f7a33f),
            (20, 20, "rook", "a", 0x95e6a05444843adb),
            (20, 20, "rook", "b", 0x831d6de731a5f8c6),
            (21, 20, "king", "a", 0xdcee6d59b4248f8c),
            (21, 20, "king", "b", 0xe216a59ec8a5dc4b),
            (21, 20, "rook", "a", 0x4943c4c18176d20e),
            (21, 20, "rook", "b", 0x8630813484ffcc1d),
            (40, 30, "king", "a", 0x464eb30c868105c4),
            (40, 30, "king", "b", 0x9aa4739e74139187),
            (40, 30, "rook", "a", 0x78e61ddfbc03864e),
            (40, 30, "rook", "b", 0xc3bf4a2c665ddc2d),
            (60, 45, "king", "a", 0xa976a0e930563f77),
            (60, 45, "king", "b", 0x8850e2fbeb927124),
            (60, 45, "rook", "a", 0x9a72844b458aff05),
            (60, 45, "rook", "b", 0xc13d443f9e6fa536),
            (200, 150, "king", "a", 0x1c195da4b6a9725c),
            (200, 150, "king", "b", 0xb715788a01569ad0),
            (200, 150, "rook", "a", 0x7e594117d9a6f845),
            (200, 150, "rook", "b", 0x63f046aaebb93a71),
        ];
        for (w, h, mode, seed, hash) in before {
            for params in [format!("w={w},h={h},mode={mode}"), format!("w={w},h={h},mode={mode},unique=off")] {
                let desc = crate::generate("numberpath", &params, seed).unwrap();
                let x = desc.iter().fold(0xcbf29ce484222325u64, |x, &b| (x ^ b as u64).wrapping_mul(0x100000001b3));
                assert_eq!(x, hash, "{params} {seed}");
            }
        }
    }

    fn unique(w: usize, h: usize, mode: &str, seed: &str) -> PathGame {
        parse(&crate::generate("numberpath", &format!("w={w},h={h},mode={mode},unique=on"), seed).unwrap()).unwrap()
    }

    fn path_of(g: &PathGame) -> Vec<u32> {
        let mut path = vec![0; g.sol.len()];
        for (c, &v) in g.sol.iter().enumerate() {
            path[v as usize - 1] = c as u32;
        }
        path
    }

    #[test]
    fn the_local_prover_leaves_one_solution() {
        let mut rng = Rng::new(5);
        for king in [true, false] {
            for (w, h) in [(3, 3), (4, 4), (5, 4), (3, 7), (6, 6), (8, 7)] {
                for seed in 0..60 {
                    let path = random_path(w, h, king, &mut rng);
                    let given = local_givens(w, h, king, &path, &mut rng);
                    let mut sol = vec![0; w * h];
                    for (k, &c) in path.iter().enumerate() {
                        sol[c as usize] = k as u32 + 1;
                    }
                    let shown = sol.iter().map(|&v| given[v as usize - 1]).collect();
                    let g = PathGame::new(w, h, king, sol, shown);
                    assert_eq!(brute(&g), 1, "{w}x{h} {king} {seed}");
                }
            }
        }
    }

    #[test]
    fn unique_boards_above_the_old_limit_are_proven() {
        for mode in ["king", "rook"] {
            for (w, h) in [(21, 20), (40, 30), (3, 600), (200, 150)] {
                let g = unique(w, h, mode, "proof");
                let given: Vec<bool> = {
                    let mut given = vec![false; w * h];
                    for (c, &v) in g.sol.iter().enumerate() {
                        given[v as usize - 1] = g.given[c];
                    }
                    given
                };
                assert!(Prover::new(w, h, g.king, &path_of(&g), &given).proves(), "{w}x{h} {mode}");
                let shown = g.given.iter().filter(|&&g| g).count();
                assert!(shown * 5 < w * h * 3, "{w}x{h} {mode}: {shown} given");
            }
        }
    }
}
