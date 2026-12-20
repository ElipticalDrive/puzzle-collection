//! Pipes: rotate the pieces until they form one network without loose ends.
//!
//! Every cell holds a piece, a set of connections out of its four sides. The
//! pieces start rotated; the player turns them back until every connection
//! meets a connection, none points off the board and all cells hang together
//! in one network. The total number of connections never changes (turning a
//! piece keeps its count), and the generator's network is a spanning tree, so
//! "no loose ends and connected" always means a tree. Any such arrangement
//! wins, not only the generator's.
//!
//! With `wrap` on, the board is a torus: a connection that leaves one edge
//! comes in at the opposite one. Its description starts with a 0 before the
//! sizes; without wrap it is as it was before there was such a thing.
//!
//! With `unique` on, the generator's network is the only arrangement that
//! wins: [`Proof`] deduces the board from its pieces, and where two
//! arrangements fit the network is re-routed on the spot, which keeps the
//! proof made so far, so it costs about as much again as growing the network.
//! Nothing about that is in the description. A wrapped board two cells wide
//! or high always has several solutions (a lone connection along the short
//! way can go round either side), so there the choice does nothing.
//!
//! Everything is linear in the number of cells. A move keeps the number of
//! mismatched edges up to date in constant time; only when that count is
//! zero is a flood fill needed to see whether the network is in one piece.
//! The cells wired to the centre ("powered") are highlighted on boards of up
//! to 2^20 cells; on bigger ones they are not tracked, as that flood would
//! make every click slow.
//!
//! Bits: Right 1, Down 2, Left 4, Up 8, so a clockwise quarter turn is a
//! 4-bit rotate left.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    TileGrid, Tiles, View, Writer,
};

pub struct Pipes;

const MAX_SIDE: usize = 3000;
/// Boards with more cells than this do not track the powered set.
const TRACK_LIMIT: usize = 1 << 20;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;
/// How long a quarter turn takes to show, in milliseconds.
const TURN_MS: u32 = 110;

static WRAP: [&str; 2] = ["off", "on"];
static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 7),
    ParamSpec::choice("wrap", "Wrap around", &WRAP, 0).added(),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

/// Whether a board can be made with one solution. With wrap and a side of 2,
/// two cells join on either side alike: never one solution.
fn can_be_unique(w: usize, h: usize, wrap: bool) -> bool {
    !(wrap && w.min(h) == 2)
}

impl Puzzle for Pipes {
    fn id(&self) -> &'static str {
        "pipes"
    }
    fn name(&self) -> &'static str {
        "Pipes"
    }
    fn blurb(&self) -> &'static str {
        "Rotate the pipe pieces until they all join into one network with no loose ends."
    }
    fn help(&self) -> &'static str {
        "Left-click a piece to turn it counter-clockwise, right-click to turn it clockwise. Every connection must \
         meet a connection, none may point off the board, and all pieces must form one network. With wrap \
         on (dashed frame) a pipe leaving the board comes in at the opposite side instead. Any such \
         arrangement wins, not only the one the puzzle was made from. With unique solution on there is \
         exactly one, at any size, so every piece can be found by reasoning; only with wrap on a board 2 cells \
         wide or high that cannot be and several remain. Pieces wired to the centre square are \
         highlighted; on boards of more than about a million cells that is not tracked and every pipe has the \
         plain colour. Keys: the arrows move a frame, Enter turns its piece \
         counter-clockwise, X clockwise."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,wrap=off,unique=on"),
            ("7x7", "w=7,h=7,wrap=off,unique=on"),
            ("9x9", "w=9,h=9,wrap=off,unique=on"),
            ("7x7 wrap", "w=7,h=7,wrap=on,unique=on"),
            ("13x11", "w=13,h=11,wrap=off,unique=on"),
            ("30x20", "w=30,h=20,wrap=off,unique=on"),
            ("100x70", "w=100,h=70,wrap=off,unique=on"),
            ("1000x700", "w=1000,h=700,wrap=off,unique=on"),
        ]
    }
    fn animated(&self) -> bool {
        true
    }

    fn adjust(&self, p: &mut Params) {
        if !can_be_unique(p.usize("w"), p.usize("h"), p.get("wrap") == 1) {
            p.set("unique", 0);
        }
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let n = w * h;
        let wrap = p.get("wrap") == 1;
        let unique = p.get("unique") == 1 && can_be_unique(w, h, wrap);
        let mut sol = if unique { grow_unique(w, h, wrap, rng)? } else { grow(w, h, wrap, rng) };
        let mut turns: Vec<u8> = (0..n).map(|_| rng.below(4) as u8).collect();
        let cur: Vec<u8> = sol.iter().zip(&turns).map(|(&m, &q)| rot(m, q)).collect();
        if count_mismatches(w, h, wrap, &cur) == 0 && flood_count(w, h, wrap, &cur, n / 2 / w * w + w / 2) == n {
            // Happens to be solved: turn a leaf, which always breaks it.
            let start = rng.below(n);
            let leaf = (0..n).map(|k| (start + k) % n).find(|&i| sol[i].count_ones() == 1).expect("a tree has leaves");
            turns[leaf] = (turns[leaf] + 1) & 3;
        }
        let mut out = Writer::new();
        if wrap {
            out.var(0);
        }
        out.var(w as u64);
        out.var(h as u64);
        for (m, q) in sol.iter_mut().zip(&turns) {
            out.u8(*m | q << 4);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

/// A clockwise quarter turn is a 4-bit rotate left; `q` quarter turns.
fn rot(m: u8, q: u8) -> u8 {
    let q = q & 3;
    ((m << q) | (m >> (4 - q))) & 15
}

/// The neighbour of cell `i` in direction `d` (0 right, 1 down, 2 left, 3 up).
fn step(w: usize, h: usize, wrap: bool, i: usize, d: usize) -> Option<usize> {
    let (x, y) = (i % w, i / w);
    match d {
        0 if x + 1 < w => Some(i + 1),
        0 => wrap.then(|| i + 1 - w),
        1 if y + 1 < h => Some(i + w),
        1 => wrap.then_some(x),
        2 if x > 0 => Some(i - 1),
        2 => wrap.then(|| i + w - 1),
        _ if y > 0 => Some(i - w),
        _ => wrap.then(|| i + (h - 1) * w),
    }
}

/// Edges whose two sides disagree, plus, without wrap, connections pointing off the board.
fn count_mismatches(w: usize, h: usize, wrap: bool, cur: &[u8]) -> usize {
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let m = cur[i];
            // Off the board is an empty cell.
            let right = if x + 1 < w {
                cur[i + 1]
            } else if wrap {
                cur[i + 1 - w]
            } else {
                0
            };
            let down = if y + 1 < h {
                cur[i + w]
            } else if wrap {
                cur[x]
            } else {
                0
            };
            n += ((m ^ right >> 2) & 1) as usize;
            n += (((m >> 1) ^ down >> 3) & 1) as usize;
            if !wrap && x == 0 {
                n += (m >> 2 & 1) as usize;
            }
            if !wrap && y == 0 {
                n += (m >> 3 & 1) as usize;
            }
        }
    }
    n
}

