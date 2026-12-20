//! Nearest Corner: draw one closed loop through cell centres that passes every
//! number; a number is the distance to the nearest corner of the loop, looking
//! straight up, down, left and right from it.
//!
//! The rules are this collection's own. The number's own cell does not count,
//! so a number may itself sit on a corner, and the look goes on through the
//! lines between. A number says two things: no cell nearer than that, in four
//! directions, is a corner, and at least one of the (up to) four cells at that
//! distance is. Large numbers keep much of the board straight, and both meet:
//! a cell that may not be a corner passes on a line it is given.
//!
//! The solver keeps for every cell the ways the loop can still run there: not
//! at all, two straight ones, four corners ([`Solver::run`]). Easy: these, with
//! the numbers. Normal: also, two ends of one line are not joined while
//! something is left outside. Hard: also, a line is there (or not) if the
//! opposite soon fails ([`Solver::suppose`]).
//!
//! The generator grows a blob of dual squares and lets its border, the loop,
//! settle where few cells are corners and few are left out ([`blob`]). With a
//! number in every loop cell it mends the places that still leave a choice
//! ([`full`]). Then numbers are taken away, at most one a round in each block
//! of the board, with one solve a round; where the solver gets stuck, numbers
//! of that round are put back ([`thin`]). So every board is one the solver
//! finishes, which proves the loop unique.
//!
//! The play is Masyu's ([`LoopGame`]). A number dims when it is right and turns
//! red when the lines already break it.

use super::masyu::{CORRUPT, Clues, Grid, Look, LoopGame, boundary, read_loop, simple, write_loop};
use crate::work::tick;
use crate::{Canvas, Game, ParamSpec, Params, Puzzle, Reader, Rng, Session, Theme, View, Writer};

pub struct NearestCorner;

const MAX_SIDE: usize = 300;
/// The largest number shown. A cell with no corner that near gets none.
const FAR: usize = 9;

const EASY: usize = 0;
const NORMAL: usize = 1;
const HARD: usize = 2;

/// An easy board keeps a number in at least one of this many cells.
const EASY_KEEP: usize = 4;
/// How often each square is looked at while the loop settles, and what a cell
/// left out and a corner cost it.
const SWEEPS: usize = 30;
const LEFT_OUT: i32 = 2;
const CORNER_COST: i32 = 5;
/// How often a fully numbered loop is mended before another is grown, and how
/// many are grown.
const MENDS: usize = 200;
const LOOPS: usize = 200;
/// How far around a stuck cell the loop settles anew, and how many squares are looked at.
const STIR: usize = 3;
const STIRS: usize = 40;
/// The side of the blocks that lose one number a round.
const BLOCK: usize = 8;
/// How often at most the numbers left are gone through.
const PASSES: usize = 8;
/// A hard board is gone through as often as makes up this many cells, but once at least.
const HARD_CELLS: usize = 20_000;
/// How many cells are looked at to see where a supposed line leads.
const FOLLOW: usize = 40;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 5, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 5, MAX_SIDE as i64, 7),
    ParamSpec::choice("diff", "Difficulty", &["easy", "normal", "hard"], EASY as i64),
];

