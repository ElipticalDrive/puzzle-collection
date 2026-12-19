//! Norinori: shade two cells in every region so that the shaded cells form
//! dominoes that do not touch each other by a side.
//!
//! Generation works backwards from the answer:
//! 1. Drop dominoes at random, never letting two touch, until about a third
//!    of the grid is shaded or no room is left.
//! 2. Make a core for every region, holding exactly two shaded cells: either
//!    one whole domino, or halves of different dominoes joined by a short
//!    path (closing a ring of 2 or 3 dominoes, so no half is left over).
//! 3. Grow the cores over the remaining cells.
//! 4. Up to [`PROOF_LIMIT`] cells ([`NARROW_LIMIT`] if a side is under 8),
//!    reshape regions until the rules with one step of lookahead settle
//!    every cell, which proves the answer unique. A reshaping hands blank
//!    cells to a neighbouring region, or merges two regions and cuts them
//!    apart again, and is kept unless it leaves more cells undecided.
//!
//! Larger boards are not proven unique; winning is always judged by the
//! rules, so any valid answer counts.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Norinori;

const MIN_SIDE: usize = 4;
const MAX_SIDE: usize = 2000;
/// Boards of up to this many cells are proven to have one solution.
const PROOF_LIMIT: usize = 500;
/// The same for boards with a side under 8, where proofs come much harder.
const NARROW_LIMIT: usize = 200;
/// Boards tried before settling for one that is not proven unique.
const ATTEMPTS: usize = 500;
const NONE: u32 = u32::MAX;
/// A cell set aside while a ring of regions is being built.
const HELD: u32 = u32::MAX - 1;

static SPEC: [ParamSpec; 2] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 8),
];

/// The side neighbours of cell `i` and how many there are.
fn around(w: usize, h: usize, i: usize) -> ([usize; 4], usize) {
    let (x, y) = (i % w, i / w);
    let mut out = [0; 4];
    let mut n = 0;
    if x > 0 {
        out[n] = i - 1;
        n += 1;
    }
    if x + 1 < w {
        out[n] = i + 1;
        n += 1;
    }
    if y > 0 {
        out[n] = i - w;
        n += 1;
    }
    if y + 1 < h {
        out[n] = i + w;
        n += 1;
    }
    (out, n)
}

impl Puzzle for Norinori {
    fn id(&self) -> &'static str {
        "norinori"
    }
    fn name(&self) -> &'static str {
        "Norinori"
    }
    fn blurb(&self) -> &'static str {
        "Shade two cells in every region so that the shaded cells form separate dominoes."
    }
    fn help(&self) -> &'static str {
        "Shade exactly two cells in every outlined region, so that every shaded cell has exactly one shaded \
         side neighbour. A domino may cross a region border. Click to shade or clear a cell, right-click to \
         mark it with a dot; drag to repeat. \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. Boards of up to 500 cells (200 if a side \
         is under 8) have exactly one solution; on larger boards any answer that keeps the rules wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6"),
            ("8×8", "w=8,h=8"),
            ("10×10", "w=10,h=10"),
            ("15×12", "w=15,h=12"),
            ("25×20", "w=25,h=20"),
            ("100×70", "w=100,h=70"),
            ("1000×700", "w=1000,h=700"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let board = build(w, h, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(board.regions as u64);
        // Region ids, run-length encoded in row-major order.
        let mut i = 0;
        while i < w * h {
            let mut j = i + 1;
            while j < w * h && board.reg[j] == board.reg[i] {
                j += 1;
            }
            out.var(board.reg[i] as u64);
            out.var((j - i) as u64);
            i = j;
        }
        for chunk in board.sol.chunks(8) {
            out.u8(chunk.iter().enumerate().fold(0, |b, (k, &s)| b | (s as u8) << k));
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let corrupt = || String::from("puzzle description is corrupt");
        let mut r = Reader::new(desc);
        let w = r.range(MIN_SIDE, MAX_SIDE)?;
        let h = r.range(MIN_SIDE, MAX_SIDE)?;
        let n = r.range(1, w * h / 2)?;
        let mut reg = Vec::with_capacity(w * h);
        while reg.len() < w * h {
            let id = r.range(0, n - 1)? as u32;
            let run = r.range(1, w * h - reg.len())?;
            reg.resize(reg.len() + run, id);
        }
        let bytes = r.take((w * h).div_ceil(8))?;
        let sol: Vec<bool> = (0..w * h).map(|i| bytes[i / 8] >> (i % 8) & 1 != 0).collect();
        let mut game = NoriGame::new(w, h, n, reg, sol);
        // The stored answer must be one, or "Solve" would not solve.
        let answer = game.answer();
        game.set_all(answer);
        if !game.solved() {
            return Err(corrupt());
        }
        game.set_all(vec![EMPTY; w * h]);
        Ok(Session::boxed(game))
    }
}

struct Board {
    reg: Vec<u32>,
    regions: usize,
    sol: Vec<bool>,
}

fn build(w: usize, h: usize, rng: &mut Rng) -> Board {
    let prove = proven(w, h);
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut board = lay_out(w, h, rng);
        if !prove || attempt >= ATTEMPTS || make_unique(w, h, &mut board, rng) {
            return board;
        }
    }
}

