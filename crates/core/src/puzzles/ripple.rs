//! Ripple Effect: fill every room of size s with 1 to s, so that two equal
//! numbers n in one row or column have at least n cells between them.
//!
//! Generation:
//! 1. A number n can fill at most 1 cell in n + 1 of a line, so legal boards
//!    are tightly packed and filling an empty grid at random gets stuck. The
//!    board therefore starts from a periodic filling that is legal (1 2 1 3
//!    along the diagonals) and is shuffled by redrawing small random patches
//!    of rooms, each kept only if the patch is filled legally again.
//! 2. Givens: cells are visited in random order and one that does not yet
//!    follow from the earlier givens (naked singles, hidden singles in a
//!    room) becomes a given. This proves the answer unique at every size and
//!    is near linear, as a number reaches at most `k` cells.
//! 3. Boards up to [`PRUNE_LIMIT`] cells then drop every given that the same
//!    singles, helped by a short bounded search, can do without.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View, Writer,
};

pub struct Ripple;

const MIN_SIDE: usize = 2;
const MAX_SIDE: usize = 2000;
/// Cells at most: generating takes about 12 s natively there.
const MAX_AREA: usize = 500_000;
/// Rooms of at most 3 leave almost nothing to find: the numbers 1 to 3 pack so
/// tightly that the rooms decide them and boards have next to no givens.
const MIN_K: usize = 4;
const MAX_K: usize = 9;
/// Up to this many cells, givens are thinned out one by one.
const PRUNE_LIMIT: usize = 2500;
/// Search nodes allowed to show that a board without some given is unique.
const SEARCH_NODES: usize = 40;
/// Side of the blocks the starting board is paired off in.
const BLOCK: usize = 16;
const NONE: u32 = u32::MAX;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 6),
    ParamSpec::int("k", "Largest room", MIN_K as i64, MAX_K as i64, 5),
];

impl Puzzle for Ripple {
    fn id(&self) -> &'static str {
        "ripple"
    }
    fn name(&self) -> &'static str {
        "Ripple Effect"
    }
    fn blurb(&self) -> &'static str {
        "Fill each room with 1 to its size, keeping at least n cells between two n's in a row or column."
    }
    fn help(&self) -> &'static str {
        "Every room of s cells holds the numbers 1 to s. Two equal numbers n in the same row or column need at \
         least n cells between them. Pick a number from the toolbar (or press 1-9), then click cells to write it; \
         click again or right-click to clear, 0 selects the eraser. Clashing numbers are shown in red. Every \
         puzzle has exactly one solution. A board may have at most 500000 cells."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Tiny", "w=5,h=5,k=5"),
            ("Small", "w=6,h=6,k=5"),
            ("Medium", "w=8,h=8,k=5"),
            ("Large", "w=10,h=10,k=6"),
            ("Wide", "w=15,h=12,k=5"),
            ("Huge", "w=25,h=20,k=5"),
            ("Giant", "w=100,h=70,k=5"),
            ("Colossal", "w=600,h=400,k=5"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, k) = (p.usize("w"), p.usize("h"), p.usize("k"));
        if w * h > MAX_AREA {
            return Err(format!("the board may have at most {MAX_AREA} cells"));
        }
        let (rooms, sol) = build(w, h, k, rng);
        let given = choose_givens(w, h, &rooms, &sol, rng);

        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(k as u64);
        // Room ids are numbered in order of first appearance; each is written
        // as its distance back from the next new one (0 opens a room).
        let mut next = 0u32;
        for &r in &rooms.of {
            out.var((next - r) as u64);
            next += (r == next) as u32;
        }
        for &v in &sol {
            out.u8(v);
        }
        for chunk in given.chunks(8) {
            out.u8(chunk.iter().enumerate().fold(0, |b, (i, &g)| b | (g as u8) << i));
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let corrupt = || "puzzle description is corrupt".to_string();
        let mut r = Reader::new(desc);
        let w = r.range(MIN_SIDE, MAX_SIDE)?;
        let h = r.range(MIN_SIDE, MAX_SIDE)?;
        let k = r.range(MIN_K, MAX_K)?;
        let n = w * h;
        let mut of = Vec::with_capacity(n);
        let mut size: Vec<usize> = Vec::new();
        for _ in 0..n {
            let back = r.range(0, size.len())?;
            let id = size.len() - back;
            if back == 0 {
                size.push(0);
            }
            size[id] += 1;
            if size[id] > k {
                return Err(corrupt());
            }
            of.push(id as u32);
        }
        let rooms = Rooms::new(of, size.len());
        let sol = r.take(n)?.to_vec();
        for room in 0..rooms.len() {
            let cells = rooms.cells(room);
            let mut seen = 0u16;
            for &c in cells {
                let v = sol[c as usize];
                if v == 0 || v as usize > cells.len() || seen & bit(v) != 0 {
                    return Err(corrupt());
                }
                seen |= bit(v);
            }
        }
        for (i, &v) in sol.iter().enumerate() {
            if [1, 3].into_iter().any(|dir| ray(w, h, i, dir, v as usize).any(|j| sol[j] == v)) {
                return Err(corrupt());
            }
        }
        let bits = r.take(n.div_ceil(8))?;
        let given: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        Ok(Session::boxed(RippleGame::new(w, h, k, rooms, sol, given)))
    }
}

