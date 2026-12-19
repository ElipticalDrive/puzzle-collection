//! Tapa: shade cells so that the shaded ones form one wall around the clues.
//!
//! Rules: all shaded cells are joined by sides; no 2×2 block is entirely
//! shaded; a clue's cell is not shaded, and its one to four numbers are the
//! lengths of the runs of shaded cells met on a walk round its (up to eight)
//! neighbours, in any order. Runs are apart by an unshaded cell; a lone 0
//! means that no neighbour is shaded.
//!
//! The eight neighbours are a ring of eight bits ([`AROUND`]), cells beyond
//! the edge counting as unshaded. [`Kinds`] lists for every clue the rings
//! that spell it, so one clue is worked out completely by looking at the
//! rings that agree with what is known: what all of them have is so.
//!
//! [`Solver`] decides cells by what its level allows. Easy: one clue at a
//! time, and 2×2 blocks. Normal: also that the wall is one piece: a cell
//! between two parts of it is shaded, a cell it cannot reach is not. Hard:
//! also a supposed cell, followed by the easy steps (and by seeing a part of
//! the wall closed in) for at most [`PROBE_CELLS`] cells to a contradiction.
//!
//! The generator grows a wall from one cell, taking cells beside it that fill
//! no 2×2 block and passing some over, and makes every other cell a clue.
//! That is always solved: such a clue's neighbours are all clues or shaded,
//! and each shaded cell has an unshaded one in every block it is in. Then
//! clues are taken away in batches, and those put back without which the
//! solver does not finish, so that its finishing proves the one answer. On
//! boards of up to [`SINGLY`] cells a batch is a single clue, and none is
//! left that could go.

use crate::cursor::{Cursor, Keyed};
use crate::game::cell_at;
use crate::work::tick;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};
use std::sync::LazyLock;

pub struct Tapa;

/// Boards of this side take 8 s to generate, of 700 more than 10.
const MAX_SIDE: usize = 600;
/// Clues are taken away one at a time up to this many cells.
const SINGLY: usize = 2500;
/// How many cells may follow from a supposed one.
const PROBE_CELLS: usize = 24;
/// How many cells are looked at to see a part of the wall closed in.
const CLOSED_CELLS: usize = 24;
/// One in this many cells is passed over while the wall grows.
const PASS_OVER: usize = 9;
/// Below this many pixels per cell the board is drawn without details.
const DETAIL_SCALE: f32 = 9.0;
/// The smallest text drawn, in pixels.
const TEXT_PIXELS: f32 = 5.0;

const EASY: i64 = 0;
const HARD: i64 = 2;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &["easy", "normal", "hard"], EASY),
];

impl Puzzle for Tapa {
    fn id(&self) -> &'static str {
        "tapa"
    }
    fn name(&self) -> &'static str {
        "Tapa"
    }
    fn blurb(&self) -> &'static str {
        "Shade one connected wall without a 2×2 block, so that each clue's numbers are the lengths of the shaded runs \
         around it."
    }
    fn help(&self) -> &'static str {
        "Walk round the up to eight cells that touch a clue, also at the corners: its numbers are the lengths of the \
         runs of shaded cells, in any order, with at least one unshaded cell between two runs (0: none is shaded). \
         All shaded cells must be joined by their sides, no 2×2 block may be all shaded, and clues are never shaded. \
         Every board has exactly one answer. Easy: looking at one clue or block at a time is enough. Normal: the wall \
         being one piece tells something too. Hard: now and then suppose a cell and see it fail nearby. Left-click a \
         cell to shade it or clear it, right-click (or press and hold) to mark it with a dot as surely unshaded; drag \
         to do the same to more cells. A clue fades when it is met and turns red when it can no longer be; full 2×2 \
         blocks are red, and so are the smaller parts of a wall that meets every clue but is not joined. Keys: the \
         arrows move a frame, Enter clicks its cell, X right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6,diff=easy"),
            ("8×8", "w=8,h=8,diff=easy"),
            ("8×8 normal", "w=8,h=8,diff=normal"),
            ("10×10 normal", "w=10,h=10,diff=normal"),
            ("10×10 hard", "w=10,h=10,diff=hard"),
            ("15×15 normal", "w=15,h=15,diff=normal"),
            ("20×20 hard", "w=20,h=20,diff=hard"),
            ("40×30 normal", "w=40,h=30,diff=normal"),
            ("100×100", "w=100,h=100,diff=easy"),
            ("300×300 normal", "w=300,h=300,diff=normal"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, diff) = (p.usize("w"), p.usize("h"), p.get("diff"));
        // A board should need its level; a small one may take a few tries.
        let mut tries = if diff == EASY { 0 } else { 4000 / (w * h) };
        loop {
            let sol = wall(w, h, rng);
            let shown = thin(w, h, diff, &sol, rng);
            if tries > 0 && solves(w, h, diff - 1, &sol, &shown) {
                tries -= 1;
                continue;
            }
            let mut out = Writer::new();
            out.var(w as u64);
            out.var(h as u64);
            out.bytes(&pack(&sol));
            out.bytes(&pack(&shown));
            return Ok(out.0);
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(TapaGame::parse(desc)?))
    }
}

fn pack(bits: &[bool]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().rev().fold(0, |byte, &b| byte << 1 | b as u8)).collect()
}

fn unpack(bytes: &[u8], n: usize) -> Vec<bool> {
    (0..n).map(|i| bytes[i / 8] >> (i % 8) & 1 == 1).collect()
}

// ------------------------------------------------------------------ rules

/// Steps from a cell to its neighbours, clockwise from the one above: the
/// order of the bits of a ring. The even ones share a side.
const AROUND: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

/// The neighbours of cell `i` that are on the board, with their ring bits.
fn around(w: usize, h: usize, i: usize) -> impl Iterator<Item = (usize, usize)> {
    let (x, y) = (i % w, i / w);
    AROUND.iter().enumerate().filter_map(move |(bit, &(dx, dy))| {
        let (x, y) = (x.checked_add_signed(dx)?, y.checked_add_signed(dy)?);
        (x < w && y < h).then_some((bit, y * w + x))
    })
}

/// The ring of those neighbours of cell `i` that `is` holds for.
fn ring(w: usize, h: usize, i: usize, is: impl Fn(usize) -> bool) -> u8 {
    around(w, h, i).filter(|&(_, c)| is(c)).fold(0, |m, (bit, _)| m | 1 << bit)
}

