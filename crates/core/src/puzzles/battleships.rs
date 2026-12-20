//! Battleships: find a hidden fleet from the number of ship cells in every
//! row and column.
//!
//! Ships are straight, one cell wide and do not touch, not even at a corner.
//! A few cells are revealed: water, or a piece of ship with its shape.
//!
//! Generation places the fleet longest ship first and counts the lines. Up to
//! [`PROOF_LIMIT`] cells the reveals are chosen with a solver: cells are
//! revealed until everything follows (so the solution is unique), then every
//! reveal that is not needed is dropped. The solver uses line counts, water
//! diagonal to ship cells, the shapes of revealed cells, the ends of complete
//! ships, the places left for the longest missing ship, and one level of
//! "suppose this cell is ...". Larger boards reveal a fixed share of cells and
//! any arrangement that fits the clues and the fleet wins.
//!
//! With the setting `unique` on, larger boards are proved too: the local rules
//! (line counts, diagonals, shapes of revealed cells) are applied as cells
//! become known, and a ship cell that does not follow is revealed. Once every
//! ship cell is known the line counts make the rest water, so this cannot fail
//! and takes time in proportion to the board.

use std::cell::Cell;

use crate::draw::tint;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct Battleships;

const MIN_SIDE: usize = 5;
const MAX_SIDE: usize = 2000;
const MAX_LEN: usize = 8;
/// Boards of at most this many cells are proven to have one solution, whether
/// or not it is asked for.
const PROOF_LIMIT: usize = 750;
/// Above the proof limit and unless one solution is asked for, this percentage of the cells is revealed.
const REVEAL_PERCENT: usize = 8;

const UNKNOWN: u8 = 0;
const WATER: u8 = 1;
const SHIP: u8 = 2;

/// Neighbour directions; bit `d` of a shape mask is a ship cell in `DIRS[d]`.
const DIRS: [(isize, isize); 4] = [(-1, 0), (0, -1), (1, 0), (0, 1)];

static UNIQUE: [&str; 2] = ["off", "on"];

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("longest", "Longest ship", 2, MAX_LEN as i64, 4),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

/// Number of ships of each length; index 0 is unused.
type Fleet = [u32; MAX_LEN + 1];

/// The longest ship a board of this size is given: one along its longer side.
fn longest_that_fits(w: usize, h: usize, longest: usize) -> usize {
    longest.min(w.max(h))
}

impl Puzzle for Battleships {
    fn id(&self) -> &'static str {
        "battleships"
    }
    fn name(&self) -> &'static str {
        "Battleships"
    }
    fn blurb(&self) -> &'static str {
        "Find the hidden fleet: ships never touch, and the numbers count the ship cells in each row and column."
    }
    fn help(&self) -> &'static str {
        "Click a cell to cycle unknown, ship, water; right-click to cycle the other way; drag to paint. \
         The numbers right and below count the ship cells of each line, and the fleet is listed under the board. \
         Ships are straight and do not touch, not even at a corner. Shaded cells are revealed. \
         With unique solution on there is exactly one solution at every size, so every cell can be found \
         by reasoning; boards of more than 750 cells then show about three in five of their ship cells. With \
         it off, boards up to 750 cells still have one; on larger ones any arrangement that fits \
         the numbers, the revealed cells and the fleet wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Tiny", "w=6,h=6,longest=3,unique=on"),
            ("Small", "w=8,h=8,longest=4,unique=on"),
            ("Classic", "w=10,h=10,longest=4,unique=on"),
            ("Large", "w=15,h=15,longest=5,unique=on"),
            ("Wide", "w=30,h=20,longest=4,unique=on"),
            ("Huge", "w=100,h=70,longest=4,unique=on"),
            ("Armada", "w=1000,h=700,longest=4,unique=on"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        let longest = longest_that_fits(p.usize("w"), p.usize("h"), p.usize("longest"));
        p.set("longest", longest as i64);
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let longest = longest_that_fits(w, h, p.usize("longest"));
        let want = fleet_for(w, h, longest);
        let unique = p.get("unique") == 1;
        loop {
            let (ship, fleet) = place(w, h, &want, rng);
            let revealed = if w * h <= PROOF_LIMIT {
                proven_reveals(w, h, &ship, &fleet, rng)
            } else if unique {
                local_reveals(w, h, &ship, &fleet, rng)
            } else {
                (0..w * h).map(|_| rng.below(100) < REVEAL_PERCENT).collect()
            };
            // A board whose every ship cell is revealed would start solved.
            if ship.iter().zip(&revealed).any(|(&s, &r)| s && !r) {
                return Ok(encode(w, h, &ship, &revealed, &fleet));
            }
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let d = decode(desc)?;
        Ok(Session::boxed(ShipsGame::new(d)?))
    }
}

/// The fleet asked for: one ship of the longest length, two of the next and
/// so on, scaled to about a fifth of the board (more on small boards).
fn fleet_for(w: usize, h: usize, longest: usize) -> Fleet {
    let area = (w * h) as f64;
    let unit = (longest * (longest + 1) * (longest + 2) / 6) as f64;
    let factor = (area * 0.2 / unit).max((area * 0.32 / unit).min(1.0));
    let mut fleet = [0; MAX_LEN + 1];
    for (len, count) in fleet.iter_mut().enumerate().take(longest + 1).skip(1) {
        *count = ((longest - len + 1) as f64 * factor).round() as u32;
    }
    fleet[longest] = fleet[longest].max(1);
    fleet
}

/// Place the ships, longest first. Returns the ship cells and the fleet that
/// actually fitted.
fn place(w: usize, h: usize, want: &Fleet, rng: &mut Rng) -> (Vec<bool>, Fleet) {
    let attempts = if w * h <= PROOF_LIMIT { 50 } else { 1 };
    let mut attempt = 0;
    loop {
        attempt += 1;
        let mut ship = vec![false; w * h];
        let mut fleet = [0; MAX_LEN + 1];
        for len in (1..=MAX_LEN).rev() {
            for _ in 0..want[len] {
                if let Some((x, y, down)) = find_place(w, h, &ship, len, rng) {
                    for k in 0..len {
                        ship[if down { (y + k) * w + x } else { y * w + x + k }] = true;
                    }
                    fleet[len] += 1;
                }
            }
        }
        if fleet == *want || attempt >= attempts {
            return (ship, fleet);
        }
    }
}