fn bit(v: u8) -> u16 {
    1 << (v - 1)
}

/// The cells up to `reach` steps from `i` in one of the four directions.
fn ray(w: usize, h: usize, i: usize, dir: usize, reach: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    let room = [x, w - 1 - x, y, h - 1 - y][dir];
    (1..=reach.min(room)).map(move |d| match dir {
        0 => i - d,
        1 => i + d,
        2 => i - d * w,
        _ => i + d * w,
    })
}

/// The rooms of a board: the room of each cell and the cells of each room.
struct Rooms {
    of: Vec<u32>,
    off: Vec<u32>,
    list: Vec<u32>,
}

impl Rooms {
    fn new(of: Vec<u32>, count: usize) -> Rooms {
        let mut off = vec![0u32; count + 1];
        for &r in &of {
            off[r as usize + 1] += 1;
        }
        for i in 0..count {
            off[i + 1] += off[i];
        }
        let mut next = off.clone();
        let mut list = vec![0u32; of.len()];
        for (c, &r) in of.iter().enumerate() {
            list[next[r as usize] as usize] = c as u32;
            next[r as usize] += 1;
        }
        Rooms { of, off, list }
    }

    fn len(&self) -> usize {
        self.off.len() - 1
    }

    fn cells(&self, r: usize) -> &[u32] {
        &self.list[self.off[r] as usize..self.off[r + 1] as usize]
    }
}

// ----- Drawing rooms and numbers -----

/// A board that is always legal: every room holds 1 to its size, every number
/// obeys the distance rule, and cells without a room are empty.
struct Maker {
    w: usize,
    h: usize,
    k: usize,
    of: Vec<u32>,
    val: Vec<u8>,
    rooms: Vec<Vec<u32>>,
    free_ids: Vec<u32>,
}

impl Maker {
    /// The numbers the distance rule forbids in cell `i`.
    fn blocked(&self, i: usize) -> u16 {
        let mut mask = 0;
        for dir in 0..4 {
            for (d, j) in ray(self.w, self.h, i, dir, self.k).enumerate() {
                let v = self.val[j];
                if v as usize > d {
                    mask |= bit(v);
                }
            }
        }
        mask
    }

    fn open(&mut self, cells: &[u32], vals: &[u8]) -> u32 {
        let id = self.free_ids.pop().unwrap_or_else(|| {
            self.rooms.push(Vec::new());
            self.rooms.len() as u32 - 1
        });
        for (&c, &v) in cells.iter().zip(vals) {
            self.of[c as usize] = id;
            self.val[c as usize] = v;
        }
        self.rooms[id as usize] = cells.to_vec();
        id
    }

    fn close(&mut self, id: u32) {
        for c in std::mem::take(&mut self.rooms[id as usize]) {
            self.of[c as usize] = NONE;
            self.val[c as usize] = 0;
        }
        self.free_ids.push(id);
    }

    /// A random polyomino of up to `size` free cells containing `i`.
    fn shape(&self, i: usize, size: usize, rng: &mut Rng) -> Vec<u32> {
        let mut cells = vec![i as u32];
        let mut edge: Vec<u32> = Vec::new();
        let mut last = i;
        while cells.len() < size {
            for dir in 0..4 {
                edge.extend(ray(self.w, self.h, last, dir, 1).filter(|&j| self.of[j] == NONE).map(|j| j as u32));
            }
            loop {
                if edge.is_empty() {
                    return cells;
                }
                let j = edge.swap_remove(rng.below(edge.len()));
                if !cells.contains(&j) {
                    cells.push(j);
                    last = j as usize;
                    break;
                }
            }
        }
        cells
    }

    /// Cover the free cells among `window` with filled rooms, the most
    /// constrained cell first, backtracking within a budget of rooms tried.
    fn search(&mut self, window: &[u32], budget: &mut usize, rng: &mut Rng) -> bool {
        let all = (1u16 << self.k) - 1;
        let mut best: Option<(usize, u32)> = None;
        for &c in window {
            let c = c as usize;
            if self.of[c] == NONE {
                let n = (all & !self.blocked(c)).count_ones();
                if best.is_none_or(|(_, m)| n < m) {
                    best = Some((c, n));
                }
            }
        }
        let Some((i, n)) = best else { return true };
        if n == 0 {
            return false;
        }
        for _ in 0..8 {
            if *budget == 0 {
                break;
            }
            *budget -= 1;
            // Larger sizes a little more often; small rooms pack badly.
            let size = 1 + rng.below(self.k).max(rng.below(self.k));
            let cells = self.shape(i, size, rng);
            let s = cells.len();
            let full = (1u16 << s) - 1;
            let mut allowed = [0u16; MAX_K];
            let mut union = 0;
            for (a, &c) in allowed.iter_mut().zip(&cells) {
                *a = full & !self.blocked(c as usize);
                union |= *a;
            }
            let mut vals = [0u8; MAX_K];
            let mut nodes = 100;
            if union != full || !fill(&allowed[..s], &mut vals[..s], 0, &mut nodes, rng) {
                continue;
            }
            let id = self.open(&cells, &vals[..s]);
            if self.search(window, budget, rng) {
                return true;
            }
            self.close(id);
        }
        false
    }