/// The lengths of the runs of set bits round a ring, ascending, 0s in front.
fn runs(ring: u8) -> [u8; 4] {
    let mut out = [0; 4];
    if ring == 255 {
        out[3] = 8;
        return out;
    }
    // From just after a clear bit on, no run is cut in two.
    let turned = ring.rotate_right(ring.trailing_ones() + 1);
    let mut k = 0;
    let mut before = false;
    for bit in 0..8 {
        let set = turned >> bit & 1 == 1;
        if set {
            out[k] += 1;
        } else if before {
            k += 1;
        }
        before = set;
    }
    out.sort_unstable();
    out
}

/// Every clue there is, by a number from 1 up.
struct Kinds {
    /// The clue a ring spells.
    of: [u8; 256],
    /// By clue: its numbers as [`runs`] gives them, and the rings that spell it.
    list: Vec<([u8; 4], Vec<u8>)>,
}

static KINDS: LazyLock<Kinds> = LazyLock::new(|| {
    let mut kinds = Kinds { of: [0; 256], list: vec![([0; 4], Vec::new())] };
    for ring in 0..=255u8 {
        let numbers = runs(ring);
        let known = kinds.list[1..].iter().position(|(n, _)| *n == numbers);
        let k = known.map_or(kinds.list.len(), |k| k + 1);
        if known.is_none() {
            kinds.list.push((numbers, Vec::new()));
        }
        kinds.list[k].1.push(ring);
        kinds.of[ring as usize] = k as u8;
    }
    kinds
});

impl Kinds {
    /// What clue `kind` says of a ring with the `sea` bits shaded and the
    /// `land` bits not: the bits that are shaded in every way to meet it, and
    /// those that are in some way. `None` if there is no way.
    fn look(&self, kind: u8, sea: u8, land: u8) -> Option<(u8, u8)> {
        let ways = self.list[kind as usize].1.iter().filter(|&&r| r & sea == sea && r & land == 0);
        ways.fold(None, |so_far, &r| {
            let (all, some) = so_far.unwrap_or((255, 0));
            Some((all & r, some | r))
        })
    }
}

/// The part of the wall each shaded cell is in, numbered from 1 (0: not
/// shaded), and how large each part is (entry 0 unused).
fn parts(w: usize, h: usize, shaded: impl Fn(usize) -> bool) -> (Vec<u32>, Vec<usize>) {
    let mut part = vec![0u32; w * h];
    let mut sizes = vec![0];
    let mut stack = Vec::new();
    for start in 0..w * h {
        if part[start] != 0 || !shaded(start) {
            continue;
        }
        let k = sizes.len() as u32;
        part[start] = k;
        stack.push(start);
        let mut size = 0;
        while let Some(i) = stack.pop() {
            size += 1;
            for (_, j) in around(w, h, i).filter(|(bit, _)| bit % 2 == 0) {
                if part[j] == 0 && shaded(j) {
                    part[j] = k;
                    stack.push(j);
                }
            }
        }
        sizes.push(size);
    }
    (part, sizes)
}

// ----------------------------------------------------------------- solver

const UNKNOWN: u8 = 0;
const SEA: u8 = 1;
const LAND: u8 = 2;

/// Decides cells from the clues. Its grid has a rim of unshaded cells, so
/// cell (x, y) is number (y + 1) * wide + x + 1 and no step leaves the grid.
struct Solver {
    level: i64,
    wide: usize,
    st: Vec<u8>,
    /// The clue in each cell, a number of [`Kinds`], or 0.
    clue: Vec<u8>,
    /// Steps to the neighbours, in the order of [`AROUND`].
    step: [isize; 8],
    /// Cells in the order they were decided; those from `head` on have not
    /// been followed yet, and cells near those from `doubted` on not doubted.
    trail: Vec<u32>,
    head: usize,
    doubted: usize,
    /// Cells undecided, and cells shaded.
    left: usize,
    shaded: usize,
    supposing: bool,
    /// Cells to suppose something of, each once (`waits`).
    doubt: Vec<u32>,
    waits: Vec<bool>,
    /// Kept for [`Solver::closed`] and [`Solver::one_piece`].
    flood: Vec<u32>,
    found: Vec<u32>,
    low: Vec<u32>,
    below: Vec<u32>,
    from: Vec<u32>,
    turn: Vec<u8>,
}

impl Solver {
    fn new(w: usize, h: usize, level: i64) -> Solver {
        let wide = w + 2;
        let n = wide * (h + 2);
        Solver {
            level,
            wide,
            st: vec![LAND; n],
            clue: vec![0; n],
            step: AROUND.map(|(dx, dy)| dy * wide as isize + dx),
            trail: Vec::with_capacity(w * h),
            head: 0,
            doubted: 0,
            left: 0,
            shaded: 0,
            supposing: false,
            doubt: Vec::new(),
            waits: vec![false; n],
            flood: Vec::new(),
            found: vec![0; n],
            low: vec![0; n],
            below: vec![0; n],
            from: vec![0; n],
            turn: vec![0; n],
        }
    }

    /// The number here of the board's cell `i`.
    fn at(&self, i: usize) -> usize {
        let w = self.wide - 2;
        (i / w + 1) * self.wide + i % w + 1
    }

    fn by(&self, i: usize, d: usize) -> usize {
        i.wrapping_add_signed(self.step[d])
    }

    /// Begin a board with these clues (0: none in that cell).
    fn start(&mut self, clues: impl Iterator<Item = u8>) -> bool {
        self.trail.clear();
        (self.head, self.doubted, self.left, self.shaded) = (0, 0, 0, 0);
        while let Some(i) = self.doubt.pop() {
            self.waits[i as usize] = false;
        }
        let mut told = Vec::new();
        for (i, kind) in clues.enumerate() {
            let c = self.at(i);
            self.clue[c] = kind;
            self.st[c] = UNKNOWN;
            self.left += 1;
            if kind != 0 {
                told.push(c);
            }
        }
        told.iter().all(|&c| self.set(c, LAND)) && told.iter().all(|&c| self.look(c))
    }

    /// Decide a cell; false if it is decided the other way.
    fn set(&mut self, i: usize, v: u8) -> bool {
        if self.st[i] == UNKNOWN {
            self.st[i] = v;
            self.trail.push(i as u32);
            self.left -= 1;
            self.shaded += (v == SEA) as usize;
            return true;
        }
        self.st[i] == v
    }