fn fits(w: usize, h: usize, ship: &[bool], len: usize, x: usize, y: usize, down: bool) -> bool {
    let (bw, bh) = if down { (1, len) } else { (len, 1) };
    crate::work::tick(bw * bh);
    if x + bw > w || y + bh > h {
        return false;
    }
    (y.saturating_sub(1)..(y + bh + 1).min(h))
        .all(|j| (x.saturating_sub(1)..(x + bw + 1).min(w)).all(|i| !ship[j * w + i]))
}

fn find_place(w: usize, h: usize, ship: &[bool], len: usize, rng: &mut Rng) -> Option<(usize, usize, bool)> {
    for _ in 0..200 {
        let (x, y, down) = (rng.below(w), rng.below(h), rng.below(2) == 1);
        if fits(w, h, ship, len, x, y, down) {
            return Some((x, y, down));
        }
    }
    // Look everywhere, but only where that stays cheap.
    if w * h > 10_000 {
        return None;
    }
    let all: Vec<_> = (0..w * h * 2)
        .map(|k| (k / 2 % w, k / 2 / w, k % 2 == 1))
        .filter(|&(x, y, down)| fits(w, h, ship, len, x, y, down))
        .collect();
    (!all.is_empty()).then(|| all[rng.below(all.len())])
}

/// The neighbour of `i` in direction `d`, if it is on the board.
fn step(w: usize, h: usize, i: usize, d: usize) -> Option<usize> {
    let (x, y) = ((i % w) as isize + DIRS[d].0, (i / w) as isize + DIRS[d].1);
    (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h).then(|| y as usize * w + x as usize)
}

/// Which neighbours of `i` satisfy `is`, as a direction mask.
fn mask(w: usize, h: usize, i: usize, is: impl Fn(usize) -> bool) -> u8 {
    (0..4).filter(|&d| step(w, h, i, d).is_some_and(&is)).fold(0, |m, d| m | 1 << d)
}

/// What the solver knows about the board's clues.
struct Clues {
    w: usize,
    h: usize,
    rows: Vec<u32>,
    cols: Vec<u32>,
    fleet: Fleet,
    /// Revealed cells: index and, for ship cells, the shape mask.
    reveals: Vec<(usize, Option<u8>)>,
}

impl Clues {
    fn new(w: usize, h: usize, ship: &[bool], fleet: Fleet) -> Clues {
        let mut rows = vec![0; h];
        let mut cols = vec![0; w];
        for (i, _) in ship.iter().enumerate().filter(|(_, s)| **s) {
            rows[i / w] += 1;
            cols[i % w] += 1;
        }
        Clues { w, h, rows, cols, fleet, reveals: Vec::new() }
    }
}

/// The solver's knowledge: every `set` is a sound deduction (or a supposition
/// being tested), and `bad` marks a contradiction.
#[derive(Clone)]
struct State {
    cells: Vec<u8>,
    /// Ship and unknown cells per line: rows first, then columns.
    ships: Vec<u32>,
    free: Vec<u32>,
    dirty: Vec<usize>,
    unknown: usize,
    bad: bool,
    /// The cells set since last looked at, kept only for [`State::settle`].
    fresh: Option<Vec<usize>>,
}

impl State {
    fn new(c: &Clues) -> State {
        let mut free = vec![c.w as u32; c.h];
        free.resize(c.h + c.w, c.h as u32);
        let mut s = State {
            cells: vec![UNKNOWN; c.w * c.h],
            ships: vec![0; c.h + c.w],
            free,
            dirty: (0..c.h + c.w).collect(),
            unknown: c.w * c.h,
            bad: false,
            fresh: None,
        };
        for &(i, shape) in &c.reveals {
            s.reveal(c, i, shape);
        }
        s
    }

    fn reveal(&mut self, c: &Clues, i: usize, shape: Option<u8>) {
        let Some(m) = shape else { return self.set(c, i, WATER) };
        self.set(c, i, SHIP);
        // A middle piece's axis is found later, from its neighbours.
        if m.count_ones() <= 1 {
            for d in 0..4 {
                if let Some(j) = step(c.w, c.h, i, d) {
                    self.set(c, j, if m & (1 << d) != 0 { SHIP } else { WATER });
                }
            }
        }
    }

    fn set(&mut self, c: &Clues, i: usize, v: u8) {
        if self.cells[i] != UNKNOWN {
            self.bad |= self.cells[i] != v;
            return;
        }
        self.cells[i] = v;
        self.unknown -= 1;
        if let Some(fresh) = &mut self.fresh {
            fresh.push(i);
        }
        let (x, y) = (i % c.w, i / c.w);
        for line in [y, c.h + x] {
            self.free[line] -= 1;
            self.ships[line] += u32::from(v == SHIP);
            self.dirty.push(line);
        }
        if v == SHIP {
            for (dx, dy) in [(0, 2), (2, 0), (0, 0), (2, 2)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 1 && ny >= 1 && nx <= c.w && ny <= c.h {
                    self.set(c, (ny - 1) * c.w + nx - 1, WATER);
                }
            }
        }
    }

    fn line(&mut self, c: &Clues, l: usize) {
        let need = if l < c.h { c.rows[l] } else { c.cols[l - c.h] };
        let (have, free) = (self.ships[l], self.free[l]);
        if have > need || have + free < need {
            self.bad = true;
            return;
        }
        if free == 0 || (have != need && have + free != need) {
            return;
        }
        let v = if have == need { WATER } else { SHIP };
        let (start, stride, n) = if l < c.h { (l * c.w, 1, c.w) } else { (l - c.h, c.w, c.h) };
        for k in 0..n {
            crate::work::tick(1);
            let i = start + k * stride;
            if self.cells[i] == UNKNOWN {
                self.set(c, i, v);
            }
        }
    }

    /// Deduce until nothing more follows. False on a contradiction.
    fn propagate(&mut self, c: &Clues) -> bool {
        loop {
            while let Some(l) = self.dirty.pop() {
                self.line(c, l);
                if self.bad {
                    return false;
                }
            }
            for &(i, shape) in &c.reveals {
                if shape.is_some_and(|m| m.count_ones() == 2) {
                    self.middle(c, i);
                }
            }
            if self.dirty.is_empty() && !self.bad {
                self.fleet(c);
            }
            if self.bad {
                return false;
            }
            if self.dirty.is_empty() {
                return true;
            }
        }
    }

