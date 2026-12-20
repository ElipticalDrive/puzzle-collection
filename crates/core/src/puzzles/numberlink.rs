//! Numberlink: join each pair of equal numbers with a path through
//! neighbouring cells; paths never share a cell, and with `fill` on they
//! use every cell.
//!
//! Generation:
//! 1. [`Cover`]: the board is cut into straight runs of three or more cells
//!    and shaken by local moves at path ends (take over a neighbour's end,
//!    cut a neighbour and join one part, join two paths). Every move keeps a
//!    covering by paths of at least three cells that never touch themselves,
//!    and costs at most the length of the paths involved.
//! 2. On boards [`provable`] allows, [`Solver`] counts the coverings that fit the
//!    numbers with a row-by-row dynamic program. While it finds a rival, a
//!    path is split at a step the rival does not take. A split only ever
//!    removes solutions (gluing the halves gives a solution of the board
//!    before), so this ends with one solution or with nothing left to split.
//!    Then paths are joined again wherever the answer stays unique.
//! 3. Above that any valid answer wins.

use crate::draw::tint;
use crate::game::{cell_at, key};
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct Numberlink;

const MAX_SIDE: usize = 2000;
/// Boards up to this many cells, and [`PROVEN_SIDE`] on the shorter side,
/// have exactly one full covering.
const PROVEN_CELLS: usize = 360;
const PROVEN_SIDE: usize = 15;
/// The solver gives up on a board needing more states than this in one cell.
const STATE_LIMIT: usize = 30_000;
/// Solver states spent looking for a board with fewer pairs.
const WORK: usize = 500_000;
/// Solver states after which no more paths are joined again.
const REJOIN_WORK: usize = 30_000_000;
/// Shortest path, in cells.
const SHORTEST: usize = 3;
/// Moves tried per cell when shaking a covering.
const PASSES: usize = 24;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7),
    ParamSpec::choice("fill", "Fill every cell", &["on", "off"], 0),
];

/// Links are bit masks of directions: right, down, left, up.
const RIGHT: u8 = 1;
const DOWN: u8 = 2;

fn opposite(d: usize) -> usize {
    (d + 2) % 4
}

/// The cell one step from `c` in direction `d`.
fn step(w: usize, h: usize, c: usize, d: usize) -> Option<usize> {
    match d {
        0 if c % w + 1 < w => Some(c + 1),
        1 if c / w + 1 < h => Some(c + w),
        2 if !c.is_multiple_of(w) => Some(c - 1),
        3 if c >= w => Some(c - w),
        _ => None,
    }
}

/// The cell a link of `c` leads to; the link must exist.
fn along(w: usize, c: usize, d: usize) -> usize {
    match d {
        0 => c + 1,
        1 => c + w,
        2 => c - 1,
        _ => c - w,
    }
}

/// The first cell linked to `c` (by `links`) that is not `prev`.
fn follow(w: usize, links: u8, c: usize, prev: usize) -> Option<usize> {
    (0..4).filter(|d| links >> d & 1 == 1).map(|d| along(w, c, d)).find(|&n| n != prev)
}

fn provable(w: usize, h: usize) -> bool {
    w * h <= PROVEN_CELLS && w.min(h) <= PROVEN_SIDE
}