/// Whether a board of this size is promised to have one solution.
fn proven(w: usize, h: usize) -> bool {
    w * h <= if w.min(h) < 8 { NARROW_LIMIT } else { PROOF_LIMIT }
}

/// Dominoes, region cores and grown regions: a valid board, not yet proven.
fn lay_out(w: usize, h: usize, rng: &mut Rng) -> Board {
    let n = w * h;
    let mut sol = vec![false; n];
    // The other half of each shaded cell.
    let mut mate = vec![NONE; n];
    let mut spots: Vec<u32> = (0..2 * n as u32).collect();
    rng.shuffle(&mut spots);
    let mut halves: Vec<u32> = Vec::new();
    // About a quarter of the cells hold a domino end, or a little more.
    let target = (n * 9 / 40).max(2);
    for &s in &spots {
        if halves.len() == target {
            break;
        }
        let (a, down) = (s as usize / 2, s % 2 == 1);
        if (down && a / w + 1 == h) || (!down && a % w + 1 == w) {
            continue;
        }
        let b = a + if down { w } else { 1 };
        let clear = |c: usize| {
            let (nb, m) = around(w, h, c);
            !sol[c] && nb[..m].iter().all(|&d| !sol[d])
        };
        if clear(a) && clear(b) {
            sol[a] = true;
            sol[b] = true;
            mate[a] = b as u32;
            mate[b] = a as u32;
            halves.push(a as u32);
        }
    }

    let mut reg = vec![NONE; n];
    let mut regions = 0u32;
    let mut paths = Paths { seen: vec![0; n], from: vec![NONE; n], queue: Vec::new(), stamp: 0 };
    // `halves` is already in random order, as the spots were.
    for &a in &halves {
        let a = a as usize;
        if reg[a] != NONE {
            continue;
        }
        let b = mate[a] as usize;
        if reg[b] == NONE && rng.below(2) == 0 {
            // A ring of dominoes: each region takes one half of two of them.
            let len = 2 + rng.below(2) as u32;
            let mut claimed = vec![a];
            // `a` is held back for the last region, which closes the ring.
            reg[a] = HELD;
            let mut cur = b;
            let mut ok = true;
            for k in 0..len {
                reg[cur] = regions + k;
                claimed.push(cur);
                let end = if k + 1 < len {
                    // A half whose whole domino is still unused.
                    let open = |c: usize, reg: &[u32]| sol[c] && reg[c] == NONE && reg[mate[c] as usize] == NONE;
                    paths.join(w, h, cur, &sol, &mut reg, &mut claimed, open)
                } else {
                    paths.join(w, h, cur, &sol, &mut reg, &mut claimed, |c, _| c == a)
                };
                let Some(end) = end else {
                    ok = false;
                    break;
                };
                cur = mate[end] as usize;
            }
            if ok {
                regions += len;
                continue;
            }
            for c in claimed {
                reg[c] = NONE;
            }
        }
        if reg[b] == NONE {
            reg[a] = regions;
            reg[b] = regions;
            regions += 1;
        }
    }

    // Grow the cores over the rest.
    let mut frontier: Vec<u32> = (0..n as u32).filter(|&i| reg[i as usize] != NONE).collect();
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let (nb, m) = around(w, h, i);
        let mut free = [0; 4];
        let mut k = 0;
        for &c in &nb[..m] {
            if reg[c] == NONE {
                free[k] = c;
                k += 1;
            }
        }
        if k == 0 {
            frontier.swap_remove(f);
            continue;
        }
        let c = free[rng.below(k)];
        reg[c] = reg[i];
        frontier.push(c as u32);
    }
    Board { reg, regions: regions as usize, sol }
}

