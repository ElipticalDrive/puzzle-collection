//! Slants: draw a diagonal in every cell so that each numbered grid point
//! touches exactly that many diagonals and the diagonals never close a loop.
//!
//! Generation fills the cells in random order with a diagonal that does not
//! close a loop (a union-find over the grid points; of the two diagonals of a
//! cell at least one is always free), then numbers every point. Up to
//! [`EASY_LIMIT`] cells numbers are removed in random order while a solver
//! still finishes the board: a number against its decided and undecided
//! cells, and "this diagonal would close a loop". `hard` (up to
//! [`HARD_LIMIT`] cells) adds a bounded search: try a diagonal, and if
//! propagation reaches a contradiction the other one is forced. The solver
//! only ever makes forced steps, so a finished board is the only solution.
//! Above the limits every number is kept and any valid answer wins.
//!
//! With `unique` on every board is proved to have one solution ([`Proof`]):
//! the easy rules run with all numbers shown; where they are stuck, slants of
//! undecided cells are exchanged (keeping the grid free of loops) until they
//! finish, and numbers are then taken away while the proof still holds: by
//! whole solves on small boards, on larger ones by deriving again, nearby,
//! the cells a number had decided.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};
use std::cell::Cell;
use std::collections::VecDeque;

pub struct Slants;

const MAX_SIDE: usize = 1500;
/// Largest board (in cells) whose numbers are pruned with the easy solver.
const EASY_LIMIT: usize = 1200;
/// Largest board (in cells) whose numbers are pruned with the searching solver.
const HARD_LIMIT: usize = 300;
/// Empty margin around the grid, where the numbers on the border stick out.
const MARGIN: f32 = 0.5;

static DIFF: [&str; 2] = ["easy", "hard"];
static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Slants {
    fn id(&self) -> &'static str {
        "slants"
    }
    fn name(&self) -> &'static str {
        "Slants"
    }
    fn blurb(&self) -> &'static str {
        "Draw a diagonal in every cell so each number touches that many diagonals and no loop closes."
    }
    fn help(&self) -> &'static str {
        "Click a cell to cycle empty, \\, /, empty; right-click cycles the other way. Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. A number says how many \
         diagonals touch its grid point (grey when met, red when exceeded or out of reach). The diagonals must \
         never form a closed loop. With unique solution on a board of any size has exactly one, found by \
         reasoning; hard then asks for trial and error in places (on boards of more than about 200000 cells in \
         some places only). With it off boards up to about 1200 cells (300 for hard) usually have one solution, \
         bigger ones show every number, and any valid answer wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,diff=easy,unique=on"),
            ("8x8", "w=8,h=8,diff=easy,unique=on"),
            ("12x10, hard", "w=12,h=10,diff=hard,unique=on"),
            ("20x15, hard", "w=20,h=15,diff=hard,unique=on"),
            ("40x30", "w=40,h=30,diff=easy,unique=on"),
            ("200x140", "w=200,h=140,diff=easy,unique=on"),
            ("1500x1000", "w=1500,h=1000,diff=easy,unique=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let hard = p.get("diff") == 1;
        let (sol, shown) = if p.get("unique") == 1 { make_unique(w, h, hard, rng)? } else { make(w, h, hard, rng) };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(sol.iter().map(|&v| v == 2)));
        out.bytes(&pack(shown.iter().copied()));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let n = w * h;
        let np = (w + 1) * (h + 1);
        let sol_bits = r.take(n.div_ceil(8))?;
        let shown_bits = r.take(np.div_ceil(8))?;
        let sol: Vec<u8> = (0..n).map(|i| 1 + (sol_bits[i / 8] >> (i % 8) & 1)).collect();
        if has_loop(w, h, &sol) {
            return Err("puzzle description is corrupt".into());
        }
        let want = counts(w, h, &sol);
        let num: Vec<i8> =
            (0..np).map(|i| if shown_bits[i / 8] >> (i % 8) & 1 == 1 { want[i] as i8 } else { -1 }).collect();
        let mut game = SlantsGame {
            w,
            h,
            num,
            sol,
            cell: vec![0; n],
            cnt: vec![0; np],
            und: vec![0; np],
            off: 0,
            empty: n,
            looped: Cell::new(0),
            cursor: Cursor::new(w, h).corner(MARGIN, MARGIN),
        };
        game.recount();
        Ok(Session::boxed(game))
    }
}

fn pack(bits: impl Iterator<Item = bool>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for (i, b) in bits.enumerate() {
        if i % 8 == 0 {
            out.push(0);
        }
        if b {
            *out.last_mut().unwrap() |= 1 << (i % 8);
        }
    }
    out
}

/// The grid points at the ends of the diagonal `v` (1 = `\`, 2 = `/`) of cell `c`.
fn ends(w: usize, c: usize, v: u8) -> (usize, usize) {
    let tl = c / w * (w + 1) + c % w;
    let bl = tl + w + 1;
    if v == 1 { (tl, bl + 1) } else { (tl + 1, bl) }
}

/// The cells around grid point (px, py), with the diagonal that touches the point.
fn around(w: usize, h: usize, p: usize) -> ([(usize, u8); 4], usize) {
    let (px, py) = (p % (w + 1), p / (w + 1));
    let mut out = [(0, 0); 4];
    let mut m = 0;
    if px > 0 && py > 0 {
        out[m] = ((py - 1) * w + px - 1, 1);
        m += 1;
    }
    if px < w && py > 0 {
        out[m] = ((py - 1) * w + px, 2);
        m += 1;
    }
    if px > 0 && py < h {
        out[m] = (py * w + px - 1, 2);
        m += 1;
    }
    if px < w && py < h {
        out[m] = (py * w + px, 1);
        m += 1;
    }
    (out, m)
}

fn find(uf: &mut [u32], mut x: u32) -> u32 {
    while uf[x as usize] != x {
        let up = uf[uf[x as usize] as usize];
        uf[x as usize] = up;
        x = up;
    }
    x
}