    /// Decide what the clue of cell `i` says; false if it cannot be met.
    fn look(&mut self, i: usize) -> bool {
        tick(1);
        let (mut sea, mut land) = (0u8, 0u8);
        for d in 0..8 {
            match self.st[self.by(i, d)] {
                SEA => sea |= 1 << d,
                LAND => land |= 1 << d,
                _ => {}
            }
        }
        let Some((all, some)) = KINDS.look(self.clue[i], sea, land) else { return false };
        let open = !(sea | land);
        for d in 0..8 {
            let bit = 1 << d;
            if open & all & bit != 0 {
                self.set(self.by(i, d), SEA);
            } else if open & !some & bit != 0 {
                self.set(self.by(i, d), LAND);
            }
        }
        true
    }

    /// Follow what was decided through clues and blocks, until nothing more
    /// follows or `most` cells are decided; false on a contradiction.
    fn follow(&mut self, most: usize) -> bool {
        while self.head < self.trail.len() && self.trail.len() <= most {
            let i = self.trail[self.head] as usize;
            self.head += 1;
            tick(1);
            if self.st[i] == SEA {
                for corner in [1, 3, 5, 7] {
                    let block = [corner - 1, corner, (corner + 1) % 8].map(|d| self.by(i, d));
                    if block.iter().filter(|&&c| self.st[c] == SEA).count() >= 2 {
                        match block.iter().find(|&&c| self.st[c] != SEA) {
                            Some(&c) => _ = self.set(c, LAND),
                            None => return false,
                        }
                    }
                }
            } else if self.supposing && self.closed(i) {
                return false;
            }
            for d in 0..8 {
                let c = self.by(i, d);
                if self.clue[c] != 0 && !self.look(c) {
                    return false;
                }
            }
        }
        true
    }

    /// Whether unshaded cell `i` closes a small part of the wall in beside it
    /// while there is more wall elsewhere.
    fn closed(&mut self, i: usize) -> bool {
        for d in [0, 2, 4, 6] {
            let start = self.by(i, d);
            if self.st[start] == LAND {
                continue;
            }
            self.flood.clear();
            self.flood.push(start as u32);
            let mut shaded = 0;
            let mut at = 0;
            while at < self.flood.len() && self.flood.len() <= CLOSED_CELLS {
                let c = self.flood[at] as usize;
                at += 1;
                shaded += (self.st[c] == SEA) as usize;
                for d in [0, 2, 4, 6] {
                    let next = self.by(c, d);
                    if self.st[next] != LAND && !self.flood.contains(&(next as u32)) {
                        self.flood.push(next as u32);
                    }
                }
            }
            tick(at);
            if at == self.flood.len() && shaded > 0 && shaded < self.shaded {
                return true;
            }
        }
        false
    }

    /// The wall is one piece: shade undecided cells that alone join two parts
    /// of it, and leave unshaded what it cannot reach. A depth-first search
    /// from a shaded cell, the way back kept in `from`.
    fn one_piece(&mut self) -> bool {
        let Some(root) = self.trail.iter().map(|&i| i as usize).find(|&i| self.st[i] == SEA) else { return true };
        self.found.fill(0);
        let mut time = 1;
        let enter = |s: &mut Solver, i: usize, time: u32| {
            s.found[i] = time;
            s.low[i] = time;
            s.below[i] = (s.st[i] == SEA) as u32;
            s.turn[i] = 0;
        };
        enter(self, root, time);
        let mut joints = Vec::new();
        let mut i = root;
        loop {
            let d = self.turn[i] as usize;
            if d < 8 {
                self.turn[i] += 2;
                let c = self.by(i, d);
                if self.st[c] == LAND {
                    continue;
                }
                if self.found[c] == 0 {
                    time += 1;
                    enter(self, c, time);
                    self.from[c] = i as u32;
                    i = c;
                } else {
                    // The way back itself counts too: it changes nothing below.
                    self.low[i] = self.low[i].min(self.found[c]);
                }
                continue;
            }
            if i == root {
                break;
            }
            let p = self.from[i] as usize;
            self.low[p] = self.low[p].min(self.low[i]);
            self.below[p] += self.below[i];
            if self.low[i] >= self.found[p] && self.st[p] == UNKNOWN && self.below[i] > 0 {
                joints.push(p);
            }
            i = p;
        }
        tick(self.st.len());
        if self.below[root] as usize != self.shaded {
            return false;
        }
        for i in 0..self.st.len() {
            if self.st[i] == UNKNOWN && self.found[i] == 0 {
                self.set(i, LAND);
            }
        }
        joints.into_iter().all(|i| self.set(i, SEA))
    }

    /// Whether cell `i` being `v` soon leads to a contradiction. Leaves
    /// everything as it was.
    fn refuted(&mut self, i: usize, v: u8) -> bool {
        let start = self.trail.len();
        self.supposing = true;
        let possible = self.set(i, v) && self.follow(start + PROBE_CELLS);
        self.supposing = false;
        for k in start..self.trail.len() {
            let c = self.trail[k] as usize;
            self.shaded -= (self.st[c] == SEA) as usize;
            self.st[c] = UNKNOWN;
            self.left += 1;
        }
        self.trail.truncate(start);
        self.head = start;
        !possible
    }

    fn doubt(&mut self, i: usize) {
        if self.st[i] == UNKNOWN && !self.waits[i] {
            self.waits[i] = true;
            self.doubt.push(i as u32);
        }
    }

    fn doubt_around(&mut self, i: usize) {
        for d in 0..8 {
            let c = self.by(i, d);
            self.doubt(c);
            // A cell of the rim has no neighbours on every side.
            let (x, y) = (c % self.wide, c / self.wide);
            if x > 0 && x + 1 < self.wide && y > 0 && (y + 1) * self.wide < self.st.len() {
                (0..8).for_each(|d| self.doubt(self.by(c, d)));
            }
        }
    }

    /// Suppose cells until one is found that must be otherwise.
    fn suppose(&mut self) -> bool {
        while self.doubted < self.trail.len() {
            self.doubted += 1;
            self.doubt_around(self.trail[self.doubted - 1] as usize);
        }
        while let Some(i) = self.doubt.pop() {
            let i = i as usize;
            self.waits[i] = false;
            if self.st[i] != UNKNOWN {
                continue;
            }
            for (v, other) in [(SEA, LAND), (LAND, SEA)] {
                if self.refuted(i, v) {
                    return self.set(i, other);
                }
            }
        }
        false
    }