/// Scratch space for short paths through blank, unclaimed cells.
struct Paths {
    seen: Vec<u32>,
    from: Vec<u32>,
    queue: Vec<(u32, u8)>,
    stamp: u32,
}

impl Paths {
    /// Connect `start` to the nearest cell accepted by `goal`, at most a few
    /// steps away, giving the path and the goal the region of `start`.
    #[allow(clippy::too_many_arguments)]
    fn join(
        &mut self,
        w: usize,
        h: usize,
        start: usize,
        sol: &[bool],
        reg: &mut [u32],
        claimed: &mut Vec<usize>,
        goal: impl Fn(usize, &[u32]) -> bool,
    ) -> Option<usize> {
        const REACH: u8 = 4;
        self.stamp += 1;
        self.seen[start] = self.stamp;
        self.queue.clear();
        self.queue.push((start as u32, 0));
        let mut head = 0;
        while head < self.queue.len() {
            let (i, d) = self.queue[head];
            head += 1;
            let (nb, m) = around(w, h, i as usize);
            for &c in &nb[..m] {
                if self.seen[c] == self.stamp {
                    continue;
                }
                self.seen[c] = self.stamp;
                if goal(c, reg) {
                    let id = reg[start];
                    reg[c] = id;
                    claimed.push(c);
                    let mut p = i as usize;
                    while p != start {
                        reg[p] = id;
                        claimed.push(p);
                        p = self.from[p] as usize;
                    }
                    return Some(c);
                }
                if !sol[c] && reg[c] == NONE && d < REACH {
                    self.from[c] = i;
                    self.queue.push((c as u32, d + 1));
                }
            }
        }
        None
    }
}

/// Reshape regions until deduction alone settles every cell, which proves
/// that the intended answer is the only one. A reshaping is kept unless it
/// leaves more cells open than before. False if the board is given up.
fn make_unique(w: usize, h: usize, board: &mut Board, rng: &mut Rng) -> bool {
    let n = w * h;
    let mut open = Solver::new(w, h, &board.reg, board.regions).deduce();
    let mut idle = 0;
    while !open.is_empty() && idle < 3 * n {
        let mut c = open[rng.below(open.len())];
        if board.sol[c] || rng.below(3) == 0 {
            let (nb, m) = around(w, h, c);
            c = nb[rng.below(m)];
        }
        let mut reg = board.reg.clone();
        let moved = if rng.below(5) < 4 {
            redivide(w, h, &mut reg, &board.sol, c, rng)
        } else {
            !board.sol[c] && give_away(w, h, &mut reg, &board.sol, c, rng)
        };
        if !moved {
            idle += 1;
            continue;
        }
        let next = Solver::new(w, h, &reg, board.regions).deduce();
        if next.len() > open.len() {
            idle += 1;
            continue;
        }
        idle = if next.len() < open.len() { 0 } else { idle + 1 };
        board.reg = reg;
        open = next;
    }
    open.is_empty()
}

