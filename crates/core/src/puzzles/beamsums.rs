//! Beam Sums: turn every lantern to shine left, right, up or down. Its beam
//! runs to the next lantern or the edge, no two lanterns shine at each other,
//! and a number is the sum of the distances from its cell to the lanterns that
//! shine on it.
//!
//! The rules are this collection's own. What makes them work is the sum: a 5
//! can be one lantern five cells away or two at 2 and 3, so a number rules
//! some lanterns in and others out long before it names them all. A lantern
//! that shines one way is missing from the numbers on its other sides, and it
//! turns the lantern it shines at away from itself.
//!
//! A cell sees at most four lanterns, so one number is worked out completely
//! by trying the ways they can shine on it ([`Solver::look`]): all that easy
//! boards need. On normal ones a lantern has also to be supposed to shine some
//! way, and a number two steps on to be impossible; on hard ones what follows
//! from the supposition has to be followed further
//! ([`Solver::probe`]).
//!
//! The generator lays out lanterns, turns them at random, shows every number
//! and takes them away in batches, above easy those first that tell most by
//! themselves. After a batch is gone the solver does what it still can; where
//! it is stuck, those numbers of the batch are put back that tell it something,
//! until it finishes. So the board is always one the solver finishes, which
//! proves the answer unique.

use crate::cursor::{Cursor, Keyed};
use crate::draw::{PALETTE, tint};
use crate::game::cell_at;
use crate::work::tick;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer, key,
};
use std::collections::VecDeque;

pub struct BeamSums;

const MAX_SIDE: usize = 2000;
/// The most cells a beam can cross, so that every distance is one digit.
const REACH: usize = 9;
/// Lanterns in a hundred cells.
const LANTERNS: usize = 26;
/// How many numbers are worked out to see where a supposed beam leads.
const PROBE_LOOKS: usize = 40;
/// How long a lantern takes to turn from one way to another.
const TURN_MS: u32 = 120;

const EASY: i64 = 0;
const HARD: i64 = 2;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &["easy", "normal", "hard"], EASY),
];

impl Puzzle for BeamSums {
    fn id(&self) -> &'static str {
        "beamsums"
    }
    fn name(&self) -> &'static str {
        "Beam Sums"
    }
    fn blurb(&self) -> &'static str {
        "Turn every lantern to shine one way, never two at each other, so that each number is the sum of the distances \
         to the lanterns that shine on it."
    }
    fn help(&self) -> &'static str {
        "A lantern shines left, right, up or down, as far as the next lantern or the edge, and lights at least one \
         cell; no two lanterns shine at each other. A number is the sum of the distances from its cell to the lanterns \
         that shine on it (the cell beside a lantern is at distance 1; 0: none does). Every board has exactly one \
         answer. Easy: looking at one number at a time is enough. Normal: now and then suppose a way and see a number nearby become \
         impossible. Hard: follow such a supposition further. Lanterns on a \
         grey cell are given. Drag from a lantern to shine it that way, or click or tap it to turn it to the next way; \
         right click (or press and hold) turns it back. Dragging with the right button crosses a way off, or allows \
         it again (by touch: press and hold, then drag); clicks skip the ways crossed off. A number fades when every lantern in its sight is turned and \
         it is right, and turns red when it can no longer be right. Keys: the arrows move a frame, W, A, S and D \
         shine the lantern in it up, left, down and right, with Shift they cross that way off, Enter clicks it, X \
         right-clicks it, Backspace clears it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6,diff=easy"),
            ("8×8", "w=8,h=8,diff=easy"),
            ("8×8 normal", "w=8,h=8,diff=normal"),
            ("10×10 hard", "w=10,h=10,diff=hard"),
            ("15×15 normal", "w=15,h=15,diff=normal"),
            ("20×20 hard", "w=20,h=20,diff=hard"),
            ("30×30 normal", "w=30,h=30,diff=normal"),
            ("100×100", "w=100,h=100,diff=easy"),
            ("1000×1000", "w=1000,h=1000,diff=easy"),
        ]
    }

    /// No board of 4×4 is known to need the hard level.
    fn adjust(&self, p: &mut Params) {
        let diff = level(p.usize("w"), p.usize("h"), p.get("diff"));
        p.set("diff", diff);
    }
    fn animated(&self) -> bool {
        true
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let diff = level(w, h, p.get("diff"));
        // A board should need what its level is named for; a small one may
        // take some tries.
        let mut tries = if diff > EASY { 200_000 / (w * h) } else { 0 };
        loop {
            let lamp = layout(w, h, rng);
            let Some(ways) = turns(w, h, &lamp, rng) else { continue };
            let shown = prune(w, h, diff, &lamp, &ways, rng);
            if tries > 0 && solves(w, h, diff - 1, &lamp, &ways, &shown) {
                tries -= 1;
                continue;
            }
            let mut out = Writer::new();
            out.var(w as u64);
            out.var(h as u64);
            out.bytes(&pack(lamp.iter().copied()));
            out.bytes(&pack(shown.iter().copied()));
            let turned = (0..w * h).filter(|&i| lamp[i]).map(|i| ways[i]);
            out.bytes(&pack(turned.flat_map(|way| [way & 1 == 1, way & 2 == 2])));
            return Ok(out.0);
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(BeamGame::parse(desc)?))
    }
}

/// The level a board of this size is made at, asked for `diff`.
fn level(w: usize, h: usize, diff: i64) -> i64 {
    if w * h <= 16 { diff.min(HARD - 1) } else { diff }
}

fn pack(bits: impl Iterator<Item = bool>) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, b) in bits.enumerate() {
        if i % 8 == 0 {
            out.push(0);
        }
        out[i / 8] |= (b as u8) << (i % 8);
    }
    out
}

fn bit(bytes: &[u8], i: usize) -> bool {
    bytes[i / 8] >> (i % 8) & 1 == 1
}

// ------------------------------------------------------------------ rules

/// The four ways are 0 left, 1 right, 2 up and 3 down; `way ^ 1` is the
/// opposite one. For each, the step to the next cell and how many there are.
fn ways(w: usize, h: usize, i: usize) -> [(isize, usize); 4] {
    let (x, y) = (i % w, i / w);
    [(-1, x), (1, w - 1 - x), (-(w as isize), y), (w as isize, h - 1 - y)]
}

/// The cells a beam from lantern `i` crosses when it shines `way`.
fn lane(w: usize, h: usize, lamp: &[bool], i: usize, way: usize) -> impl Iterator<Item = usize> + use<'_> {
    let (step, len) = ways(w, h, i)[way];
    (1..=len).map(move |d| (i as isize + step * d as isize) as usize).take_while(|&j| !lamp[j])
}

/// The ways lantern `i` may shine, as bits: those with a cell to light.
fn free_ways(w: usize, h: usize, lamp: &[bool], i: usize) -> u8 {
    (0..4).filter(|&way| lane(w, h, lamp, i, way).next().is_some()).map(|way| 1 << way).sum()
}

/// The lantern that lantern or cell `i` sees that way, and how far it is.
fn sight(w: usize, h: usize, lamp: &[bool], i: usize, way: usize) -> Option<(usize, usize)> {
    let (step, len) = ways(w, h, i)[way];
    (1..=len).map(|d| ((i as isize + step * d as isize) as usize, d)).find(|&(j, _)| lamp[j])
}

/// Given which of the four lanterns in sight can shine on a cell, which must,
/// and how far they are: those that do in every way to reach `n`, and those
/// that do in some. `None` if there is no way.
fn reach(can: u8, must: u8, far: [u8; 4], n: u8) -> Option<(u8, u8)> {
    tick(1);
    let mut found = None;
    for set in 0..16u8 {
        // Two opposite ones would shine at each other.
        let faces = set & 3 == 3 || set & 12 == 12;
        if faces || set & !can != 0 || must & !set != 0 {
            continue;
        }
        if (0..4).filter(|way| set >> way & 1 == 1).map(|way| far[way]).sum::<u8>() == n {
            let (all, some) = found.unwrap_or((15, 0));
            found = Some((all & set, some | set));
        }
    }
    found
}

