//! Sliding Blocks: shove rectangular blocks around a walled tray until the
//! marked one stands at the exit.
//!
//! Two styles. In `lanes` every block is one cell wide and slides only along
//! its length; the marked block leaves through a gap in the right wall. In
//! `free` the blocks are 1×1 to 2×2 and slide any way; the marked 2×2 block
//! has to reach a target spot. One *move* takes one block any distance (in
//! `free` also round corners), which is what one press and drag does.
//!
//! Generation, small trays ([`climb`]): start from a tray with the marked
//! block at the exit, list every position reachable from it, and measure each
//! one's distance to the nearest solved position by a breadth-first search
//! from all solved positions at once. Blocks are then swapped at random,
//! keeping changes that do not shorten the longest distance, until some
//! position is as far away as asked; one at exactly that distance is the
//! start. The distance is exact, as only trays whose positions have all been
//! listed are considered.
//!
//! Large trays ([`march`]) have far too many positions for that. There the
//! start is drawn first, and the way out is found in stages, each a search
//! that moves only the blocks in a window round the next obstacle; a block
//! that makes a stage fail is taken out of the tray. The result is shortened
//! by a search with only the blocks it uses. In `lanes` the number of
//! blocks standing in the marked block's way bounds the length from below,
//! as each has to move at least once.
//!
//! `free` trays of more than [`SHOVE`] cells ([`shove`]) are not thinned
//! out, as the blocks taken away left an empty way to read the solution from.
//! The marked block goes one cell at a time instead, each block in its way
//! being pushed on, and the next, up to a free cell. The free cells stay as
//! many as they were, and spread over the start as they were drawn.

use crate::cursor::{Cursor, Keyed};
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer, key,
};

pub struct SlidingBlocks;

const MAX_SIDE: usize = 1000;
/// Trays with a side beyond this store positions as varints, not bytes. Up
/// to it descriptions and generated boards are as they always were.
const NARROW: usize = 200;
/// Up to this many cells the whole position space is searched.
const EXACT_LANES: usize = 100;
const EXACT_FREE: usize = 30;
/// Most positions listed for one tray.
const CAP: usize = 15_000;
/// Positions searched to solve from where the player is, times the blocks in them.
const PLAY_WORK: usize = 400_000;
/// Positions [`climb`] may list in all before it settles for its best tray.
const BUDGET: usize = 2_500_000;
/// Free cells in a fresh `lanes` tray. Few of them keep the list of positions
/// short, and the solutions long.
const HOLES: usize = 13;
/// Changes in a row without progress after which [`climb`] starts afresh.
const STALE: usize = 200;
/// Trays [`march`] draws to reach the length asked for.
const TRIES: usize = 24;
/// Most positions looked at in one stage of [`march`].
const STAGE_CAP: usize = 15_000;
/// The same two limits for trays beyond [`NARROW`], where a stage is needed
/// for nearly every cell of the way.
const WIDE_STAGE_CAP: usize = 4_000;
const WIDE_TRIES: usize = 2;
/// `free` trays of more cells than this (40×40) are made by [`shove`].
const SHOVE: usize = 1600;
/// Jams in a row after which [`shove`] gives its tray up.
const JAMS: usize = 100;
/// Blocks tried, at most, to make room for one step in [`shove`], and the
/// longest chain of them.
const SHOVES: usize = 4_000;
const CHAIN: [usize; 5] = [2, 4, 8, 16, 32];
/// Width of the wall round the tray, in cells.
const WALL: f32 = 0.35;
/// How long a block takes to slide to its new place.
const SLIDE_MS: u32 = 120;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 6),
    ParamSpec::choice("style", "Style", &["lanes", "free"], 0),
    ParamSpec::int("moves", "Moves at least", 4, 200, 16),
];

impl Puzzle for SlidingBlocks {
    fn id(&self) -> &'static str {
        "slidingblocks"
    }
    fn name(&self) -> &'static str {
        "Sliding Blocks"
    }
    fn blurb(&self) -> &'static str {
        "Slide the blocks out of the way and bring the marked block to the exit."
    }
    fn help(&self) -> &'static str {
        "Drag a block and it follows as far as it is free; clicking a block whose only possible move is a single \
         cell makes that move. Blocks never turn or jump. In the lanes style a block moves only along its length and \
         the red block with the disc leaves through the gap in the right wall; in the free style blocks move any way \
         and the red block must reach the outlined spot. One drag of one block counts as one move. On small trays \
         (lanes up to 100 cells, free up to 30) the shortest solution is known exactly, and has the length asked for \
         unless that is more than the generator can find; on larger ones it is the shortest known, and a shorter \
         one may exist. Keys: the arrows move a frame; Enter picks up the block under it, each arrow then \
         slides that block one cell (one pick-up counts as one move), and Enter or X puts it down. Where the \
         block's only possible move is a single cell, Enter makes that move, as a click does. \
         Solve goes on from where you are, a move to an undo step, by a shortest way on small trays; on larger ones \
         it is not proven shortest, and where none is found it goes back to the start first."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Lanes 6×6, easy", "w=6,h=6,style=lanes,moves=8"),
            ("Lanes 6×6", "w=6,h=6,style=lanes,moves=16"),
            ("Lanes 6×6, hard", "w=6,h=6,style=lanes,moves=24"),
            ("Free 4×5", "w=4,h=5,style=free,moves=20"),
            ("Lanes 8×8", "w=8,h=8,style=lanes,moves=20"),
            ("Lanes 12×12", "w=12,h=12,style=lanes,moves=20"),
            ("Lanes 40×30", "w=40,h=30,style=lanes,moves=10"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn actual(&self, desc: &[u8], p: &Params) -> Params {
        let mut p = p.clone();
        // The stored solution is shorter than asked only where the generator
        // did not get there; it is then the shortest it knows.
        if let Ok(board) = Blocks::read(desc) {
            p.set("moves", p.get("moves").min(board.path.len() as i64));
        }
        p
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, lanes, moves) = (p.usize("w"), p.usize("h"), p.usize("style") == 0, p.usize("moves"));
        let small = w * h <= if lanes { EXACT_LANES } else { EXACT_FREE };
        let exact = if small { climb(w, h, lanes, moves, rng) } else { None };
        let shoved = if !lanes && w * h > SHOVE { shove(w, h, rng) } else { None };
        let (tray, path) = exact.or(shoved).unwrap_or_else(|| march(w, h, lanes, moves, rng));
        let slides = slides(&tray, &path);

        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.u8(!lanes as u8);
        out.var((tray.goal as usize % w) as u64);
        out.var((tray.goal as usize / w) as u64);
        out.var(tray.pos.len() as u64);
        let wide = w.max(h) > NARROW;
        let coord = |out: &mut Writer, v: usize| if wide { out.var(v as u64) } else { out.u8(v as u8) };
        // The marked block comes first.
        for (&p, &(bw, bh)) in tray.pos.iter().zip(&tray.shape) {
            coord(&mut out, p as usize % w);
            coord(&mut out, p as usize / w);
            out.u8(bw << 4 | bh);
        }
        out.var(slides.len() as u64);
        for (b, dir, dist) in slides {
            out.var(b as u64);
            // A distance past six bits follows on its own, after a zero.
            if dist < 64 {
                out.u8(dir << 6 | dist as u8);
            } else {
                out.u8(dir << 6);
                out.var(dist as u64);
            }
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(Blocks::read(desc)?))
    }
}

// ---------------------------------------------------------------------------
// The tray and its position space

/// Directions as (dx, dy): right, down, left, up.
const DIRS: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
const FREE: u32 = 0;
const FIXED: u32 = u32::MAX;

/// Blocks in a tray; block 0 is the marked one. Positions are the cell index
/// of the top left corner. In `grid`s a cell holds [`FREE`], [`FIXED`] or a
/// block's number plus one.
#[derive(Clone)]
struct Tray {
    w: usize,
    h: usize,
    lanes: bool,
    /// Where the marked block has to stand.
    goal: u32,
    shape: Vec<(u8, u8)>,
    pos: Vec<u32>,
}

impl Tray {
    fn cells(&self, b: usize, at: u32) -> impl Iterator<Item = usize> + use<> {
        let ((bw, bh), w, at) = (self.shape[b], self.w, at as usize);
        (0..bh as usize).flat_map(move |j| (0..bw as usize).map(move |i| at + j * w + i))
    }

    /// The same tray with no blocks listed.
    fn clone_empty(&self) -> Tray {
        Tray { shape: Vec::new(), pos: Vec::new(), ..*self }
    }

    fn fill(&self, grid: &mut [u32], pos: &[u32]) {
        for (b, &p) in pos.iter().enumerate() {
            for c in self.cells(b, p) {
                grid[c] = b as u32 + 1;
            }
        }
    }

    fn grid(&self) -> Vec<u32> {
        let mut grid = vec![FREE; self.w * self.h];
        self.fill(&mut grid, &self.pos);
        grid
    }

    /// Where block `b` at `at` gets by one step in direction `d`, if free.
    fn step(&self, grid: &[u32], b: usize, at: u32, d: usize) -> Option<u32> {
        let (bw, bh) = (self.shape[b].0 as isize, self.shape[b].1 as isize);
        let (dx, dy) = DIRS[d];
        if self.lanes && (bw > 1) != (dx != 0) {
            return None;
        }
        let (w, h) = (self.w as isize, self.h as isize);
        let (x, y) = (at as isize % w + dx, at as isize / w + dy);
        if x < 0 || y < 0 || x + bw > w || y + bh > h {
            return None;
        }
        let to = (y * w + x) as u32;
        self.cells(b, to).all(|c| grid[c] == FREE || grid[c] == b as u32 + 1).then_some(to)
    }

    /// Put a `bw`×`bh` block at `(x, y)` if there is room.
    fn place(&mut self, grid: &mut [u32], x: usize, y: usize, shape: (u8, u8)) -> bool {
        if x + shape.0 as usize > self.w || y + shape.1 as usize > self.h {
            return false;
        }
        self.shape.push(shape);
        self.pos.push((y * self.w + x) as u32);
        let b = self.shape.len() - 1;
        if self.cells(b, self.pos[b]).any(|c| grid[c] != FREE) {
            self.shape.pop();
            self.pos.pop();
            return false;
        }
        for c in self.cells(b, self.pos[b]) {
            grid[c] = b as u32 + 1;
        }
        true
    }