/// Move the blank cell `c` into another region, along with the blank cells
/// linking it to that region and any this would cut off. False if its region
/// cannot spare them.
fn give_away(w: usize, h: usize, reg: &mut [u32], sol: &[bool], c: usize, rng: &mut Rng) -> bool {
    let own = reg[c];
    // Breadth-first from `c` through blank cells of its region to a border.
    let mut queue = vec![(c, usize::MAX)];
    let mut head = 0;
    let (end, to) = loop {
        let Some(&(i, _)) = queue.get(head) else { return false };
        let (nb, m) = around(w, h, i);
        let others: Vec<u32> = nb[..m].iter().map(|&d| reg[d]).filter(|&r| r != own).collect();
        if !others.is_empty() {
            break (head, others[rng.below(others.len())]);
        }
        for &d in &nb[..m] {
            if !sol[d] && queue.iter().all(|&(q, _)| q != d) {
                queue.push((d, head));
            }
        }
        head += 1;
    };
    let mut moved = Vec::new();
    let mut at = end;
    while at != usize::MAX {
        moved.push(queue[at].0);
        at = queue[at].1;
    }
    for &i in &moved {
        reg[i] = to;
    }
    // What is left must be one piece holding both shaded cells; other pieces
    // hang on the path and move with it.
    let mut pieces: Vec<Vec<usize>> = Vec::new();
    for &i in &moved {
        let (nb, m) = around(w, h, i);
        for &d in &nb[..m] {
            if reg[d] != own || pieces.iter().any(|p| p.contains(&d)) {
                continue;
            }
            let mut piece = vec![d];
            let mut next = 0;
            while next < piece.len() {
                let (nb, m) = around(w, h, piece[next]);
                for &e in &nb[..m] {
                    if reg[e] == own && !piece.contains(&e) {
                        piece.push(e);
                    }
                }
                next += 1;
            }
            pieces.push(piece);
        }
    }
    let shaded = |p: &Vec<usize>| p.iter().filter(|&&i| sol[i]).count();
    if pieces.iter().map(shaded).max() != Some(2) {
        for &i in &moved {
            reg[i] = own;
        }
        return false;
    }
    for p in pieces.iter().filter(|p| shaded(p) == 0) {
        for &i in p {
            reg[i] = to;
        }
    }
    true
}

/// Merge the region of `c` with a neighbouring one and cut the two apart
/// differently. False if the chosen cut does not work out.
fn redivide(w: usize, h: usize, reg: &mut [u32], sol: &[bool], c: usize, rng: &mut Rng) -> bool {
    let a = reg[c];
    let mut border = Vec::new();
    let mut union = vec![c];
    let mut next = 0;
    while next < union.len() {
        let (nb, m) = around(w, h, union[next]);
        for &d in &nb[..m] {
            if reg[d] != a {
                border.push(reg[d]);
            } else if !union.contains(&d) {
                union.push(d);
            }
        }
        next += 1;
    }
    if border.is_empty() {
        return false;
    }
    let b = border[rng.below(border.len())];
    let old = reg.to_vec();
    next = 0;
    while next < union.len() {
        let (nb, m) = around(w, h, union[next]);
        for &d in &nb[..m] {
            if reg[d] == b && !union.contains(&d) {
                union.push(d);
            }
        }
        next += 1;
    }
    let mut four: Vec<usize> = union.iter().copied().filter(|&i| sol[i]).collect();
    rng.shuffle(&mut four);
    for &i in &union {
        reg[i] = NONE;
    }
    // Join each pair by a path, then grow both over what is left.
    let mut ok = true;
    for (id, pair) in [a, b].into_iter().zip(four.chunks(2)) {
        let mut from = vec![(pair[0], usize::MAX)];
        let mut head = 0;
        let found = loop {
            let Some(&(i, _)) = from.get(head) else { break false };
            if i == pair[1] {
                break true;
            }
            let (mut nb, m) = around(w, h, i);
            rng.shuffle(&mut nb[..m]);
            for &d in &nb[..m] {
                let free = reg[d] == NONE && (old[d] == a || old[d] == b) && (!sol[d] || d == pair[1]);
                if free && from.iter().all(|&(q, _)| q != d) {
                    from.push((d, head));
                }
            }
            head += 1;
        };
        if !found {
            ok = false;
            break;
        }
        while head != usize::MAX {
            reg[from[head].0] = id;
            head = from[head].1;
        }
    }
    if ok {
        let mut frontier: Vec<usize> = union.iter().copied().filter(|&i| reg[i] != NONE).collect();
        while !frontier.is_empty() {
            let f = rng.below(frontier.len());
            let i = frontier[f];
            let (nb, m) = around(w, h, i);
            let free: Vec<usize> =
                nb[..m].iter().copied().filter(|&d| reg[d] == NONE && (old[d] == a || old[d] == b)).collect();
            if free.is_empty() {
                frontier.swap_remove(f);
                continue;
            }
            let d = free[rng.below(free.len())];
            reg[d] = reg[i];
            frontier.push(d);
        }
    }
    if !ok || *reg == old[..] {
        reg.copy_from_slice(&old);
        return false;
    }
    true
}