// ----------------------------------------------------------------- solver

/// No lantern that way.
const NONE: u32 = u32::MAX;

struct Solver<'a> {
    w: usize,
    h: usize,
    level: i64,
    lamp: &'a [bool],
    /// The lanterns seen from every cell.
    near: Vec<[u32; 4]>,
    /// The ways each lantern may shine, at the start and now.
    free: Vec<u8>,
    dom: Vec<u8>,
    /// The numbers shown.
    num: Vec<Option<u8>>,
    /// Ways too many, over all lanterns.
    left: usize,
    /// Numbers to work out.
    queue: VecDeque<u32>,
    queued: Vec<bool>,
    /// Lanterns to suppose a way of (above easy).
    doubts: VecDeque<u32>,
    doubted: Vec<bool>,
    /// What lanterns could do before they were changed while supposing.
    trail: Vec<(u32, u8)>,
    /// Lanterns to keep to some ways, as bits: what [`Solver::limit`] has to do.
    limits: Vec<(u32, u8)>,
    supposing: bool,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, level: i64, lamp: &'a [bool]) -> Solver<'a> {
        let n = w * h;
        let mut near = vec![[NONE; 4]; n];
        for (way, back) in [(0, false), (2, false), (1, true), (3, true)] {
            for k in 0..n {
                let i = if back { n - 1 - k } else { k };
                let (step, len) = ways(w, h, i)[way];
                if len > 0 {
                    let j = (i as isize + step) as usize;
                    near[i][way] = if lamp[j] { j as u32 } else { near[j][way] };
                }
            }
        }
        let free: Vec<u8> = (0..n).map(|i| if lamp[i] { free_ways(w, h, lamp, i) } else { 0 }).collect();
        Solver {
            w,
            h,
            level,
            lamp,
            near,
            dom: free.clone(),
            free,
            num: vec![None; n],
            left: 0,
            queue: VecDeque::new(),
            queued: vec![false; n],
            doubts: VecDeque::new(),
            doubted: vec![false; n],
            trail: Vec::new(),
            limits: Vec::new(),
            supposing: false,
        }
    }

    /// Start again with what `shown` says of the board.
    fn start(&mut self, ways: &[u8], nums: &[u8], shown: &[bool]) {
        self.left = 0;
        for (i, &s) in shown.iter().enumerate() {
            self.dom[i] = self.free[i];
            self.left += self.dom[i].count_ones().saturating_sub(1) as usize;
            self.num[i] = (s && !self.lamp[i]).then(|| nums[i]);
            if self.num[i].is_some() {
                self.enqueue(i);
            }
            self.doubt(i);
        }
        for i in (0..shown.len()).filter(|&i| shown[i] && self.lamp[i]) {
            self.limit(i, 1 << ways[i]);
        }
    }

    fn enqueue(&mut self, i: usize) {
        if !self.queued[i] {
            self.queued[i] = true;
            self.queue.push_back(i as u32);
        }
    }

    /// Suppose the ways of lantern `i` again, if it is open.
    fn doubt(&mut self, i: usize) {
        if self.level > EASY && !self.supposing && self.dom[i].count_ones() > 1 && !self.doubted[i] {
            self.doubted[i] = true;
            self.doubts.push_back(i as u32);
        }
    }

    fn doubt_all(&mut self) {
        (0..self.dom.len()).for_each(|i| self.doubt(i));
    }

    /// Doubt the lanterns that share a number with lantern `i`.
    fn doubt_around(&mut self, i: usize) {
        if self.level == EASY || self.supposing {
            return;
        }
        self.doubt(i);
        for way in 0..4 {
            for c in lane(self.w, self.h, self.lamp, i, way) {
                if self.num[c].is_some() {
                    self.near[c].into_iter().filter(|&j| j != NONE).for_each(|j| self.doubt(j as usize));
                }
            }
        }
    }

    /// Lantern `i` shines only in one of `ways`, and so does not turn what it
    /// shines at towards itself. False if it cannot.
    fn limit(&mut self, i: usize, ways: u8) -> bool {
        self.limits.clear();
        self.limits.push((i as u32, ways));
        while let Some((i, ways)) = self.limits.pop() {
            let i = i as usize;
            let old = self.dom[i];
            let new = old & ways;
            if new == 0 {
                return false;
            }
            if new == old {
                continue;
            }
            if self.supposing {
                self.trail.push((i as u32, old));
            }
            self.dom[i] = new;
            self.left -= (old.count_ones() - new.count_ones()) as usize;
            let mut told = old & !new;
            if new.is_power_of_two() {
                told |= new;
                let way = new.trailing_zeros() as usize;
                let at = self.near[i][way];
                if at != NONE {
                    self.limits.push((at, !(1 << (way ^ 1))));
                }
            }
            for way in (0..4).filter(|way| told >> way & 1 == 1) {
                for c in lane(self.w, self.h, self.lamp, i, way) {
                    if self.num[c].is_some() && !self.queued[c] {
                        self.queued[c] = true;
                        self.queue.push_back(c as u32);
                    }
                }
            }
            self.doubt_around(i);
        }
        true
    }

    /// What number `c` says: which lanterns shine on it for certain, and which may.
    fn weigh(&self, c: usize) -> Option<(u8, u8)> {
        let (mut can, mut must, mut far) = (0, 0, [0; 4]);
        for (way, &j) in self.near[c].iter().enumerate() {
            if j != NONE {
                let here = 1 << (way ^ 1);
                let dom = self.dom[j as usize];
                can |= ((dom & here != 0) as u8) << way;
                must |= ((dom == here) as u8) << way;
                let apart = c.abs_diff(j as usize);
                far[way] = (if way < 2 { apart } else { apart / self.w }) as u8;
            }
        }
        reach(can, must, far, self.num[c].unwrap_or(0))
    }

    /// Work out everything number `c` says by itself. False if it cannot hold.
    fn look(&mut self, c: usize) -> bool {
        let Some((all, some)) = self.weigh(c) else { return false };
        (0..4).all(|way| {
            let (here, j) = (1u8 << (way ^ 1), self.near[c][way]);
            if j == NONE {
                true
            } else if all >> way & 1 == 1 {
                self.limit(j as usize, here)
            } else {
                some >> way & 1 == 1 || self.limit(j as usize, !here)
            }
        })
    }

    /// Work through the queue, at most `looks` numbers. False if one cannot hold.
    fn run(&mut self, mut looks: usize) -> bool {
        while looks > 0
            && let Some(c) = self.queue.pop_front()
        {
            self.queued[c as usize] = false;
            looks -= 1;
            if !self.look(c as usize) {
                return false;
            }
        }
        true
    }

    /// Suppose lantern `i` shines `way` (with an empty queue), and take it
    /// back: true if it makes a number impossible, at the second step or (hard) soon.
    fn probe(&mut self, i: usize, way: usize) -> bool {
        self.supposing = true;
        let mut fails = !self.limit(i, 1 << way);
        if !fails {
            // Normal: the numbers it changes, and whether those that they
            // change in turn still hold.
            let looks = if self.level == HARD { PROBE_LOOKS } else { self.queue.len() };
            fails = !self.run(looks) || self.queue.iter().any(|&c| self.weigh(c as usize).is_none());
        }
        while let Some(j) = self.queue.pop_front() {
            self.queued[j as usize] = false;
        }
        while let Some((j, old)) = self.trail.pop() {
            self.left += (old.count_ones() - self.dom[j as usize].count_ones()) as usize;
            self.dom[j as usize] = old;
        }
        self.supposing = false;
        fails
    }

    /// Everything that can be found out; true if that is the whole board.
    fn solve(&mut self) -> bool {
        loop {
            let held = self.run(usize::MAX);
            debug_assert!(held, "a true number cannot hold");
            if self.left == 0 {
                break;
            }
            let Some(i) = self.doubts.pop_front() else { return false };
            let i = i as usize;
            self.doubted[i] = false;
            for way in 0..4 {
                if self.dom[i].count_ones() > 1 && self.dom[i] >> way & 1 == 1 && self.probe(i, way) {
                    self.limit(i, !(1 << way));
                    break;
                }
            }
        }
        for j in self.doubts.drain(..) {
            self.doubted[j as usize] = false;
        }
        true
    }

    /// Add a clue to a board that is being solved.
    fn tell(&mut self, i: usize, value: u8) {
        if self.lamp[i] {
            self.limit(i, 1 << value);
        } else {
            self.num[i] = Some(value);
            self.enqueue(i);
            for j in self.near[i].into_iter().filter(|&j| j != NONE) {
                self.doubt(j as usize);
            }
        }
    }

    /// Add a number (with an empty queue) if it tells something at once.
    fn helps(&mut self, i: usize, value: u8) -> bool {
        let before = self.left;
        self.num[i] = Some(value);
        self.look(i);
        if self.left == before {
            self.num[i] = None;
        }
        self.left != before
    }
}

