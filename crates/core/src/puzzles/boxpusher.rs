//! Box Pusher: a keeper walks a warehouse and pushes boxes, one at a time
//! and never pulling, until every box stands on a target square.
//!
//! Generation, so that every level can be solved by construction:
//! 1. Carve a connected floor: one spot per block of the board joined to its
//!    neighbours by corridors, then small rooms and passages grown from
//!    random floor squares until about half the inside is floor.
//! 2. Put the boxes on random floor squares: those are the targets.
//! 3. Play backwards. The keeper walks to a box, pulls it some squares in a
//!    line, and so on, always taking the least pulled of the boxes nearby.
//!    Read in reverse, that is a solution, and it is stored as moves.
//!
//! In a "strict" play no pull leaves a box where it could cut the floor in
//! two, so the keeper reaches every box, however many there are. A "loose"
//! play allows it, which makes better small levels but can lock the keeper
//! in. Several plays are made while a work budget lasts, and the one whose
//! boxes end farthest from any target is kept.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::rc::Rc;

use crate::game::{cell_at, key};
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct BoxPusher;

const MIN_SIDE: usize = 5;
const MAX_SIDE: usize = 1000;
const MAX_BOXES: usize = 2000;
/// Longest stored solution `load` accepts.
const MAX_MOVES: usize = 1 << 24;
/// At least this many squares inside the border for each box.
const ROOM_PER_BOX: usize = 8;
/// Squares the keeper's searches may visit while looking for a better level.
const WORK: usize = 4_000_000;
const TRIES: usize = 300;
/// Pulls within reach to collect before choosing one.
const CHOICES: usize = 12;
/// How long a step, a push or a walk is shown.
const SLIDE_MS: u32 = 110;

const WALL: u8 = 1;
const TARGET: u8 = 2;
const BOX: u8 = 4;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("boxes", "Boxes", 1, MAX_BOXES as i64, 3),
    ParamSpec::int("depth", "Pushes per box", 4, 1000, 20),
];

/// The most boxes a board of this size is given.
fn most_boxes(w: usize, h: usize) -> usize {
    ((w - 2) * (h - 2) / ROOM_PER_BOX).max(1)
}

impl Puzzle for BoxPusher {
    fn id(&self) -> &'static str {
        "boxpusher"
    }
    fn name(&self) -> &'static str {
        "Box Pusher"
    }
    fn blurb(&self) -> &'static str {
        "Push every box onto a target square; boxes cannot be pulled."
    }
    fn help(&self) -> &'static str {
        "Use the arrow keys to walk and to push the box in front of you, or click a square beside the keeper. \
         Click any floor square the keeper can reach to walk there, and drag to lead the keeper along. \
         Only one box moves at a time, and a box in a corner is stuck: undo when that happens. \
         Any box may go on any target. Every level can be solved; small boards hold fewer boxes than you may ask for. \
         Solve goes on from where you are, a walk or a push to an undo step (or several with many boxes), if it \
         finds a way from there (not proven shortest), and else goes back to the start first."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn animated(&self) -> bool {
        true
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("7×7, 2 boxes", "w=7,h=7,boxes=2,depth=20"),
            ("8×8, 3 boxes", "w=8,h=8,boxes=3,depth=20"),
            ("10×10, 4 boxes", "w=10,h=10,boxes=4,depth=20"),
            ("12×10, 5 boxes", "w=12,h=10,boxes=5,depth=20"),
            ("20×15, 8 boxes", "w=20,h=15,boxes=8,depth=20"),
            ("60×40, 30 boxes", "w=60,h=40,boxes=30,depth=20"),
            ("200×150, 200 boxes", "w=200,h=150,boxes=200,depth=20"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("boxes", p.get("boxes").min(most_boxes(p.usize("w"), p.usize("h")) as i64));
    }

    fn actual(&self, desc: &[u8], p: &Params) -> Params {
        let mut p = p.clone();
        if let Ok(level) = Level::decode(desc) {
            p.set("boxes", level.boxes.len() as i64);
        }
        p
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let level = make(p.usize("w"), p.usize("h"), p.usize("boxes"), p.usize("depth"), rng)
            .ok_or("no level found; try another seed")?;
        Ok(level.encode())
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let level = Level::decode(desc)?;
        let mut game = BoxGame::new(&level);
        let start = game.state();
        if game.solved() || game.replay(&level.solution) != Some(level.solution.len()) {
            return Err("puzzle description is corrupt".into());
        }
        game.answer = game.state();
        game.set_state(&start);
        game.start = start;
        game.solution = level.solution.into();
        Ok(Session::boxed(game))
    }
}

/// Index offsets for left, up, right, down; `(d + 2) & 3` is the opposite.
fn deltas(w: usize) -> [isize; 4] {
    [-1, -(w as isize), 1, w as isize]
}

fn at(i: usize, delta: isize) -> usize {
    i.wrapping_add_signed(delta)
}

/// Everything a description holds.
struct Level {
    w: usize,
    h: usize,
    /// `WALL` or 0 for each cell. The border is always wall, so a step from
    /// a floor cell stays on the board.
    walls: Vec<u8>,
    targets: Vec<u32>,
    boxes: Vec<u32>,
    keeper: u32,
    /// The keeper's steps, as directions.
    solution: Vec<u8>,
}