    /// Decide all that the level can; whether nothing is left.
    fn solve(&mut self) -> bool {
        loop {
            if !self.follow(usize::MAX) {
                debug_assert!(false, "the clues of a real wall contradict each other");
                return false;
            }
            if self.left == 0 {
                return true;
            }
            if self.level == HARD && self.suppose() {
                continue;
            }
            let before = self.left;
            if self.level == EASY || !self.one_piece() || self.left == before {
                return false;
            }
        }
    }

    /// Put a clue in unshaded cell `i`, if that decides something at once.
    fn tell(&mut self, i: usize, kind: u8) -> bool {
        let before = self.left;
        self.clue[i] = kind;
        let possible = self.set(i, LAND) && self.look(i);
        debug_assert!(possible);
        if self.left == before {
            self.clue[i] = 0;
        }
        self.left != before
    }
}

// -------------------------------------------------------------- generator

/// The clue each cell would have, by the answer.
fn clue_at(w: usize, h: usize, sol: &[bool], i: usize) -> u8 {
    KINDS.of[ring(w, h, i, |c| sol[c]) as usize]
}

/// A wall: which cells are shaded.
fn wall(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let mut sol = vec![false; n];
    let mut met = vec![false; n];
    let mut passed: Vec<usize> = Vec::new();
    let first = rng.below(n);
    let mut open = vec![first];
    met[first] = true;
    let mut revived = false;
    loop {
        while !open.is_empty() {
            // Now going on from the latest cell, now from anywhere: bends and branches.
            let k = if rng.below(2) == 0 { open.len() - 1 } else { rng.below(open.len()) };
            let i = open.swap_remove(k);
            if !revived && i != first && rng.below(PASS_OVER) == 0 {
                passed.push(i);
                continue;
            }
            let near = ring(w, h, i, |c| sol[c]);
            let full = [0b0000_0111u8, 0b0001_1100, 0b0111_0000, 0b1100_0001].iter().any(|&b| near & b == b);
            if full {
                continue;
            }
            sol[i] = true;
            for (_, j) in around(w, h, i).filter(|(bit, _)| bit % 2 == 0) {
                if !met[j] {
                    met[j] = true;
                    open.push(j);
                }
            }
        }
        // Cells passed over must not keep the wall out of a part of the board.
        let before = passed.len();
        passed.retain(|&i| {
            let gate = around(w, h, i).any(|(bit, j)| bit % 2 == 0 && !met[j]);
            if gate {
                open.push(i);
            }
            !gate
        });
        if passed.len() == before {
            return sol;
        }
        revived = true;
    }
}

/// Which clues to show, of all there could be, for the solver to finish.
fn thin(w: usize, h: usize, level: i64, sol: &[bool], rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let kind: Vec<u8> = (0..n).map(|i| if sol[i] { 0 } else { clue_at(w, h, sol, i) }).collect();
    let mut shown: Vec<bool> = sol.iter().map(|&s| !s).collect();
    let mut clues: Vec<u32> = (0..n as u32).filter(|&i| shown[i as usize]).collect();
    rng.shuffle(&mut clues);
    let mut s = Solver::new(w, h, level);
    let batches = if n <= SINGLY { clues.len() } else { (3_000_000 / n).clamp(12, 400) };
    // How many clues come back between two looks at the whole board.
    let share = n.div_ceil(4000);
    for batch in clues.chunks(clues.len().div_ceil(batches)) {
        batch.iter().for_each(|&i| shown[i as usize] = false);
        let possible = s.start((0..n).map(|i| if shown[i] { kind[i] } else { 0 }));
        debug_assert!(possible);
        let mut gone = batch.to_vec();
        let mut again = false;
        while !s.solve() {
            let mut back = 0;
            gone.retain(|&i| {
                let i = i as usize;
                let c = s.at(i);
                if back == share || s.left == 0 || !s.tell(c, kind[i]) {
                    return true;
                }
                s.follow(usize::MAX);
                shown[i] = true;
                back += 1;
                false
            });
            if back == 0 {
                // None tells anything by itself, though together (or with a
                // supposed cell) they do: put some back all the same, one of a
                // small batch.
                if gone.is_empty() {
                    // How far a supposed cell is followed depends on what is
                    // found first, so a hard board can be stuck even now:
                    // look at every cell again, then take any clue back.
                    if again {
                        gone = clues.iter().copied().filter(|&i| !shown[i as usize]).collect();
                    } else {
                        (0..n).for_each(|i| s.doubt(s.at(i)));
                        again = true;
                    }
                    continue;
                }
                for i in gone.split_off(gone.len() - gone.len().div_ceil(50)) {
                    let i = i as usize;
                    let c = s.at(i);
                    s.clue[c] = kind[i];
                    shown[i] = true;
                    s.doubt_around(c);
                }
            }
        }
    }
    shown
}

/// Whether a solver of this level finishes the board.
fn solves(w: usize, h: usize, level: i64, sol: &[bool], shown: &[bool]) -> bool {
    let mut s = Solver::new(w, h, level);
    s.start((0..w * h).map(|i| if shown[i] { clue_at(w, h, sol, i) } else { 0 })) && s.solve()
}

// ------------------------------------------------------------------- play

const EMPTY: u8 = 0;
const SHADED: u8 = 1;
const DOT: u8 = 2;

#[derive(Debug)]
enum TapaMove {
    Set(u32, u8),
    All(Vec<u8>),
}

/// How a clue stands.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mark {
    Open,
    /// The cells shaded now are what it says.
    Met,
    /// It cannot be met without taking something back.
    Wrong,
}

struct TapaGame {
    w: usize,
    h: usize,
    sol: Vec<bool>,
    /// The clue in each cell, a number of [`Kinds`], or 0.
    clue: Vec<u8>,
    st: Vec<u8>,
    mark: Vec<Mark>,
    clues: usize,
    met: usize,
    wrong: usize,
    shaded: usize,
    /// 2×2 blocks entirely shaded.
    blocks: usize,
    /// Parts of the wall, counted only when all else is right, and then the
    /// cells outside the largest (no list if there is one part).
    parts: usize,
    apart: Vec<bool>,
    batch: bool,
    /// What the current press sets cells to.
    stroke: Option<u8>,
    cursor: Cursor,
}