// -------------------------------------------------------------- generator

/// Where the lanterns stand: no two side by side, and no more than [`REACH`]
/// cells between two in a row or column (or one and the edge).
fn layout(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let mut lamp = vec![false; n];
    let alone = |lamp: &[bool], i: usize| {
        ways(w, h, i).into_iter().all(|(step, len)| len == 0 || !lamp[(i as isize + step) as usize])
    };
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    let mut want = n * LANTERNS / 100;
    for i in order {
        if want > 0 && alone(&lamp, i as usize) {
            lamp[i as usize] = true;
            want -= 1;
        }
    }
    let lines = (0..h).map(|y| (y * w, 1, w)).chain((0..w).map(|x| (x, w, h)));
    for (start, step, len) in lines {
        let mut from = 0; // the first cell of an open stretch
        let mut k = 0;
        while k <= len {
            if k == len || lamp[start + k * step] {
                from = k + 1;
            } else if k - from >= REACH {
                // Near the end of the stretch, away from other lanterns if it can be.
                let at = (from + 3..k).rev().find(|&j| alone(&lamp, start + j * step)).unwrap_or(k - 1);
                lamp[start + at * step] = true;
                from = at + 1;
                k = at;
            }
            k += 1;
        }
    }
    lamp
}

/// The number of every cell: the distances of the lanterns that shine on it.
fn numbers(w: usize, h: usize, lamp: &[bool], ways: &[u8]) -> Vec<u8> {
    let mut sum = vec![0; w * h];
    for i in (0..w * h).filter(|&i| lamp[i]) {
        for (c, far) in lane(w, h, lamp, i, ways[i] as usize).zip(1..=REACH as u8) {
            sum[c] += far;
        }
    }
    sum
}

/// A random way for every lantern, no two at each other. `None` if none is
/// found soon.
fn turns(w: usize, h: usize, lamp: &[bool], rng: &mut Rng) -> Option<Vec<u8>> {
    const OPEN: u8 = 4;
    let mut out = vec![OPEN; lamp.len()];
    let mut todo: Vec<u32> = (0..lamp.len() as u32).filter(|&i| lamp[i as usize]).collect();
    let mut steps = 1000 + 10 * todo.len();
    while let Some(i) = todo.pop() {
        steps = steps.checked_sub(1)?;
        let i = i as usize;
        let faced = |way: usize| sight(w, h, lamp, i, way).filter(|&(j, _)| out[j] as usize == way ^ 1);
        let free = free_ways(w, h, lamp, i);
        let quiet: u8 = (0..4).filter(|way| free >> way & 1 == 1 && faced(*way).is_none()).map(|way| 1 << way).sum();
        if free == 0 {
            return None;
        }
        // Shone at from every side: one of those has to turn again.
        let way = rng.bit(if quiet != 0 { quiet } else { free } as u64) as usize;
        if let Some((j, _)) = faced(way) {
            out[j] = OPEN;
            todo.push(j as u32);
        }
        out[i] = way as u8;
    }
    Some(out)
}

/// How many batches a board's `clues` are taken away in: one each on a small
/// board, fewer on a large one, so that the time stays in bounds.
fn batches(cells: usize, clues: usize, level: i64) -> usize {
    ([6_000_000, 6_000_000, 4_000_000][level as usize] / cells).clamp(3, clues.max(3))
}

/// What to show of the board so that the solver finishes it: numbers, and here
/// and there the way of a lantern.
fn prune(w: usize, h: usize, diff: i64, lamp: &[bool], ways: &[u8], rng: &mut Rng) -> Vec<bool> {
    let nums = numbers(w, h, lamp, ways);
    let mut shown: Vec<bool> = lamp.iter().map(|&l| !l).collect();
    let mut s = Solver::new(w, h, diff, lamp);
    // Give a lantern wherever all the numbers together do not tell it.
    s.start(ways, &nums, &shown);
    let mut next = 0;
    while !s.solve() {
        next += s.dom[next..].iter().position(|d| d.count_ones() > 1).expect("an open lantern is left");
        shown[next] = true;
        s.limit(next, 1 << ways[next]);
    }
    let clues = order(&mut s, &nums, &shown, rng);
    thin(&mut s, ways, &nums, &mut shown, &clues);
    shown
}

/// The clues in the order to take them away: above easy, those that tell most
/// by themselves go first, so that what is left has to be put together.
fn order(s: &mut Solver, nums: &[u8], shown: &[bool], rng: &mut Rng) -> Vec<u32> {
    let mut clues: Vec<u32> = (0..shown.len() as u32).filter(|&i| shown[i as usize]).collect();
    rng.shuffle(&mut clues);
    s.dom.clone_from(&s.free);
    clues.sort_by_cached_key(|&c| {
        let c = c as usize;
        if s.lamp[c] {
            return 5; // the ways given are the last to go
        }
        if s.level == EASY {
            return (nums[c] != 0) as u32; // noughts are the dullest
        }
        s.num[c] = Some(nums[c]);
        let seen = s.near[c].iter().filter(|&&j| j != NONE).count() as u32;
        let (all, some) = s.weigh(c).expect("a true number holds");
        4 + some.count_ones() - all.count_ones() - seen
    });
    clues
}

/// Take away those of the clues `shown` that the solver can do without.
fn thin(s: &mut Solver, ways: &[u8], nums: &[u8], shown: &mut [bool], clues: &[u32]) {
    let size = clues.len().div_ceil(batches(shown.len(), clues.len(), s.level));
    let lamp = s.lamp;
    let value = |i: usize| if lamp[i] { ways[i] } else { nums[i] };
    for batch in clues.chunks(size) {
        for &i in batch {
            shown[i as usize] = false;
        }
        s.start(ways, nums, shown);
        let mut gone: Vec<u32> = batch.iter().rev().copied().collect();
        while !s.solve() {
            let before = gone.len();
            gone.retain(|&c| {
                let c = c as usize;
                if s.left == 0 || s.lamp[c] || !s.helps(c, value(c)) {
                    return true;
                }
                shown[c] = true;
                s.solve();
                false
            });
            if gone.len() == before && s.left > 0 {
                // None tells anything alone: put some back all the same (one of
                // a small batch). With all back, a board may still be stuck,
                // since how far a supposed beam is followed depends on what is
                // found first: look at every lantern again, then give one.
                if gone.is_empty() {
                    s.doubt_all();
                    if s.solve() {
                        break;
                    }
                    gone.extend(s.dom.iter().position(|d| d.count_ones() > 1).map(|i| i as u32));
                }
                for c in gone.split_off(gone.len() - gone.len().div_ceil(64)) {
                    let c = c as usize;
                    shown[c] = true;
                    s.tell(c, value(c));
                }
            }
        }
    }
}