impl Level {
    fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.var(self.w as u64);
        out.var(self.h as u64);
        for bits in self.walls.chunks(8) {
            out.u8(bits.iter().enumerate().fold(0, |b, (k, &c)| b | (c & WALL) << k));
        }
        out.var(self.boxes.len() as u64);
        for &i in self.targets.iter().chain(&self.boxes) {
            out.var(i as u64);
        }
        out.var(self.keeper as u64);
        out.var(self.solution.len() as u64);
        for four in self.solution.chunks(4) {
            out.u8(four.iter().enumerate().fold(0, |b, (k, &d)| b | d << (2 * k)));
        }
        out.0
    }

    fn decode(desc: &[u8]) -> Result<Level, String> {
        let corrupt = || "puzzle description is corrupt".to_string();
        let mut r = Reader::new(desc);
        let w = r.range(MIN_SIDE, MAX_SIDE)?;
        let h = r.range(MIN_SIDE, MAX_SIDE)?;
        let bits = r.take((w * h).div_ceil(8))?;
        let walls: Vec<u8> = (0..w * h).map(|i| bits[i / 8] >> (i % 8) & 1).collect();
        let border = |i: usize| i < w || i >= w * (h - 1) || i.is_multiple_of(w) || i % w == w - 1;
        if (0..w * h).any(|i| border(i) && walls[i] != WALL) {
            return Err(corrupt());
        }
        let n = r.range(1, MAX_BOXES)?;
        let mut spots = |n: usize| -> Result<Vec<u32>, String> {
            let mut used = walls.clone();
            let mut list = Vec::with_capacity(n);
            for _ in 0..n {
                let i = r.range(0, w * h - 1)?;
                if std::mem::replace(&mut used[i], 1) != 0 {
                    return Err(corrupt());
                }
                list.push(i as u32);
            }
            Ok(list)
        };
        let targets = spots(n)?;
        let boxes = spots(n)?;
        let keeper = spots(1)?[0];
        if boxes.contains(&keeper) {
            return Err(corrupt());
        }
        let len = r.range(1, MAX_MOVES)?;
        let packed = r.take(len.div_ceil(4))?;
        let solution = (0..len).map(|i| packed[i / 4] >> (2 * (i % 4)) & 3).collect();
        Ok(Level { w, h, walls, targets, boxes, keeper, solution })
    }
}

// ---------------------------------------------------------------- generator

fn make(w: usize, h: usize, boxes: usize, depth: usize, rng: &mut Rng) -> Option<Level> {
    let boxes = boxes.min(most_boxes(w, h)).max(1);
    let mut best: Option<((usize, usize), Level)> = None;
    let mut work = 0;
    for attempt in 0..TRIES * 25 {
        // Once the budget is spent, go on only for what is still missing.
        let full = best.as_ref().is_some_and(|((away, _), _)| *away == boxes);
        let spent = attempt >= TRIES || work >= WORK;
        if spent && (full || (best.is_some() && (attempt >= TRIES * 4 || work >= WORK * 4))) {
            break;
        }
        let mut play = Play::new(w, h, carve(w, h, rng));
        play.place(boxes, rng);
        play.run(depth, attempt % 2 == 1, rng);
        work += play.work + w * h;
        if let Some((score, level)) = play.finish(rng)
            && best.as_ref().is_none_or(|(b, _)| score > *b)
        {
            best = Some((score, level));
        }
    }
    best.map(|(_, level)| level)
}

/// A connected floor inside a border of walls.
fn carve(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let mut cells = vec![WALL; w * h];
    let mut floor: Vec<u32> = Vec::new();
    // Open the part of a rectangle that lies inside the border.
    let mut open = |x0: isize, y0: isize, x1: isize, y1: isize, floor: &mut Vec<u32>| {
        for y in y0.max(1)..=y1.min(h as isize - 2) {
            for x in x0.max(1)..=x1.min(w as isize - 2) {
                let i = y as usize * w + x as usize;
                if cells[i] == WALL {
                    cells[i] = 0;
                    floor.push(i as u32);
                }
            }
        }
    };
    // One spot in each block, joined to the one on its left or above it.
    const BLOCK: usize = 8;
    let (iw, ih) = (w - 2, h - 2);
    let (bw, bh) = ((iw / BLOCK).max(1), (ih / BLOCK).max(1));
    let mut spots: Vec<(isize, isize)> = Vec::with_capacity(bw * bh);
    for by in 0..bh {
        for bx in 0..bw {
            let (x0, x1) = (bx * iw / bw, (bx + 1) * iw / bw);
            let (y0, y1) = (by * ih / bh, (by + 1) * ih / bh);
            let (x, y) = ((1 + x0 + rng.below(x1 - x0)) as isize, (1 + y0 + rng.below(y1 - y0)) as isize);
            open(x, y, x, y, &mut floor);
            let way = rng.below(5);
            for (there, wanted, back) in [(bx > 0, way != 0, 1), (by > 0, way != 1 && way != 2, bw)] {
                let only = bx == 0 || by == 0;
                if there && (wanted || only) {
                    let (px, py) = spots[spots.len() - back];
                    let (cx, cy) = if rng.below(2) == 0 { (px, y) } else { (x, py) };
                    open(px.min(cx), py.min(cy), px.max(cx), py.max(cy), &mut floor);
                    open(x.min(cx), y.min(cy), x.max(cx), y.max(cy), &mut floor);
                }
            }
            spots.push((x, y));
        }
    }
    // Small boards need a little more room to move at all.
    let inside = iw * ih;
    let percent = if inside <= 40 { 60 + rng.below(16) } else { 46 + rng.below(12) };
    while floor.len() * 100 < inside * percent {
        let i = floor[rng.below(floor.len())] as usize;
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        if rng.below(3) == 0 {
            let (rw, rh) = (1 + rng.below(3) as isize, 1 + rng.below(3) as isize);
            let (x, y) = (x - rng.below(rw as usize + 1) as isize, y - rng.below(rh as usize + 1) as isize);
            open(x, y, x + rw, y + rh, &mut floor);
        } else {
            let len = 2 + rng.below(4) as isize;
            match rng.below(4) {
                0 => open(x - len, y, x, y, &mut floor),
                1 => open(x, y - len, x, y, &mut floor),
                2 => open(x, y, x + len, y, &mut floor),
                _ => open(x, y, x, y + len, &mut floor),
            }
        }
    }
    cells
}

/// A pull the keeper could make: which box, which way, how far.
struct Pull {
    b: usize,
    dir: usize,
    len: usize,
    /// Distance from the box's own target afterwards.
    away: usize,
}

/// The game played backwards from the solved position.
struct Play {
    w: usize,
    h: usize,
    delta: [isize; 4],
    /// `WALL`, `TARGET` and `BOX` flags.
    cells: Vec<u8>,
    /// The box standing on a cell, where `BOX` is set.
    who: Vec<u32>,
    targets: Vec<u32>,
    boxes: Vec<u32>,
    pulled: Vec<usize>,
    last: Vec<usize>,
    keeper: usize,
    /// The keeper's steps so far, backwards in time.
    trail: Vec<u8>,
    // Breadth-first search: `seen[i] == stamp` marks cells of the latest one.
    seen: Vec<u32>,
    from: Vec<u8>,
    stamp: u32,
    queue: Vec<u32>,
    work: usize,
}