    /// Draw the rooms `ids` afresh. On failure everything stays as it was.
    fn redo(&mut self, ids: &[u32], rng: &mut Rng) -> bool {
        let mut window = Vec::new();
        let mut old: Vec<(Vec<u32>, Vec<u8>)> = Vec::with_capacity(ids.len());
        for &id in ids {
            let cells = self.rooms[id as usize].clone();
            let vals = cells.iter().map(|&c| self.val[c as usize]).collect();
            window.extend_from_slice(&cells);
            old.push((cells, vals));
            self.close(id);
        }
        rng.shuffle(&mut window);
        let mut budget = 4 * window.len() + 20;
        if self.search(&window, &mut budget, rng) {
            return true;
        }
        for (cells, vals) in old {
            self.open(&cells, &vals);
        }
        false
    }

    /// Redo a random room with some of its neighbours.
    fn mutate(&mut self, i: usize, rng: &mut Rng) {
        let target = 3 + rng.below(2 * self.k + 4);
        let mut ids = vec![self.of[i]];
        let mut cells = self.rooms[self.of[i] as usize].clone();
        for _ in 0..3 * target {
            if cells.len() >= target {
                break;
            }
            let c = cells[rng.below(cells.len())] as usize;
            for j in ray(self.w, self.h, c, rng.below(4), 1) {
                let id = self.of[j];
                if !ids.contains(&id) {
                    ids.push(id);
                    cells.extend_from_slice(&self.rooms[id as usize]);
                }
            }
        }
        self.redo(&ids, rng);
    }

    /// The starting board: 1 2 1 3 repeated along every diagonal, so the 1s
    /// form a checkerboard, cut into rooms {1}, {1,2} and {1,2,3} block by
    /// block.
    fn periodic(&mut self, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        let turn = if rng.below(2) == 0 { 1 } else { 3 };
        let phase = |i: usize| (i % w + turn * (i / w)) % 4;
        // Every 3 needs a 2 of its own, so the rarer phase holds the 3s.
        let count = |p: usize| (0..w * h).filter(|&i| phase(i) == p).count();
        let word: [u8; 4] = if count(1) >= count(3) { [1, 2, 1, 3] } else { [1, 3, 1, 2] };
        // Blocks a multiple of four long hold as many 2s as 3s; the last one
        // takes the remainder.
        let cuts = |len: usize| {
            let mut c: Vec<usize> = (0..(len / BLOCK).max(1)).map(|b| b * BLOCK).collect();
            c.push(len);
            c
        };
        let (xs, ys) = (cuts(w), cuts(h));
        for y in ys.windows(2) {
            for x in xs.windows(2) {
                self.pair_off([x[0], x[1], y[0], y[1]], |i| word[phase(i)], rng);
            }
        }
        for i in 0..w * h {
            if self.of[i] == NONE {
                self.open(&[i as u32], &[1]);
            }
        }
    }

    /// Give every 2 and 3 of a block its partners. There are never more 2s
    /// and 3s than 1s; a cell that finds its partners taken takes them over,
    /// and the cell robbed looks again.
    fn pair_off(&mut self, [x0, x1, y0, y1]: [usize; 4], num: impl Fn(usize) -> u8, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        let inside = |i: usize| (x0..x1).contains(&(i % w)) && (y0..y1).contains(&(i / w));
        let mut todo: Vec<u32> = (y0..y1).rev().flat_map(|y| (x0..x1).rev().map(move |x| (y * w + x) as u32)).collect();
        todo.retain(|&i| num(i as usize) != 1);
        let mut steps = 0usize;
        // Partner cells and how many rooms they would break up.
        let mut options: Vec<([usize; 2], usize)> = Vec::new();
        while let Some(i) = todo.pop() {
            let i = i as usize;
            // A 3 may have taken this 2 while it waited.
            if self.of[i] != NONE {
                continue;
            }
            let v = num(i);
            options.clear();
            // Partners to the left or above are wanted by no later cell.
            for dir in [0, 2, 1, 3] {
                for one in ray(w, h, i, dir, 1).filter(|&j| inside(j)) {
                    if v == 2 {
                        options.push(([one, one], (self.of[one] != NONE) as usize));
                        continue;
                    }
                    for next in [dir, 0, 2, 1, 3] {
                        for two in ray(w, h, one, next, 1).filter(|&j| inside(j) && num(j) == 2) {
                            let (a, b) = (self.of[one], self.of[two]);
                            let broken = (a != NONE) as usize + (b != NONE && b != a) as usize;
                            options.push(([one, two], broken));
                        }
                    }
                }
            }
            let fewest = options.iter().map(|o| o.1).min().unwrap_or(0);
            let pick =
                if fewest == 0 { options.iter().position(|o| o.1 == 0).unwrap_or(0) } else { rng.below(options.len()) };
            steps += 1;
            assert!(steps < 10_000_000, "no starting board");
            let ([one, two], _) = options[pick];
            for c in [one, two] {
                let id = self.of[c];
                if id != NONE {
                    todo.extend(self.rooms[id as usize].iter().filter(|&&d| num(d as usize) != 1));
                    self.close(id);
                }
            }
            if v == 2 {
                self.open(&[i as u32, one as u32], &[2, 1]);
            } else {
                self.open(&[i as u32, one as u32, two as u32], &[3, 1, 2]);
            }
        }
    }
}