    /// Try to add one random block. In `lanes` none may lie along the exit
    /// row, as it could never let the marked block past.
    fn add_random(&mut self, grid: &mut [u32], rng: &mut Rng) -> bool {
        let (x, y) = (rng.below(self.w), rng.below(self.h));
        let shape = if self.lanes {
            let len = if rng.below(5) < 3 { 2 } else { 3 };
            if rng.below(2) == 0 { (len, 1) } else { (1, len) }
        } else {
            [(1, 1), (1, 1), (1, 2), (1, 2), (1, 2), (2, 1), (2, 1), (2, 2)][rng.below(8)]
        };
        if self.lanes && shape.0 > 1 && y == self.goal as usize / self.w {
            return false;
        }
        self.place(grid, x, y, shape)
    }

    /// Add random blocks until only about `holes` cells are free, or nothing
    /// more seems to fit.
    fn crowd(&mut self, grid: &mut [u32], holes: usize, rng: &mut Rng) {
        let mut left = self.w * self.h - self.shape.iter().map(|s| (s.0 * s.1) as usize).sum::<usize>();
        for _ in 0..self.w * self.h * 20 {
            if left <= holes {
                break;
            }
            if self.add_random(grid, rng) {
                let s = self.shape[self.shape.len() - 1];
                left -= (s.0 * s.1) as usize;
            }
        }
    }
}

/// A tray whose only block is the marked one, standing at the goal.
fn empty_tray(w: usize, h: usize, lanes: bool, rng: &mut Rng) -> Tray {
    let goal = if lanes {
        let third = h / 3;
        (third + rng.below(h - 2 * third)) * w + w - 2
    } else {
        (h - 2) * w + rng.below(w - 1)
    };
    let shape = if lanes { (2, 1) } else { (2, 2) };
    Tray { w, h, lanes, goal: goal as u32, shape: vec![shape], pos: vec![goal as u32] }
}

/// One move: the block and the cell it goes to.
type Hop = (u32, u32);

/// Lists every move from a position.
struct Moves {
    /// Cells that are not part of the tray (blocks held still), or `FREE`;
    /// the blocks of a position are put in and taken out again.
    grid: Vec<u32>,
    seen: Vec<u32>,
    stamp: u32,
    out: Vec<Hop>,
}

impl Moves {
    fn new(base: Vec<u32>) -> Moves {
        Moves { seen: vec![0; base.len()], stamp: 0, out: Vec::new(), grid: base }
    }

    fn list(&mut self, t: &Tray, pos: &[u32]) {
        t.fill(&mut self.grid, pos);
        self.out.clear();
        for (b, &at) in pos.iter().enumerate() {
            self.stamp += 1;
            self.seen[at as usize] = self.stamp;
            let mut head = self.out.len();
            let mut p = at;
            loop {
                for d in 0..4 {
                    if let Some(to) = t.step(&self.grid, b, p, d)
                        && self.seen[to as usize] != self.stamp
                    {
                        self.seen[to as usize] = self.stamp;
                        self.out.push((b as u32, to));
                    }
                }
                let Some(&(_, next)) = self.out.get(head) else { break };
                p = next;
                head += 1;
            }
        }
        // Blocks only ever stand on cells that are free without them.
        for (b, &p) in pos.iter().enumerate() {
            t.cells(b, p).for_each(|c| self.grid[c] = FREE);
        }
    }
}

/// The weight of a block of this shape at this cell. A position is told apart
/// by the sum over its blocks, so blocks of equal shape are interchangeable.
fn weight(marked: bool, shape: (u8, u8), at: u32) -> u64 {
    // Cells past 16 bits go above the other fields.
    let at = at as u64;
    let mut x =
        ((at & 0xFFFF) | (at >> 16) << 32 | (shape.0 as u64) << 16 | (shape.1 as u64) << 20 | (marked as u64) << 24)
            .wrapping_add(1)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Positions of one tray, numbered in the order they were found.
struct Space {
    /// Blocks per position.
    n: usize,
    pos: Vec<u32>,
    hash: Vec<u64>,
    /// The position each was reached from.
    from: Vec<u32>,
    /// Open addressing, position number plus one.
    table: Vec<u32>,
}

impl Space {
    fn new(t: &Tray) -> Space {
        let hash = t
            .pos
            .iter()
            .zip(&t.shape)
            .enumerate()
            .fold(0u64, |s, (b, (&p, &shape))| s.wrapping_add(weight(b == 0, shape, p)));
        let mut space =
            Space { n: t.pos.len(), pos: t.pos.clone(), hash: vec![hash], from: vec![0], table: vec![0; 1024] };
        let slot = space.slot(hash);
        space.table[slot] = 1;
        space
    }

    fn len(&self) -> usize {
        self.hash.len()
    }

    fn at(&self, i: usize) -> &[u32] {
        &self.pos[i * self.n..(i + 1) * self.n]
    }

    /// The table slot holding `hash`, or the empty one where it belongs.
    fn slot(&self, hash: u64) -> usize {
        let mask = self.table.len() - 1;
        let mut s = hash as usize & mask;
        while self.table[s] != 0 && self.hash[self.table[s] as usize - 1] != hash {
            s = (s + 1) & mask;
        }
        s
    }

    fn hash_after(&self, t: &Tray, i: usize, (b, to): Hop) -> u64 {
        let (b, shape) = (b as usize, t.shape[b as usize]);
        self.hash[i].wrapping_sub(weight(b == 0, shape, self.at(i)[b])).wrapping_add(weight(b == 0, shape, to))
    }

    /// The number of the position after `hop` from `i`, if it is known.
    fn find(&self, t: &Tray, i: usize, hop: Hop) -> Option<usize> {
        let e = self.table[self.slot(self.hash_after(t, i, hop))];
        (e != 0).then(|| e as usize - 1)
    }

    /// Add the position after `hop` from `i`; true if it is new.
    fn add(&mut self, t: &Tray, i: usize, hop: Hop) -> bool {
        let hash = self.hash_after(t, i, hop);
        let slot = self.slot(hash);
        if self.table[slot] != 0 {
            return false;
        }
        let start = self.pos.len();
        self.pos.extend_from_within(i * self.n..(i + 1) * self.n);
        self.pos[start + hop.0 as usize] = hop.1;
        self.hash.push(hash);
        self.from.push(i as u32);
        self.table[slot] = self.len() as u32;
        if self.len() * 2 > self.table.len() {
            self.table = vec![0; self.table.len() * 4];
            for k in 0..self.len() {
                let slot = self.slot(self.hash[k]);
                self.table[slot] = k as u32 + 1;
            }
        }
        true
    }
}

/// Breadth-first search from the tray's position until `done`, looking at no
/// more than `cap` positions. Returns the moves of a shortest way.
fn search(t: &Tray, base: Vec<u32>, cap: usize, done: impl Fn(&[u32]) -> bool) -> Option<Vec<Hop>> {
    if done(&t.pos) {
        return Some(Vec::new());
    }
    let mut space = Space::new(t);
    let mut moves = Moves::new(base);
    // The way to position `k`.
    let way = |space: &Space, mut k: usize| {
        let mut path = Vec::new();
        while k != 0 {
            let up = space.from[k] as usize;
            let b = (0..space.n).find(|&b| space.at(k)[b] != space.at(up)[b]).expect("a move was made");
            path.push((b as u32, space.at(k)[b]));
            k = up;
        }
        path.reverse();
        path
    };
    let mut scratch = Vec::new();
    let mut i = 0;
    while i < space.len() {
        moves.list(t, space.at(i));
        scratch.clear();
        scratch.extend_from_slice(space.at(i));
        for &hop in &moves.out {
            // Past the cap nothing more is kept, as it would never be moved on
            // from: a wide tray has thousands of moves, each a whole position.
            if space.len() > cap {
                let from = std::mem::replace(&mut scratch[hop.0 as usize], hop.1);
                if done(&scratch) {
                    let mut path = way(&space, i);
                    path.push(hop);
                    return Some(path);
                }
                scratch[hop.0 as usize] = from;
            } else if space.add(t, i, hop) && done(space.at(space.len() - 1)) {
                return Some(way(&space, space.len() - 1));
            }
        }
        if space.len() > cap {
            return None;
        }
        i += 1;
    }
    None
}

/// Every position reachable from the tray's, with the number of moves from
/// each to the nearest solved one. `None` if there are more than `cap`.
fn distances(t: &Tray, cap: usize) -> Option<(Space, Vec<u8>)> {
    let mut space = Space::new(t);
    let mut moves = Moves::new(vec![FREE; t.w * t.h]);
    let mut i = 0;
    while i < space.len() {
        moves.list(t, space.at(i));
        for &hop in &moves.out {
            space.add(t, i, hop);
        }
        if space.len() > cap {
            return None;
        }
        i += 1;
    }
    // Moves can be taken back, so distances from the solved positions are
    // distances to them.
    let mut dist = vec![u8::MAX; space.len()];
    let mut queue: Vec<u32> = (0..space.len()).filter(|&i| space.at(i)[0] == t.goal).map(|i| i as u32).collect();
    for &i in &queue {
        dist[i as usize] = 0;
    }
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head] as usize;
        head += 1;
        moves.list(t, space.at(i));
        for &hop in &moves.out {
            let j = space.find(t, i, hop).expect("the list is complete");
            if dist[j] == u8::MAX {
                dist[j] = (dist[i] + 1).min(u8::MAX - 1);
                queue.push(j as u32);
            }
        }
    }
    Some((space, dist))
}

// ---------------------------------------------------------------------------
// Generation