    /// Apply the local rules (line counts, and the revealed middle pieces
    /// marked in `middles`) until nothing more follows from the cells set
    /// since the last call. The work is in proportion to what changed.
    fn settle(&mut self, c: &Clues, middles: &[bool]) {
        loop {
            if let Some(l) = self.dirty.pop() {
                self.line(c, l);
            } else if let Some(i) = self.fresh.as_mut().and_then(Vec::pop) {
                crate::work::tick(1);
                let around = (0..4).filter_map(|d| step(c.w, c.h, i, d));
                for j in around.chain([i]).filter(|&j| middles[j]) {
                    self.middle(c, j);
                }
            } else {
                return;
            }
        }
    }

    /// A middle piece has ship on both sides along one axis.
    fn middle(&mut self, c: &Clues, i: usize) {
        let at = |d: usize| step(c.w, c.h, i, d).map_or(WATER, |j| self.cells[j]);
        let [l, u, r, d] = [at(0), at(1), at(2), at(3)];
        let flat = l == SHIP || r == SHIP || u == WATER || d == WATER;
        let tall = u == SHIP || d == SHIP || l == WATER || r == WATER;
        if flat && tall {
            self.bad = true;
        } else if flat || tall {
            for dir in if flat { [0, 2] } else { [1, 3] } {
                match step(c.w, c.h, i, dir) {
                    Some(j) => self.set(c, j, SHIP),
                    None => self.bad = true,
                }
            }
        }
    }

    /// Rules about the fleet: count the finished ships, stop the longest ones
    /// from growing, and place the longest missing ship if it has no choice.
    fn fleet(&mut self, c: &Clues) {
        let (w, h) = (c.w, c.h);
        let mut done: Fleet = [0; MAX_LEN + 1];
        // Unfinished runs: length and the two cells that would extend them.
        let mut open: Vec<(usize, Vec<usize>)> = Vec::new();
        for i in 0..w * h {
            crate::work::tick(1);
            if self.cells[i] != SHIP || [0, 1].iter().any(|&d| step(w, h, i, d).is_some_and(|j| self.cells[j] == SHIP))
            {
                continue;
            }
            let dir = [2, 3].into_iter().find(|&d| step(w, h, i, d).is_some_and(|j| self.cells[j] == SHIP));
            let mut len = 1;
            let mut end = i;
            if let Some(d) = dir {
                while let Some(j) = step(w, h, end, d).filter(|&j| self.cells[j] == SHIP) {
                    end = j;
                    len += 1;
                }
            }
            let grow: Vec<usize> = match dir {
                Some(d) => [step(w, h, i, d ^ 2), step(w, h, end, d)].into_iter().flatten().collect(),
                None => (0..4).filter_map(|d| step(w, h, i, d)).collect(),
            };
            let grow: Vec<usize> = grow.into_iter().filter(|&j| self.cells[j] == UNKNOWN).collect();
            if len > MAX_LEN {
                self.bad = true;
                return;
            }
            if grow.is_empty() {
                done[len] += 1;
            } else {
                open.push((len, grow));
            }
        }
        if (1..=MAX_LEN).any(|s| done[s] > c.fleet[s]) {
            self.bad = true;
            return;
        }
        let Some(size) = (1..=MAX_LEN).rev().find(|&s| done[s] < c.fleet[s]) else {
            self.bad |= !open.is_empty();
            return;
        };
        for (len, grow) in open {
            if len > size {
                self.bad = true;
            } else if len == size {
                for j in grow {
                    self.set(c, j, WATER);
                }
            }
        }
        if !self.dirty.is_empty() || self.bad {
            return;
        }
        let missing = (c.fleet[size] - done[size]) as usize;
        let mut spots: Vec<(usize, usize)> = Vec::new();
        for down in [false, true] {
            if down && size == 1 {
                break;
            }
            let (bw, bh) = if down { (1, size) } else { (size, 1) };
            let stride = if down { w } else { 1 };
            for y in 0..(h + 1).saturating_sub(bh) {
                for x in 0..(w + 1).saturating_sub(bw) {
                    let i = y * w + x;
                    if self.room(c, i, size, stride) {
                        spots.push((i, stride));
                        if spots.len() > missing {
                            return;
                        }
                    }
                }
            }
        }
        if spots.len() < missing {
            self.bad = true;
            return;
        }
        for (i, stride) in spots {
            for k in 0..size {
                self.set(c, i + k * stride, SHIP);
            }
            let (first, last) = if stride == 1 && size > 1 { (0, 2) } else { (1, 3) };
            let ends = if size == 1 {
                [0, 1, 2, 3].map(|d| step(w, h, i, d))
            } else {
                [step(w, h, i, first), step(w, h, i + (size - 1) * stride, last), None, None]
            };
            for j in ends.into_iter().flatten() {
                self.set(c, j, WATER);
            }
        }
    }

    /// Whether a ship of `size` that is not yet finished could lie at `i`.
    fn room(&self, c: &Clues, i: usize, size: usize, stride: usize) -> bool {
        let (w, h) = (c.w, c.h);
        let along = if size == 1 {
            usize::MAX
        } else if stride == 1 {
            2
        } else {
            3
        };
        let mut unknown = 0;
        let mut open = false;
        for k in 0..size {
            crate::work::tick(1);
            let j = i + k * stride;
            match self.cells[j] {
                WATER => return false,
                UNKNOWN => {
                    unknown += 1;
                    let cross = if along == 2 { c.h + j % w } else { j / w };
                    let need = if cross < h { c.rows[cross] } else { c.cols[cross - h] };
                    if self.ships[cross] >= need {
                        return false;
                    }
                    open = true;
                }
                _ => {}
            }
            for d in 0..4 {
                // Skip the neighbours inside the ship itself.
                let inside = along != usize::MAX && ((d == along && k + 1 < size) || (d == along ^ 2 && k > 0));
                if inside {
                    continue;
                }
                match step(w, h, j, d).map(|n| self.cells[n]) {
                    Some(SHIP) => return false,
                    Some(UNKNOWN) => open = true,
                    _ => {}
                }
            }
        }
        // A single cell has no cross line of its own: check both.
        if size == 1 {
            let (y, x) = (i / w, i % w);
            if unknown == 1 && (self.ships[y] >= c.rows[y] || self.ships[h + x] >= c.cols[x]) {
                return false;
            }
        } else {
            let line = if stride == 1 { i / w } else { h + i % w };
            let need = if line < h { c.rows[line] } else { c.cols[line - h] };
            if self.ships[line] + unknown > need {
                return false;
            }
        }
        open
    }