/// Give the cells distinct numbers from their `allowed` masks, the most
/// constrained cell first, in random order, within a node budget.
fn fill(allowed: &[u16], vals: &mut [u8], used: u16, budget: &mut usize, rng: &mut Rng) -> bool {
    let mut best = None;
    for (i, &a) in allowed.iter().enumerate() {
        if vals[i] == 0 {
            let m = a & !used;
            if best.is_none_or(|(_, b): (usize, u16)| m.count_ones() < b.count_ones()) {
                best = Some((i, m));
            }
        }
    }
    let Some((i, mut mask)) = best else { return true };
    while mask != 0 && *budget > 0 {
        *budget -= 1;
        let v = rng.bit(mask.into()) as u8;
        mask &= !(1 << v);
        vals[i] = v + 1;
        if fill(allowed, vals, used | 1 << v, budget, rng) {
            return true;
        }
        vals[i] = 0;
    }
    false
}

/// Rooms of at most `k` cells and numbers obeying both rules.
fn build(w: usize, h: usize, k: usize, rng: &mut Rng) -> (Rooms, Vec<u8>) {
    let n = w * h;
    let mut m = Maker { w, h, k, of: vec![NONE; n], val: vec![0; n], rooms: Vec::new(), free_ids: Vec::new() };
    m.periodic(rng);
    // Every cell is redrawn several times over.
    for _ in 0..n.max(200) {
        m.mutate(rng.below(n), rng);
    }

    // Number the rooms in order of first appearance.
    let mut label = vec![NONE; m.rooms.len()];
    let mut count = 0;
    let of =
        m.of.iter()
            .map(|&id| {
                if label[id as usize] == NONE {
                    label[id as usize] = count;
                    count += 1;
                }
                label[id as usize]
            })
            .collect();
    (Rooms::new(of, count as usize), m.val)
}

// ----- Solving -----

/// Candidates of a partly solved board.
#[derive(Clone)]
struct State {
    cand: Vec<u16>,
    done: Vec<bool>,
    left: usize,
}