/// Whether the solver of this level finishes the board.
fn solves(w: usize, h: usize, level: i64, lamp: &[bool], ways: &[u8], shown: &[bool]) -> bool {
    let nums = numbers(w, h, lamp, ways);
    let mut s = Solver::new(w, h, level, lamp);
    s.start(ways, &nums, shown);
    loop {
        let before = s.left;
        if s.solve() {
            return true;
        }
        if level == EASY || s.left == before {
            return false;
        }
        s.doubt_all();
    }
}

// ------------------------------------------------------------------- game

/// A lantern's state: 0 open or its way and 1 in the low bits, the ways
/// crossed off in the high ones.
const CROSS: u8 = 4;
/// The ways in the order a click turns through them: up, right, down, left.
const ROUND: [u8; 4] = [2, 1, 3, 0];

#[derive(Debug)]
pub enum BeamMove {
    Set(u32, u8),
    /// Several lanterns at once (Solve), as (cell, state).
    Many(Vec<(u32, u8)>),
}

/// How a number stands.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mark {
    Open,
    /// Right, and every lantern in sight is turned.
    Met,
    /// It can no longer be right.
    Wrong,
}

/// A press on a lantern that is not let go yet.
struct Press {
    cell: usize,
    button: Button,
    /// The way it was dragged to last.
    pulled: Option<u8>,
}

struct BeamGame {
    w: usize,
    h: usize,
    lamp: Vec<bool>,
    /// The way of every lantern in the answer.
    sol: Vec<u8>,
    /// A bit per cell: its number is shown, or its lantern's way given.
    shown: Vec<u8>,
    num: Vec<u8>,
    /// The lanterns' states.
    st: Vec<u8>,
    /// For every cell, the ways in which it sees a lantern that shines on it.
    lit: Vec<u8>,
    mark: Vec<Mark>,
    open: usize,
    wrong: usize,
    /// Pairs of lanterns that shine at each other.
    facing: usize,
    press: Option<Press>,
    /// The lantern the last move turned, and the way it shone before.
    turned: Option<(usize, usize)>,
    cursor: Cursor,
}

impl BeamGame {
    fn parse(desc: &[u8]) -> Result<BeamGame, String> {
        let mut r = Reader::new(desc);
        let w = r.range(4, MAX_SIDE)?;
        let h = r.range(4, MAX_SIDE)?;
        let n = w * h;
        let bits = r.take(n.div_ceil(8))?;
        let lamp: Vec<bool> = (0..n).map(|i| bit(bits, i)).collect();
        let shown = r.take(n.div_ceil(8))?.to_vec();
        let lanterns: Vec<usize> = (0..n).filter(|&i| lamp[i]).collect();
        let turned = r.take((2 * lanterns.len()).div_ceil(8))?;
        for (start, step, len) in lines(w, h) {
            let mut run = 0;
            for k in 0..len {
                run = if lamp[start + k * step] { 0 } else { run + 1 };
                if run > REACH {
                    return Err("a beam is too long".into());
                }
            }
        }
        let mut sol = vec![0; n];
        for (k, &i) in lanterns.iter().enumerate() {
            sol[i] = bit(turned, 2 * k) as u8 | (bit(turned, 2 * k + 1) as u8) << 1;
        }
        for &i in &lanterns {
            let way = sol[i] as usize;
            if free_ways(w, h, &lamp, i) >> way & 1 == 0 {
                return Err("a lantern lights nothing".into());
            }
            if sight(w, h, &lamp, i, way).is_some_and(|(j, _)| sol[j] as usize == way ^ 1) {
                return Err("two lanterns shine at each other".into());
            }
        }
        let mut game = BeamGame {
            w,
            h,
            num: numbers(w, h, &lamp, &sol),
            sol,
            shown,
            st: vec![0; n],
            lit: vec![0; n],
            mark: vec![Mark::Open; n],
            open: lanterns.len(),
            wrong: 0,
            facing: 0,
            press: None,
            turned: None,
            cursor: Cursor::new(w, h),
            lamp,
        };
        for i in lanterns {
            if bit(&game.shown, i) {
                game.put(i, game.sol[i] + 1);
            }
        }
        (0..n).for_each(|i| game.judge(i));
        Ok(game)
    }

    /// The way lantern `i` shines now.
    fn way(&self, i: usize) -> Option<usize> {
        (self.st[i] as usize & 7).checked_sub(1)
    }

    fn fixed(&self, i: usize) -> bool {
        bit(&self.shown, i)
    }

    /// The state of lantern `i` shining `way`: which is then not crossed off.
    fn shining(&self, i: usize, way: u8) -> u8 {
        self.st[i] & !7 & !(1 << (CROSS + way)) | (way + 1)
    }

    /// Whether lantern `i` and the one it shines at shine at each other.
    fn faces(&self, i: usize) -> bool {
        self.way(i).is_some_and(|way| {
            sight(self.w, self.h, &self.lamp, i, way).is_some_and(|(j, _)| self.way(j) == Some(way ^ 1))
        })
    }

    /// See how the number of cell `c` stands, if it shows one.
    fn judge(&mut self, c: usize) {
        if self.lamp[c] || !self.fixed(c) {
            return;
        }
        let (mut can, mut far) = (self.lit[c], [0; 4]);
        for (way, far) in far.iter_mut().enumerate() {
            if let Some((j, d)) = sight(self.w, self.h, &self.lamp, c, way) {
                *far = d as u8;
                can |= (self.way(j).is_none() as u8) << way;
            }
        }
        // Lanterns that shine at each other are marked themselves; a number
        // both light is right or not by its sum.
        let lit = self.lit[c];
        let sum: u8 = (0..4).filter(|way| lit >> way & 1 == 1).map(|way| far[way]).sum();
        let now = if can == lit {
            if sum == self.num[c] { Mark::Met } else { Mark::Wrong }
        } else if reach(can, lit, far, self.num[c]).is_some() {
            Mark::Open
        } else {
            Mark::Wrong
        };
        self.wrong = self.wrong + (now == Mark::Wrong) as usize - (self.mark[c] == Mark::Wrong) as usize;
        self.mark[c] = now;
    }

    /// Change lantern `i` and its beam, but look at no number.
    fn put(&mut self, i: usize, new: u8) {
        self.facing -= self.faces(i) as usize;
        self.beam(i);
        self.open = self.open + (new & 7 == 0) as usize - (self.st[i] & 7 == 0) as usize;
        self.st[i] = new;
        self.beam(i);
        self.facing += self.faces(i) as usize;
    }

    /// Take away lantern `i`'s beam, or lay it.
    fn beam(&mut self, i: usize) {
        if let Some(way) = self.way(i) {
            for c in lane(self.w, self.h, &self.lamp, i, way) {
                self.lit[c] ^= 1 << (way ^ 1);
            }
        }
    }

    fn set(&mut self, i: usize, new: u8) {
        if (self.st[i] ^ new) & 7 == 0 {
            self.st[i] = new; // only what is crossed off
            return;
        }
        self.put(i, new);
        for (step, len) in ways(self.w, self.h, i) {
            for d in 1..=len {
                let c = (i as isize + step * d as isize) as usize;
                if self.lamp[c] {
                    break;
                }
                self.judge(c);
            }
        }
    }