impl Puzzle for NearestCorner {
    fn id(&self) -> &'static str {
        "nearestcorner"
    }
    fn name(&self) -> &'static str {
        "Nearest Corner"
    }
    fn blurb(&self) -> &'static str {
        "Draw one closed loop through the cell centres that passes every number. Each number is the distance to the \
         nearest corner of the loop, looking straight up, down, left and right from it."
    }
    fn help(&self) -> &'static str {
        "A 3 says that no cell one or two steps from it in its row and column is a corner of the loop, and that at \
         least one cell three steps away is. Its own cell does not count: the loop may go straight there or turn. \
         Lines in between do not block the view, and cells without a number may be left out. Every board has exactly \
         one answer. Easy boards need only the numbers and loose ends, normal ones also that the loop must not close \
         early, hard ones also trying a line to see it soon fail. A number dims when it is right and turns red when \
         the lines break it. Drag from cell to cell to draw a line; every segment the drag passes is inverted, so it \
         also erases. Going back the way you came takes the stroke back, coming round to its first cell closes the \
         loop. Right-click (or right-drag) to mark a border with a cross. Keys: the arrows move a frame; W, A, S and D \
         draw or remove the line from its cell to the neighbour on that side, Enter does as D and X as S. Crosses and \
         drags need the pointer."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6,diff=easy"),
            ("7×7 normal", "w=7,h=7,diff=normal"),
            ("8×8", "w=8,h=8,diff=easy"),
            ("8×8 hard", "w=8,h=8,diff=hard"),
            ("10×10 normal", "w=10,h=10,diff=normal"),
            ("12×12 hard", "w=12,h=12,diff=hard"),
            ("15×15 normal", "w=15,h=15,diff=normal"),
            ("20×20 hard", "w=20,h=20,diff=hard"),
            ("30×30 normal", "w=30,h=30,diff=normal"),
            ("100×100", "w=100,h=100,diff=easy"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let g = Grid { w: p.usize("w"), h: p.usize("h") };
        let (sol, num) = make(g, p.usize("diff"), rng)?;
        let mut out = Writer::new();
        write_loop(&mut out, g, &sol);
        let bytes: Vec<u8> = num.chunks(2).map(|c| c[0] | c.get(1).map_or(0, |n| n << 4)).collect();
        out.bytes(&bytes);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

type CornerGame = LoopGame<Numbers>;

fn parse(desc: &[u8]) -> Result<CornerGame, String> {
    let mut r = Reader::new(desc);
    let (g, sol) = read_loop(&mut r, MAX_SIDE)?;
    let n = g.w * g.h;
    let bytes = r.take(n.div_ceil(2))?;
    let num: Vec<u8> = (0..n).map(|i| bytes[i / 2] >> (i % 2 * 4) & 15).collect();
    if num.iter().any(|&k| k as usize > FAR) {
        return Err(CORRUPT.into());
    }
    Ok(LoopGame::new(g, num, sol))
}

/// The cell `k` steps from cell `i` in direction `d`.
fn ahead(g: Grid, i: usize, d: usize, k: usize) -> Option<usize> {
    let (x, y) = (i % g.w, i / g.w);
    match d {
        0 => (x + k < g.w).then(|| i + k),
        1 => (y + k < g.h).then(|| i + k * g.w),
        2 => (x >= k).then(|| i - k),
        _ => (y >= k).then(|| i - k * g.w),
    }
}

/// A number from 1 to [`FAR`]; 0 stands for none.
struct Numbers;

impl Clues for Numbers {
    const NAME: &'static str = "numbers";
    const REACH: usize = FAR;
    const OVER: bool = true;

    /// The line's two cells may have become corners or ceased to be: all that see them.
    fn near(g: Grid, e: usize, mut f: impl FnMut(usize)) {
        let (a, b) = g.ends(e);
        let along = e % 2;
        f(a);
        f(b);
        for k in 1..=FAR {
            for (c, d) in [(b, along), (a, along + 2)] {
                ahead(g, c, d, k).into_iter().for_each(&mut f);
            }
            for c in [a, b] {
                for d in [1 - along, 3 - along] {
                    ahead(g, c, d, k).into_iter().for_each(&mut f);
                }
            }
        }
    }

    fn holds(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool) -> bool {
        let on = |i: usize, d: usize| g.edge(i, d).is_some_and(&line);
        let deg = |i: usize| (0..4).filter(|&d| on(i, d)).count();
        let corner = |i: usize| on(i, 0) != on(i, 2) && on(i, 1) != on(i, 3);
        // A line that turns off, even at a cell with a branch: what `breaks` goes by.
        let turns = |i: usize| (on(i, 0) || on(i, 2)) && (on(i, 1) || on(i, 3));
        let mut near = (1..kind as usize).flat_map(|k| (0..4).filter_map(move |d| ahead(g, c, d, k)));
        deg(c) == 2 && (0..4).any(|d| ahead(g, c, d, kind as usize).is_some_and(corner)) && !near.any(turns)
    }

    /// Broken by a corner too near, or if all cells at its distance are run through straight.
    fn breaks(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool, mut hit: impl FnMut(usize)) -> bool {
        let on = |i: usize, d: usize| g.edge(i, d).filter(|&e| line(e));
        let mut broken = false;
        for k in 1..kind as usize {
            for i in (0..4).filter_map(|d| ahead(g, c, d, k)) {
                if (on(i, 0).is_some() || on(i, 2).is_some()) && (on(i, 1).is_some() || on(i, 3).is_some()) {
                    broken = true;
                    (0..4).filter_map(|d| on(i, d)).for_each(&mut hit);
                }
            }
        }
        let last = || (0..4).filter_map(|d| ahead(g, c, d, kind as usize));
        let straight = |i: usize| (0..2).any(|d| on(i, d).is_some() && on(i, d + 2).is_some());
        if last().all(straight) {
            broken = true;
            last().for_each(|i| (0..4).filter_map(|d| on(i, d)).for_each(&mut hit));
        }
        broken
    }

    fn far(_: u8, t: &Theme) -> u32 {
        t.grid
    }

    fn draw(kind: u8, (cx, cy): (f32, f32), look: Look, v: &View, t: &Theme, c: &mut Canvas) {
        let ink = match look {
            Look { broken: true, .. } => t.err,
            Look { fulfilled: true, .. } => t.ink_soft,
            _ => t.ink,
        };
        c.disc(cx, cy, 0.34, t.cell);
        c.ring(cx, cy, 0.34, 0.04, ink);
        if v.scale >= 9.0 {
            c.num(cx, cy, 0.5, ink, kind as u64);
        }
    }
}

// What the loop can do in a cell, as bits: nothing, two straight ways, four corners.
const LEFT: u8 = 1;
const CORNER: u8 = 0b111_1000;
const ANY: u8 = 0b111_1111;
/// The sides of each way, as bits by direction.
const WAYS: [u8; 7] = [0, 0b0101, 0b1010, 0b0011, 0b0110, 0b1100, 0b1001];
/// By direction, the ways with a line to that side.
const TO: [u8; 4] = [with(0), with(1), with(2), with(3)];

const fn with(d: usize) -> u8 {
    let (mut out, mut k) = (0, 0);
    while k < 7 {
        out |= (WAYS[k] >> d & 1) << k;
        k += 1;
    }
    out
}

/// A loop proven unique at this difficulty, as [`boundary`] gives it, and its numbers.
fn make(g: Grid, diff: usize, rng: &mut Rng) -> Result<(Vec<u8>, Vec<u8>), String> {
    let n = g.w * g.h;
    // A board should need what its level is named for; a small one may take some tries.
    let mut tries = if diff == EASY { 0 } else { 20_000 / n };
    loop {
        let (sol, mut num) = full(g, diff.min(NORMAL), rng).ok_or("no loop found; try another seed")?;
        thin(g, &mut num, diff.min(NORMAL), rng);
        if diff == HARD {
            thin(g, &mut num, HARD, rng);
        }
        if tries == 0 || !finishes(g, &num, diff - 1) {
            return Ok((sol, num));
        }
        tries -= 1;
    }
}

/// Whether the solver finishes the loop from these numbers.
fn finishes(g: Grid, num: &[u8], level: usize) -> bool {
    let mut s = Solver::new(g, num, level);
    s.settle();
    s.closed
}

/// The squares around one, in order, and which of them are in the blob.
const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

/// A blob of dual squares in one piece and without holes; the loop is its border.
struct Blob {
    g: Grid,
    ins: Vec<bool>,
    /// The chance, of 65536, to take a change for the worse by so much.
    chance: [usize; 4 * (LEFT_OUT + CORNER_COST) as usize + 1],
}

impl Blob {
    /// A random one. It grows like a tree and then settles.
    fn new(g: Grid, rng: &mut Rng) -> Self {
        let (sw, sh) = (g.w - 1, g.h - 1);
        let mut ins = vec![false; sw * sh];
        let near = |s: usize| {
            let (x, y) = (s % sw, s / sw);
            [(x + 1 < sw).then(|| s + 1), (x > 0).then(|| s - 1), (y + 1 < sh).then(|| s + sw), (y > 0).then(|| s - sw)]
                .into_iter()
                .flatten()
        };
        let first = rng.below(sw * sh);
        ins[first] = true;
        let mut front: Vec<usize> = near(first).collect();
        while !front.is_empty() {
            let s = front.swap_remove(rng.below(front.len()));
            if !ins[s] && near(s).filter(|&t| ins[t]).count() == 1 && simple(g, &ins, s) {
                ins[s] = true;
                front.extend(near(s).filter(|&t| !ins[t]));
            }
        }
        let mut chance = [65536; 4 * (LEFT_OUT + CORNER_COST) as usize + 1];
        for k in 1..chance.len() {
            chance[k] = chance[k - 1] * 3 / 4;
        }
        let mut blob = Blob { g, ins, chance };
        for _ in 0..SWEEPS * sw * sh {
            blob.turn(rng.below(sw * sh), rng);
        }
        blob
    }

    /// Square `s` changes sides by chance, if that keeps the blob whole: rather
    /// where it leaves fewer corners and fewer cells off the loop.
    fn turn(&mut self, s: usize, rng: &mut Rng) {
        let (g, ins) = (self.g, &mut self.ins);
        if !simple(g, ins, s) {
            return;
        }
        let (sw, sh) = (g.w - 1, g.h - 1);
        let (x, y) = ((s % sw) as isize, (s / sw) as isize);
        let around: [bool; 8] = std::array::from_fn(|k| {
            let (a, b) = (x + RING[k].0, y + RING[k].1);
            a >= 0 && b >= 0 && (a as usize) < sw && (b as usize) < sh && ins[b as usize * sw + a as usize]
        });
        // What the square's four cells cost; each depends on this and three more squares.
        let cost = |me: bool| -> i32 {
            (0..8)
                .step_by(2)
                .map(|k| me as usize + (0..3).filter(|j| around[(k + j) % 8]).count())
                .map(|inside| match inside {
                    0 | 4 => LEFT_OUT,
                    2 => 0,
                    _ => CORNER_COST,
                })
                .sum()
        };
        let worse = cost(!ins[s]) - cost(ins[s]);
        if worse <= 0 || rng.below(65536) < self.chance[worse as usize] {
            ins[s] = !ins[s];
        }
    }

    /// The squares around cell `i` settle anew.
    fn stir(&mut self, i: usize, rng: &mut Rng) {
        let (sw, sh) = (self.g.w - 1, self.g.h - 1);
        let (x, y) = (i % self.g.w, i / self.g.w);
        for _ in 0..STIRS {
            let a = (x + rng.below(2 * STIR)).wrapping_sub(STIR);
            let b = (y + rng.below(2 * STIR)).wrapping_sub(STIR);
            if a < sw && b < sh {
                self.turn(b * sw + a, rng);
            }
        }
    }
}

/// The number of every cell on the loop.
fn numbers(g: Grid, sol: &[u8]) -> Vec<u8> {
    let on = |i: usize, d: usize| g.edge(i, d).is_some_and(|e| sol[e / 2] >> (e % 2) & 1 == 1);
    let corner: Vec<bool> = (0..sol.len()).map(|i| on(i, 0) != on(i, 2)).collect();
    (0..sol.len())
        .map(|i| {
            if !(0..4).any(|d| on(i, d)) {
                return 0;
            }
            let sees = |k: &usize| (0..4).any(|d| ahead(g, i, d, *k).is_some_and(|j| corner[j]));
            (1..=FAR).find(sees).unwrap_or(0) as u8
        })
        .collect()
}

/// A loop that the solver finishes when every cell on it shows its number.
fn full(g: Grid, level: usize, rng: &mut Rng) -> Option<(Vec<u8>, Vec<u8>)> {
    for _ in 0..LOOPS {
        let mut blob = Blob::new(g, rng);
        for _ in 0..MENDS {
            let sol = boundary(g, &blob.ins);
            let num = numbers(g, &sol);
            let mut s = Solver::new(g, &num, level);
            s.settle();
            if s.closed {
                return Some((sol, num));
            }
            // The loop settles anew where the solver got stuck, at several places at once.
            let open: Vec<usize> = (0..s.m.len()).filter(|&i| !s.m[i].is_power_of_two()).collect();
            if open.is_empty() {
                break;
            }
            for _ in 0..open.len().div_ceil(16) {
                blob.stir(open[rng.below(open.len())], rng);
            }
        }
    }
    None
}

/// Takes numbers away as long as the solver finishes without them, in rounds:
/// each takes the next number from every block and solves the board once. One
/// that is put back is tried again in a later pass: it may not have been at fault.
fn thin(g: Grid, num: &mut [u8], level: usize, rng: &mut Rng) {
    let (across, down) = (g.w.div_ceil(BLOCK), g.h.div_ceil(BLOCK));
    let mut waiting: Vec<Vec<usize>> = vec![Vec::new(); across * down];
    let mut left = 0;
    for i in (0..num.len()).filter(|&i| num[i] != 0) {
        waiting[i / g.w / BLOCK * across + i % g.w / BLOCK].push(i);
        left += 1;
    }
    waiting.iter_mut().for_each(|w| rng.shuffle(w));
    let mut again: Vec<Vec<usize>> = vec![Vec::new(); waiting.len()];
    // The passes still to come, and how many numbers were left before this one.
    let (mut passes, mut before) =
        (if level == HARD { (HARD_CELLS / num.len()).clamp(1, PASSES) } else { PASSES }, left);
    let least = if level == EASY { num.len() / EASY_KEEP } else { 0 };
    while left > least {
        // By block, the number this round took.
        let mut taken: Vec<Option<(usize, u8)>> =
            waiting.iter_mut().map(|w| w.pop().map(|i| (i, std::mem::take(&mut num[i])))).collect();
        if taken.iter().all(Option::is_none) {
            passes -= 1;
            if passes == 0 || before - left <= before / 100 {
                return;
            }
            before = left;
            std::mem::swap(&mut waiting, &mut again);
            continue;
        }
        let mut s = Solver::new(g, num, level);
        s.settle();
        let mut give = |s: &mut Solver, b: usize| {
            if let Some((i, k)) = taken[b].take() {
                num[i] = k;
                again[b].push(i);
                s.add(i, k);
                s.settle();
            }
        };
        // Where it is stuck, the block's own number comes back, then those of the
        // blocks around, as far as a number can see.
        let mut open: Vec<usize> = (0..s.m.len()).filter(|&i| !s.closed && !s.m[i].is_power_of_two()).collect();
        for r in 0..=FAR.div_ceil(BLOCK) {
            for &i in &open {
                let (x, y) = (i % g.w / BLOCK, i / g.w / BLOCK);
                for b in y.saturating_sub(r)..(y + r + 1).min(down) {
                    for a in x.saturating_sub(r)..(x + r + 1).min(across) {
                        if !s.closed && !s.m[i].is_power_of_two() {
                            give(&mut s, b * across + a);
                        }
                    }
                }
            }
            open.retain(|&i| !s.m[i].is_power_of_two());
        }
        for b in 0..across * down {
            if !s.closed {
                give(&mut s, b);
            }
        }
        left -= taken.iter().flatten().count();
        // Supposing is cut short and so depends on the order: it may miss a board it
        // finished before. Then all of the round is back, and that board is proven.
        debug_assert!(!s.bad && (s.closed || taken.iter().all(Option::is_none)));
    }
}

// What the solver knows of an edge.
const UNKNOWN: u8 = 0;
const LINE: u8 = 1;
const NONE: u8 = 2;

/// A value to put back after a supposition.
enum Was {
    Ways(usize, u8),
    Edge(usize),
    End(usize, (u32, u32)),
}

struct Solver {
    g: Grid,
    level: usize,
    num: Vec<u8>,
    /// Numbers, and those with a line.
    total: usize,
    reached: usize,
    /// By cell, the ways the loop can still take.
    m: Vec<u8>,
    e: Vec<u8>,
    /// For the end of a piece of line: the other end, and how many lines it has.
    end: Vec<(u32, u32)>,
    lines: usize,
    closed: bool,
    bad: bool,
    queue: Vec<usize>,
    queued: Vec<bool>,
    /// Cells near which something has changed since lines were last supposed there.
    fresh: Vec<usize>,
    is_fresh: Vec<bool>,
    /// Cells at which to suppose lines next.
    due: Vec<usize>,
    is_due: Vec<bool>,
    /// While supposing: what to put back.
    trail: Option<Vec<Was>>,
}

impl Solver {
    fn new(g: Grid, num: &[u8], level: usize) -> Self {
        let n = num.len();
        let mut s = Solver {
            g,
            level,
            num: num.to_vec(),
            total: num.iter().filter(|&&k| k != 0).count(),
            reached: 0,
            m: vec![ANY; n],
            e: vec![UNKNOWN; 2 * n],
            end: (0..n as u32).map(|i| (i, 0)).collect(),
            lines: 0,
            closed: false,
            bad: false,
            queue: Vec::new(),
            queued: vec![false; n],
            fresh: Vec::new(),
            is_fresh: vec![false; n],
            due: Vec::new(),
            is_due: vec![false; n],
            trail: None,
        };
        for i in (0..n).rev() {
            let off = (0..4).filter(|&d| g.edge(i, d).is_none()).fold(0, |m, d| m | TO[d]);
            s.keep(i, !off);
            s.push(i);
        }
        for i in 0..n {
            s.look(i);
        }
        s
    }

    /// Put a number back that was left out.
    fn add(&mut self, i: usize, k: u8) {
        self.num[i] = k;
        self.total += 1;
        self.reached += (0..4).any(|d| self.g.edge(i, d).is_some_and(|e| self.e[e] == LINE)) as usize;
        self.look(i);
    }

    fn push(&mut self, i: usize) {
        if !std::mem::replace(&mut self.queued[i], true) {
            self.queue.push(i);
        }
    }

    fn note(&mut self, was: Was) {
        if let Some(t) = &mut self.trail {
            t.push(was);
        }
    }

    /// Only these ways are left in cell `i`.
    fn keep(&mut self, i: usize, ways: u8) {
        let old = self.m[i];
        let now = old & ways;
        if now == old {
            return;
        }
        self.note(Was::Ways(i, old));
        self.m[i] = now;
        self.bad |= now == 0;
        self.push(i);
        if old & CORNER != 0 && now & CORNER == 0 {
            // One corner fewer for the numbers at just their distance from here.
            let g = self.g;
            for k in 1..=FAR {
                for j in (0..4).filter_map(|d| ahead(g, i, d, k)) {
                    if self.num[j] as usize == k {
                        self.push(j);
                    }
                }
            }
        }
    }

    /// What the number in cell `i`, if any, says from the start.
    fn look(&mut self, i: usize) {
        if self.num[i] == 0 {
            return;
        }
        let g = self.g;
        self.keep(i, !LEFT);
        for k in 1..self.num[i] as usize {
            for j in (0..4).filter_map(|d| ahead(g, i, d, k)) {
                self.keep(j, !CORNER);
            }
        }
        self.push(i);
    }

    /// There is a line on edge `e`, or none.
    fn set(&mut self, e: usize, line: bool) {
        let (a, b) = self.g.ends(e);
        let flip = if line { 0 } else { ANY };
        self.keep(a, TO[e % 2] ^ flip);
        self.keep(b, TO[e % 2 + 2] ^ flip);
    }

    /// Follow up what has changed, looking at no more than `most` cells.
    fn run(&mut self, most: usize) {
        let mut left = most;
        while let Some(i) = self.queue.pop() {
            self.queued[i] = false;
            if self.bad || self.closed || left == 0 {
                continue; // only empties the queue
            }
            left -= 1;
            tick(1);
            let g = self.g;
            if self.level == HARD && self.trail.is_none() && !std::mem::replace(&mut self.is_fresh[i], true) {
                self.fresh.push(i);
            }
            for (d, to) in TO.into_iter().enumerate() {
                let Some(e) = g.edge(i, d).filter(|&e| self.e[e] == UNKNOWN) else { continue };
                let line = self.m[i] & !to == 0;
                if !line && self.m[i] & to != 0 {
                    continue;
                }
                self.note(Was::Edge(e));
                self.e[e] = if line { LINE } else { NONE };
                self.set(e, line);
                if line && !self.bad {
                    self.join(e);
                }
                if self.bad || self.closed {
                    break;
                }
            }
            if self.num[i] != 0 && !self.bad && !self.closed {
                let mut can =
                    (0..4).filter_map(|d| ahead(g, i, d, self.num[i] as usize)).filter(|&j| self.m[j] & CORNER != 0);
                match (can.next(), can.next()) {
                    (None, _) => self.bad = true,
                    (Some(j), None) => self.keep(j, CORNER),
                    _ => {}
                }
            }
        }
    }

    /// A line has come to edge `e`.
    fn join(&mut self, e: usize) {
        let (a, b) = self.g.ends(e);
        for c in [a, b] {
            self.reached += (self.num[c] != 0 && self.end[c].1 == 0) as usize;
        }
        self.lines += 1;
        let ((ea, la), (eb, lb)) = (self.end[a], self.end[b]);
        let (ea, eb) = (ea as usize, eb as usize);
        if ea == b {
            // A loop: it must have every line and every number.
            self.closed = true;
            self.bad = la as usize + 1 != self.lines || self.reached != self.total;
            return;
        }
        let len = la + lb + 1;
        for (c, other) in [(ea, eb), (eb, ea)] {
            self.note(Was::End(c, self.end[c]));
            self.end[c] = (other as u32, len);
        }
        if self.level >= NORMAL
            && !(len as usize == self.lines && self.reached == self.total)
            && let Some(e) = self.g.between(ea, eb)
            && self.e[e] == UNKNOWN
        {
            self.set(e, false);
        }
    }

    /// Whether a line on edge `e`, or none there, soon fails. Nothing stays of it.
    fn fails(&mut self, e: usize, line: bool) -> bool {
        let before = (self.lines, self.reached);
        self.trail = Some(Vec::new());
        self.set(e, line);
        self.run(FOLLOW);
        let failed = self.bad;
        for was in self.trail.take().into_iter().flatten().rev() {
            match was {
                Was::Ways(i, m) => self.m[i] = m,
                Was::Edge(e) => self.e[e] = UNKNOWN,
                Was::End(i, end) => self.end[i] = end,
            }
        }
        (self.lines, self.reached) = before;
        (self.bad, self.closed) = (false, false);
        failed
    }

    /// Suppose each open edge at a number or the end of a line one way and the
    /// other, where something has changed nearby since that was last done.
    fn suppose(&mut self) {
        let g = self.g;
        loop {
            while let Some(from) = self.fresh.pop() {
                self.is_fresh[from] = false;
                g.near(from, |i| {
                    if !self.m[i].is_power_of_two() && !std::mem::replace(&mut self.is_due[i], true) {
                        self.due.push(i);
                    }
                });
            }
            let Some(i) = self.due.pop() else { return };
            self.is_due[i] = false;
            if self.num[i] == 0 && self.end[i].1 == 0 {
                continue;
            }
            for e in (0..4).filter_map(|d| g.edge(i, d)) {
                if self.e[e] != UNKNOWN {
                    continue;
                }
                let Some(line) = [true, false].into_iter().find(|&line| self.fails(e, line)) else { continue };
                self.set(e, !line);
                self.run(usize::MAX);
                if self.closed || self.bad {
                    return;
                }
            }
        }
    }

    /// Everything the level allows.
    fn settle(&mut self) {
        self.run(usize::MAX);
        if self.level == HARD && !self.closed && !self.bad {
            self.suppose();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::work::{counted, within};
    use crate::{Button, Input, Rules, generate, load};

    const LEVELS: [&str; 3] = ["easy", "normal", "hard"];

    fn desc(w: usize, h: usize, d: &str, seed: &str) -> Vec<u8> {
        generate("nearestcorner", &format!("w={w},h={h},diff={d}"), seed).unwrap()
    }

    fn made(w: usize, h: usize, d: &str, seed: &str) -> (Grid, Vec<u8>, Vec<u8>) {
        let desc = desc(w, h, d, seed);
        let mut r = Reader::new(&desc);
        let (g, sol) = read_loop(&mut r, MAX_SIDE).unwrap();
        let bytes = r.take((w * h).div_ceil(2)).unwrap();
        (g, sol, (0..w * h).map(|i| bytes[i / 2] >> (i % 2 * 4) & 15).collect())
    }

    /// The cells of a generated loop in order, and that it is one.
    fn walk(g: Grid, sol: &[u8]) -> Vec<usize> {
        let on = |i: usize, d: usize| g.edge(i, d).is_some_and(|e| sol[e / 2] >> (e % 2) & 1 == 1);
        let deg = |i: usize| (0..4).filter(|&d| on(i, d)).count();
        let start = (0..sol.len()).find(|&i| deg(i) > 0).unwrap();
        let (mut way, mut last) = (vec![start], usize::MAX);
        loop {
            let at = *way.last().unwrap();
            assert_eq!(deg(at), 2);
            let next = (0..4).filter(|&d| on(at, d)).filter_map(|d| g.step(at, d)).find(|&j| j != last).unwrap();
            if next == start {
                break;
            }
            last = at;
            way.push(next);
        }
        assert_eq!(way.len(), (0..sol.len()).filter(|&i| deg(i) > 0).count(), "more than one loop");
        way
    }

    /// The rule in plain words, for a loop given as its cells in order.
    fn obeys(w: usize, way: &[usize], num: &[u8]) -> bool {
        let n = way.len();
        let mut corner = vec![false; num.len()];
        let mut on = vec![false; num.len()];
        for k in 0..n {
            let (a, b) = (way[(k + n - 1) % n], way[(k + 1) % n]);
            on[way[k]] = true;
            corner[way[k]] = a % w != b % w && a / w != b / w;
        }
        let dist = |a: usize, b: usize| match (a % w == b % w, a / w == b / w) {
            (true, false) => Some((a / w).abs_diff(b / w)),
            (false, true) => Some((a % w).abs_diff(b % w)),
            _ => None,
        };
        (0..num.len()).filter(|&i| num[i] != 0).all(|i| {
            let nearest = (0..num.len()).filter(|&j| corner[j]).filter_map(|j| dist(i, j)).min();
            on[i] && nearest == Some(num[i] as usize)
        })
    }

    /// Every loop through a numbered cell that obeys the numbers, found by walking all ways.
    fn count(g: Grid, num: &[u8]) -> usize {
        fn go(g: Grid, num: &[u8], way: &mut Vec<usize>, used: &mut [bool], found: &mut usize) {
            let at = *way.last().unwrap();
            for j in (0..4).filter_map(|d| g.step(at, d)) {
                // Each loop is met both ways round: count the one that sets out to the lower cell.
                if j == way[0] && way.len() > 3 && way[1] < at {
                    *found += obeys(g.w, way, num) as usize;
                }
                if !used[j] {
                    used[j] = true;
                    way.push(j);
                    go(g, num, way, used, found);
                    way.pop();
                    used[j] = false;
                }
            }
        }
        let start = num.iter().position(|&k| k != 0).unwrap();
        let mut used = vec![false; num.len()];
        used[start] = true;
        let mut found = 0;
        go(g, num, &mut vec![start], &mut used, &mut found);
        found
    }

    #[test]
    fn small_boards_have_one_answer_by_brute_force() {
        for d in LEVELS {
            for s in 0..8 {
                let (w, h) = if s % 2 == 0 { (5, 5) } else { (6, 5) };
                let (g, sol, num) = made(w, h, d, &format!("one{s}"));
                assert!(obeys(g.w, &walk(g, &sol), &num), "{d} {s}");
                assert_eq!(count(g, &num), 1, "{d} {s}");
            }
        }
        // And the count does see a second answer: one number says too little.
        let (g, _, mut num) = made(5, 5, "easy", "one");
        let keep = num.iter().position(|&k| k != 0).unwrap();
        (0..num.len()).filter(|&i| i != keep).for_each(|i| num[i] = 0);
        assert!(count(g, &num) > 1);
    }

    #[test]
    fn large_boards_obey_the_rule() {
        for (w, h, d) in [(60, 40, "easy"), (5, 300, "normal"), (300, 5, "hard"), (40, 40, "hard")] {
            let (g, sol, num) = made(w, h, d, "large");
            assert!(obeys(g.w, &walk(g, &sol), &num), "{w}x{h}");
        }
    }

    /// Each level finishes its boards, and up to 20x20 the one below does not.
    #[test]
    fn a_board_needs_its_level() {
        for (w, h) in [(5, 5), (7, 7), (10, 10), (20, 20)] {
            for (level, d) in LEVELS.iter().enumerate() {
                for s in 0..6 {
                    let (g, _, num) = made(w, h, d, &format!("level{s}"));
                    let mut s = Solver::new(g, &num, level);
                    s.settle();
                    // What was supposed early may say more after the rest.
                    while level == HARD && !s.closed {
                        let known = s.m.clone();
                        s.due = (0..num.len()).collect();
                        s.is_due.fill(true);
                        s.suppose();
                        assert!(s.closed || s.m != known, "{w}x{h} {d}: stuck");
                    }
                    assert!(s.closed && !s.bad, "{w}x{h} {d}");
                    assert!(level == EASY || !finishes(g, &num, level - 1), "{w}x{h} {d}: too easy");
                }
            }
        }
    }

    #[test]
    fn easier_boards_show_more_numbers() {
        let given = |d: &str| -> usize {
            (0..10).map(|s| made(10, 10, d, &format!("{s}")).2.iter().filter(|&&k| k != 0).count()).sum()
        };
        let [easy, normal, hard] = LEVELS.map(given);
        assert!(easy > normal && normal > hard, "{easy} {normal} {hard}");
        assert!(hard < 10 * 22, "{hard} of 1000 cells");
    }

    /// What nothing can make right any more is marked, and nothing else.
    #[test]
    fn mistakes_are_known_from_the_lines() {
        // A 2 in the middle of a 5x5 board; edges by cell and direction.
        let g = Grid { w: 5, h: 5 };
        let broken = |lines: &[(usize, usize)]| {
            let on: Vec<usize> = lines.iter().map(|&(i, d)| g.edge(i, d).unwrap()).collect();
            let mut hit = Vec::new();
            let is = Numbers::breaks(g, 12, 2, |e| on.contains(&e), |e| hit.push(e));
            assert_eq!(is, !hit.is_empty());
            hit.sort_unstable();
            (is, hit.len())
        };
        assert_eq!(broken(&[]), (false, 0));
        // A corner in its own cell is no matter, nor one that it does not see.
        assert_eq!(broken(&[(12, 0), (12, 1), (6, 0), (6, 1)]), (false, 0));
        // One beside it is.
        assert_eq!(broken(&[(13, 2), (13, 1)]), (true, 2));
        // Two steps away all four run straight; three leave one that may turn.
        let straight = [(2, 0), (2, 2), (10, 1), (10, 3), (14, 1), (14, 3)];
        assert_eq!(broken(&straight), (false, 0));
        assert_eq!(broken(&[&straight[..], &[(22, 0), (22, 2)]].concat()), (true, 8));
    }

    #[test]
    fn marks_after_random_play_are_those_of_a_recount() {
        let mut rng = Rng::new(7);
        for s in 0..6 {
            let (w, h) = (6 + s, 12 - s);
            let mut game = parse(&desc(w, h, "easy", &format!("{s}"))).unwrap();
            let steps = game.solve_move();
            game.assert_kept();
            // The answer in any order breaks nothing on the way.
            let mut order = steps;
            rng.shuffle(&mut order);
            for mv in order {
                game.apply(vec![mv]);
                game.assert_kept();
                assert!(game.no_faults());
            }
            assert!(game.solved());
            let g = Grid { w, h };
            for _ in 0..300 {
                let e = loop {
                    let e = rng.below(2 * w * h);
                    if g.edge(e / 2, e % 2).is_some() {
                        break e;
                    }
                };
                game.apply(vec![(e as u32, rng.below(3) as u8)]);
                game.assert_kept();
            }
        }
    }

    #[test]
    fn one_drag_round_the_loop_wins_and_undoes() {
        let (g, sol, _) = made(8, 8, "normal", "drag");
        let mut game = load("nearestcorner", &desc(8, 8, "normal", "drag")).unwrap();
        let mut way = walk(g, &sol);
        way.push(way[0]);
        let at = |i: usize| ((i % g.w) as f32 + 0.5, (i / g.w) as f32 + 0.5);
        let (x, y) = at(way[0]);
        game.input(&Input::Down { x, y, button: Button::Left });
        for &i in &way[1..] {
            let (x, y) = at(i);
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        assert!(game.input(&Input::Up { x, y, button: Button::Left }));
        assert!(game.solved(), "{}", game.status());
        assert!(game.undo());
        assert!(!game.solved());
        assert!(game.status().ends_with("no lines yet"), "{}", game.status());
    }

    #[test]
    fn keys_alone_win() {
        let (g, sol, _) = made(6, 6, "easy", "keys");
        let mut game = load("nearestcorner", &desc(6, 6, "easy", "keys")).unwrap();
        // The first key only shows the frame.
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        for e in (0..2 * g.w * g.h).filter(|&e| sol[e / 2] >> (e % 2) & 1 == 1) {
            assert!(!game.solved());
            press_at(game.as_mut(), g.w, &mut at, e / 2, if e % 2 == 0 { 'd' } else { 's' } as u32);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn work_grows_with_the_board() {
        for (d, per) in [("easy", 1500), ("normal", 1500), ("hard", 60_000)] {
            let (_, done) = counted(|| desc(60, 60, d, "work"));
            println!("{d}: {} a cell", done / 3600);
            within(done, per, 3600);
        }
    }

    /// Prints how many numbers each level leaves and which level a board needs.
    #[test]
    #[ignore = "a report, not a check"]
    fn report() {
        for (w, h) in [(5, 5), (5, 11), (6, 6), (7, 7), (10, 10), (20, 20), (40, 40)] {
            for d in ["easy", "normal", "hard"] {
                let start = std::time::Instant::now();
                let (mut given, mut needs) = (0, [0; 4]);
                let mut seen = [0; 10];
                for s in 0..20 {
                    let (g, _, num) = made(w, h, d, &format!("{s}"));
                    given += num.iter().filter(|&&k| k != 0).count();
                    num.iter().for_each(|&k| seen[k as usize] += 1);
                    needs[(0..3).find(|&l| finishes(g, &num, l)).unwrap_or(3)] += 1;
                }
                let share = given * 100 / (20 * w * h);
                println!("{w}x{h} {d}: {share}% needs {needs:?} {:?} {:?}", &seen[1..], start.elapsed() / 20);
            }
        }
    }
}