struct Solver<'a> {
    w: usize,
    h: usize,
    rooms: &'a Rooms,
    /// Cells down to one candidate whose consequences are still to be drawn.
    singles: Vec<u32>,
    /// Rooms that lost a candidate since they were last looked at.
    dirty: Vec<u32>,
    is_dirty: Vec<bool>,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, rooms: &'a Rooms) -> Solver<'a> {
        Solver { w, h, rooms, singles: Vec::new(), dirty: Vec::new(), is_dirty: vec![false; rooms.len()] }
    }

    /// The state with nothing given; rooms of one cell are queued.
    fn start(&mut self) -> State {
        let n = self.w * self.h;
        let mut cand = vec![0; n];
        self.clear();
        for r in 0..self.rooms.len() {
            let cells = self.rooms.cells(r);
            for &c in cells {
                cand[c as usize] = (1u16 << cells.len()) - 1;
                if cells.len() == 1 {
                    self.singles.push(c);
                }
            }
            self.mark(r);
        }
        State { cand, done: vec![false; n], left: n }
    }

    fn clear(&mut self) {
        self.singles.clear();
        for r in self.dirty.drain(..) {
            self.is_dirty[r as usize] = false;
        }
    }

    fn mark(&mut self, r: usize) {
        if !self.is_dirty[r] {
            self.is_dirty[r] = true;
            self.dirty.push(r as u32);
        }
    }

    /// Fix cell `c` to `v`; false if it cannot hold it.
    fn assign(&mut self, s: &mut State, c: usize, v: u8) -> bool {
        if s.cand[c] & bit(v) == 0 {
            return false;
        }
        if s.cand[c] != bit(v) {
            s.cand[c] = bit(v);
            self.singles.push(c as u32);
            self.mark(self.rooms.of[c] as usize);
        }
        true
    }

    fn remove(&mut self, s: &mut State, c: usize, mask: u16) -> bool {
        if s.cand[c] & mask == 0 {
            return true;
        }
        s.cand[c] &= !mask;
        if s.cand[c].count_ones() == 1 {
            self.singles.push(c as u32);
        }
        self.mark(self.rooms.of[c] as usize);
        s.cand[c] != 0
    }

    /// Apply naked and hidden singles until nothing changes; false on a
    /// contradiction.
    fn propagate(&mut self, s: &mut State) -> bool {
        let rooms = self.rooms;
        loop {
            if let Some(c) = self.singles.pop() {
                let c = c as usize;
                if s.done[c] {
                    continue;
                }
                s.done[c] = true;
                s.left -= 1;
                let mask = s.cand[c];
                if mask == 0 {
                    return false;
                }
                let v = mask.trailing_zeros() as usize + 1;
                for &d in rooms.cells(rooms.of[c] as usize) {
                    if d as usize != c && !self.remove(s, d as usize, mask) {
                        return false;
                    }
                }
                for dir in 0..4 {
                    for d in ray(self.w, self.h, c, dir, v) {
                        if !self.remove(s, d, mask) {
                            return false;
                        }
                    }
                }
            } else if let Some(r) = self.dirty.pop() {
                let r = r as usize;
                self.is_dirty[r] = false;
                let cells = rooms.cells(r);
                let (mut once, mut twice) = (0u16, 0u16);
                for &c in cells {
                    twice |= once & s.cand[c as usize];
                    once |= s.cand[c as usize];
                }
                if once != (1u16 << cells.len()) - 1 {
                    return false;
                }
                for &c in cells {
                    let c = c as usize;
                    let only = s.cand[c] & once & !twice;
                    if only != 0 && s.cand[c].count_ones() > 1 {
                        if only.count_ones() > 1 {
                            return false;
                        }
                        s.cand[c] = only;
                        self.singles.push(c as u32);
                        self.mark(r);
                    }
                }
            } else {
                return true;
            }
        }
    }

    /// Whether `givens` leave exactly one solution, as far as singles and a
    /// search of at most `nodes` guesses can tell.
    fn unique(&mut self, sol: &[u8], given: &[bool], nodes: usize) -> bool {
        let mut s = self.start();
        for (c, &g) in given.iter().enumerate() {
            if g && !self.assign(&mut s, c, sol[c]) {
                return false;
            }
        }
        if !self.propagate(&mut s) {
            return false;
        }
        if s.left == 0 {
            return true;
        }
        let (mut stack, mut found, mut used) = (vec![s], 0, 0);
        while let Some(s) = stack.pop() {
            if s.left == 0 {
                found += 1;
                if found > 1 {
                    return false;
                }
                continue;
            }
            let c = (0..s.cand.len()).filter(|&c| !s.done[c]).min_by_key(|&c| s.cand[c].count_ones());
            let Some(c) = c else { return false };
            let mut mask = s.cand[c];
            while mask != 0 {
                used += 1;
                if used > nodes {
                    return false;
                }
                let v = mask.trailing_zeros() as u8 + 1;
                mask &= mask - 1;
                let mut next = s.clone();
                self.clear();
                if self.assign(&mut next, c, v) && self.propagate(&mut next) {
                    stack.push(next);
                }
            }
        }
        found == 1
    }
}

/// Givens from which the solution follows, which makes it unique.
fn choose_givens(w: usize, h: usize, rooms: &Rooms, sol: &[u8], rng: &mut Rng) -> Vec<bool> {
    let n = w * h;
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    let mut solver = Solver::new(w, h, rooms);
    let mut s = solver.start();
    let ok = solver.propagate(&mut s);
    debug_assert!(ok);
    let mut given = vec![false; n];
    for &c in &order {
        let c = c as usize;
        if s.left > 0 && !s.done[c] {
            given[c] = true;
            let ok = solver.assign(&mut s, c, sol[c]) && solver.propagate(&mut s);
            debug_assert!(ok);
        }
    }
    if n <= PRUNE_LIMIT {
        for &c in &order {
            let c = c as usize;
            if given[c] {
                given[c] = false;
                given[c] = !solver.unique(sol, &given, SEARCH_NODES);
                solver.clear();
            }
        }
    }
    given
}

// ----- Playing -----

struct RippleGame {
    w: usize,
    h: usize,
    k: usize,
    rooms: Rooms,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// The number in each cell, 0 for none. Givens hold theirs.
    val: Vec<u8>,
    /// How often each number stands in each room.
    count: Vec<[u8; MAX_K]>,
    empty: usize,
    /// Numbers beyond the first of their kind in a room.
    dups: usize,
    /// Pairs of equal numbers too close in a row or column.
    close: usize,
    /// Selected number less one, or `k` for the eraser.
    tool: usize,
    /// What the current drag writes.
    stroke: u8,
}