/// Does the (full or partial) diagonal assignment contain a closed loop?
fn has_loop(w: usize, h: usize, cells: &[u8]) -> bool {
    let mut uf: Vec<u32> = (0..((w + 1) * (h + 1)) as u32).collect();
    for (c, &v) in cells.iter().enumerate() {
        if v != 0 {
            let (a, b) = ends(w, c, v);
            let (ra, rb) = (find(&mut uf, a as u32), find(&mut uf, b as u32));
            if ra == rb {
                return true;
            }
            uf[ra as usize] = rb;
        }
    }
    false
}

/// How many diagonals touch each grid point.
fn counts(w: usize, h: usize, cells: &[u8]) -> Vec<u8> {
    let mut cnt = vec![0u8; (w + 1) * (h + 1)];
    for (c, &v) in cells.iter().enumerate() {
        if v != 0 {
            let (a, b) = ends(w, c, v);
            cnt[a] += 1;
            cnt[b] += 1;
        }
    }
    cnt
}

/// A random loop-free full assignment (1 = `\`, 2 = `/`).
fn fill(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let mut order: Vec<u32> = (0..(w * h) as u32).collect();
    rng.shuffle(&mut order);
    let mut uf: Vec<u32> = (0..((w + 1) * (h + 1)) as u32).collect();
    let mut cells = vec![0u8; w * h];
    for &c in &order {
        let first = 1 + rng.below(2) as u8;
        for v in [first, 3 - first] {
            let (a, b) = ends(w, c as usize, v);
            let (ra, rb) = (find(&mut uf, a as u32), find(&mut uf, b as u32));
            if ra != rb {
                uf[ra as usize] = rb;
                cells[c as usize] = v;
                break;
            }
        }
        debug_assert!(cells[c as usize] != 0);
    }
    cells
}

/// The solution and which points show their number.
fn make(w: usize, h: usize, hard: bool, rng: &mut Rng) -> (Vec<u8>, Vec<bool>) {
    let sol = fill(w, h, rng);
    let want = counts(w, h, &sol);
    let mut shown = vec![true; want.len()];
    let area = w * h;
    let search = hard && area <= HARD_LIMIT;
    if area <= EASY_LIMIT {
        let mut clue: Vec<i8> = want.iter().map(|&n| n as i8).collect();
        let mut order: Vec<u32> = (0..want.len() as u32).collect();
        rng.shuffle(&mut order);
        for &p in &order {
            let keep = clue[p as usize];
            clue[p as usize] = -1;
            if solves(w, h, &clue, search) {
                shown[p as usize] = false;
            } else {
                clue[p as usize] = keep;
            }
        }
    }
    (sol, shown)
}

/// A solution and numbers that the easy rules (with `hard`, also trial and
/// error) finish: the only solution.
fn make_unique(w: usize, h: usize, hard: bool, rng: &mut Rng) -> Result<(Vec<u8>, Vec<bool>), String> {
    for _ in 0..1000 {
        let mut proof = Proof::new(w, h, fill(w, h, rng), vec![true; (w + 1) * (h + 1)]);
        if !proof.complete(rng) {
            continue;
        }
        let area = w * h;
        let mut order: Vec<u32> = (0..((w + 1) * (h + 1)) as u32).collect();
        rng.shuffle(&mut order);
        if area <= EASY_LIMIT {
            let search = hard && area <= HARD_LIMIT;
            let mut clue: Vec<i8> = proof.num.iter().map(|&n| n as i8).collect();
            for &p in &order {
                let keep = clue[p as usize];
                clue[p as usize] = -1;
                if !solves(w, h, &clue, search) {
                    clue[p as usize] = keep;
                }
            }
            let shown: Vec<bool> = clue.iter().map(|&n| n >= 0).collect();
            if !hard || search {
                return Ok((proof.sol, shown));
            }
            // Hard above the limit of whole solves: trial and error nearby.
            proof = Proof::new(w, h, proof.sol, shown);
            proof.solve();
        }
        // Block by block: points far apart in memory cost time.
        let pw = w + 1;
        order.sort_by_key(|&p| (p as usize / pw / BLOCK, p as usize % pw / BLOCK));
        proof.prune(&order, hard);
        return Ok((proof.sol, proof.shown));
    }
    Err("no board with one solution was found".into())
}

/// Not yet decided (`Proof::time`), or decided by no number (`Proof::why`).
const NONE: u32 = u32::MAX;
/// Grid points followed from each end before an exchange is given up.
const PATH_LIMIT: usize = 2000;
/// Side of the blocks of points pruned one after another on large boards.
const BLOCK: usize = 16;
/// How far from a number the cells it decided are derived again.
const RADIUS: usize = 3;
/// Grid points followed to see a loop while doing that.
const NEAR_LIMIT: usize = 24;
/// Numbers per board that may be taken away by trial and error nearby.
const TRIALS: usize = 100_000;

/// A proof by forced steps that a solution is the only one. Every decided cell
/// has the time it was decided and the point whose number decided it; it
/// follows from the cells of earlier times.
struct Proof {
    w: usize,
    h: usize,
    sol: Vec<u8>,
    /// Diagonals of the solution at each point.
    num: Vec<u8>,
    shown: Vec<bool>,
    time: Vec<u32>,
    why: Vec<u32>,
    clock: u32,
    /// Points joined by decided diagonals.
    uf: Vec<u32>,
    queue: VecDeque<u32>,
    /// Numbers a trial relied on: not to be taken away.
    locked: Vec<bool>,
    /// Cells derived in the current look around a number, and in the current
    /// trial (with the diagonal tried).
    mark: Vec<u32>,
    tried: Vec<(u32, u8)>,
    look: u32,
    trial: u32,
    /// Points visited by the current search, and the cell each was reached by.
    seen: Vec<u32>,
    via: Vec<u32>,
    search: u32,
    stack: Vec<u32>,
}

impl Proof {
    fn new(w: usize, h: usize, sol: Vec<u8>, shown: Vec<bool>) -> Self {
        let (n, np) = (w * h, (w + 1) * (h + 1));
        Proof {
            w,
            h,
            num: counts(w, h, &sol),
            sol,
            queue: (0..np as u32).filter(|&p| shown[p as usize]).collect(),
            shown,
            time: vec![NONE; n],
            why: vec![NONE; n],
            clock: 0,
            uf: (0..np as u32).collect(),
            locked: vec![false; np],
            mark: vec![0; n],
            tried: vec![(0, 0); n],
            look: 0,
            trial: 0,
            seen: vec![0; np],
            via: vec![0; np],
            search: 0,
            stack: Vec::new(),
        }
    }