    /// A move that gives lantern `i` the state `new`, if it can be changed to it.
    fn change(&self, i: usize, new: u8) -> Act<BeamMove> {
        if !self.lamp[i] || self.fixed(i) || self.st[i] == new {
            return Act::None;
        }
        Act::Move(BeamMove::Set(i as u32, new))
    }

    /// Left turns a lantern to the next way that is not crossed off, after the
    /// last to none; right turns it back.
    fn click(&self, i: usize, button: Button) -> Act<BeamMove> {
        if button == Button::Middle || !self.lamp[i] || self.fixed(i) {
            return Act::None;
        }
        let free = free_ways(self.w, self.h, &self.lamp, i);
        let left = free & !(self.st[i] >> CROSS);
        let mask = if left != 0 { left } else { free };
        // Stop 0 is open, the others are the ways of ROUND.
        let now = self.way(i).map_or(0, |way| 1 + ROUND.iter().position(|&r| r as usize == way).unwrap_or(0));
        let by = if button == Button::Left { 1 } else { 4 };
        let stop = (1..=5).map(|k| (now + k * by) % 5).find(|&s| s == 0 || mask >> ROUND[s - 1] & 1 == 1);
        match stop {
            Some(s) if s > 0 => self.change(i, self.shining(i, ROUND[s - 1])),
            _ => self.change(i, self.st[i] & !7),
        }
    }

    /// Shine lantern `i` that way, or cross the way off (or allow it again).
    fn pull(&self, i: usize, way: u8, cross: bool) -> Act<BeamMove> {
        if !self.lamp[i] || free_ways(self.w, self.h, &self.lamp, i) >> way & 1 == 0 {
            return Act::None;
        }
        if !cross {
            return self.change(i, self.shining(i, way));
        }
        let shines = self.way(i) == Some(way as usize);
        let kept = if shines { self.st[i] & !7 } else { self.st[i] };
        self.change(i, kept ^ 1 << (CROSS + way))
    }
}

/// The rows and columns: first cell, step and length.
fn lines(w: usize, h: usize) -> impl Iterator<Item = (usize, usize, usize)> {
    (0..h).map(move |y| (y * w, 1, w)).chain((0..w).map(move |x| (x, w, h)))
}

impl Rules for BeamGame {
    type Move = BeamMove;

    /// The ways crossed off a lantern are notes in the same red.
    fn is_mistake(&self, [x0, y0, x1, y1]: [f32; 4]) -> bool {
        let cell = cell_at((x0 + x1) / 2.0, (y0 + y1) / 2.0, self.w, self.h);
        cell.is_none_or(|i| self.st[i] >> CROSS & 15 == 0 || self.faces(i))
    }

    /// Two lanterns that face each other.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let i = y * self.w + x;
        if x >= self.w || y >= self.h || !self.faces(i) {
            return Vec::new();
        }
        let other = self.way(i).and_then(|way| sight(self.w, self.h, &self.lamp, i, way));
        other.map(|(j, _)| (j % self.w, j / self.w)).into_iter().collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<BeamMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                // What it does shows when it is let go or leaves the cell.
                self.press = cell.filter(|&i| self.lamp[i] && button != Button::Middle).map(|cell| Press {
                    cell,
                    button,
                    pulled: None,
                });
                Act::None.or_redraw(hidden)
            }
            Input::Drag { x, y, .. } => {
                let Some(press) = &mut self.press else { return Act::None };
                let (cell, cross) = (press.cell, press.button == Button::Right);
                let dx = x - (cell % self.w) as f32 - 0.5;
                let dy = y - (cell / self.w) as f32 - 0.5;
                if dx.abs().max(dy.abs()) <= 0.5 {
                    return Act::None;
                }
                let way = if dx.abs() > dy.abs() { (dx > 0.0) as u8 } else { 2 + (dy > 0.0) as u8 };
                if press.pulled == Some(way) {
                    return Act::None;
                }
                press.pulled = Some(way);
                self.pull(cell, way, cross)
            }
            Input::Up { .. } => match self.press.take() {
                Some(Press { cell, button, pulled: None }) => self.click(cell, button),
                _ => Act::None,
            },
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => {
                    let Some(i) = self.cursor.cell() else { return Act::None };
                    if code == key::BACKSPACE {
                        return self.change(i, 0);
                    }
                    let Some(letter) = char::from_u32(code) else { return Act::None };
                    match "adws".find(letter.to_ascii_lowercase()) {
                        Some(way) => self.pull(i, way as u8, letter.is_ascii_uppercase()),
                        None => Act::None,
                    }
                }
            },
        }
    }

    fn label(&self, mv: &BeamMove) -> Option<String> {
        const NAMES: [&str; 4] = ["left", "right", "up", "down"];
        let BeamMove::Set(i, new) = *mv else { return None };
        let i = i as usize;
        let old = self.st[i];
        let crossed = (old ^ new) >> CROSS;
        let one = if crossed.is_power_of_two() { crossed.trailing_zeros() as usize } else { 4 };
        let what = if one < 4 && new >> CROSS & crossed != 0 {
            format!("not {}", NAMES[one])
        } else if (old ^ new) & 7 != 0 && new & 7 != 0 {
            NAMES[(new & 7) as usize - 1].into()
        } else if one < 4 && (old ^ new) & 7 == 0 {
            format!("maybe {}", NAMES[one])
        } else {
            "cleared".into()
        };
        Some(format!("r{}c{} {what}", i / self.w + 1, i % self.w + 1))
    }

    fn apply(&mut self, mv: BeamMove) -> BeamMove {
        match mv {
            BeamMove::Set(i, new) => {
                let old = self.st[i as usize];
                let from = self.way(i as usize);
                self.set(i as usize, new);
                let to = self.way(i as usize);
                // Only from one way to another: an open lantern points nowhere.
                self.turned = from.filter(|&f| to.is_some_and(|to| to != f)).map(|f| (i as usize, f));
                BeamMove::Set(i, old)
            }
            BeamMove::Many(list) => {
                self.turned = None;
                // Many at once: turn them all, then look at every number once.
                let bulk = list.len() > self.st.len() / 64;
                let mut back = Vec::with_capacity(list.len());
                for &(i, new) in &list {
                    back.push((i, self.st[i as usize]));
                    if bulk {
                        self.put(i as usize, new);
                    } else {
                        self.set(i as usize, new);
                    }
                }
                if bulk {
                    (0..self.st.len()).for_each(|i| self.judge(i));
                }
                BeamMove::Many(back)
            }
        }
    }

    fn solved(&self) -> bool {
        self.open == 0 && self.wrong == 0 && self.facing == 0
    }

    fn solve_move(&self) -> BeamMove {
        let wrong = (0..self.st.len()).filter(|&i| self.lamp[i] && self.way(i) != Some(self.sol[i] as usize));
        BeamMove::Many(wrong.map(|i| (i as u32, self.shining(i, self.sol[i]))).collect())
    }

    fn solve_steps(&self) -> Option<Vec<BeamMove>> {
        let BeamMove::Many(list) = self.solve_move() else { return None };
        Some(crate::game::pieces(list).into_iter().map(BeamMove::Many).collect())
    }

    fn status(&self) -> String {
        if self.solved() {
            return "Solved.".into();
        }
        let some = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let mut out = format!("{} to turn", some(self.open, "lantern"));
        if self.wrong > 0 {
            out += &format!(", {} wrong", some(self.wrong, "number"));
        }
        if self.facing > 0 {
            out += &format!(", {} facing each other", some(self.facing, "pair"));
        }
        out + "."
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 1.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.turned.is_some() { TURN_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        self.paint(v, t, c, done);
    }
}