impl TapaGame {
    fn parse(desc: &[u8]) -> Result<TapaGame, String> {
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let n = w * h;
        let sol = unpack(r.take(n.div_ceil(8))?, n);
        let shown = unpack(r.take(n.div_ceil(8))?, n);
        if (0..n).any(|i| sol[i] && shown[i]) || parts(w, h, |i| sol[i]).1.len() != 2 {
            return Err("puzzle description is corrupt".into());
        }
        let clue: Vec<u8> = (0..n).map(|i| if shown[i] { clue_at(w, h, &sol, i) } else { 0 }).collect();
        let mut game = TapaGame {
            w,
            h,
            clues: shown.iter().filter(|&&s| s).count(),
            clue,
            st: sol.iter().map(|&s| if s { SHADED } else { EMPTY }).collect(),
            sol,
            mark: vec![Mark::Open; n],
            met: 0,
            wrong: 0,
            shaded: 0,
            blocks: 0,
            parts: 0,
            apart: Vec::new(),
            batch: false,
            stroke: None,
            cursor: Cursor::new(w, h),
        };
        game.recount();
        if game.blocks > 0 {
            return Err("puzzle description is corrupt".into());
        }
        game.st.fill(EMPTY);
        game.recount();
        Ok(game)
    }

    /// See how the clue of cell `i` stands, if it has one.
    fn judge(&mut self, i: usize) {
        let kind = self.clue[i];
        if kind == 0 {
            return;
        }
        let sea = ring(self.w, self.h, i, |c| self.st[c] == SHADED);
        let open = ring(self.w, self.h, i, |c| self.st[c] == EMPTY && self.clue[c] == 0);
        let now = if KINDS.of[sea as usize] == kind {
            Mark::Met
        } else if KINDS.look(kind, sea, !(sea | open)).is_none() {
            Mark::Wrong
        } else {
            Mark::Open
        };
        let was = std::mem::replace(&mut self.mark[i], now);
        self.met = self.met + (now == Mark::Met) as usize - (was == Mark::Met) as usize;
        self.wrong = self.wrong + (now == Mark::Wrong) as usize - (was == Mark::Wrong) as usize;
    }

    /// The full 2×2 blocks that shaded cell `i` is in.
    fn blocks_at(&self, i: usize) -> usize {
        if self.st[i] != SHADED {
            return 0;
        }
        let near = ring(self.w, self.h, i, |c| self.st[c] == SHADED) as u32;
        // Bit 0 comes round again as bit 8.
        let near = near | near << 8;
        (0..4).filter(|q| near >> (2 * q) & 7 == 7).count()
    }

    /// Count everything anew.
    fn recount(&mut self) {
        let n = self.w * self.h;
        (0..n).for_each(|i| self.judge(i));
        self.shaded = self.st.iter().filter(|&&s| s == SHADED).count();
        self.blocks = (0..n).map(|i| self.blocks_at(i)).sum::<usize>() / 4;
        self.join();
    }

    /// See whether the wall is one piece, once all else is right.
    fn join(&mut self) {
        self.apart = Vec::new();
        self.parts = 0;
        if self.batch || self.met < self.clues || self.blocks > 0 || self.shaded == 0 {
            return;
        }
        let (part, sizes) = parts(self.w, self.h, |i| self.st[i] == SHADED);
        self.parts = sizes.len() - 1;
        if self.parts > 1 {
            // The first of the largest.
            let main = (1..sizes.len()).rev().max_by_key(|&k| sizes[k]).unwrap_or(1) as u32;
            self.apart = part.iter().map(|&k| k != 0 && k != main).collect();
        }
    }

    fn click(&self, i: usize, button: Button) -> Act<TapaMove> {
        let mark = match button {
            Button::Left => SHADED,
            Button::Right => DOT,
            Button::Middle => return Act::None,
        };
        self.put(i, if self.st[i] == mark { EMPTY } else { mark })
    }

    fn put(&self, i: usize, v: u8) -> Act<TapaMove> {
        if self.clue[i] != 0 || self.st[i] == v {
            return Act::None;
        }
        Act::Move(TapaMove::Set(i as u32, v))
    }

    fn fill(&self, i: usize, far: bool, t: &Theme) -> u32 {
        if self.clue[i] != 0 {
            return match (self.mark[i], far) {
                (Mark::Wrong, true) => t.err,
                (Mark::Wrong, false) => t.err_bg,
                (_, true) => t.ink_soft,
                (_, false) => t.given,
            };
        }
        match self.st[i] {
            SHADED if self.blocks > 0 && self.blocks_at(i) > 0 => t.err,
            SHADED if self.apart.get(i) == Some(&true) => t.err,
            SHADED => t.ink,
            DOT if far => t.accent,
            _ => t.cell,
        }
    }
}

/// Where a clue's numbers stand in its cell, and how high they are.
fn places(count: usize) -> (&'static [(f32, f32)], f32) {
    match count {
        1 => (&[(0.5, 0.5)], 0.64),
        2 => (&[(0.3, 0.31), (0.7, 0.71)], 0.5),
        3 => (&[(0.27, 0.3), (0.73, 0.3), (0.5, 0.73)], 0.44),
        _ => (&[(0.5, 0.22), (0.22, 0.5), (0.78, 0.5), (0.5, 0.79)], 0.38),
    }
}

