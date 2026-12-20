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
//! proves the loop unique. An easy board does without the rule against early
//! closing and stops removing at [`EASY_KEEP`] of the candidates; a hard one
//! goes on removing while refuting single edges finishes the loop (see
//! [`Prober`]), and is, up to about 1000 cells, the best of several loops:
//! one that needs such a trial, with the fewest circles. Above the limit all
//! candidates are kept, whatever the difficulty, and any valid loop wins.
//!
//! A left drag inverts every segment on its path, which runs from the cell of
//! the press to the cell the pointer has reached and never through a cell
//! twice: at a cell it already passed, the path is cut back to there and what
//! came after is as it was. Only its first cell may also be its last: that
//! closes a loop, if the cell then has two lines or none, and the stroke stays
//! there until it is taken back the way it came. A left press that reaches no
//! other cell does nothing. The stroke holds its path on the board itself, drawn
//! as a ghost, and becomes one move when the button is released, so it is one
//! undo step and one that changed nothing leaves none. Journals from before
//! these rules replay without them (see `save::NEW_DRAGS`).
//!
//! A hand that means to go round by the next row (down, across, up) often turns
//! back before it is there. So the way the pointer went is looked at again after
//! each straight segment: if it dipped towards the next row while it crossed the
//! border, and came back, the segment becomes the three round by that row (see
//! `MasyuGame::bump`). Only the way back tells a dip from a slanted stroke, an
//! off-centre one or a rounded corner, which stay as they are.
//!
//! What is wrong whatever is drawn next is shown in the error colour: the lines
//! at a cell with three or four, a circle whose rule the lines at it and beside
//! it already break (see [`breaks`]) with the lines that do, and the lines of a
//! closed loop that leaves out a line or a circle. The closed loops are kept as
//! lines are added and removed (`MasyuGame::close`), the cells with a mistake in
//! a set; which lines they are follows from the lines around them.
//!
//! The game itself, [`LoopGame`], is shared with Nearest Corner: what stands in
//! the cells and what it asks of the loop are its [`Clues`].
//!
//! Edges are numbered `2 * cell + 0` (to the right) and `2 * cell + 1`
//! (downwards); directions are 0 right, 1 down, 2 left, 3 up.

use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::ops::Range;

use crate::draw::tint;
use crate::game::cell_at;
use crate::save::{NEW_BUMPS, NEW_DRAGS, OLD_DRAGS};
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer, key,
};

pub struct Masyu;

const MAX_SIDE: usize = 2000;
/// Up to this many cells the generator proves the loop unique.
const PROVE_LIMIT: usize = 1600;
/// Loops grown before the generator gives up proving and accepts any valid loop.
const ATTEMPTS: usize = 60;
/// With unique solution on, boards of at most this many cells can be made (the
/// time grows faster than the board; 200x200 takes a few seconds).
const UNIQUE_LIMIT: usize = 40_000;
/// The side of the blocks of which some get their loop changed each round.
const BLOCK: usize = 2;
/// A block open for more rounds than this gets [`KICK`] changes around it,
/// and after [`ROUNDS`] a new loop is grown.
const PATIENCE: u32 = 60;
const KICK: usize = 6;
const ROUNDS: u32 = 1500;
/// The side of the blocks of which one a round loses a circle.
const SPARE: usize = 8;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;

const WHITE: u8 = 1;
const BLACK: u8 = 2;

// Edge states in play.
const EMPTY: u8 = 0;
const LINE: u8 = 1;
const CROSS: u8 = 2;

// Difficulties, as indices of the parameter's choices.
const EASY: usize = 0;
const HARD: usize = 2;
/// An easy board keeps at least this share of the candidate circles, in percent.
const EASY_KEEP: usize = 60;
/// How many edges the generator of a hard board may test before it stops removing circles.
const PROBES: usize = 400_000;

/// The generator of a hard board compares as many loops as make up this many cells (1 to 24).
const HARD_CELLS: usize = 2000;

/// How far from the centre of the line's end, across or down, the pointer must
/// get before the end follows: 0.15 of a cell past the border.
const REACH: f32 = 0.65;

/// How far towards the next row the pointer must dip to go round by it, measured
/// from where the hand came from: a dip meant to get there covers at least a third
/// of a cell, a hand drawing straight sways by a fifth.
const DIP: f32 = 0.3;
/// How far it must come back from the deepest point: less than it went, so that the
/// bump shows while the hand is still on its way, but more than a tremble.
const BACK: f32 = 0.25;
/// How far past the middle of its own row the dip must get: half way to the border.
/// A hand swaying by a fifth of a cell about the middle covers more than [`DIP`] from
/// side to side, but does not get here.
const ASIDE: f32 = 0.25;
/// Deeper than this from the middle of its own row the pointer was well inside the next
/// one, where the line's end followed it: coming back from there takes that back.
const DEEP: f32 = 0.85;
/// How far before and after the border a dip may begin and end: well past the middles of
/// the two cells, for a hand that turns early or late in round corners.
/// What takes longer is no bump of one cell but a line drawn off-centre.
const SPAN: f32 = 0.9;
/// Points of the pointer's way that are kept: at 1/64 cell or more apart, always enough
/// for a dip, and a bound on the work of each step while the pointer lingers.
const TRAIL: usize = 512;

/// Width of a line.
const WIDTH: f32 = 0.15;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 7),
    ParamSpec::choice("d", "Difficulty", &["easy", "normal", "hard"], 1),
    ParamSpec::choice("unique", "Unique solution", &["off", "on"], 0).added().unsaid(),
];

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
        "Drag from cell to cell to draw a line; a click alone draws none. Every segment the drag passes is \
         inverted, so it draws over empty borders and erases drawn lines; until you let go, new lines are pale \
         and lines about to go are dashed. A dip towards the next row and back, between two cells, goes round \
         by that row even if it stops just short of it. Going back the way you came, or running into your own stroke, takes it \
         back to that cell; coming round to the cell you started from closes the loop. Right-click (or \
         right-drag) to mark a border with a cross. At a black circle the loop turns and goes straight through the cells on both sides; at a white \
         circle it goes straight and turns in the cell before or after it. Up to 1600 cells the loop is unique \
         and follows by reasoning: easy boards have many circles and need only the circles and loose ends, normal \
         ones also that the loop must not close early, hard ones have the fewest circles and may need trying a \
         line to see it fail. On bigger boards without Unique solution any loop that obeys the rules wins and the \
         difficulty changes nothing. With Unique solution on there is exactly one loop at every size, found by \
         reasoning; on big boards hard is like normal. It is offered up to 40000 cells (200x200) and switches \
         off above. Keys: the arrows move a frame; W, A, S and D draw or remove the line from its cell to the \
         neighbour on that side, Enter does as D and X as S. Crosses and drags need the pointer."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6x6 easy", "w=6,h=6,d=easy,unique=on"),
            ("7x7", "w=7,h=7,d=normal,unique=on"),
            ("10x10 easy", "w=10,h=10,d=easy,unique=on"),
            ("10x10 hard", "w=10,h=10,d=hard,unique=on"),
            ("15x12", "w=15,h=12,d=normal,unique=on"),
            ("25x20", "w=25,h=20,d=normal,unique=on"),
            ("25x20 hard", "w=25,h=20,d=hard,unique=on"),
            ("100x70", "w=100,h=70,d=normal,unique=on"),
            ("500x350", "w=500,h=350,d=normal,unique=off"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        if p.usize("w") * p.usize("h") > UNIQUE_LIMIT {
            p.set("unique", 0);
        }
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let g = Grid { w: p.usize("w"), h: p.usize("h") };
        let diff = p.usize("d");
        // `adjust` has switched it off above the limit.
        let (sol, circ) = if p.get("unique") == 1 && g.w * g.h <= UNIQUE_LIMIT {
            make_unique(g, diff, rng)
        } else {
            make(g, diff, rng)
        };
        let n = g.w * g.h;
        let mut out = Writer::new();
        write_loop(&mut out, g, &sol);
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
    let mut r = Reader::new(desc);
    let (g, sol) = read_loop(&mut r, MAX_SIDE)?;
    let n = g.w * g.h;
    let bytes = r.take(n.div_ceil(4))?;
    let circ: Vec<u8> = (0..n).map(|i| bytes[i / 4] >> (i % 4 * 2) & 3).collect();
    if circ.contains(&3) {
        return Err(CORRUPT.into());
    }
    Ok(MasyuGame::new(g, circ, sol))
}

pub(super) const CORRUPT: &str = "puzzle description is corrupt";

/// The board's size and its loop (see [`boundary`]).
pub(super) fn write_loop(out: &mut Writer, g: Grid, sol: &[u8]) {
    out.var(g.w as u64);
    out.var(g.h as u64);
    for bit in 0..2 {
        let mut bytes = vec![0u8; sol.len().div_ceil(8)];
        for (i, &m) in sol.iter().enumerate() {
            bytes[i / 8] |= (m >> bit & 1) << (i % 8);
        }
        out.bytes(&bytes);
    }
}

/// What [`write_loop`] wrote, of a board with sides of 4 to `most` cells.
pub(super) fn read_loop(r: &mut Reader, most: usize) -> Result<(Grid, Vec<u8>), String> {
    let w = r.range(4, most)?;
    let h = r.range(4, most)?;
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
    Ok((Grid { w, h }, sol))
}

#[derive(Clone, Copy)]
pub(super) struct Grid {
    pub w: usize,
    pub h: usize,
}

impl Grid {
    /// The neighbour of cell `i` in direction `d`.
    pub fn step(self, i: usize, d: usize) -> Option<usize> {
        let (x, y) = (i % self.w, i / self.w);
        match d & 3 {
            0 => (x + 1 < self.w).then(|| i + 1),
            1 => (y + 1 < self.h).then(|| i + self.w),
            2 => (x > 0).then(|| i - 1),
            _ => (y > 0).then(|| i - self.w),
        }
    }

    /// The edge leaving cell `i` in direction `d`.
    pub fn edge(self, i: usize, d: usize) -> Option<usize> {
        let j = self.step(i, d)?;
        Some(match d & 3 {
            0 => 2 * i,
            1 => 2 * i + 1,
            2 => 2 * j,
            _ => 2 * j + 1,
        })
    }

    /// The two cells an edge joins.
    pub fn ends(self, e: usize) -> (usize, usize) {
        let i = e / 2;
        (i, if e.is_multiple_of(2) { i + 1 } else { i + self.w })
    }

    /// The edge between two cells, if they are side neighbours.
    pub fn between(self, a: usize, b: usize) -> Option<usize> {
        (0..4).find(|&d| self.step(a, d) == Some(b)).and_then(|d| self.edge(a, d))
    }