impl BeamGame {
    /// The board with the last lantern turned `done` of the way. Beams and
    /// numbers are those after the move.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let beam = tint(PALETTE[3], t.cell, 48, 100);
        let plain = s > 1 || v.scale < 9.0;
        // Stronger than a given cell elsewhere: nothing else marks such a lantern.
        let given = tint(t.ink_soft, t.cell, 40, 100);
        let fill = |i: usize| match () {
            _ if plain && self.lamp[i] => t.ink_soft,
            _ if plain && self.lit[i] != 0 => beam,
            _ if self.lamp[i] && self.fixed(i) => given,
            _ => t.cell,
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let (start, colour) = (x, fill(y * w + x));
                x += s;
                while x < x1 && fill(y * w + x) == colour {
                    x += s;
                }
                let (width, height) = (x.min(w) - start, s.min(h - y));
                c.rect(start as f32, y as f32, width as f32, height as f32, colour);
            }
        }
        if plain {
            if s > 1 {
                c.frame(t, w, h);
            } else {
                c.grid(v, t, w, h, 0, 0);
            }
            self.cursor.draw(v, t, c);
            return;
        }
        self.beams(v, beam, c);
        c.grid(v, t, w, h, 0, 0);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if self.lamp[i] {
                    self.lantern(t, c, i, self.short(i, done));
                } else if self.fixed(i) {
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let ink = match self.mark[i] {
                        Mark::Wrong => {
                            c.disc(fx, fy, 0.36, t.err_bg);
                            t.err
                        }
                        Mark::Met if self.lit[i] != 0 => tint(PALETTE[3], t.ink, 45, 100),
                        Mark::Met => t.ink_soft,
                        Mark::Open => t.ink,
                    };
                    c.num(fx, fy, 0.56, ink, self.num[i] as u64);
                }
            }
        }
        self.cursor.draw(v, t, c);
    }

    /// How far lantern `i` still is from where it points, `done` of its turn
    /// made: an angle, clockwise, the shorter way round.
    fn short(&self, i: usize, done: f32) -> f32 {
        let quarter = |way: usize| [2, 0, 3, 1][way]; // clockwise from right
        match (self.turned, self.way(i)) {
            (Some((j, from)), Some(to)) if j == i => {
                let turn: i32 = (quarter(to) - quarter(from) + 5) % 4 - 1; // -1..=2
                -(turn as f32) * (1.0 - done) * std::f32::consts::FRAC_PI_2
            }
            _ => 0.0,
        }
    }

    /// The beams in view, each run of lit cells in one piece, from the middle
    /// of its lantern.
    fn beams(&self, v: &View, colour: u32, c: &mut Canvas) {
        const WIDTH: f32 = 0.44;
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, _) = v.cells(w, h);
        let edge = 0.5 - WIDTH / 2.0;
        // How much of cell `i` is lit along the axis of `way` and the next:
        // from and to.
        let part = |i: usize, way: usize| match self.way(i) {
            Some(to) if to == way => Some((0.0, 0.5)),
            Some(to) if to == way + 1 => Some((0.5, 1.0)),
            _ => (self.lit[i] >> way & 3 != 0).then_some((0.0, 1.0)),
        };
        let mut run = |way: usize, from: usize, to: usize, at: &dyn Fn(usize) -> usize, across: usize| {
            let mut open: Option<(f32, f32)> = None;
            for k in from..=to {
                let next = if k < to { part(at(k), way) } else { None }.map(|(a, b)| (k as f32 + a, k as f32 + b));
                open = match (open, next) {
                    (Some((a, b)), Some((c, d))) if b == c => Some((a, d)),
                    (done, next) => {
                        if let Some((a, b)) = done {
                            let side = across as f32 + edge;
                            match way {
                                0 => c.rect(a, side, b - a, WIDTH, colour),
                                _ => c.rect(side, a, WIDTH, b - a, colour),
                            }
                        }
                        next
                    }
                };
            }
        };
        (y0..y1).for_each(|y| run(0, x0, x1, &|x| y * w + x, y));
        (x0..x1).for_each(|x| run(2, y0, y1, &|y| y * w + x, x));
    }

    fn lantern(&self, t: &Theme, c: &mut Canvas, i: usize, short: f32) {
        let (x, y) = ((i % self.w) as f32 + 0.5, (i / self.w) as f32 + 0.5);
        // A point `a` towards `way` from the middle and `b` to its side.
        let at = |way: usize, a: f32, b: f32| match way {
            0 => (x - a, y + b),
            1 => (x + a, y + b),
            2 => (x + b, y - a),
            _ => (x + b, y + a),
        };
        for way in (0..4).filter(|way| self.st[i] >> (CROSS + way) & 1 == 1) {
            let ((ax, ay), (bx, by)) = (at(way as usize, 0.33, -0.15), at(way as usize, 0.33, 0.15));
            c.line(ax, ay, bx, by, 0.06, t.err);
        }
        let Some(way) = self.way(i) else {
            c.disc(x, y, 0.27, t.ink_soft);
            c.disc(x, y, 0.18, t.cell);
            return;
        };
        let body = if self.faces(i) { t.err } else { t.ink };
        let turned = |(px, py): (f32, f32)| {
            if short == 0.0 {
                return (px, py);
            }
            let ((sin, cos), dx, dy) = (short.sin_cos(), px - x, py - y);
            (x + dx * cos - dy * sin, y + dx * sin + dy * cos)
        };
        let [tip, a, b] = [at(way, -0.1, 0.0), at(way, 0.4, -0.3), at(way, 0.4, 0.3)].map(turned);
        c.tri(tip, a, b, body);
        c.disc(x, y, 0.25, body);
        c.disc(x, y, 0.1, PALETTE[3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::work::{counted, within};
    use crate::{generate, load};

    const NORMAL: i64 = 1;

    fn parsed(params: &str, seed: &str) -> (Vec<u8>, BeamGame) {
        let d = generate("beamsums", params, seed).unwrap();
        let g = BeamGame::parse(&d).unwrap();
        (d, g)
    }

    fn lanterns(g: &BeamGame) -> Vec<usize> {
        (0..g.w * g.h).filter(|&i| g.lamp[i]).collect()
    }

    /// Follow the beam of every lantern as the player reads the rules, on its
    /// own code: the sums, or `None` if one lights nothing or two shine at
    /// each other.
    fn by_the_rules(g: &BeamGame, way: &[u8]) -> Option<Vec<usize>> {
        let mut sums = vec![0; g.w * g.h];
        let step = |way: u8| [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)][way as usize];
        for i in lanterns(g) {
            let (dx, dy) = step(way[i]);
            let (mut x, mut y, mut far) = ((i % g.w) as i32, (i / g.w) as i32, 0);
            loop {
                (x, y, far) = (x + dx, y + dy, far + 1);
                let inside = (0..g.w as i32).contains(&x) && (0..g.h as i32).contains(&y);
                let c = (y * g.w as i32 + x) as usize;
                if !inside || g.lamp[c] {
                    let back = inside && step(way[c]) == (-dx, -dy);
                    if far == 1 || back {
                        return None;
                    }
                    break;
                }
                sums[c] += far;
            }
        }
        Some(sums)
    }

    /// Boards that agree with every clue, by trying every way of every lantern.
    fn count_answers(g: &BeamGame) -> usize {
        let open: Vec<usize> = lanterns(g).into_iter().filter(|&i| !g.fixed(i)).collect();
        assert!(open.len() <= 10, "too many to try");
        let mut way = g.sol.clone();
        (0..1u32 << (2 * open.len()))
            .filter(|bits| {
                open.iter().enumerate().for_each(|(k, &i)| way[i] = (bits >> (2 * k) & 3) as u8);
                by_the_rules(g, &way).is_some_and(|sums| {
                    (0..sums.len()).all(|c| g.lamp[c] || !g.fixed(c) || sums[c] == g.num[c] as usize)
                })
            })
            .count()
    }

    #[test]
    fn small_boards_have_exactly_one_answer() {
        for (size, seeds) in [("w=4,h=4", 12), ("w=5,h=5", 12), ("w=7,h=4", 6), ("w=4,h=7", 6), ("w=6,h=6", 2)] {
            for diff in ["easy", "normal", "hard"] {
                for seed in 0..seeds {
                    let (_, g) = parsed(&format!("{size},diff={diff}"), &format!("s{seed}"));
                    assert_eq!(count_answers(&g), 1, "{size} {diff} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn boards_keep_the_rules() {
        for (params, seed) in [("w=9,h=7", "a"), ("w=40,h=25,diff=normal", "b"), ("w=4,h=60", "c"), ("w=99,h=80", "d")]
        {
            let (_, g) = parsed(params, seed);
            let sums = by_the_rules(&g, &g.sol).expect("a board that keeps the rules");
            let numbers: Vec<usize> = (0..g.w * g.h).filter(|&c| !g.lamp[c] && g.fixed(c)).collect();
            assert!(numbers.iter().all(|&c| sums[c] == g.num[c] as usize && sums[c] <= 2 * REACH), "{params}");
            assert!(numbers.len() * 10 > sums.len() && numbers.len() * 10 < 3 * sums.len(), "{params}");
            let given = lanterns(&g).iter().filter(|&&i| g.fixed(i)).count();
            assert!(given * 20 <= lanterns(&g).len() + 20, "{params}: {given} given");
        }
    }

    /// What one number says is all it says: the same as trying every way of
    /// the lanterns it sees.
    #[test]
    fn one_number_is_worked_out_completely() {
        let mut rng = Rng::new(5);
        let (mut impossible, mut told) = (0, 0);
        for _ in 0..3000 {
            let (can, must) = (rng.below(16) as u8, rng.below(16) as u8);
            let far = [0; 4].map(|_: u8| 1 + rng.below(6) as u8);
            let n = rng.below(10) as u8;
            let fits: Vec<[bool; 4]> = (0..16u8)
                .map(|set| [0, 1, 2, 3].map(|k| set >> k & 1 == 1))
                .filter(|on| !(on[0] && on[1]) && !(on[2] && on[3]))
                .filter(|on| (0..4).all(|k| (can >> k & 1 == 1 || !on[k]) && (must >> k & 1 == 0 || on[k])))
                .filter(|on| (0..4).map(|k| if on[k] { far[k] } else { 0 }).sum::<u8>() == n)
                .collect();
            match reach(can, must, far, n) {
                None => {
                    assert!(fits.is_empty());
                    impossible += 1;
                }
                Some((all, some)) => {
                    assert!(!fits.is_empty());
                    for k in 0..4 {
                        assert_eq!(all >> k & 1 == 1, fits.iter().all(|on| on[k]));
                        assert_eq!(some >> k & 1 == 1, fits.iter().any(|on| on[k]));
                    }
                    told += 1;
                }
            }
        }
        assert!(impossible > 100 && told > 100, "{impossible} {told}");
    }

    fn solved_at(g: &BeamGame, level: i64) -> bool {
        let shown: Vec<bool> = (0..g.w * g.h).map(|i| g.fixed(i)).collect();
        solves(g.w, g.h, level, &g.lamp, &g.sol, &shown)
    }

    #[test]
    fn levels_need_what_they_say() {
        for (side, seed) in [8, 9, 10, 12, 20].into_iter().flat_map(|side| [(side, 0), (side, 1), (side, 2)]) {
            let board = |diff: &str| parsed(&format!("w={side},h={side},diff={diff}"), &format!("level{seed}")).1;
            assert!(solved_at(&board("easy"), EASY));
            let normal = board("normal");
            assert!(!solved_at(&normal, EASY) && solved_at(&normal, NORMAL), "{side} {seed}");
            let hard = board("hard");
            assert!(!solved_at(&hard, NORMAL) && solved_at(&hard, HARD), "{side} {seed}");
        }
    }

    /// On a small board no clue can go.
    #[test]
    fn nothing_shown_is_idle() {
        for seed in ["p", "q", "r"] {
            let (_, g) = parsed("w=8,h=8,diff=easy", seed);
            let shown: Vec<bool> = (0..64).map(|i| g.fixed(i)).collect();
            for i in (0..64).filter(|&i| shown[i]) {
                let mut less = shown.clone();
                less[i] = false;
                assert!(!solves(8, 8, EASY, &g.lamp, &g.sol, &less), "{seed}: cell {i}");
            }
        }
    }

    #[test]
    fn generating_grows_with_the_board() {
        let (_, work) = counted(|| generate("beamsums", "w=600,h=600,diff=easy", "work").unwrap());
        within(work, 60, 360_000);
    }

    fn drag(game: &mut dyn Game, w: usize, i: usize, way: u8, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let (dx, dy) = [(-1.0, 0.1), (1.0, -0.2), (0.3, -1.0), (0.0, 1.0)][way as usize];
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Drag { x: x + dx / 4.0, y: y + dy / 4.0, button });
        game.input(&Input::Drag { x: x + dx, y: y + dy, button });
        game.input(&Input::Up { x: x + dx, y: y + dy, button });
    }

    fn click(game: &mut dyn Game, w: usize, i: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn the_answer_wins_and_a_wrong_way_does_not() {
        for (params, seed) in [("w=6,h=5", "a"), ("w=12,h=12,diff=hard", "b"), ("w=60,h=40,diff=normal", "c")] {
            let (d, g) = parsed(params, seed);
            let mut game = load("beamsums", &d).unwrap();
            let open: Vec<usize> = lanterns(&g).into_iter().filter(|&i| !g.fixed(i)).collect();
            for &i in &open {
                assert!(!game.solved(), "{params}: solved early");
                drag(&mut *game, g.w, i, g.sol[i], Button::Left);
            }
            assert!(game.solved(), "{params}: {}", game.status());
            assert_eq!(game.status(), "Solved.");
            for &i in &open {
                click(&mut *game, g.w, i, Button::Left);
                assert!(!game.solved(), "{params}: {}", game.status());
                assert!(game.undo() && game.solved());
            }
        }
    }

    #[test]
    fn clicks_go_through_the_ways_and_skip_those_crossed_off() {
        let (_, mut g) = parsed("w=12,h=12", "clicks");
        let free = |g: &BeamGame, i: usize| free_ways(g.w, g.h, &g.lamp, i);
        let i = lanterns(&g).into_iter().find(|&i| !g.fixed(i) && free(&g, i) == 15).unwrap();
        let play = |g: &mut BeamGame, act: Act<BeamMove>| {
            let Act::Move(mv) = act else { panic!("no move") };
            let label = g.label(&mv).unwrap();
            g.apply(mv);
            (g.way(i), label.split_once(' ').unwrap().1.to_string())
        };
        for (way, label) in
            [(Some(2), "up"), (Some(1), "right"), (Some(3), "down"), (Some(0), "left"), (None, "cleared")]
        {
            let act = g.click(i, Button::Left);
            assert_eq!(play(&mut g, act), (way, label.into()));
        }
        let act = g.click(i, Button::Right);
        assert_eq!(play(&mut g, act), (Some(0), "left".into()));
        // Crossing off the way it shines takes the beam away.
        let act = g.pull(i, 0, true);
        assert_eq!(play(&mut g, act), (None, "not left".into()));
        let act = g.pull(i, 2, true);
        assert_eq!(play(&mut g, act), (None, "not up".into()));
        let act = g.click(i, Button::Left);
        assert_eq!(play(&mut g, act), (Some(1), "right".into()));
        let act = g.pull(i, 2, true);
        assert_eq!(play(&mut g, act), (Some(1), "maybe up".into()));
        // Shining a way that is crossed off allows it.
        let act = g.pull(i, 0, false);
        assert_eq!(play(&mut g, act), (Some(0), "left".into()));
        assert_eq!(g.st[i] >> CROSS, 0);
    }

    #[test]
    fn two_lanterns_at_each_other_are_a_mistake() {
        let (d, g) = parsed("w=12,h=12", "face");
        let (i, j) = lanterns(&g)
            .into_iter()
            .filter(|&i| !g.fixed(i) && free_ways(g.w, g.h, &g.lamp, i) & 2 != 0)
            .find_map(|i| sight(g.w, g.h, &g.lamp, i, 1).map(|(j, _)| (i, j)).filter(|&(_, j)| !g.fixed(j)))
            .unwrap();
        let mut game = load("beamsums", &d).unwrap();
        drag(&mut *game, g.w, i, 1, Button::Left);
        assert!(!game.status().contains("facing"));
        drag(&mut *game, g.w, j, 0, Button::Left);
        assert!(game.status().contains("1 pair facing each other"), "{}", game.status());
        assert!(game.undo() && !game.status().contains("facing"));
    }

    /// The marks, beams and counts kept while playing are those of a fresh look.
    #[test]
    fn marks_are_kept_right() {
        let (_, mut g) = parsed("w=14,h=11,diff=normal", "marks");
        let mut rng = Rng::new(3);
        let open: Vec<usize> = lanterns(&g).into_iter().filter(|&i| !g.fixed(i)).collect();
        for step in 0..3000 {
            let i = open[rng.below(open.len())];
            let way = if rng.below(3) > 0 { g.sol[i] } else { rng.bit(free_ways(14, 11, &g.lamp, i) as u64) as u8 };
            let new = if rng.below(5) == 0 { 0 } else { way + 1 };
            g.apply(BeamMove::Set(i as u32, new));
            if step % 20 == 0 {
                let (marks, wrong) = (g.mark.clone(), g.wrong);
                (0..g.st.len()).for_each(|i| g.judge(i));
                assert!(marks == g.mark && wrong == g.wrong, "step {step}");
                let all = lanterns(&g);
                assert_eq!(g.open, all.iter().filter(|&&i| g.way(i).is_none()).count());
                assert_eq!(2 * g.facing, all.iter().filter(|&&i| g.faces(i)).count());
                for c in (0..g.st.len()).filter(|&c| !g.lamp[c]) {
                    let shines =
                        |way: usize| sight(14, 11, &g.lamp, c, way).is_some_and(|(j, _)| g.way(j) == Some(way ^ 1));
                    assert_eq!(g.lit[c], (0..4).map(|way| (shines(way) as u8) << way).sum::<u8>());
                }
            }
        }
        let all = g.solve_move();
        g.apply(all);
        assert!(g.solved() && (0..g.st.len()).all(|i| g.lamp[i] || !g.fixed(i) || g.mark[i] == Mark::Met));
    }

    #[test]
    fn a_turn_from_way_to_way_is_animated() {
        let (_, mut g) = parsed("w=8,h=8", "turn");
        let i = lanterns(&g).into_iter().find(|&i| !g.fixed(i)).unwrap();
        let free = free_ways(g.w, g.h, &g.lamp, i);
        let ways: Vec<u8> = ROUND.into_iter().filter(|&w| free >> w & 1 == 1).collect();
        g.apply(BeamMove::Set(i as u32, ways[0] + 1));
        assert_eq!(g.anim_ms(), 0, "an open lantern points nowhere");
        g.apply(BeamMove::Set(i as u32, ways[1] + 1));
        assert_eq!(g.anim_ms(), TURN_MS);
        let (half, end) = (g.short(i, 0.5), g.short(i, 1.0));
        assert!(half != 0.0 && half.abs() <= std::f32::consts::FRAC_PI_2 && end == 0.0);
        g.apply(BeamMove::Set(i as u32, (ways[1] + 1) | 1 << (CROSS + ways[0])));
        assert_eq!(g.anim_ms(), 0, "crossing off turns nothing");
    }

    #[test]
    fn a_small_board_is_not_called_hard() {
        assert_eq!([level(4, 4, HARD), level(5, 5, HARD), level(4, 4, EASY)], [1, HARD, EASY]);
    }

    #[test]
    fn keys_alone_win() {
        let (d, g) = parsed("w=7,h=6,diff=normal", "keys");
        for letters in [false, true] {
            let mut game = load("beamsums", &d).unwrap();
            game.input(&Input::Key(key::RIGHT));
            let mut at = 0;
            for i in lanterns(&g).into_iter().filter(|&i| !g.fixed(i)) {
                assert!(!game.solved());
                if letters {
                    press_at(&mut *game, g.w, &mut at, i, b"adws"[g.sol[i] as usize] as u32);
                    continue;
                }
                let free = free_ways(g.w, g.h, &g.lamp, i);
                for way in ROUND.into_iter().filter(|way| free >> way & 1 == 1) {
                    press_at(&mut *game, g.w, &mut at, i, key::ENTER);
                    if way == g.sol[i] {
                        break;
                    }
                }
            }
            assert!(game.solved(), "{}", game.status());
        }
    }

    #[test]
    fn a_board_against_the_rules_is_an_error() {
        let board = |lamps: &[usize], ways: &[u8]| {
            let mut out = Writer::new();
            out.var(12);
            out.var(4);
            out.bytes(&pack((0..48).map(|i| lamps.contains(&i))));
            out.bytes(&pack((0..48).map(|_| false)));
            out.bytes(&pack(ways.iter().flat_map(|way| [way & 1 == 1, way & 2 == 2])));
            BeamGame::parse(&out.0).err()
        };
        // One lantern in the middle of every row, all shining right.
        assert_eq!(board(&[5, 17, 29, 41], &[1, 1, 1, 1]), None);
        assert_eq!(board(&[5, 17, 29], &[1, 1, 1]), Some("a beam is too long".into()));
        assert_eq!(board(&[5, 17, 29, 41], &[2, 1, 1, 1]), Some("a lantern lights nothing".into()));
        assert_eq!(board(&[2, 5, 17, 29, 41], &[1, 0, 1, 1, 1]), Some("two lanterns shine at each other".into()));
    }

    #[test]
    #[ignore = "how many clues boards have; run with --release -- --ignored --nocapture"]
    fn what_boards_are_like() {
        for side in [6, 8, 10, 15, 30, 100] {
            for diff in ["easy", "normal", "hard"] {
                let rounds = if side < 30 { 20 } else { 1 };
                let (mut all, mut given, mut numbers, mut noughts) = (0, 0, 0, 0);
                let mut solved = [0; 3];
                let t = std::time::Instant::now();
                let boards: Vec<BeamGame> =
                    (0..rounds).map(|s| parsed(&format!("w={side},h={side},diff={diff}"), &format!("{s}")).1).collect();
                let each = t.elapsed() / rounds;
                for g in &boards {
                    for i in (0..side * side).filter(|&i| g.fixed(i)) {
                        given += g.lamp[i] as usize;
                        numbers += !g.lamp[i] as usize;
                        noughts += (!g.lamp[i] && g.num[i] == 0) as usize;
                    }
                    all += lanterns(g).len();
                    (0..3).for_each(|level| solved[level] += solved_at(g, level as i64) as usize);
                }
                let cells = side * side * rounds as usize;
                println!(
                    "{side} {diff}: lanterns {}%, given {given} of {all}, numbers {}%, noughts {noughts}, solved at each \
                     level {solved:?} of {rounds}, {each:?} each",
                    all * 100 / cells,
                    numbers * 100 / cells
                );
            }
        }
    }
}