const UNKNOWN: u8 = 0;
const SHADED: u8 = 1;
const BLANK: u8 = 2;

/// Deduction on a board, with one step of lookahead.
struct Solver {
    /// The neighbours of each cell, looked up once.
    nb: Vec<([usize; 4], usize)>,
    reg: Vec<u32>,
    cells: Vec<Vec<usize>>,
    state: Vec<u8>,
    /// Shaded and undecided cells per region.
    shaded: Vec<u32>,
    open: Vec<u32>,
    trail: Vec<usize>,
    /// How much of the trail has been followed up.
    done: usize,
}

impl Solver {
    fn new(w: usize, h: usize, reg: &[u32], regions: usize) -> Solver {
        let mut cells = vec![Vec::new(); regions];
        for (i, &r) in reg.iter().enumerate() {
            cells[r as usize].push(i);
        }
        let open = cells.iter().map(|c| c.len() as u32).collect();
        Solver {
            nb: (0..w * h).map(|i| around(w, h, i)).collect(),
            reg: reg.to_vec(),
            cells,
            state: vec![UNKNOWN; w * h],
            shaded: vec![0; regions],
            open,
            trail: Vec::new(),
            done: 0,
        }
    }

    fn assign(&mut self, i: usize, v: u8) -> bool {
        if self.state[i] != UNKNOWN {
            return self.state[i] == v;
        }
        self.state[i] = v;
        let r = self.reg[i] as usize;
        self.open[r] -= 1;
        self.shaded[r] += (v == SHADED) as u32;
        self.trail.push(i);
        true
    }

    fn undo_to(&mut self, mark: usize) {
        while self.trail.len() > mark {
            let i = self.trail.pop().unwrap();
            let r = self.reg[i] as usize;
            self.open[r] += 1;
            self.shaded[r] -= (self.state[i] == SHADED) as u32;
            self.state[i] = UNKNOWN;
        }
        self.done = mark;
    }

    fn check_region(&mut self, r: usize) -> bool {
        let (s, o) = (self.shaded[r], self.open[r]);
        if s > 2 || s + o < 2 {
            return false;
        }
        if o > 0 && (s == 2 || s + o == 2) {
            let v = if s == 2 { BLANK } else { SHADED };
            for k in 0..self.cells[r].len() {
                let i = self.cells[r][k];
                if self.state[i] == UNKNOWN && !self.assign(i, v) {
                    return false;
                }
            }
        }
        true
    }

    /// How many neighbours of `i` are shaded and how many undecided.
    fn count(&self, i: usize) -> (usize, usize) {
        let (nb, m) = self.nb[i];
        nb[..m].iter().fold((0, 0), |(s, o), &c| {
            (s + (self.state[c] == SHADED) as usize, o + (self.state[c] == UNKNOWN) as usize)
        })
    }

    fn check_cell(&mut self, i: usize) -> bool {
        let (nb, m) = self.nb[i];
        match self.state[i] {
            SHADED => {
                let (s, o) = self.count(i);
                if s > 1 || s + o == 0 {
                    return false;
                }
                if o > 0 && (s == 1 || o == 1) {
                    let v = if s == 1 { BLANK } else { SHADED };
                    for &c in &nb[..m] {
                        if self.state[c] == UNKNOWN && !self.assign(c, v) {
                            return false;
                        }
                    }
                }
                true
            }
            UNKNOWN => {
                let (s, o) = self.count(i);
                let spoils = s >= 2
                    || s + o == 0
                    || (s == 1 && nb[..m].iter().any(|&c| self.state[c] == SHADED && self.count(c).0 > 0));
                !spoils || self.assign(i, BLANK)
            }
            _ => true,
        }
    }