/// Mismatches among the four edges of cell `i`.
fn cell_mismatches(w: usize, h: usize, wrap: bool, cur: &[u8], i: usize) -> usize {
    let m = cur[i];
    let mut n = 0;
    for d in 0..4 {
        let mine = (m >> d) & 1;
        let theirs = step(w, h, wrap, i, d).map_or(0, |j| (cur[j] >> ((d + 2) & 3)) & 1);
        n += (mine != theirs) as usize;
    }
    n
}

/// Flood from `start` through matched edges; marks `seen`, returns how many.
fn flood(w: usize, h: usize, wrap: bool, cur: &[u8], start: usize, seen: &mut [bool]) -> usize {
    let mut stack = vec![start as u32];
    seen[start] = true;
    let mut count = 0;
    while let Some(i) = stack.pop() {
        let i = i as usize;
        count += 1;
        for d in 0..4 {
            if cur[i] >> d & 1 == 0 {
                continue;
            }
            if let Some(j) = step(w, h, wrap, i, d)
                && !seen[j]
                && cur[j] >> ((d + 2) & 3) & 1 == 1
            {
                seen[j] = true;
                stack.push(j as u32);
            }
        }
    }
    count
}

fn flood_count(w: usize, h: usize, wrap: bool, cur: &[u8], start: usize) -> usize {
    flood(w, h, wrap, cur, start, &mut vec![false; w * h])
}

/// A random spanning tree grown from the centre cell, as masks.
fn grow(w: usize, h: usize, wrap: bool, rng: &mut Rng) -> Vec<u8> {
    let n = w * h;
    let mut masks = vec![0u8; n];
    let mut seen = vec![false; n];
    let centre = h / 2 * w + w / 2;
    seen[centre] = true;
    let mut frontier = vec![centre as u32];
    // Each step either claims one cell or retires one frontier entry.
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let mut free = [(0usize, 0usize); 4];
        let mut m = 0;
        for d in 0..4 {
            if let Some(j) = step(w, h, wrap, i, d).filter(|&j| !seen[j]) {
                free[m] = (j, d);
                m += 1;
            }
        }
        if m == 0 {
            frontier.swap_remove(f);
            continue;
        }
        let (j, d) = free[rng.below(m)];
        seen[j] = true;
        masks[i] |= 1 << d;
        masks[j] |= 1 << ((d + 2) & 3);
        frontier.push(j as u32);
    }
    masks
}

/// What is known of a cell's four sides: a connection in the low four bits, none in the high four.
const fn sides(yes: u8, no: u8) -> u8 {
    yes | no << 4
}

/// No way to turn the piece fits what is known.
const CONFLICT: u8 = 0xFF;

/// `FORCED[piece][known]`: what is known once the turns of the piece that do
/// not fit are struck out, or [`CONFLICT`].
static FORCED: [[u8; 256]; 16] = {
    let mut table = [[CONFLICT; 256]; 16];
    let mut m = 0;
    while m < 16 {
        let mut known = 0;
        while known < 256 {
            let (yes, no) = (known as u8 & 15, known as u8 >> 4);
            let (mut all, mut any, mut q) = (15, 0, 0);
            while q < 4 {
                let turned = (m << q | m >> (4 - q)) as u8 & 15;
                if turned & yes == yes && turned & no == 0 {
                    all &= turned;
                    any |= turned;
                }
                q += 1;
            }
            if any != 0 {
                table[m][known] = sides(all, !any & 15);
            }
            known += 1;
        }
        m += 1;
    }
    table
};

/// Cells one trial may look at before it is given up.
const TRIAL_CELLS: usize = 400;

/// A proof, growing step by step, that the pieces of a board have one solution.
///
/// What is known is the state of sides, never a guess. A side becomes known
/// - from the turns of a piece that fit its known sides,
/// - as none where a connection would close a loop,
/// - as none where it would finish a group of cells that is not the whole board,
/// - as the opposite of a trial that ends in a contradiction.
///
/// Where this stops short, the network is re-routed there. A piece a step was
/// drawn from is `used` and keeps its shape, so every step holds for the new
/// network as well and the proof goes on from where it was.
struct Proof<'a> {
    w: usize,
    h: usize,
    wrap: bool,
    /// The pieces. Turned any way for [`Proof::decide`]; the network for [`Proof::repair`].
    net: &'a mut [u8],
    known: Vec<u8>,
    used: Vec<bool>,
    /// Groups of cells joined by known connections (union by size): the parent,
    /// and at the root the cells and the ends still to be connected.
    parent: Vec<u32>,
    size: Vec<u32>,
    ends: Vec<u32>,
    /// Cells whose sides changed.
    todo: Vec<u32>,
    /// Groups are kept up to date; off in the first pass.
    grouped: bool,
    /// Bends with one axis known, whose open end is not drawn from until
    /// nothing else helps: drawing uses the bend, and two used bends side by
    /// side can leave a ring nothing can re-route.
    half: Vec<u32>,
    draw_half: bool,
    /// In a trial: what to put back, and the cells looked at.
    trial: bool,
    sides_before: Vec<(u32, u8)>,
    joined: Vec<(u32, u32)>,
}

impl<'a> Proof<'a> {
    fn new(w: usize, h: usize, wrap: bool, net: &'a mut [u8]) -> Self {
        let n = w * h;
        let mut known = vec![0; n];
        if !wrap {
            for x in 0..w {
                known[x] |= sides(0, 8);
                known[n - 1 - x] |= sides(0, 2);
            }
            for y in 0..h {
                known[y * w] |= sides(0, 4);
                known[y * w + w - 1] |= sides(0, 1);
            }
        }
        Proof {
            w,
            h,
            wrap,
            net,
            known,
            used: vec![false; n],
            parent: Vec::new(),
            size: Vec::new(),
            ends: Vec::new(),
            todo: Vec::new(),
            grouped: false,
            half: Vec::new(),
            draw_half: false,
            trial: false,
            sides_before: Vec::new(),
            joined: Vec::new(),
        }
    }

    fn next(&self, i: usize, d: usize) -> usize {
        step(self.w, self.h, self.wrap, i, d).expect("sides on the frame are known")
    }

    /// The sides of `i` nothing is known of.
    fn unknown(&self, i: usize) -> u8 {
        !(self.known[i] | self.known[i] >> 4) & 15
    }

    fn root(&mut self, i: usize) -> usize {
        let mut i = i as u32;
        loop {
            let up = self.parent[i as usize];
            if up == i {
                return i as usize;
            }
            let over = self.parent[up as usize];
            if !self.trial {
                self.parent[i as usize] = over;
            }
            i = over;
        }
    }

    /// Join the groups of two cells now connected; false if that is a loop or cuts off a group.
    fn join(&mut self, i: usize, j: usize) -> bool {
        let (mut a, mut b) = (self.root(i), self.root(j));
        if a == b {
            return false;
        }
        if self.size[a] < self.size[b] {
            (a, b) = (b, a);
        }
        if self.trial {
            self.joined.push((a as u32, b as u32));
        }
        self.parent[b] = a as u32;
        self.size[a] += self.size[b];
        // Never below 0: both cells had an end left for this connection.
        self.ends[a] = self.ends[a] + self.ends[b] - 2;
        self.ends[a] > 0 || self.size[a] as usize == self.net.len()
    }