    fn corners(&self, c: usize) -> [usize; 4] {
        let tl = c / self.w * (self.w + 1) + c % self.w;
        [tl, tl + 1, tl + self.w + 1, tl + self.w + 2]
    }

    fn decide(&mut self, c: usize, why: u32) {
        self.time[c] = self.clock;
        self.clock += 1;
        self.why[c] = why;
        let (a, b) = ends(self.w, c, self.sol[c]);
        let (ra, rb) = (find(&mut self.uf, a as u32), find(&mut self.uf, b as u32));
        self.uf[ra as usize] = rb;
        for p in self.corners(c) {
            self.queue.push_back(p as u32);
        }
    }

    fn check(&mut self, p: usize) {
        if !self.shown[p] {
            return;
        }
        let (adj, m) = around(self.w, self.h, p);
        let (mut t, mut u) = (0, 0);
        for &(c, v) in &adj[..m] {
            if self.time[c] == NONE {
                u += 1;
            } else if self.sol[c] == v {
                t += 1;
            }
        }
        if u > 0 && (t == self.num[p] || t + u == self.num[p]) {
            for &(c, _) in &adj[..m] {
                if self.time[c] == NONE {
                    self.decide(c, p as u32);
                }
            }
        }
    }

    fn drain(&mut self) {
        while let Some(p) = self.queue.pop_front() {
            self.check(p as usize);
        }
    }

    /// Applies the numbers and the loop rule as far as they go; returns the
    /// cells left undecided.
    fn solve(&mut self) -> Vec<u32> {
        let mut open: Vec<u32> = (0..(self.w * self.h) as u32).filter(|&c| self.time[c as usize] == NONE).collect();
        loop {
            self.drain();
            let before = self.clock;
            open.retain(|&c| {
                let c = c as usize;
                if self.time[c] != NONE {
                    return false;
                }
                let (a, b) = ends(self.w, c, 3 - self.sol[c]);
                let looping = find(&mut self.uf, a as u32) == find(&mut self.uf, b as u32);
                if looping {
                    self.decide(c, NONE);
                }
                !looping
            });
            if before == self.clock && self.queue.is_empty() {
                return open;
            }
        }
    }

    /// Changes the solution where the rules are stuck until they finish; false
    /// if no change was possible.
    fn complete(&mut self, rng: &mut Rng) -> bool {
        loop {
            let mut open = self.solve();
            if open.is_empty() {
                return true;
            }
            rng.shuffle(&mut open);
            let before = self.clock;
            for &c in &open {
                self.mend(c as usize, rng);
            }
            if before == self.clock {
                return false;
            }
        }
    }

    /// If cell `c` is the only undecided cell of a corner that disagrees with
    /// the others, turns it, so that the corner's number decides them all.
    fn mend(&mut self, c: usize, rng: &mut Rng) {
        if self.time[c] != NONE {
            return;
        }
        for p in self.corners(c) {
            let (adj, m) = around(self.w, self.h, p);
            let (mut same, mut other, mut toward) = (0, 0, false);
            for &(d, v) in &adj[..m] {
                if d == c {
                    toward = self.sol[c] == v;
                }
            }
            for &(d, v) in &adj[..m] {
                if d != c && self.time[d] == NONE {
                    if (self.sol[d] == v) == toward { same += 1 } else { other += 1 }
                }
            }
            if self.shown[p] && same == 0 && other > 0 && self.exchange(c, p, rng) {
                self.drain();
                return;
            }
        }
    }

    /// Turns undecided cell `c` and, where that would close a loop, another
    /// undecided cell on the loop, away from point `p`. Only numbers of points
    /// with undecided cells change, and no decision rested on those.
    fn exchange(&mut self, c: usize, p: usize, rng: &mut Rng) -> bool {
        let (a, b) = ends(self.w, c, 3 - self.sol[c]);
        let Some(path) = self.path(a, b) else { return false };
        if !path.is_empty() {
            let (adj, m) = around(self.w, self.h, p);
            let free: Vec<usize> =
                path.into_iter().filter(|&d| self.time[d] == NONE && !adj[..m].iter().any(|&(e, _)| e == d)).collect();
            if free.is_empty() {
                return false;
            }
            self.turn(free[rng.below(free.len())]);
        }
        self.turn(c);
        true
    }

    fn turn(&mut self, c: usize) {
        let (a, b) = ends(self.w, c, self.sol[c]);
        self.num[a] -= 1;
        self.num[b] -= 1;
        self.sol[c] = 3 - self.sol[c];
        let (a, b) = ends(self.w, c, self.sol[c]);
        self.num[a] += 1;
        self.num[b] += 1;
        for p in self.corners(c) {
            self.queue.push_back(p as u32);
        }
    }

    /// The cells of the solution's path from `a` to `b`, empty if they are not
    /// joined; `None` if that takes too long to tell.
    fn path(&mut self, a: usize, b: usize) -> Option<Vec<usize>> {
        self.search += 2;
        let marks = [self.search, self.search + 1];
        let mut ends_of = [vec![a], vec![b]];
        let mut at = [0, 0];
        self.seen[a] = marks[0];
        self.seen[b] = marks[1];
        (self.via[a], self.via[b]) = (NONE, NONE);
        loop {
            for s in 0..2 {
                let Some(&q) = ends_of[s].get(at[s]) else { return Some(Vec::new()) };
                at[s] += 1;
                if at[s] > PATH_LIMIT {
                    return None;
                }
                let (adj, m) = around(self.w, self.h, q);
                for &(c, v) in &adj[..m] {
                    if self.sol[c] != v || self.via[q] == c as u32 {
                        continue;
                    }
                    let (x, y) = ends(self.w, c, v);
                    let r = x + y - q;
                    if self.seen[r] == marks[1 - s] {
                        let mut path = vec![c];
                        for mut end in [q, r] {
                            while self.via[end] != NONE {
                                let d = self.via[end] as usize;
                                path.push(d);
                                let (x, y) = ends(self.w, d, self.sol[d]);
                                end = x + y - end;
                            }
                        }
                        return Some(path);
                    }
                    self.seen[r] = marks[s];
                    self.via[r] = c as u32;
                    ends_of[s].push(r);
                }
            }
        }
    }