/// A tray with a shortest solution of exactly `moves` moves, or of as many as
/// turned up within the budget; `None` if every tray had too many positions.
fn climb(w: usize, h: usize, lanes: bool, moves: usize, rng: &mut Rng) -> Option<(Tray, Vec<Hop>)> {
    let mut budget = BUDGET;
    // Free cells in a fresh tray; fewer when there are too many positions.
    let mut holes = if lanes { (w * h / 2).min(HOLES) } else { 3 };
    let mut best: Option<(usize, Tray)> = None;
    let mut cur: Option<(usize, Tray)> = None;
    let mut stale = 0;
    loop {
        let mut t = match &cur {
            Some((_, t)) => t.clone(),
            None => empty_tray(w, h, lanes, rng),
        };
        // How many cells to leave free: about as many as before the change.
        let mut target = holes;
        if cur.is_some() {
            target = t.grid().iter().filter(|&&c| c == FREE).count().saturating_sub(1) + rng.below(3);
            for _ in 0..1 + rng.below(2) {
                if t.pos.len() > 2 {
                    let b = 1 + rng.below(t.pos.len() - 1);
                    t.pos.swap_remove(b);
                    t.shape.swap_remove(b);
                }
            }
        }
        let mut grid = t.grid();
        t.crowd(&mut grid, target.max(if lanes { 1 } else { 2 }), rng);
        let Some((space, dist)) = distances(&t, CAP) else {
            budget = budget.saturating_sub(CAP / 2);
            if cur.is_none() {
                holes = (holes - 1).max(3);
            }
            if budget == 0 {
                break;
            }
            continue;
        };
        budget = budget.saturating_sub(space.len() + 200);
        let far = *dist.iter().max().expect("not empty") as usize;
        if far > 0 && best.as_ref().is_none_or(|(f, _)| far > *f) {
            best = Some((far, t.clone()));
        }
        if far >= moves || budget == 0 {
            break;
        }
        if cur.as_ref().is_none_or(|(f, _)| far >= *f) {
            if cur.as_ref().is_none_or(|(f, _)| far > *f) {
                stale = 0;
            }
            // Go on from another of its solved positions.
            let solved: Vec<usize> = (0..space.len()).filter(|&i| dist[i] == 0).collect();
            t.pos = space.at(solved[rng.below(solved.len())]).to_vec();
            cur = Some((far, t));
        }
        stale += 1;
        if stale > STALE {
            stale = 0;
            cur = None;
        }
    }
    let (far, mut t) = best?;
    let (space, dist) = distances(&t, CAP).expect("listed before");
    let len = far.min(moves) as u8;
    let starts: Vec<usize> = (0..space.len()).filter(|&i| dist[i] == len).collect();
    let mut i = starts[rng.below(starts.len())];
    t.pos = space.at(i).to_vec();

    // Walk down the distances. Positions are numbered up to swaps of equal
    // blocks, so the moves are made on the tray itself.
    let mut walk = t.clone();
    let mut moves = Moves::new(vec![FREE; w * h]);
    let mut path = Vec::new();
    while dist[i] > 0 {
        moves.list(&walk, &walk.pos);
        let (hop, j) = moves
            .out
            .iter()
            .find_map(|&(b, to)| {
                // The same block in the listed position is the one standing there.
                let same =
                    (0..space.n).find(|&k| space.at(i)[k] == walk.pos[b as usize]).expect("same cells, same shapes");
                let j = space.find(&t, i, (same as u32, to)).expect("the list is complete");
                (dist[j] + 1 == dist[i]).then_some(((b, to), j))
            })
            .expect("some move leads nearer");
        walk.pos[hop.0 as usize] = hop.1;
        path.push(hop);
        i = j;
    }
    Some((t, path))
}

/// A large tray with a solution of about `moves` moves or more.
fn march(w: usize, h: usize, lanes: bool, moves: usize, rng: &mut Rng) -> (Tray, Vec<Hop>) {
    let mut best: Option<(Tray, Vec<Hop>)> = None;
    let wide = w.max(h) > NARROW;
    for i in 0..if wide { WIDE_TRIES } else { TRIES } {
        // Fuller from try to try, as that makes for longer solutions.
        let holes = if lanes { w * h * (40 - i * 20 / TRIES) / 100 } else { w * h / if wide { 8 } else { 10 } + 2 };
        let (t, path) = march_once(w, h, lanes, moves, holes, rng);
        let longest = best.as_ref().map_or(0, |(_, p)| p.len());
        if path.len() <= longest {
            continue;
        }
        let path = improve(&t, path);
        if path.len() > longest {
            let enough = path.len() >= moves;
            best = Some((t, path));
            if enough {
                break;
            }
        }
    }
    best.expect("no tray starts solved")
}

/// Look for a shorter solution than `path`: first with all blocks, which finds
/// any that is very short, then with only those that `path` moves.
fn improve(t: &Tray, path: Vec<Hop>) -> Vec<Hop> {
    let done = |pos: &[u32]| pos[0] == t.goal;
    // Listing all moves of a wide tray costs too much to be worth it.
    let wide = t.w.max(t.h) > NARROW;
    if !wide && let Some(short) = search(t, vec![FREE; t.w * t.h], (6_000_000 / t.pos.len()).min(20_000), done) {
        return short;
    }
    let cap = |n: usize| if wide { (2_000_000 / n).min(20_000) } else { 150_000 };
    with_blocks_of(t, &path, cap).unwrap_or(path)
}

/// A shortest solution that moves only the blocks `path` does, looking at no
/// more than `cap(number of blocks)` positions.
fn with_blocks_of(t: &Tray, path: &[Hop], cap: impl Fn(usize) -> usize) -> Option<Vec<Hop>> {
    let mut used: Vec<usize> = path.iter().map(|hop| hop.0 as usize).chain([0]).collect();
    used.sort_unstable();
    used.dedup();
    let mut base = t.grid();
    let sub = Tray {
        shape: used.iter().map(|&b| t.shape[b]).collect(),
        pos: used.iter().map(|&b| t.pos[b]).collect(),
        ..t.clone()
    };
    for &b in &used {
        t.cells(b, t.pos[b]).for_each(|c| base[c] = FREE);
    }
    base.iter_mut().filter(|c| **c != FREE).for_each(|c| *c = FIXED);
    let hops = search(&sub, base, cap(used.len()), |pos| pos[0] == t.goal)?;
    Some(hops.into_iter().map(|(b, to)| (used[b as usize] as u32, to)).collect())
}

fn march_once(w: usize, h: usize, lanes: bool, moves: usize, holes: usize, rng: &mut Rng) -> (Tray, Vec<Hop>) {
    let mut t = empty_tray(w, h, lanes, rng);
    let (gx, gy) = (t.goal as usize % w, t.goal as usize / w);
    let mut grid;
    if lanes {
        t.pos[0] = (gy * w) as u32;
        grid = t.grid();
        // Each block across the way costs at least one move.
        let mut columns: Vec<usize> = (2..w).collect();
        rng.shuffle(&mut columns);
        columns.truncate((moves - 1).min(((w - 2) * 3).div_ceil(4)));
        for x in columns {
            let room = gy.max(h - 1 - gy);
            let len = if room >= 3 && rng.below(5) < 2 { 3 } else { 2 };
            let y = (gy + 1).saturating_sub(rng.below(len) + 1).min(h - len);
            t.place(&mut grid, x, y, (1, len as u8));
        }
        // Keep the rest of the row clear while the other blocks go in.
        for x in 0..w {
            if grid[gy * w + x] == FREE {
                grid[gy * w + x] = FIXED;
            }
        }
    } else {
        // Start well away from the target.
        loop {
            let (x, y) = (rng.below(w - 1), rng.below(h - 1));
            if x.abs_diff(gx) + y.abs_diff(gy) >= (w + h) / 2 - 1 {
                t.pos[0] = (y * w + x) as u32;
                break;
            }
        }
        grid = t.grid();
    }
    t.crowd(&mut grid, holes, rng);

    // Find the way out stage by stage; `now` is the tray as the moves in
    // `path` leave it.
    let cap = if w.max(h) > NARROW { WIDE_STAGE_CAP } else { STAGE_CAP };
    let mut now = t.clone();
    let mut path: Vec<Hop> = Vec::new();
    // The picture of `now`, kept up to date: a stage only looks at its window.
    let mut grid = now.grid();
    let set = |t: &Tray, grid: &mut [u32], b: usize, at: u32, v: u32| t.cells(b, at).for_each(|c| grid[c] = v);
    while now.pos[0] != t.goal {
        let (mx, my) = (now.pos[0] as usize % w, now.pos[0] as usize / w);
        // Centre of the window, and how far it reaches.
        let (cx, cy, rx, ry) = if lanes {
            match (mx + 2..w).find(|&x| grid[gy * w + x] != FREE) {
                Some(x) => (x, gy, 3, 5),
                None => {
                    set(&now, &mut grid, 0, now.pos[0], FREE);
                    set(&now, &mut grid, 0, t.goal, 1);
                    now.pos[0] = t.goal;
                    path.push((0, t.goal));
                    continue;
                }
            }
        } else {
            (mx, my, 3, 3)
        };
        let (x0, y0) = (cx.saturating_sub(rx), cy.saturating_sub(ry));
        let (x1, y1) = ((cx + rx + 1).min(w), (cy + ry + 1).min(h));
        let (ww, wh) = (x1 - x0, y1 - y0);
        let global = |p: u32| ((y0 + p as usize / ww) * w + x0 + p as usize % ww) as u32;
        let local = |p: u32| ((p as usize / w - y0) * ww + p as usize % w - x0) as u32;
        // The blocks wholly inside, found by their corners.
        let mut inside: Vec<usize> = Vec::new();
        for y in y0..y1 {
            for x in x0..x1 {
                let v = grid[y * w + x];
                if v == FREE || v == FIXED {
                    continue;
                }
                let b = v as usize - 1;
                let (bw, bh) = (now.shape[b].0 as usize, now.shape[b].1 as usize);
                if now.pos[b] as usize == y * w + x && (b > 0 || !lanes) && x + bw <= x1 && y + bh <= y1 {
                    inside.push(b);
                }
            }
        }
        inside.sort_unstable();
        // Everything else stands still, and nothing leaves the window.
        let base = (0..ww * wh)
            .map(|c| {
                let v = grid[global(c as u32) as usize];
                if v != FREE && inside.binary_search(&(v as usize - 1)).is_err() { FIXED } else { FREE }
            })
            .collect();
        let sub = Tray {
            w: ww,
            h: wh,
            shape: inside.iter().map(|&b| now.shape[b]).collect(),
            pos: inside.iter().map(|&b| local(now.pos[b])).collect(),
            ..now.clone_empty()
        };
        let far = |p: u32| (p as usize % w).abs_diff(gx) + (p as usize / w).abs_diff(gy);
        let found = search(&sub, base, cap, |pos| {
            if lanes {
                // The way is clear as far as the obstacle's column.
                pos.iter().zip(&sub.shape).all(|(&p, &(_, bh))| {
                    let p = global(p) as usize;
                    let (x, y) = (p % w, p / w);
                    x > cx || y > gy || y + bh as usize <= gy
                })
            } else {
                far(global(pos[0])) < far(now.pos[0])
            }
        });
        match found {
            Some(hops) => {
                for (b, to) in hops {
                    let (b, to) = (inside[b as usize], global(to));
                    set(&now, &mut grid, b, now.pos[b], FREE);
                    set(&now, &mut grid, b, to, b as u32 + 1);
                    now.pos[b] = to;
                    path.push((b as u32, to));
                }
            }
            None => {
                // Take out a block near the obstacle, but not one that counts.
                let mut loose: Vec<usize> = inside
                    .iter()
                    .copied()
                    .filter(|&b| {
                        let y = t.pos[b] as usize / w;
                        b > 0 && !(lanes && y <= gy && y + t.shape[b].1 as usize > gy)
                    })
                    .collect();
                if loose.is_empty() {
                    loose = (1..now.pos.len()).collect();
                }
                let gone = loose[rng.below(loose.len())];
                let last = now.pos.len() - 1;
                set(&now, &mut grid, gone, now.pos[gone], FREE);
                for tray in [&mut t, &mut now] {
                    tray.pos.swap_remove(gone);
                    tray.shape.swap_remove(gone);
                }
                // The last block has taken its number.
                if gone != last {
                    set(&now, &mut grid, gone, now.pos[gone], gone as u32 + 1);
                }
                path.retain(|hop| hop.0 as usize != gone);
                for hop in &mut path {
                    if hop.0 as usize == last {
                        hop.0 = gone as u32;
                    }
                }
            }
        }
    }
    let path = shorten(&t, path);
    (t, path)
}