    /// Deduce as far as possible, supposing single cells where needed.
    fn solve(&mut self, c: &Clues) {
        if !self.propagate(c) {
            return;
        }
        let mut progress = true;
        while progress && self.unknown > 0 {
            progress = false;
            for i in 0..self.cells.len() {
                if self.cells[i] != UNKNOWN {
                    continue;
                }
                for v in [SHIP, WATER] {
                    let mut probe = self.clone();
                    probe.set(c, i, v);
                    if !probe.propagate(c) {
                        self.set(c, i, SHIP + WATER - v);
                        if !self.propagate(c) {
                            return;
                        }
                        progress = true;
                        break;
                    }
                }
            }
        }
    }
}

/// Reveals that make the solution follow by deduction, none of them spare.
fn proven_reveals(w: usize, h: usize, ship: &[bool], fleet: &Fleet, rng: &mut Rng) -> Vec<bool> {
    let shape = |i: usize| ship[i].then(|| mask(w, h, i, |j| ship[j]));
    let mut clues = Clues::new(w, h, ship, *fleet);
    let mut state = State::new(&clues);
    state.solve(&clues);
    while state.unknown > 0 {
        let mut pick = rng.below(state.unknown);
        let i = (0..w * h)
            .find(|&i| {
                let hit = state.cells[i] == UNKNOWN && pick == 0;
                pick -= usize::from(state.cells[i] == UNKNOWN && !hit);
                hit
            })
            .expect("an unknown cell");
        clues.reveals.push((i, shape(i)));
        state.reveal(&clues, i, shape(i));
        state.solve(&clues);
    }
    let mut order = clues.reveals.clone();
    rng.shuffle(&mut order);
    for r in order {
        let at = clues.reveals.iter().position(|&q| q == r).expect("still there");
        clues.reveals.remove(at);
        let mut s = State::new(&clues);
        s.solve(&clues);
        if s.bad || s.unknown > 0 {
            clues.reveals.push(r);
        }
    }
    let mut out = vec![false; w * h];
    for (i, _) in clues.reveals {
        out[i] = true;
    }
    out
}

/// Reveals of ship cells that make the solution follow from line counts,
/// water at the diagonals and the shapes shown, for boards of any size: the
/// ship cells are gone through in random order, and each that does not yet
/// follow is revealed. With all ship cells known the counts leave only water.
fn local_reveals(w: usize, h: usize, ship: &[bool], fleet: &Fleet, rng: &mut Rng) -> Vec<bool> {
    let clues = Clues::new(w, h, ship, *fleet);
    let mut state = State::new(&clues);
    state.fresh = Some(Vec::new());
    let mut middles = vec![false; w * h];
    let mut out = vec![false; w * h];
    state.settle(&clues, &middles);
    let mut order: Vec<usize> = (0..w * h).filter(|&i| ship[i]).collect();
    rng.shuffle(&mut order);
    for i in order {
        if state.cells[i] != UNKNOWN {
            continue;
        }
        out[i] = true;
        let m = mask(w, h, i, |j| ship[j]);
        middles[i] = m.count_ones() == 2;
        state.reveal(&clues, i, Some(m));
        state.settle(&clues, &middles);
    }
    assert!(state.unknown == 0 && !state.bad, "the ship cells and the counts settle every cell");
    out
}

struct Desc {
    w: usize,
    h: usize,
    ship: Vec<bool>,
    revealed: Vec<bool>,
    fleet: Fleet,
}

fn encode(w: usize, h: usize, ship: &[bool], revealed: &[bool], fleet: &Fleet) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    for bits in [ship, revealed] {
        for chunk in bits.chunks(8) {
            out.u8(chunk.iter().enumerate().fold(0, |b, (k, &on)| b | u8::from(on) << k));
        }
    }
    for &n in &fleet[1..] {
        out.var(n as u64);
    }
    out.0
}

fn decode(desc: &[u8]) -> Result<Desc, String> {
    let mut r = Reader::new(desc);
    let w = r.range(MIN_SIDE, MAX_SIDE)?;
    let h = r.range(MIN_SIDE, MAX_SIDE)?;
    let bitmap = |r: &mut Reader| -> Result<Vec<bool>, String> {
        let bytes = r.take((w * h).div_ceil(8))?;
        Ok((0..w * h).map(|i| bytes[i / 8] >> (i % 8) & 1 != 0).collect())
    };
    let ship = bitmap(&mut r)?;
    let revealed = bitmap(&mut r)?;
    let mut fleet = [0; MAX_LEN + 1];
    for n in &mut fleet[1..] {
        *n = r.range(0, w * h)? as u32;
    }
    Ok(Desc { w, h, ship, revealed, fleet })
}

/// One entry of the fleet list under the board.
struct Legend {
    len: usize,
    x: f32,
    y: f32,
}

struct ShipsGame {
    w: usize,
    h: usize,
    cells: Vec<u8>,
    sol: Vec<bool>,
    revealed: Vec<bool>,
    fleet: Fleet,
    rows: Vec<u32>,
    cols: Vec<u32>,
    row_ships: Vec<u32>,
    col_ships: Vec<u32>,
    /// Lines whose count is off.
    off: usize,
    /// Pairs of ship cells touching at a corner.
    diagonal: usize,
    /// Ships on the board by length, unknown cells taken as water.
    found: Fleet,
    /// The winning check, cached until the next move.
    won: Cell<Option<bool>>,
    stroke: Option<u8>,
    legend: Vec<Legend>,
    legend_rows: usize,
}

enum Move {
    Set(usize, u8),
    All(Vec<u8>),
}

impl ShipsGame {
    fn new(d: Desc) -> Result<ShipsGame, String> {
        let Desc { w, h, ship, revealed, fleet } = d;
        let clues = Clues::new(w, h, &ship, fleet);
        let cells = (0..w * h).map(|i| if !revealed[i] { UNKNOWN } else { WATER + u8::from(ship[i]) }).collect();
        let mut legend = Vec::new();
        let (mut x, mut row) = (0.0f32, 0);
        for len in (1..=MAX_LEN).rev().filter(|&s| fleet[s] > 0) {
            let width = legend_width(len, fleet[len]);
            if x > 0.0 && x + width > w as f32 + 1.0 {
                (x, row) = (0.0, row + 1);
            }
            legend.push(Legend { len, x, y: h as f32 + 1.5 + row as f32 * 0.7 });
            x += width;
        }
        let mut game = ShipsGame {
            w,
            h,
            cells,
            sol: ship,
            revealed,
            fleet,
            row_ships: vec![0; h],
            col_ships: vec![0; w],
            rows: clues.rows,
            cols: clues.cols,
            off: 0,
            diagonal: 0,
            found: [0; MAX_LEN + 1],
            won: Cell::new(None),
            stroke: None,
            legend,
            legend_rows: row + 1,
        };
        // The stored solution must be one the rules accept.
        let solution = game.solution();
        let start = std::mem::replace(&mut game.cells, solution);
        game.recount();
        if !game.solved() {
            return Err("puzzle description is corrupt".into());
        }
        game.cells = start;
        game.recount();
        Ok(game)
    }