    fn learn(&mut self, i: usize, what: u8) {
        if self.trial {
            self.sides_before.push((i as u32, self.known[i]));
        }
        self.known[i] |= what;
    }

    /// Settle side `d` of cell `i`, so far unknown; false on a contradiction.
    fn settle(&mut self, i: usize, d: usize, connected: bool) -> bool {
        let j = self.next(i, d);
        let shift = if connected { 0 } else { 4 };
        self.learn(i, 1 << d << shift);
        self.learn(j, 1 << (d ^ 2) << shift);
        self.todo.push(j as u32);
        !(connected && self.grouped) || self.join(i, j)
    }

    /// Draw what follows at cell `i`; false on a contradiction.
    fn look(&mut self, i: usize) -> bool {
        let known = self.known[i];
        let now = FORCED[self.net[i] as usize][known as usize];
        if now == CONFLICT {
            return false;
        }
        let mut new = now & !known;
        if new != 0 && !self.draw_half && !self.trial && (now | now >> 4) & 15 != 15 {
            self.half.push(i as u32);
            new = 0;
        }
        if new != 0 {
            self.used[i] = true;
            while new != 0 {
                let bit = new.trailing_zeros() as usize;
                new &= new - 1;
                if !self.settle(i, bit & 3, bit < 4) {
                    return false;
                }
            }
        }
        if !self.grouped {
            return true;
        }
        let mut open = self.unknown(i);
        while open != 0 {
            let d = open.trailing_zeros() as usize;
            open &= open - 1;
            let j = self.next(i, d);
            let (a, b) = (self.root(i), self.root(j));
            let cut_off = self.ends[a] + self.ends[b] == 2 && ((self.size[a] + self.size[b]) as usize) < self.net.len();
            if a == b || cut_off {
                if a != b {
                    self.used[i] = true;
                    self.used[j] = true;
                }
                self.settle(i, d, false);
                self.todo.push(i as u32);
            }
        }
        true
    }

    /// Follow up everything in `todo`; false on a contradiction.
    fn follow(&mut self) -> bool {
        while let Some(i) = self.todo.pop() {
            if !self.look(i as usize) {
                self.todo.clear();
                return false;
            }
            if self.trial && self.sides_before.len() > TRIAL_CELLS {
                self.todo.clear();
                return true;
            }
        }
        true
    }

    /// What the pieces alone say, then the groups that makes. Returns the open cells.
    fn begin(&mut self) -> Vec<u32> {
        let n = self.net.len();
        for i in 0..n {
            let fits = self.look(i) && self.follow();
            debug_assert!(fits, "the board has a solution");
        }
        self.parent = (0..n as u32).collect();
        self.size = vec![1; n];
        self.ends = self.net.iter().map(|m| m.count_ones()).collect();
        self.grouped = true;
        let mut open = Vec::new();
        for i in 0..n {
            for d in 0..2 {
                if self.known[i] >> d & 1 == 1 {
                    let j = self.next(i, d);
                    self.join(i, j);
                }
            }
            if self.unknown(i) != 0 {
                open.push(i as u32);
            }
        }
        open
    }

    /// Draw from the bends put off so far; whether that gave anything.
    fn draw_halves(&mut self) -> bool {
        let mut further = false;
        for i in std::mem::take(&mut self.half) {
            let i = i as usize;
            let known = self.known[i];
            if FORCED[self.net[i] as usize][known as usize] != known {
                self.draw_half = true;
                let fits = self.look(i);
                self.draw_half = false;
                let fits = fits && self.follow();
                debug_assert!(fits, "the board has a solution");
                further = true;
            }
        }
        further
    }

    /// Look at the open cells until that says nothing new; drops those settled.
    fn deduce(&mut self, open: &mut Vec<u32>) {
        loop {
            let before = open.len();
            open.retain(|&i| {
                let i = i as usize;
                let fits = self.unknown(i) == 0 || self.look(i) && self.follow();
                debug_assert!(fits, "the board has a solution");
                self.unknown(i) != 0
            });
            if open.len() == before {
                return;
            }
        }
    }

    /// Whether side `d` of cell `i` cannot be `connected`, as far as a short trial shows.
    fn refuted(&mut self, i: usize, d: usize, connected: bool) -> bool {
        self.trial = true;
        let fits = self.settle(i, d, connected) && {
            self.todo.push(i as u32);
            self.follow()
        };
        self.todo.clear();
        self.trial = false;
        while let Some((a, b)) = self.joined.pop() {
            let (a, b) = (a as usize, b as usize);
            self.parent[b] = b as u32;
            self.size[a] -= self.size[b];
            self.ends[a] = self.ends[a] + 2 - self.ends[b];
        }
        // The shapes of all cells the trial came to count as used if it shows something.
        while let Some((c, known)) = self.sides_before.pop() {
            self.known[c as usize] = known;
            if !fits {
                self.used[c as usize] = true;
            }
        }
        !fits
    }

    /// Re-route one connection at cell `i`, the last end of its group: it goes
    /// to another neighbour instead, which is a spanning tree again. With
    /// `gain` only if a side becomes known by that.
    fn reroute(&mut self, i: usize, gain: bool, rng: &mut Rng) -> bool {
        let open = self.unknown(i);
        let a = self.root(i);
        if open == 0 || self.ends[a] != 1 {
            return false;
        }
        let from = (self.net[i] & open).trailing_zeros() as usize;
        let p = self.next(i, from);
        if self.used[p] {
            return false;
        }
        let less = self.net[p] ^ 1 << (from ^ 2);
        let first = rng.below(4);
        for d in (first..first + 4).map(|d| d & 3) {
            if d == from || open >> d & 1 == 0 {
                continue;
            }
            let b = self.next(i, d);
            let moved = self.net[i] ^ (1 << from | 1 << d);
            let same = (0..4).any(|q| rot(moved, q) == self.net[i]);
            if self.used[b] || b == p || self.used[i] && !same || self.root(b) == a {
                continue;
            }
            let more = self.net[b] | 1 << (d ^ 2);
            let says = |m: u8, c: usize| FORCED[m as usize][self.known[c] as usize] != self.known[c];
            if gain && !says(moved, i) && !says(less, p) && !says(more, b) {
                continue;
            }
            (self.net[i], self.net[p], self.net[b]) = (moved, less, more);
            let (from_group, to_group) = (self.root(p), self.root(b));
            self.ends[from_group] -= 1;
            self.ends[to_group] += 1;
            self.todo.extend([i as u32, p as u32, b as u32]);
            let fits = self.follow();
            debug_assert!(fits, "the network is a solution");
            return true;
        }
        false
    }

    /// Settle the open cells by trials where looking is not enough. Returns
    /// whether it got further. With `truth` the pieces stand as in the
    /// solution, so only the opposite of it is worth a trial.
    fn tries(&mut self, open: &[u32], truth: bool) -> bool {
        let mut further = false;
        for &i in open {
            let i = i as usize;
            for d in 0..4 {
                if self.unknown(i) >> d & 1 == 0 {
                    continue;
                }
                let stands = self.net[i] >> d & 1 == 1;
                let wrong = if self.refuted(i, d, !stands) {
                    !stands
                } else if !truth && self.refuted(i, d, stands) {
                    stands
                } else {
                    continue;
                };
                let fits = self.settle(i, d, !wrong) && {
                    self.todo.push(i as u32);
                    self.follow()
                };
                debug_assert!(fits, "the board has a solution");
                further = true;
            }
        }
        further
    }