/// A tray being shoved apart, one cell and one block at a time.
struct Shover {
    now: Tray,
    grid: Vec<u32>,
    /// Cells that are being cleared, which nothing may enter.
    kept: Vec<bool>,
    /// Blocks waiting for room to move, which nothing may push.
    waiting: Vec<bool>,
    /// The steps made, as (block, where it was, where it went).
    done: Vec<(u32, u32, u32)>,
    left: usize,
}

impl Shover {
    fn put(&mut self, b: usize, to: u32) {
        let Shover { now, grid, .. } = self;
        now.cells(b, now.pos[b]).for_each(|c| grid[c] = FREE);
        now.cells(b, to).for_each(|c| grid[c] = b as u32 + 1);
        now.pos[b] = to;
    }

    fn undo(&mut self, mark: usize) {
        while self.done.len() > mark {
            let (b, from, _) = self.done.pop().expect("longer than the mark");
            self.put(b as usize, from);
        }
    }

    /// Move block `b` one cell in direction `d`, first pushing away whatever
    /// is there, through at most `depth` blocks in a row. On failure nothing
    /// has moved.
    fn push(&mut self, b: usize, d: usize, depth: usize, rng: &mut Rng) -> bool {
        let t = &self.now;
        let (dx, dy) = DIRS[d];
        let (bw, bh) = (t.shape[b].0 as isize, t.shape[b].1 as isize);
        let (x, y) = ((t.pos[b] as usize % t.w) as isize + dx, (t.pos[b] as usize / t.w) as isize + dy);
        if x < 0 || y < 0 || x + bw > t.w as isize || y + bh > t.h as isize || self.left == 0 {
            return false;
        }
        self.left -= 1;
        let to = (y as usize * t.w) + x as usize;
        // The cells it takes that it does not hold yet: two at most.
        let mut ahead = [0; 2];
        let mut n = 0;
        for c in t.cells(b, to as u32) {
            if self.grid[c] != b as u32 + 1 {
                if self.kept[c] {
                    return false;
                }
                ahead[n] = c;
                n += 1;
            }
        }
        let ahead = &ahead[..n];
        let mark = self.done.len();
        ahead.iter().for_each(|&c| self.kept[c] = true);
        self.waiting[b] = true;
        let clear = ahead.iter().all(|&c| self.clear(c, ahead, d, depth, rng));
        ahead.iter().for_each(|&c| self.kept[c] = false);
        self.waiting[b] = false;
        if clear {
            self.done.push((b as u32, self.now.pos[b], to as u32));
            self.put(b, to as u32);
        } else {
            self.undo(mark);
        }
        clear
    }

    /// Push the block on cell `c`, if any, until it is off all of `ahead`:
    /// onwards if it can, else to a side or back.
    fn clear(&mut self, c: usize, ahead: &[usize], d: usize, depth: usize, rng: &mut Rng) -> bool {
        let v = self.grid[c];
        if v == FREE {
            return true;
        }
        let b = v as usize - 1;
        if depth == 0 || self.waiting[b] {
            return false;
        }
        let side = 1 + 2 * rng.below(2);
        for turn in [0, side, 4 - side, 2] {
            let mark = self.done.len();
            // A block two cells long may have to go twice.
            for _ in 0..2 {
                if !self.push(b, (d + turn) % 4, depth - 1, rng) {
                    break;
                }
                if !ahead.iter().any(|&a| self.grid[a] == v) {
                    return true;
                }
            }
            self.undo(mark);
        }
        false
    }

    /// One step of the marked block, by the shortest chains that will do.
    fn step(&mut self, d: usize, rng: &mut Rng) -> bool {
        CHAIN.iter().any(|&depth| {
            self.left = SHOVES;
            self.push(0, d, depth, rng)
        })
    }
}

/// A large `free` tray and a way out of it that leaves every block in; `None`
/// if it jams, which only a very narrow tray is likely to.
fn shove(w: usize, h: usize, rng: &mut Rng) -> Option<(Tray, Vec<Hop>)> {
    let mut t = empty_tray(w, h, false, rng);
    let (gx, gy) = (t.goal as usize % w, t.goal as usize / w);
    // Start well away from the target.
    loop {
        let (x, y) = (rng.below(w - 1), rng.below(h - 1));
        if x.abs_diff(gx) + y.abs_diff(gy) >= (w + h) / 2 - 1 {
            t.pos[0] = (y * w + x) as u32;
            break;
        }
    }
    let mut grid = t.grid();
    let wide = w.max(h) > NARROW;
    t.crowd(&mut grid, w * h / if wide { 8 } else { 10 } + 2, rng);
    let mut s = Shover {
        now: t.clone(),
        grid,
        kept: vec![false; w * h],
        waiting: vec![false; t.pos.len()],
        done: Vec::new(),
        left: 0,
    };
    let mut jams = 0;
    while s.now.pos[0] != t.goal {
        let (x, y) = (s.now.pos[0] as usize % w, s.now.pos[0] as usize / w);
        let (across, down) = (x.abs_diff(gx), y.abs_diff(gy));
        let mut ways = [if gx > x { 0 } else { 2 }, if gy > y { 1 } else { 3 }];
        // The longer axis more often, so the way runs aslant.
        if rng.below(across + down) >= across {
            ways.swap(0, 1);
        }
        let needed = |d: usize| if d.is_multiple_of(2) { across > 0 } else { down > 0 };
        if ways.iter().any(|&d| needed(d) && s.step(d, rng)) {
            jams = 0;
            continue;
        }
        jams += 1;
        if jams > JAMS {
            return None;
        }
        // Jammed: stir the neighbourhood and try again.
        let near = |c: usize, span: usize, at: usize, rng: &mut Rng| {
            (at + rng.below(2 * span + 2)).saturating_sub(span).min(c - 1)
        };
        for _ in 0..8 {
            let c = near(h, 4, y, rng) * w + near(w, 4, x, rng);
            let v = s.grid[c];
            if v != FREE && v != 1 {
                s.left = SHOVES;
                s.push(v as usize - 1, rng.below(4), CHAIN[2], rng);
            }
        }
    }
    // The steps of one block in a row are one move.
    let mut path: Vec<Hop> = Vec::with_capacity(s.done.len());
    for &(b, _, to) in &s.done {
        match path.last_mut() {
            Some(last) if last.0 == b => last.1 = to,
            _ => path.push((b, to)),
        }
    }
    Some((t, path))
}

/// A tray being played through, with the buffers that takes, so that a
/// replay costs what its moves cover and not the size of the tray.
struct Player {
    pos: Vec<u32>,
    grid: Vec<u32>,
    /// For [`Player::route`]: the way on from each cell, `u8::MAX` if unseen.
    next: Vec<u8>,
    queue: Vec<u32>,
}

impl Player {
    fn new(t: &Tray) -> Player {
        Player { pos: t.pos.clone(), grid: t.grid(), next: vec![u8::MAX; t.w * t.h], queue: Vec::new() }
    }

    /// The straight slides that carry block `b` from where it stands to `to`.
    fn route(&mut self, t: &Tray, b: usize, to: u32) -> Option<Vec<(u8, u32)>> {
        let Player { pos, grid, next, queue } = self;
        // Breadth-first from the far end, so the way reads forwards.
        queue.clear();
        queue.push(to);
        next[to as usize] = 4;
        let mut head = 0;
        while head < queue.len() && next[pos[b] as usize] == u8::MAX {
            let p = queue[head];
            head += 1;
            for d in 0..4 {
                if let Some(q) = t.step(grid, b, p, d)
                    && next[q as usize] == u8::MAX
                {
                    next[q as usize] = (d as u8 + 2) % 4;
                    queue.push(q);
                }
            }
        }
        let mut p = pos[b];
        let mut out: Vec<(u8, u32)> = Vec::new();
        let found = loop {
            if p == to {
                break true;
            }
            let d = next[p as usize];
            if d == u8::MAX {
                break false;
            }
            match out.last_mut() {
                Some((last, dist)) if *last == d => *dist += 1,
                _ => out.push((d, 1)),
            }
            let Some(q) = t.step(grid, b, p, d as usize) else { break false };
            p = q;
        };
        queue.iter().for_each(|&c| next[c as usize] = u8::MAX);
        found.then_some(out)
    }

    /// Stand block `b` at `to`.
    fn put(&mut self, t: &Tray, b: usize, to: u32) {
        t.cells(b, self.pos[b]).for_each(|c| self.grid[c] = FREE);
        t.cells(b, to).for_each(|c| self.grid[c] = b as u32 + 1);
        self.pos[b] = to;
    }

    /// Play `path`, giving each move's slides to `each`; false if a move is
    /// blocked or the marked block does not end at the goal. The tray is left
    /// as it was.
    fn replay(&mut self, t: &Tray, path: &[Hop], mut each: impl FnMut(u32, Vec<(u8, u32)>)) -> bool {
        let mut done = 0;
        for &(b, to) in path {
            let Some(way) = self.route(t, b as usize, to) else { break };
            self.put(t, b as usize, to);
            each(b, way);
            done += 1;
        }
        let solved = done == path.len() && self.pos[0] == t.goal;
        // All moved blocks are lifted first, as their old places may overlap.
        let moved = || path[..done].iter().map(|hop| hop.0 as usize);
        moved().for_each(|b| t.cells(b, self.pos[b]).for_each(|c| self.grid[c] = FREE));
        for b in moved() {
            self.pos[b] = t.pos[b];
            t.cells(b, t.pos[b]).for_each(|c| self.grid[c] = b as u32 + 1);
        }
        solved
    }
}

/// Leave out moves the solution works without.
fn shorten(t: &Tray, mut path: Vec<Hop>) -> Vec<Hop> {
    let mut player = Player::new(t);
    let mut i = path.len();
    while i > 0 {
        i -= 1;
        let mut less = path.clone();
        less.remove(i);
        if player.replay(t, &less, |_, _| ()) {
            path = less;
            i = i.min(path.len());
        }
    }
    path
}