impl Play {
    fn new(w: usize, h: usize, cells: Vec<u8>) -> Play {
        let n = w * h;
        Play {
            w,
            h,
            delta: deltas(w),
            cells,
            who: vec![0; n],
            targets: Vec::new(),
            boxes: Vec::new(),
            pulled: Vec::new(),
            last: Vec::new(),
            keeper: 0,
            trail: Vec::new(),
            seen: vec![0; n],
            from: vec![0; n],
            stamp: 0,
            queue: Vec::new(),
            work: 0,
        }
    }

    fn free(&self, i: usize) -> bool {
        self.cells[i] & (WALL | BOX) == 0
    }

    /// Whether a box on floor cell `i` might cut the free floor in two,
    /// judged by the eight cells around it.
    fn cuts(&self, i: usize) -> bool {
        let mut groups = 0;
        for d in 0..4 {
            let side = at(i, self.delta[d]);
            let next = self.delta[(d + 1) & 3];
            if self.free(side) && !(self.free(at(side, next)) && self.free(at(i, next))) {
                groups += 1;
            }
        }
        groups > 1
    }

    /// Put up to `n` boxes on floor squares they can be pulled from, and the
    /// keeper on another.
    fn place(&mut self, n: usize, rng: &mut Rng) {
        let mut floor: Vec<u32> = (0..self.cells.len() as u32).filter(|&i| self.cells[i as usize] == 0).collect();
        rng.shuffle(&mut floor);
        for &i in &floor {
            let i = i as usize;
            let movable = (0..4).any(|d| {
                let side = at(i, self.delta[d]);
                self.free(side) && self.free(at(side, self.delta[d]))
            });
            if self.boxes.len() < n && movable && !self.cuts(i) {
                self.cells[i] = TARGET | BOX;
                self.who[i] = self.boxes.len() as u32;
                self.boxes.push(i as u32);
            } else {
                self.keeper = i;
            }
        }
        self.targets = self.boxes.clone();
        self.pulled = vec![0; self.boxes.len()];
        self.last = vec![4; self.boxes.len()];
    }

    fn distance(&self, a: usize, b: usize) -> usize {
        (a % self.w).abs_diff(b % self.w) + (a / self.w).abs_diff(b / self.w)
    }

    /// How far box `b` can sensibly be pulled in direction `dir`: up to about
    /// `wish` squares, ending where it does not cut the floor unless `loose`.
    fn reach(&mut self, b: usize, dir: usize, wish: usize, loose: bool) -> Option<Pull> {
        let start = self.boxes[b] as usize;
        let step = self.delta[dir];
        self.cells[start] &= !BOX;
        let (mut len, mut here, mut good) = (0, start, 0);
        while good < wish && self.free(at(here, step)) && self.free(at(at(here, step), step)) {
            here = at(here, step);
            crate::work::tick(1);
            len += 1;
            if loose || !self.cuts(here) {
                good = len;
            }
        }
        self.cells[start] |= BOX;
        let end = at(start, step * good as isize);
        (good > 0).then(|| Pull { b, dir, len: good, away: self.distance(end, self.targets[b] as usize) })
    }

    /// Search outwards from the keeper. With `pulls`, stop once enough of
    /// them are found; without, visit everything in reach.
    fn search(&mut self, mut pulls: Option<(&mut Vec<Pull>, usize, bool)>, rng: &mut Rng) {
        self.stamp += 1;
        self.queue.clear();
        self.queue.push(self.keeper as u32);
        self.seen[self.keeper] = self.stamp;
        let mut head = 0;
        while head < self.queue.len() {
            let i = self.queue[head] as usize;
            head += 1;
            crate::work::tick(1);
            for d in 0..4 {
                let j = at(i, self.delta[d]);
                if self.free(j) {
                    if self.seen[j] != self.stamp {
                        self.seen[j] = self.stamp;
                        self.from[j] = d as u8;
                        self.queue.push(j as u32);
                    }
                } else if self.cells[j] & BOX != 0
                    && let Some((found, depth, loose)) = &mut pulls
                {
                    let b = self.who[j] as usize;
                    // A box left on a target gets some more pulls.
                    let quota = if self.cells[j] & TARGET != 0 { *depth + 30 } else { *depth };
                    if self.pulled[b] < quota {
                        let allow = *loose && rng.below(2) == 0;
                        let wish = 1 + rng.below(4);
                        found.extend(self.reach(b, (d + 2) & 3, wish, allow));
                    }
                }
            }
            if pulls.as_ref().is_some_and(|(found, ..)| found.len() >= CHOICES) {
                break;
            }
        }
        self.work += head;
    }

    /// Walk to a cell the latest search has seen.
    fn walk(&mut self, to: usize) {
        let first = self.trail.len();
        let mut i = to;
        while i != self.keeper {
            crate::work::tick(1);
            let d = self.from[i];
            self.trail.push(d);
            i = at(i, -self.delta[d as usize]);
        }
        self.trail[first..].reverse();
        self.keeper = to;
    }

    fn run(&mut self, depth: usize, loose: bool, rng: &mut Rng) {
        let mut found = Vec::with_capacity(CHOICES + 4);
        while self.work < WORK * 20 {
            found.clear();
            self.search(Some((&mut found, depth, loose)), rng);
            // The least pulled box; for it, not straight back if there is a
            // choice, and mostly away from its target.
            rng.shuffle(&mut found);
            let greedy = rng.below(10) < 7;
            let pick = found.iter().min_by_key(|p| {
                let back = self.last[p.b] == (p.dir + 2) & 3;
                (self.pulled[p.b], p.b, back, if greedy { usize::MAX - p.away } else { 0 })
            });
            let Some(&Pull { b, dir, len, .. }) = pick else { break };
            let step = self.delta[dir];
            let start = self.boxes[b] as usize;
            self.walk(at(start, step));
            let end = at(start, step * len as isize);
            self.cells[start] &= !BOX;
            self.cells[end] |= BOX;
            self.who[end] = b as u32;
            self.boxes[b] = end as u32;
            self.keeper = at(end, step);
            self.trail.resize(self.trail.len() + len, dir as u8);
            self.pulled[b] += len;
            self.last[b] = dir;
        }
    }