    /// Prove what can be proven of the pieces as they are: the cells left open.
    #[cfg(test)]
    fn decide(&mut self) -> Vec<u32> {
        let mut open = self.begin();
        loop {
            self.deduce(&mut open);
            if open.is_empty() || !(self.draw_halves() || self.tries(&open, false)) {
                return open;
            }
        }
    }

    /// Prove the network is the only solution, re-routing it where it is not:
    /// the cells where neither helped.
    fn repair(&mut self, rng: &mut Rng) -> Vec<u32> {
        let mut open = self.begin();
        let mut wandered = 0;
        loop {
            self.deduce(&mut open);
            if open.is_empty() {
                return open;
            }
            let mut further = false;
            for &i in &open {
                further |= self.reroute(i as usize, true, rng);
            }
            if further || self.draw_halves() || self.tries(&open, true) {
                continue;
            }
            // Nothing helps at once: wander.
            wandered += 1;
            for &i in &open {
                further |= self.reroute(i as usize, false, rng);
            }
            if !further || wandered > WANDER {
                return open;
            }
        }
    }
}

/// Rounds of re-routing without a gain before the proof is started afresh.
const WANDER: usize = 24;
/// Proofs started afresh before another network is grown, and networks grown.
const PROOFS: usize = 60;
const NETWORKS: usize = 200;

/// A spanning tree whose pieces have no other solution.
fn grow_unique(w: usize, h: usize, wrap: bool, rng: &mut Rng) -> Result<Vec<u8>, String> {
    for _ in 0..NETWORKS {
        let mut net = grow(w, h, wrap, rng);
        for _ in 0..PROOFS {
            let open = Proof::new(w, h, wrap, &mut net).repair(rng);
            if open.is_empty() {
                return Ok(net);
            }
            for &i in &open {
                shake(w, h, wrap, &mut net, i as usize, rng);
            }
        }
    }
    Err("no board with one solution found; try another seed or size".to_string())
}

/// Move a leaf of the network near cell `i` to another neighbour, if one is found.
fn shake(w: usize, h: usize, wrap: bool, net: &mut [u8], i: usize, rng: &mut Rng) {
    let mut at = i;
    for _ in 0..8 {
        if net[at].count_ones() == 1 {
            let from = net[at].trailing_zeros() as usize;
            let d = rng.below(4);
            if let Some(to) = step(w, h, wrap, at, d).filter(|_| d != from) {
                let old = step(w, h, wrap, at, from).expect("a connection leads to a cell");
                net[old] ^= 1 << (from ^ 2);
                net[to] |= 1 << (d ^ 2);
                net[at] = 1 << d;
                return;
            }
        }
        at = step(w, h, wrap, at, rng.below(4)).unwrap_or(at);
    }
}

fn parse(desc: &[u8]) -> Result<PipesGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let mut w = r.range(0, MAX_SIDE)?;
    let wrap = w == 0;
    if wrap {
        w = r.range(2, MAX_SIDE)?;
    } else if w < 2 {
        return Err(corrupt());
    }
    let h = r.range(2, MAX_SIDE)?;
    let n = w * h;
    let bytes = r.take(n)?;
    if bytes.iter().any(|&b| b >> 6 != 0) {
        return Err(corrupt());
    }
    let sol: Vec<u8> = bytes.iter().map(|&b| b & 15).collect();
    let cur: Vec<u8> = bytes.iter().map(|&b| rot(b & 15, b >> 4)).collect();
    // The stored solution must be a spanning tree: no mismatches, n-1 edges, connected.
    let source = h / 2 * w + w / 2;
    let ends: usize = sol.iter().map(|m| m.count_ones() as usize).sum();
    if ends != 2 * (n - 1) || count_mismatches(w, h, wrap, &sol) != 0 || flood_count(w, h, wrap, &sol, source) != n {
        return Err(corrupt());
    }
    let mism = count_mismatches(w, h, wrap, &cur);
    let powered = if n <= TRACK_LIMIT { vec![false; n] } else { Vec::new() };
    let mut game = PipesGame {
        w,
        h,
        wrap,
        cur,
        sol,
        mism,
        powered,
        lit: 0,
        solved: false,
        batch: false,
        source,
        turned: None,
        cursor: Cursor::new(w, h).wrapping(wrap),
    };
    game.refresh();
    Ok(game)
}

struct PipesGame {
    w: usize,
    h: usize,
    /// Whether opposite edges join up.
    wrap: bool,
    /// Current mask of every cell.
    cur: Vec<u8>,
    /// The generator's network, what Solve restores.
    sol: Vec<u8>,
    /// Mismatched edges, as in [`count_mismatches`].
    mism: usize,
    /// Cells wired to the source; empty when the board is too big to track.
    powered: Vec<bool>,
    lit: usize,
    solved: bool,
    /// Several moves are being applied: whether they solve is looked at after the last.
    batch: bool,
    source: usize,
    /// The cell last turned and its quarter turns, clockwise positive, for
    /// the animation.
    turned: Option<(u32, i8)>,
    cursor: Cursor,
}

enum PipesMove {
    /// Turn a cell by this many clockwise quarter turns.
    Turn(u32, u8),
    /// Replace every mask.
    All(Vec<u8>),
}

impl PipesGame {
    fn click(&self, i: usize, button: Button) -> Act<PipesMove> {
        match button {
            Button::Left => Act::Move(PipesMove::Turn(i as u32, 3)),
            Button::Right => Act::Move(PipesMove::Turn(i as u32, 1)),
            Button::Middle => Act::None,
        }
    }

    fn tracked(&self) -> bool {
        !self.powered.is_empty()
    }

    /// Recompute the powered set and the cached solved flag.
    fn refresh(&mut self) {
        if self.batch {
            return;
        }
        let n = self.w * self.h;
        if self.tracked() {
            self.powered.fill(false);
            self.lit = flood(self.w, self.h, self.wrap, &self.cur, self.source, &mut self.powered);
            self.solved = self.mism == 0 && self.lit == n;
        } else {
            self.solved = self.mism == 0 && flood_count(self.w, self.h, self.wrap, &self.cur, self.source) == n;
        }
    }

    fn colour(&self, i: usize, t: &Theme) -> u32 {
        if self.tracked() && self.powered[i] { t.accent } else { t.ink_soft }
    }