/// The solution as straight slides (block, direction, distance). The slides
/// of one move follow each other, and no block makes two moves in a row.
fn slides(t: &Tray, path: &[Hop]) -> Vec<(u32, u8, u32)> {
    let mut out = Vec::new();
    let ok = Player::new(t).replay(t, path, |b, way| out.extend(way.into_iter().map(|(d, n)| (b, d, n))));
    assert!(ok, "the solution plays");
    out
}

// ---------------------------------------------------------------------------
// Play

/// A block held by the pointer.
struct Grip {
    block: usize,
    /// From the block's corner to the pointer.
    dx: f32,
    dy: f32,
    /// Where the block stood at the press, and where the drag has left it.
    origin: u32,
    at: u32,
    dragged: bool,
}

/// A block picked up with the keyboard.
struct Held {
    block: usize,
    /// Where it stood when picked up, and where the arrows have left it.
    origin: u32,
    at: u32,
}

struct Blocks {
    tray: Tray,
    grid: Vec<u32>,
    /// Where the stored solution leaves every block.
    end: Vec<u32>,
    /// The start, and the moves of the stored solution from there.
    start: Vec<u32>,
    path: Vec<Hop>,
    moves: i64,
    grip: Option<Grip>,
    /// The block picked up with the keyboard.
    held: Option<Held>,
    cursor: Cursor,
    /// The last move, for its animation: the block, where it was, and the
    /// corner it turned on the way (one of the two ends if it went straight).
    slid: Option<(usize, u32, u32)>,
}

enum BlockMove {
    /// Take a block to a cell, changing the move count by this much.
    Put {
        block: usize,
        to: u32,
        count: i64,
        /// Whether to show it sliding: not while the pointer drags it, as it
        /// is already where the player put it.
        slide: bool,
    },
    /// Replace every block's place, and the move count.
    All(Vec<u32>, i64),
}

impl Blocks {
    fn read(desc: &[u8]) -> Result<Blocks, String> {
        let corrupt = || String::from("puzzle description is corrupt");
        let mut r = Reader::new(desc);
        let w = r.range(4, MAX_SIDE)?;
        let h = r.range(4, MAX_SIDE)?;
        let lanes = r.range(0, 1)? == 0;
        let (gx, gy) = (r.range(0, w - 2)?, r.range(0, h - 1)?);
        if lanes && gx != w - 2 || !lanes && gy > h - 2 {
            return Err(corrupt());
        }
        let n = r.range(1, w * h)?;
        let mut tray =
            Tray { w, h, lanes, goal: (gy * w + gx) as u32, shape: Vec::with_capacity(n), pos: Vec::with_capacity(n) };
        let mut grid = vec![FREE; w * h];
        let wide = w.max(h) > NARROW;
        let coord = |r: &mut Reader, side: usize| {
            if wide { r.range(0, side - 1) } else { r.u8().map(usize::from) }
        };
        for b in 0..n {
            let (x, y, s) = (coord(&mut r, w)?, coord(&mut r, h)?, r.u8()?);
            let shape = (s >> 4, s & 15);
            let fine = match (b, lanes) {
                (0, true) => shape == (2, 1) && y == gy,
                (0, false) => shape == (2, 2),
                (_, true) => matches!(shape, (2 | 3, 1) | (1, 2 | 3)),
                (_, false) => matches!(shape, (1 | 2, 1 | 2)),
            };
            if !fine || !tray.place(&mut grid, x, y, shape) {
                return Err(corrupt());
            }
        }
        if tray.pos[0] == tray.goal {
            return Err(corrupt());
        }
        // Play the solution through; it has to be legal and end at the goal.
        let mut end = tray.pos.clone();
        let mut moving = grid.clone();
        let mut path: Vec<Hop> = Vec::new();
        for _ in 0..r.range(1, desc.len())? {
            let b = r.range(0, n - 1)?;
            let s = r.u8()?;
            tray.cells(b, end[b]).for_each(|c| moving[c] = FREE);
            let dist = match s & 63 {
                0 => r.range(64, MAX_SIDE)?,
                d => d as usize,
            };
            for _ in 0..dist {
                end[b] = tray.step(&moving, b, end[b], (s >> 6) as usize).ok_or_else(corrupt)?;
            }
            tray.cells(b, end[b]).for_each(|c| moving[c] = b as u32 + 1);
            match path.last_mut() {
                Some(hop) if hop.0 as usize == b => hop.1 = end[b],
                _ => path.push((b as u32, end[b])),
            }
        }
        if end[0] != tray.goal {
            return Err(corrupt());
        }
        let cursor = Cursor::new(w, h).corner(WALL, WALL);
        let start = tray.pos.clone();
        Ok(Blocks { tray, grid, end, start, path, moves: 0, grip: None, held: None, cursor, slid: None })
    }

    /// Let the held block follow the pointer as far as it is free.
    fn follow(&mut self, x: f32, y: f32) -> Act<BlockMove> {
        let Some(g) = &mut self.grip else { return Act::None };
        let b = g.block;
        let p = self.tray.pos[b];
        if p != g.at {
            // Undone or solved under the pointer.
            self.grip = None;
            return Act::None;
        }
        let w = self.tray.w;
        let (bw, bh) = (self.tray.shape[b].0 as usize, self.tray.shape[b].1 as usize);
        let goal = |v: f32, max: usize| v.round().clamp(0.0, max as f32) as isize;
        let (tx, ty) = (goal(x - g.dx, w - bw), goal(y - g.dy, self.tray.h - bh));
        let mut at = p;
        loop {
            let (dx, dy) = (tx - (at as usize % w) as isize, ty - (at as usize / w) as isize);
            let along = (dx != 0).then_some(if dx > 0 { 0 } else { 2 });
            let down = (dy != 0).then_some(if dy > 0 { 1 } else { 3 });
            let order = if dx.abs() >= dy.abs() { [along, down] } else { [down, along] };
            let next = order.into_iter().flatten().find_map(|d| self.tray.step(&self.grid, b, at, d));
            match next {
                Some(to) => at = to,
                None => break,
            }
        }
        if at == p {
            return Act::None;
        }
        g.at = at;
        g.dragged = true;
        // The whole drag is one move, and none if it ends where it began.
        let count = (at != g.origin) as i64 - (p != g.origin) as i64;
        Act::Move(BlockMove::Put { block: b, to: at, count, slide: false })
    }

    /// The only cell a block can go to, if there is exactly one.
    fn only_step(&self, b: usize) -> Option<u32> {
        let at = self.tray.pos[b];
        let mut ways = (0..4).filter_map(|d| self.tray.step(&self.grid, b, at, d));
        let to = ways.next()?;
        if ways.next().is_some() {
            return None;
        }
        let on = (0..4).filter_map(|d| self.tray.step(&self.grid, b, to, d)).any(|p| p != at);
        (!on).then_some(to)
    }

    /// The block in the keyboard's hand, unless undo or solve has moved it.
    fn holding(&self) -> Option<usize> {
        self.held.as_ref().filter(|h| self.tray.pos[h.block] == h.at).map(|h| h.block)
    }

    fn key(&mut self, code: u32) -> Act<BlockMove> {
        // In the order of `DIRS`.
        let arrow = [key::RIGHT, key::DOWN, key::LEFT, key::UP].iter().position(|&k| k == code);
        if let (Some(d), Some(block)) = (arrow, self.holding()) {
            let at = self.tray.pos[block];
            let Some(to) = self.tray.step(&self.grid, block, at, d) else { return Act::None };
            let h = self.held.as_mut().expect("a block is held");
            h.at = to;
            let count = (to != h.origin) as i64 - (at != h.origin) as i64;
            self.cursor.key(code);
            return Act::Move(BlockMove::Put { block, to, count, slide: true });
        }
        match self.cursor.key(code) {
            Keyed::Press(i, button) => {
                if self.holding().is_some() {
                    self.held = None;
                    return Act::Redraw;
                }
                if button != Button::Left || self.grid[i] == FREE {
                    return Act::None;
                }
                let block = self.grid[i] as usize - 1;
                let at = self.tray.pos[block];
                let Some(to) = self.only_step(block) else {
                    self.held = Some(Held { block, origin: at, at });
                    return Act::Redraw;
                };
                // As a click does; the cursor goes along.
                let d = (0..4).find(|&d| self.tray.step(&self.grid, block, at, d) == Some(to)).expect("one step");
                self.cursor.key([key::RIGHT, key::DOWN, key::LEFT, key::UP][d]);
                Act::Move(BlockMove::Put { block, to, count: 1, slide: true })
            }
            Keyed::Moved => Act::Redraw,
            Keyed::Nothing => Act::None,
        }
    }

    /// Whether block `b` can slide from `at` straight along x, then along y,
    /// to `to` (or y first, with `across` false); the corner it turns if so.
    fn corner(&self, b: usize, mut at: u32, to: u32, across: bool) -> Option<u32> {
        let w = self.tray.w as u32;
        let turn = if across { at / w * w + to % w } else { to / w * w + at % w };
        for end in [turn, to] {
            while at != end {
                let d = match (at % w == end % w, end > at) {
                    (false, _) if end % w > at % w => 0,
                    (false, _) => 2,
                    (true, true) => 1,
                    (true, false) => 3,
                };
                at = self.tray.step(&self.grid, b, at, d)?;
            }
        }
        Some(turn)
    }

    fn colour(&self, v: u32, t: &Theme) -> u32 {
        match v {
            FREE => t.given,
            1 => t.err,
            // The palette's first colour is a red too close to the marked block's.
            b => PALETTE[1 + b as usize % (PALETTE.len() - 1)],
        }
    }
}

impl Rules for Blocks {
    type Move = BlockMove;

    /// Its red is the block to bring out.
    fn is_mistake(&self, _: [f32; 4]) -> bool {
        false
    }

    fn size(&self) -> (f32, f32) {
        (self.tray.w as f32 + 2.0 * WALL, self.tray.h as f32 + 2.0 * WALL)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let Some(b) = self.holding() else { return self.cursor.rect() };
        let (w, p) = (self.tray.w, self.tray.pos[b] as usize);
        let (x, y) = (WALL + (p % w) as f32, WALL + (p / w) as f32);
        let (bw, bh) = self.tray.shape[b];
        Some([x, y, x + bw as f32, y + bh as f32])
    }