    /// Turn the position reached into a level and a score: how many boxes
    /// stand off the targets, and how many pushes they need at least.
    fn finish(mut self, rng: &mut Rng) -> Option<((usize, usize), Level)> {
        // Start the keeper anywhere, not right beside the first box.
        self.search(None, rng);
        let start = self.queue[rng.below(self.queue.len())] as usize;
        self.walk(start);

        // Leave out boxes that never got away from their own target. The
        // solution holds without them: a push of one becomes a plain step.
        let keep: Vec<usize> = (0..self.boxes.len()).filter(|&b| self.boxes[b] != self.targets[b]).collect();
        if keep.is_empty() {
            return None;
        }
        let mut level = Level {
            w: self.w,
            h: self.h,
            walls: self.cells.iter().map(|c| c & WALL).collect(),
            targets: keep.iter().map(|&b| self.targets[b]).collect(),
            boxes: keep.iter().map(|&b| self.boxes[b]).collect(),
            keeper: self.keeper as u32,
            solution: self.trail.iter().rev().map(|d| (d + 2) & 3).collect(),
        };
        // The order of the lists would tell which box came from where.
        level.targets.sort_unstable();
        level.boxes.sort_unstable();
        let mut game = BoxGame::new(&level);
        if game.solved() {
            return None;
        }
        let len = game.replay(&level.solution)?;
        level.solution.truncate(len);
        let pushes = push_distances(level.w, &level.walls, &level.targets);
        let away = level.boxes.iter().filter(|&&b| pushes[b as usize] > 0).count();
        let total = level.boxes.iter().map(|&b| pushes[b as usize] as usize).sum();
        Some(((away, total), level))
    }
}

/// For each cell, the fewest pushes that bring a box from there to a target
/// when nothing else is in the way (`u32::MAX` if none do).
fn push_distances(w: usize, cells: &[u8], targets: &[u32]) -> Vec<u32> {
    let mut dist = vec![u32::MAX; cells.len()];
    let mut queue = targets.to_vec();
    for &t in &queue {
        dist[t as usize] = 0;
    }
    let mut head = 0;
    while head < queue.len() {
        let i = queue[head] as usize;
        head += 1;
        crate::work::tick(1);
        for d in deltas(w) {
            let j = at(i, d);
            if cells[j] & WALL == 0 && dist[j] == u32::MAX && cells[at(j, d)] & WALL == 0 {
                dist[j] = dist[i] + 1;
                queue.push(j as u32);
            }
        }
    }
    dist
}

// --------------------------------------------------------------------- game

#[derive(Clone, Default)]
struct State {
    boxes: Vec<u32>,
    keeper: usize,
    moves: usize,
}

/// What solving from where the player is may cost, in cells looked at.
const PLAY_WORK: usize = 8_000_000;
const PLAY_CAP: usize = 40_000;

#[derive(Clone)]
struct BoxGame {
    w: usize,
    h: usize,
    delta: [isize; 4],
    /// `WALL`, `TARGET` and `BOX` flags.
    cells: Vec<u8>,
    total: usize,
    /// Boxes on targets.
    home: usize,
    keeper: usize,
    /// Steps taken so far.
    moves: usize,
    /// Where the stored solution ends.
    answer: State,
    /// Where it begins, and its steps.
    start: State,
    solution: Rc<[u8]>,
    /// What the last move moved, for its animation.
    slid: Option<Slid>,
}

/// Where the last move came from. The keeper is now at `BoxGame::keeper`.
#[derive(Clone, Copy)]
struct Slid {
    keeper: usize,
    /// The cells a box left and entered.
    boxed: Option<(usize, usize)>,
}

enum Move {
    /// One step, pushing the box ahead if there is one.
    Step(u8),
    /// Undo a step in this direction, with the box it pushed.
    Back(u8, bool),
    /// Walk over free floor to a cell, leaving the step counter at a value.
    Walk(u32, usize),
    All(Box<State>),
}

impl BoxGame {
    fn new(level: &Level) -> BoxGame {
        let mut cells = level.walls.clone();
        for &i in &level.targets {
            cells[i as usize] |= TARGET;
        }
        let mut game = BoxGame {
            w: level.w,
            h: level.h,
            delta: deltas(level.w),
            cells,
            total: level.boxes.len(),
            home: 0,
            keeper: 0,
            moves: 0,
            answer: State::default(),
            start: State::default(),
            solution: Rc::new([]),
            slid: None,
        };
        game.set_state(&State { boxes: level.boxes.clone(), keeper: level.keeper as usize, moves: 0 });
        game
    }

    fn state(&self) -> State {
        let boxes = (0..self.cells.len() as u32).filter(|&i| self.cells[i as usize] & BOX != 0).collect();
        State { boxes, keeper: self.keeper, moves: self.moves }
    }

    fn set_state(&mut self, s: &State) {
        self.cells.iter_mut().for_each(|c| *c &= !BOX);
        self.home = 0;
        for &i in &s.boxes {
            self.cells[i as usize] |= BOX;
            self.home += (self.cells[i as usize] & TARGET != 0) as usize;
        }
        self.keeper = s.keeper;
        self.moves = s.moves;
        self.slid = None;
    }

    /// Take the steps until the level is solved; how many that took, or
    /// `None` if one is not possible or they do not solve it.
    fn replay(&mut self, steps: &[u8]) -> Option<usize> {
        for (n, &d) in steps.iter().enumerate() {
            if !self.can_step(d as usize) {
                return None;
            }
            self.apply(Move::Step(d));
            if self.solved() {
                return Some(n + 1);
            }
        }
        None
    }

    fn free(&self, i: usize) -> bool {
        self.cells[i] & (WALL | BOX) == 0
    }

    fn can_step(&self, dir: usize) -> bool {
        let next = at(self.keeper, self.delta[dir]);
        self.free(next) || (self.cells[next] & BOX != 0 && self.free(at(next, self.delta[dir])))
    }

    fn step(&self, dir: usize) -> Act<Move> {
        if self.can_step(dir) { Act::Move(Move::Step(dir as u8)) } else { Act::None }
    }

    fn shift_box(&mut self, from: usize, to: usize) {
        self.home -= (self.cells[from] & TARGET != 0) as usize;
        self.home += (self.cells[to] & TARGET != 0) as usize;
        self.cells[from] &= !BOX;
        self.cells[to] |= BOX;
    }