    /// The board with the last piece turned still `left` of its turn short of
    /// where it now points (0: at rest). Colours are always those after the
    /// move, so the turn shows what it will connect.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        if self.wrap {
            if s == 1 && v.scale >= DETAIL_SCALE {
                for x in x0..=x1 {
                    c.line(x as f32, y0 as f32, x as f32, y1 as f32, 0.0, t.grid);
                }
                for y in y0..=y1 {
                    c.line(x0 as f32, y as f32, x1 as f32, y as f32, 0.0, t.grid);
                }
            }
            open_frame(v, t, c, w, h);
        } else {
            c.grid(v, t, w, h, 0, 0);
        }
        if s > 1 || v.scale < DETAIL_SCALE {
            // Flat samples, merged into runs of equal colour.
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let colour = self.colour(y * w + x, t);
                    let start = x;
                    x += s;
                    while x < x1 && self.colour(y * w + x, t) == colour {
                        x += s;
                    }
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let short = match self.turned {
                    Some((cell, quarters)) if cell as usize == i => quarters as f32 * left,
                    _ => 0.0,
                };
                piece(c, t, (x as f32, y as f32), self.tile(i), short);
            }
        }
    }

    /// The picture cell `i` shows: its mask, with [`LIT`] and [`SOURCE`].
    fn tile(&self, i: usize) -> u16 {
        let lit = self.tracked() && self.powered[i];
        self.cur[i] as u16 | if lit { LIT } else { 0 } | if i == self.source { SOURCE } else { 0 }
    }
}

/// A tile of a powered piece, and of the centre's. A tile without a connection is an empty cell.
const LIT: u16 = 16;
const SOURCE: u16 = 32;

/// The piece of a tile in the cell with its corner at (`x`, `y`), still `short`
/// clockwise quarter turns short of where it points.
fn piece(c: &mut Canvas, t: &Theme, (x, y): (f32, f32), tile: u16, short: f32) {
    let colour = if tile & LIT != 0 { t.accent } else { t.ink_soft };
    let m = tile & 15;
    let (cx, cy) = (x + 0.5, y + 0.5);
    let mut ends = [(x + 1.0, cy), (cx, y + 1.0), (x, cy), (cx, y)];
    if short != 0.0 {
        for (d, end) in ends.iter_mut().enumerate() {
            let angle = (d as f32 - short) * std::f32::consts::FRAC_PI_2;
            *end = (cx + 0.5 * angle.cos(), cy + 0.5 * angle.sin());
        }
    }
    for (d, (ex, ey)) in ends.into_iter().enumerate() {
        if m >> d & 1 == 1 {
            c.line(cx, cy, ex, ey, 0.2, colour);
        }
    }
    c.disc(cx, cy, if m.count_ones() == 1 { 0.19 } else { 0.12 }, colour);
    if tile & SOURCE != 0 {
        c.rect(cx - 0.17, cy - 0.17, 0.34, 0.34, t.ink);
    }
}

/// The frame of a board whose edges join up: dashed, open in the middle of each
/// cell's side where a pipe goes through. Zoomed out, a thin line.
fn open_frame(v: &View, t: &Theme, c: &mut Canvas, w: usize, h: usize) {
    let (x0, y0, x1, y1, s) = v.cells(w, h);
    let (fw, fh) = (w as f32, h as f32);
    if s > 1 || v.scale < DETAIL_SCALE {
        for (ax, ay, bx, by) in [(0.0, 0.0, fw, 0.0), (0.0, fh, fw, fh), (0.0, 0.0, 0.0, fh), (fw, 0.0, fw, fh)] {
            c.line(ax, ay, bx, by, 0.0, t.grid);
        }
        return;
    }
    let dash = |at: usize, end: f32| ((at as f32 - 0.22).max(0.0), (at as f32 + 0.22).min(end));
    for x in x0..=x1 {
        let (a, b) = dash(x, fw);
        for (y, seen) in [(0.0, y0 == 0), (fh, y1 == h)] {
            if seen {
                c.line(a, y, b, y, 0.07, t.grid_bold);
            }
        }
    }
    for y in y0..=y1 {
        let (a, b) = dash(y, fh);
        for (x, seen) in [(0.0, x0 == 0), (fw, x1 == w)] {
            if seen {
                c.line(x, a, x, b, 0.07, t.grid_bold);
            }
        }
    }
}

impl Tiles for PipesGame {
    fn grid(&self) -> TileGrid {
        TileGrid { x: 0.0, y: 0.0, w: self.w, h: self.h }
    }

    fn count(&self) -> usize {
        64
    }

    fn draw_tile(&self, tile: usize, t: &Theme, c: &mut Canvas) {
        c.rect(0.0, 0.0, 1.0, 1.0, t.cell);
        for at in [0.0, 1.0] {
            c.line(at, 0.0, at, 1.0, 0.0, t.grid);
            c.line(0.0, at, 1.0, at, 0.0, t.grid);
        }
        if tile & 15 != 0 {
            piece(c, t, (0.0, 0.0), tile as u16, 0.0);
        }
    }

    fn row(&self, y: usize, x0: usize, moving: bool, out: &mut [u16]) {
        let from = y * self.w + x0;
        let cells = from..from + out.len();
        for (out, &m) in out.iter_mut().zip(&self.cur[cells.clone()]) {
            *out = m as u16;
        }
        if self.tracked() {
            for (out, &lit) in out.iter_mut().zip(&self.powered[cells.clone()]) {
                *out |= lit as u16 * LIT;
            }
        }
        if cells.contains(&self.source) {
            out[self.source - from] |= SOURCE;
        }
        if let Some((cell, _)) = self.turned
            && moving
            && cells.contains(&(cell as usize))
        {
            out[cell as usize - from] = 0;
        }
    }

    fn draw_over(&self, v: &View, theme: &Theme, c: &mut Canvas, t: f32) {
        if self.wrap {
            open_frame(v, theme, c, self.w, self.h);
        } else {
            c.frame(theme, self.w, self.h);
        }
        if let Some((cell, quarters)) = self.turned
            && t < 1.0
        {
            let i = cell as usize;
            let corner = ((i % self.w) as f32, (i / self.w) as f32);
            piece(c, theme, corner, self.tile(i), quarters as f32 * (1.0 - t));
        }
        self.cursor.draw(v, theme, c);
    }
}