    fn input(&mut self, input: &Input) -> Act<BlockMove> {
        match *input {
            Input::Down { x, y, button } => {
                self.grip = None;
                self.held = None;
                let (x, y) = (x - WALL, y - WALL);
                let w = self.tray.w;
                let cell = crate::game::cell_at(x, y, w, self.tray.h);
                let hidden = self.cursor.pointer(cell);
                if let (Button::Left, Some(c)) = (button, cell)
                    && self.grid[c] != FREE
                {
                    let block = self.grid[c] as usize - 1;
                    let at = self.tray.pos[block];
                    let (dx, dy) = (x - (at as usize % w) as f32, y - (at as usize / w) as f32);
                    self.grip = Some(Grip { block, dx, dy, origin: at, at, dragged: false });
                }
                Act::None.or_redraw(hidden)
            }
            Input::Key(code) => self.key(code),
            Input::Drag { x, y, button: Button::Left } => self.follow(x - WALL, y - WALL),
            Input::Up { x, y, button: Button::Left } => {
                let act = self.follow(x - WALL, y - WALL);
                let Some(g) = self.grip.take() else { return act };
                // A click, not a drag against something.
                let at = self.tray.pos[g.block];
                let (ox, oy) = ((at as usize % self.tray.w) as f32 + g.dx, (at as usize / self.tray.w) as f32 + g.dy);
                let still = (x - WALL - ox).abs() < 0.3 && (y - WALL - oy).abs() < 0.3;
                if !g.dragged
                    && still
                    && let Some(to) = self.only_step(g.block)
                {
                    return Act::Move(BlockMove::Put { block: g.block, to, count: 1, slide: true });
                }
                act
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &BlockMove) -> Option<String> {
        let BlockMove::Put { block, to, .. } = *mv else { return None };
        let w = self.tray.w;
        let at = |i: u32| format!("r{}c{}", i as usize / w + 1, i as usize % w + 1);
        Some(format!("{} to {}", at(*self.tray.pos.get(block)?), at(to)))
    }

    fn apply(&mut self, mv: BlockMove) -> BlockMove {
        match mv {
            BlockMove::Put { block, to, count, slide } => {
                // A way round more than one corner is shown as a straight line.
                let at = self.tray.pos[block];
                self.slid = slide.then(|| {
                    let turn = self.corner(block, at, to, true).or_else(|| self.corner(block, at, to, false));
                    (block, at, turn.unwrap_or(at))
                });
                let from = std::mem::replace(&mut self.tray.pos[block], to);
                self.tray.cells(block, from).for_each(|c| self.grid[c] = FREE);
                self.tray.cells(block, to).for_each(|c| self.grid[c] = block as u32 + 1);
                self.moves += count;
                BlockMove::Put { block, to: from, count: -count, slide: true }
            }
            BlockMove::All(pos, moves) => {
                let old = std::mem::replace(&mut self.tray.pos, pos);
                self.grid = self.tray.grid();
                self.slid = None;
                BlockMove::All(old, std::mem::replace(&mut self.moves, moves))
            }
        }
    }

    fn solved(&self) -> bool {
        self.tray.pos[0] == self.tray.goal
    }

    fn solve_move(&self) -> BlockMove {
        BlockMove::All(self.end.clone(), self.moves)
    }

    /// A shortest way if the tray is small or the way short; else what is left
    /// of the stored solution if the player is on it, or a way with the blocks
    /// that one moves, or back to the start.
    fn solve_steps(&self) -> Option<Vec<BlockMove>> {
        let t = &self.tray;
        let steps = |path: &[Hop]| -> Vec<BlockMove> {
            path.iter().map(|&(b, to)| BlockMove::Put { block: b as usize, to, count: 1, slide: true }).collect()
        };
        // Listing all moves of a wide tray costs too much to be worth it.
        let wide = t.w.max(t.h) > NARROW;
        let cap = (PLAY_WORK / t.pos.len()).min(CAP);
        let short = if wide { None } else { search(t, vec![FREE; t.w * t.h], cap, |pos| pos[0] == t.goal) };
        if let Some(path) = short {
            return Some(steps(&path));
        }
        let mut pos = self.start.clone();
        let mut off = pos.iter().zip(&t.pos).filter(|(a, b)| a != b).count();
        let mut rest = None;
        for (k, &(b, to)) in self.path.iter().enumerate() {
            if off == 0 {
                rest = Some(k);
            }
            let b = b as usize;
            off -= (pos[b] != t.pos[b]) as usize;
            pos[b] = to;
            off += (pos[b] != t.pos[b]) as usize;
        }
        if let Some(k) = rest {
            return Some(steps(&self.path[k..]));
        }
        if let Some(path) = with_blocks_of(t, &self.path, |n| (PLAY_WORK / n).min(CAP)) {
            return Some(steps(&path));
        }
        Some([BlockMove::All(self.start.clone(), 0)].into_iter().chain(steps(&self.path)).collect())
    }

    fn status(&self) -> String {
        let s = if self.moves == 1 { "" } else { "s" };
        format!("{} move{s} (shortest known {})", self.moves, self.path.len())
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 1.0);
        self.marks(v, t, c, 1.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.slid.is_some() { SLIDE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, t);
        self.marks(v, th, c, t);
    }
}

impl Blocks {
    /// The corner of block `b` in tray cells, `done` of the way through the
    /// last move.
    fn on_the_way(&self, b: usize, from: u32, turn: u32, done: f32) -> (f32, f32) {
        let w = self.tray.w;
        let xy = |p: u32| ((p as usize % w) as f32, (p as usize / w) as f32);
        let (a, m, z) = (xy(from), xy(turn), xy(self.tray.pos[b]));
        let length = |p: (f32, f32), q: (f32, f32)| (q.0 - p.0).hypot(q.1 - p.1);
        let (first, second) = (length(a, m), length(m, z));
        let gone = done * (first + second);
        let (p, q, f) = if gone < first { (a, m, gone / first) } else { (m, z, (gone - first) / second.max(1.0)) };
        (p.0 + (q.0 - p.0) * f, p.1 + (q.1 - p.1) * f)
    }

    /// Block `b` with its corner at (`x`, `y`) on the canvas.
    fn block(&self, b: usize, x: f32, y: f32, scale: f32, t: &Theme, c: &mut Canvas) {
        let inset = if scale >= 5.0 { 0.06 } else { 0.0 };
        let (bw, bh) = (self.tray.shape[b].0 as f32, self.tray.shape[b].1 as f32);
        c.rect(x + inset, y + inset, bw - 2.0 * inset, bh - 2.0 * inset, self.colour(b as u32 + 1, t));
        if b == 0 {
            c.disc(x + bw / 2.0, y + bh / 2.0, 0.2, t.cell);
        }
    }

    /// What the keyboard shows: a frame round the held block, and the cursor.
    fn marks(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        if let Some(b) = self.holding() {
            let w = self.tray.w;
            let p = self.tray.pos[b] as usize;
            let (x, y) = match self.slid.filter(|m| m.0 == b && done < 1.0) {
                Some((_, from, turn)) => self.on_the_way(b, from, turn, done),
                None => ((p % w) as f32, (p / w) as f32),
            };
            let (x, y) = (WALL + x, WALL + y);
            let (bw, bh) = (self.tray.shape[b].0 as f32, self.tray.shape[b].1 as f32);
            // At least a few pixels wide on the largest trays.
            let unit = (2.0 / (0.08 * c.tiny(v).unwrap_or(v.scale))).max(1.0);
            for (inset, width, colour) in [(0.08, 0.08, t.accent), (0.15, 0.05, t.cell)] {
                let (inset, width) = (inset * unit, width * unit);
                let (a, z) = (x + inset, x + bw - inset);
                let (top, bottom) = (y + inset, y + bh - inset);
                c.line(a - width / 2.0, top, z + width / 2.0, top, width, colour);
                c.line(a - width / 2.0, bottom, z + width / 2.0, bottom, width, colour);
                c.line(a, top, a, bottom, width, colour);
                c.line(z, top, z, bottom, width, colour);
            }
        }
        self.cursor.draw(v, t, c);
    }

    /// The tray with the last move `done` of the way through, 1 being at rest.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        let (w, h) = (self.tray.w, self.tray.h);
        let (fw, fh) = (w as f32, h as f32);
        let inner = View { x0: v.x0 - WALL, y0: v.y0 - WALL, x1: v.x1 - WALL, y1: v.y1 - WALL, scale: v.scale };
        let (x0, y0, x1, y1, s) = inner.cells(w, h);
        let (gx, gy) = ((self.tray.goal as usize % w) as f32, (self.tray.goal as usize / w) as f32);

        // The wall, and the tray's floor in it.
        c.rect(0.0, 0.0, fw + 2.0 * WALL, fh + 2.0 * WALL, t.grid_bold);
        c.rect(WALL, WALL, fw, fh, t.given);
        if self.tray.lanes {
            c.rect(WALL + fw, WALL + gy, WALL, 1.0, t.good);
        } else {
            c.rect(WALL + gx, WALL + gy, 2.0, 2.0, t.good_bg);
        }
        if s > 1 {
            for y in (y0..y1).step_by(s) {
                for x in (x0..x1).step_by(s) {
                    let cell = self.grid[y * w + x];
                    if cell != FREE {
                        let (cw, ch) = (s.min(w - x) as f32, s.min(h - y) as f32);
                        c.rect(WALL + x as f32, WALL + y as f32, cw, ch, self.colour(cell, t));
                    }
                }
            }
            // The marked block and where it has to go would be lost among the
            // samples: both are drawn at least a few pixels large.
            let least = 9.0 / v.scale;
            let mark = |c: &mut Canvas, x: f32, y: f32, (bw, bh): (f32, f32), colour: u32| {
                let (mw, mh) = (bw.max(least), bh.max(least));
                let (x, y) = (x + (bw - mw) / 2.0, y + (bh - mh) / 2.0);
                // Kept on the canvas.
                let (x, y) = (x.min(fw + 2.0 * WALL - mw).max(0.0), y.min(fh + 2.0 * WALL - mh).max(0.0));
                c.rect(x, y, mw, mh, colour);
            };
            if self.tray.lanes {
                mark(c, WALL + fw, WALL + gy, (WALL, 1.0), t.good);
            } else {
                mark(c, WALL + gx, WALL + gy, (2.0, 2.0), t.good);
            }
            let p = self.tray.pos[0] as usize;
            let size = (self.tray.shape[0].0 as f32, self.tray.shape[0].1 as f32);
            mark(c, WALL + (p % w) as f32, WALL + (p / w) as f32, size, t.err);
            return;
        }
        if v.scale >= 10.0 {
            for x in x0.max(1)..x1 {
                c.line(WALL + x as f32, WALL + y0 as f32, WALL + x as f32, WALL + y1 as f32, 0.0, t.grid);
            }
            for y in y0.max(1)..y1 {
                c.line(WALL + x0 as f32, WALL + y as f32, WALL + x1 as f32, WALL + y as f32, 0.0, t.grid);
            }
        }
        let moving = self.slid.filter(|_| done < 1.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let cell = self.grid[y * w + x];
                if cell == FREE {
                    continue;
                }
                let b = cell as usize - 1;
                let (bx, by) = (self.tray.pos[b] as usize % w, self.tray.pos[b] as usize / w);
                // Once per block, at its first cell in view.
                if x != bx.max(x0) || y != by.max(y0) || moving.is_some_and(|m| m.0 == b) {
                    continue;
                }
                self.block(b, WALL + bx as f32, WALL + by as f32, v.scale, t, c);
            }
        }
        // Drawn wherever it is: its new place may be just out of view.
        if let Some((b, from, turn)) = moving {
            let (x, y) = self.on_the_way(b, from, turn, done);
            self.block(b, WALL + x, WALL + y, v.scale, t, c);
        }
        if !self.tray.lanes {
            let (x, y, width) = (WALL + gx, WALL + gy, 0.1);
            let e = width / 2.0;
            c.line(x - e, y, x + 2.0 + e, y, width, t.good);
            c.line(x - e, y + 2.0, x + 2.0 + e, y + 2.0, width, t.good);
            c.line(x, y - e, x, y + 2.0 + e, width, t.good);
            c.line(x + 2.0, y - e, x + 2.0, y + 2.0 + e, width, t.good);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use std::collections::{HashSet, VecDeque};

    const SMALL: [&str; 5] = [
        "w=6,h=6,style=lanes,moves=8",
        "w=6,h=6,style=lanes,moves=16",
        "w=8,h=8,style=lanes,moves=12",
        "w=4,h=5,style=free,moves=20",
        "w=4,h=4,style=lanes,moves=4",
    ];
    const LARGE: [&str; 6] = [
        "w=12,h=12,style=lanes,moves=20",
        "w=40,h=30,style=lanes,moves=10",
        "w=40,h=4,style=lanes,moves=30",
        "w=10,h=10,style=free,moves=20",
        "w=40,h=40,style=free,moves=20",
        "w=41,h=41,style=free,moves=20",
    ];

    fn make(params: &str, seed: u64) -> (Vec<u8>, Blocks) {
        let p = Params::parse(&SPEC, params).unwrap();
        let desc = SlidingBlocks.generate(&p, &mut Rng::new(seed)).unwrap();
        let game = Blocks::read(&desc).unwrap();
        (desc, game)
    }

    /// The stored slides as (block, direction, distance).
    fn stored(desc: &[u8]) -> Vec<(usize, usize, usize)> {
        let mut r = Reader::new(desc);
        let mut head = [0; 5];
        head.iter_mut().for_each(|v| *v = r.var().unwrap());
        for _ in 0..r.var().unwrap() {
            if head[0].max(head[1]) > NARROW as u64 {
                r.var().unwrap();
                r.var().unwrap();
            } else {
                r.take(2).unwrap();
            }
            r.u8().unwrap();
        }
        let count = r.var().unwrap();
        (0..count)
            .map(|_| {
                let b = r.var().unwrap() as usize;
                let s = r.u8().unwrap();
                (b, (s >> 6) as usize, (s & 63) as usize)
            })
            .collect()
    }

    /// Shortest solution by a plain search: positions compared whole, one block
    /// stepped cell by cell through a picture of the tray.
    fn plain_shortest(g: &Blocks) -> usize {
        let t = &g.tray;
        let (w, h) = (t.w as i32, t.h as i32);
        let n = t.pos.len();
        let start: Vec<(i32, i32)> = t.pos.iter().map(|&p| (p as i32 % w, p as i32 / w)).collect();
        let goal = (t.goal as i32 % w, t.goal as i32 / w);
        let size = |b: usize| (t.shape[b].0 as i32, t.shape[b].1 as i32);
        // Equal blocks may swap places: compare sorted (size, place) lists.
        let key = |s: &[(i32, i32)]| {
            let mut k: Vec<[u8; 5]> =
                (0..n).map(|b| [(b > 0) as u8, size(b).0 as u8, size(b).1 as u8, s[b].0 as u8, s[b].1 as u8]).collect();
            k.sort_unstable();
            k
        };
        let mut seen = HashSet::from([key(&start)]);
        let mut queue = VecDeque::from([(start, 0)]);
        while let Some((s, d)) = queue.pop_front() {
            if s[0] == goal {
                return d;
            }
            for b in 0..n {
                let (bw, bh) = size(b);
                let fits = |x: i32, y: i32| {
                    x >= 0
                        && y >= 0
                        && x + bw <= w
                        && y + bh <= h
                        && (0..n).all(|o| {
                            let ((ox, oy), (ow, oh)) = (s[o], size(o));
                            o == b || x + bw <= ox || ox + ow <= x || y + bh <= oy || oy + oh <= y
                        })
                };
                let mut reach = vec![s[b]];
                let mut i = 0;
                while i < reach.len() {
                    let (x, y) = reach[i];
                    i += 1;
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        if t.lanes && (dx != 0) != (bw > 1) {
                            continue;
                        }
                        let to = (x + dx, y + dy);
                        if fits(to.0, to.1) && !reach.contains(&to) {
                            reach.push(to);
                            let mut next = s.clone();
                            next[b] = to;
                            if seen.insert(key(&next)) {
                                queue.push_back((next, d + 1));
                            }
                        }
                    }
                }
            }
        }
        panic!("no solution");
    }

    #[test]
    fn small_trays_have_the_length_asked_for() {
        for (params, want) in SMALL.iter().zip([8, 16, 12, 20, 4]) {
            for seed in 0..2 {
                let (_, g) = make(params, seed);
                assert_eq!(g.path.len(), want, "{params} {seed}");
                assert_eq!(plain_shortest(&g), g.path.len(), "{params} {seed}");
            }
        }
    }

    #[test]
    fn wide_lanes_need_the_moves_asked_for() {
        for seed in 0..5 {
            let (_, g) = make("w=40,h=30,style=lanes,moves=10", seed);
            let row = g.tray.goal as usize / g.tray.w;
            let ahead = &g.grid[row * g.tray.w + g.tray.pos[0] as usize % g.tray.w + 2..(row + 1) * g.tray.w];
            // One move for each block across the way, one for the marked block.
            assert!(ahead.iter().filter(|&&c| c != FREE).count() + 1 >= 10);
            assert!(g.path.len() >= 10);
        }
    }

    /// Drag block by block through the stored solution with real input.
    #[test]
    fn dragging_the_stored_solution_wins() {
        for params in SMALL.iter().chain(&LARGE) {
            for seed in 0..3 {
                let (desc, g) = make(params, seed);
                let w = g.tray.w;
                let mut at: Vec<(f32, f32)> =
                    g.tray.pos.iter().map(|&p| ((p as usize % w) as f32, (p as usize / w) as f32)).collect();
                let mut game = crate::load("slidingblocks", &desc).unwrap();
                let slides = stored(&desc);
                let button = Button::Left;
                for (i, &(b, d, dist)) in slides.iter().enumerate() {
                    assert!(!game.solved());
                    let (x, y) = (at[b].0 + WALL + 0.5, at[b].1 + WALL + 0.5);
                    if i == 0 || slides[i - 1].0 != b {
                        game.input(&Input::Down { x, y, button });
                    }
                    let (dx, dy) = (DIRS[d].0 as f32 * dist as f32, DIRS[d].1 as f32 * dist as f32);
                    assert!(game.input(&Input::Drag { x: x + dx, y: y + dy, button }), "{params} {seed}");
                    at[b] = (at[b].0 + dx, at[b].1 + dy);
                    if slides.get(i + 1).is_none_or(|next| next.0 != b) {
                        game.input(&Input::Up { x: x + dx, y: y + dy, button });
                    }
                }
                assert!(game.solved(), "{params} {seed}");
                assert_eq!(game.status(), format!("{0} moves (shortest known {0})", g.path.len()));
                // Each drag is one undo.
                for _ in 0..g.path.len() {
                    assert!(game.undo());
                }
                assert!(!game.can_undo());
            }
        }
    }

    fn hash(desc: &[u8]) -> u64 {
        desc.iter().fold(0xcbf29ce484222325, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3))
    }