    /// The diagonal of cell `c` as known at time `t`, in the current look and
    /// (if `trying`) trial; 0 if unknown.
    fn known(&self, c: usize, t: u32, trying: bool) -> u8 {
        if self.time[c] < t || self.mark[c] == self.look {
            self.sol[c]
        } else if trying && self.tried[c].0 == self.trial {
            self.tried[c].1
        } else {
            0
        }
    }

    /// Whether known diagonals nearby join `a` and `b`.
    fn linked(&mut self, a: usize, b: usize, t: u32, trying: bool) -> bool {
        self.search += 2;
        self.stack.clear();
        self.stack.push(a as u32);
        self.seen[a] = self.search;
        let mut left = NEAR_LIMIT;
        while let Some(q) = self.stack.pop() {
            let q = q as usize;
            let (adj, m) = around(self.w, self.h, q);
            for &(c, v) in &adj[..m] {
                if self.known(c, t, trying) != v {
                    continue;
                }
                let (x, y) = ends(self.w, c, v);
                let r = x + y - q;
                if r == b {
                    return true;
                }
                if self.seen[r] != self.search {
                    self.seen[r] = self.search;
                    self.stack.push(r as u32);
                }
            }
            left -= 1;
            if left == 0 {
                break;
            }
        }
        false
    }

    /// The cells within `r` of point `p`.
    fn near(&self, p: usize, r: usize) -> impl Iterator<Item = usize> + use<> {
        let w = self.w;
        let (px, py) = (p % (w + 1), p / (w + 1));
        let xs = px.saturating_sub(r)..(px + r).min(w);
        (py.saturating_sub(r)..(py + r).min(self.h)).flat_map(move |y| xs.clone().map(move |x| y * w + x))
    }

    /// Takes away the numbers, in `order`, whose cells follow without them.
    fn prune(&mut self, order: &[u32], hard: bool) {
        self.pass(order, 0);
        // Trial and error only on what the rules alone could not take away.
        if hard {
            self.pass(order, TRIALS);
        }
    }

    fn pass(&mut self, order: &[u32], mut trials: usize) {
        let trying = trials > 0;
        // Only every so many numbers, so the trials spread over the board.
        let every = if trying { self.shown.iter().filter(|&&s| s).count().div_ceil(trials) } else { 1 };
        let mut failed = 0;
        let mut goals = Vec::new();
        let mut derived = Vec::new();
        for &p in order {
            let p = p as usize;
            if !self.shown[p] || self.locked[p] || (trying && trials == 0) {
                continue;
            }
            let (adj, m) = around(self.w, self.h, p);
            goals.clear();
            goals.extend(adj[..m].iter().map(|a| a.0).filter(|&c| self.why[c] == p as u32));
            self.shown[p] = false;
            let Some(t) = goals.iter().map(|&c| self.time[c]).min() else { continue };
            self.look += 1;
            derived.clear();
            let mut found = self.derive(p, &goals, t, &mut derived);
            failed += usize::from(!found);
            if !found && trials > 0 && failed % every == 0 {
                trials -= 1;
                found = self.derive_by_trial(p, &goals, t, &mut derived);
            }
            if found {
                for &(c, why) in &derived {
                    self.time[c] = t;
                    self.why[c] = why;
                }
            } else {
                self.shown[p] = true;
            }
        }
    }

    /// Records cell `c` as following from time `t`.
    fn note(&mut self, c: usize, why: u32, derived: &mut Vec<(usize, u32)>) {
        self.mark[c] = self.look;
        derived.push((c, why));
    }

    /// Whether the numbers and the loop rule near `p` decide all of `goals`
    /// from the cells of before `t`.
    fn derive(&mut self, p: usize, goals: &[usize], t: u32, derived: &mut Vec<(usize, u32)>) -> bool {
        let w = self.w;
        let (px, py) = (p % (w + 1), p / (w + 1));
        loop {
            let before = derived.len();
            for y in py.saturating_sub(RADIUS - 1)..(py + RADIUS).min(self.h + 1) {
                for x in px.saturating_sub(RADIUS - 1)..(px + RADIUS).min(w + 1) {
                    let q = y * (w + 1) + x;
                    if !self.shown[q] {
                        continue;
                    }
                    let (adj, m) = around(w, self.h, q);
                    let (mut on, mut u) = (0, 0);
                    for &(c, v) in &adj[..m] {
                        match self.known(c, t, false) {
                            0 => u += 1,
                            k if k == v => on += 1,
                            _ => {}
                        }
                    }
                    if u > 0 && (on == self.num[q] || on + u == self.num[q]) {
                        for &(c, _) in &adj[..m] {
                            if self.known(c, t, false) == 0 {
                                self.note(c, q as u32, derived);
                            }
                        }
                    }
                }
            }
            if goals.iter().all(|&c| self.known(c, t, false) != 0) {
                return true;
            }
            if derived.len() > before {
                continue;
            }
            // The loop rule, which costs more, only when the numbers are stuck.
            for c in self.near(p, RADIUS - 1) {
                if self.known(c, t, false) == 0 {
                    let (a, b) = ends(w, c, 3 - self.sol[c]);
                    if self.linked(a, b, t, false) {
                        self.note(c, NONE, derived);
                    }
                }
            }
            if derived.len() == before {
                return false;
            }
        }
    }

    /// `derive`, also forcing cells whose other diagonal leads to a
    /// contradiction nearby.
    fn derive_by_trial(&mut self, p: usize, goals: &[usize], t: u32, derived: &mut Vec<(usize, u32)>) -> bool {
        loop {
            let mut progress = false;
            for c in self.near(p, RADIUS - 1) {
                if self.known(c, t, false) == 0 && self.refuted(p, c, t) {
                    self.note(c, NONE, derived);
                    progress = true;
                    if self.derive(p, goals, t, derived) {
                        return true;
                    }
                }
            }
            if !progress {
                return false;
            }
        }
    }