    fn solution(&self) -> Vec<u8> {
        self.sol.iter().map(|&s| WATER + u8::from(s)).collect()
    }

    fn is_ship(&self, i: usize) -> bool {
        self.cells[i] == SHIP
    }

    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        self.row_ships.fill(0);
        self.col_ships.fill(0);
        self.found = [0; MAX_LEN + 1];
        self.diagonal = 0;
        for i in 0..w * h {
            if self.is_ship(i) {
                self.row_ships[i / w] += 1;
                self.col_ships[i % w] += 1;
                // Count each pair once, from its upper cell.
                self.diagonal += self.corners(i, &[1]);
                if let Some(len) = self.ship_at(i) {
                    self.found[len] += 1;
                }
            }
        }
        self.off = self.rows.iter().zip(&self.row_ships).filter(|(a, b)| a != b).count()
            + self.cols.iter().zip(&self.col_ships).filter(|(a, b)| a != b).count();
        self.won.set(None);
    }

    /// Ship cells diagonal to `i` in the rows `i / w + dy`.
    fn corners(&self, i: usize, dys: &[isize]) -> usize {
        let (x, y) = ((i % self.w) as isize, (i / self.w) as isize);
        let mut n = 0;
        for &dy in dys {
            for dx in [-1, 1] {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 0 && ny >= 0 && (nx as usize) < self.w && (ny as usize) < self.h {
                    n += usize::from(self.is_ship(ny as usize * self.w + nx as usize));
                }
            }
        }
        n
    }

    /// The length of the straight ship starting (leftmost or topmost) at `i`,
    /// if there is one of a length the fleet could hold and no revealed piece
    /// in it says otherwise (so a lone middle piece is not counted a single).
    fn ship_at(&self, i: usize) -> Option<usize> {
        let (w, h) = (self.w, self.h);
        let ship = |d: usize, from: usize| step(w, h, from, d).filter(|&j| self.is_ship(j));
        if !self.is_ship(i) || ship(0, i).is_some() || ship(1, i).is_some() {
            return None;
        }
        let dir = match (ship(2, i), ship(3, i)) {
            (None, None) => return self.as_revealed(i).then_some(1),
            (Some(_), None) => 2,
            (None, Some(_)) => 3,
            _ => return None,
        };
        let (mut at, mut len) = (i, 1);
        loop {
            // No branches off the side of the ship.
            if ship(dir ^ 1, at).is_some() || ship(dir ^ 1 ^ 2, at).is_some() || !self.as_revealed(at) {
                return None;
            }
            match ship(dir, at) {
                Some(j) if len < MAX_LEN => (at, len) = (j, len + 1),
                Some(_) => return None,
                None => return Some(len),
            }
        }
    }

    /// Whether the ship cells around `i` agree with its revealed shape, if it
    /// has one.
    fn as_revealed(&self, i: usize) -> bool {
        if !self.revealed[i] {
            return true;
        }
        let around = mask(self.w, self.h, i, |j| self.is_ship(j));
        let want = mask(self.w, self.h, i, |j| self.sol[j]);
        if want.count_ones() == 2 { around.count_ones() == 2 } else { around == want }
    }

    /// Add (or remove) from `found` every ship that a change at `i` can touch.
    fn tally(&mut self, i: usize, add: bool) {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        let mut count = |x: usize, y: usize| {
            if let Some(len) = self.ship_at(y * w + x) {
                if add {
                    self.found[len] += 1;
                } else {
                    self.found[len] -= 1;
                }
            }
        };
        let (left, right) = (x.saturating_sub(1), (x + 2).min(w));
        let (top, bottom) = (y.saturating_sub(1), (y + 2).min(h));
        for cy in top..bottom {
            for cx in x.saturating_sub(MAX_LEN + 1)..right {
                count(cx, cy);
            }
        }
        // Starts further up, for vertical ships; rows done above are skipped.
        for cy in y.saturating_sub(MAX_LEN + 1)..top {
            for cx in left..right {
                count(cx, cy);
            }
        }
    }

    fn set(&mut self, i: usize, v: u8) {
        let old = self.cells[i];
        let ship_changes = (old == SHIP) != (v == SHIP);
        if ship_changes {
            self.tally(i, false);
        }
        self.cells[i] = v;
        if !ship_changes {
            return;
        }
        self.tally(i, true);
        let add = v == SHIP;
        let (x, y) = (i % self.w, i / self.w);
        for (have, need) in [(&mut self.row_ships[y], self.rows[y]), (&mut self.col_ships[x], self.cols[x])] {
            self.off -= usize::from(*have != need);
            if add {
                *have += 1;
            } else {
                *have -= 1;
            }
            self.off += usize::from(*have != need);
        }
        let n = self.corners(i, &[-1, 1]);
        if add {
            self.diagonal += n;
        } else {
            self.diagonal -= n;
        }
    }

    /// With the counts right and no corner contacts every ship is a straight
    /// run: compare them with the fleet and the revealed shapes.
    fn check(&self) -> bool {
        let (w, h) = (self.w, self.h);
        let mut seen: Fleet = [0; MAX_LEN + 1];
        for i in 0..w * h {
            if !self.is_ship(i) {
                continue;
            }
            if !self.as_revealed(i) {
                return false;
            }
            // Ships start where nothing is to the left or above.
            if mask(w, h, i, |j| self.is_ship(j)) & 3 == 0 {
                match self.ship_at(i) {
                    Some(len) => seen[len] += 1,
                    None => return false,
                }
            }
        }
        seen == self.fleet
    }

    fn click(&mut self, x: f32, y: f32, button: Button) -> Act<Move> {
        self.stroke = None;
        let Some(i) = cell_at(x, y, self.w, self.h) else { return Act::None };
        if self.revealed[i] || button == Button::Middle {
            return Act::None;
        }
        let next = match (self.cells[i], button) {
            (UNKNOWN, Button::Left) | (WATER, Button::Right) => SHIP,
            (SHIP, Button::Left) | (UNKNOWN, _) => WATER,
            _ => UNKNOWN,
        };
        self.stroke = Some(next);
        Act::Move(Move::Set(i, next))
    }

    /// The shape to draw at ship cell `i`: a neighbour mask when the marks
    /// around it settle it, `None` for a plain square.
    fn shape(&self, i: usize) -> Option<u8> {
        let (w, h) = (self.w, self.h);
        if self.revealed[i] {
            return Some(mask(w, h, i, |j| self.sol[j]));
        }
        let ships = mask(w, h, i, |j| self.cells[j] == SHIP);
        let unknown = mask(w, h, i, |j| self.cells[j] == UNKNOWN);
        if ships == 0b0101 || ships == 0b1010 || (unknown == 0 && ships.count_ones() <= 1) { Some(ships) } else { None }
    }
}