    /// Lengths and hashes of descriptions made when sides stopped at 200, but for
    /// the large `free` tray, which [`shove`] makes now.
    #[test]
    fn descriptions_up_to_200_are_as_they_were() {
        for (params, seed, len, was) in [
            ("w=6,h=6,style=lanes,moves=16", 1, 75, 0x627a98a3d3864b28),
            ("w=4,h=5,style=free,moves=20", 2, 77, 0x6d0ea1863c414f45),
            ("w=12,h=12,style=lanes,moves=20", 3, 183, 0x8ba708d464817245),
            ("w=40,h=30,style=lanes,moves=10", 4, 1006, 0x8a98723b593904b),
            ("w=10,h=10,style=free,moves=20", 5, 240, 0xeae2d6e8851a55f0),
            ("w=40,h=40,style=free,moves=20", 6, 2693, 0xaa2cb4746b3dd9db),
            ("w=200,h=200,style=lanes,moves=10", 7, 30966, 0xd5956eb80b270dbc),
            ("w=200,h=12,style=free,moves=20", 8, 12884, 0x7e7586ac61709a92),
            ("w=4,h=200,style=lanes,moves=12", 9, 798, 0xe924d710d6e6f2ff),
            ("w=200,h=4,style=lanes,moves=100", 11, 711, 0xc965bfc0935f3c8e),
        ] {
            let (desc, _) = make(params, seed);
            assert_eq!((desc.len(), hash(&desc)), (len, was), "{params} {seed}");
        }
    }

    #[test]
    fn the_widest_trays_go_round() {
        for params in ["w=1000,h=1000,style=lanes,moves=200", "w=1000,h=40,style=free,moves=20"] {
            let (desc, g) = make(params, 1);
            let mut game = crate::load("slidingblocks", &desc).unwrap();
            assert!(game.solve() && game.solved(), "{params}");
            assert!(game.undo() && !game.solved());
            assert_eq!(Blocks::read(&desc).unwrap().tray.pos, g.tray.pos);
        }
    }