impl Puzzle for Numberlink {
    fn id(&self) -> &'static str {
        "numberlink"
    }
    fn name(&self) -> &'static str {
        "Numberlink"
    }
    fn blurb(&self) -> &'static str {
        "Join each pair of equal numbers with a path; paths never cross or share a cell."
    }
    fn help(&self) -> &'static str {
        "Drag from a number, or from the end of a path you have begun, through neighbouring cells to draw its \
         path. Dragging back along the path shortens it; dragging through another path cuts that one. Right-click \
         a path to clear it. With 'Fill every cell' on, the paths must also use the whole board; boards of up to \
         360 cells whose shorter side is at most 15 then have exactly one solution. On larger boards, and with \
         it off, any paths that join all the pairs (and fill the board, if that is on) win. Keys: the arrows move a \
         frame; Enter picks up the path at the framed number or cell, the arrows then draw it on or take it back, \
         and Enter puts it down (joining the pair does too); X clears the path under the frame."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5,fill=on"),
            ("7×7", "w=7,h=7,fill=on"),
            ("7×7, cells may stay empty", "w=7,h=7,fill=off"),
            ("9×9", "w=9,h=9,fill=on"),
            ("12×12", "w=12,h=12,fill=on"),
            ("20×15", "w=20,h=15,fill=on"),
            ("40×30", "w=40,h=30,fill=on"),
            ("200×150", "w=200,h=150,fill=on"),
            ("1000×700", "w=1000,h=700,fill=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let cover = if provable(w, h) { proven(w, h, rng) } else { Cover::shaken(w, h, rng) };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.u8(p.get("fill") as u8);
        // Two bits per cell: the path goes on to the right, and downwards.
        // That gives the path of every cell and the endpoints.
        for four in cover.links.chunks(4) {
            out.u8(four.iter().enumerate().fold(0, |b, (k, l)| b | (l & (RIGHT | DOWN)) << (2 * k)));
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn parse(desc: &[u8]) -> Result<LinkGame, String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let fill = r.range(0, 1)? == 0;
    let n = w * h;
    let bits = r.take(n.div_ceil(4))?;
    let mut links = vec![0u8; n];
    for c in 0..n {
        for d in 0..2 {
            if bits[c / 4] >> (2 * (c % 4) + d) & 1 == 1 {
                let to = step(w, h, c, d).ok_or_else(bad)?;
                links[c] |= 1 << d;
                links[to] |= 1 << opposite(d);
            }
        }
    }
    // Every cell lies on a path with two ends; pairs are numbered by the
    // first end in reading order.
    let mut sol = vec![0u32; n];
    let mut ends = Vec::new();
    for c in 0..n {
        match links[c].count_ones() {
            1 if sol[c] == 0 => {
                let own = (ends.len() as u32 + 1) << OWN;
                let (mut prev, mut at) = (usize::MAX, c);
                loop {
                    if links[at].count_ones() > 2 {
                        return Err(bad());
                    }
                    sol[at] = own | links[at] as u32;
                    let Some(next) = follow(w, links[at], at, prev) else { break };
                    (prev, at) = (at, next);
                }
                sol[c] |= JOINED;
                ends.push([c as u32, at as u32]);
            }
            1 | 2 => {}
            _ => return Err(bad()),
        }
    }
    // What no walk reached is a loop.
    if sol.contains(&0) {
        return Err(bad());
    }
    let mut state = vec![0u32; n];
    for (k, e) in ends.iter().enumerate() {
        for &c in e {
            state[c as usize] = (k as u32 + 1) << OWN;
        }
    }
    Ok(LinkGame {
        w,
        h,
        fill,
        ends,
        sol,
        state,
        joined: 0,
        used: 0,
        stroke: None,
        cursor: Cursor::new(w, h),
        held: None,
        log: Vec::new(),
    })
}

// ------------------------------------------------------------ the covering

/// A covering of the board by paths of at least [`SHORTEST`] cells in which
/// no path touches itself side by side.
#[derive(Clone)]
struct Cover {
    w: usize,
    h: usize,
    links: Vec<u8>,
    /// The path of each cell, and the length of each path (0: unused id).
    id: Vec<u32>,
    len: Vec<u32>,
    longest: usize,
    /// Cells of the path piece being examined.
    piece: Vec<u32>,
}

impl Cover {
    /// Straight runs of random length along the rows, or along the columns.
    fn runs(w: usize, h: usize, rng: &mut Rng) -> Cover {
        let n = w * h;
        let longest = (w + h + 2).clamp(8, 36);
        let mut c = Cover { w, h, links: vec![0; n], id: vec![0; n], len: Vec::new(), longest, piece: Vec::new() };
        let across = rng.below(2) == 0;
        let (lines, side, unit, jump, d) = if across { (h, w, 1, w, 0) } else { (w, h, w, 1, 1) };
        for line in 0..lines {
            let mut at = 0;
            while at < side {
                let left = side - at;
                let mut run = SHORTEST + rng.below(4);
                if left < run + SHORTEST {
                    run = left.min(longest);
                }
                for k in at..at + run {
                    let cell = line * jump + k * unit;
                    c.id[cell] = c.len.len() as u32;
                    if k + 1 < at + run {
                        c.links[cell] |= 1 << d;
                        c.links[cell + unit] |= 1 << opposite(d);
                    }
                }
                c.len.push(run as u32);
                at += run;
            }
        }
        c
    }

    fn shaken(w: usize, h: usize, rng: &mut Rng) -> Cover {
        let mut c = Cover::runs(w, h, rng);
        for _ in 0..w * h * PASSES {
            c.jiggle(rng);
        }
        c
    }

    fn pairs(&self) -> usize {
        self.len.iter().filter(|l| **l > 0).count()
    }

    fn is_end(&self, c: usize) -> bool {
        self.links[c].count_ones() == 1
    }

    fn link(&mut self, a: usize, b: usize, d: usize) {
        self.links[a] ^= 1 << d;
        self.links[b] ^= 1 << opposite(d);
    }

    /// Collect into `piece` the cells from `c` on, walking away from `prev`.
    fn walk(&mut self, c: usize, prev: usize) {
        self.piece.clear();
        let (mut prev, mut at) = (prev, c);
        loop {
            self.piece.push(at as u32);
            let Some(next) = follow(self.w, self.links[at], at, prev) else { break };
            (prev, at) = (at, next);
        }
    }

    /// Whether `piece`, joined to path `a` by the step from `e` to the
    /// piece's cell `c`, would touch `a` anywhere else.
    fn touches(&self, a: u32, e: usize, c: usize) -> bool {
        self.piece.iter().any(|&p| {
            (0..4).any(|d| {
                step(self.w, self.h, p as usize, d).is_some_and(|n| self.id[n] == a && (p as usize, n) != (c, e))
            })
        })
    }

    /// Move `piece` from path `b` to path `a`.
    fn hand_over(&mut self, a: u32, b: u32) {
        for &p in &self.piece {
            self.id[p as usize] = a;
        }
        self.len[a as usize] += self.piece.len() as u32;
        self.len[b as usize] -= self.piece.len() as u32;
    }

    /// One random move at a random cell, if it is the end of a path.
    fn jiggle(&mut self, rng: &mut Rng) {
        let e = rng.below(self.w * self.h);
        if !self.is_end(e) {
            return;
        }
        let d = rng.below(4);
        let Some(c) = step(self.w, self.h, e, d) else { return };
        let (a, b) = (self.id[e], self.id[c]);
        if a == b {
            return;
        }
        let (la, lb) = (self.len[a as usize] as usize, self.len[b as usize] as usize);
        if self.is_end(c) && la + lb <= self.longest && self.join(e, c, d) {
            return;
        }
        // Take `c` and what hangs on one side of it; the other side stays.
        let mut sides = [0; 2];
        let mut m = 0;
        for s in (0..4).filter(|s| self.links[c] >> s & 1 == 1) {
            sides[m] = s;
            m += 1;
        }
        let s = sides[rng.below(m)];
        let stays = along(self.w, c, s);
        self.walk(c, stays);
        let taken = self.piece.len();
        if lb - taken < SHORTEST || la + taken > self.longest || self.touches(a, e, c) {
            return;
        }
        self.link(c, stays, s);
        self.link(e, c, d);
        self.hand_over(a, b);
    }

    /// Join the paths ending at the neighbours `e` and `c` unless the result
    /// would touch itself.
    fn join(&mut self, e: usize, c: usize, d: usize) -> bool {
        let (a, b) = (self.id[e], self.id[c]);
        self.walk(c, usize::MAX);
        if a == b || self.touches(a, e, c) {
            return false;
        }
        self.link(e, c, d);
        self.hand_over(a, b);
        true
    }

    /// Cut the path through `c` at its step in direction `d`.
    fn split(&mut self, c: usize, d: usize) {
        let to = along(self.w, c, d);
        self.link(c, to, d);
        self.walk(to, usize::MAX);
        let old = self.id[c];
        self.len.push(0);
        self.hand_over(self.len.len() as u32 - 1, old);
    }

    /// Split a path at a step `rival` does not take, as evenly as possible.
    fn split_against(&mut self, rival: &[u8], rng: &mut Rng) -> bool {
        let mut best: Option<(usize, usize, usize, usize)> = None;
        for (c, other) in rival.iter().enumerate() {
            for d in 0..2 {
                if self.links[c] & !other & (1 << d) == 0 {
                    continue;
                }
                let to = along(self.w, c, d);
                self.walk(to, c);
                let (there, all) = (self.piece.len(), self.len[self.id[c] as usize] as usize);
                let short = there.min(all - there);
                let tie = rng.below(1 << 16);
                if short >= SHORTEST && best.is_none_or(|(s, t, ..)| (short, tie) > (s, t)) {
                    best = Some((short, tie, c, d));
                }
            }
        }
        if let Some((_, _, c, d)) = best {
            self.split(c, d);
        }
        best.is_some()
    }
}

/// A covering that is the only one fitting its endpoints, with few pairs.
fn proven(w: usize, h: usize, rng: &mut Rng) -> Cover {
    let mut solver = Solver::new(w, h);
    let mut best: Option<(usize, Cover)> = None;
    let mut tries = 0;
    while solver.work < WORK || best.is_none() {
        tries += 1;
        let mut c = Cover::shaken(w, h, rng);
        if tries > 40 {
            if best.is_some() {
                break;
            }
            // Never seen to be needed: short runs, split until proven.
            c = Cover::runs(w, h, rng);
        }
        if !make_unique(&mut c, &mut solver, rng) {
            continue;
        }
        rejoin(&mut c, &mut solver, rng);
        let pairs = c.pairs();
        if best.as_ref().is_none_or(|(p, _)| pairs < *p) {
            best = Some((pairs, c));
        }
    }
    best.expect("the loop ends with a board").1
}

fn make_unique(c: &mut Cover, solver: &mut Solver, rng: &mut Rng) -> bool {
    let nothing = vec![0u8; c.links.len()];
    loop {
        let cut = match solver.other(&c.links) {
            Verdict::Unique => return true,
            Verdict::Rival(r) => c.split_against(&r, rng),
            Verdict::TooHard => c.split_against(&nothing, rng),
        };
        if !cut {
            return false;
        }
    }
}

/// Join paths whose ends are neighbours where the solution stays unique.
fn rejoin(c: &mut Cover, solver: &mut Solver, rng: &mut Rng) {
    let mut steps: Vec<(usize, usize)> = (0..c.links.len()).flat_map(|e| [(e, 0), (e, 1)]).collect();
    rng.shuffle(&mut steps);
    for (e, d) in steps {
        if solver.work > REJOIN_WORK {
            break;
        }
        let Some(to) = step(c.w, c.h, e, d) else { continue };
        if !c.is_end(e) || !c.is_end(to) || c.id[e] == c.id[to] {
            continue;
        }
        if (c.len[c.id[e] as usize] + c.len[c.id[to] as usize]) as usize > c.longest {
            continue;
        }
        let before = c.clone();
        if c.join(e, to, d) && !matches!(solver.other(&c.links), Verdict::Unique) {
            *c = before;
        }
    }
}

// -------------------------------------------------------------- the solver

enum Verdict {
    Unique,
    /// The links (right and down only) of a different covering.
    Rival(Vec<u8>),
    TooHard,
}

const NONE: u32 = u32::MAX;
/// Marks a plug whose path's other end is another plug (its position follows).
const MATE: u8 = 0x80;

/// Counts the coverings for given endpoints, cell by cell along the longer
/// side. The state between two cells is what crosses the frontier: for each
/// of the lines leading on (one down per column, one to the right) nothing,
/// the number of the endpoint it comes from, or the line its path returns by.
struct Solver {
    w: usize,
    h: usize,
    /// Work with rows and columns exchanged.
    turned: bool,
    now: Vec<u128>,
    next: Vec<u128>,
    /// Per cell and state, up to two ways there: predecessor, which of its
    /// ways, and the links chosen (right, down).
    ways: Vec<Vec<[u32; 2]>>,
    /// Hash table from state to its index in `next`, and its slots in use.
    table: Vec<u32>,
    slots: Vec<u32>,
    /// States expanded so far.
    work: usize,
}

impl Solver {
    fn new(w: usize, h: usize) -> Solver {
        Solver {
            w,
            h,
            turned: w > h,
            now: Vec::new(),
            next: Vec::new(),
            ways: vec![Vec::new(); w * h],
            table: vec![NONE; (STATE_LIMIT * 4).next_power_of_two()],
            slots: Vec::new(),
            work: 0,
        }
    }

    /// The board's cell at the solver's position `i`.
    fn cell(&self, i: usize) -> usize {
        if self.turned { i % self.h * self.w + i / self.h } else { i }
    }

    fn add(&mut self, i: usize, key: &[u8; 16], way: u32) {
        let key = u128::from_le_bytes(*key);
        let mask = self.table.len() - 1;
        let mix =
            (key as u64 ^ ((key >> 64) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let mut slot = (mix >> 32) as usize & mask;
        loop {
            match self.table[slot] {
                NONE => {
                    self.table[slot] = self.next.len() as u32;
                    self.slots.push(slot as u32);
                    self.next.push(key);
                    self.ways[i].push([way, NONE]);
                    return;
                }
                s if self.next[s as usize] == key => {
                    let ways = &mut self.ways[i][s as usize];
                    if ways[1] == NONE {
                        ways[1] = way;
                    }
                    return;
                }
                _ => slot = (slot + 1) & mask,
            }
        }
    }

    /// Whether a covering other than `links` joins the ends of its paths.
    fn other(&mut self, links: &[u8]) -> Verdict {
        let n = self.w * self.h;
        let side = self.w.min(self.h);
        let mut label = vec![0u8; n];
        let mut labels = 0;
        for c in 0..n {
            if links[c].count_ones() == 1 && label[c] == 0 {
                labels += 1;
                let (mut prev, mut at) = (usize::MAX, c);
                while let Some(next) = follow(self.w, links[at], at, prev) {
                    (prev, at) = (at, next);
                }
                label[c] = labels;
                label[at] = labels;
            }
        }
        self.now.clear();
        self.now.push(0);
        for i in 0..n {
            let (x, end) = (i % side, label[self.cell(i)]);
            let (right, down) = (x + 1 < side, i + side < n);
            self.next.clear();
            self.ways[i].clear();
            self.forget();
            self.work += self.now.len();
            for s in 0..self.now.len() {
                let mut k = self.now[s].to_le_bytes();
                let (up, left) = (k[x], k[side]);
                k[x] = 0;
                k[side] = 0;
                // The path end that has to go on from here, if one does.
                let out = if end != 0 {
                    match (up, left) {
                        (0, 0) => end,
                        (p, 0) | (0, p) if p & MATE != 0 => {
                            k[(p & !MATE) as usize] = end;
                            0
                        }
                        (p, 0) | (0, p) if p == end => 0,
                        _ => continue,
                    }
                } else {
                    match (up, left) {
                        (0, 0) => {
                            if right && down {
                                k[x] = MATE | side as u8;
                                k[side] = MATE | x as u8;
                                self.emit(i, &k, s, RIGHT | DOWN);
                            }
                            continue;
                        }
                        (p, 0) | (0, p) => p,
                        (p, q) if p & MATE != 0 => {
                            let m = (p & !MATE) as usize;
                            if m == side {
                                continue; // a closed loop
                            }
                            k[m] = q;
                            if q & MATE != 0 {
                                k[(q & !MATE) as usize] = p;
                            }
                            0
                        }
                        (p, q) if q & MATE != 0 => {
                            k[(q & !MATE) as usize] = p;
                            0
                        }
                        (p, q) if p == q => 0,
                        _ => continue,
                    }
                };
                if out == 0 {
                    self.emit(i, &k, s, 0);
                    continue;
                }
                for (allowed, slot, bit) in [(down, x, DOWN), (right, side, RIGHT)] {
                    if allowed {
                        let mut to = k;
                        to[slot] = out;
                        if out & MATE != 0 {
                            to[(out & !MATE) as usize] = MATE | slot as u8;
                        }
                        self.emit(i, &to, s, bit);
                    }
                }
                if self.next.len() > STATE_LIMIT {
                    return Verdict::TooHard;
                }
            }
            std::mem::swap(&mut self.now, &mut self.next);
        }
        assert!(!self.now.is_empty(), "the covering itself was not found");
        for way in 0..2 {
            if self.ways[n - 1].first().is_some_and(|w| w[way] != NONE) {
                let found = self.trace(way);
                if found.iter().zip(links).any(|(a, b)| *a != b & (RIGHT | DOWN)) {
                    return Verdict::Rival(found);
                }
            }
        }
        Verdict::Unique
    }

    /// Empty the hash table.
    fn forget(&mut self) {
        for slot in self.slots.drain(..) {
            self.table[slot as usize] = NONE;
        }
    }

    fn emit(&mut self, i: usize, key: &[u8; 16], from: usize, links: u8) {
        for way in 0..2 {
            if i == 0 && way == 0 || i > 0 && self.ways[i - 1][from][way] != NONE {
                self.add(i, key, (from as u32) << 3 | (way as u32) << 2 | links as u32);
            }
        }
    }

    /// The covering behind one way of reaching the end.
    fn trace(&self, mut way: usize) -> Vec<u8> {
        let mut out = vec![0u8; self.w * self.h];
        let mut s = 0;
        for i in (0..out.len()).rev() {
            let v = self.ways[i][s][way];
            let links = (v & 3) as u8;
            out[self.cell(i)] = if self.turned { links >> 1 | (links & 1) << 1 } else { links };
            s = (v >> 3) as usize;
            way = (v >> 2 & 1) as usize;
        }
        out
    }
}

// ---------------------------------------------------------------- the game

/// A cell's state: links in the low four bits, [`JOINED`] on the first end
/// of a pair whose path is complete, and the pair's number from bit [`OWN`].
const OWN: u32 = 5;
const JOINED: u32 = 16;
const LINKS: u32 = 15;

#[derive(Clone, Copy)]
struct Stroke {
    /// The endpoint the path being drawn starts from, and its last cell.
    anchor: usize,
    tip: usize,
    /// The cell last seen under the pointer.
    at: usize,
}

struct LinkGame {
    w: usize,
    h: usize,
    fill: bool,
    ends: Vec<[u32; 2]>,
    sol: Vec<u32>,
    /// Every used cell hangs on an endpoint of its pair by links.
    state: Vec<u32>,
    joined: usize,
    used: usize,
    stroke: Option<Stroke>,
    cursor: Cursor,
    /// The path picked up with Enter; the arrows draw it on. See [`Self::holding`].
    held: Option<Stroke>,
    /// Old states of the cells changed while a move is worked out.
    log: Vec<(u32, u32)>,
}

/// New states of some cells, each listed once.
type LinkMove = Vec<(u32, u32)>;

impl LinkGame {
    fn own(&self, c: usize) -> u32 {
        self.state[c] >> OWN
    }

    fn ends_of(&self, own: u32) -> [usize; 2] {
        self.ends[own as usize - 1].map(|c| c as usize)
    }

    fn is_end(&self, c: usize) -> bool {
        let own = self.own(c);
        own != 0 && self.ends_of(own).contains(&c)
    }

    fn next(&self, c: usize, prev: usize) -> Option<usize> {
        follow(self.w, (self.state[c] & LINKS) as u8, c, prev)
    }

    /// Whether `to` is on the drawn path from `from`, before it reaches `stop`.
    fn reaches(&self, from: usize, to: usize, stop: usize) -> bool {
        let (mut prev, mut at) = (usize::MAX, from);
        loop {
            if at == to {
                return true;
            }
            match self.next(at, prev) {
                Some(next) if at != stop => (prev, at) = (at, next),
                _ => return false,
            }
        }
    }

    /// The last cell of the drawn path that goes from `prev` through `c`.
    fn far_end(&self, c: usize, prev: usize) -> usize {
        let (mut prev, mut at) = (prev, c);
        while let Some(next) = self.next(at, prev) {
            (prev, at) = (at, next);
        }
        at
    }

    fn set(&mut self, c: usize, v: u32) {
        self.log.push((c as u32, self.state[c]));
        self.state[c] = v;
    }

    fn toggle(&mut self, a: usize, b: usize) {
        let d = (0..4).find(|&d| step(self.w, self.h, a, d) == Some(b)).expect("neighbours");
        self.set(a, self.state[a] ^ 1 << d);
        self.set(b, self.state[b] ^ 1 << opposite(d));
    }

    fn mark(&mut self, own: u32, joined: bool) {
        let [a, _] = self.ends_of(own);
        if (self.state[a] & JOINED != 0) != joined {
            self.set(a, self.state[a] ^ JOINED);
        }
    }

    /// Cut the path between `c` and `n` and erase it from `n` on.
    fn erase_from(&mut self, c: usize, n: usize) {
        self.toggle(c, n);
        self.mark(self.own(c), false);
        let mut at = Some(n);
        while let Some(i) = at {
            at = self.next(i, usize::MAX);
            if let Some(next) = at {
                self.toggle(i, next);
            }
            if !self.is_end(i) {
                self.set(i, 0);
            }
        }
    }

    /// Erase everything after `tip` on the path from `anchor`.
    fn shorten(&mut self, anchor: usize, tip: usize) {
        let (mut prev, mut at) = (usize::MAX, anchor);
        while at != tip {
            let next = self.next(at, prev).expect("tip is on the path");
            (prev, at) = (at, next);
        }
        if let Some(n) = self.next(tip, prev) {
            self.erase_from(tip, n);
        }
    }

    /// Erase the sides of `c` that do not lead to an endpoint.
    fn drop_loose(&mut self, c: usize) {
        for d in 0..4 {
            if self.state[c] >> d & 1 == 1 {
                let n = along(self.w, c, d);
                if !self.is_end(self.far_end(n, c)) {
                    self.erase_from(c, n);
                }
            }
        }
    }

    /// Take `c` out of the path it is on; what still hangs on an endpoint stays.
    fn cut_out(&mut self, c: usize) {
        self.drop_loose(c);
        self.mark(self.own(c), false);
        for d in 0..4 {
            if self.state[c] >> d & 1 == 1 {
                self.toggle(c, along(self.w, c, d));
            }
        }
        self.set(c, 0);
    }

    /// Take the drawn path one step on to the neighbour `c`. Returns whether
    /// the path may go on from there, or `None` if `c` cannot be entered.
    fn advance(&mut self, s: &mut Stroke, c: usize) -> Option<bool> {
        let own = self.own(s.anchor);
        let there = self.own(c);
        if there == own && self.reaches(s.anchor, c, s.tip) {
            self.shorten(s.anchor, c);
            s.tip = c;
            return Some(true);
        }
        if s.tip != s.anchor && self.is_end(s.tip) {
            return None; // complete: it can only be shortened
        }
        if there == own {
            // The half drawn from the other end, or that end itself.
            self.drop_loose(c);
            self.toggle(s.tip, c);
            self.mark(own, true);
            let [a, b] = self.ends_of(own);
            s.tip = if s.anchor == a { b } else { a };
            return Some(false);
        }
        if there != 0 {
            if self.is_end(c) {
                return None;
            }
            self.cut_out(c);
        }
        self.set(c, own << OWN);
        self.toggle(s.tip, c);
        s.tip = c;
        Some(true)
    }

    /// Draw towards the cell `to`; returns whether anything could be done.
    fn draw_to(&mut self, s: &mut Stroke, to: usize) -> bool {
        self.shorten(s.anchor, s.tip);
        if self.own(to) == self.own(s.anchor) && self.reaches(s.anchor, to, s.tip) {
            self.shorten(s.anchor, to);
            s.tip = to;
            return true;
        }
        let mut any = false;
        while s.tip != to {
            let (dx, dy) = ((to % self.w).abs_diff(s.tip % self.w), (to / self.w).abs_diff(s.tip / self.w));
            let across = if to % self.w > s.tip % self.w { 0 } else { 2 };
            let along_y = if to / self.w > s.tip / self.w { 1 } else { 3 };
            let tries = if dx >= dy { [(dx, across), (dy, along_y)] } else { [(dy, along_y), (dx, across)] };
            let went = tries.iter().filter(|(far, _)| *far > 0).find_map(|&(_, d)| {
                let c = along(self.w, s.tip, d);
                self.advance(s, c)
            });
            any |= went.is_some();
            if went != Some(true) {
                break;
            }
        }
        any
    }

    /// Turn the changes made since the log was empty into a move, with the
    /// state back as it was.
    fn finish(&mut self) -> Act<LinkMove> {
        let mut log = std::mem::take(&mut self.log);
        let mut cells: Vec<u32> = log.iter().map(|e| e.0).collect();
        cells.sort_unstable();
        cells.dedup();
        let mut mv: LinkMove = cells.iter().map(|&c| (c, self.state[c as usize])).collect();
        while let Some((c, v)) = log.pop() {
            self.state[c as usize] = v;
        }
        self.log = log;
        mv.retain(|&(c, v)| self.state[c as usize] != v);
        if mv.is_empty() { Act::None } else { Act::Move(mv) }
    }

    /// The move that draws the path of `s` towards `c`, leaving `s` at its new end.
    fn drag_to(&mut self, s: &mut Stroke, c: usize) -> Act<LinkMove> {
        let before = s.tip;
        if !self.draw_to(s, c) {
            s.tip = before;
            for (c, v) in std::mem::take(&mut self.log).into_iter().rev() {
                self.state[c as usize] = v;
            }
        }
        self.finish()
    }

    /// The path picked up, while the cursor is at its end. An undo may have
    /// taken that end away.
    fn holding(&self) -> Option<Stroke> {
        self.held.filter(|s| self.cursor.cell() == Some(s.tip) && self.reaches(s.anchor, s.tip, s.tip))
    }

    /// An arrow while a path is held: draw it on, or back, and follow its end.
    /// Where it cannot go, nothing happens.
    fn carry(&mut self, mut s: Stroke, code: u32) -> Act<LinkMove> {
        let d = match code {
            key::RIGHT => 0,
            key::DOWN => 1,
            key::LEFT => 2,
            _ => 3,
        };
        let Some(to) = step(self.w, self.h, s.tip, d) else { return Act::None };
        let act = self.drag_to(&mut s, to);
        if matches!(act, Act::Move(_)) {
            self.cursor.key(code);
            // A joined pair is put down.
            self.held = (s.tip == s.anchor || !self.is_end(s.tip)).then_some(s);
        }
        act
    }

    fn click(&mut self, c: usize, button: Button) -> Act<LinkMove> {
        match button {
            Button::Left => self.stroke = self.press(c),
            Button::Right if self.own(c) != 0 => {
                for e in self.ends_of(self.own(c)) {
                    self.shorten(e, e);
                }
                return self.finish();
            }
            _ => {}
        }
        Act::None
    }

    fn press(&self, c: usize) -> Option<Stroke> {
        let own = self.own(c);
        if own == 0 {
            return None;
        }
        // The path is kept from the endpoint further away along it.
        let mut anchor = c;
        if !self.is_end(c) {
            let mut most = 0;
            for d in (0..4).filter(|d| self.state[c] >> d & 1 == 1) {
                let (mut prev, mut at, mut len) = (c, along(self.w, c, d), 1);
                while let Some(next) = self.next(at, prev) {
                    (prev, at) = (at, next);
                    len += 1;
                }
                if self.is_end(at) && len > most {
                    (anchor, most) = (at, len);
                }
            }
        }
        Some(Stroke { anchor, tip: c, at: c })
    }
}

/// Whether dark text reads better than light text on `c`.
fn is_light(c: u32) -> bool {
    (c >> 16) * 30 + (c >> 8 & 255) * 59 + (c & 255) * 11 > 135 * 100
}

impl LinkGame {
    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let lines = s == 1 && v.scale >= 5.0;
        let colour = |own: u32| PALETTE[(own as usize - 1) % PALETTE.len()];
        let back = |i: usize| match self.state[i] {
            0 => t.cell,
            q if lines => {
                if q & LINKS != 0 {
                    tint(colour(q >> OWN), t.cell, 4, 16)
                } else {
                    t.cell
                }
            }
            q if q & LINKS == 0 => t.grid,
            _ => t.accent,
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let (start, fill) = (x, back(y * w + x));
                x += s;
                while x < x1 && back(y * w + x) == fill {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, fill);
            }
        }
        if !lines {
            c.frame(t, w, h);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        // Links reach half a cell into the view from just outside it.
        let width = 0.3;
        for y in y0.saturating_sub(1)..y1 {
            for x in x0.saturating_sub(1)..x1 {
                let q = self.state[y * w + x];
                if q & LINKS == 0 {
                    continue;
                }
                let (cx, cy, ink) = (x as f32 + 0.5, y as f32 + 0.5, colour(q >> OWN));
                if q & RIGHT as u32 != 0 {
                    c.line(cx, cy, cx + 1.0, cy, width, ink);
                }
                if q & DOWN as u32 != 0 {
                    c.line(cx, cy, cx, cy + 1.0, width, ink);
                }
                // Round the turns and the loose end, and cover the seams.
                c.disc(cx, cy, width / 2.0, ink);
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if !self.is_end(i) {
                    continue;
                }
                let (cx, cy, own) = (x as f32 + 0.5, y as f32 + 0.5, self.own(i));
                let fill = colour(own);
                c.disc(cx, cy, 0.39, fill);
                let size = (1.2 / (own.ilog10() + 1) as f32).min(0.5);
                if v.scale >= 9.0 && size * v.scale >= 5.0 {
                    let (dark, light) = if is_light(t.ink) { (t.cell, t.ink) } else { (t.ink, t.cell) };
                    c.num(cx, cy, size, if is_light(fill) { dark } else { light }, own as u64);
                }
            }
        }
    }
}

impl Rules for LinkGame {
    type Move = LinkMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<LinkMove> {
        match *input {
            Input::Down { x, y, button } => {
                self.stroke = None;
                self.held = None;
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                cell.map_or(Act::None, |c| self.click(c, button)).or_redraw(hidden)
            }
            Input::Key(code) => {
                let held = self.holding();
                self.held = held;
                if let (Some(s), key::LEFT..=key::DOWN) = (held, code) {
                    return self.carry(s, code);
                }
                match self.cursor.key(code) {
                    Keyed::Press(_, Button::Left) if held.is_some() => {
                        self.held = None;
                        Act::Redraw
                    }
                    Keyed::Press(c, Button::Left) => {
                        self.held = self.press(c);
                        if self.held.is_some() { Act::Redraw } else { Act::None }
                    }
                    Keyed::Press(c, button) => self.click(c, button),
                    Keyed::Moved => Act::Redraw,
                    Keyed::Nothing => Act::None,
                }
            }
            Input::Drag { x, y, button: Button::Left } => {
                let Some(mut s) = self.stroke else { return Act::None };
                let Some(c) = cell_at(x, y, self.w, self.h) else { return Act::None };
                if c == s.at {
                    return Act::None;
                }
                // An undo during the drag may have taken the path away.
                if !self.reaches(s.anchor, s.tip, s.tip) {
                    self.stroke = None;
                    return Act::None;
                }
                s.at = c;
                let act = self.drag_to(&mut s, c);
                self.stroke = Some(s);
                act
            }
            Input::Up { .. } => {
                self.stroke = None;
                Act::None
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &LinkMove) -> Option<String> {
        let (mut added, mut removed) = (0, 0);
        let (mut drawn, mut cut) = (0, 0);
        for &(c, new) in mv {
            let (old, new) = (self.state.get(c as usize)? >> OWN, new >> OWN);
            if old == 0 && new != 0 {
                (added, drawn) = (added + 1, new);
            } else if old != 0 && new == 0 {
                (removed, cut) = (removed + 1, old);
            }
        }
        let &(c, new) = mv.first()?;
        Some(match (added, removed) {
            (0, 0) => format!("path {} joined", new.max(*self.state.get(c as usize)?) >> OWN),
            (1, 0) => format!("path {drawn}: 1 cell"),
            (_, 0) => format!("path {drawn}: {added} cells"),
            (0, _) => format!("path {cut}: {removed} erased"),
            _ => format!("path {drawn} redrawn"),
        })
    }

    fn apply(&mut self, mut mv: LinkMove) -> LinkMove {
        for (c, v) in mv.iter_mut() {
            let old = std::mem::replace(&mut self.state[*c as usize], *v);
            self.joined = self.joined + (*v & JOINED != 0) as usize - (old & JOINED != 0) as usize;
            self.used = self.used + (*v & LINKS != 0) as usize - (old & LINKS != 0) as usize;
            *v = old;
        }
        mv
    }

    fn solved(&self) -> bool {
        self.joined == self.ends.len() && (!self.fill || self.used == self.w * self.h)
    }

    fn solve_move(&self) -> LinkMove {
        (0..self.sol.len()).filter(|&c| self.sol[c] != self.state[c]).map(|c| (c as u32, self.sol[c])).collect()
    }

    /// A step draws the path of one pair, cutting what is in its way.
    fn solve_steps(&self) -> Option<Vec<LinkMove>> {
        let pairs = self.ends.len();
        // The cells of each pair's path in the solution: `cells[from[p]..from[p + 1]]`.
        let mut from = vec![0usize; pairs + 2];
        let path_of = |c: usize| (self.sol[c] >> OWN) as usize;
        for c in (0..self.sol.len()).filter(|&c| path_of(c) != 0) {
            from[path_of(c) + 1] += 1;
        }
        for p in 1..from.len() {
            from[p] += from[p - 1];
        }
        let mut cells = vec![0u32; from[pairs + 1]];
        for c in (0..self.sol.len()).filter(|&c| path_of(c) != 0) {
            cells[from[path_of(c)]] = c as u32;
            from[path_of(c)] += 1;
        }
        // Filling moved each start to the next pair's.
        let path = |p: usize| &cells[from[p - 1]..from[p]];

        let wrong = |p: usize| path(p).iter().any(|&c| self.state[c as usize] != self.sol[c as usize]);
        let joined = |p: usize| self.state[self.ends[p - 1][0] as usize] & JOINED != 0;
        // Where cells may stay empty a pair joined another way is right too,
        // unless a path to be drawn needs its cells.
        let mut redraw: Vec<bool> = (0..=pairs).map(|p| p > 0 && wrong(p) && (self.fill || !joined(p))).collect();
        let mut todo: Vec<usize> = (1..=pairs).filter(|&p| redraw[p]).collect();
        while let Some(p) = todo.pop() {
            for &c in path(p) {
                let other = self.own(c as usize) as usize;
                if other != 0 && other != p && !std::mem::replace(&mut redraw[other], true) {
                    todo.push(other);
                }
            }
        }

        let mut g = LinkGame {
            ends: self.ends.clone(),
            sol: Vec::new(),
            state: self.state.clone(),
            stroke: None,
            cursor: Cursor::new(self.w, self.h),
            held: None,
            log: Vec::new(),
            ..*self
        };
        let mut steps = Vec::new();
        for p in (1..=pairs).filter(|&p| redraw[p]) {
            for e in g.ends_of(p as u32) {
                g.shorten(e, e);
            }
            for &c in path(p) {
                let c = c as usize;
                if g.own(c) != 0 && g.own(c) != p as u32 {
                    g.cut_out(c);
                }
                g.set(c, self.sol[c]);
            }
            // The oldest state of each cell is the one before the step.
            let mut log = std::mem::take(&mut g.log);
            log.sort_by_key(|e| e.0);
            log.dedup_by_key(|e| e.0);
            let changed = log.iter().filter(|&&(c, old)| g.state[c as usize] != old);
            steps.push(changed.map(|&(c, _)| (c, g.state[c as usize])).collect());
        }
        Some(steps)
    }

    fn status(&self) -> String {
        format!("{} of {} pairs joined, {} of {} cells used", self.joined, self.ends.len(), self.used, self.w * self.h)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        // A second frame inside the cursor's: its path is picked up.
        if let Some(s) = self.holding() {
            let (x, y) = ((s.tip % self.w) as f32, (s.tip / self.w) as f32);
            let (a, b) = (0.17, 0.83);
            for (x1, y1, x2, y2) in [(a, a, b, a), (b, a, b, b), (b, b, a, b), (a, b, a, a)] {
                c.line(x + x1, y + y1, x + x2, y + y2, 0.07, t.accent);
            }
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;

    fn text(w: usize, h: usize, fill: &str) -> String {
        format!("w={w},h={h},fill={fill}")
    }

    fn make(w: usize, h: usize, fill: &str, seed: &str) -> LinkGame {
        parse(&crate::generate("numberlink", &text(w, h, fill), seed).unwrap()).unwrap()
    }

    /// The cells of each solution path, from its first end to its second.
    fn paths(g: &LinkGame) -> Vec<Vec<usize>> {
        g.ends
            .iter()
            .map(|&[a, b]| {
                let (mut prev, mut at, mut out) = (usize::MAX, a as usize, vec![a as usize]);
                while at != b as usize {
                    let next = follow(g.w, (g.sol[at] & LINKS) as u8, at, prev).unwrap();
                    (prev, at) = (at, next);
                    out.push(at);
                }
                out
            })
            .collect()
    }

    /// Count the coverings by drawing the paths one after the other.
    fn count(g: &LinkGame) -> usize {
        fn go(g: &LinkGame, at: usize, pair: usize, left: usize, used: &mut [bool]) -> usize {
            let mut sum = 0;
            for d in 0..4 {
                let Some(n) = step(g.w, g.h, at, d) else { continue };
                if n == g.ends[pair][1] as usize {
                    if pair + 1 == g.ends.len() {
                        sum += (left == 0) as usize;
                    } else {
                        sum += go(g, g.ends[pair + 1][0] as usize, pair + 1, left, used);
                    }
                } else if !used[n] {
                    used[n] = true;
                    sum += go(g, n, pair, left - 1, used);
                    used[n] = false;
                }
            }
            sum
        }
        let mut used = vec![false; g.w * g.h];
        for &c in g.ends.iter().flatten() {
            used[c as usize] = true;
        }
        go(g, g.ends[0][0] as usize, 0, g.w * g.h - 2 * g.ends.len(), &mut used)
    }

    fn centre(w: usize, c: usize) -> (f32, f32) {
        ((c % w) as f32 + 0.5, (c / w) as f32 + 0.5)
    }

    fn drag(game: &mut dyn Game, w: usize, cells: &[usize]) {
        let button = Button::Left;
        let (x, y) = centre(w, cells[0]);
        game.input(&Input::Down { x, y, button });
        for &c in &cells[1..] {
            let (x, y) = centre(w, c);
            game.input(&Input::Drag { x, y, button });
        }
        let (x, y) = centre(w, *cells.last().unwrap());
        game.input(&Input::Up { x, y, button });
    }

    fn check_cover(g: &LinkGame) {
        let mut owner = vec![usize::MAX; g.w * g.h];
        for (k, p) in paths(g).iter().enumerate() {
            assert!(p.len() >= SHORTEST);
            for &c in p {
                assert_eq!(owner[c], usize::MAX, "paths share a cell");
                owner[c] = k;
            }
        }
        assert!(!owner.contains(&usize::MAX), "a cell is not covered");
        for c in 0..owner.len() {
            for d in 0..4 {
                if let Some(n) = step(g.w, g.h, c, d) {
                    assert_eq!(owner[n] == owner[c], g.sol[c] >> d & 1 == 1, "a path touches itself");
                }
            }
        }
    }

    #[test]
    fn solutions_are_coverings_by_paths() {
        for (w, h) in [(3, 3), (3, 10), (5, 5), (7, 7), (12, 12), (4, 30), (20, 15), (3, 200), (90, 60)] {
            for seed in ["a", "b", "c"] {
                let g = make(w, h, "on", seed);
                check_cover(&g);
                if seed == "a" {
                    println!("{w}x{h}: {} pairs", g.ends.len());
                }
            }
        }
    }

    #[test]
    fn small_boards_have_one_covering() {
        for (w, h) in [(3, 3), (3, 4), (4, 4), (5, 4), (5, 5), (6, 5), (6, 6)] {
            for seed in 0..6 {
                assert_eq!(count(&make(w, h, "on", &seed.to_string())), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn solver_agrees_with_counting_by_hand() {
        let mut rng = Rng::new(3);
        let (mut one, mut more) = (0, 0);
        for k in 0..120 {
            let (w, h) = [(4, 4), (5, 4), (4, 5), (5, 5)][k % 4];
            let c = Cover::shaken(w, h, &mut rng);
            let mut out = vec![w as u8, h as u8, 0];
            for four in c.links.chunks(4) {
                out.push(four.iter().enumerate().fold(0, |b, (k, l)| b | (l & 3) << (2 * k)));
            }
            let unique = match Solver::new(w, h).other(&c.links) {
                Verdict::Unique => true,
                Verdict::Rival(_) => false,
                Verdict::TooHard => panic!("too hard"),
            };
            assert_eq!(unique, count(&parse(&out).unwrap()) == 1);
            if unique { one += 1 } else { more += 1 }
        }
        assert!(one > 0 && more > 0, "{one} unique, {more} not");
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("numberlink", "", "keys").unwrap();
        let g = parse(&desc).unwrap();
        let w = g.w;
        let mut game = crate::load("numberlink", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for p in paths(&g) {
            assert!(!game.solved());
            press_at(&mut *game, w, &mut at, p[0], key::ENTER);
            for &c in &p[1..] {
                let arrow = match c {
                    _ if c == at + 1 => key::RIGHT,
                    _ if c + 1 == at => key::LEFT,
                    _ if c > at => key::DOWN,
                    _ => key::UP,
                };
                let here = at;
                press_at(&mut *game, w, &mut at, here, arrow);
                at = c;
            }
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn a_held_path_is_taken_back_and_dropped_by_undo() {
        let mut g = rows();
        for code in [key::RIGHT, key::ENTER, key::RIGHT, key::RIGHT, key::LEFT] {
            if let Act::Move(mv) = g.input(&Input::Key(code)) {
                g.apply(mv);
            }
        }
        assert_eq!((g.used, g.cursor.cell(), g.holding().is_some()), (2, Some(1), true));
        let Act::Move(mv) = g.input(&Input::Key('x' as u32)) else { panic!("nothing cleared") };
        g.apply(mv);
        assert!(g.used == 0 && g.holding().is_none());
    }

    #[test]
    fn dragging_the_solution_wins() {
        for (w, h, fill) in [(5, 5, "on"), (7, 7, "off"), (12, 12, "on"), (40, 30, "on")] {
            let desc = crate::generate("numberlink", &text(w, h, fill), "drag").unwrap();
            let paths = paths(&parse(&desc).unwrap());
            let mut game = crate::load("numberlink", &desc).unwrap();
            for (k, p) in paths.iter().enumerate() {
                assert!(!game.solved());
                match k % 3 {
                    0 => drag(&mut *game, w, p),
                    1 => drag(&mut *game, w, &p.iter().rev().copied().collect::<Vec<_>>()),
                    _ => {
                        // Half from each end, meeting in the middle.
                        drag(&mut *game, w, &p[..2]);
                        drag(&mut *game, w, &p[1..].iter().rev().copied().collect::<Vec<_>>());
                    }
                }
                assert!(game.status().starts_with(&format!("{} of", k + 1)), "{}", game.status());
            }
            assert!(game.solved(), "{}", game.status());
            game.undo();
            assert!(!game.solved());
        }
    }

    /// 5 wide, 3 high: pair 1 along the top, 2 in the middle, 3 below.
    fn rows() -> LinkGame {
        let links = [1, 1, 1, 1, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1, 0u8];
        let mut desc = vec![5, 3, 0];
        desc.extend(links.chunks(4).map(|f| f.iter().enumerate().fold(0, |b, (k, l)| b | l << (2 * k))));
        parse(&desc).unwrap()
    }

    #[test]
    fn crossing_cuts_and_undo_restores() {
        let mut s = Session::new(rows());
        assert_eq!(s.status(), "0 of 3 pairs joined, 0 of 15 cells used");
        drag(&mut s, 5, &[5, 6, 7, 8, 9]);
        drag(&mut s, 5, &[10, 11, 12, 13]);
        assert_eq!(s.status(), "1 of 3 pairs joined, 9 of 15 cells used");
        // Down from 1 through the middle row into the unfinished third.
        drag(&mut s, 5, &[0, 1, 6, 11]);
        // Row 2 loses cell 6 (5 is alone again); row 3 loses 11 to 13.
        assert_eq!(s.status(), "0 of 3 pairs joined, 7 of 15 cells used");
        s.undo();
        assert_eq!(s.status(), "1 of 3 pairs joined, 9 of 15 cells used");
        s.redo();
        assert_eq!(s.status(), "0 of 3 pairs joined, 7 of 15 cells used");
        s.restart();
        assert_eq!(s.status(), "0 of 3 pairs joined, 0 of 15 cells used");
    }

    #[test]
    fn dragging_back_shortens_and_right_click_clears() {
        let mut s = Session::new(rows());
        drag(&mut s, 5, &[0, 1, 2, 3, 4, 3, 2]);
        assert_eq!(s.status(), "0 of 3 pairs joined, 3 of 15 cells used");
        // On from the loose end in one jump.
        drag(&mut s, 5, &[2, 4]);
        assert_eq!(s.status(), "1 of 3 pairs joined, 5 of 15 cells used");
        // A foreign number cannot be entered.
        drag(&mut s, 5, &[5, 10]);
        assert_eq!(s.status(), "1 of 3 pairs joined, 5 of 15 cells used");
        let (x, y) = centre(5, 2);
        s.input(&Input::Down { x, y, button: Button::Right });
        s.input(&Input::Up { x, y, button: Button::Right });
        assert_eq!(s.status(), "0 of 3 pairs joined, 0 of 15 cells used");
    }

    #[test]
    fn empty_cells_count_only_with_fill() {
        // 4x3: 1 along the top, 2 right along the middle row and back along
        // the bottom one, so its ends are neighbours.
        for (fill, wins) in [(0u8, false), (1, true)] {
            let links = [1u8, 1, 1, 0, 1, 1, 1, 2, 1, 1, 1, 0];
            let mut desc = vec![4, 3, fill];
            desc.extend(links.chunks(4).map(|f| f.iter().enumerate().fold(0, |b, (k, l)| b | l << (2 * k))));
            let mut s = Session::new(parse(&desc).unwrap());
            drag(&mut s, 4, &[0, 3]);
            drag(&mut s, 4, &[4, 8]);
            assert_eq!(s.status(), "2 of 2 pairs joined, 6 of 12 cells used");
            assert_eq!(s.solved(), wins);
            drag(&mut s, 4, &[4, 7, 11, 8]);
            assert_eq!(s.status(), "2 of 2 pairs joined, 12 of 12 cells used");
            assert!(s.solved());
        }
    }

    #[test]
    fn random_drags_keep_the_counters_right() {
        let mut s = make(8, 6, "on", "fuzz");
        let mut rng = Rng::new(8);
        for k in 0..6000 {
            let (x, y) = centre(8, rng.below(48));
            let button = if rng.below(12) == 0 { Button::Right } else { Button::Left };
            let act = match rng.below(5) {
                0 => s.input(&Input::Down { x, y, button }),
                1 if k % 7 == 0 => s.input(&Input::Up { x, y, button }),
                _ => s.input(&Input::Drag { x, y, button }),
            };
            if let Act::Move(mv) = act {
                s.apply(mv);
            }
            let joined = s.ends.iter().filter(|e| s.reaches(e[0] as usize, e[1] as usize, usize::MAX)).count();
            assert_eq!(s.joined, joined);
            assert_eq!(s.used, s.state.iter().filter(|v| **v & LINKS != 0).count());
            for c in 0..48 {
                let q = s.state[c] & LINKS;
                assert!(q.count_ones() <= if s.is_end(c) { 1 } else { 2 });
                assert!(s.is_end(c) || (q == 0) == (s.state[c] == 0));
                for d in (0..4).filter(|d| q >> d & 1 == 1) {
                    let n = step(8, 6, c, d).unwrap();
                    assert_eq!(s.own(n), s.own(c));
                    assert!(s.state[n] >> opposite(d) & 1 == 1);
                }
            }
        }
    }

    #[test]
    fn huge_boards_generate_and_play() {
        let start = std::time::Instant::now();
        let g = make(1000, 700, "on", "huge");
        println!("1000x700: {} pairs in {:.1?}", g.ends.len(), start.elapsed());
        check_cover(&g);
        let paths = paths(&g);
        let mut s = Session::new(g);
        for p in paths.iter().step_by(1000) {
            drag(&mut s, 1000, p);
        }
        assert!(s.status().starts_with(&format!("{} of", paths.len().div_ceil(1000))));
    }

    /// Solve adds `steps` entries, which undone give the state it was pressed
    /// in, and a save made after it comes back as the same game.
    fn solve_takes(play: &mut crate::Play, desc: &[u8], steps: usize) {
        let look = |p: &crate::Play| {
            let mut c = Canvas::default();
            let (w, h) = p.game().size();
            p.game().draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 32.0 }, &Theme::LIGHT, &mut c);
            (format!("{:?}", c.cmds), p.game().status())
        };
        let before = look(play);
        assert!(!play.game().solved() && play.command(crate::Command::Solve) && play.game().solved());
        let solved = look(play);
        let mut back = crate::Saved::parse(&play.save()).unwrap().resume(desc).unwrap();
        for p in [play, &mut back] {
            assert!(p.game().solved() && look(p) == solved);
            for _ in 0..steps {
                assert!(look(p) != before && p.command(crate::Command::Undo));
            }
            assert!(look(p) == before, "not {steps} steps");
        }
    }

    /// Three paths cleared, one of them begun again.
    #[test]
    fn solving_is_a_step_for_each_path_wrong() {
        for fill in ["on", "off"] {
            let params = text(12, 12, fill);
            let desc = crate::generate("numberlink", &params, "steps").unwrap();
            let mut play = crate::Play::new("numberlink", &params, "steps", &desc).unwrap();
            assert!(play.command(crate::Command::Solve));
            let g = parse(&desc).unwrap();
            let paths = paths(&g);
            let mut press = |c: usize, button| {
                let (x, y) = centre(12, c);
                assert!(play.input(&Input::Down { x, y, button }));
                play.input(&Input::Up { x, y, button });
            };
            for p in [0, 1, 3] {
                press(paths[p][0], Button::Right);
            }
            // Draw part of one again, which is still one thing wrong.
            let (x, y) = centre(12, paths[1][0]);
            play.input(&Input::Down { x, y, button: Button::Left });
            let (x, y) = centre(12, paths[1][1]);
            assert!(play.input(&Input::Drag { x, y, button: Button::Left }));
            play.input(&Input::Up { x, y, button: Button::Left });
            solve_takes(&mut play, &desc, 3);
        }
    }

    /// 5 wide, 3 high, cells may stay empty: only pair 1 joined.
    #[test]
    fn a_pair_joined_another_way_stays() {
        let mut g = rows();
        g.fill = false;
        let all = g.solve_move();
        g.apply(all);
        for c in [5, 10] {
            let Act::Move(mv) = g.click(c, Button::Right) else { panic!("nothing cleared") };
            g.apply(mv);
        }
        // Take pair 1's solution for another way than the one drawn.
        g.sol[2] ^= LINKS;
        assert_eq!(g.solve_steps().unwrap().len(), 2);
        g.fill = true;
        assert_eq!(g.solve_steps().unwrap().len(), 3);
    }
}