impl Rules for PipesGame {
    type Move = PipesMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<PipesMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &PipesMove) -> Option<String> {
        let PipesMove::Turn(i, q) = *mv else { return None };
        // A move of the player's is one quarter turn.
        let way = if q & 3 == 1 { "right" } else { "left" };
        Some(format!("r{}c{} turned {way}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn apply(&mut self, mv: PipesMove) -> PipesMove {
        match mv {
            PipesMove::Turn(i, q) => {
                let cell = i as usize;
                let old = self.cur[cell];
                let new = rot(old, q);
                if new != old {
                    let before = cell_mismatches(self.w, self.h, self.wrap, &self.cur, cell);
                    self.cur[cell] = new;
                    let after = cell_mismatches(self.w, self.h, self.wrap, &self.cur, cell);
                    self.mism = self.mism + after - before;
                    self.refresh();
                }
                self.turned = match q & 3 {
                    0 => None,
                    3 => Some((i, -1)),
                    q => Some((i, q as i8)),
                };
                PipesMove::Turn(i, 4 - (q & 3))
            }
            PipesMove::All(new) => {
                let old = std::mem::replace(&mut self.cur, new);
                self.mism = count_mismatches(self.w, self.h, self.wrap, &self.cur);
                self.refresh();
                self.turned = None;
                PipesMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.solved
    }

    fn solve_move(&self) -> PipesMove {
        PipesMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<PipesMove>> {
        let turn = |i: usize| (1..4).find(|&q| rot(self.cur[i], q) == self.sol[i]);
        let wrong = (0..self.cur.len()).filter(|&i| self.cur[i] != self.sol[i]);
        wrong.map(|i| turn(i).map(|q| PipesMove::Turn(i as u32, q))).collect()
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
        self.refresh();
    }

    fn status(&self) -> String {
        if self.tracked() {
            format!("{} of {} cells connected", self.lit, self.w * self.h)
        } else {
            format!("{} loose end{}", self.mism, if self.mism == 1 { "" } else { "s" })
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 0.0);
        self.cursor.draw(v, t, c);
    }

    fn tiles(&self) -> Option<&dyn Tiles> {
        Some(self)
    }

    fn anim_ms(&self) -> u32 {
        if self.turned.is_some() { TURN_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
        self.cursor.draw(v, th, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "pipes",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[
                ("w=5,h=5,wrap=on,unique=on", 0x4e5761679f07244a),
                ("w=2,h=5,wrap=off,unique=on", 0x52d3eeb21c50db3d),
                ("w=2,h=4,wrap=on,unique=off", 0xcc6a9e3906aebfa7),
            ],
            // A text over the cap and what is shown for it.
            &[("w=2,h=4,wrap=on,unique=on", "w=2,h=4,wrap=on,unique=off")],
        );
    }

    fn desc(w: usize, h: usize, seed: &str) -> Vec<u8> {
        generate("pipes", &format!("w={w},h={h}"), seed).unwrap()
    }

    #[test]
    fn solution_is_a_spanning_tree_and_the_start_is_unsolved() {
        for (w, h) in [(2, 2), (3, 2), (5, 5), (7, 7), (13, 11), (30, 20), (2, 40)] {
            for seed in 0..12 {
                let d = desc(w, h, &format!("t{seed}"));
                let g = parse(&d).unwrap();
                let n = w * h;
                assert_eq!(count_mismatches(w, h, false, &g.sol), 0);
                assert_eq!(g.sol.iter().map(|m| m.count_ones() as usize).sum::<usize>(), 2 * (n - 1));
                assert_eq!(flood_count(w, h, false, &g.sol, g.source), n);
                assert!(!g.solved, "{w}x{h} seed {seed} starts solved");
            }
        }
    }

    #[test]
    fn turning_every_cell_back_solves_it() {
        let (w, h) = (6, 5);
        for seed in 0..10 {
            let d = desc(w, h, &format!("c{seed}"));
            let mut game = load("pipes", &d).unwrap();
            let left = |game: &mut Box<dyn Game>, i: usize| {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                game.input(&Input::Down { x, y, button: Button::Left });
                game.input(&Input::Up { x, y, button: Button::Left });
            };
            assert!(!game.solved());
            for i in 0..w * h {
                for _ in 0..d[2 + i] >> 4 {
                    left(&mut game, i);
                }
            }
            assert!(game.solved(), "seed {seed}");
            assert_eq!(game.status(), format!("{} of {} cells connected", w * h, w * h));
            // One cell turned (a corner always has a non-symmetric piece) breaks it.
            let (x, y) = (0.5, 0.5);
            game.input(&Input::Down { x, y, button: Button::Right });
            assert!(!game.solved());
            assert!(game.undo());
            assert!(game.solved());
            // Four clockwise turns bring it back.
            for k in 0..4 {
                game.input(&Input::Down { x, y, button: Button::Right });
                assert_eq!(game.solved(), k == 3);
            }
        }
    }

    type Edge = ((usize, usize), (usize, usize));

    /// Masks of a 4x4 board from a list of edges between (x, y) cells.
    fn network(edges: &[Edge]) -> Vec<u8> {
        let mut masks = vec![0u8; 16];
        for &((x1, y1), (x2, y2)) in edges {
            let d = match (x2 as i32 - x1 as i32, y2 as i32 - y1 as i32) {
                (1, 0) => 0,
                (0, 1) => 1,
                (-1, 0) => 2,
                _ => 3,
            };
            masks[y1 * 4 + x1] |= 1 << d;
            masks[y2 * 4 + x2] |= 1 << ((d + 2) & 3);
        }
        masks
    }

    #[test]
    fn any_valid_network_counts() {
        // Two trees with the same piece at every cell up to rotation: the 2-switch
        // ab,cd -> ac,bd with a=(1,1) b=(1,2) c=(2,1) d=(2,2) keeps every
        // degree and shape because b and c are T pieces either way.
        let common = [
            ((1, 2), (1, 3)),
            ((1, 3), (2, 3)),
            ((2, 3), (3, 3)),
            ((3, 3), (3, 2)),
            ((3, 2), (3, 1)),
            ((3, 1), (2, 1)),
            ((1, 2), (0, 2)),
            ((2, 1), (2, 0)),
            ((0, 3), (0, 2)),
            ((0, 1), (0, 2)),
            ((0, 0), (0, 1)),
            ((1, 0), (0, 0)),
            ((3, 0), (3, 1)),
        ];
        let mut first = common.to_vec();
        first.extend([((1, 1), (1, 2)), ((2, 1), (2, 2))]);
        let mut second = common.to_vec();
        second.extend([((1, 1), (2, 1)), ((1, 2), (2, 2))]);
        let (one, two) = (network(&first), network(&second));
        assert_ne!(one, two);
        let mut d = vec![4, 4];
        d.extend(one.iter().map(|&m| m | 1 << 4));
        let mut game = parse(&d).unwrap();
        assert!(!game.solved());
        game.apply(PipesMove::All(two.clone()));
        assert!(game.solved(), "a second valid network is not accepted");
        assert_eq!(game.mism, 0);
        game.apply(PipesMove::Turn(0, 1));
        assert!(!game.solved());
    }

    #[test]
    fn solved_matches_a_brute_force_check_on_small_boards() {
        for (w, h) in [(2, 3), (3, 2), (3, 3)] {
            let n = w * h;
            for seed in 0..8 {
                let d = desc(w, h, &format!("alt{seed}"));
                let mut game = parse(&d).unwrap();
                let sol = game.sol.clone();
                for code in 0..4usize.pow(n as u32) {
                    let masks: Vec<u8> = (0..n).map(|i| rot(sol[i], (code >> (2 * i)) as u8)).collect();
                    let tree = count_mismatches(w, h, false, &masks) == 0
                        && flood_count(w, h, false, &masks, game.source) == n;
                    game.apply(PipesMove::All(masks));
                    assert_eq!(game.solved(), tree, "{w}x{h} seed {seed} code {code}");
                }
            }
        }
    }

    #[test]
    fn a_2x2_board_is_solved_by_its_one_network() {
        // Path (0,0)-(1,0)-(1,1)-(0,1), all pieces rotated once.
        let sol = [1u8, 6, 1, 4 | 8];
        let mut d = vec![2, 2];
        d.extend(sol.iter().map(|&m| m | 1 << 4));
        let mut game = load("pipes", &d).unwrap();
        assert!(!game.solved());
        for (i, _) in sol.iter().enumerate() {
            let (x, y) = ((i % 2) as f32 + 0.5, (i / 2) as f32 + 0.5);
            game.input(&Input::Down { x, y, button: Button::Left });
        }
        assert!(game.solved());
    }

    #[test]
    fn a_turn_is_seen_halfway_and_ends_at_rest() {
        // Path (0,0)-(1,0)-(1,1)-(0,1), all pieces rotated once: cell 0 points down.
        let mut d = vec![2, 2];
        d.extend([1u8, 6, 1, 12].map(|m| m | 1 << 4));
        let mut g = load("pipes", &d).unwrap();
        let shot = |g: &dyn Game, t: Option<f32>, scale: f32| {
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: 2.0, y1: 2.0, scale }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        // The end of the line out of the first cell's centre.
        let end = |cmds: Vec<f32>| {
            let at = cmds.windows(7).position(|l| l[0] == 2.0 && l[1] == 0.5 && l[2] == 0.5 && l[5] == 0.2).unwrap();
            (cmds[at + 3], cmds[at + 4])
        };
        let near = |(x, y): (f32, f32), (u, v): (f32, f32)| (x - u).abs() < 1e-4 && (y - v).abs() < 1e-4;
        let diagonal = 0.5 + 0.5 * std::f32::consts::FRAC_1_SQRT_2;
        assert_eq!(g.anim_ms(), 0);
        assert!(near(end(shot(&*g, None, 40.0)), (0.5, 1.0)));
        // Counter-clockwise, down to right, by way of down and right.
        g.input(&Input::Down { x: 0.5, y: 0.5, button: Button::Left });
        assert_eq!((g.anim_ms(), g.epoch()), (TURN_MS, 1));
        assert!(near(end(shot(&*g, Some(0.0), 40.0)), (0.5, 1.0)));
        assert!(near(end(shot(&*g, Some(0.5), 40.0)), (diagonal, diagonal)));
        assert_ne!(shot(&*g, Some(0.5), 40.0), shot(&*g, None, 40.0));
        assert_eq!(shot(&*g, Some(1.0), 40.0), shot(&*g, None, 40.0));
        assert_eq!(shot(&*g, Some(0.5), 1.0), shot(&*g, None, 1.0));
        // Undo turns it back the same way.
        g.undo();
        assert_eq!(g.anim_ms(), TURN_MS);
        assert!(near(end(shot(&*g, Some(0.0), 40.0)), (1.0, 0.5)));
        assert!(near(end(shot(&*g, Some(0.5), 40.0)), (diagonal, diagonal)));
        g.solve();
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn tiles_show_the_board_and_leave_out_what_moves() {
        let mut g = parse(&desc(7, 5, "tiles")).unwrap();
        let row = |g: &PipesGame, y: usize, x0: usize, moving: bool| {
            let mut out = vec![0; 7 - x0];
            g.row(y, x0, moving, &mut out);
            out
        };
        g.apply(PipesMove::Turn(2 * 7 + 3, 1));
        for (y, x0) in (0..5).flat_map(|y| (0..7).map(move |x0| (y, x0))) {
            let mut want: Vec<u16> = (x0..7).map(|x| g.tile(y * 7 + x)).collect();
            assert_eq!(row(&g, y, x0, false), want);
            assert!(want.iter().all(|&t| (t as usize) < g.count()));
            if y == 2 && x0 <= 3 {
                want[3 - x0] = 0;
            }
            assert_eq!(row(&g, y, x0, true), want);
        }
        assert_eq!(g.tile(2 * 7 + 3) & !15, LIT | SOURCE, "the centre is always powered");
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("pipes", "", "keys").unwrap();
        let start = parse(&desc).unwrap();
        let mut game = load("pipes", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in 0..start.cur.len() {
            // X turns clockwise, Enter the other way round.
            let turns = (0..4).find(|&q| rot(start.cur[i], q) == start.sol[i]).unwrap();
            let (presses, code) = if turns == 3 { (1, key::ENTER) } else { (turns, 'x' as u32) };
            for _ in 0..presses {
                press_at(&mut *game, start.w, &mut at, i, code);
            }
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn the_cursor_is_drawn_over_tiles() {
        let mut g = parse(&desc(7, 5, "tiles")).unwrap();
        let over = |g: &PipesGame| {
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: 7.0, y1: 5.0, scale: 4.0 }, Canvas::default());
            g.draw_over(&v, &Theme::LIGHT, &mut c, 1.0);
            c.cmds.len()
        };
        let without = over(&g);
        g.input(&Input::Key(key::RIGHT));
        assert!(over(&g) > without);
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let mut d = desc(4, 4, "x");
        d[3] |= 0x40;
        assert!(load("pipes", &d).is_err());
        let mut d = desc(4, 4, "x");
        d[2] ^= 0x0F; // solution no longer a tree
        assert!(load("pipes", &d).is_err());
        assert!(load("pipes", &[2, 2, 1]).is_err());
    }

    #[test]
    fn huge_board_generates_and_loads() {
        let d = desc(3000, 3000, "huge");
        let game = load("pipes", &d).unwrap();
        assert!(!game.solved());
        assert!(game.status().ends_with("loose ends"));
    }

    #[test]
    fn a_board_without_wrap_is_what_it_was_before_wrap() {
        let before = vec![4, 3, 49, 22, 3, 52, 34, 27, 63, 36, 9, 44, 25, 20];
        for params in ["w=4,h=3", "w=4,h=3,wrap=off"] {
            assert_eq!(generate("pipes", params, "fixed").unwrap(), before, "{params}");
        }
        // A save names its puzzle as it did, with or without the new parameter written out.
        let save = |params| crate::Play::new("pipes", params, "fixed", &before).unwrap().save();
        let old = save("w=4,h=3");
        assert_eq!(old, save("w=4,h=3,wrap=off"));
        let mark = "pipes/w=4,h=3/fixed/".bytes().chain(before.iter().copied());
        let mark = mark.fold(0x811C_9DC5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
        assert!(old.windows(4).any(|x| x == mark.to_le_bytes()));
    }

    #[test]
    fn a_wrapped_board_is_a_tree_across_its_edges() {
        for (w, h) in [(2, 2), (2, 7), (7, 2), (5, 5), (40, 30)] {
            let n = w * h;
            let mut crossing = 0;
            for seed in 0..12 {
                let d = generate("pipes", &format!("w={w},h={h},wrap=on"), &format!("w{seed}")).unwrap();
                let mut game = parse(&d).unwrap();
                let sol = game.sol.clone();
                assert!(game.wrap && !game.solved(), "{w}x{h} seed {seed}");
                assert_eq!(sol.iter().map(|m| m.count_ones() as usize).sum::<usize>(), 2 * (n - 1));
                assert_eq!(count_mismatches(w, h, true, &sol), 0);
                assert_eq!(flood_count(w, h, true, &sol, game.source), n);
                crossing += (0..n).filter(|&i| i % w == w - 1 && sol[i] & 1 != 0).count();
                crossing += (0..w).filter(|&x| sol[(h - 1) * w + x] & 2 != 0).count();
                // Every piece turned back by clicks.
                for (i, &q) in d[3..].iter().enumerate() {
                    for _ in 0..q >> 4 {
                        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                        let Act::Move(mv) = game.input(&Input::Down { x, y, button: Button::Left }) else { panic!() };
                        game.apply(mv);
                    }
                }
                assert!(game.solved() && game.mism == 0 && game.lit == n, "{w}x{h} seed {seed}");
                let leaf = sol.iter().position(|m| m.count_ones() == 1).unwrap();
                game.apply(PipesMove::Turn(leaf as u32, 1));
                assert!(!game.solved());
                assert_eq!(game.mism, count_mismatches(w, h, true, &game.cur));
            }
            assert!(crossing > 0, "{w}x{h}: no link crosses an edge");
        }
    }

    #[test]
    fn a_wrapped_frame_is_dashed() {
        let lines = |params: &str| {
            let g = load("pipes", &generate("pipes", params, "f").unwrap()).unwrap();
            let v = View { x0: 0.0, y0: 0.0, x1: 3.0, y1: 3.0, scale: 40.0 };
            let mut c = Canvas::default();
            g.tiles().unwrap().draw_over(&v, &Theme::LIGHT, &mut c, 1.0);
            c.cmds.len() / 7
        };
        assert_eq!(lines("w=3,h=3"), 4);
        assert_eq!(lines("w=3,h=3,wrap=on"), 16);
    }

    /// Networks the pieces of `sol` can form, by trying every turn of every
    /// cell in reading order against the cells before it; stops at `most`.
    fn count_networks(w: usize, h: usize, wrap: bool, sol: &[u8], most: usize) -> usize {
        fn place(w: usize, h: usize, wrap: bool, sol: &[u8], cur: &mut Vec<u8>, most: usize) -> usize {
            let i = cur.len();
            if i == sol.len() {
                return (count_mismatches(w, h, wrap, cur) == 0 && flood_count(w, h, wrap, cur, 0) == i) as usize;
            }
            let mut found = 0;
            for q in 0..4 {
                let m = rot(sol[i], q);
                if (0..q).any(|p| rot(sol[i], p) == m) {
                    continue;
                }
                let (x, y) = (i % w, i / w);
                let left = if x > 0 { cur[i - 1] & 1 } else { m >> 2 & wrap as u8 };
                let up = if y > 0 { cur[i - w] >> 1 & 1 } else { m >> 3 & wrap as u8 };
                if m >> 2 & 1 == left && m >> 3 & 1 == up && found < most {
                    cur.push(m);
                    found += place(w, h, wrap, sol, cur, most - found);
                    cur.pop();
                }
            }
            found
        }
        place(w, h, wrap, sol, &mut Vec::new(), most)
    }

    fn unique(w: usize, h: usize, wrap: bool, seed: &str) -> PipesGame {
        let wrap = if wrap { "on" } else { "off" };
        parse(&generate("pipes", &format!("w={w},h={h},wrap={wrap},unique=on"), seed).unwrap()).unwrap()
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        let mut several = 0;
        for (w, h) in (2..=5).flat_map(|h| (2..=5).map(move |w| (w, h))).chain([(6, 4), (3, 8)]) {
            for wrap in [false, true] {
                if wrap && w.min(h) == 2 {
                    continue;
                }
                for seed in 0..40 {
                    let g = unique(w, h, wrap, &format!("u{seed}"));
                    assert!(!g.solved, "{w}x{h} {wrap} seed {seed} starts solved");
                    assert_eq!(count_networks(w, h, wrap, &g.sol, 2), 1, "{w}x{h} {wrap} seed {seed}");
                    let any = grow(w, h, wrap, &mut Rng::new(seed));
                    several += (count_networks(w, h, wrap, &any, 2) > 1) as usize;
                }
            }
        }
        assert!(several > 100, "the count finds second solutions: {several}");
    }

    /// What the proof says of any pieces is so: given them turned at random,
    /// every side it calls known is as in the network, and no board with two
    /// solutions is settled.
    #[test]
    fn deduction_is_sound() {
        let mut settled = 0;
        for seed in 0..600 {
            let mut rng = Rng::new(seed);
            let (w, h, wrap) = (3 + rng.below(3), 3 + rng.below(3), seed % 2 == 0);
            let sol = grow(w, h, wrap, &mut rng);
            let mut pieces: Vec<u8> = sol.iter().map(|&m| rot(m, rng.below(4) as u8)).collect();
            let mut proof = Proof::new(w, h, wrap, &mut pieces);
            let open = proof.decide();
            for (i, (&m, &k)) in sol.iter().zip(&proof.known).enumerate() {
                assert!(k & 15 & !m == 0 && k >> 4 & m == 0, "{w}x{h} {wrap} seed {seed} cell {i}");
            }
            if open.is_empty() {
                settled += 1;
                assert_eq!(count_networks(w, h, wrap, &sol, 2), 1, "{w}x{h} {wrap} seed {seed}");
            }
        }
        assert!((100..600).contains(&settled), "{settled} settled");
    }

    #[test]
    fn deduction_alone_finds_the_stored_solution() {
        for (w, h, seeds) in
            [(7, 7, 60), (9, 9, 60), (13, 11, 30), (2, 60, 10), (3, 50, 10), (100, 70, 4), (500, 300, 1)]
        {
            for wrap in [false, true] {
                if wrap && w == 2 {
                    continue;
                }
                for seed in 0..seeds {
                    let g = unique(w, h, wrap, &format!("d{seed}"));
                    let mut pieces = g.cur.clone();
                    let mut proof = Proof::new(w, h, wrap, &mut pieces);
                    let open = proof.decide();
                    assert!(open.is_empty(), "{w}x{h} {wrap} seed {seed}: {} cells open", open.len());
                    let found: Vec<u8> = proof.known.iter().map(|k| k & 15).collect();
                    assert!(found == g.sol, "{w}x{h} {wrap} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn a_unique_board_of_side_two_with_wrap_is_still_a_board() {
        for (w, h) in [(2, 2), (2, 5), (9, 2)] {
            let g = unique(w, h, true, "two");
            assert!(count_networks(w, h, true, &g.sol, 2) == 2 && !g.solved);
        }
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in [
            ("", "s1", 0xB069_3864u32),
            ("w=9,h=9", "s2", 0xB82A_6E6F),
            ("w=9,h=9,wrap=on", "s3", 0xE390_F266),
            ("w=100,h=70,wrap=off", "s4", 0xA730_6FAF),
            ("w=40,h=30,wrap=on", "s5", 0x036E_10B3),
            ("w=2,h=2,wrap=on", "s6", 0xFF03_846A),
        ] {
            let hash = |params: &str| {
                let d = generate("pipes", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    /// Run with `--release -- --ignored --nocapture unique_times`.
    #[test]
    #[ignore = "a measurement"]
    fn unique_times() {
        for (_, params) in Pipes.presets().iter().chain(&[("", "w=1000,h=700,wrap=on,unique=on")]) {
            let time = |params: &str| {
                let mut all: Vec<f64> = (0..7)
                    .map(|s| {
                        let start = std::time::Instant::now();
                        generate("pipes", params, &format!("t{s}")).unwrap();
                        start.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                all.sort_by(f64::total_cmp);
                all[3]
            };
            let (off, on) = (time(&params.replace("unique=on", "unique=off")), time(params));
            println!("{params}: {on:.3} ms, {off:.3} ms without, {:.1}x", on / off);
        }
    }
}