    #[test]
    fn a_block_in_the_far_corner_moves_and_comes_back() {
        let mut d = Writer::new();
        for v in [1000, 1000, 0, 998, 500, 2] {
            d.var(v);
        }
        // The marked block, and one two cells short of the far corner.
        for (x, y) in [(0, 500), (997, 999)] {
            d.var(x);
            d.var(y);
            d.u8(0x21);
        }
        // One slide: the marked block 998 cells right.
        for v in [1, 0, 0, 998] {
            d.var(v);
        }
        let mut g = Blocks::read(&d.0).unwrap();
        let start = g.grid.clone();
        let button = Button::Left;
        let (x, y) = (997.5 + WALL, 999.5 + WALL);
        g.input(&Input::Down { x, y, button });
        let Act::Move(mv) = g.input(&Input::Drag { x: x + 2.0, y, button }) else { panic!("the block moves") };
        let back = g.apply(mv);
        assert_eq!((g.tray.pos[1], g.moves), (999 * 1000 + 998, 1));
        g.apply(back);
        assert_eq!((g.tray.pos[1], g.moves), (999 * 1000 + 997, 0));
        assert_eq!(g.grid, start);
    }

    /// A 4x4 lanes tray: the marked block at (0, 1), an upright bar from (2, 0)
    /// in its way, and a low bar from (1, 3) that keeps the upright one from
    /// going down far enough. Shortest: low bar left, upright bar
    /// down two, marked block out.
    fn tiny() -> Blocks {
        let desc = [4, 4, 0, 2, 1, 3, 0, 1, 0x21, 2, 0, 0x12, 1, 3, 0x21, 3, 2, 2 << 6 | 1, 1, 1 << 6 | 2, 0, 2];
        Blocks::read(&desc).unwrap()
    }

    fn drag(game: &mut dyn Game, from: (f32, f32), to: (f32, f32)) -> bool {
        let button = Button::Left;
        game.input(&Input::Down { x: from.0 + WALL, y: from.1 + WALL, button });
        let moved = game.input(&Input::Drag { x: to.0 + WALL, y: to.1 + WALL, button });
        game.input(&Input::Up { x: to.0 + WALL, y: to.1 + WALL, button });
        moved
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("slidingblocks", "", "keys").unwrap();
        let g = Blocks::read(&desc).unwrap();
        let w = g.tray.w;
        let mut pos: Vec<usize> = g.tray.pos.iter().map(|&p| p as usize).collect();
        let mut game = crate::load("slidingblocks", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let (mut at, mut held) = (0, None);
        for (b, d, dist) in stored(&desc) {
            assert!(!game.solved());
            let step = DIRS[d].1 * w as isize + DIRS[d].0;
            let mut left = dist;
            if held != Some(b) {
                if held.take().is_some() {
                    let here = at;
                    press_at(&mut *game, w, &mut at, here, key::ENTER);
                }
                let before = game.status();
                press_at(&mut *game, w, &mut at, pos[b], key::ENTER);
                if game.status() == before {
                    held = Some(b);
                } else {
                    // Its only move: Enter has made it.
                    assert_eq!(dist, 1);
                    at = (at as isize + step) as usize;
                    pos[b] = at;
                    left = 0;
                }
            }
            for _ in 0..left {
                assert!(game.input(&Input::Key([key::RIGHT, key::DOWN, key::LEFT, key::UP][d])));
                at = (at as isize + step) as usize;
                pos[b] = at;
            }
        }
        assert!(game.solved(), "{}", game.status());
        assert_eq!(game.status(), format!("{0} moves (shortest known {0})", g.path.len()));
    }

    #[test]
    fn blocks_stop_at_blocks_and_walls() {
        let mut g = Session::new(tiny());
        assert_eq!(g.status(), "0 moves (shortest known 3)");
        // The marked block cannot pass the bar, nor leave its lane.
        assert!(!drag(&mut g, (0.5, 1.5), (3.5, 1.5)));
        assert!(!drag(&mut g, (0.5, 1.5), (0.5, 3.5)));
        // The bar stops on top of the one below it: one cell, not two.
        assert!(drag(&mut g, (2.5, 0.5), (2.5, 9.0)));
        assert_eq!(g.status(), "1 move (shortest known 3)");
        assert!(g.undo());
        // The low bar stops at the wall.
        assert!(drag(&mut g, (1.5, 3.5), (-5.0, 3.5)));
        assert!(drag(&mut g, (2.5, 0.5), (2.5, 2.5)));
        assert!(!g.solved());
        assert!(drag(&mut g, (0.5, 1.5), (9.0, 1.5)));
        assert!(g.solved());
        assert_eq!(g.status(), "3 moves (shortest known 3)");
    }

    #[test]
    fn the_default_is_one_of_the_presets() {
        let encoded = |params: &str| Params::parse(&SPEC, params).unwrap().encode();
        assert!(SlidingBlocks.presets().iter().any(|&(_, params)| encoded(params) == encoded("")));
    }

    #[test]
    fn a_slide_is_seen_halfway_and_ends_at_rest() {
        let shot = |g: &Session<Blocks>, t: Option<f32>| {
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: 4.7, y1: 4.7, scale: 40.0 }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        let seen = |g: &Session<Blocks>| {
            assert_eq!(g.anim_ms(), SLIDE_MS);
            assert_ne!(shot(g, Some(0.5)), shot(g, None));
            assert_eq!(shot(g, Some(1.0)), shot(g, None));
        };
        let mut g = Session::new(tiny());
        assert_eq!(g.anim_ms(), 0);
        // A drag already shows the block moving; undoing it does not.
        assert!(drag(&mut g, (1.5, 3.5), (0.5, 3.5)));
        assert_eq!(g.anim_ms(), 0);
        assert!(g.undo());
        seen(&g);
        assert!(g.redo());
        seen(&g);
        // A click, from the start position again.
        assert!(g.undo());
        let (x, y, button) = (2.5 + WALL, 0.5 + WALL, Button::Left);
        g.input(&Input::Down { x, y, button });
        assert!(g.input(&Input::Up { x, y, button }));
        seen(&g);
        assert!(g.undo());
        seen(&g);
        g.solve();
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn a_click_makes_the_only_move_and_a_returned_drag_is_free() {
        let mut g = Session::new(tiny());
        let button = Button::Left;
        let click = |g: &mut Session<Blocks>, x: f32, y: f32| {
            g.input(&Input::Down { x: x + WALL, y: y + WALL, button });
            g.input(&Input::Up { x: x + WALL, y: y + WALL, button })
        };
        // The low bar can go either way; the vertical one only down by one.
        assert!(!click(&mut g, 1.5, 3.5));
        assert!(click(&mut g, 2.5, 0.5));
        assert_eq!(g.status(), "1 move (shortest known 3)");
        assert!(g.undo());
        // There and back in one drag.
        g.input(&Input::Down { x: 1.5 + WALL, y: 3.5 + WALL, button });
        assert!(g.input(&Input::Drag { x: 2.5 + WALL, y: 3.5 + WALL, button }));
        assert_eq!(g.status(), "1 move (shortest known 3)");
        assert!(g.input(&Input::Drag { x: 1.5 + WALL, y: 3.5 + WALL, button }));
        g.input(&Input::Up { x: 1.5 + WALL, y: 3.5 + WALL, button });
        assert_eq!(g.status(), "0 moves (shortest known 3)");
    }

    /// The share of empty cells within 2 cells of the marked block's route,
    /// over the share on the whole tray.
    fn corridor(desc: &[u8]) -> f64 {
        let g = Blocks::read(desc).unwrap();
        let t = &g.tray;
        let mut at = t.pos[0] as usize;
        let mut near = vec![false; t.w * t.h];
        let mut mark = |at: usize| {
            let (x, y) = (at % t.w, at / t.w);
            for ny in y.saturating_sub(2)..(y + 4).min(t.h) {
                for nx in x.saturating_sub(2)..(x + 4).min(t.w) {
                    near[ny * t.w + nx] = true;
                }
            }
        };
        mark(at);
        for (b, d, dist) in stored(desc) {
            if b == 0 {
                for _ in 0..dist {
                    at = (at as isize + DIRS[d].0 + DIRS[d].1 * t.w as isize) as usize;
                    mark(at);
                }
            }
        }
        let share = |all: bool| {
            let cells = (0..t.w * t.h).filter(|&c| all || near[c]);
            let n = cells.clone().count();
            cells.filter(|&c| g.grid[c] == FREE).count() as f64 / n as f64
        };
        share(false) / share(true)
    }

    #[test]
    fn large_free_trays_have_no_empty_way() {
        for (params, seed) in [
            ("w=200,h=200,style=free,moves=20", 1),
            ("w=200,h=200,style=free,moves=20", 2),
            ("w=200,h=200,style=free,moves=20", 3),
            ("w=200,h=12,style=free,moves=20", 4),
            ("w=41,h=41,style=free,moves=20", 5),
        ] {
            let (desc, g) = make(params, seed);
            let ratio = corridor(&desc);
            eprintln!("{params} {seed}: ratio {ratio:.2}, {} moves", g.path.len());
            assert!((0.7..1.3).contains(&ratio), "{params} {seed}: {ratio}");
            let mut game = crate::load("slidingblocks", &desc).unwrap();
            assert!(game.solve() && game.solved(), "{params} {seed}");
        }
    }

    #[test]
    fn solve_goes_on_by_a_shortest_way() {
        use crate::puzzles::rowshift::solve_after;
        for params in ["w=6,h=6,style=lanes,moves=12", "w=4,h=5,style=free,moves=12", "w=12,h=12,moves=12"] {
            for seed in 0..3 {
                let (desc, g) = make(params, seed);
                let (entries, moves) = solve_after("slidingblocks", params, &desc, &[]);
                assert!(entries == moves && moves <= g.path.len(), "{params} {seed}");
                // Halfway by the keyboard: no more than what is left.
                let mut h = Blocks::read(&desc).unwrap();
                let half = g.path.len() / 2;
                for &(b, to) in &g.path[..half] {
                    h.apply(BlockMove::Put { block: b as usize, to, count: 1, slide: true });
                }
                assert!(h.solve_steps().unwrap().len() <= g.path.len() - half, "{params} {seed}");
                // A move off the way and back takes one more at most.
                let wrong = (0..h.tray.pos.len()).find_map(|b| Some((b, h.only_step(b)?)));
                if let Some((block, to)) = wrong {
                    h.apply(BlockMove::Put { block, to, count: 1, slide: true });
                    for mv in h.solve_steps().unwrap() {
                        h.apply(mv);
                    }
                    assert!(h.solved());
                }
            }
        }
        // A wide tray is not searched as a whole: the rest of the stored way.
        let (desc, g) = make("w=210,h=12,style=lanes,moves=8", 1);
        assert_eq!(solve_after("slidingblocks", "", &desc, &[]).1, g.path.len());
    }
}