fn legend_width(len: usize, count: u32) -> f32 {
    len as f32 * 0.45 + 0.3 * (count.to_string().len() + 1) as f32 + 0.6
}

/// A piece of ship centred in the cell at (x, y), `size` cells across.
fn piece(canvas: &mut Canvas, x: f32, y: f32, size: f32, shape: Option<u8>, color: u32) {
    let (cx, cy) = (x + 0.5, y + 0.5);
    let r = 0.4 * size;
    match shape {
        None => canvas.rect(cx - 0.75 * r, cy - 0.75 * r, 1.5 * r, 1.5 * r, color),
        Some(0) => canvas.disc(cx, cy, r, color),
        Some(m) if m.count_ones() == 1 => {
            canvas.disc(cx, cy, r, color);
            let (dx, dy) = DIRS[m.trailing_zeros() as usize];
            match (dx, dy) {
                (-1, _) => canvas.rect(cx - r, cy - r, r, 2.0 * r, color),
                (1, _) => canvas.rect(cx, cy - r, r, 2.0 * r, color),
                (_, -1) => canvas.rect(cx - r, cy - r, 2.0 * r, r, color),
                _ => canvas.rect(cx - r, cy, 2.0 * r, r, color),
            }
        }
        Some(_) => canvas.rect(cx - r, cy - r, 2.0 * r, 2.0 * r, color),
    }
}