enum RippleMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl RippleGame {
    fn new(w: usize, h: usize, k: usize, rooms: Rooms, sol: Vec<u8>, given: Vec<bool>) -> RippleGame {
        let val = sol.iter().zip(&given).map(|(&v, &g)| if g { v } else { 0 }).collect();
        let count = vec![[0; MAX_K]; rooms.len()];
        let mut game =
            RippleGame { w, h, k, rooms, sol, given, val, count, empty: 0, dups: 0, close: 0, tool: 0, stroke: 0 };
        game.recount();
        game
    }

    /// Other cells holding `v` that are too close to cell `i`.
    fn partners(&self, i: usize, v: u8) -> usize {
        if v == 0 {
            return 0;
        }
        (0..4).map(|dir| ray(self.w, self.h, i, dir, v as usize).filter(|&j| self.val[j] == v).count()).sum()
    }

    fn recount(&mut self) {
        self.count.fill([0; MAX_K]);
        (self.empty, self.dups, self.close) = (0, 0, 0);
        let mut twice = 0;
        for i in 0..self.val.len() {
            let v = self.val[i];
            if v == 0 {
                self.empty += 1;
                continue;
            }
            let n = &mut self.count[self.rooms.of[i] as usize][v as usize - 1];
            self.dups += (*n > 0) as usize;
            *n += 1;
            twice += self.partners(i, v);
        }
        self.close = twice / 2;
    }

    fn set(&mut self, i: usize, v: u8) {
        let old = self.val[i];
        let room = self.rooms.of[i] as usize;
        if old != 0 {
            self.close -= self.partners(i, old);
            let n = &mut self.count[room][old as usize - 1];
            *n -= 1;
            self.dups -= (*n > 0) as usize;
        } else {
            self.empty -= 1;
        }
        self.val[i] = v;
        if v != 0 {
            self.close += self.partners(i, v);
            let n = &mut self.count[room][v as usize - 1];
            self.dups += (*n > 0) as usize;
            *n += 1;
        } else {
            self.empty += 1;
        }
    }

    fn clashes(&self, i: usize) -> bool {
        let v = self.val[i];
        v != 0 && (self.count[self.rooms.of[i] as usize][v as usize - 1] > 1 || self.partners(i, v) > 0)
    }

    fn paint(&self, i: usize) -> Act<RippleMove> {
        if self.given[i] || self.val[i] == self.stroke {
            return Act::None;
        }
        Act::Move(RippleMove::Set(i as u32, self.stroke))
    }
}

impl Rules for RippleGame {
    type Move = RippleMove;