    /// Whether the other diagonal in cell `c` contradicts the numbers or the
    /// loop rule near `p`. The numbers that show it are locked.
    fn refuted(&mut self, p: usize, c: usize, t: u32) -> bool {
        let w = self.w;
        let (px, py) = (p % (w + 1), p / (w + 1));
        self.trial += 1;
        self.tried[c] = (self.trial, 3 - self.sol[c]);
        let (a, b) = ends(w, c, 3 - self.sol[c]);
        // A cell closes a loop if its ends are joined by other cells.
        if self.linked(a, b, t, false) {
            return true;
        }
        let mut used = Vec::new();
        loop {
            let mut progress = false;
            for y in py.saturating_sub(RADIUS - 1)..(py + RADIUS).min(self.h + 1) {
                for x in px.saturating_sub(RADIUS - 1)..(px + RADIUS).min(w + 1) {
                    let q = y * (w + 1) + x;
                    if !self.shown[q] {
                        continue;
                    }
                    let (adj, m) = around(w, self.h, q);
                    let (mut on, mut u) = (0, 0);
                    for &(d, v) in &adj[..m] {
                        match self.known(d, t, true) {
                            0 => u += 1,
                            k if k == v => on += 1,
                            _ => {}
                        }
                    }
                    let n = self.num[q];
                    let mut wrong = on > n || on + u < n;
                    if !wrong && u > 0 && (on == n || on + u == n) {
                        used.push(q);
                        progress = true;
                        for &(d, v) in &adj[..m] {
                            if self.known(d, t, true) == 0 {
                                let set = if on == n { 3 - v } else { v };
                                let (a, b) = ends(w, d, set);
                                wrong |= self.linked(a, b, t, true);
                                self.tried[d] = (self.trial, set);
                            }
                        }
                    }
                    if wrong {
                        for q in used.into_iter().chain([q]) {
                            self.locked[q] = true;
                        }
                        return true;
                    }
                }
            }
            if !progress {
                return false;
            }
        }
    }
}

fn solves(w: usize, h: usize, clue: &[i8], search: bool) -> bool {
    Solver::new(w, h, clue).run(search) == Some(true)
}

#[derive(Clone)]
struct Solver<'a> {
    w: usize,
    h: usize,
    clue: &'a [i8],
    cell: Vec<u8>,
    uf: Vec<u32>,
    queue: Vec<u32>,
    left: usize,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, clue: &'a [i8]) -> Self {
        let np = (w + 1) * (h + 1);
        let queue = (0..np as u32).filter(|&p| clue[p as usize] >= 0).collect();
        Solver { w, h, clue, cell: vec![0; w * h], uf: (0..np as u32).collect(), queue, left: w * h }
    }

    /// Decide cell `c`; false on a contradiction (a loop or a different value).
    fn set(&mut self, c: usize, v: u8) -> bool {
        if self.cell[c] != 0 {
            return self.cell[c] == v;
        }
        let (a, b) = ends(self.w, c, v);
        let (ra, rb) = (find(&mut self.uf, a as u32), find(&mut self.uf, b as u32));
        if ra == rb {
            return false;
        }
        self.uf[ra as usize] = rb;
        self.cell[c] = v;
        self.left -= 1;
        let (a2, b2) = ends(self.w, c, 3 - v);
        self.queue.extend([a as u32, b as u32, a2 as u32, b2 as u32]);
        true
    }

    fn check(&mut self, p: usize) -> bool {
        let n = self.clue[p];
        if n < 0 {
            return true;
        }
        let n = n as usize;
        let (adj, m) = around(self.w, self.h, p);
        let (mut t, mut u) = (0, 0);
        for &(c, v) in &adj[..m] {
            match self.cell[c] {
                0 => u += 1,
                x if x == v => t += 1,
                _ => {}
            }
        }
        if t > n || t + u < n {
            return false;
        }
        if u == 0 || (t != n && t + u != n) {
            return true;
        }
        for &(c, v) in &adj[..m] {
            if self.cell[c] == 0 && !self.set(c, if t == n { 3 - v } else { v }) {
                return false;
            }
        }
        true
    }

    fn propagate(&mut self) -> bool {
        loop {
            while let Some(p) = self.queue.pop() {
                if !self.check(p as usize) {
                    return false;
                }
            }
            let mut changed = false;
            for c in 0..self.cell.len() {
                if self.cell[c] != 0 {
                    continue;
                }
                let mut free = [false; 2];
                for v in 1..=2u8 {
                    let (a, b) = ends(self.w, c, v);
                    free[v as usize - 1] = find(&mut self.uf, a as u32) != find(&mut self.uf, b as u32);
                }
                match free {
                    [false, false] => return false,
                    [true, true] => {}
                    [f1, _] => {
                        if !self.set(c, if f1 { 1 } else { 2 }) {
                            return false;
                        }
                        changed = true;
                    }
                }
            }
            if !changed && self.queue.is_empty() {
                return true;
            }
        }
    }

    /// `Some(true)` solved by forced steps, `Some(false)` stuck, `None` contradiction.
    fn run(&mut self, search: bool) -> Option<bool> {
        if !self.propagate() {
            return None;
        }
        loop {
            if self.left == 0 {
                return Some(true);
            }
            if !search {
                return Some(false);
            }
            let mut progress = false;
            for c in 0..self.cell.len() {
                for v in 1..=2u8 {
                    if self.cell[c] != 0 {
                        break;
                    }
                    let mut probe = self.clone();
                    if !(probe.set(c, v) && probe.propagate()) {
                        if !(self.set(c, 3 - v) && self.propagate()) {
                            return None;
                        }
                        progress = true;
                    }
                }
            }
            if !progress {
                return Some(false);
            }
        }
    }
}

struct SlantsGame {
    w: usize,
    h: usize,
    /// Shown number of each grid point, -1 for none.
    num: Vec<i8>,
    sol: Vec<u8>,
    /// 0 empty, 1 `\`, 2 `/`.
    cell: Vec<u8>,
    /// Diagonals touching each point, and empty cells around it.
    cnt: Vec<u8>,
    und: Vec<u8>,
    /// Numbered points whose count is off.
    off: usize,
    empty: usize,
    /// Cached loop check of a full board: 0 unknown, 1 none, 2 loop.
    looped: Cell<u8>,
    cursor: Cursor,
}