impl Rules for TapaGame {
    type Move = TapaMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<TapaMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag repeats what the press did; from a clue it does what
                // the button does to an empty cell.
                self.stroke = match (&act, cell, button) {
                    (Act::Move(TapaMove::Set(_, v)), ..) => Some(*v),
                    (_, Some(_), Button::Left) => Some(SHADED),
                    (_, Some(_), Button::Right) => Some(DOT),
                    _ => None,
                };
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, button } if button != Button::Middle => {
                match (cell_at(x, y, self.w, self.h), self.stroke) {
                    (Some(i), Some(v)) => self.put(i, v),
                    _ => Act::None,
                }
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &TapaMove) -> Option<String> {
        let TapaMove::Set(i, v) = *mv else { return None };
        let what = ["cleared", "shaded", "dot"][v as usize];
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn apply(&mut self, mv: TapaMove) -> TapaMove {
        match mv {
            TapaMove::Set(i, v) => {
                let c = i as usize;
                let before = self.blocks_at(c);
                let old = std::mem::replace(&mut self.st[c], v);
                self.blocks = self.blocks + self.blocks_at(c) - before;
                self.shaded = self.shaded + (v == SHADED) as usize - (old == SHADED) as usize;
                for (_, j) in around(self.w, self.h, c) {
                    self.judge(j);
                }
                if v == SHADED || old == SHADED {
                    self.join();
                }
                TapaMove::Set(i, old)
            }
            TapaMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                TapaMove::All(old)
            }
        }
    }

    /// One part is counted only when the clues and blocks are right.
    fn solved(&self) -> bool {
        self.parts == 1
    }

    fn solve_move(&self) -> TapaMove {
        TapaMove::All(self.sol.iter().map(|&s| if s { SHADED } else { EMPTY }).collect())
    }

    fn solve_steps(&self) -> Option<Vec<TapaMove>> {
        crate::game::cell_steps(
            &self.st,
            |i, s| crate::game::mark(self.sol[i], s, SHADED, EMPTY),
            |i, v| TapaMove::Set(i as u32, v),
        )
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
        self.join();
    }

    fn status(&self) -> String {
        if self.solved() {
            return "Solved.".into();
        }
        let mut s = format!("{} of {} clues met", self.met, self.clues);
        if self.wrong > 0 {
            s.push_str(&format!(", {} wrong", self.wrong));
        }
        if self.blocks > 0 {
            s.push_str(&format!(", {} full 2×2 block{}", self.blocks, if self.blocks == 1 { "" } else { "s" }));
        }
        if self.parts > 1 {
            s.push_str(&format!(", the wall is in {} parts", self.parts));
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        // Too small for numbers and dots, their cells are toned instead.
        let far = s > 1 || v.scale < DETAIL_SCALE;
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = self.fill(y * w + x, far, t);
                let start = x;
                x += s;
                while x < x1 && self.fill(y * w + x, far, t) == colour {
                    x += s;
                }
                if colour != t.cell {
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
        }
        if s > 1 {
            c.frame(t, w, h);
        } else {
            c.grid(v, t, w, h, 0, 0);
        }
        if far {
            self.cursor.draw(v, t, c);
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (fx, fy) = (x as f32, y as f32);
                if self.st[i] == DOT {
                    c.disc(fx + 0.5, fy + 0.5, 0.09, t.accent);
                }
                if self.clue[i] == 0 {
                    continue;
                }
                let ink = match self.mark[i] {
                    Mark::Wrong => t.err,
                    Mark::Met => t.ink_soft,
                    Mark::Open => t.ink,
                };
                let numbers = KINDS.list[self.clue[i] as usize].0;
                let count = numbers.iter().filter(|&&n| n > 0).count().max(1);
                let (at, size) = places(count);
                for (&(dx, dy), &n) in at.iter().zip(&numbers[4 - count..]) {
                    if size * v.scale >= TEXT_PIXELS {
                        c.num(fx + dx, fy + dy, size, ink, n as u64);
                    } else {
                        c.disc(fx + dx, fy + dy, 0.1, ink);
                    }
                }
            }
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::work::{counted, within};
    use crate::{generate, key, load};

    fn parsed(params: &str, seed: &str) -> (Vec<u8>, TapaGame) {
        let d = generate("tapa", params, seed).unwrap();
        let g = TapaGame::parse(&d).unwrap();
        (d, g)
    }

    fn click(game: &mut dyn Game, i: usize, w: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    /// A clue read off a ring written out as text, split at unshaded cells.
    fn read_round(ring: u8) -> Vec<usize> {
        let text: String = (0..8).map(|b| if ring >> b & 1 == 1 { '#' } else { '.' }).collect();
        let Some(gap) = text.find('.') else { return vec![8] };
        let text = format!("{}{}", &text[gap..], &text[..gap]);
        let mut runs: Vec<usize> = text.split('.').map(str::len).filter(|&n| n > 0).collect();
        runs.sort_unstable();
        if runs.is_empty() { vec![0] } else { runs }
    }

    #[test]
    fn every_ring_spells_its_runs() {
        for ring in 0..=255u8 {
            let want = read_round(ring);
            let (numbers, rings) = &KINDS.list[KINDS.of[ring as usize] as usize];
            let got: Vec<usize> = numbers.iter().map(|&n| n as usize).filter(|&n| n > 0).collect();
            assert_eq!(if got.is_empty() { vec![0] } else { got }, want, "{ring:08b}");
            let same: Vec<u8> = (0..=255).filter(|&r| read_round(r) == want).collect();
            assert_eq!(*rings, same, "{ring:08b}");
        }
        // 0 to 8 alone, and the pairs, threes and the four that fit.
        assert_eq!(KINDS.list.len() - 1, 9 + 9 + 4 + 1);
    }

    /// What one clue says is all it says, at corners and edges too.
    #[test]
    fn one_clue_is_worked_out_completely() {
        let mut rng = Rng::new(7);
        let (mut impossible, mut told) = (0, 0);
        for round in 0..3000 {
            // The clue in a corner, at an edge or inside.
            let i = [0, 1, 4, 5, 8][round % 5];
            let mut s = Solver::new(3, 3, EASY);
            let kind = 1 + rng.below(KINDS.list.len() - 1) as u8;
            assert_eq!(KINDS.list[0].1.len(), 0);
            s.start((0..9).map(|_| 0));
            s.set(s.at(i), LAND);
            for (_, c) in around(3, 3, i) {
                let v = [UNKNOWN, UNKNOWN, SEA, LAND][rng.below(4)];
                if v != UNKNOWN {
                    s.set(s.at(c), v);
                }
            }
            let cells: Vec<(usize, usize)> = around(3, 3, i).map(|(bit, c)| (bit, s.at(c))).collect();
            let before: Vec<u8> = cells.iter().map(|&(_, c)| s.st[c]).collect();
            let want = read_round(KINDS.list[kind as usize].1[0]);
            let mut can = vec![0; cells.len()];
            for bits in 0..1u32 << cells.len() {
                let v = |k: usize| if bits >> k & 1 == 1 { SEA } else { LAND };
                if (0..cells.len()).any(|k| before[k] != UNKNOWN && before[k] != v(k)) {
                    continue;
                }
                let ring = (0..cells.len()).filter(|&k| v(k) == SEA).fold(0u8, |m, k| m | 1 << cells[k].0);
                if read_round(ring) == want {
                    (0..cells.len()).for_each(|k| can[k] |= v(k));
                }
            }
            let at = s.at(i);
            s.clue[at] = kind;
            assert_eq!(s.look(at), can.iter().any(|&c| c != 0), "{before:?} {want:?}");
            if can.iter().all(|&c| c == 0) {
                impossible += 1;
                continue;
            }
            for (k, &(_, c)) in cells.iter().enumerate() {
                assert_eq!(s.st[c], if can[k] == 3 { UNKNOWN } else { can[k] }, "{before:?} {want:?}");
                told += (before[k] == UNKNOWN && can[k] != 3) as usize;
            }
        }
        assert!(impossible > 100 && told > 100, "{impossible} {told}");
    }

    /// The genre's rules, read plainly off a board.
    fn obeys(g: &TapaGame, shaded: &dyn Fn(usize) -> bool) -> bool {
        let (w, h) = (g.w, g.h);
        let n = w * h;
        let block = |b: usize| [b, b + 1, b + w, b + w + 1].iter().all(|&c| shaded(c));
        if (0..n - w).any(|b| b % w != w - 1 && block(b)) {
            return false;
        }
        for i in (0..n).filter(|&i| g.clue[i] != 0) {
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            let walk = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
            let ring = walk.iter().enumerate().fold(0u8, |m, (k, (dx, dy))| {
                let (x, y) = (x + dx, y + dy);
                let on = x >= 0 && y >= 0 && x < w as isize && y < h as isize;
                m | ((on && shaded(y as usize * w + x as usize)) as u8) << k
            });
            let numbers = KINDS.list[g.clue[i] as usize].0.map(|n| n as usize);
            let want: Vec<usize> = numbers.into_iter().filter(|&n| n > 0).collect();
            if shaded(i) || read_round(ring) != if want.is_empty() { vec![0] } else { want } {
                return false;
            }
        }
        let cells: Vec<usize> = (0..n).filter(|&i| shaded(i)).collect();
        let Some(&first) = cells.first() else { return true };
        let mut seen = vec![first];
        let mut at = 0;
        while at < seen.len() {
            let i = seen[at];
            at += 1;
            for &j in &cells {
                let beside = i.abs_diff(j) == w || i.abs_diff(j) == 1 && i / w == j / w;
                if beside && !seen.contains(&j) {
                    seen.push(j);
                }
            }
        }
        seen.len() == cells.len()
    }

    fn count_answers(g: &TapaGame) -> usize {
        let open: Vec<usize> = (0..g.w * g.h).filter(|&i| g.clue[i] == 0).collect();
        let w = g.w;
        (0..1u32 << open.len())
            .filter(|bits| {
                let mask = open.iter().enumerate().fold(0u32, |m, (k, &c)| m | (bits >> k & 1) << c);
                // Most fall at a block: look at all of them at once first.
                let pairs = mask & mask >> 1 & !(0..g.h).fold(0, |m, y| m | 1 << (y * w + w - 1));
                pairs & pairs >> w == 0 && obeys(g, &|i| mask >> i & 1 == 1)
            })
            .count()
    }

    #[test]
    fn small_boards_have_exactly_one_answer() {
        for (size, seeds) in [("w=3,h=3", 20), ("w=4,h=4", 20), ("w=6,h=3", 6), ("w=3,h=6", 6), ("w=5,h=4", 4)] {
            for diff in ["easy", "normal", "hard"] {
                for seed in 0..seeds {
                    let (_, g) = parsed(&format!("{size},diff={diff}"), &format!("s{seed}"));
                    assert!(obeys(&g, &|i| g.sol[i]));
                    assert_eq!(count_answers(&g), 1, "{size} {diff} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn larger_boards_obey_the_rules() {
        for params in ["w=25,h=14,diff=easy", "w=14,h=25,diff=normal", "w=20,h=20,diff=hard", "w=3,h=90,diff=normal"] {
            let (_, g) = parsed(params, "rules");
            assert!(obeys(&g, &|i| g.sol[i]), "{params}");
            let n = g.w * g.h;
            assert!(g.sol.iter().filter(|&&s| s).count() * 5 > n * 2, "{params}: a thin wall");
            assert!(g.clues * 2 < n, "{params}: {} clues", g.clues);
        }
    }

    #[test]
    fn levels_need_what_they_say() {
        for seed in 0..8 {
            for (level, diff) in ["easy", "normal", "hard"].iter().enumerate() {
                let (_, g) = parsed(&format!("w=9,h=9,diff={diff}"), &format!("level{seed}"));
                let shown: Vec<bool> = g.clue.iter().map(|&c| c != 0).collect();
                let level = level as i64;
                assert!(solves(9, 9, level, &g.sol, &shown), "{diff} {seed}");
                assert!(level == EASY || !solves(9, 9, level - 1, &g.sol, &shown), "{diff} {seed} is too easy");
                // And no clue could go.
                for i in (0..81).filter(|&i| shown[i] && level < HARD) {
                    let mut less = shown.clone();
                    less[i] = false;
                    assert!(!solves(9, 9, level, &g.sol, &less), "{diff} {seed}: clue {i} is idle");
                }
            }
        }
    }

    #[test]
    fn generating_grows_with_the_board() {
        for (params, per) in [("w=100,h=100,diff=easy", 1500), ("w=100,h=100,diff=normal", 6000)] {
            let (_, work) = counted(|| generate("tapa", params, "work").unwrap());
            within(work, per, 10_000);
        }
    }

    #[test]
    fn clicking_the_answer_wins() {
        for (params, seed) in [("w=6,h=5", "a"), ("w=12,h=12,diff=hard", "b"), ("w=40,h=30,diff=normal", "c")] {
            let (d, g) = parsed(params, seed);
            let mut game = load("tapa", &d).unwrap();
            let wall: Vec<usize> = (0..g.w * g.h).filter(|&i| g.sol[i]).collect();
            for &i in &wall {
                assert!(!game.solved(), "{params}: solved early");
                click(&mut *game, i, g.w, Button::Left);
            }
            assert!(game.solved(), "{params}: {}", game.status());
            // Dots on the rest change nothing, a clue takes none.
            for i in (0..g.w * g.h).filter(|&i| !g.sol[i]) {
                click(&mut *game, i, g.w, Button::Right);
                assert!(game.solved());
            }
            click(&mut *game, wall[0], g.w, Button::Left);
            assert!(!game.solved());
            assert!(game.undo() && game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let (d, g) = parsed("w=7,h=6,diff=normal", "keys");
        let mut game = load("tapa", &d).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..g.w * g.h).filter(|&i| g.clue[i] == 0) {
            press_at(&mut *game, g.w, &mut at, i, if g.sol[i] { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn a_drag_paints_around_clues() {
        let (d, g) = parsed("w=9,h=9", "drag");
        let mut game = load("tapa", &d).unwrap();
        let before = game.status();
        for (button, want) in [(Button::Left, SHADED), (Button::Right, DOT)] {
            let mut g = TapaGame::parse(&d).unwrap();
            for x in 0..9 {
                let (x, y) = (x as f32 + 0.5, 4.5);
                let input = if x < 1.0 { Input::Down { x, y, button } } else { Input::Drag { x, y, button } };
                game.input(&input);
                if let Act::Move(mv) = g.input(&input) {
                    g.apply(mv);
                }
            }
            game.input(&Input::Up { x: 8.5, y: 4.5, button });
            for i in 0..81 {
                assert_eq!(g.st[i], if i / 9 == 4 && g.clue[i] == 0 { want } else { EMPTY });
            }
        }
        assert!(game.undo() && game.undo() && !game.can_undo(), "a stroke is undone at once");
        assert_eq!((game.status(), g.met), (before, 0));
    }

    /// A 5×5 wall with the clue 8 in its middle, and others to the side.
    fn made(rows: [&str; 5]) -> TapaGame {
        let text = rows.concat();
        let mut out = Writer::new();
        out.var(5);
        out.var(5);
        out.bytes(&pack(&text.bytes().map(|b| b == b'#').collect::<Vec<_>>()));
        out.bytes(&pack(&text.bytes().map(|b| b == b'o').collect::<Vec<_>>()));
        TapaGame::parse(&out.0).unwrap()
    }

    #[test]
    fn mistakes_are_shown() {
        let t = Theme::LIGHT;
        let mut g = made(["###..", "#o#..", "###..", "..#..", "..###"]);
        let set = |g: &mut TapaGame, i: usize, v: u8| _ = g.apply(TapaMove::Set(i as u32, v));
        // A dot beside an 8 cannot be.
        set(&mut g, 0, DOT);
        assert_eq!((g.mark[6], g.wrong, g.fill(6, false, &t)), (Mark::Wrong, 1, t.err_bg));
        assert!(g.status().ends_with(", 1 wrong"));
        set(&mut g, 0, EMPTY);
        assert_eq!((g.mark[6], g.wrong), (Mark::Open, 0));
        // A full block.
        for i in [18, 19, 23, 24] {
            set(&mut g, i, SHADED);
        }
        assert_eq!((g.blocks, g.fill(18, false, &t)), (1, t.err));
        assert!(g.status().ends_with(", 1 full 2×2 block"));
        set(&mut g, 18, EMPTY);
        assert_eq!((g.blocks, g.fill(19, false, &t)), (0, t.ink));
        // The clue met, but the wall in two parts: the smaller one is shown.
        for i in [0, 1, 2, 5, 7, 10, 11, 12] {
            assert_eq!(g.parts, 0);
            set(&mut g, i, SHADED);
        }
        assert_eq!((g.mark[6], g.parts, g.solved()), (Mark::Met, 2, false));
        assert_eq!([0, 19].map(|i| g.fill(i, false, &t)), [t.ink, t.err]);
        assert!(g.status().ends_with(", the wall is in 2 parts"));
        for i in [17, 22] {
            set(&mut g, i, SHADED);
        }
        assert!(g.solved());
    }

    /// The marks and counts kept while playing are those of a fresh look.
    #[test]
    fn counts_are_kept_right() {
        let (_, mut g) = parsed("w=14,h=11,diff=normal", "marks");
        let mut rng = Rng::new(3);
        for step in 0..3000 {
            let i = rng.below(g.st.len());
            let v = if rng.below(3) > 0 { g.sol[i] as u8 } else { rng.below(3) as u8 };
            if g.clue[i] == 0 {
                g.apply(TapaMove::Set(i as u32, v));
            }
            if step % 20 == 0 {
                let kept = (g.mark.clone(), g.met, g.wrong, g.shaded, g.blocks, g.parts);
                g.recount();
                assert_eq!(kept, (g.mark.clone(), g.met, g.wrong, g.shaded, g.blocks, g.parts), "step {step}");
            }
        }
    }

    #[test]
    fn a_wrong_wall_is_an_error() {
        let desc = |sol: &[usize], shown: &[usize]| {
            let mut out = Writer::new();
            out.var(3);
            out.var(3);
            out.bytes(&pack(&(0..9).map(|i| sol.contains(&i)).collect::<Vec<_>>()));
            out.bytes(&pack(&(0..9).map(|i| shown.contains(&i)).collect::<Vec<_>>()));
            TapaGame::parse(&out.0).is_ok()
        };
        assert!(desc(&[0, 1, 2], &[4]));
        assert!(!desc(&[0, 1, 2], &[2]), "a clue in the wall");
        assert!(!desc(&[0, 1, 3, 4], &[8]), "a full block");
        assert!(!desc(&[0, 2], &[4]), "two parts");
        assert!(!desc(&[], &[4]), "no wall");
    }

    #[test]
    #[ignore = "what boards are like; run with --release -- --ignored --nocapture"]
    fn what_boards_are_like() {
        for side in [5, 6, 8, 10, 15, 20, 31] {
            for (level, diff) in ["easy", "normal", "hard"].iter().enumerate() {
                let rounds = if side < 20 { 20 } else { 3 };
                let (mut clues, mut shaded, mut below, mut most) = (0, 0, 0, 0.0f64);
                for seed in 0..rounds {
                    let start = std::time::Instant::now();
                    let (_, g) = parsed(&format!("w={side},h={side},diff={diff}"), &format!("{seed}"));
                    most = most.max(start.elapsed().as_secs_f64() * 1e3);
                    let shown: Vec<bool> = g.clue.iter().map(|&c| c != 0).collect();
                    clues += g.clues;
                    shaded += g.sol.iter().filter(|&&s| s).count();
                    below += (level > 0 && solves(side, side, level as i64 - 1, &g.sol, &shown)) as usize;
                }
                let share = |k: usize| k as f64 * 100.0 / (rounds * side * side) as f64;
                println!(
                    "{side} {diff}: {:.0}% clues, {:.0}% shaded, {below}/{rounds} too easy, at most {most:.0} ms",
                    share(clues),
                    share(shaded)
                );
            }
        }
    }
}