    /// The equal digits of its room, and those too close to it in line.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let i = y * self.w + x;
        if x >= self.w || y >= self.h || !self.clashes(i) {
            return Vec::new();
        }
        let v = self.val[i];
        let room = self.rooms.of[i] as usize;
        let room = &self.rooms.list[self.rooms.off[room] as usize..self.rooms.off[room + 1] as usize];
        let near = (0..4).flat_map(|dir| ray(self.w, self.h, i, dir, v as usize));
        let cells = room.iter().map(|&j| j as usize).chain(near).filter(|&j| self.val[j] == v);
        cells.map(|j| (j % self.w, j / self.w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn input(&mut self, input: &Input) -> Act<RippleMove> {
        match *input {
            Input::Down { x, y, button } => {
                let Some(i) = cell_at(x, y, self.w, self.h) else { return Act::None };
                self.stroke = match button {
                    Button::Left if self.tool < self.k && self.val[i] != self.tool as u8 + 1 => self.tool as u8 + 1,
                    // Clicking a given must not turn a drag into erasing.
                    Button::Left if self.tool < self.k && self.given[i] => self.tool as u8 + 1,
                    Button::Middle => return Act::None,
                    _ => 0,
                };
                self.paint(i)
            }
            Input::Drag { x, y, button } if button != Button::Middle => match cell_at(x, y, self.w, self.h) {
                Some(i) => self.paint(i),
                None => Act::None,
            },
            Input::Key(key) => {
                let tool = match char::from_u32(key).and_then(|ch| ch.to_digit(10)) {
                    Some(0) => self.k,
                    Some(d) if d as usize <= self.k => d as usize - 1,
                    _ if key == crate::key::BACKSPACE => self.k,
                    _ => return Act::None,
                };
                self.tool = tool;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &RippleMove) -> Option<String> {
        let RippleMove::Set(i, v) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        Some(match v {
            0 => format!("{} cleared", at(i as usize)),
            _ => format!("{} = {v}", at(i as usize)),
        })
    }

    fn apply(&mut self, mv: RippleMove) -> RippleMove {
        match mv {
            RippleMove::Set(i, v) => {
                let old = self.val[i as usize];
                self.set(i as usize, v);
                RippleMove::Set(i, old)
            }
            RippleMove::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                RippleMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.dups == 0 && self.close == 0
    }

    fn solve_move(&self) -> RippleMove {
        RippleMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<RippleMove>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| RippleMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let mut s = format!("{} cell{} empty", self.empty, plural(self.empty));
        if self.dups > 0 {
            s.push_str(&format!(", {} repeat{} in rooms", self.dups, plural(self.dups)));
        }
        if self.close > 0 {
            s.push_str(&format!(", {} pair{} too close", self.close, plural(self.close)));
        }
        s.push('.');
        s
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (1..=self.k).map(|v| Tool { label: v.to_string(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.k);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let detail = s == 1 && v.scale >= 4.0;
        let fill = |i: usize| {
            if detail && self.clashes(i) {
                t.err_bg
            } else if self.given[i] {
                t.given
            } else if !detail && self.val[i] != 0 {
                t.accent_bg
            } else {
                t.cell
            }
        };
        // Fills: one rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = fill(y * w + x);
                let start = x;
                x += s;
                while x < x1 && fill(y * w + x) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if !detail {
            c.frame(t, w, h);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        let of = &self.rooms.of;
        let (width, e) = (0.08, 0.04);
        // Room borders, merged into runs along each grid line.
        for x in x0.max(1)..(x1 + 1).min(w) {
            let mut y = y0;
            while y < y1 {
                let start = y;
                while y < y1 && of[y * w + x - 1] != of[y * w + x] {
                    y += 1;
                }
                if y > start {
                    c.line(x as f32, start as f32 - e, x as f32, y as f32 + e, width, t.grid_bold);
                }
                y += 1;
            }
        }
        for y in y0.max(1)..(y1 + 1).min(h) {
            let mut x = x0;
            while x < x1 {
                let start = x;
                while x < x1 && of[(y - 1) * w + x] != of[y * w + x] {
                    x += 1;
                }
                if x > start {
                    c.line(start as f32 - e, y as f32, x as f32 + e, y as f32, width, t.grid_bold);
                }
                x += 1;
            }
        }
        if v.scale >= 9.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    if self.val[i] == 0 {
                        continue;
                    }
                    let colour = if self.clashes(i) {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.num(x as f32 + 0.5, y as f32 + 0.5, 0.62, colour, self.val[i] as u64);
                }
            }
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(w: usize, h: usize, k: usize, seed: u64) -> (Rooms, Vec<u8>, Vec<bool>) {
        let mut rng = Rng::new(seed);
        let (rooms, sol) = build(w, h, k, &mut rng);
        let given = choose_givens(w, h, &rooms, &sol, &mut rng);
        (rooms, sol, given)
    }

    /// Both rules, checked straight from their wording.
    fn obeys(w: usize, h: usize, k: usize, rooms: &Rooms, val: &[u8]) {
        for r in 0..rooms.len() {
            let cells = rooms.cells(r);
            assert!(!cells.is_empty() && cells.len() <= k);
            let mut nums: Vec<u8> = cells.iter().map(|&c| val[c as usize]).collect();
            nums.sort_unstable();
            assert_eq!(nums, (1..=cells.len() as u8).collect::<Vec<_>>());
            // Connected: grow from the first cell.
            let mut seen = vec![cells[0]];
            let mut head = 0;
            while head < seen.len() {
                let a = seen[head] as usize;
                head += 1;
                for &b in cells {
                    let (dx, dy) = ((a % w).abs_diff(b as usize % w), (a / w).abs_diff(b as usize / w));
                    if dx + dy == 1 && !seen.contains(&b) {
                        seen.push(b);
                    }
                }
            }
            assert_eq!(seen.len(), cells.len(), "room in pieces");
        }
        for y in 0..h {
            for x in 0..w {
                let n = val[y * w + x] as usize;
                for d in 1..=n {
                    assert!(x + d >= w || val[y * w + x + d] as usize != n, "row pair too close");
                    assert!(y + d >= h || val[(y + d) * w + x] as usize != n, "column pair too close");
                }
            }
        }
    }

    /// Count solutions by trying every number in reading order.
    fn brute(w: usize, rooms: &Rooms, val: &mut [u8], at: usize, found: &mut usize) {
        if *found > 1 {
            return;
        }
        if at == val.len() {
            *found += 1;
            return;
        }
        if val[at] != 0 {
            return brute(w, rooms, val, at + 1, found);
        }
        let cells = rooms.cells(rooms.of[at] as usize);
        for n in 1..=cells.len() as u8 {
            let clash = cells.iter().any(|&c| val[c as usize] == n)
                || (0..val.len()).any(|j| {
                    val[j] == n
                        && ((j / w == at / w && (j % w).abs_diff(at % w) <= n as usize)
                            || (j % w == at % w && (j / w).abs_diff(at / w) <= n as usize))
                });
            if !clash {
                val[at] = n;
                brute(w, rooms, val, at + 1, found);
                val[at] = 0;
            }
        }
    }

    #[test]
    fn generated_boards_obey_the_rules() {
        for (w, h, k) in [(3, 3, 9), (6, 6, 5), (10, 10, 6), (20, 15, 4), (30, 30, 9), (60, 50, 5)] {
            for seed in 0..4 {
                let (rooms, sol, given) = make(w, h, k, seed);
                obeys(w, h, k, &rooms, &sol);
                assert!(given.iter().any(|g| !g), "everything given");
            }
        }
    }

    /// Every board's starting blocks are of these shapes, so this covers all
    /// sizes: the pairing always ends.
    #[test]
    fn every_block_shape_has_a_starting_board() {
        for w in MIN_SIDE..2 * BLOCK {
            for h in MIN_SIDE..2 * BLOCK {
                for seed in 0..3 {
                    let n = w * h;
                    let mut m = Maker {
                        w,
                        h,
                        k: MIN_K,
                        of: vec![NONE; n],
                        val: vec![0; n],
                        rooms: Vec::new(),
                        free_ids: Vec::new(),
                    };
                    m.periodic(&mut Rng::new(seed));
                    assert!(m.of.iter().all(|&r| r != NONE));
                    assert!((0..n).all(|i| m.blocked(i) & bit(m.val[i]) == 0), "{w}x{h}");
                }
            }
        }
    }

    #[test]
    fn brute_force_finds_one_solution() {
        for (w, h, k) in [(4, 4, 4), (5, 5, 5), (6, 6, 5), (3, 7, 9)] {
            for seed in 0..15 {
                let (rooms, sol, given) = make(w, h, k, seed);
                let mut val: Vec<u8> = sol.iter().zip(&given).map(|(&v, &g)| if g { v } else { 0 }).collect();
                let mut found = 0;
                brute(w, &rooms, &mut val, 0, &mut found);
                assert_eq!(found, 1, "{w}x{h} k={k} seed {seed}");
            }
        }
    }

    #[test]
    fn typing_the_solution_wins() {
        let desc = crate::generate("ripple", "w=8,h=7,k=5", "typing").unwrap();
        let mut game = crate::load("ripple", &desc).unwrap();
        // w, h, k, one byte per room id on a board this small, then the numbers.
        let sol = desc[3 + 56..3 + 56 + 56].to_vec();
        for (i, &v) in sol.iter().enumerate() {
            assert!(!game.solved() || game.status().starts_with("0 "));
            let (x, y) = ((i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5);
            game.input(&Input::Key('0' as u32 + v as u32));
            // Clicking a cell that already holds the number would clear it.
            let before = game.status();
            game.input(&Input::Down { x, y, button: Button::Left });
            game.input(&Input::Up { x, y, button: Button::Left });
            if game.status() != before && game.status().matches(',').count() > before.matches(',').count() {
                panic!("the solution clashes: {}", game.status());
            }
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn counters_follow_the_moves() {
        let (rooms, sol, given) = make(9, 9, 6, 3);
        let mut game = RippleGame::new(9, 9, 6, rooms, sol, given);
        let mut rng = Rng::new(4);
        for _ in 0..2000 {
            let i = rng.below(81);
            game.set(i, rng.below(7) as u8);
            let now = (game.empty, game.dups, game.close);
            game.recount();
            assert_eq!(now, (game.empty, game.dups, game.close));
        }
    }

    #[test]
    fn a_huge_board() {
        let start = std::time::Instant::now();
        let (rooms, sol, given) = make(600, 400, 5, 1);
        println!(
            "600x400: {:?}, {} rooms, {} givens",
            start.elapsed(),
            rooms.len(),
            given.iter().filter(|&&g| g).count()
        );
        obeys(600, 400, 5, &rooms, &sol);
        assert!(Solver::new(600, 400, &rooms).unique(&sol, &given, 0));
    }

    /// Seeds and saves of boards with k of 4 or more keep their boards: the
    /// hashes were recorded while the smallest k was 3.
    #[test]
    fn fixed_seeds_give_the_same_boards() {
        for (params, seed, want) in [
            ("w=8,h=8,k=4", "a", 0x087c1be644b7429b),
            ("w=30,h=20,k=4", "b", 0x061d8bd466d92c53),
            ("w=10,h=10,k=6", "c", 0x0edc71edc2c420d1),
            ("w=60,h=50,k=5", "d", 0x4f80c8d99a8d2d17),
            ("w=12,h=9,k=9", "e", 0x94c1fea921b99050),
        ] {
            let desc = crate::generate("ripple", params, seed).unwrap();
            let hash = desc.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            assert_eq!(hash, want, "{params} {seed}");
        }
    }

    /// A link made when k could be 3 opens as the k=4 board of its seed.
    #[test]
    fn a_link_with_k_3_opens_with_4() {
        assert_eq!(crate::normalize("ripple", "w=8,h=8,k=3").unwrap(), "w=8,h=8,k=4");
        let old = crate::generate("ripple", "w=8,h=8,k=3", "a").unwrap();
        assert_eq!(old, crate::generate("ripple", "w=8,h=8,k=4", "a").unwrap());
        assert!(crate::load("ripple", &old).is_ok());
    }
}