    /// Cells within Manhattan distance 2 of `i`.
    pub fn near(self, i: usize, mut f: impl FnMut(usize)) {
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

/// Whether the circle of `kind` at cell `c` is broken whatever lines are added
/// to those for which `line` is true; `hit` is told the lines that break it.
fn breaks(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool, mut hit: impl FnMut(usize)) -> bool {
    let on = |i: usize, d: usize| g.edge(i, d).is_some_and(&line);
    // Callers only name sides with a line.
    let mut mark = |i: usize, d: usize| hit(g.edge(i, d).expect("a line is on the board"));
    let legs = (0..4).filter(|&d| on(c, d));
    let mut broken = false;
    if kind == BLACK {
        for d in 0..2 {
            if on(c, d) && on(c, d + 2) {
                broken = true;
                mark(c, d);
                mark(c, d + 2);
            }
        }
        for d in legs {
            let n = g.step(c, d).expect("a line leads to a neighbour");
            // The next cell has to go on the same way.
            if g.step(n, d).is_none() || on(n, (d + 1) % 4) || on(n, (d + 3) % 4) {
                broken = true;
                mark(c, d);
                for side in [(d + 1) % 4, (d + 3) % 4] {
                    if on(n, side) {
                        mark(n, side);
                    }
                }
            }
        }
    } else if (on(c, 0) || on(c, 2)) && (on(c, 1) || on(c, 3)) {
        broken = true;
        legs.for_each(|d| mark(c, d));
    } else {
        for d in legs {
            // At the side of the board there is no going straight through.
            if g.step(c, (d + 2) % 4).is_none() {
                broken = true;
                mark(c, d);
            }
        }
        for d in 0..2 {
            if on(c, d) && on(c, d + 2) {
                let n = |d: usize| g.step(c, d).expect("a line leads to a neighbour");
                if on(n(d), d) && on(n(d + 2), d + 2) {
                    broken = true;
                    mark(c, d);
                    mark(c, d + 2);
                    mark(n(d), d);
                    mark(n(d + 2), d + 2);
                }
            }
        }
    }
    broken
}

/// A closed loop of lines.
struct Loop {
    /// One of its cells.
    at: usize,
    /// The first of them in reading order.
    first: usize,
    cells: usize,
    circles: usize,
}

/// A loop (per cell: bit 0 a line to the right, bit 1 a line downwards) and
/// its circles, proven unique up to [`PROVE_LIMIT`] cells.
fn make(g: Grid, diff: usize, rng: &mut Rng) -> Board {
    let n = g.w * g.h;
    if n > PROVE_LIMIT {
        let sol = boundary(g, &grow_blob(g, rng));
        let circ = candidates(g, &sol);
        return (sol, circ);
    }
    // The loop decides most of how few circles will do, so a hard board is the best of several.
    let tries = if diff == HARD { (HARD_CELLS / n).clamp(1, 24) } else { 1 };
    let boards = (0..tries).map(|_| thin(g, diff, rng));
    boards
        .min_by_key(|(_, circ)| (diff == HARD && solve(g, circ, true), circ.iter().filter(|&&k| k != 0).count()))
        .expect("at least one try")
}

/// A board with exactly one solution, at every size: what [`make`] gives where
/// that is proven, and else a loop changed until the solver finishes it.
fn make_unique(g: Grid, diff: usize, rng: &mut Rng) -> Board {
    if g.w * g.h <= PROVE_LIMIT {
        let (sol, circ) = make(g, diff, rng);
        let proven = if diff == HARD {
            Prober::new(g, &circ, &sol).finishes(&mut { PROBES })
        } else {
            solve(g, &circ, diff != EASY)
        };
        if proven {
            return (sol, circ);
        }
    }
    let closure = diff != EASY;
    let (sol, mut circ) = loop {
        if let Some(board) = mend(g, closure, rng) {
            break board;
        }
    };
    spare_circles(g, &mut circ, diff, closure, rng);
    (sol, circ)
}

/// A loop which the solver finishes from all its candidate circles: wherever it
/// gets stuck the loop is changed there. `None` where that has not ended after
/// many rounds, and a new loop is wanted.
fn mend(g: Grid, closure: bool, rng: &mut Rng) -> Option<Board> {
    let (sw, sh) = (g.w - 1, g.h - 1);
    let mut ins = grow_blob(g, rng);
    let bw = g.w.div_ceil(BLOCK);
    let count = |open: &mut Vec<u32>, e: &[u8]| {
        open.clear();
        open.resize(bw * g.h.div_ceil(BLOCK), 0);
        for i in (0..e.len()).filter(|&i| e[i] == UNK) {
            open[i / 2 / g.w / BLOCK * bw + i / 2 % g.w / BLOCK] += 1;
        }
    };
    let around = |open: &[u32], b: usize| {
        let (x, y) = (b % bw, b / bw);
        let mut sum = 0;
        for j in y.saturating_sub(1)..(y + 2).min(open.len() / bw) {
            sum += open[j * bw + x.saturating_sub(1)..j * bw + (x + 2).min(bw)].iter().sum::<u32>();
        }
        sum
    };
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let mut changed: Vec<(usize, usize)> = Vec::new();
    let mut age: Vec<u32> = Vec::new();
    for round in 1..=ROUNDS {
        let sol = boundary(g, &ins);
        let circ = candidates(g, &sol);
        let mut s = Solver::new(g, &circ, closure);
        s.run();
        if !s.bad && s.closed {
            return Some((sol, circ));
        }
        count(&mut after, &s.e);
        if round > 1 {
            // Take back the changes that left more open around them.
            for &(t, b) in changed.iter().rev() {
                if around(&after, b) > around(&before, b) && simple(g, &ins, t) {
                    ins[t] = !ins[t];
                    after[b] = before[b];
                }
            }
        }
        before.clone_from(&after);
        changed.clear();
        age.resize(before.len(), 0);
        for b in 0..before.len() {
            if before[b] == 0 {
                age[b] = 0;
                continue;
            }
            age[b] += 1;
            if age[b] > PATIENCE {
                // Stuck for long: several changes around here, kept whatever they do.
                age[b] = rng.below(PATIENCE as usize / 2) as u32;
                let (bx, by) = (b % bw * BLOCK, b / bw * BLOCK);
                for _ in 0..KICK {
                    let x = (bx + rng.below(3 * BLOCK)).saturating_sub(BLOCK).min(sw - 1);
                    let y = (by + rng.below(3 * BLOCK)).saturating_sub(BLOCK).min(sh - 1);
                    let t = y * sw + x;
                    if simple(g, &ins, t) {
                        ins[t] = !ins[t];
                    }
                }
            }
        }
        // One change in every third block across and down, so that each is judged alone.
        // One change in every second block across and down, so that each is judged alone.
        let (ox, oy) = (rng.below(2), rng.below(2));
        for (b, _) in before.iter().enumerate().filter(|&(_, &n)| n > 0) {
            if b % bw % 2 != ox || b / bw % 2 != oy {
                continue;
            }
            for _ in 0..8 {
                let x = (b % bw * BLOCK + rng.below(BLOCK)).min(sw - 1);
                let y = (b / bw * BLOCK + rng.below(BLOCK)).min(sh - 1);
                let t = y * sw + x;
                if simple(g, &ins, t) {
                    ins[t] = !ins[t];
                    changed.push((t, b));
                    break;
                }
            }
        }
    }
    None
}

/// Takes away circles that the proof does not need: a few far apart at a time,
/// and where the solver then gets stuck the ones nearby come back for good.
/// An easy board keeps [`EASY_KEEP`] percent of them.
fn spare_circles(g: Grid, circ: &mut [u8], diff: usize, closure: bool, rng: &mut Rng) {
    let mut left: Vec<usize> = (0..circ.len()).filter(|&i| circ[i] != 0).collect();
    rng.shuffle(&mut left);
    let mut spare = if diff == EASY { left.len() * (100 - EASY_KEEP) / 100 } else { left.len() };
    let mut taken = vec![0u32; g.w.div_ceil(SPARE) * g.h.div_ceil(SPARE)];
    let mut round = 0;
    while spare > 0 && !left.is_empty() {
        round += 1;
        let mut out: Vec<(usize, u8)> = Vec::new();
        left.retain(|&i| {
            let block = &mut taken[i / g.w / SPARE * g.w.div_ceil(SPARE) + i % g.w / SPARE];
            if *block == round || out.len() == spare {
                return true;
            }
            *block = round;
            out.push((i, std::mem::replace(&mut circ[i], 0)));
            false
        });
        let mut reach = 2;
        loop {
            let mut s = Solver::new(g, circ, closure);
            s.run();
            if !s.bad && s.closed {
                break;
            }
            let near = near_open(g, &s, reach);
            out.retain(|&(i, k)| {
                if near[i] {
                    circ[i] = k;
                }
                !near[i]
            });
            reach *= 2;
        }
        spare -= out.len();
    }
}

/// The cells at most `reach` across and down from an edge the solver left open.
fn near_open(g: Grid, s: &Solver, reach: usize) -> Vec<bool> {
    let mut near = vec![false; g.w * g.h];
    for e in (0..s.e.len()).filter(|&e| s.e[e] == UNK) {
        let (x, y) = (e / 2 % g.w, e / 2 / g.w);
        for b in y.saturating_sub(reach)..(y + reach + 1).min(g.h) {
            near[b * g.w + x.saturating_sub(reach)..b * g.w + (x + reach + 1).min(g.w)].fill(true);
        }
    }
    near
}

/// One loop proven unique, with the circles the difficulty leaves it.
fn thin(g: Grid, diff: usize, rng: &mut Rng) -> Board {
    let n = g.w * g.h;
    // Not seen in tests: no loop the rules finish. Easy falls back to normal, and that to
    // a loop that is still valid, where any valid loop wins.
    let (sol, mut circ, closure) = match grow(g, diff != EASY, rng) {
        Ok((sol, circ)) => (sol, circ, diff != EASY),
        Err(last) if diff != EASY => return last,
        Err(_) => match grow(g, true, rng) {
            Ok((sol, circ)) => (sol, circ, true),
            Err(last) => return last,
        },
    };
    let mut order: Vec<usize> = (0..n).filter(|&i| circ[i] != 0).collect();
    rng.shuffle(&mut order);
    let mut spare = if diff == EASY { order.len() * (100 - EASY_KEEP) / 100 } else { order.len() };
    for &i in &order {
        if spare == 0 {
            break;
        }
        let k = std::mem::replace(&mut circ[i], 0);
        if solve(g, &circ, closure) {
            spare -= 1;
        } else {
            circ[i] = k;
        }
    }
    if diff == HARD {
        let mut budget = PROBES;
        for &i in &order {
            if circ[i] != 0 {
                let k = std::mem::replace(&mut circ[i], 0);
                if !Prober::new(g, &circ, &sol).finishes(&mut budget) {
                    circ[i] = k;
                }
            }
        }
    }
    (sol, circ)
}

/// A loop and all its candidate circles.
type Board = (Vec<u8>, Vec<u8>);

/// A loop that the solver finishes from all its candidate circles, or else
/// the last loop tried.
fn grow(g: Grid, closure: bool, rng: &mut Rng) -> Result<Board, Board> {
    let n = g.w * g.h;
    let mut last = None;
    for _ in 0..ATTEMPTS {
        let mut ins = grow_blob(g, rng);
        for _ in 0..n {
            let sol = boundary(g, &ins);
            let circ = candidates(g, &sol);
            let mut s = Solver::new(g, &circ, closure);
            s.run();
            if !s.bad && s.closed {
                return Ok((sol, circ));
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
    Err(last.expect("at least one attempt"))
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
pub(super) fn inside(g: Grid, ins: &[bool], x: isize, y: isize) -> bool {
    let (sw, sh) = (g.w - 1, g.h - 1);
    x >= 0 && y >= 0 && (x as usize) < sw && (y as usize) < sh && ins[y as usize * sw + x as usize]
}

/// Whether toggling square s keeps the blob and its complement each in one
/// piece without pinch points: its neighbours in the blob form one run around
/// it, and both that run and the rest include a side neighbour.
pub(super) fn simple(g: Grid, ins: &[bool], s: usize) -> bool {
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let sw = g.w - 1;
    let (x, y) = ((s % sw) as isize, (s / sw) as isize);
    let b: [bool; 8] = std::array::from_fn(|k| inside(g, ins, x + RING[k].0, y + RING[k].1));
    let runs = (0..8).filter(|&k| b[k] && !b[(k + 7) % 8]).count();
    runs == 1 && (0..8).step_by(2).any(|k| b[k]) && (0..8).step_by(2).any(|k| !b[k])
}

/// The loop around a blob: per cell, bit 0 a line to the right, bit 1 a line downwards.
pub(super) fn boundary(g: Grid, ins: &[bool]) -> Vec<u8> {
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

/// Whether the circles determine the loop by propagation alone, with or
/// without the rule against closing it early.
fn solve(g: Grid, circ: &[u8], closure: bool) -> bool {
    let mut s = Solver::new(g, circ, closure);
    s.run();
    !s.bad && s.closed
}

/// The solver of hard boards: where propagation stops, it supposes the
/// opposite of the known solution at one edge and propagates; a contradiction
/// fixes the edge. Nothing is taken from the solution but which state to try
/// to refute, so a loop it finishes is the only one.
struct Prober<'a> {
    s: Solver<'a>,
    trial: Solver<'a>,
    sol: &'a [u8],
}

impl<'a> Prober<'a> {
    fn new(g: Grid, circ: &'a [u8], sol: &'a [u8]) -> Self {
        Prober { s: Solver::new(g, circ, true), trial: Solver::new(g, circ, true), sol }
    }

    /// Whether the loop gets finished; each edge tested costs one of `budget`.
    fn finishes(&mut self, budget: &mut usize) -> bool {
        self.s.run();
        let edges = self.s.e.len();
        let (mut e, mut idle) = (0, 0);
        while !self.s.bad && !self.s.closed {
            if idle == edges {
                return false;
            }
            if self.s.e[e] == UNK && self.s.touches(e) {
                if *budget == 0 {
                    return false;
                }
                *budget -= 1;
                let line = self.sol[e / 2] >> (e % 2) & 1 == 1;
                self.trial.copy_state(&self.s);
                self.trial.set(e, if line { NO } else { YES });
                self.trial.run();
                if self.trial.bad || self.trial.closed && !self.trial.circles_hold() {
                    self.s.set(e, if line { YES } else { NO });
                    self.s.run();
                    idle = 0;
                } else if self.trial.closed {
                    return false; // another solution
                }
            }
            e = (e + 1) % edges;
            idle += 1;
        }
        !self.s.bad
    }
}

struct Solver<'a> {
    g: Grid,
    /// Use the rule that a loop must not close before it holds everything.
    closure: bool,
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
    fn new(g: Grid, circ: &'a [u8], closure: bool) -> Self {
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
            closure,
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

    /// Take over the position of another solver of the same board that has run dry.
    fn copy_state(&mut self, o: &Self) {
        self.e.copy_from_slice(&o.e);
        self.dl.copy_from_slice(&o.dl);
        self.du.copy_from_slice(&o.du);
        self.end.copy_from_slice(&o.end);
        self.plen.copy_from_slice(&o.plen);
        self.pcirc.copy_from_slice(&o.pcirc);
        (self.lines, self.closed, self.bad) = (o.lines, o.closed, o.bad);
        self.queue.clone_from(&o.queue);
        self.inq.copy_from_slice(&o.inq);
    }

    /// Whether an edge touches the end of a path or a circle, where a wrong guess soon fails.
    fn touches(&self, e: usize) -> bool {
        let (a, b) = self.g.ends(e);
        [a, b].iter().any(|&c| self.dl[c] == 1 || self.circ[c] != 0)
    }

    fn circles_hold(&self) -> bool {
        (0..self.circ.len()).all(|c| self.circ[c] == 0 || holds(self.g, c, self.circ[c], |e| self.e[e] == YES))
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
        if self.closure
            && let Some(e) = self.g.between(ea, eb)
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

/// What the circles of a loop puzzle ask for and how they look. Nearest Corner
/// has numbers in their place; the play, [`LoopGame`], is the same.
pub(super) trait Clues: 'static {
    /// What the status line calls them.
    const NAME: &'static str;
    /// A line that breaks a clue is at most this many cells from it.
    const REACH: usize;
    /// They are drawn over the lines, not under them.
    const OVER: bool;

    /// Calls `f` for every cell whose clue a change of edge `e` can fulfil or break.
    fn near(g: Grid, e: usize, f: impl FnMut(usize));

    /// Whether the clue `kind` at cell `c` is fulfilled by the edges for which `line` is true.
    fn holds(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool) -> bool;

    /// Whether it is broken whatever lines are added; `hit` is told the lines that break it.
    fn breaks(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool, hit: impl FnMut(usize)) -> bool;

    /// Its colour where the board is drawn as flat samples.
    fn far(kind: u8, t: &Theme) -> u32;

    /// Draws it in the cell with its centre here.
    fn draw(kind: u8, at: (f32, f32), look: Look, v: &View, t: &Theme, c: &mut Canvas);
}

/// How a clue stands.
#[derive(Clone, Copy)]
pub(super) struct Look {
    pub broken: bool,
    pub fulfilled: bool,
}

/// Masyu's circles.
struct Circles;

impl Clues for Circles {
    const NAME: &'static str = "circles";
    const REACH: usize = 2;
    const OVER: bool = false;

    fn near(g: Grid, e: usize, f: impl FnMut(usize)) {
        g.near(g.ends(e).0, f);
    }

    fn holds(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool) -> bool {
        holds(g, c, kind, line)
    }

    fn breaks(g: Grid, c: usize, kind: u8, line: impl Fn(usize) -> bool, hit: impl FnMut(usize)) -> bool {
        breaks(g, c, kind, line, hit)
    }

    fn far(kind: u8, t: &Theme) -> u32 {
        if kind == BLACK { t.ink_soft } else { t.grid }
    }

    fn draw(kind: u8, (cx, cy): (f32, f32), look: Look, _: &View, t: &Theme, c: &mut Canvas) {
        let ink = if look.broken { t.err } else { t.ink };
        if kind == BLACK {
            c.disc(cx, cy, 0.33, ink);
        } else {
            c.disc(cx, cy, 0.33, t.cell);
            c.ring(cx, cy, 0.3, 0.07, ink);
        }
    }
}

type MasyuGame = LoopGame<Circles>;

/// One game of drawing a loop through cells, with clues of some kind.
pub(super) struct LoopGame<C> {
    clues: PhantomData<C>,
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
    /// Cells whose degree is neither 0 nor 2.
    bad_deg: usize,
    /// Circles whose condition fails.
    bad_circ: usize,
    lines: usize,
    one_loop: bool,
    /// The closed loops, each under a number never used again.
    loops: BTreeMap<u32, Loop>,
    /// Per cell the number of the last walk through it: the cell is on a closed
    /// loop if that is in `loops`.
    walked: Vec<u32>,
    walks: u32,
    /// Cells with three or four lines, and broken circles.
    faults: BTreeSet<usize>,
    // Input state, not part of the position.
    press: Option<(f32, f32, Button)>,
    /// Where the pointer was last.
    last: (f32, f32),
    /// The left stroke: the cell it has reached and the way there, each segment with
    /// the edge's state before it was inverted. They are on the board but not yet a move.
    tip: usize,
    path: Vec<Segment>,
    /// The pointer's way since the press or the last bump.
    trail: Vec<(f32, f32)>,
    /// The right stroke: its last cell and the state it sets.
    drag: Option<usize>,
    dragged: bool,
    stroke: Option<u8>,
    /// A left click draws the line at the nearest border and a stroke may cross itself,
    /// as in journals written before neither was so (see `save::NEW_DRAGS`).
    old_rules: bool,
    /// A dip towards the next row goes round by it; not in journals written before it
    /// did (see `save::NEW_BUMPS`).
    bumps: bool,
    /// The journal has been told that the new rules, and the bumps, hold.
    marked: bool,
    marked_bumps: bool,
    cursor: Cursor,
}

struct Segment {
    from: usize,
    edge: usize,
    old: u8,
}

/// Edge changes; the inverse lists the old states in reverse order.
type MasyuMove = Vec<(u32, u8)>;

impl<C: Clues> LoopGame<C> {
    /// A board with a clue of some kind (not 0) in some cells, and its answer.
    pub(super) fn new(g: Grid, circ: Vec<u8>, sol: Vec<u8>) -> Self {
        let n = g.w * g.h;
        let ncirc = circ.iter().filter(|&&k| k != 0).count();
        LoopGame {
            g,
            circ,
            sol,
            e: vec![EMPTY; 2 * n],
            deg: vec![0; n],
            ok: vec![false; n],
            ncirc,
            bad_deg: 0,
            bad_circ: ncirc,
            lines: 0,
            one_loop: false,
            loops: BTreeMap::new(),
            walked: vec![0; n],
            walks: 0,
            faults: BTreeSet::new(),
            press: None,
            last: (0.0, 0.0),
            tip: 0,
            path: Vec::new(),
            trail: Vec::new(),
            drag: None,
            dragged: false,
            stroke: None,
            old_rules: false,
            bumps: true,
            marked: false,
            marked_bumps: false,
            cursor: Cursor::new(g.w, g.h),
            clues: PhantomData,
        }
    }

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
            // A loop through either cell is one no longer: its new line branches
            // off it, or its removed line was part of it.
            for c in [a, b] {
                self.loops.remove(&self.walked[c]);
                self.bad_deg -= bad(self.deg[c]);
                self.deg[c] = if s == LINE { self.deg[c] + 1 } else { self.deg[c] - 1 };
                self.bad_deg += bad(self.deg[c]);
            }
            if s == LINE {
                self.lines += 1;
            } else {
                self.lines -= 1;
            }
            // A loop can appear only where a cell has come to have two lines.
            if s == LINE {
                if self.deg[a] == 2 && self.deg[b] == 2 {
                    self.close(a);
                }
            } else {
                for c in [a, b] {
                    if self.deg[c] == 2 {
                        self.close(c);
                    }
                }
            }
            C::near(self.g, e, |c| {
                // Only the line's own cells can have come to branch or ceased to.
                if self.circ[c] == 0 && c != a && c != b {
                    return;
                }
                if self.circ[c] != 0 {
                    let now = C::holds(self.g, c, self.circ[c], |e| self.e[e] == LINE);
                    if now != self.ok[c] {
                        self.ok[c] = now;
                        if now {
                            self.bad_circ -= 1;
                        } else {
                            self.bad_circ += 1;
                        }
                    }
                }
                let line = |e: usize| self.e[e] == LINE;
                if self.deg[c] > 2
                    || self.circ[c] != 0 && !self.ok[c] && C::breaks(self.g, c, self.circ[c], line, |_| {})
                {
                    self.faults.insert(c);
                } else {
                    self.faults.remove(&c);
                }
            });
        }
        old
    }

    /// The line out of cell `i` that is not on side `back`: the cell it leads to
    /// and its side. The walks over long loops are made of this.
    fn onward(&self, i: usize, back: usize) -> Option<(usize, usize)> {
        let (e, w) = (&self.e, self.g.w);
        // No edge off the board is ever a line, so that the one before a row's
        // first cell is none.
        if back != 0 && e[2 * i] == LINE {
            Some((i + 1, 0))
        } else if back != 1 && e[2 * i + 1] == LINE {
            Some((i + w, 1))
        } else if back != 2 && i > 0 && e[2 * i - 2] == LINE {
            Some((i - 1, 2))
        } else if back != 3 && i >= w && e[2 * (i - w) + 1] == LINE {
            Some((i - w, 3))
        } else {
            None
        }
    }

    /// Note the closed loop through cell `x`, which has two lines, if there is
    /// one. Both ways round are walked in turn, so that lines that are no loop
    /// cost only twice the way to their nearer end.
    fn close(&mut self, x: usize) {
        if self.loops.contains_key(&self.walked[x]) {
            return;
        }
        self.walks += 1;
        let id = self.walks;
        self.walked[x] = id;
        let mut found = Loop { at: x, first: x, cells: 1, circles: (self.circ[x] != 0) as usize };
        // The two walkers: the cell each has reached and the side it came in by.
        // Each takes the other's way out of `x` for the one it came by.
        let mut ends = [(x, 4); 2];
        for (k, d) in (0..4).filter(|&d| self.line(x, d)).enumerate() {
            ends[1 - k].1 = d;
        }
        for k in [0, 1].into_iter().cycle() {
            let (cur, back) = ends[k];
            let Some((n, d)) = self.onward(cur, back) else { return };
            if n == ends[1 - k].0 && cur != x {
                break;
            }
            if self.deg[n] != 2 {
                return;
            }
            self.walked[n] = id;
            found.cells += 1;
            found.first = found.first.min(n);
            found.circles += (self.circ[n] != 0) as usize;
            ends[k] = (n, d ^ 2);
        }
        self.loops.insert(id, found);
    }

    /// Whether the closed loops are wrong: all but one that has every line and circle.
    fn loops_wrong(&self) -> bool {
        match self.loops.first_key_value() {
            Some((_, l)) => self.loops.len() > 1 || l.cells != self.lines || l.circles != self.ncirc,
            None => false,
        }
    }

    /// The lines, in order, that branch or break a clue, as far as they are in
    /// this part of the board (columns, then rows).
    fn spoilt(&self, xs: Range<usize>, ys: Range<usize>) -> Vec<usize> {
        let w = self.g.w;
        let far = C::REACH + 1;
        let xs = xs.start.saturating_sub(far)..(xs.end + far).min(w);
        let ys = ys.start.saturating_sub(far)..(ys.end + far).min(self.g.h);
        let mut out = Vec::new();
        for y in ys {
            for &c in self.faults.range(y * w + xs.start..y * w + xs.end) {
                if self.deg[c] > 2 {
                    out.extend((0..4).filter(|&d| self.line(c, d)).filter_map(|d| self.g.edge(c, d)));
                }
                if self.circ[c] != 0 {
                    C::breaks(self.g, c, self.circ[c], |e| self.e[e] == LINE, |e| out.push(e));
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// Whether the line on edge `e` is a mistake, given the [`LoopGame::spoilt`] ones there.
    fn wrong(&self, e: usize, spoilt: &[usize]) -> bool {
        self.loops.contains_key(&self.walked[e / 2]) && self.loops_wrong() || spoilt.binary_search(&e).is_ok()
    }

    #[cfg(test)]
    pub(super) fn no_faults(&self) -> bool {
        self.faults.is_empty()
    }

    /// What is kept of the clues and cells as lines change is what the lines alone say.
    #[cfg(test)]
    pub(super) fn assert_kept(&self) {
        let line = |e: usize| self.e[e] == LINE;
        let mut bad = 0;
        for (c, &kind) in self.circ.iter().enumerate() {
            let deg = (0..4).filter(|&d| self.line(c, d)).count();
            let ok = kind != 0 && C::holds(self.g, c, kind, line);
            let broken = kind != 0 && C::breaks(self.g, c, kind, line, |_| {});
            assert!(!(ok && broken), "cell {c} both fulfilled and broken");
            assert_eq!(self.ok[c], ok, "cell {c}");
            assert_eq!(self.faults.contains(&c), deg > 2 || broken, "cell {c}");
            bad += (kind != 0 && !ok) as usize;
        }
        assert_eq!(self.bad_circ, bad);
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

    fn refresh(&mut self) {
        self.one_loop = self.bad_deg == 0
            && self.bad_circ == 0
            && self.loops.len() == 1
            && self.loops.values().all(|l| l.cells == self.lines);
    }

    /// Take back the last segment of the left stroke.
    fn retract(&mut self) -> bool {
        let Some(seg) = self.path.pop() else { return false };
        self.set_edge(seg.edge, seg.old);
        self.tip = seg.from;
        true
    }

    /// Take the left stroke off the board; the move that puts it back.
    fn lift(&mut self) -> MasyuMove {
        // Under the old rules a stroke may pass a segment more than once.
        let mut edges: Vec<usize> = self.path.iter().map(|s| s.edge).collect();
        edges.sort_unstable();
        edges.dedup();
        let drawn: Vec<u8> = edges.iter().map(|&e| self.e[e]).collect();
        while self.retract() {}
        edges.into_iter().zip(drawn).filter(|&(e, s)| self.e[e] != s).map(|(e, s)| (e as u32, s)).collect()
    }

    /// Take the left stroke back to its first `len` segments.
    fn cut(&mut self, len: usize) {
        while self.path.len() > len {
            self.retract();
        }
    }

    /// Take the left stroke one segment on in direction `d`, where the board goes on.
    fn extend(&mut self, d: usize) {
        let (from, edge) = (self.tip, self.g.edge(self.tip, d).expect("a side within the board"));
        let old = self.set_edge(edge, if self.e[edge] == LINE { EMPTY } else { LINE });
        self.path.push(Segment { from, edge, old });
        self.tip = self.g.step(from, d).expect("a side within the board");
    }

    /// Where on the left stroke's path cell `i` is, the stroke's last cell not counted.
    fn passed(&self, i: usize) -> Option<usize> {
        if self.old_rules {
            return self.path.len().checked_sub(1).filter(|&k| self.path[k].from == i);
        }
        self.path.iter().rposition(|s| s.from == i)
    }

    /// The left stroke follows the pointer.
    fn pull_to(&mut self, x: f32, y: f32) -> Act<MasyuMove> {
        let (w, h) = (self.g.w, self.g.h);
        // Outside the board the line runs along the edge.
        let (x, y) = (x.clamp(0.0, w as f32), y.clamp(0.0, h as f32));
        let before = std::mem::replace(&mut self.last, (x, y));
        let centre = |i: usize| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        // Cells to go along one axis.
        let go = |d: f32| ((d.abs() - REACH).ceil().max(0.0) as isize) * if d < 0.0 { -1 } else { 1 };
        let (tx, ty) = centre(self.tip);
        let goal = (self.tip as isize + go(x - tx) + go(y - ty) * w as isize) as usize;
        if goal == self.tip {
            return Act::None;
        }
        let far = |i: usize| (i % w).abs_diff(goal % w) + (i / w).abs_diff(goal / w);
        // A hand going back may cut the path's corners: if two or more steps back along the
        // path lead straight to the goal, that is the way it went.
        let (mut back, mut left) = (0, far(self.tip));
        for seg in self.path.iter().rev() {
            if far(seg.from) >= left {
                break;
            }
            (back, left) = (back + 1, far(seg.from));
        }
        if !self.old_rules && self.path.first().is_some_and(|s| s.from == self.tip) {
            // A closed loop stays, however far the pointer overshoots, until it goes back.
            if back == 0 || left > 0 {
                return Act::None;
            }
            self.cut(self.path.len() - back);
        }
        self.dragged = true;
        if back >= 2 {
            self.cut(self.path.len().saturating_sub(back));
        }
        if let Some(k @ 1..) = self.passed(goal) {
            self.cut(k);
        }
        while self.tip != goal {
            let (dx, dy) =
                ((goal % w) as isize - (self.tip % w) as isize, (goal / w) as isize - (self.tip / w) as isize);
            let across = match dx.abs().cmp(&dy.abs()) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Less => false,
                // Through the side of the cell that the pointer crossed first.
                std::cmp::Ordering::Equal => {
                    let cross = |from: f32, to: f32, c: f32| {
                        let side = c + 0.5 * (to - c).signum();
                        if (from - side) * (to - c) >= 0.0 { 0.0 } else { (side - from) / (to - from) }
                    };
                    let (cx, cy) = centre(self.tip);
                    cross(before.0, x, cx) <= cross(before.1, y, cy)
                }
            };
            let d = match (across, dx > 0, dy > 0) {
                (true, true, _) => 0,
                (true, false, _) => 2,
                (false, _, true) => 1,
                (false, _, false) => 3,
            };
            let next = self.g.step(self.tip, d).expect("the goal is on the board");
            let passed = self.passed(next);
            if let Some(k) = passed.filter(|&k| k > 0 || self.path.len() == 1) {
                // Back over the last segment, or into the stroke's own side.
                self.cut(k);
                continue;
            }
            self.extend(d);
            if passed.is_some() {
                // Round to the first cell: a closed loop, unless other lines end there.
                if matches!(self.deg[next], 0 | 2) {
                    break;
                }
                self.cut(0);
            }
        }
        self.refresh();
        Act::Redraw
    }

    /// If the pointer dipped towards a neighbouring row while it crossed the border under the
    /// stroke's last segment, and came back, the segment becomes the three round by that row.
    /// (Rows here are columns when the segment goes up or down.)
    fn bump(&mut self) -> bool {
        let Some(k) = self.path.len().checked_sub(1) else { return false };
        let (g, a, b) = (self.g, self.path[k].from, self.tip);
        let d = (0..4).find(|&d| g.step(a, d) == Some(b)).expect("a segment joins neighbours");
        // After a turn the hand may still be swinging out of it.
        if k > 0 && g.step(self.path[k - 1].from, d) != Some(a) {
            return false;
        }
        let (column, row) = ((a % g.w) as f32, (a / g.w) as f32);
        // A point's way past the border, and aside from the middle of the row.
        let seen = |&(x, y): &(f32, f32)| match d {
            0 => (x - column - 1.0, y - row - 0.5),
            1 => (y - row - 1.0, x - column - 0.5),
            2 => (column - x, y - row - 0.5),
            _ => (row - y, x - column - 0.5),
        };
        let crossed = |p: &[(f32, f32)]| seen(&p[0]).0 < 0.0 && seen(&p[1]).0 >= 0.0;
        let Some(i) = self.trail.windows(2).rposition(crossed) else { return false };
        let (before, after) = self.trail.split_at(i + 1);
        // Gone back over the border, or on to the next.
        if !after.last().is_some_and(|p| (0.0..=SPAN).contains(&seen(p).0)) {
            return false;
        }
        let ((u0, v0), (u1, v1)) = (seen(&before[i]), seen(&after[0]));
        let cross = v0 + (v1 - v0) * u0 / (u0 - u1);
        for (side, sign) in [((d + 1) % 2, 1.0), ((d + 1) % 2 + 2, -1.0)] {
            // The least and the greatest depth on the way from the border, as far as SPAN.
            let range = |way: &mut dyn Iterator<Item = &(f32, f32)>| {
                let (mut u0, mut v0) = (0.0, cross * sign);
                let (mut low, mut high) = (v0, v0);
                for (u, v) in way.map(seen) {
                    let (mut v, out) = (v * sign, u.abs() > SPAN);
                    if out {
                        // Where it left, however far apart the points are.
                        v = v0 + (v - v0) * (SPAN.copysign(u) - u0) / (u - u0);
                    }
                    (low, high) = (low.min(v), high.max(v));
                    if out {
                        break;
                    }
                    (u0, v0) = (u, v);
                }
                (low, high)
            };
            let (from, high0) = range(&mut before.iter().rev());
            let (to, high1) = range(&mut after.iter());
            let peak = high0.max(high1);
            let dipped = peak - from >= DIP && peak - to >= BACK && (ASIDE..=DEEP).contains(&peak);
            // The border was crossed in the dip, not beside it.
            if !dipped || cross * sign - from.max(to) < DIP / 2.0 {
                continue;
            }
            let round = [g.step(a, side), g.step(b, side)];
            if round.iter().any(|c| c.is_none_or(|c| self.passed(c).is_some())) {
                continue;
            }
            self.cut(k);
            for d in [side, d, (side + 2) % 4] {
                self.extend(d);
            }
            if self.path[0].from == b && !matches!(self.deg[b], 0 | 2) {
                // The straight segment closes a loop, this way it would not.
                self.cut(k);
                self.extend(d);
                return false;
            }
            let here = self.trail.len() - 1;
            self.trail.drain(..here);
            self.refresh();
            return true;
        }
        false
    }

    /// The right stroke: marks or clears the borders between the cells it visits.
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

    /// A key's line from cell `i` to its neighbour in direction `d`. Not during a
    /// stroke, whose segments are on the board but not yet a move.
    fn key_side(&self, i: usize, d: usize) -> Act<MasyuMove> {
        match self.g.edge(i, d) {
            Some(e) if self.path.is_empty() => Act::Move(vec![(e as u32, Self::stroke_for(Button::Left, self.e[e]))]),
            _ => Act::None,
        }
    }

    /// W, A, S, D. While the cursor is hidden they only show it, as its own keys do.
    fn side_key(&mut self, code: u32) -> Act<MasyuMove> {
        // In the order of the directions: right, down, left, up.
        let Some(d) = char::from_u32(code).and_then(|c| "dsaw".find(c.to_ascii_lowercase())) else {
            return Act::None;
        };
        let Some(i) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        self.key_side(i, d)
    }
}

impl<C: Clues> Rules for LoopGame<C> {
    type Move = MasyuMove;

    /// The lines of a closed loop are one mistake, held together by its first cell.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, i) = (self.g.w, y * self.g.w + x);
        if x >= w || y >= self.g.h || !self.loops_wrong() {
            return Vec::new();
        }
        self.loops.get(&self.walked[i]).map(|l| (l.first % w, l.first / w)).into_iter().collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.g.w as f32, self.g.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<MasyuMove> {
        match *input {
            Input::Key(NEW_DRAGS) => {
                self.old_rules = false;
                Act::None.or_redraw(!std::mem::replace(&mut self.marked, true))
            }
            Input::Key(NEW_BUMPS) => {
                self.bumps = true;
                Act::None.or_redraw(!std::mem::replace(&mut self.marked_bumps, true))
            }
            Input::Key(OLD_DRAGS) => {
                (self.old_rules, self.bumps) = (true, false);
                Act::None
            }
            Input::Down { x, y, button } if button != Button::Middle => {
                let hidden = self.cursor.pointer(cell_at(x, y, self.g.w, self.g.h));
                // A stroke whose release never came is finished now.
                let mv = self.lift();
                self.press = Some((x, y, button));
                self.last = (x, y);
                self.trail = vec![(x, y)];
                self.drag = cell_at(x, y, self.g.w, self.g.h);
                self.tip = self.drag.unwrap_or(0);
                self.dragged = false;
                self.stroke = None;
                if mv.is_empty() { Act::None.or_redraw(hidden) } else { Act::Move(mv).or_redraw(hidden) }
            }
            Input::Drag { x, y, button: Button::Left } if self.press.is_some_and(|p| p.2 == Button::Left) => {
                if self.drag.is_none() {
                    // Pressed outside: the stroke starts where the pointer enters.
                    self.drag = cell_at(x, y, self.g.w, self.g.h);
                    self.tip = self.drag.unwrap_or(0);
                    self.last = (x, y);
                    self.trail = vec![(x, y)];
                }
                if self.drag.is_none() {
                    return Act::None;
                }
                let act = self.pull_to(x, y);
                if !self.bumps {
                    return act;
                }
                if self.trail.len() == TRAIL {
                    self.trail.drain(..TRAIL / 2);
                }
                self.trail.push(self.last);
                act.or_redraw(self.bump())
            }
            Input::Drag { x, y, button } if self.press.is_some_and(|p| p.2 == button) => self.drag_to(x, y, button),
            Input::Up { .. } => {
                let Some((px, py, button)) = self.press.take() else { return Act::None };
                if self.dragged {
                    if button != Button::Left {
                        return Act::None;
                    }
                    let mv = self.lift();
                    self.refresh();
                    return if mv.is_empty() { Act::Redraw } else { Act::Move(mv) };
                }
                if button == Button::Left && !self.old_rules {
                    return Act::None;
                }
                // A short drag that ended just over a border meant that border.
                let (mut x, mut y) = (px, py);
                if button == Button::Left && (px.floor(), py.floor()) != (self.last.0.floor(), self.last.1.floor()) {
                    (x, y) = ((px + self.last.0) / 2.0, (py + self.last.1) / 2.0);
                }
                let Some(e) = self.nearest(x, y) else { return Act::None };
                Act::Move(vec![(e as u32, Self::stroke_for(button, self.e[e]))])
            }
            // A cell has no click of its own: Enter and X are its lines to the right and below.
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.key_side(i, if button == Button::Left { 0 } else { 1 }),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => self.side_key(code),
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &MasyuMove) -> Option<String> {
        let [(e, s), ref rest @ ..] = mv[..] else { return None };
        if !rest.is_empty() {
            let done = match s {
                LINE => "lines drawn",
                CROSS => "crosses",
                _ => "edges cleared",
            };
            return Some(format!("{} {done}", mv.len()));
        }
        let (a, b) = self.g.ends(e as usize);
        let w = self.g.w;
        let at = |i: usize| format!("r{}c{}", i / w + 1, i % w + 1);
        let what = match s {
            LINE => "line",
            CROSS => "cross",
            _ => "clear",
        };
        Some(format!("{what} {}-{}", at(a), at(b)))
    }

    fn apply(&mut self, mv: MasyuMove) -> MasyuMove {
        // Undo, redo or solve in the middle of a left stroke drops the stroke.
        if !self.path.is_empty() {
            self.lift();
            self.press = None;
        }
        let mut inv: MasyuMove = mv.into_iter().map(|(e, s)| (e, self.set_edge(e as usize, s))).collect();
        inv.reverse();
        self.refresh();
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
            // Lines of an unfinished stroke are dropped before this move is applied.
            if want != s || want == LINE && !self.path.is_empty() {
                mv.push((e as u32, want));
            }
        }
        mv
    }

    fn solve_steps(&self) -> Option<Vec<MasyuMove>> {
        // The lines of an unfinished stroke are no move yet.
        self.path.is_empty().then(|| crate::game::pieces(self.solve_move()))
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} {} satisfied; ", self.ncirc - self.bad_circ, self.ncirc, C::NAME);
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
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

impl<C: Clues> LoopGame<C> {
    /// The held stroke, not settled yet: what it adds is pale, what it removes dashed.
    fn ghost(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let centre = |i: usize| ((i % self.g.w) as f32 + 0.5, (i / self.g.w) as f32 + 0.5);
        let pale = tint(t.accent, t.cell, 1, 2);
        // Whether the path's segment `k` is a new line going the same way as `seg`.
        let goes_on = |k: usize, seg: &Segment| {
            self.path.get(k).is_some_and(|s| self.e[s.edge] == LINE && s.edge % 2 == seg.edge % 2)
        };
        for (k, seg) in self.path.iter().enumerate() {
            let (a, b) = self.g.ends(seg.edge);
            let ((ax, ay), (bx, by)) = (centre(a), centre(b));
            if bx < v.x0 || ax > v.x1 || by < v.y0 || ay > v.y1 {
                continue;
            }
            if self.e[seg.edge] == LINE {
                c.line(ax, ay, bx, by, WIDTH, pale);
                // Round off corners and line ends.
                let (from, to) = if seg.from == a { ((ax, ay), (bx, by)) } else { ((bx, by), (ax, ay)) };
                if !goes_on(k.wrapping_sub(1), seg) {
                    c.disc(from.0, from.1, WIDTH / 2.0, pale);
                }
                if goes_on(k + 1, seg) {
                    // Over the seam between the two.
                    let by = |from: f32, to: f32| 0.1 * (to - from);
                    let (dx, dy) = (by(from.0, to.0), by(from.1, to.1));
                    c.line(to.0 - dx, to.1 - dy, to.0 + dx, to.1 + dy, WIDTH, pale);
                } else {
                    c.disc(to.0, to.1, WIDTH / 2.0, pale);
                }
            } else if seg.old == LINE {
                for k in 0..4 {
                    let at = |p: f32| (ax + (bx - ax) * p, ay + (by - ay) * p);
                    let ((x0, y0), (x1, y1)) = (at(k as f32 / 4.0 + 0.0625), at(k as f32 / 4.0 + 0.1875));
                    c.line(x0, y0, x1, y1, 0.6 * WIDTH, pale);
                }
            }
        }
    }

    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.g.w, self.g.h);
        let mut fresh: Vec<usize> = self.path.iter().map(|s| s.edge).filter(|&e| self.e[e] == LINE).collect();
        fresh.sort_unstable();
        // A line that does not hang on the held stroke.
        let settled = |e: usize| self.e[e] == LINE && (fresh.is_empty() || fresh.binary_search(&e).is_err());
        let line = |i: usize, d: usize| self.g.edge(i, d).is_some_and(settled);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        if s > 1 || v.scale < DETAIL_SCALE {
            // Flat samples: cells on a line, else circles shaded by kind, merged into runs.
            let wrong_loops = self.loops_wrong();
            let colour = |i: usize| match (self.deg[i] > 0, self.circ[i]) {
                (true, _) if wrong_loops && self.loops.contains_key(&self.walked[i]) => t.err,
                (true, _) => t.accent,
                (_, 0) => t.cell,
                (_, k) => C::far(k, t),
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
            if s == 1 {
                let pale = tint(t.accent, t.cell, 1, 2);
                for i in self.path.iter().map(|s| s.from).chain((!self.path.is_empty()).then_some(self.tip)) {
                    let (x, y) = (i % w, i / w);
                    if (x0..x1).contains(&x) && (y0..y1).contains(&y) && !(0..4).any(|d| line(i, d)) {
                        c.rect(x as f32, y as f32, 1.0, 1.0, pale);
                    }
                }
            }
            // Mistakes are marked over the samples, which may pass them by, and large
            // enough to be seen. A loop needs one mark: a small one has no other.
            let side = (s as f32).max(4.0 / v.scale);
            let loops = self.loops.values().filter(|_| wrong_loops).map(|l| l.at);
            for i in self.faults.iter().copied().chain(loops) {
                let (x, y) = (i % w / s * s, i / w / s * s);
                if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                    c.rect(x as f32, y as f32, side.min((w - x) as f32), side.min((h - y) as f32), t.err);
                }
            }
            c.frame(t, w, h);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        let clues = |c: &mut Canvas| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    if self.circ[i] != 0 {
                        let look = Look { broken: self.faults.contains(&i), fulfilled: self.ok[i] };
                        C::draw(self.circ[i], (x as f32 + 0.5, y as f32 + 0.5), look, v, t, c);
                    }
                }
            }
        };
        if !C::OVER {
            clues(c);
        }
        self.ghost(v, t, c);
        // Lines, merged into straight runs of one colour; they may start off screen.
        let spoilt = self.spoilt(x0..x1, y0..y1);
        let colour = |e: usize| settled(e).then(|| if self.wrong(e, &spoilt) { t.err } else { t.accent });
        for y in y0..y1 {
            let mut x = x0.saturating_sub(1);
            while x < x1 {
                let Some(k) = colour(2 * (y * w + x)) else {
                    x += 1;
                    continue;
                };
                let start = x;
                while x < x1 && colour(2 * (y * w + x)) == Some(k) {
                    x += 1;
                }
                let fy = y as f32 + 0.5;
                c.line(start as f32 + 0.5, fy, x as f32 + 0.5, fy, WIDTH, k);
            }
        }
        for x in x0..x1 {
            let mut y = y0.saturating_sub(1);
            while y < y1 {
                let Some(k) = colour(2 * (y * w + x) + 1) else {
                    y += 1;
                    continue;
                };
                let start = y;
                while y < y1 && colour(2 * (y * w + x) + 1) == Some(k) {
                    y += 1;
                }
                let fx = x as f32 + 0.5;
                c.line(fx, start as f32 + 0.5, fx, y as f32 + 0.5, WIDTH, k);
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                // Round off corners and line ends.
                if self.deg[i] > 0
                    && (0..4).any(|d| line(i, d))
                    && !(line(i, 0) && line(i, 2) || line(i, 1) && line(i, 3))
                {
                    let all_wrong = (0..4).filter(|&d| line(i, d)).all(|d| {
                        let e = self.g.edge(i, d).expect("a line is on the board");
                        self.wrong(e, &spoilt)
                    });
                    c.disc(cx, cy, WIDTH / 2.0, if all_wrong { t.err } else { t.accent });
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
        if C::OVER {
            clues(c);
        }
        if self.dragged && self.press.is_some_and(|p| p.2 == Button::Left) {
            let (x, y) = ((self.tip % w) as f32 + 0.5, (self.tip / w) as f32 + 0.5);
            if C::OVER && self.circ[self.tip] != 0 {
                c.ring(x, y, 0.42, 0.08, t.good);
            } else {
                c.disc(x, y, 0.2, t.good);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, load};

    fn parsed(w: usize, h: usize, seed: &str) -> MasyuGame {
        parsed_at(w, h, "normal", seed)
    }

    fn parsed_at(w: usize, h: usize, d: &str, seed: &str) -> MasyuGame {
        parse(&generate("masyu", &format!("w={w},h={h},d={d}"), seed).unwrap()).unwrap()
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
                    assert!(solve(game.g, &game.circ, true), "{w}x{h} seed {seed}: not proven");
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
            for d in ["easy", "normal", "hard"] {
                for seed in 0..5 {
                    let game = parsed_at(w, h, d, &format!("u{seed}"));
                    assert_eq!(count_solutions(game.g, &game.circ, 2), 1, "{w}x{h} {d} seed {seed}");
                }
            }
        }
    }

    fn unique_board(w: usize, h: usize, d: &str, seed: &str) -> MasyuGame {
        parse(&generate("masyu", &format!("w={w},h={h},d={d},unique=on"), seed).unwrap()).unwrap()
    }

    /// Without unique solution the boards are what they were before the setting.
    #[test]
    fn unique_off_gives_the_boards_of_before() {
        for (params, seed, before) in [
            ("w=4,h=4,d=easy", "a", 0xb16845d71e547df9),
            ("w=4,h=4,d=easy", "b", 0x508f9bc5fa6b3203),
            ("w=7,h=7,d=normal", "a", 0x1cb5c7757dfbbce5),
            ("w=7,h=7,d=normal", "b", 0xc973ed72e2a90ec3),
            ("w=10,h=10,d=hard", "a", 0x384a76f4e1dd7a7b),
            ("w=10,h=10,d=hard", "b", 0x7d57e76adf3c21ad),
            ("w=15,h=12,d=easy", "a", 0x5583acb179e064bd),
            ("w=15,h=12,d=easy", "b", 0xa4def9187d1447f3),
            ("w=40,h=40,d=normal", "a", 0xc57391ec6915aab0),
            ("w=40,h=40,d=normal", "b", 0x5bde9b5cceeb982b),
            ("w=41,h=40,d=hard", "a", 0x90fa55b9b954f1bc),
            ("w=41,h=40,d=hard", "b", 0x623b434f7eb2ca39),
            ("w=100,h=70,d=easy", "a", 0x677a9283339be3e4),
            ("w=100,h=70,d=easy", "b", 0xe4a3efb1c008f39d),
        ] {
            for params in [params.to_string(), format!("{params},unique=off")] {
                let desc = generate("masyu", &params, seed).unwrap();
                let hash = desc.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
                assert_eq!(hash, before, "{params} {seed}");
            }
        }
    }

    #[test]
    fn a_unique_board_has_one_solution_by_brute_force() {
        for (w, h) in [(4, 4), (5, 4), (5, 5), (6, 5)] {
            for d in ["easy", "normal", "hard"] {
                for seed in 0..6 {
                    let game = unique_board(w, h, d, &format!("b{seed}"));
                    assert_eq!(count_solutions(game.g, &game.circ, 2), 1, "{w}x{h} {d} seed {seed}");
                }
            }
        }
    }

    /// The way of large boards, on boards small enough to count.
    #[test]
    fn a_mended_and_thinned_board_has_one_solution() {
        for (w, h) in [(4, 4), (5, 4), (6, 5)] {
            for diff in [EASY, 1] {
                for seed in 0..6 {
                    let g = Grid { w, h };
                    let mut rng = Rng::new(seed);
                    let (_, mut circ) =
                        std::iter::repeat_with(|| mend(g, diff != EASY, &mut rng)).flatten().next().unwrap();
                    spare_circles(g, &mut circ, diff, diff != EASY, &mut rng);
                    assert_eq!(count_solutions(g, &circ, 2), 1, "{w}x{h} {diff} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proven() {
        for (w, h, d) in [(41, 40, "normal"), (60, 45, "easy"), (45, 60, "hard"), (4, 500, "normal")] {
            let game = unique_board(w, h, d, "large");
            assert!(solve(game.g, &game.circ, d != "easy"), "{w}x{h} {d}: not proven");
            let (len, cells) = loop_cells(game.g, &game.sol);
            assert_eq!(len, cells, "{w}x{h}: more than one loop");
            let all = candidates(game.g, &game.sol).iter().filter(|&&k| k != 0).count();
            let shown = game.ncirc as usize;
            println!("{w}x{h} {d}: {shown} of {all} circles");
            assert!(shown * 10 <= all * 9, "{w}x{h} {d}: {shown} of {all} circles shown");
        }
    }

    #[test]
    fn unique_is_switched_off_above_the_limit() {
        let params = |w| crate::normalize("masyu", &format!("w={w},h=200,unique=on")).unwrap();
        assert!(params(200).contains("unique=on"));
        assert!(params(201).contains("unique=off"));
    }

    fn click(game: &mut Box<dyn Game>, x: f32, y: f32, button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    /// Drag over the border a point is close to: the right one or the one below of its cell.
    fn cross(game: &mut Box<dyn Game>, x: f32, y: f32) {
        let (cx, cy) = (x.floor() + 0.5, y.floor() + 0.5);
        down(game, cx, cy);
        drag(game, &[if x - cx > y - cy { (cx + 1.0, cy) } else { (cx, cy + 1.0) }]);
        up(game);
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
                    cross(&mut game, x + 0.97, y + 0.5);
                }
                if m & 2 != 0 {
                    assert!(!game.solved());
                    cross(&mut game, x + 0.5, y + 0.97);
                }
            }
            assert!(game.solved(), "seed {seed}: {}", game.status());
            assert!(game.status().contains("solved"));
            assert!(game.undo());
            assert!(!game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let d = generate("masyu", "", "keys").unwrap();
        let puzzle = parse(&d).unwrap();
        let (g, sol) = (puzzle.g, puzzle.sol);
        let mut game = load("masyu", &d).unwrap();
        // A side's key only shows the hidden cursor.
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        for (n, e) in (0..2 * g.w * g.h).filter(|&e| sol[e / 2] >> (e % 2) & 1 == 1).enumerate() {
            assert!(!game.solved());
            // By turns from both of the line's cells, with every key that draws.
            let (a, b) = g.ends(e);
            let (i, code) = match (e % 2 == 0, n % 4) {
                (true, 0) => (a, key::ENTER),
                (true, 1 | 3) => (b, 'A' as u32),
                (true, _) => (a, 'd' as u32),
                (false, 0) => (a, 'x' as u32),
                (false, 1 | 3) => (b, 'w' as u32),
                (false, _) => (a, 's' as u32),
            };
            press_at(game.as_mut(), g.w, &mut at, i, code);
        }
        assert!(game.solved(), "{}", game.status());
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
            if let Act::Move(m) = game.input(&Input::Up { x, y, button: Button::Left }) {
                moves.push(m);
            }
            for m in moves {
                game.apply(m);
            }
        };
        drag(&mut game, &[(0.5, 0.5), (1.5, 0.5), (1.5, 1.5), (0.5, 1.5)]);
        drag(&mut game, &[(0.5, 1.5), (0.5, 0.5)]);
        assert_eq!(game.lines, 4);
        assert!(game.solved(), "one square with no circles is one loop");
        drag(&mut game, &[(3.5, 1.5), (4.5, 1.5), (4.5, 2.5), (3.5, 2.5)]);
        drag(&mut game, &[(3.5, 2.5), (3.5, 1.5)]);
        assert_eq!(game.lines, 8);
        assert_eq!(game.bad_deg, 0);
        assert!(!game.solved(), "two loops win");
        assert!(game.status().contains("more than one loop"));
    }

    #[test]
    fn difficulty_changes_circles_and_deductions() {
        let mut sum = [0; 3];
        let mut beyond = 0;
        for seed in 0..20 {
            let s = format!("c{seed}");
            let [easy, normal, hard] = ["easy", "normal", "hard"].map(|d| parsed_at(8, 8, d, &s));
            assert!(solve(easy.g, &easy.circ, false), "easy seed {seed} needs more than the local rules");
            assert!(solve(normal.g, &normal.circ, true), "normal seed {seed}");
            let mut budget = usize::MAX;
            assert!(Prober::new(hard.g, &hard.circ, &hard.sol).finishes(&mut budget), "hard seed {seed}");
            beyond += !solve(hard.g, &hard.circ, true) as usize;
            for (t, b) in sum.iter_mut().zip([&easy, &normal, &hard]) {
                *t += b.ncirc;
            }
        }
        println!("8x8, circles of 20 boards: {sum:?}, {beyond} hard ones beyond normal");
        assert!(sum[0] * 10 >= sum[1] * 12, "{sum:?}");
        assert!(sum[1] * 10 >= sum[2] * 12, "{sum:?}");
        assert!(beyond >= 18, "only {beyond} of 20 hard boards need a trial");
    }

    /// A game without circles.
    fn blank(w: usize, h: usize) -> Box<dyn Game> {
        load("masyu", &blank_desc(w, h)).unwrap()
    }

    fn blank_desc(w: usize, h: usize) -> Vec<u8> {
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        for bytes in [(w * h).div_ceil(8), (w * h).div_ceil(8), (w * h).div_ceil(4)] {
            out.bytes(&vec![0; bytes]);
        }
        out.0
    }

    fn down(game: &mut Box<dyn Game>, x: f32, y: f32) {
        game.input(&Input::Down { x, y, button: Button::Left });
    }

    fn drag(game: &mut Box<dyn Game>, pts: &[(f32, f32)]) {
        for &(x, y) in pts {
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
    }

    fn up(game: &mut Box<dyn Game>) {
        game.input(&Input::Up { x: 0.0, y: 0.0, button: Button::Left });
    }

    /// What is drawn, to compare positions.
    fn drawn(game: &dyn Game) -> Vec<f32> {
        let (w, h) = game.size();
        let mut c = Canvas::default();
        let view = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 40.0 };
        game.draw(&view, &Theme::LIGHT, &mut c);
        c.cmds
    }

    fn blank_picture(w: usize, h: usize) -> Vec<f32> {
        with_lines(w, h, &[])
    }

    /// The picture after a drag over each of these borders.
    fn with_lines(w: usize, h: usize, borders: &[(f32, f32)]) -> Vec<f32> {
        let mut game = blank(w, h);
        for &(x, y) in borders {
            cross(&mut game, x, y);
        }
        drawn(&*game)
    }

    #[test]
    fn dragging_back_takes_the_line_back() {
        let mut game = blank(6, 6);
        let (start, status) = (drawn(&*game), game.status());
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(1.5, 0.5), (2.5, 0.5), (2.5, 1.5), (2.5, 2.5)]);
        assert_ne!(game.status(), status);
        drag(&mut game, &[(2.5, 1.5), (2.5, 0.5), (1.5, 0.5), (0.5, 0.5)]);
        assert_eq!(game.status(), status);
        up(&mut game);
        assert_eq!(drawn(&*game), start);
        assert!(!game.can_undo(), "a stroke taken back leaves an undo step");
        // A U, taken back to the middle of its base.
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(0.5, 1.5), (0.5, 2.5), (1.5, 2.5), (2.5, 2.5), (2.5, 1.5), (2.5, 0.5)]);
        drag(&mut game, &[(2.5, 1.5), (2.5, 2.5), (1.5, 2.5)]);
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &[(0.5, 0.95), (0.5, 1.95), (0.95, 2.5)]));
        assert!(game.undo());
        assert_eq!(drawn(&*game), start);
        assert!(!game.can_undo(), "a stroke is more than one undo step");
        assert!(game.redo());
        assert_eq!(drawn(&*game), with_lines(6, 6, &[(0.5, 0.95), (0.5, 1.95), (0.95, 2.5)]));
    }

    #[test]
    fn a_drag_over_drawn_lines_erases_them() {
        let mut game = blank(6, 6);
        let start = drawn(&*game);
        let three = with_lines(6, 6, &[(0.95, 0.5), (1.95, 0.5), (2.95, 0.5)]);
        for want in [&three, &start] {
            down(&mut game, 0.5, 0.5);
            drag(&mut game, &[(1.5, 0.5), (2.5, 0.5), (3.5, 0.5)]);
            up(&mut game);
            assert_eq!(&drawn(&*game), want);
        }
        assert!(game.undo());
        assert_eq!(drawn(&*game), three);
        assert!(game.undo());
        assert_eq!(drawn(&*game), start);
        assert!(!game.can_undo());
    }

    #[test]
    fn a_drag_inverts_each_segment_it_passes() {
        let mut game = blank(6, 6);
        cross(&mut game, 1.95, 0.5);
        cross(&mut game, 3.95, 0.5);
        let before = drawn(&*game);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(1.5, 0.5), (2.5, 0.5), (3.5, 0.5), (4.5, 0.5)]);
        up(&mut game);
        let after = with_lines(6, 6, &[(0.95, 0.5), (2.95, 0.5)]);
        assert_eq!(drawn(&*game), after);
        assert!(game.undo());
        assert_eq!(drawn(&*game), before, "a stroke is more than one undo step");
        assert!(game.redo());
        assert_eq!(drawn(&*game), after);
    }

    #[test]
    fn one_stroke_closes_a_loop_and_stays_closed_when_the_pointer_overshoots() {
        let mut game = blank(6, 6);
        let square = [(1.5, 0.5), (1.5, 1.5), (0.5, 1.5), (0.5, 0.5)];
        let all = [(0.95, 0.5), (1.5, 0.95), (0.95, 1.5), (0.5, 0.95)];
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &square);
        assert!(game.solved());
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &all));
        assert!(game.undo());
        // Round and on, then far away: still closed.
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &square);
        drag(&mut game, &[(1.5, 0.5), (4.5, 0.5), (4.5, 4.5)]);
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &all));
        assert!(game.undo());
        assert_eq!(drawn(&*game), blank_picture(6, 6));
        assert!(!game.can_undo());
    }

    #[test]
    fn a_left_press_that_reaches_no_other_cell_does_nothing() {
        let mut game = blank(6, 6);
        cross(&mut game, 2.95, 2.5);
        let before = drawn(&*game);
        // On a border with and without a line, and over it by less than a cell's edge.
        for pts in
            [&[(2.95, 2.5)][..], &[(0.95, 0.5)], &[(0.5, 0.99)], &[(0.95, 0.5), (1.1, 0.5)], &[(0.1, 0.1), (0.9, 0.9)]]
        {
            down(&mut game, pts[0].0, pts[0].1);
            drag(&mut game, pts);
            let (x, y) = pts[pts.len() - 1];
            game.input(&Input::Up { x, y, button: Button::Left });
            assert_eq!(drawn(&*game), before, "{pts:?}");
        }
        assert!(game.undo() && !game.can_undo());
    }

    #[test]
    fn a_stroke_into_itself_is_taken_back_to_that_cell() {
        // Along the top, down, back and up into the stroke's third cell, and on from there.
        let round = [(1.5, 1.5), (2.5, 1.5), (3.5, 1.5), (3.5, 2.5), (2.5, 2.5), (2.5, 1.5)];
        let mut game = blank(6, 6);
        down(&mut game, 0.5, 1.5);
        drag(&mut game, &round);
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &[(0.95, 1.5), (1.95, 1.5)]));
        game.undo();
        down(&mut game, 0.5, 1.5);
        drag(&mut game, &round);
        drag(&mut game, &[(2.5, 0.5)]);
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &[(0.95, 1.5), (1.95, 1.5), (2.5, 0.95)]));
        // Round to the first cell, where a line ends already: no loop can close there.
        let mut game = blank(6, 6);
        cross(&mut game, 0.95, 1.5);
        let before = drawn(&*game);
        down(&mut game, 1.5, 1.5);
        drag(&mut game, &[(2.5, 1.5), (2.5, 2.5), (1.5, 2.5), (1.5, 1.5)]);
        up(&mut game);
        assert_eq!(drawn(&*game), before);
    }

    /// Whatever the drag, the board is the one before the press with each segment
    /// of one path inverted, from the pressed cell to the pointer's.
    #[test]
    fn a_stroke_changes_only_its_path() {
        let mut rng = Rng::new(5);
        let mut game = parsed(7, 7, "stroke");
        let (mut closed, mut cut, mut bumps) = (0, 0, 0);
        for round in 0..3000 {
            if round % 20 == 0 {
                let clear = (0..98).map(|e| (e, EMPTY)).collect();
                game.apply(clear);
            }
            let before = game.e.clone();
            let mut at = (rng.below(700) as f32 / 100.0, rng.below(700) as f32 / 100.0);
            let first = cell_at(at.0, at.1, 7, 7).unwrap();
            game.input(&Input::Down { x: at.0, y: at.1, button: Button::Left });
            // A third of the drags jump over cells.
            let reach = if round % 3 == 0 { 800 } else { 90 };
            for _ in 0..40 {
                let mut go = |v: f32| (v + (rng.below(2 * reach + 1) as f32 - reach as f32) / 100.0).clamp(-0.5, 7.5);
                at = (go(at.0), go(at.1));
                let len = game.path.len();
                game.input(&Input::Drag { x: at.0, y: at.1, button: Button::Left });
                cut += (game.path.len() + 1 < len) as usize;
                // Only a bump leaves no more of the trail than the pointer.
                bumps += (game.trail.len() == 1) as usize;
                let (mut want, mut cur) = (before.clone(), first);
                let mut seen = [false; 49];
                for seg in &game.path {
                    assert_eq!(seg.from, cur);
                    assert!(!std::mem::replace(&mut seen[cur], true), "a cell passed twice");
                    let (a, b) = game.g.ends(seg.edge);
                    cur = if a == cur { b } else { a };
                    want[seg.edge] = if before[seg.edge] == LINE { EMPTY } else { LINE };
                }
                assert_eq!((cur, &want), (game.tip, &game.e));
                if !game.path.is_empty() && cur == first {
                    closed += 1;
                    assert!(matches!(game.deg[cur], 0 | 2));
                } else {
                    assert!(!seen[cur]);
                    let (x, y) = ((cur % 7) as f32 + 0.5, (cur / 7) as f32 + 0.5);
                    let off = (at.0.clamp(0.0, 7.0) - x).abs().max((at.1.clamp(0.0, 7.0) - y).abs());
                    assert!(off < REACH + 0.001, "the stroke is not at the pointer");
                }
            }
            let held = game.e.clone();
            if let Act::Move(mv) = game.input(&Input::Up { x: at.0, y: at.1, button: Button::Left }) {
                assert_eq!(game.e, before);
                let back = game.apply(mv);
                assert_eq!(game.e, held);
                let again = game.apply(back);
                assert_eq!(game.e, before);
                game.apply(again);
            } else {
                assert_eq!(held, before);
            }
        }
        assert!(closed > 100 && cut > 100 && bumps > 100, "{closed} closed, {cut} cut, {bumps} bumps");
    }

    /// The points of a hand's way through `corners`, its turns rounded off, every `step` of a cell.
    fn hand(corners: &[(f32, f32)], round: usize, step: f32) -> Vec<(f32, f32)> {
        let mut way = corners.to_vec();
        for _ in 0..round {
            let mut next = vec![way[0]];
            for p in way.windows(2) {
                let at = |t: f32| (p[0].0 + (p[1].0 - p[0].0) * t, p[0].1 + (p[1].1 - p[0].1) * t);
                next.extend([at(0.2), at(0.8)]);
            }
            next.push(way[way.len() - 1]);
            way = next;
        }
        let (mut out, mut left) = (vec![way[0]], step);
        for p in way.windows(2) {
            let (dx, dy) = (p[1].0 - p[0].0, p[1].1 - p[0].1);
            let len = dx.hypot(dy);
            while left <= len {
                out.push((p[0].0 + dx * left / len, p[0].1 + dy * left / len));
                left += step;
            }
            left -= len;
        }
        out.push(way[way.len() - 1]);
        out
    }

    /// The cells a stroke goes through, as it is held on an empty 9x9 board.
    fn held(game: &mut MasyuGame, way: &[(f32, f32)]) -> Vec<(usize, usize)> {
        game.input(&Input::Down { x: way[0].0, y: way[0].1, button: Button::Left });
        for &(x, y) in &way[1..] {
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        cells(game)
    }

    fn cells(game: &MasyuGame) -> Vec<(usize, usize)> {
        game.path.iter().map(|s| s.from).chain([game.tip]).map(|i| (i % 9, i / 9)).collect()
    }

    const STEPS: [f32; 4] = [0.05, 0.1, 0.15, 0.2];

    /// The eight ways to turn and mirror the 9x9 board.
    fn turned(k: usize, (x, y): (f32, f32)) -> (f32, f32) {
        let (x, y) = if k & 1 == 0 { (x, y) } else { (9.0 - x, y) };
        let (x, y) = if k & 2 == 0 { (x, y) } else { (x, 9.0 - y) };
        if k & 4 == 0 { (x, y) } else { (y, x) }
    }

    fn turned_cells(k: usize, cells: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let turn = |&(x, y): &(usize, usize)| {
            let (x, y) = turned(k, (x as f32 + 0.5, y as f32 + 0.5));
            (x as usize, y as usize)
        };
        cells.iter().map(turn).collect()
    }

    #[test]
    fn a_dip_towards_the_next_row_goes_round_by_it() {
        for dip in [0.35, 0.4, 0.45] {
            let low = 4.5 + dip;
            // Between two cells alone, within a straight stroke, and with feet set too wide or too narrow.
            let alone = [(3.5, 4.5), (3.5, low), (4.5, low), (4.5, 4.5)];
            let within = [(1.5, 4.5), (3.5, 4.5), (3.5, low), (4.5, low), (4.5, 4.5), (6.5, 4.5)];
            let wide = [(1.5, 4.5), (3.3, 4.5), (3.3, low), (4.7, low), (4.7, 4.5), (6.5, 4.5)];
            let narrow = [(1.5, 4.5), (3.6, 4.5), (3.7, low), (4.3, low), (4.4, 4.5), (6.5, 4.5)];
            let round = [(3, 4), (3, 5), (4, 5), (4, 4)];
            let long = [&[(1, 4), (2, 4)][..], &round, &[(5, 4), (6, 4)]].concat();
            for (way, want) in [(&alone[..], &round[..]), (&within, &long), (&wide, &long), (&narrow, &long)] {
                for (k, step, corners) in
                    (0..8).flat_map(|k| STEPS.map(|s| (k, s))).flat_map(|(k, s)| [0, 1, 2].map(|c| (k, s, c)))
                {
                    let mut game = parse(&blank_desc(9, 9)).unwrap();
                    let way: Vec<_> = hand(way, corners, step).into_iter().map(|p| turned(k, p)).collect();
                    let got = held(&mut game, &way);
                    assert_eq!(got, turned_cells(k, want), "dip {dip}, turn {k}, step {step}, {corners}: {way:?}");
                }
            }
        }
    }

    #[test]
    fn a_bump_is_taken_back_like_any_line() {
        let mut game = parse(&blank_desc(9, 9)).unwrap();
        let way = hand(&[(2.5, 4.5), (3.5, 4.5), (3.5, 4.9), (4.5, 4.9), (4.5, 4.5)], 1, 0.1);
        assert_eq!(held(&mut game, &way), [(2, 4), (3, 4), (3, 5), (4, 5), (4, 4)]);
        for (x, y) in hand(&[(4.5, 4.5), (3.5, 4.5)], 0, 0.1) {
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        assert_eq!(cells(&game), [(2, 4), (3, 4)]);
        // And straight this time.
        for (x, y) in hand(&[(3.5, 4.5), (4.5, 4.5)], 0, 0.1) {
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        assert_eq!(cells(&game), [(2, 4), (3, 4), (4, 4)]);
    }

    #[test]
    fn an_off_centre_or_wavering_stroke_stays_straight() {
        let want: Vec<_> = (1..8).map(|x| (x, 4)).collect();
        for k in 0..8 {
            for step in STEPS {
                // Off the centre by `aside`, swaying by `sway` once in `wave` cells from any phase.
                for (aside, sway) in [(0.3, 0.0), (0.0, 0.2), (0.3, 0.2)] {
                    for (wave, phase) in [1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 12.0]
                        .into_iter()
                        .flat_map(|w| (0..8).map(move |p| (w, p as f32 / 8.0)))
                    {
                        // Waves this short about a line this far out are dips of 0.4.
                        if aside > 0.0 && sway > 0.0 && wave < 3.0 {
                            continue;
                        }
                        let way: Vec<_> = (0..=(6.0 / step).round() as usize)
                            .map(|i| i as f32 * step)
                            .map(|x| (1.5 + x, 4.5 + aside + sway * ((x / wave + phase) * std::f32::consts::TAU).sin()))
                            .map(|p| turned(k, p))
                            .collect();
                        if turned_cells(k, &want)[0] != (way[0].0 as usize, way[0].1 as usize) {
                            continue; // Pressed on the border to the next row, or past it.
                        }
                        let mut game = parse(&blank_desc(9, 9)).unwrap();
                        let got = held(&mut game, &way);
                        assert_eq!(got, turned_cells(k, &want), "{aside} {sway} {wave} {phase} {step} {k}");
                    }
                }
                // A slow drift to the border and back.
                let way = hand(&[(1.5, 4.5), (4.5, 4.95), (7.5, 4.5)], 1, step);
                let way: Vec<_> = way.into_iter().map(|p| turned(k, p)).collect();
                let mut game = parse(&blank_desc(9, 9)).unwrap();
                assert_eq!(held(&mut game, &way), turned_cells(k, &want));
            }
        }
    }

    #[test]
    fn a_slanted_stroke_is_a_staircase() {
        for k in 0..8 {
            for (to, step) in [2.0, 3.0, 4.0, 5.5, 7.0, 8.5].into_iter().flat_map(|y| STEPS.map(|s| (y, s))) {
                let way: Vec<_> = hand(&[(0.6, 0.4), (8.5, to)], 0, step).into_iter().map(|p| turned(k, p)).collect();
                let mut game = parse(&blank_desc(9, 9)).unwrap();
                let got = held(&mut game, &way);
                // As short as a way to its end can be: no step back or aside.
                let (first, last) = (got[0], got[got.len() - 1]);
                assert_eq!(got.len(), 1 + first.0.abs_diff(last.0) + first.1.abs_diff(last.1), "{to} {step} {k}");
                for c in got {
                    let touched = |&(x, y): &(f32, f32)| {
                        (x - c.0 as f32 - 0.5).abs() < REACH && (y - c.1 as f32 - 0.5).abs() < REACH
                    };
                    assert!(way.iter().any(touched), "{c:?} is off the way");
                }
            }
        }
    }

    #[test]
    fn a_turn_drawn_low_is_no_bump() {
        // Down, along the bottom a little low, and up again.
        for low in [1.5, 1.7, 1.9, 2.1] {
            for (corners, step) in [0, 1, 2].into_iter().flat_map(|c| STEPS.map(|s| (c, s))) {
                let way = hand(&[(3.5, 0.5), (3.5, low), (4.5, low), (4.5, 0.5)], corners, step);
                let mut game = parse(&blank_desc(9, 9)).unwrap();
                assert_eq!(held(&mut game, &way), [(3, 0), (3, 1), (4, 1), (4, 0)], "{low} {corners} {step}");
            }
        }
    }

    #[test]
    fn a_dip_in_an_old_journal_stays_straight() {
        let mut game = parse(&blank_desc(9, 9)).unwrap();
        let way = hand(&[(3.5, 4.5), (3.5, 4.9), (4.5, 4.9), (4.5, 4.5)], 1, 0.1);
        game.input(&Input::Key(OLD_DRAGS));
        game.input(&Input::Key(NEW_DRAGS));
        assert_eq!(held(&mut game, &way), [(3, 4), (4, 4)]);
        game.input(&Input::Up { x: 4.5, y: 4.5, button: Button::Left });
        // Played on, the journal says that dips count from here.
        assert!(matches!(game.input(&Input::Key(NEW_BUMPS)), Act::Redraw));
        assert!(matches!(game.input(&Input::Key(NEW_BUMPS)), Act::None));
        assert_eq!(held(&mut game, &way), [(3, 4), (3, 5), (4, 5), (4, 4)]);
    }

    #[test]
    fn a_held_stroke_is_drawn_apart_from_settled_lines() {
        let mut game = blank(6, 6);
        cross(&mut game, 1.95, 0.5);
        let pale = tint(Theme::LIGHT.accent, Theme::LIGHT.cell, 1, 2);
        let count = |game: &dyn Game, scale: f32| {
            let mut c = Canvas::default();
            game.draw(&View { x0: 0.0, y0: 0.0, x1: 6.0, y1: 6.0, scale }, &Theme::LIGHT, &mut c);
            c.cmds.iter().filter(|&&v| v == pale as f32).count()
        };
        assert_eq!(count(&*game, 40.0), 0);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(1.5, 0.5), (2.5, 0.5)]);
        // A line with two round ends, and four dashes; far away two cells.
        assert_eq!(count(&*game, 40.0), 3 + 4);
        assert_eq!(count(&*game, 4.0), 3);
        up(&mut game);
        assert_eq!((count(&*game, 40.0), count(&*game, 4.0)), (0, 0));
    }

    /// The lines shown as mistakes and the circles so shown.
    fn marks(game: &MasyuGame) -> (Vec<usize>, Vec<usize>) {
        let spoilt = game.spoilt(0..game.g.w, 0..game.g.h);
        let lines = (0..game.e.len()).filter(|&e| game.e[e] == LINE && game.wrong(e, &spoilt)).collect();
        (lines, game.faults.iter().copied().filter(|&c| game.circ[c] != 0).collect())
    }

    /// The marks worked out from the lines alone.
    fn recount(game: &MasyuGame) -> (Vec<usize>, Vec<usize>) {
        let g = game.g;
        let n = g.w * g.h;
        let line = |e: usize| game.e[e] == LINE;
        let at = |i: usize| (0..4).filter_map(|d| g.edge(i, d)).filter(|&e| line(e)).collect::<Vec<_>>();
        let mut wrong = BTreeSet::new();
        let mut circles = Vec::new();
        for (c, &kind) in game.circ.iter().enumerate() {
            if at(c).len() > 2 {
                wrong.extend(at(c));
            }
            if kind != 0 {
                let broken = breaks(g, c, kind, line, |e| {
                    wrong.insert(e);
                });
                if broken || at(c).len() > 2 {
                    circles.push(c);
                }
            }
        }
        // The pieces of line, and those of them that are loops.
        let mut seen = vec![false; n];
        let mut loops = Vec::new();
        for start in 0..n {
            if seen[start] || at(start).is_empty() {
                continue;
            }
            let (mut cells, mut todo) = (Vec::new(), vec![start]);
            seen[start] = true;
            while let Some(i) = todo.pop() {
                cells.push(i);
                for e in at(i) {
                    let (a, b) = g.ends(e);
                    let j = a + b - i;
                    if !std::mem::replace(&mut seen[j], true) {
                        todo.push(j);
                    }
                }
            }
            if cells.iter().all(|&i| at(i).len() == 2) {
                loops.push(cells);
            }
        }
        let lines = (0..2 * n).filter(|&e| line(e)).count();
        let ncirc = game.circ.iter().filter(|&&k| k != 0).count();
        let right = loops.len() == 1
            && loops[0].len() == lines
            && loops[0].iter().filter(|&&i| game.circ[i] != 0).count() == ncirc;
        if !right {
            wrong.extend(loops.iter().flatten().flat_map(|&i| at(i)));
        }
        assert_eq!(game.loops.len(), loops.len(), "closed loops");
        (wrong.into_iter().collect(), circles)
    }

    /// Lines between these cells, given as (column, row), on a board with these circles.
    fn marked(circles: &[(usize, usize, u8)], paths: &[&[(usize, usize)]]) -> (usize, Vec<usize>) {
        let mut game = parse(&blank_desc(6, 6)).unwrap();
        for &(x, y, kind) in circles {
            game.circ[y * 6 + x] = kind;
            game.ncirc += 1;
            game.bad_circ += 1;
        }
        let mut mv = Vec::new();
        for path in paths {
            for p in path.windows(2) {
                let e = game.g.between(p[0].1 * 6 + p[0].0, p[1].1 * 6 + p[1].0).unwrap();
                mv.push((e as u32, LINE));
            }
        }
        let inverse = game.apply(mv);
        let found = marks(&game);
        assert_eq!(found, recount(&game));
        game.apply(inverse);
        assert_eq!(marks(&game), (vec![], vec![]), "undone");
        assert!(game.loops.is_empty() && game.faults.is_empty());
        (found.0.len(), found.1)
    }

    #[test]
    fn a_wrong_loop_is_marked() {
        let square: &[_] = &[(1, 1), (2, 1), (2, 2), (1, 2), (1, 1)];
        // Alone on a board without circles it is as good as any.
        assert_eq!(marked(&[], &[square]), (0, vec![]));
        assert_eq!(marked(&[], &[square, &[(4, 4), (5, 4)]]), (4, vec![]));
        assert_eq!(marked(&[(4, 4, WHITE)], &[square]), (4, vec![]));
        assert_eq!(marked(&[], &[square, &[(3, 3), (4, 3), (4, 4), (3, 4), (3, 3)]]), (8, vec![]));
        assert_eq!(marked(&[], &[&square[..4]]), (0, vec![]));
    }

    #[test]
    fn a_branch_is_marked() {
        assert_eq!(marked(&[], &[&[(1, 1), (2, 1), (3, 1)], &[(2, 1), (2, 2)]]), (3, vec![]));
        let cross: &[&[(usize, usize)]] = &[&[(1, 2), (2, 2), (3, 2)], &[(2, 1), (2, 2), (2, 3)]];
        assert_eq!(marked(&[], cross), (4, vec![]));
    }

    #[test]
    fn a_broken_circle_is_marked() {
        let black = [(2, 2, BLACK)];
        let c = 14;
        // Straight through.
        assert_eq!(marked(&black, &[&[(1, 2), (2, 2), (3, 2)]]), (2, vec![c]));
        // The next cell turns, or has no next cell.
        assert_eq!(marked(&black, &[&[(2, 2), (3, 2), (3, 3)]]), (2, vec![c]));
        assert_eq!(marked(&[(4, 2, BLACK)], &[&[(4, 2), (5, 2)]]), (1, vec![16]));
        // A turn with room to go on, and a line beside it that touches no leg.
        assert_eq!(marked(&black, &[&[(3, 2), (2, 2), (2, 3)], &[(1, 1), (1, 2)]]), (0, vec![]));
        let white = [(2, 2, WHITE)];
        assert_eq!(marked(&white, &[&[(1, 2), (2, 2), (2, 3)]]), (2, vec![c]));
        assert_eq!(marked(&white, &[&[(0, 2), (1, 2), (2, 2), (3, 2), (4, 2)]]), (4, vec![c]));
        // One side may still turn.
        assert_eq!(marked(&white, &[&[(0, 2), (1, 2), (2, 2), (3, 2)]]), (0, vec![]));
        // At the side of the board a line into it cannot go on.
        assert_eq!(marked(&[(2, 0, WHITE)], &[&[(2, 0), (2, 1)]]), (1, vec![2]));
    }

    #[test]
    fn the_solution_in_any_order_is_never_marked() {
        let mut rng = Rng::new(1);
        for seed in 0..40 {
            let mut game = parsed(8, 7, &format!("o{seed}"));
            let mut mv = game.solve_move();
            rng.shuffle(&mut mv);
            for m in mv {
                game.apply(vec![m]);
                assert_eq!(marks(&game), (vec![], vec![]), "seed {seed}");
            }
            assert!(game.solved());
        }
    }

    #[test]
    fn marks_after_random_drags_are_those_of_a_recount() {
        let mut rng = Rng::new(2);
        let (mut game, mut undo) = (parsed(5, 5, "m0"), Vec::new());
        let (mut loops, mut faults) = (0, 0);
        for k in 0..2000 {
            if k % 100 == 0 {
                (game, undo) = (parsed(4 + k / 100 % 3, 4 + k / 100 % 2, &format!("m{k}")), Vec::new());
            }
            let (w, h) = (game.g.w, game.g.h);
            if !undo.is_empty() && rng.below(6) == 0 {
                game.apply(undo.pop().unwrap());
            } else {
                let (mut x, mut y) = (rng.below(w) as f32 + 0.5, rng.below(h) as f32 + 0.5);
                game.input(&Input::Down { x, y, button: Button::Left });
                for _ in 0..1 + rng.below(6) {
                    let by = if rng.below(2) == 0 { 1.0 } else { -1.0 };
                    if rng.below(2) == 0 {
                        x = (x + by).clamp(0.5, w as f32 - 0.5);
                    } else {
                        y = (y + by).clamp(0.5, h as f32 - 0.5);
                    }
                    game.input(&Input::Drag { x, y, button: Button::Left });
                    assert_eq!(marks(&game), recount(&game), "drag {k}, held");
                }
                if let Act::Move(mv) = game.input(&Input::Up { x, y, button: Button::Left }) {
                    undo.push(game.apply(mv));
                }
            }
            assert_eq!(marks(&game), recount(&game), "drag {k}");
            loops += game.loops.len();
            faults += game.faults.len();
        }
        assert!(loops > 20 && faults > 100, "{loops} {faults}");
    }

    #[test]
    fn a_small_wrong_loop_is_seen_from_far_out() {
        let mut game = parse(&blank_desc(600, 600)).unwrap();
        let view = View { x0: 0.0, y0: 0.0, x1: 600.0, y1: 600.0, scale: 0.5 };
        let red = |game: &MasyuGame| {
            let mut c = Canvas::default();
            game.draw(&view, &Theme::LIGHT, &mut c);
            c.cmds.chunks(6).filter(|r| r[0] == 1.0 && r[5] == Theme::LIGHT.err as f32).count()
        };
        // A loop between the samples, and a line elsewhere.
        let g = game.g;
        let cell = |x: usize, y: usize| y * 600 + x;
        let ring = [cell(301, 301), cell(302, 301), cell(302, 302), cell(301, 302), cell(301, 301)];
        let mut mv: MasyuMove = ring.windows(2).map(|p| (g.between(p[0], p[1]).unwrap() as u32, LINE)).collect();
        game.apply(mv.clone());
        assert_eq!(red(&game), 0);
        mv = vec![(0, LINE)];
        game.apply(mv);
        assert_eq!(red(&game), 1);
    }

    #[test]
    fn a_second_stroke_closes_the_loop_and_wins() {
        let mut game = parsed(7, 7, "close");
        let (g, sol) = (game.g, game.sol.clone());
        let line = |i: usize, d: usize| g.edge(i, d).is_some_and(|e| sol[e / 2] >> (e % 2) & 1 == 1);
        let start = (0..49).find(|&i| sol[i] != 0).unwrap();
        let (mut cells, mut from) = (vec![start], usize::MAX);
        loop {
            let cur = *cells.last().unwrap();
            let d = (0..4).find(|&d| line(cur, d) && g.step(cur, d) != Some(from)).unwrap();
            from = cur;
            cells.push(g.step(cur, d).unwrap());
            if cells.last() == Some(&start) {
                break;
            }
        }
        let centre = |i: usize| ((i % 7) as f32 + 0.5, (i / 7) as f32 + 0.5);
        let half = cells.len() / 2;
        for part in [&cells[..=half], &cells[half..]] {
            assert!(!game.solved());
            let (x, y) = centre(part[0]);
            game.input(&Input::Down { x, y, button: Button::Left });
            for &c in &part[1..] {
                let (x, y) = centre(c);
                game.input(&Input::Drag { x, y, button: Button::Left });
            }
            let Act::Move(mv) = game.input(&Input::Up { x, y, button: Button::Left }) else { panic!("no move") };
            game.apply(mv);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn going_back_fast_cuts_the_corners_of_the_path() {
        let mut game = blank(6, 6);
        let start = drawn(&*game);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(1.5, 0.5), (2.5, 0.5), (2.5, 1.5), (2.5, 2.5), (0.5, 0.5)]);
        up(&mut game);
        assert_eq!(drawn(&*game), start);
    }

    #[test]
    fn taking_back_keeps_what_was_there_before() {
        let mut game = blank(6, 6);
        cross(&mut game, 1.95, 0.5);
        click(&mut game, 2.95, 0.5, Button::Right);
        let before = drawn(&*game);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(1.5, 0.5), (2.5, 0.5), (3.5, 0.5), (2.5, 0.5), (1.5, 0.5), (0.5, 0.5)]);
        up(&mut game);
        assert_eq!(drawn(&*game), before);
    }

    #[test]
    fn a_jump_draws_every_segment_and_a_wobble_none() {
        let mut game = blank(6, 6);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(3.5, 0.5)]);
        up(&mut game);
        let three = with_lines(6, 6, &[(0.95, 0.5), (1.95, 0.5), (2.95, 0.5)]);
        assert_eq!(drawn(&*game), three);
        game.undo();
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(3.5, 0.5)]);
        let held = drawn(&*game);
        for k in 0..10 {
            // Across the border ahead, then along the border below.
            drag(&mut game, &[(3.9, 0.5), (4.1, 0.5), (3.5 + k as f32 * 0.04, 0.9), (3.5 + k as f32 * 0.04, 1.1)]);
            assert_eq!(drawn(&*game), held);
        }
        up(&mut game);
        assert_eq!(drawn(&*game), three);
    }

    #[test]
    fn cutting_a_corner_goes_through_the_cell_the_pointer_touched() {
        let mut game = blank(6, 6);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(0.9, 0.6), (1.2, 0.95), (1.4, 1.4)]);
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &[(0.95, 0.5), (1.5, 0.95)]));
        game.undo();
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(0.6, 0.9), (0.95, 1.2), (1.4, 1.4)]);
        up(&mut game);
        assert_eq!(drawn(&*game), with_lines(6, 6, &[(0.5, 0.95), (0.95, 1.5)]));
    }

    #[test]
    fn undo_and_solve_in_the_middle_of_a_stroke_drop_it() {
        let mut game = load("masyu", &generate("masyu", "w=7,h=7", "mid").unwrap()).unwrap();
        let start = drawn(&*game);
        cross(&mut game, 0.95, 6.5);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(6.5, 0.5), (6.5, 6.5), (0.5, 6.5), (0.5, 1.5)]);
        assert!(game.undo());
        assert_eq!(drawn(&*game), start);
        up(&mut game);
        down(&mut game, 0.5, 0.5);
        drag(&mut game, &[(6.5, 0.5), (6.5, 6.5), (0.5, 6.5), (0.5, 1.5)]);
        assert!(game.solve());
        assert!(game.solved());
        up(&mut game);
        game.restart();
        assert_eq!(drawn(&*game), start);
    }

    /// Circle counts and times: `cargo test --release ... difficulty_report -- --ignored --nocapture`.
    #[test]
    #[ignore = "a report, not a check"]
    fn difficulty_report() {
        for (w, h) in [(7, 7), (8, 8), (10, 10), (15, 12), (25, 20), (40, 40)] {
            for d in ["easy", "normal", "hard"] {
                let (mut circles, mut beyond) = (0, 0);
                let (mut total, mut worst) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
                for seed in 0..20 {
                    let start = std::time::Instant::now();
                    let game = parsed_at(w, h, d, &format!("r{seed}"));
                    let took = start.elapsed();
                    (total, worst) = (total + took, worst.max(took));
                    circles += game.ncirc;
                    beyond += !solve(game.g, &game.circ, d != "easy") as usize;
                }
                let mean = circles as f32 / 20.0;
                println!("{w}x{h} {d}: {mean:.1} circles, {:.1?} mean, {worst:.1?} worst, {beyond} beyond", total / 20);
            }
        }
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