    /// The moves that make the `steps` from here, each walk in one.
    fn tour(mut self, steps: &[u8]) -> Vec<Move> {
        let mut out = Vec::new();
        let mut walked = false;
        for &dir in steps {
            let push = self.cells[at(self.keeper, self.delta[dir as usize])] & BOX != 0;
            self.apply(Move::Step(dir));
            if push {
                out.push(Move::Step(dir));
            } else {
                if walked {
                    out.pop();
                }
                out.push(Move::Walk(self.keeper as u32, self.moves));
            }
            walked = !push;
            if self.solved() {
                break;
            }
        }
        out
    }

    /// What is left of the stored solution from the last push in it before
    /// which the boxes stand as they do now.
    fn rest(&self) -> Option<Vec<Move>> {
        let mut g = self.clone();
        g.set_state(&self.start);
        let mut off = (0..self.cells.len()).filter(|&i| (g.cells[i] ^ self.cells[i]) & BOX != 0).count();
        let mut found = None;
        for (k, &dir) in self.solution.iter().enumerate() {
            let d = self.delta[dir as usize];
            let from = at(g.keeper, d);
            if g.cells[from] & BOX != 0 {
                if off == 0 {
                    found = Some((k, g.keeper));
                }
                let differ = |g: &BoxGame| {
                    [from, at(from, d)].iter().filter(|&&i| (g.cells[i] ^ self.cells[i]) & BOX != 0).count()
                };
                off -= differ(&g);
                g.apply(Move::Step(dir));
                off += differ(&g);
            } else {
                g.apply(Move::Step(dir));
            }
        }
        let (k, keeper) = found?;
        let walk = self.walk_length(keeper)?;
        let mut here = self.clone();
        let first = (walk > 0).then(|| Move::Walk(keeper as u32, self.moves + walk));
        here.keeper = keeper;
        here.moves += walk;
        Some(first.into_iter().chain(here.tour(&self.solution[k..])).collect())
    }

    /// Search a way push by push, those first that leave the boxes the least
    /// far from the targets.
    fn search(&self) -> Option<Vec<Move>> {
        struct Node {
            from: u32,
            /// The box pushed, by where it was, and which way.
            push: (u32, u8),
            pushes: u32,
        }
        let n = self.cells.len();
        let cap = (PLAY_WORK / n).min(PLAY_CAP);
        let targets: Vec<u32> = (0..n as u32).filter(|&i| self.cells[i as usize] & TARGET != 0).collect();
        let far = push_distances(self.w, &self.cells, &targets);
        let boxes = self.state().boxes;
        let many = boxes.len();
        let sum = |boxes: &[u32]| boxes.iter().try_fold(0u32, |s, &b| s.checked_add(far[b as usize]));
        let mut heap = BinaryHeap::from([Reverse((sum(&boxes)?, 0u32, self.keeper as u32))]);
        let mut places = boxes;
        let mut nodes = vec![Node { from: 0, push: (0, 0), pushes: 0 }];
        let mut seen = HashSet::new();
        let mut g = self.clone();
        let mut reach = vec![0u32; n];
        let mut stamp = 0;
        while let Some(Reverse((_, k, keeper))) = heap.pop() {
            let here = places[k as usize * many..(k as usize + 1) * many].to_vec();
            g.set_state(&State { boxes: here.clone(), keeper: keeper as usize, moves: 0 });
            if g.solved() {
                let mut pushes = Vec::new();
                let mut k = k;
                while k != 0 {
                    pushes.push(nodes[k as usize].push);
                    k = nodes[k as usize].from;
                }
                return self.clone().push_all(pushes.into_iter().rev());
            }
            // Where the keeper can walk; the first of those cells names them all.
            stamp += 1;
            let mut stack = vec![keeper as usize];
            reach[keeper as usize] = stamp;
            let mut first = keeper;
            while let Some(i) = stack.pop() {
                first = first.min(i as u32);
                for d in g.delta {
                    let j = at(i, d);
                    if g.free(j) && reach[j] != stamp {
                        reach[j] = stamp;
                        stack.push(j);
                    }
                }
            }
            if !seen.insert((here.clone(), first)) {
                continue;
            }
            if seen.len() > cap {
                return None;
            }
            for (b, &i) in here.iter().enumerate() {
                for (dir, d) in g.delta.into_iter().enumerate() {
                    let to = at(i as usize, d);
                    if reach[at(i as usize, -d)] != stamp || !g.free(to) || far[to] == u32::MAX {
                        continue;
                    }
                    g.shift_box(i as usize, to);
                    let stuck = g.jammed(to);
                    g.shift_box(to, i as usize);
                    if stuck {
                        continue;
                    }
                    let start = places.len();
                    places.extend_from_slice(&here);
                    places[start + b] = to as u32;
                    places[start..].sort_unstable();
                    let pushes = nodes[k as usize].pushes + 1;
                    let cost = pushes + 3 * sum(&places[start..]).expect("no box is lost");
                    heap.push(Reverse((cost, nodes.len() as u32, i)));
                    nodes.push(Node { from: k, push: (i, dir as u8), pushes });
                }
            }
        }
        None
    }

    /// Whether the box at `i` is part of a square of walls and boxes that can
    /// never move, with a box of it off its target.
    fn jammed(&self, i: usize) -> bool {
        let w = self.w as isize;
        [(-1, -w), (1, -w), (-1, w), (1, w)].into_iter().any(|(a, b)| {
            let square = [i, at(i, a), at(i, b), at(i, a + b)];
            square.iter().all(|&c| !self.free(c)) && square.iter().any(|&c| self.cells[c] & (BOX | TARGET) == BOX)
        })
    }

    /// The moves that push boxes from these cells in these directions, with
    /// the walks between.
    fn push_all(mut self, pushes: impl Iterator<Item = (u32, u8)>) -> Option<Vec<Move>> {
        let mut out = Vec::new();
        for (i, dir) in pushes {
            let beside = at(i as usize, -self.delta[dir as usize]);
            let walk = self.walk_length(beside)?;
            if walk > 0 {
                out.push(Move::Walk(beside as u32, self.moves + walk));
                self.apply(Move::Walk(beside as u32, self.moves + walk));
            }
            out.push(Move::Step(dir));
            self.apply(Move::Step(dir));
        }
        Some(out)
    }