    /// Follow up every new entry of the trail; false on a contradiction.
    fn propagate(&mut self) -> bool {
        while self.done < self.trail.len() {
            let i = self.trail[self.done];
            self.done += 1;
            if !self.check_region(self.reg[i] as usize) || !self.check_cell(i) {
                return false;
            }
            // A change reaches the rules of cells up to two steps away.
            let (nb, m) = self.nb[i];
            for &c in &nb[..m] {
                if !self.check_cell(c) {
                    return false;
                }
                // Only shading changes what cells two steps away may do.
                if self.state[i] != SHADED {
                    continue;
                }
                let (far, k) = self.nb[c];
                for &d in &far[..k] {
                    if d != i && !self.check_cell(d) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Try both values of every open cell and keep what cannot be otherwise.
    fn probe(&mut self) -> bool {
        loop {
            let before = self.trail.len();
            for i in 0..self.state.len() {
                for v in [SHADED, BLANK] {
                    if self.state[i] != UNKNOWN {
                        break;
                    }
                    let mark = self.trail.len();
                    let ok = self.assign(i, v) && self.propagate();
                    self.undo_to(mark);
                    if !(ok || self.assign(i, SHADED + BLANK - v) && self.propagate()) {
                        return false;
                    }
                }
            }
            if self.trail.len() == before {
                return true;
            }
        }
    }

    /// The cells that the rules and one step of lookahead leave undecided.
    fn deduce(mut self) -> Vec<usize> {
        let regions = 0..self.cells.len();
        let cells = 0..self.state.len();
        let ok = { regions }.all(|r| self.check_region(r))
            && { cells }.all(|i| self.check_cell(i))
            && self.propagate()
            && self.probe();
        (0..self.state.len()).filter(|&i| !ok || self.state[i] == UNKNOWN).collect()
    }
}

const EMPTY: u8 = 0;
const FILL: u8 = 1;
const DOT: u8 = 2;

struct NoriGame {
    w: usize,
    h: usize,
    reg: Vec<u32>,
    sol: Vec<bool>,
    val: Vec<u8>,
    /// Shaded neighbours of each cell.
    near: Vec<u8>,
    /// Shaded cells of each region.
    count: Vec<u32>,
    /// Regions that do not hold exactly two shaded cells.
    wrong_regions: usize,
    /// Shaded cells without exactly one shaded neighbour.
    wrong_cells: usize,
    /// What the current drag changes, and into what.
    stroke: (u8, u8),
    cursor: Cursor,
}

enum NoriMove {
    Set(usize, u8),
    All(Vec<u8>),
}

impl NoriGame {
    fn new(w: usize, h: usize, n: usize, reg: Vec<u32>, sol: Vec<bool>) -> NoriGame {
        NoriGame {
            w,
            h,
            reg,
            sol,
            val: vec![EMPTY; w * h],
            near: vec![0; w * h],
            count: vec![0; n],
            wrong_regions: n,
            wrong_cells: 0,
            stroke: (EMPTY, EMPTY),
            cursor: Cursor::new(w, h),
        }
    }

    fn answer(&self) -> Vec<u8> {
        self.sol.iter().map(|&s| if s { FILL } else { EMPTY }).collect()
    }

    fn lonely_or_crowded(&self, i: usize) -> bool {
        self.val[i] == FILL && self.near[i] != 1
    }

    fn set(&mut self, i: usize, v: u8) {
        let (was, is) = (self.val[i] == FILL, v == FILL);
        if was == is {
            self.val[i] = v;
            return;
        }
        let (nb, m) = around(self.w, self.h, i);
        let touched = || nb[..m].iter().copied().chain([i]);
        self.wrong_cells -= touched().filter(|&c| self.lonely_or_crowded(c)).count();
        let r = self.reg[i] as usize;
        self.wrong_regions -= (self.count[r] != 2) as usize;
        self.val[i] = v;
        for &c in &nb[..m] {
            if is {
                self.near[c] += 1;
            } else {
                self.near[c] -= 1;
            }
        }
        if is {
            self.count[r] += 1;
        } else {
            self.count[r] -= 1;
        }
        self.wrong_regions += (self.count[r] != 2) as usize;
        self.wrong_cells += touched().filter(|&c| self.lonely_or_crowded(c)).count();
    }

    fn set_all(&mut self, val: Vec<u8>) -> Vec<u8> {
        let old = std::mem::replace(&mut self.val, val);
        self.near.fill(0);
        self.count.fill(0);
        for i in 0..self.val.len() {
            if self.val[i] == FILL {
                self.count[self.reg[i] as usize] += 1;
                let (nb, m) = around(self.w, self.h, i);
                for &c in &nb[..m] {
                    self.near[c] += 1;
                }
            }
        }
        self.wrong_regions = self.count.iter().filter(|&&n| n != 2).count();
        self.wrong_cells = (0..self.val.len()).filter(|&i| self.lonely_or_crowded(i)).count();
        old
    }

    fn click(&self, i: usize, button: Button) -> Act<NoriMove> {
        let mark = match button {
            Button::Left => FILL,
            Button::Right => DOT,
            Button::Middle => return Act::None,
        };
        Act::Move(NoriMove::Set(i, if self.val[i] == mark { EMPTY } else { mark }))
    }

    fn paint(&self, x: f32, y: f32) -> Act<NoriMove> {
        match cell_at(x, y, self.w, self.h) {
            Some(i) if self.val[i] == self.stroke.0 && self.stroke.0 != self.stroke.1 => {
                Act::Move(NoriMove::Set(i, self.stroke.1))
            }
            _ => Act::None,
        }
    }

    fn fill(&self, i: usize, t: &Theme) -> u32 {
        if self.val[i] != FILL {
            t.cell
        } else if self.near[i] >= 2 || self.count[self.reg[i] as usize] > 2 {
            t.err
        } else {
            t.accent
        }
    }
}

impl Rules for NoriGame {
    type Move = NoriMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<NoriMove> {
        match *input {
            Input::Down { x, y, button } => {
                self.stroke = (EMPTY, EMPTY);
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag repeats what the press did.
                if let Act::Move(NoriMove::Set(i, v)) = act {
                    self.stroke = (self.val[i], v);
                }
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, button } if button != Button::Middle => self.paint(x, y),
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &NoriMove) -> Option<String> {
        let NoriMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            FILL => "shaded",
            DOT => "dot",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i)))
    }

    fn apply(&mut self, mv: NoriMove) -> NoriMove {
        match mv {
            NoriMove::Set(i, v) => {
                let old = self.val[i];
                self.set(i, v);
                NoriMove::Set(i, old)
            }
            NoriMove::All(val) => NoriMove::All(self.set_all(val)),
        }
    }

    fn solved(&self) -> bool {
        self.wrong_regions == 0 && self.wrong_cells == 0
    }

    fn solve_move(&self) -> NoriMove {
        NoriMove::All(self.answer())
    }

    fn solve_steps(&self) -> Option<Vec<NoriMove>> {
        crate::game::cell_steps(&self.val, |i, s| crate::game::mark(self.sol[i], s, FILL, EMPTY), NoriMove::Set)
    }

    fn status(&self) -> String {
        let n = self.count.len();
        format!("{} of {} regions done.", n - self.wrong_regions, n)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        // Fills: one rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = self.fill(y * w + x, t);
                let start = x;
                x += s;
                while x < x1 && self.fill(y * w + x, t) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s > 1 || v.scale < 4.0 {
            c.frame(t, w, h);
            self.cursor.draw(v, t, c);
            return;
        }
        if v.scale >= 7.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    if self.val[y * w + x] == DOT {
                        c.disc(x as f32 + 0.5, y as f32 + 0.5, 0.11, t.ink_soft);
                    }
                }
            }
        }
        c.grid(v, t, w, h, 0, 0);
        let (width, e) = (0.08, 0.04);
        // Region borders, merged into runs along each grid line.
        for x in x0.max(1)..(x1 + 1).min(w) {
            let mut y = y0;
            while y < y1 {
                let start = y;
                while y < y1 && self.reg[y * w + x - 1] != self.reg[y * w + x] {
                    y += 1;
                }
                if y > start {
                    c.line(x as f32, start as f32 - e, x as f32, y as f32 + e, width, t.grid_bold);
                }
                y += 1;
            }
        }
        for y in y0.max(1)..(y1 + 1).min(h) {
            let mut x = x0;
            while x < x1 {
                let start = x;
                while x < x1 && self.reg[(y - 1) * w + x] != self.reg[y * w + x] {
                    x += 1;
                }
                if x > start {
                    c.line(start as f32 - e, y as f32, x as f32 + e, y as f32, width, t.grid_bold);
                }
                x += 1;
            }
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(w: usize, h: usize, seed: &str) -> Board {
        build(w, h, &mut Rng::from_text(seed))
    }

    fn obeys(w: usize, h: usize, reg: &[u32], regions: usize, sol: &[bool]) -> bool {
        let mut count = vec![0; regions];
        for i in 0..w * h {
            if sol[i] {
                count[reg[i] as usize] += 1;
                let (nb, m) = around(w, h, i);
                if nb[..m].iter().filter(|&&c| sol[c]).count() != 1 {
                    return false;
                }
            }
        }
        count.iter().all(|&n| n == 2)
    }

    fn connected(w: usize, h: usize, b: &Board) -> bool {
        let mut seen = vec![false; w * h];
        let mut pieces = 0;
        for s in 0..w * h {
            if seen[s] {
                continue;
            }
            pieces += 1;
            seen[s] = true;
            let mut stack = vec![s];
            while let Some(i) = stack.pop() {
                let (nb, m) = around(w, h, i);
                for &c in &nb[..m] {
                    if !seen[c] && b.reg[c] == b.reg[i] {
                        seen[c] = true;
                        stack.push(c);
                    }
                }
            }
        }
        pieces == b.regions
    }

    #[test]
    fn answers_keep_the_rules() {
        for (w, h) in [(4, 4), (8, 8), (4, 30), (60, 50)] {
            for seed in ["a", "b", "c"] {
                let b = board(w, h, seed);
                assert!(obeys(w, h, &b.reg, b.regions, &b.sol), "{w}x{h} {seed}");
                assert!(connected(w, h, &b), "{w}x{h} {seed}: region in pieces");
            }
        }
    }

    /// Every subset of the cells, checked against the rules.
    #[test]
    fn small_boards_have_one_solution() {
        for (w, h) in [(4, 4), (5, 4), (4, 5)] {
            for seed in 0..6 {
                let b = board(w, h, &seed.to_string());
                let found = (0u32..1 << (w * h))
                    .filter(|&bits| bits.count_ones() as usize == 2 * b.regions)
                    .filter(|&bits| {
                        let sol: Vec<bool> = (0..w * h).map(|i| bits >> i & 1 != 0).collect();
                        obeys(w, h, &b.reg, b.regions, &sol)
                    })
                    .count();
                assert_eq!(found, 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn presets_up_to_the_limit_are_proven() {
        for (w, h) in [(6, 6), (10, 10), (15, 12), (8, 25)] {
            for seed in ["a", "b"] {
                let b = board(w, h, seed);
                let proof = Solver::new(w, h, &b.reg, b.regions).deduce();
                assert!(proof.is_empty(), "{w}x{h} {seed}");
            }
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("norinori", "", "keys").unwrap();
        let mut game = crate::load("norinori", &desc).unwrap();
        let b = board(8, 8, "norinori/w=8,h=8/keys");
        game.input(&Input::Key(crate::key::RIGHT));
        let mut at = 0;
        for i in (0..64).filter(|&i| b.sol[i]) {
            assert!(!game.solved());
            crate::cursor::press_at(&mut *game, 8, &mut at, i, crate::key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn clicking_the_solution_wins() {
        let desc = crate::generate("norinori", "w=8,h=8", "click").unwrap();
        let mut game = crate::load("norinori", &desc).unwrap();
        let b = board(8, 8, "norinori/w=8,h=8/click");
        let cells: Vec<usize> = (0..64).filter(|&i| b.sol[i]).collect();
        let click = |game: &mut Box<dyn Game>, i: usize, button| {
            let (x, y) = ((i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5);
            game.input(&Input::Down { x, y, button });
            game.input(&Input::Up { x, y, button });
        };
        // Dots elsewhere do not matter.
        click(&mut game, (0..64).find(|&i| !b.sol[i]).unwrap(), Button::Right);
        for (k, &i) in cells.iter().enumerate() {
            assert!(!game.solved(), "after {k}");
            click(&mut game, i, Button::Left);
        }
        assert!(game.solved());
        assert_eq!(game.status(), format!("{0} of {0} regions done.", b.regions));
        click(&mut game, cells[0], Button::Left);
        assert!(!game.solved());
    }
}