enum SlantsMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl SlantsGame {
    fn recount(&mut self) {
        self.cnt = counts(self.w, self.h, &self.cell);
        self.empty = self.cell.iter().filter(|&&v| v == 0).count();
        self.off = 0;
        for p in 0..self.num.len() {
            let (adj, m) = around(self.w, self.h, p);
            self.und[p] = adj[..m].iter().filter(|&&(c, _)| self.cell[c] == 0).count() as u8;
            self.off += self.bad(p) as usize;
        }
        self.looped.set(0);
    }

    fn bad(&self, p: usize) -> bool {
        self.num[p] >= 0 && self.cnt[p] != self.num[p] as u8
    }

    fn click(&self, i: usize, button: Button) -> Act<SlantsMove> {
        let old = self.cell[i];
        let new = match button {
            Button::Left => (old + 1) % 3,
            Button::Right => (old + 2) % 3,
            Button::Middle => return Act::None,
        };
        Act::Move(SlantsMove::Set(i as u32, new))
    }

    fn loop_now(&self) -> bool {
        if self.looped.get() == 0 {
            self.looped.set(1 + has_loop(self.w, self.h, &self.cell) as u8);
        }
        self.looped.get() == 2
    }
}

impl Rules for SlantsGame {
    type Move = SlantsMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0 * MARGIN, self.h as f32 + 2.0 * MARGIN)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<SlantsMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x - MARGIN, y - MARGIN, self.w, self.h);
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

    fn label(&self, mv: &SlantsMove) -> Option<String> {
        let SlantsMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            1 => "\\",
            2 => "/",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: SlantsMove) -> SlantsMove {
        match mv {
            SlantsMove::Set(c, v) => {
                let c = c as usize;
                let old = self.cell[c];
                let (a, b) = ends(self.w, c, 1);
                let (a2, b2) = ends(self.w, c, 2);
                let corners = [a, b, a2, b2];
                let before = corners.map(|p| self.bad(p));
                for (k, p) in corners.into_iter().enumerate() {
                    // Corners 0, 1 are the ends of `\`, 2, 3 of `/`.
                    let diag = 1 + (k / 2) as u8;
                    self.cnt[p] = self.cnt[p] + (v == diag) as u8 - (old == diag) as u8;
                    self.und[p] = self.und[p] + (v == 0) as u8 - (old == 0) as u8;
                }
                for (k, p) in corners.into_iter().enumerate() {
                    self.off = self.off + self.bad(p) as usize - before[k] as usize;
                }
                self.empty = self.empty + (v == 0) as usize - (old == 0) as usize;
                self.cell[c] = v;
                self.looped.set(0);
                SlantsMove::Set(c as u32, old)
            }
            SlantsMove::All(new) => {
                let old = std::mem::replace(&mut self.cell, new);
                self.recount();
                SlantsMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.off == 0 && !self.loop_now()
    }

    fn solve_move(&self) -> SlantsMove {
        SlantsMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<SlantsMove>> {
        crate::game::cell_steps(&self.cell, |i, _| self.sol[i], |i, v| SlantsMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let plural =
            |n: usize, one: &str, many: &str| if n == 1 { format!("{n} {one}") } else { format!("{n} {many}") };
        let mut s = format!(
            "{}, {}",
            plural(self.empty, "cell empty", "cells empty"),
            plural(self.off, "number off", "numbers off")
        );
        if self.empty == 0 && self.off == 0 && self.loop_now() {
            s.push_str(", the diagonals form a loop");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let m = MARGIN;
        let inner = View { x0: v.x0 - m, y0: v.y0 - m, x1: v.x1 - m, y1: v.y1 - m, scale: v.scale };
        let (x0, y0, x1, y1, s) = inner.cells(w, h);
        if x1 > x0 && y1 > y0 {
            c.rect(m + x0 as f32, m + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        }
        if s > 1 {
            // Zoomed out: decided or not, one rectangle per run of decided cells.
            for y in (y0..y1).step_by(s) {
                let row = &self.cell[y * w..(y + 1) * w];
                let mut x = x0;
                while x < x1 {
                    if row[x] == 0 {
                        x += s;
                        continue;
                    }
                    let start = x;
                    while x < x1 && row[x] != 0 {
                        x += s;
                    }
                    c.rect(m + start as f32, m + y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, t.ink_soft);
                }
            }
        } else {
            if v.scale >= 5.0 {
                for x in x0..=x1 {
                    c.line(m + x as f32, m + y0 as f32, m + x as f32, m + y1 as f32, 0.0, t.grid);
                }
                for y in y0..=y1 {
                    c.line(m + x0 as f32, m + y as f32, m + x1 as f32, m + y as f32, 0.0, t.grid);
                }
            }
            let width = 0.14;
            let round = v.scale >= 6.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = self.cell[y * w + x];
                    if d == 0 {
                        continue;
                    }
                    let (fx, fy) = (m + x as f32, m + y as f32);
                    let (ax, ay, bx, by) =
                        if d == 1 { (fx, fy, fx + 1.0, fy + 1.0) } else { (fx + 1.0, fy, fx, fy + 1.0) };
                    c.line(ax, ay, bx, by, width, t.ink);
                    if round {
                        c.disc(ax, ay, width / 2.0, t.ink);
                        c.disc(bx, by, width / 2.0, t.ink);
                    }
                }
            }
            if v.scale >= 9.0 {
                let pw = w + 1;
                for py in y0..=y1 {
                    for px in x0..=x1 {
                        let p = py * pw + px;
                        let n = self.num[p];
                        if n < 0 {
                            continue;
                        }
                        let (cx, cy) = (m + px as f32, m + py as f32);
                        let (cnt, und) = (self.cnt[p] as i8, self.und[p] as i8);
                        let colour = if cnt > n || cnt + und < n {
                            t.err
                        } else if cnt == n {
                            t.ink_soft
                        } else {
                            t.ink
                        };
                        c.disc(cx, cy, 0.3, t.cell);
                        c.ring(cx, cy, 0.3, 0.05, colour);
                        c.num(cx, cy, 0.42, colour, n as u64);
                    }
                }
            }
        }
        let (fw, fh, e) = (w as f32, h as f32, 0.035);
        c.line(m - e, m, m + fw + e, m, 0.07, t.grid_bold);
        c.line(m - e, m + fh, m + fw + e, m + fh, 0.07, t.grid_bold);
        c.line(m, m - e, m, m + fh + e, 0.07, t.grid_bold);
        c.line(m + fw, m - e, m + fw, m + fh + e, 0.07, t.grid_bold);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;
    use crate::{Button, Input, generate, load};

    fn clue_of(w: usize, h: usize, sol: &[u8], shown: &[bool]) -> Vec<i8> {
        counts(w, h, sol).iter().zip(shown).map(|(&n, &s)| if s { n as i8 } else { -1 }).collect()
    }

    /// Number of loop-free full assignments matching the shown numbers.
    fn brute(w: usize, h: usize, clue: &[i8]) -> usize {
        let n = w * h;
        let mut found = 0;
        for bits in 0u32..(1 << n) {
            let cells: Vec<u8> = (0..n).map(|i| 1 + (bits >> i & 1) as u8).collect();
            let cnt = counts(w, h, &cells);
            if clue.iter().zip(&cnt).all(|(&c, &k)| c < 0 || c as u8 == k) && !has_loop(w, h, &cells) {
                found += 1;
            }
        }
        found
    }

    #[test]
    fn generated_solutions_are_loop_free_and_numbers_match() {
        for (w, h) in [(3, 3), (5, 5), (8, 8), (12, 10), (30, 20)] {
            for seed in 0..4 {
                for hard in [false, true] {
                    let (sol, shown) = make(w, h, hard, &mut Rng::new(seed));
                    assert!(!has_loop(w, h, &sol));
                    assert!(sol.iter().all(|&v| v == 1 || v == 2));
                    assert!(shown.iter().any(|&s| s) && shown.iter().any(|&s| !s) || w * h > EASY_LIMIT);
                    let clue = clue_of(w, h, &sol, &shown);
                    assert!(solves(w, h, &clue, hard), "{w}x{h} seed {seed} hard={hard} not solvable");
                }
            }
        }
    }

    #[test]
    fn small_boards_have_one_solution() {
        for (w, h) in [(3, 3), (4, 3), (4, 4), (3, 5)] {
            for seed in 0..6 {
                for hard in [false, true] {
                    let (sol, shown) = make(w, h, hard, &mut Rng::new(seed));
                    let clue = clue_of(w, h, &sol, &shown);
                    assert_eq!(brute(w, h, &clue), 1, "{w}x{h} seed {seed} hard={hard}");
                }
            }
        }
    }

    #[test]
    fn hard_removes_at_least_as_many_numbers_on_average() {
        let mut shown = [0usize; 2];
        for seed in 0..6 {
            for (hard, total) in shown.iter_mut().enumerate() {
                *total += make(12, 10, hard == 1, &mut Rng::new(seed)).1.iter().filter(|&&s| s).count();
            }
        }
        println!("shown numbers easy {} hard {}", shown[0], shown[1]);
        assert!(shown[1] <= shown[0] + 6);
    }

    /// The point numbers shown by a description, row by row (-1 none).
    fn world(w: usize, desc: &[u8]) -> Vec<i8> {
        let mut r = Reader::new(desc);
        let (w2, h) = (r.range(3, 1500).unwrap(), r.range(3, 1500).unwrap());
        assert_eq!(w, w2);
        let sol_bits = r.take((w * h).div_ceil(8)).unwrap();
        let sol: Vec<u8> = (0..w * h).map(|i| 1 + (sol_bits[i / 8] >> (i % 8) & 1)).collect();
        let shown_bits = r.take(((w + 1) * (h + 1)).div_ceil(8)).unwrap();
        let shown: Vec<bool> = (0..(w + 1) * (h + 1)).map(|i| shown_bits[i / 8] >> (i % 8) & 1 == 1).collect();
        clue_of(w, h, &sol, &shown)
    }

    fn click(game: &mut dyn Game, x: usize, y: usize, button: Button) {
        let (fx, fy) = (x as f32 + 0.5 + MARGIN, y as f32 + 0.5 + MARGIN);
        game.input(&Input::Down { x: fx, y: fy, button });
        game.input(&Input::Up { x: fx, y: fy, button });
    }

    fn solution_of(w: usize, h: usize, desc: &[u8]) -> Vec<u8> {
        let mut r = Reader::new(desc);
        r.range(3, 1500).unwrap();
        r.range(3, 1500).unwrap();
        let bits = r.take((w * h).div_ceil(8)).unwrap();
        (0..w * h).map(|i| 1 + (bits[i / 8] >> (i % 8) & 1)).collect()
    }

    /// Clicks cell (x, y) until it shows `want`, leftwards or rightwards.
    fn set_by_clicks(game: &mut dyn Game, x: usize, y: usize, want: u8, right: bool) {
        // The cycle left is 0 -> 1 -> 2; right is 0 -> 2 -> 1. Start empty.
        let n = if right { [0, 2, 1][want as usize] } else { want };
        for _ in 0..n {
            click(game, x, y, if right { Button::Right } else { Button::Left });
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        let (w, h) = (8, 8);
        let desc = generate("slants", "w=8,h=8,diff=easy", "play").unwrap();
        let sol = solution_of(w, h, &desc);
        let mut game = load("slants", &desc).unwrap();
        assert!(!game.solved());
        for y in 0..h {
            for x in 0..w {
                assert!(!game.solved());
                set_by_clicks(&mut *game, x, y, sol[y * w + x], (x + y) % 2 == 0);
            }
        }
        assert!(game.solved(), "{}", game.status());
        assert_eq!(game.status(), "0 cells empty, 0 numbers off");
        click(&mut *game, 3, 3, Button::Left);
        assert!(!game.solved());
        click(&mut *game, 3, 3, Button::Right);
        assert!(game.solved());
        assert!(world(w, &desc).iter().any(|&n| n >= 0));
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("slants", "", "keys").unwrap();
        let sol = solution_of(8, 8, &desc);
        let mut game = load("slants", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for (i, &d) in sol.iter().enumerate() {
            assert!(!game.solved());
            press_at(&mut *game, 8, &mut at, i, if d == 1 { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn full_grid_with_right_numbers_but_a_loop_does_not_win() {
        // 3x3, one tiny diamond in the middle-left plus filler, with no number shown at all:
        // every full assignment matches, so only the loop rule can reject it.
        let (w, h) = (3, 3);
        let mut cells = vec![1u8; 9];
        // Cells (0,0)=`/`, (1,0)=`\`, (0,1)=`\`, (1,1)=`/` make a diamond around point (1,1).
        cells[0] = 2;
        cells[1] = 1;
        cells[3] = 1;
        cells[4] = 2;
        assert!(has_loop(w, h, &cells));
        let mut loopy = Writer::new();
        loopy.var(3);
        loopy.var(3);
        loopy.bytes(&pack(cells.iter().map(|&v| v == 2)));
        loopy.bytes(&pack(std::iter::repeat_n(false, 16)));
        // A description holding a loop as its solution is refused.
        assert!(load("slants", &loopy.0).is_err());
        // A loop-free description with no numbers shown: play the loop by hand.
        let mut free = cells.clone();
        free[0] = 1;
        let mut ok = Writer::new();
        ok.var(3);
        ok.var(3);
        ok.bytes(&pack(free.iter().map(|&v| v == 2)));
        ok.bytes(&pack(std::iter::repeat_n(false, 16)));
        let mut game = load("slants", &ok.0).unwrap();
        for y in 0..h {
            for x in 0..w {
                set_by_clicks(&mut *game, x, y, cells[y * w + x], false);
            }
        }
        assert!(!game.solved());
        assert!(game.status().contains("loop"), "{}", game.status());
        click(&mut *game, 0, 0, Button::Left);
        click(&mut *game, 0, 0, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn unique_boards_have_one_solution() {
        for (w, h) in [(2, 2), (2, 7), (3, 3), (4, 4), (3, 5), (5, 4), (5, 5), (7, 3)] {
            for seed in 0..if w * h > 20 { 2 } else { 12 } {
                for hard in [false, true] {
                    let (sol, shown) = make_unique(w, h, hard, &mut Rng::new(seed)).unwrap();
                    assert!(!has_loop(w, h, &sol));
                    assert_eq!(brute(w, h, &clue_of(w, h, &sol, &shown)), 1, "{w}x{h} seed {seed} hard={hard}");
                }
            }
        }
    }

    /// The local pruning of large boards, on boards a count can check.
    #[test]
    fn local_pruning_keeps_one_solution() {
        for (w, h) in [(4, 4), (5, 4), (3, 7)] {
            for seed in 0..12 {
                for hard in [false, true] {
                    let mut rng = Rng::new(seed);
                    let mut proof = Proof::new(w, h, fill(w, h, &mut rng), vec![true; (w + 1) * (h + 1)]);
                    assert!(proof.complete(&mut rng));
                    let mut order: Vec<u32> = (0..proof.num.len() as u32).collect();
                    rng.shuffle(&mut order);
                    proof.prune(&order, hard);
                    assert!(proof.shown.iter().any(|&s| !s));
                    let clue = clue_of(w, h, &proof.sol, &proof.shown);
                    assert_eq!(brute(w, h, &clue), 1, "{w}x{h} seed {seed} hard={hard}");
                }
            }
        }
    }

    #[test]
    fn unique_boards_above_the_limits_are_proved() {
        for (w, h, hard) in [(22, 15, true), (50, 30, false), (50, 30, true), (100, 70, false), (2, 700, false)] {
            for seed in 0..3 {
                let (sol, shown) = make_unique(w, h, hard, &mut Rng::new(seed)).unwrap();
                assert!(!has_loop(w, h, &sol));
                let clue = clue_of(w, h, &sol, &shown);
                assert!(solves(w, h, &clue, hard), "{w}x{h} seed {seed} hard={hard}");
                let count = shown.iter().filter(|&&s| s).count();
                assert!(count * 3 < shown.len() * 2, "{w}x{h}: {count} of {}", shown.len());
            }
        }
    }

    #[test]
    fn without_unique_the_boards_are_those_of_before() {
        for (params, seed, before) in [
            ("", "a", 0x18c8_cfe8u32),
            ("w=5,h=5,diff=easy", "b", 0xeeab_c820),
            ("w=12,h=10,diff=hard", "c", 0x6134_4034),
            ("w=20,h=15,diff=hard", "d", 0x875f_80ad),
            ("w=22,h=15,diff=hard", "e", 0x85ac_4825),
            ("w=40,h=30,diff=easy", "f", 0xb688_1356),
            ("w=40,h=31,diff=easy", "g", 0x0f73_cc83),
            ("w=200,h=140,diff=easy", "h", 0x2ce1_62e7),
            ("w=2,h=2,diff=hard", "i", 0x7560_f66f),
        ] {
            let hash = |params: &str| {
                let d = generate("slants", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            let off = if params.is_empty() { "unique=off".into() } else { format!("{params},unique=off") };
            assert_eq!(hash(&off), before, "{off}");
        }
    }

    /// Run with `--release -- --ignored --nocapture unique_shares`.
    #[test]
    #[ignore = "a measurement"]
    fn unique_shares() {
        for (w, h, hard) in [(20, 15, false), (20, 15, true), (40, 30, false), (200, 140, false), (200, 140, true)] {
            let share = |s: &[bool]| 100 * s.iter().filter(|&&s| s).count() / s.len();
            let off = make(w, h, hard, &mut Rng::new(1)).1;
            let t = std::time::Instant::now();
            let on = make_unique(w, h, hard, &mut Rng::new(1)).unwrap().1;
            println!("{w}x{h} hard={hard}: shown {}% off, {}% on, {:?}", share(&off), share(&on), t.elapsed());
        }
    }

    #[test]
    fn corrupt_descriptions_fail() {
        assert!(load("slants", &[]).is_err());
        assert!(load("slants", &[3, 3, 0]).is_err());
    }

    #[test]
    fn largest_board_is_quick_and_valid() {
        let t = std::time::Instant::now();
        let mut rng = Rng::new(5);
        let (sol, shown) = make(1500, 1000, false, &mut rng);
        println!("1500x1000 in {:?}", t.elapsed());
        assert!(shown.iter().all(|&s| s));
        assert!(!has_loop(1500, 1000, &sol));
    }
}