    /// The length of the shortest walk to `to`, if there is one.
    fn walk_length(&self, to: usize) -> Option<usize> {
        if !self.free(to) {
            return None;
        }
        let mut dist = vec![u32::MAX; self.cells.len()];
        let mut queue = vec![self.keeper];
        dist[self.keeper] = 0;
        let mut head = 0;
        while head < queue.len() {
            let i = queue[head];
            head += 1;
            if i == to {
                return Some(dist[i] as usize);
            }
            for d in self.delta {
                let j = at(i, d);
                if self.free(j) && dist[j] == u32::MAX {
                    dist[j] = dist[i] + 1;
                    queue.push(j);
                }
            }
        }
        None
    }
}

impl Rules for BoxGame {
    type Move = Move;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn label(&self, mv: &Move) -> Option<String> {
        match *mv {
            Move::Step(dir) => {
                let d = *self.delta.get(dir as usize)?;
                let way = ["left", "up", "right", "down"][dir as usize];
                let pushes = self.cells.get(at(self.keeper, d)).is_some_and(|&c| c & BOX != 0);
                Some(format!("{} {way}", if pushes { "push" } else { "step" }))
            }
            Move::Walk(to, _) => Some(format!("walk to r{}c{}", to as usize / self.w + 1, to as usize % self.w + 1)),
            Move::Back(..) | Move::All(_) => None,
        }
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        let (x, y, walks) = match *input {
            Input::Down { x, y, button: Button::Left } => (x, y, true),
            Input::Drag { x, y, button: Button::Left } => (x, y, false),
            Input::Key(k @ key::LEFT..=key::DOWN) => return self.step((k - key::LEFT) as usize),
            _ => return Act::None,
        };
        let Some(to) = cell_at(x, y, self.w, self.h) else { return Act::None };
        if let Some(dir) = (0..4).find(|&d| at(self.keeper, self.delta[d]) == to) {
            return self.step(dir);
        }
        if !walks || to == self.keeper {
            return Act::None;
        }
        match self.walk_length(to) {
            Some(n) => Act::Move(Move::Walk(to as u32, self.moves + n)),
            None => Act::None,
        }
    }

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Step(dir) => {
                let d = self.delta[dir as usize];
                let next = at(self.keeper, d);
                let pushed = self.cells[next] & BOX != 0;
                let boxed = pushed.then(|| (next, at(next, d)));
                if let Some((from, to)) = boxed {
                    self.shift_box(from, to);
                }
                self.slid = Some(Slid { keeper: self.keeper, boxed });
                self.keeper = next;
                self.moves += 1;
                Move::Back(dir, pushed)
            }
            Move::Back(dir, pushed) => {
                let d = self.delta[dir as usize];
                let boxed = pushed.then(|| (at(self.keeper, d), self.keeper));
                if let Some((from, to)) = boxed {
                    self.shift_box(from, to);
                }
                self.slid = Some(Slid { keeper: self.keeper, boxed });
                self.keeper = at(self.keeper, -d);
                self.moves -= 1;
                Move::Step(dir)
            }
            Move::Walk(to, moves) => {
                let old = std::mem::replace(&mut self.keeper, to as usize);
                self.slid = Some(Slid { keeper: old, boxed: None });
                Move::Walk(old as u32, std::mem::replace(&mut self.moves, moves))
            }
            Move::All(new) => {
                let old = self.state();
                self.set_state(&new);
                Move::All(Box::new(old))
            }
        }
    }

    fn solved(&self) -> bool {
        self.home == self.total
    }

    fn solve_move(&self) -> Move {
        Move::All(Box::new(self.answer.clone()))
    }

    /// What is left of the stored solution if the boxes stand as somewhere in
    /// it, else any way found from here, else back to the start.
    fn solve_steps(&self) -> Option<Vec<Move>> {
        if let Some(way) = self.rest().or_else(|| self.search()) {
            return Some(way);
        }
        let mut g = self.clone();
        g.set_state(&self.start);
        Some([Move::All(Box::new(self.start.clone()))].into_iter().chain(g.tour(&self.solution)).collect())
    }

    fn status(&self) -> String {
        let es = if self.total == 1 { "" } else { "es" };
        let s = if self.moves == 1 { "" } else { "s" };
        format!("{} of {} box{es} home, {} move{s}", self.home, self.total, self.moves)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 0.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.slid.is_some() { SLIDE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

/// A box filling the cell whose corner is `(x, y)`.
fn draw_box(c: &mut Canvas, t: &Theme, x: f32, y: f32, on_target: bool) {
    let (body, cross) = if on_target { (t.good, t.good_bg) } else { (t.accent, t.accent_bg) };
    let (a, b) = (0.12, 0.88);
    c.rect(x + a, y + a, b - a, b - a, body);
    let (a, b) = (0.24, 0.76);
    c.line(x + a, y + a, x + b, y + b, 0.06, cross);
    c.line(x + a, y + b, x + b, y + a, 0.06, cross);
}

impl BoxGame {
    /// The board with what the last move moved still `left` of its way short
    /// of where it now is (0: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let detail = s == 1 && v.scale >= 9.0;
        let slid = self.slid.filter(|_| left > 0.0 && s == 1);
        // The box on its way is drawn apart, not in the cell it is bound for.
        let flying = slid.and_then(|m| m.boxed);
        let bound_for = flying.map(|(_, to)| to);
        let flags_at = |i: usize| if bound_for == Some(i) { self.cells[i] & !BOX } else { self.cells[i] };
        // The corner of a thing on its way from cell `from` to cell `to`.
        let between = |from: usize, to: usize| {
            let mix = |a: usize, b: usize| b as f32 + (a as f32 - b as f32) * left;
            (mix(from % w, to % w), mix(from / w, to / w))
        };
        let fill = |flags: u8| {
            if flags & WALL != 0 {
                t.ink
            } else if detail || flags & (BOX | TARGET) == 0 {
                t.cell
            } else if flags & BOX == 0 {
                t.good_bg
            } else if flags & TARGET != 0 {
                t.good
            } else {
                t.accent
            }
        };
        // One rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let row = y * w;
            let mut x = x0;
            while x < x1 {
                let colour = fill(flags_at(row + x));
                let start = x;
                x += s;
                while x < x1 && fill(flags_at(row + x)) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if detail {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let flags = flags_at(i);
                    if flags & WALL != 0 {
                        continue;
                    }
                    let (fx, fy) = (x as f32, y as f32);
                    // Thin lines only between floor squares.
                    if self.cells[i + 1] & WALL == 0 {
                        c.line(fx + 1.0, fy, fx + 1.0, fy + 1.0, 0.0, t.grid);
                    }
                    if self.cells[i + w] & WALL == 0 {
                        c.line(fx, fy + 1.0, fx + 1.0, fy + 1.0, 0.0, t.grid);
                    }
                    if flags & BOX != 0 {
                        draw_box(c, t, fx, fy, flags & TARGET != 0);
                    } else if flags & TARGET != 0 {
                        c.ring(fx + 0.5, fy + 0.5, 0.2, 0.08, t.good);
                    }
                }
            }
        }
        if let Some((from, to)) = flying {
            let (x, y) = between(from, to);
            if x + 1.0 >= v.x0 && x <= v.x1 && y + 1.0 >= v.y0 && y <= v.y1 {
                let on_target = self.cells[to] & TARGET != 0;
                if detail {
                    draw_box(c, t, x, y, on_target);
                } else {
                    c.rect(x, y, 1.0, 1.0, fill(self.cells[to]));
                }
            }
        }
        // The keeper stays findable however far out the view is.
        let (kx, ky) = between(slid.map_or(self.keeper, |m| m.keeper), self.keeper);
        let (kx, ky) = (kx + 0.5, ky + 0.5);
        let r = (4.0 / v.scale).max(0.36);
        if kx + r >= v.x0 && kx - r <= v.x1 && ky + r >= v.y0 && ky - r <= v.y1 {
            c.disc(kx, ky, r, PALETTE[5]);
            if detail {
                let top = if self.cells[self.keeper] & TARGET != 0 { t.good } else { t.ink };
                c.disc(kx, ky, 0.18, top);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "boxpusher",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=8,h=8,boxes=4", 0x2994c3f25a1504db), ("w=9,h=9,boxes=2", 0x91d0f81ce5bf5dfe)],
            // A text over the cap and what is shown for it.
            &[("w=8,h=8,boxes=30", "w=8,h=8,boxes=4")],
        );
    }

    fn level(w: usize, h: usize, boxes: usize, depth: usize, seed: u64) -> Level {
        make(w, h, boxes, depth, &mut Rng::new(seed)).expect("a level")
    }

    /// A level from a picture: `#` wall, `.` target, `$` box, `*` box on a
    /// target, `@` keeper.
    fn drawn(rows: &[&str], solution: &[u8]) -> Level {
        let text: Vec<u8> = rows.concat().into_bytes();
        let find = |set: &[u8]| (0..text.len() as u32).filter(|&i| set.contains(&text[i as usize])).collect::<Vec<_>>();
        Level {
            w: rows[0].len(),
            h: rows.len(),
            walls: text.iter().map(|&c| (c == b'#') as u8).collect(),
            targets: find(b".*"),
            boxes: find(b"$*"),
            keeper: find(b"@")[0],
            solution: solution.to_vec(),
        }
    }

    fn press(game: &mut dyn Game, dir: u8) -> bool {
        game.input(&Input::Key(dir as u32 + key::LEFT))
    }

    fn click(game: &mut dyn Game, x: usize, y: usize) -> bool {
        let (x, y, button) = (x as f32 + 0.5, y as f32 + 0.5, Button::Left);
        let changed = game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
        changed
    }

    fn picture(game: &dyn Game) -> Vec<f32> {
        let (w, h) = game.size();
        let mut c = Canvas::default();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 30.0 }, &Theme::LIGHT, &mut c);
        c.cmds
    }

    /// Floor squares in reach of the keeper when there are no boxes.
    fn connected(l: &Level) -> bool {
        let mut seen = l.walls.clone();
        let mut stack = vec![l.keeper as usize];
        seen[l.keeper as usize] = 1;
        while let Some(i) = stack.pop() {
            for d in deltas(l.w) {
                if std::mem::replace(&mut seen[at(i, d)], 1) == 0 {
                    stack.push(at(i, d));
                }
            }
        }
        seen.iter().all(|&s| s == 1)
    }

    #[test]
    fn stored_solutions_win_by_keys() {
        for (w, h, boxes) in [(7, 7, 2), (8, 8, 3), (10, 10, 4), (12, 10, 5), (20, 15, 8), (60, 40, 30)] {
            for seed in 0..8 {
                let l = level(w, h, boxes, 20, seed);
                assert_eq!(l.boxes.len(), boxes, "{w}x{h} seed {seed}");
                assert!(connected(&l));
                let on = l.boxes.iter().filter(|b| l.targets.contains(b)).count();
                assert_eq!(on, 0, "{w}x{h} seed {seed}: {on} boxes start on targets");
                let mut game = crate::load("boxpusher", &l.encode()).unwrap();
                for (n, &d) in l.solution.iter().enumerate() {
                    assert!(!game.solved(), "solved after {n} moves");
                    assert!(press(&mut *game, d));
                }
                assert!(game.solved(), "{w}x{h} seed {seed}");
                assert_eq!(game.status(), format!("{boxes} of {boxes} boxes home, {} moves", l.solution.len()));
            }
        }
    }

    #[test]
    fn every_size_gives_a_level() {
        for (w, h, boxes, depth) in
            [(5, 5, 1, 4), (5, 5, 400, 200), (5, 6, 1, 20), (5, 200, 400, 20), (200, 5, 1, 200), (9, 9, 400, 50)]
        {
            for seed in 0..10 {
                let l = level(w, h, boxes, depth, seed);
                assert!(crate::load("boxpusher", &l.encode()).is_ok(), "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn boxes_stop_at_walls_and_boxes() {
        let l = drawn(&["########", "#.$@$$.#", "#      #", "########"], &[]);
        let mut game = BoxGame::new(&l);
        assert!(!game.can_step(2), "two boxes pushed at once");
        assert!(!game.can_step(1), "walked into a wall");
        assert!(game.can_step(0));
        game.apply(Move::Step(0));
        assert_eq!(game.home, 1);
        assert!(!game.can_step(0), "box pushed into a wall");
    }

    #[test]
    fn undoing_a_push_puts_the_box_back() {
        let l = drawn(&["#######", "#@$ . #", "#     #", "#     #", "#######"], &[2, 2]);
        let mut game = crate::load("boxpusher", &l.encode()).unwrap();
        let start = picture(&*game);
        assert!(press(&mut *game, 2));
        assert_ne!(picture(&*game), start);
        assert!(!game.solved());
        assert!(press(&mut *game, 2));
        assert!(game.solved());
        assert_eq!(game.status(), "1 of 1 box home, 2 moves");
        assert!(game.undo() && !game.solved() && game.undo() && !game.can_undo());
        assert_eq!(picture(&*game), start);
        assert_eq!(game.status(), "0 of 1 box home, 0 moves");
    }

    #[test]
    fn clicks_walk_step_and_push() {
        let l = drawn(&["#######", "#@$ . #", "# #   #", "#     #", "#######"], &[2, 2]);
        let mut game = crate::load("boxpusher", &l.encode()).unwrap();
        let start = picture(&*game);
        assert!(!click(&mut *game, 0, 0) && !click(&mut *game, 1, 1), "wall or own square");
        // Round the wall to the far side of the box, then push it back towards
        // the square the keeper came from.
        assert!(click(&mut *game, 3, 1));
        assert_eq!(game.status(), "0 of 1 box home, 6 moves");
        assert!(click(&mut *game, 2, 1), "push by a click");
        assert_eq!(game.status(), "0 of 1 box home, 7 moves");
        assert!(!click(&mut *game, 1, 1), "box is against the wall");
        assert!(game.undo() && game.undo() && !game.can_undo(), "a walk is undone in one go");
        assert_eq!(picture(&*game), start);
        // A drag pushes on, and is undone as one.
        let (y, button) = (1.5, Button::Left);
        game.input(&Input::Down { x: 2.5, y, button });
        game.input(&Input::Drag { x: 3.5, y, button });
        game.input(&Input::Up { x: 3.5, y, button });
        assert!(game.solved());
        assert!(game.undo() && !game.can_undo());
        assert_eq!(picture(&*game), start);
    }

    /// The board `t` of the way through the last move.
    fn moving(game: &dyn Game, t: f32, scale: f32) -> Vec<f32> {
        let (w, h) = game.size();
        let mut c = Canvas::default();
        game.draw_anim(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale }, &Theme::LIGHT, &mut c, t);
        c.cmds
    }

    #[test]
    fn pushes_and_their_undo_slide() {
        let l = drawn(&["#######", "#@$ . #", "#     #", "#     #", "#######"], &[2, 2]);
        let mut game = crate::load("boxpusher", &l.encode()).unwrap();
        assert_eq!(game.anim_ms(), 0);
        // Whether a box, inset in its cell, is drawn with its left edge at `x`.
        let box_at = |cmds: &[f32], x: f32| cmds.windows(5).any(|r| r[0] == 1.0 && r[1] == x + 0.12 && r[3] == 0.76);
        assert!(press(&mut *game, 2));
        let check = |game: &dyn Game| {
            assert_eq!(game.anim_ms(), SLIDE_MS);
            assert_ne!(moving(game, 0.5, 30.0), picture(game));
            assert_eq!(moving(game, 1.0, 30.0), picture(game));
        };
        check(&*game);
        let half = moving(&*game, 0.5, 30.0);
        assert!(box_at(&half, 2.5) && !box_at(&half, 3.0));
        assert!(game.undo());
        check(&*game);
        assert!(box_at(&moving(&*game, 0.5, 30.0), 2.5));
        assert!(game.redo());
        check(&*game);
        assert!(game.undo() && game.solve());
        assert_eq!(game.anim_ms(), 0);
        // Undoing a solve takes back its last push alone.
        assert!(game.undo());
        check(&*game);
    }

    #[test]
    fn wrong_solutions_are_rejected() {
        let rows = ["#######", "#@$ . #", "#     #", "#     #", "#######"];
        for bad in [&[2u8][..], &[0, 2, 2], &[2, 2, 2], &[2, 3]] {
            assert!(crate::load("boxpusher", &drawn(&rows, bad).encode()).is_err());
        }
        assert!(
            crate::load("boxpusher", &drawn(&["#####", "#@* #", "#   #", "#   #", "#####"], &[2]).encode()).is_err()
        );
    }

    #[test]
    fn the_largest_preset_is_quick() {
        let (l, done) = crate::work::counted(|| level(200, 150, 200, 20, 1));
        println!("200x150: {} moves", l.solution.len());
        assert_eq!(l.boxes.len(), 200);
        crate::work::within(done, 400, 200 * 150);
        let mut game = BoxGame::new(&l);
        assert_eq!(game.replay(&l.solution), Some(l.solution.len()));
    }

    #[test]
    fn solve_goes_on_from_here_or_from_the_start() {
        use crate::puzzles::rowshift::solve_after;
        for (w, h, boxes) in [(8, 8, 3), (20, 15, 8), (60, 40, 30)] {
            let l = level(w, h, boxes, 20, 3);
            let desc = l.encode();
            let keys = |steps: &[u8]| steps.iter().map(|&d| Input::Key(d as u32 + key::LEFT)).collect::<Vec<_>>();
            // A walk or a push each, from the start and from halfway.
            let pushes = |steps: &[u8]| BoxGame { start: State::default(), ..BoxGame::new(&l) }.tour(steps).len();
            let (entries, moves) = solve_after("boxpusher", "", &desc, &[]);
            // Fewer where the stored way comes back to boxes as they were.
            assert!(moves <= pushes(&l.solution));
            assert_eq!(entries, moves.div_ceil(moves.div_ceil(crate::SOLVE_ENTRIES)));
            let half = l.solution.len() / 2;
            let (_, rest) = solve_after("boxpusher", "", &desc, &keys(&l.solution[..half]));
            assert!((2..moves).contains(&rest), "{rest} of {moves}");
        }
        // Off the stored way, but nothing lost: straight on from here.
        let rows = ["#######", "#@    #", "# $ . #", "#     #", "#######"];
        let l = drawn(&rows, &[3, 2, 2]);
        let desc = l.encode();
        assert_eq!(solve_after("boxpusher", "", &desc, &[]), (3, 3));
        // Pushed down against the wall it is lost: the start, the walk and two pushes.
        let down = [2, 3, 3].map(|d| Input::Key(key::LEFT + d));
        assert!(solve_after("boxpusher", "", &desc, &down).0 == 4);
        // Walked away: a walk back and two pushes.
        let away = [2, 2, 2].map(|d| Input::Key(key::LEFT + d));
        assert_eq!(solve_after("boxpusher", "", &desc, &away), (3, 3));
    }
}