impl Rules for ShipsGame {
    type Move = Move;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 1.0, self.h as f32 + 1.2 + self.legend_rows as f32 * 0.7)
    }

    fn label(&self, mv: &Move) -> Option<String> {
        let Move::Set(i, v) = *mv else { return None };
        let what = match v {
            SHIP => "ship",
            WATER => "water",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i / self.w + 1, i % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        match *input {
            Input::Down { x, y, button } => self.click(x, y, button),
            Input::Drag { x, y, .. } => match (self.stroke, cell_at(x, y, self.w, self.h)) {
                (Some(v), Some(i)) if !self.revealed[i] && self.cells[i] != v => Act::Move(Move::Set(i, v)),
                _ => Act::None,
            },
            Input::Up { .. } => {
                self.stroke = None;
                Act::None
            }
            Input::Key(_) => Act::None,
        }
    }

    fn apply(&mut self, mv: Move) -> Move {
        self.won.set(None);
        match mv {
            Move::Set(i, v) => {
                let old = self.cells[i];
                self.set(i, v);
                Move::Set(i, old)
            }
            Move::All(cells) => {
                let old = std::mem::replace(&mut self.cells, cells);
                self.recount();
                Move::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        if self.off > 0 || self.diagonal > 0 {
            return false;
        }
        let won = self.won.get().unwrap_or_else(|| self.check());
        self.won.set(Some(won));
        won
    }

    fn solve_move(&self) -> Move {
        Move::All(self.solution())
    }

    fn solve_steps(&self) -> Option<Vec<Move>> {
        crate::game::cell_steps(&self.cells, |i, s| crate::game::mark(self.sol[i], s, SHIP, UNKNOWN), Move::Set)
    }

    fn draw(&self, view: &View, t: &Theme, canvas: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = view.cells(w, h);
        let water = tint(PALETTE[1], t.cell, 1, 4);
        let detail = s == 1 && view.scale >= 9.0;
        for y in (y0..y1).step_by(s) {
            // Merge runs of one colour.
            let mut run = (x0, 0u32);
            for x in (x0..x1).step_by(s) {
                let i = y * w + x;
                let color = match self.cells[i] {
                    SHIP if !detail => t.ink,
                    WATER if self.revealed[i] => tint(PALETTE[1], t.given, 1, 4),
                    WATER => water,
                    _ if self.revealed[i] => t.given,
                    _ => t.cell,
                };
                if x == x0 {
                    run = (x, color);
                } else if color != run.1 {
                    canvas.rect(run.0 as f32, y as f32, (x - run.0) as f32, s.min(h - y) as f32, run.1);
                    run = (x, color);
                }
            }
            if x0 < x1 {
                let end = (x0 + (x1 - x0).div_ceil(s) * s).min(w);
                canvas.rect(run.0 as f32, y as f32, (end - run.0) as f32, s.min(h - y) as f32, run.1);
            }
        }
        if detail {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let (fx, fy) = (x as f32, y as f32);
                    match self.cells[i] {
                        SHIP => {
                            let color = if self.corners(i, &[-1, 1]) > 0 { t.err } else { t.ink };
                            piece(canvas, fx, fy, 1.0, self.shape(i), color);
                        }
                        WATER => {
                            let wave = [(0.25, 0.55), (0.375, 0.45), (0.5, 0.55), (0.625, 0.45), (0.75, 0.55)];
                            for p in wave.windows(2) {
                                canvas.line(fx + p[0].0, fy + p[0].1, fx + p[1].0, fy + p[1].1, 0.05, PALETTE[1]);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        canvas.grid(view, t, w, h, 0, 0);
        if s > 1 || view.scale < 9.0 {
            return;
        }
        let number = |canvas: &mut Canvas, x: f32, y: f32, need: u32, have: u32| {
            let color = if have > need {
                t.err
            } else if have == need {
                t.ink_soft
            } else {
                t.ink
            };
            let size = if need < 10 { 0.6 } else { 1.3 / (need.ilog10() + 1) as f32 };
            canvas.num(x, y, size, color, need as u64);
        };
        if view.x1 > w as f32 {
            for y in y0..y1 {
                number(canvas, w as f32 + 0.5, y as f32 + 0.5, self.rows[y], self.row_ships[y]);
            }
        }
        if view.y1 > h as f32 {
            for x in x0..x1 {
                number(canvas, x as f32 + 0.5, h as f32 + 0.5, self.cols[x], self.col_ships[x]);
            }
        }
        for l in &self.legend {
            // A capsule as long as the ship.
            let (first, last) = (l.x + 0.25, l.x + 0.25 + (l.len - 1) as f32 * 0.45);
            canvas.disc(first, l.y, 0.22, t.ink_soft);
            canvas.disc(last, l.y, 0.22, t.ink_soft);
            canvas.rect(first, l.y - 0.22, last - first, 0.44, t.ink_soft);
            let digits = self.fleet[l.len].to_string();
            let x = l.x + l.len as f32 * 0.45 + 0.15 + 0.15 * (digits.len() + 1) as f32;
            canvas.text(x, l.y, 0.5, t.ink, &format!("×{digits}"));
        }
    }

    fn status(&self) -> String {
        let list: Vec<String> = (1..=MAX_LEN)
            .rev()
            .filter(|&s| self.fleet[s] > 0)
            .map(|s| format!("{s}×{} of {}", self.found[s], self.fleet[s]))
            .collect();
        format!("Ships found: {}.", list.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "battleships",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=8,h=8,longest=4", 0x9ff9a41fed7bbc37), ("w=5,h=6,longest=6", 0xc27ddb21044835e2)],
            // A text over the cap and what is shown for it.
            &[("w=5,h=5,longest=8", "w=5,h=5,longest=5"), ("w=5,h=7,longest=8", "w=5,h=7,longest=7")],
        );
    }

    fn make(params: &str, seed: &str) -> (Vec<u8>, Desc) {
        let desc = crate::generate("battleships", params, seed).unwrap();
        let d = decode(&desc).unwrap();
        (desc, d)
    }

    fn click(game: &mut Box<dyn Game>, w: usize, i: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn ships_do_not_touch_and_match_the_fleet() {
        for params in ["w=5,h=5,longest=8", "w=10,h=10,longest=4", "w=30,h=20,longest=4", "w=100,h=70,longest=6"] {
            let (_, d) = make(params, "rules");
            let mut game = ShipsGame::new(d).unwrap();
            game.cells = game.solution();
            game.recount();
            assert_eq!(game.diagonal, 0, "{params}");
            assert_eq!(game.found, game.fleet, "{params}");
            assert!(game.check(), "{params}");
        }
        assert_eq!(fleet_for(10, 10, 4), [0, 4, 3, 2, 1, 0, 0, 0, 0]);
    }

    /// Count the arrangements of the fleet that fit the clues, up to 2.
    fn brute(c: &Clues, ship: &mut Vec<bool>, sizes: &[usize], from: usize, found: &mut usize) {
        let Some((&len, rest)) = sizes.split_first() else {
            let ok = (0..c.h).all(|y| (0..c.w).filter(|&x| ship[y * c.w + x]).count() == c.rows[y] as usize)
                && (0..c.w).all(|x| (0..c.h).filter(|&y| ship[y * c.w + x]).count() == c.cols[x] as usize)
                && c.reveals.iter().all(|&(i, shape)| match shape {
                    None => !ship[i],
                    Some(m) => {
                        let got = mask(c.w, c.h, i, |j| ship[j]);
                        ship[i] && if m.count_ones() == 2 { got.count_ones() == 2 } else { got == m }
                    }
                });
            *found += usize::from(ok);
            return;
        };
        for k in from..c.w * c.h * 2 {
            let (x, y, down) = (k / 2 % c.w, k / 2 / c.w, k % 2 == 1);
            if *found > 1 || (len == 1 && down) || !fits(c.w, c.h, ship, len, x, y, down) {
                continue;
            }
            let cells: Vec<usize> = (0..len).map(|n| if down { (y + n) * c.w + x } else { y * c.w + x + n }).collect();
            cells.iter().for_each(|&i| ship[i] = true);
            let next = if rest.first() == Some(&len) { k + 1 } else { 0 };
            brute(c, ship, rest, next, found);
            cells.iter().for_each(|&i| ship[i] = false);
        }
    }

    /// What a board shows.
    fn clues(d: &Desc) -> Clues {
        let mut c = Clues::new(d.w, d.h, &d.ship, d.fleet);
        for i in (0..d.w * d.h).filter(|&i| d.revealed[i]) {
            c.reveals.push((i, d.ship[i].then(|| mask(d.w, d.h, i, |j| d.ship[j]))));
        }
        c
    }

    /// How many arrangements fit what the board shows, up to 2.
    fn solutions(d: &Desc) -> usize {
        let sizes: Vec<usize> = (1..=MAX_LEN).rev().flat_map(|s| std::iter::repeat_n(s, d.fleet[s] as usize)).collect();
        let mut found = 0;
        brute(&clues(d), &mut vec![false; d.w * d.h], &sizes, 0, &mut found);
        found
    }

    #[test]
    fn small_boards_have_one_solution() {
        for params in ["w=5,h=5,longest=3", "w=6,h=6,longest=3", "w=7,h=6,longest=4"] {
            for seed in 0..8 {
                for unique in ["off", "on"] {
                    let (_, d) = make(&format!("{params},unique={unique}"), &seed.to_string());
                    assert_eq!(solutions(&d), 1, "{params} seed {seed} unique={unique}");
                }
            }
        }
    }

    #[test]
    fn the_local_proof_leaves_one_solution_on_small_boards() {
        // Boards this small are not given to it by the generator.
        for (w, h, longest) in [(5, 5, 3), (6, 6, 3), (7, 6, 4), (5, 8, 4)] {
            for seed in 0..40 {
                let mut rng = Rng::new(seed);
                let (ship, fleet) = place(w, h, &fleet_for(w, h, longest), &mut rng);
                let revealed = local_reveals(w, h, &ship, &fleet, &mut rng);
                let d = Desc { w, h, ship, revealed, fleet };
                assert_eq!(solutions(&d), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn unique_boards_above_the_limit_are_proved() {
        for params in ["w=31,h=25,longest=4", "w=100,h=70,longest=6", "w=5,h=200,longest=8", "w=2000,h=5,longest=4"] {
            for seed in 0..5 {
                let (_, d) = make(&format!("{params},unique=on"), &seed.to_string());
                // The solver of the small boards, without its supposing.
                let c = clues(&d);
                let mut s = State::new(&c);
                assert!(s.propagate(&c) && s.unknown == 0, "{params} seed {seed}");
                assert!(s.cells.iter().zip(&d.ship).all(|(&v, &ship)| (v == SHIP) == ship), "{params} seed {seed}");
                let ships = d.ship.iter().filter(|&&s| s).count();
                let shown = d.ship.iter().zip(&d.revealed).filter(|&(&s, &r)| s && r).count();
                assert!(shown * 4 < ships * 3, "{params} seed {seed}: {shown} of {ships}");
            }
        }
    }

    #[test]
    fn clicking_the_solution_wins_and_status_counts() {
        let (desc, d) = make("w=10,h=10,longest=4", "play");
        let mut game = crate::load("battleships", &desc).unwrap();
        assert!(game.status().contains("of 4"));
        for i in (0..d.w * d.h).filter(|&i| d.ship[i] && !d.revealed[i]) {
            assert!(!game.solved());
            click(&mut game, d.w, i, Button::Left);
        }
        assert!(game.solved());
        assert_eq!(game.status(), "Ships found: 4×1 of 1, 3×2 of 2, 2×3 of 3, 1×4 of 4.");
        assert!(game.undo());
        assert!(!game.solved());
    }

    #[test]
    fn right_counts_with_the_wrong_fleet_do_not_win() {
        // Two ships of length 2 hidden; four single cells give the same counts.
        let at = |cells: [usize; 4]| {
            let mut v = vec![false; 25];
            cells.iter().for_each(|&i| v[i] = true);
            v
        };
        let fleet = [0, 0, 2, 0, 0, 0, 0, 0, 0];
        let desc = encode(5, 5, &at([0, 1, 13, 14]), &[false; 25], &fleet);
        let mut game = crate::load("battleships", &desc).unwrap();
        for i in [0, 3, 11, 14] {
            click(&mut game, 5, i, Button::Left);
        }
        assert!(!game.solved());
        assert_eq!(game.status(), "Ships found: 2×0 of 2.");
        game.restart();
        for i in [0, 1, 13, 14] {
            click(&mut game, 5, i, Button::Left);
        }
        assert!(game.solved());
    }

    #[test]
    fn clicks_cycle_drags_paint_and_counts_follow() {
        let (desc, d) = make("w=15,h=15,longest=5", "marks");
        let mut game = ShipsGame::new(decode(&desc).unwrap()).unwrap();
        let mut rng = Rng::new(3);
        for _ in 0..3000 {
            let i = rng.below(d.w * d.h);
            if !d.revealed[i] {
                game.apply(Move::Set(i, rng.below(3) as u8));
            }
            let kept = (game.off, game.diagonal, game.found);
            game.recount();
            assert_eq!(kept, (game.off, game.diagonal, game.found));
        }
        let mut play = Session::boxed(ShipsGame::new(decode(&desc).unwrap()).unwrap());
        let free = (0..d.w * d.h - 1).find(|&i| !d.revealed[i] && !d.revealed[i + 1] && i % d.w < d.w - 1).unwrap();
        let start = play.status();
        click(&mut play, d.w, free, Button::Right);
        click(&mut play, d.w, free, Button::Right);
        click(&mut play, d.w, free, Button::Right);
        assert_eq!(play.status(), start);
        let (x, y) = ((free % d.w) as f32 + 0.5, (free / d.w) as f32 + 0.5);
        play.input(&Input::Down { x, y, button: Button::Left });
        assert!(play.input(&Input::Drag { x: x + 1.0, y, button: Button::Left }));
    }

    #[test]
    fn boards_without_the_setting_are_as_before() {
        // FNV-1a of boards made before there was a setting for one solution.
        for (params, seed, before) in [
            ("w=6,h=6,longest=3", "a", 0xf8bacc4a6dc7549bu64),
            ("w=10,h=10,longest=4", "b", 0x788da026537f5227),
            ("w=15,h=15,longest=5", "c", 0x34a24abb5a57d473),
            ("w=30,h=25,longest=4", "d", 0x6fd1cd72e280307d),
            ("w=31,h=25,longest=4", "e", 0x2d826757f630a92f),
            ("w=100,h=70,longest=4", "f", 0x9b7ea0976ead8131),
            ("w=1000,h=700,longest=4", "g", 0xcb02771ce9ba9ed5),
        ] {
            for p in [params.to_string(), format!("{params},unique=off")] {
                let desc = crate::generate("battleships", &p, seed).unwrap();
                let hash = desc
                    .iter()
                    .fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
                assert_eq!(hash, before, "{p}");
            }
        }
    }

    #[test]
    fn largest_board_generates_and_solves() {
        let ((), done) = crate::work::counted(|| {
            let (desc, _) = make("w=1000,h=700,longest=4", "big");
            let mut game = crate::load("battleships", &desc).unwrap();
            assert!(!game.solved() && game.solve() && game.solved());
        });
        crate::work::within(done, 2, 1000 * 700);
    }

    #[test]
    fn largest_unique_board_is_proved_with_bounded_work() {
        let ((), done) = crate::work::counted(|| {
            let (desc, _) = make("w=1000,h=700,longest=4,unique=on", "big");
            let mut game = crate::load("battleships", &desc).unwrap();
            assert!(!game.solved() && game.solve() && game.solved());
        });
        crate::work::within(done, 6, 1000 * 700);
    }

    /// Run with `--release -- --ignored --nocapture unique_measures`.
    #[test]
    #[ignore = "a measurement"]
    fn unique_measures() {
        let limit = [("", "w=30,h=25,longest=4,unique=on"), ("", "w=31,h=25,longest=4,unique=on")];
        for (_, params) in Battleships.presets().iter().chain(&limit) {
            for unique in ["off", "on"] {
                let params = params.replace("unique=on", &format!("unique={unique}"));
                let mut times = Vec::new();
                let (mut shown, mut cells, mut shown_ship, mut ships) = (0, 0, 0, 0);
                for seed in 0..5 {
                    let start = std::time::Instant::now();
                    let (_, d) = make(&params, &format!("t{seed}"));
                    times.push(start.elapsed().as_secs_f64() * 1e3);
                    cells += d.w * d.h;
                    shown += d.revealed.iter().filter(|&&r| r).count();
                    ships += d.ship.iter().filter(|&&s| s).count();
                    shown_ship += d.ship.iter().zip(&d.revealed).filter(|&(&s, &r)| s && r).count();
                }
                times.sort_by(f64::total_cmp);
                println!(
                    "{params}: {:.1} ms, {:.1}% of cells shown, {:.0}% of ship cells",
                    times[2],
                    100.0 * shown as f64 / cells as f64,
                    100.0 * shown_ship as f64 / ships as f64
                );
            }
        }
    }
}
