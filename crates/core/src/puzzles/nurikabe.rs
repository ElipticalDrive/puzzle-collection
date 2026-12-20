//! Nurikabe: shade cells so that the unshaded ones form numbered islands.
//!
//! Rules: every island (a group of unshaded cells joined by sides) holds
//! exactly one number, equal to its size; all shaded cells (the sea) are
//! joined by sides; no 2×2 block is entirely shaded.
//!
//! Generation, linear in the number of cells:
//! 1. Start with all sea. Visit the cells in random order; a sea cell beside
//!    no island and not needed to keep the sea connected seeds an island,
//!    which grows at random up to a random size (1 to [`MAX_TARGET`]). A cell
//!    may join an island when it touches no other island and is not an
//!    articulation of the sea (a local test on its eight neighbours, with a
//!    bounded flood when that is not enough).
//! 2. Every 2×2 block still all sea gets an island cell: a new island of one,
//!    a neighbouring island extended, or neighbouring islands merged through
//!    the cell. Where none of its four cells may change, the islands around
//!    it are cleared and the area grown again.
//! 3. Each island's number goes in a random cell of it.
//!
//! Up to [`PROVE_LIMIT`] cells a solver using a player's deductions (with a
//! bounded trial step) must decide every cell, which proves the solution
//! unique; where it cannot, the islands around a few random undecided cells
//! are cleared and grown again, keeping a change only when it leaves no more
//! cells undecided (late rounds shrink the islands so it ends). Bigger
//! boards accept any valid answer. Winning is always checked by the rules.
//!
//! With `unique` on, boards of every size have exactly one solution: above
//! the limit (and where the above fails) small islands are grown and `mend`
//! regrows them where a solver with local deductions ([`Local`]) is stuck,
//! keeping its state; the last solve starts from the numbers alone.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Nurikabe;

const MAX_SIDE: usize = 2000;
/// Boards with at most this many cells are proven to have one solution.
const PROVE_LIMIT: usize = 2000;
/// Largest size an island is grown to on purpose (merges may exceed it).
const MAX_TARGET: usize = 8;
/// Cells a fallback flood may visit before it calls a cell an articulation.
const CUT_BUDGET: usize = 400;
/// Rounds of regrowing the undecided part before starting over.
const REPAIR_ROUNDS: usize = 400;
/// Each round regrows around one in this many undecided cells.
const PICK_SHARE: usize = 24;
/// Trials run only when at most this percentage of cells is undecided.
const PROBE_PERCENT: usize = 5;
/// Passes of deduction spent on one trial assignment.
const PROBE_PASSES: usize = 6;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;
/// Below this many pixels per cell numbers are not drawn.
const TEXT_SCALE: f32 = 9.0;

const SPACING: isize = 1;
const NONE: u32 = u32::MAX;

static UNIQUE: [&str; 2] = ["off", "on"];

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Nurikabe {
    fn id(&self) -> &'static str {
        "nurikabe"
    }
    fn name(&self) -> &'static str {
        "Nurikabe"
    }
    fn blurb(&self) -> &'static str {
        "Shade cells so that every unshaded island holds one number equal to its size and the shaded sea is connected."
    }
    fn help(&self) -> &'static str {
        "Left-click a cell to shade it or clear it, right-click to mark it with a dot as surely unshaded; drag to do \
         the same to more cells. Numbered cells stay unshaded. Islands must not touch by a side, all shaded cells \
         must be joined, and no 2x2 block may be all shaded (such pools are tinted). \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. With Unique solution on there is \
         exactly one, at every size. With it off, boards of up to 2000 cells (such as 50x40) have exactly one too, \
         and on bigger ones any shading that keeps the rules wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,unique=on"),
            ("7x7", "w=7,h=7,unique=on"),
            ("10x10", "w=10,h=10,unique=on"),
            ("15x12", "w=15,h=12,unique=on"),
            ("25x20", "w=25,h=20,unique=on"),
            ("100x70", "w=100,h=70,unique=on"),
            ("600x400", "w=600,h=400,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (sea, clues) = if p.get("unique") == 1 { make_unique(w, h, rng)? } else { make(w, h, rng)? };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        let mut bits = vec![0u8; (w * h).div_ceil(8)];
        for (i, &s) in sea.iter().enumerate() {
            if s {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        out.bytes(&bits);
        out.var(clues.len() as u64);
        let mut prev = 0;
        for &(cell, n) in &clues {
            out.var((cell - prev) as u64);
            out.var(n as u64);
            prev = cell;
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

/// The four side neighbours of cell `i`, and how many there are.
fn nbrs(w: usize, h: usize, i: usize) -> ([usize; 4], usize) {
    let (x, y) = (i % w, i / w);
    let mut out = [0; 4];
    let mut m = 0;
    if y > 0 {
        out[m] = i - w;
        m += 1;
    }
    if x + 1 < w {
        out[m] = i + 1;
        m += 1;
    }
    if y + 1 < h {
        out[m] = i + w;
        m += 1;
    }
    if x > 0 {
        out[m] = i - 1;
        m += 1;
    }
    (out, m)
}

/// Whether a shading obeys the rules: no pool, one connected sea, every
/// island holding exactly one number equal to its size.
fn valid(w: usize, h: usize, sea: &dyn Fn(usize) -> bool, num: &[u32]) -> bool {
    let n = w * h;
    for by in 0..h - 1 {
        for bx in 0..w - 1 {
            let b = by * w + bx;
            if sea(b) && sea(b + 1) && sea(b + w) && sea(b + w + 1) {
                return false;
            }
        }
    }
    let mut seen = vec![false; n];
    let mut stack = Vec::new();
    let mut seas = 0;
    for s in 0..n {
        if seen[s] {
            continue;
        }
        let is_sea = sea(s);
        seen[s] = true;
        stack.push(s);
        let (mut size, mut nums, mut value) = (0usize, 0, 0u32);
        while let Some(v) = stack.pop() {
            size += 1;
            if num[v] > 0 {
                if is_sea {
                    return false;
                }
                nums += 1;
                value = num[v];
            }
            let (nb, m) = nbrs(w, h, v);
            for &u in &nb[..m] {
                if !seen[u] && sea(u) == is_sea {
                    seen[u] = true;
                    stack.push(u);
                }
            }
        }
        if is_sea {
            seas += 1;
            if seas > 1 {
                return false;
            }
        } else if nums != 1 || value as usize != size {
            return false;
        }
    }
    seas == 1
}

// ---------------------------------------------------------------------------
// Generation

/// Islands on a grid, grown while the sea stays connected.
struct Gen {
    w: usize,
    h: usize,
    /// Island of each cell, or `NONE` for sea.
    isl: Vec<u32>,
    members: Vec<Vec<u32>>,
    /// The cell holding each island's number, or `NONE` while unchosen.
    clue: Vec<u32>,
    sea: usize,
    stamp: Vec<u32>,
    epoch: u32,
    queue: Vec<u32>,
}

impl Gen {
    fn new(w: usize, h: usize) -> Gen {
        let n = w * h;
        Gen {
            w,
            h,
            isl: vec![NONE; n],
            members: Vec::new(),
            clue: Vec::new(),
            sea: n,
            stamp: vec![0; n],
            epoch: 0,
            queue: Vec::new(),
        }
    }

    fn is_sea(&self, i: usize) -> bool {
        self.isl[i] == NONE
    }

    /// The distinct islands beside cell `c`.
    fn islands_beside(&self, c: usize) -> ([u32; 4], usize) {
        let (nb, m) = nbrs(self.w, self.h, c);
        let mut ids = [NONE; 4];
        let mut k = 0;
        for &u in &nb[..m] {
            let id = self.isl[u];
            if id != NONE && !ids[..k].contains(&id) {
                ids[k] = id;
                k += 1;
            }
        }
        (ids, k)
    }

    /// Whether turning sea cell `c` into land could split the sea. Exact
    /// when the eight neighbours decide it; otherwise a bounded flood, which
    /// answers "yes" when it runs out.
    fn cuts(&mut self, c: usize) -> bool {
        let (w, h) = (self.w as isize, self.h as isize);
        let (x, y) = ((c % self.w) as isize, (c / self.w) as isize);
        let at = |dx: isize, dy: isize| {
            let (nx, ny) = (x + dx, y + dy);
            nx >= 0 && ny >= 0 && nx < w && ny < h && self.isl[(ny * w + nx) as usize] == NONE
        };
        // N E S W, and the corners between each and the next.
        let o = [at(0, -1), at(1, 0), at(0, 1), at(-1, 0)];
        let k = [at(1, -1), at(1, 1), at(-1, 1), at(-1, -1)];
        let count = o.iter().filter(|&&s| s).count();
        if count <= 1 {
            // A dead end may go; the last sea cell may not.
            return count == 0;
        }
        let groups = (0..4).filter(|&i| o[i] && !(o[(i + 3) % 4] && k[(i + 3) % 4])).count();
        if groups <= 1 {
            return false;
        }
        let (nb, m) = nbrs(self.w, self.h, c);
        let targets: Vec<usize> = nb[..m].iter().copied().filter(|&u| self.is_sea(u)).collect();
        self.epoch += 1;
        let e = self.epoch;
        self.stamp[c] = e;
        self.stamp[targets[0]] = e;
        self.queue.clear();
        self.queue.push(targets[0] as u32);
        let mut found = 1;
        let mut head = 0;
        while head < self.queue.len() && head < CUT_BUDGET {
            let v = self.queue[head] as usize;
            head += 1;
            crate::work::tick(1);
            let (nb, m) = nbrs(self.w, self.h, v);
            for &u in &nb[..m] {
                if self.stamp[u] != e && self.isl[u] == NONE {
                    self.stamp[u] = e;
                    if targets.contains(&u) {
                        found += 1;
                        if found == targets.len() {
                            return false;
                        }
                    }
                    self.queue.push(u as u32);
                }
            }
        }
        true
    }

    /// Whether an island cell lies within two steps of cell `c`.
    fn island_near(&self, c: usize) -> bool {
        let (x, y) = ((c % self.w) as isize, (c / self.w) as isize);
        (-2isize..=2).any(|dy| {
            (-2isize..=2).any(|dx| {
                let (nx, ny) = (x + dx, y + dy);
                dx.abs() + dy.abs() <= SPACING
                    && nx >= 0
                    && ny >= 0
                    && (nx as usize) < self.w
                    && (ny as usize) < self.h
                    && self.isl[ny as usize * self.w + nx as usize] != NONE
            })
        })
    }

    fn add(&mut self, c: usize, k: u32) {
        self.isl[c] = k;
        self.members[k as usize].push(c as u32);
        self.sea -= 1;
    }

    fn new_island(&mut self) -> u32 {
        self.members.push(Vec::new());
        self.clue.push(NONE);
        (self.members.len() - 1) as u32
    }

    fn clear(&mut self, k: u32, region: &mut Vec<u32>) {
        let cells = std::mem::take(&mut self.members[k as usize]);
        for &c in &cells {
            self.isl[c as usize] = NONE;
        }
        self.sea += cells.len();
        self.clue[k as usize] = NONE;
        region.extend_from_slice(&cells);
    }

    /// Seed islands at the cells of `region` in random order and grow each.
    fn seed(&mut self, region: &[u32], sizes: (usize, usize), rng: &mut Rng) {
        let mut order = region.to_vec();
        rng.shuffle(&mut order);
        let mut cand: Vec<u32> = Vec::new();
        for &c in &order {
            let c = c as usize;
            if !self.is_sea(c) || self.island_near(c) || self.cuts(c) {
                continue;
            }
            let k = self.new_island();
            self.add(c, k);
            let target = sizes.0 + rng.below(sizes.1 - sizes.0 + 1);
            cand.clear();
            let (nb, m) = nbrs(self.w, self.h, c);
            cand.extend(nb[..m].iter().map(|&u| u as u32));
            while self.members[k as usize].len() < target && !cand.is_empty() {
                let j = rng.below(cand.len());
                let v = cand.swap_remove(j) as usize;
                if !self.is_sea(v) {
                    continue;
                }
                let (nb, m) = nbrs(self.w, self.h, v);
                if nb[..m].iter().any(|&u| self.isl[u] != NONE && self.isl[u] != k) || self.cuts(v) {
                    continue;
                }
                self.add(v, k);
                cand.extend(nb[..m].iter().filter(|&&u| self.is_sea(u)).map(|&u| u as u32));
            }
        }
    }

    fn pool(&self, b: usize) -> bool {
        let w = self.w;
        self.is_sea(b) && self.is_sea(b + 1) && self.is_sea(b + w) && self.is_sea(b + w + 1)
    }

    /// Put an island cell into every all-sea block among `blocks` (top-left
    /// cells). Returns the blocks where no cell could change.
    fn fix(&mut self, blocks: &mut [u32], rng: &mut Rng) -> Vec<u32> {
        rng.shuffle(blocks);
        let mut failed = Vec::new();
        for &b in blocks.iter() {
            crate::work::tick(1);
            let b = b as usize;
            if !self.pool(b) {
                continue;
            }
            let mut cs = [b, b + 1, b + self.w, b + self.w + 1];
            rng.shuffle(&mut cs);
            let mut best: Option<(usize, usize)> = None;
            for &c in &cs {
                let beside = self.islands_beside(c).1;
                let beside = [1, 0, 2, 2, 2][beside];
                if best.is_none_or(|(m, _)| beside < m) && !self.cuts(c) {
                    best = Some((beside, c));
                    if beside == 0 {
                        break;
                    }
                }
            }
            let Some((_, c)) = best else {
                failed.push(b as u32);
                continue;
            };
            let (ids, m) = self.islands_beside(c);
            if m == 0 {
                let k = self.new_island();
                self.add(c, k);
                continue;
            }
            // Extend the largest neighbour, merging any others into it.
            let k = *ids[..m].iter().max_by_key(|&&id| self.members[id as usize].len()).unwrap();
            for &id in &ids[..m] {
                if id != k {
                    let cells = std::mem::take(&mut self.members[id as usize]);
                    for &v in &cells {
                        self.isl[v as usize] = k;
                    }
                    self.members[k as usize].extend_from_slice(&cells);
                    self.clue[id as usize] = NONE;
                    self.clue[k as usize] = NONE;
                }
            }
            self.add(c, k);
        }
        failed
    }

    /// The 2×2 blocks (top-left cells) that contain a cell of `region`.
    fn blocks_of(&mut self, region: &[u32]) -> Vec<u32> {
        let (w, h) = (self.w, self.h);
        self.epoch += 1;
        let e = self.epoch;
        let mut out = Vec::new();
        for &c in region {
            let (x, y) = (c as usize % w, c as usize / w);
            for by in y.saturating_sub(1)..=y.min(h - 2) {
                for bx in x.saturating_sub(1)..=x.min(w - 2) {
                    let b = by * w + bx;
                    if self.stamp[b] != e {
                        self.stamp[b] = e;
                        out.push(b as u32);
                    }
                }
            }
        }
        out
    }

    /// Grow islands over `region` until no block there is all sea. Areas
    /// that stay stuck are cleared more widely and grown again, a bounded
    /// number of times.
    fn settle(&mut self, region: Vec<u32>, sizes: (usize, usize), rng: &mut Rng) -> bool {
        let mut region = region;
        for round in 0..12 {
            self.seed(&region, sizes, rng);
            let mut blocks = self.blocks_of(&region);
            let failed = self.fix(&mut blocks, rng);
            crate::work::tick(region.len());
            if failed.is_empty() {
                return true;
            }
            region.clear();
            let r = 2 + round;
            let (w, h) = (self.w, self.h);
            for b in failed {
                let (bx, by) = (b as usize % w, b as usize / w);
                for y in by.saturating_sub(r)..(by + 2 + r).min(h) {
                    for x in bx.saturating_sub(r)..(bx + 2 + r).min(w) {
                        let id = self.isl[y * w + x];
                        if id != NONE {
                            self.clear(id, &mut region);
                        }
                        region.push((y * w + x) as u32);
                    }
                }
            }
            region.sort_unstable();
            region.dedup();
        }
        false
    }

    fn snapshot(&self) -> Snapshot {
        (self.isl.clone(), self.members.clone(), self.clue.clone(), self.sea)
    }

    fn restore(&mut self, s: &Snapshot) {
        self.isl.clone_from(&s.0);
        self.members.clone_from(&s.1);
        self.clue.clone_from(&s.2);
        self.sea = s.3;
    }

    fn place_clues(&mut self, rng: &mut Rng) {
        for k in 0..self.members.len() {
            if self.clue[k] == NONE && !self.members[k].is_empty() {
                self.clue[k] = self.members[k][rng.below(self.members[k].len())];
            }
        }
    }

    fn numbers(&self) -> Vec<u32> {
        let mut num = vec![0u32; self.w * self.h];
        for (k, cells) in self.members.iter().enumerate() {
            if !cells.is_empty() {
                num[self.clue[k] as usize] = cells.len() as u32;
            }
        }
        num
    }
}

/// A copy of a generator's islands: cell owners, members, clues, sea count.
type Snapshot = (Vec<u32>, Vec<Vec<u32>>, Vec<u32>, usize);

/// A solution (sea bitmap) and its numbers as (cell, value) in cell order.
type Made = (Vec<bool>, Vec<(u32, u32)>);

fn make(w: usize, h: usize, rng: &mut Rng) -> Result<Made, String> {
    let n = w * h;
    for _attempt in 0..50 {
        let mut g = Gen::new(w, h);
        if !g.settle((0..n as u32).collect(), (2, MAX_TARGET), rng) {
            continue;
        }
        g.place_clues(rng);
        if n <= PROVE_LIMIT && !prove(&mut g, rng) {
            continue;
        }
        let sea = g.isl.iter().map(|&k| k == NONE).collect();
        let num = g.numbers();
        let clues = (0..n).filter(|&i| num[i] > 0).map(|i| (i as u32, num[i])).collect();
        return Ok((sea, clues));
    }
    Err("could not generate a board of this size".into())
}

/// Regrow the parts the solver cannot decide until it decides everything:
/// each round clears the islands around a few random undecided cells and
/// grows them again, keeping the sizes; late rounds shrink the islands so
/// the search ends.
#[allow(clippy::needless_range_loop)]
fn prove(g: &mut Gen, rng: &mut Rng) -> bool {
    let (w, h, n) = (g.w, g.h, g.w * g.h);
    let rounds = REPAIR_ROUNDS;
    let mut open: Vec<u32> = Vec::new();
    let mut best: Option<(usize, Snapshot)> = None;
    for round in 0..rounds {
        let num = g.numbers();
        let p = Solver::new(w, h, &num);
        let mut st = p.start();
        // Trials are slow; spend them only once deduction leaves little open.
        let mut ok = p.propagate(&mut st, usize::MAX).is_ok();
        let unknown = st.iter().filter(|&&s| s == UNK).count();
        if ok && unknown > 0 && unknown * 100 <= n * PROBE_PERCENT {
            ok = p.solve(&mut st).is_ok();
        }
        if ok && !st.contains(&UNK) {
            return true;
        }
        let left = if ok { st.iter().filter(|&&s| s == UNK).count() } else { n };
        // Keep the board with the fewest undecided cells; go back to it
        // when a regrowth made things worse.
        match &best {
            Some((b, snap)) if left > *b => {
                g.restore(snap);
                let num = g.numbers();
                let p = Solver::new(w, h, &num);
                st = p.start();
                ok = p.propagate(&mut st, usize::MAX).is_ok();
            }
            _ => best = Some((left, g.snapshot())),
        }
        open.clear();
        open.extend((0..n as u32).filter(|&i| !ok || st[i as usize] == UNK));
        rng.shuffle(&mut open);
        let picks = (open.len() / PICK_SHARE).max(1);
        let mut region: Vec<u32> = Vec::new();
        for &c in &open[..picks] {
            let c = c as usize;
            let (x, y) = (c % w, c / w);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = yy * w + xx;
                    region.push(i as u32);
                    let id = g.isl[i];
                    if id != NONE {
                        g.clear(id, &mut region);
                    }
                }
            }
        }
        region.sort_unstable();
        region.dedup();
        let late = round * 2 >= rounds;
        let top = if late { (MAX_TARGET - (round * 2 - rounds) * MAX_TARGET / rounds).max(1) } else { MAX_TARGET };
        if !g.settle(region, (if late { 1 } else { 2 }, top), rng) {
            return false;
        }
        g.place_clues(rng);
    }
    false
}

// ---------------------------------------------------------------------------
// Solver

const UNK: u8 = 0;
const SEA: u8 = 1;
const LAND: u8 = 2;

/// Deductions a player makes, used to prove a board has one solution. Every
/// rule is sound, so a fully decided state is the only solution.
struct Solver<'a> {
    w: usize,
    h: usize,
    num: &'a [u32],
    land: usize,
}

struct Comp {
    start: usize,
    len: usize,
    num: u32,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, num: &'a [u32]) -> Self {
        let land = num.iter().map(|&v| v as usize).sum();
        Solver { w, h, num, land }
    }

    fn start(&self) -> Vec<u8> {
        self.num.iter().map(|&v| if v > 0 { LAND } else { UNK }).collect()
    }

    /// Deduce until nothing changes, decide by trial what the deductions
    /// cannot, and repeat. `Err` means the state has no solution.
    fn solve(&self, st: &mut [u8]) -> Result<(), ()> {
        loop {
            self.propagate(st, usize::MAX)?;
            let mut progress = false;
            for i in 0..st.len() {
                if st[i] != UNK {
                    continue;
                }
                for (guess, other) in [(SEA, LAND), (LAND, SEA)] {
                    let mut t = st.to_vec();
                    t[i] = guess;
                    if self.propagate(&mut t, PROBE_PASSES).is_err() {
                        st[i] = other;
                        self.propagate(st, usize::MAX)?;
                        progress = true;
                        break;
                    }
                }
            }
            if !progress {
                return Ok(());
            }
        }
    }

    fn propagate(&self, st: &mut [u8], passes: usize) -> Result<(), ()> {
        for _ in 0..passes {
            if !self.pass(st)? {
                break;
            }
        }
        Ok(())
    }

    /// One pass of every rule. Returns whether a cell was decided.
    #[allow(clippy::needless_range_loop)]
    fn pass(&self, st: &mut [u8]) -> Result<bool, ()> {
        let (w, h) = (self.w, self.h);
        let n = w * h;
        let sea_total = n - self.land;
        let sea_k = st.iter().filter(|&&s| s == SEA).count();
        let land_k = st.iter().filter(|&&s| s == LAND).count();
        if sea_k > sea_total || land_k > self.land {
            return Err(());
        }
        let mut set: Vec<(usize, u8)> = Vec::new();
        if sea_k + land_k < n && (land_k == self.land || sea_k == sea_total) {
            let v = if land_k == self.land { SEA } else { LAND };
            set.extend((0..n).filter(|&i| st[i] == UNK).map(|i| (i, v)));
            return Self::apply(st, &set);
        }

        // Land components.
        let mut comp = vec![NONE; n];
        let mut cells: Vec<usize> = Vec::with_capacity(land_k);
        let mut comps: Vec<Comp> = Vec::new();
        for s in 0..n {
            if st[s] != LAND || comp[s] != NONE {
                continue;
            }
            let id = comps.len() as u32;
            let start = cells.len();
            comp[s] = id;
            cells.push(s);
            let mut head = start;
            let mut number = 0;
            while head < cells.len() {
                let v = cells[head];
                head += 1;
                if self.num[v] > 0 {
                    if number != 0 {
                        return Err(());
                    }
                    number = self.num[v];
                }
                let (nb, m) = nbrs(w, h, v);
                for &u in &nb[..m] {
                    if st[u] == LAND && comp[u] == NONE {
                        comp[u] = id;
                        cells.push(u);
                    }
                }
            }
            comps.push(Comp { start, len: cells.len() - start, num: number });
        }

        // Each component's unknown neighbours.
        let mut mark = vec![NONE; n];
        let mut frontier: Vec<usize> = Vec::new();
        for (id, c) in comps.iter().enumerate() {
            frontier.clear();
            for &v in &cells[c.start..c.start + c.len] {
                let (nb, m) = nbrs(w, h, v);
                for &u in &nb[..m] {
                    if st[u] == UNK && mark[u] != id as u32 {
                        mark[u] = id as u32;
                        frontier.push(u);
                    }
                }
            }
            if c.num > 0 && c.len > c.num as usize {
                return Err(());
            }
            if c.num > 0 && c.len == c.num as usize {
                set.extend(frontier.iter().map(|&u| (u, SEA)));
            } else if frontier.is_empty() {
                return Err(());
            } else if frontier.len() == 1 {
                set.push((frontier[0], LAND));
            }
        }

        // A cell that would join two numbers, or overfill one, is sea.
        for i in 0..n {
            if st[i] != UNK {
                continue;
            }
            let (nb, m) = nbrs(w, h, i);
            let mut ids = [NONE; 4];
            let mut k = 0;
            for &u in &nb[..m] {
                if comp[u] != NONE && !ids[..k].contains(&comp[u]) {
                    ids[k] = comp[u];
                    k += 1;
                }
            }
            let numbered = ids[..k].iter().filter(|&&id| comps[id as usize].num > 0).count();
            let size: usize = ids[..k].iter().map(|&id| comps[id as usize].len).sum();
            let number = ids[..k].iter().map(|&id| comps[id as usize].num).max().unwrap_or(0);
            if numbered >= 2 || (numbered == 1 && size + 1 > number as usize) {
                set.push((i, SEA));
            }
        }

        // Cells no numbered island can reach are sea.
        let mut reach = vec![false; n];
        let mut seen = vec![NONE; n];
        let mut dist = vec![0u32; n];
        let mut queue: Vec<usize> = Vec::new();
        for (id, c) in comps.iter().enumerate() {
            let id = id as u32;
            if c.num == 0 || c.len >= c.num as usize {
                continue;
            }
            let rem = c.num - c.len as u32;
            queue.clear();
            for &v in &cells[c.start..c.start + c.len] {
                seen[v] = id;
                dist[v] = 0;
                queue.push(v);
            }
            let mut head = 0;
            while head < queue.len() {
                let v = queue[head];
                head += 1;
                if dist[v] == rem {
                    continue;
                }
                let (nb, m) = nbrs(w, h, v);
                for &u in &nb[..m] {
                    if seen[u] == id {
                        continue;
                    }
                    let open = match st[u] {
                        UNK => {
                            let (nb2, m2) = nbrs(w, h, u);
                            !nb2[..m2]
                                .iter()
                                .any(|&x| comp[x] != NONE && comp[x] != id && comps[comp[x] as usize].num > 0)
                        }
                        LAND => comps[comp[u] as usize].num == 0,
                        _ => false,
                    };
                    if open {
                        seen[u] = id;
                        dist[u] = dist[v] + 1;
                        reach[u] = true;
                        queue.push(u);
                    }
                }
            }
        }
        for i in 0..n {
            if st[i] == UNK && !reach[i] {
                set.push((i, SEA));
            }
        }
        for c in &comps {
            if c.num == 0 && !cells[c.start..c.start + c.len].iter().any(|&v| reach[v]) {
                return Err(());
            }
        }

        // The sea is connected.
        if let Some(root) = (0..n).find(|&i| st[i] == SEA) {
            let (size, sea_seen) = self.sea_cuts(st, root, sea_k, &mut set);
            if sea_seen < sea_k || size < sea_total {
                return Err(());
            }
            let part = self.sea_part(st, root);
            if size == sea_total {
                set.extend(part.into_iter().filter(|&i| st[i] == UNK).map(|i| (i, SEA)));
            } else {
                let mut inside = vec![false; n];
                for i in part {
                    inside[i] = true;
                }
                set.extend((0..n).filter(|&i| st[i] == UNK && !inside[i]).map(|i| (i, LAND)));
            }
        }

        // No 2×2 pool.
        for by in 0..h - 1 {
            for bx in 0..w - 1 {
                let b = by * w + bx;
                let block = [b, b + 1, b + w, b + w + 1];
                let seas = block.iter().filter(|&&c| st[c] == SEA).count();
                if seas == 4 {
                    return Err(());
                }
                if seas == 3
                    && let Some(&c) = block.iter().find(|&&c| st[c] == UNK)
                {
                    set.push((c, LAND));
                }
            }
        }

        Self::apply(st, &set)
    }

    fn apply(st: &mut [u8], set: &[(usize, u8)]) -> Result<bool, ()> {
        let mut changed = false;
        for &(i, v) in set {
            if st[i] == UNK {
                st[i] = v;
                changed = true;
            } else if st[i] != v {
                return Err(());
            }
        }
        Ok(changed)
    }

    /// The cells (sea or unknown) joined to `root` without crossing land.
    fn sea_part(&self, st: &[u8], root: usize) -> Vec<usize> {
        let mut seen = vec![false; st.len()];
        let mut out = vec![root];
        seen[root] = true;
        let mut head = 0;
        while head < out.len() {
            let v = out[head];
            head += 1;
            let (nb, m) = nbrs(self.w, self.h, v);
            for &u in &nb[..m] {
                if !seen[u] && st[u] != LAND {
                    seen[u] = true;
                    out.push(u);
                }
            }
        }
        out
    }

    /// Depth-first search over sea and unknown cells from the sea cell
    /// `root`, pushing every unknown articulation that separates known sea
    /// cells as sea. Returns the size of the part searched and the known
    /// sea cells in it.
    fn sea_cuts(&self, st: &[u8], root: usize, sea_k: usize, set: &mut Vec<(usize, u8)>) -> (usize, usize) {
        let n = st.len();
        let mut disc = vec![0u32; n];
        let mut low = vec![0u32; n];
        let mut sub = vec![0u32; n];
        let mut parent = vec![NONE; n];
        let mut stack: Vec<(usize, u8)> = vec![(root, 0)];
        let mut t = 1;
        disc[root] = t;
        low[root] = t;
        sub[root] = 1;
        let mut size = 1;
        while let Some(top) = stack.last_mut() {
            let (v, d) = *top;
            if d < 4 {
                top.1 += 1;
                let (x, y) = (v % self.w, v / self.w);
                let u = match d {
                    0 if y > 0 => v - self.w,
                    1 if x + 1 < self.w => v + 1,
                    2 if y + 1 < self.h => v + self.w,
                    3 if x > 0 => v - 1,
                    _ => continue,
                };
                if st[u] == LAND {
                    continue;
                }
                if disc[u] == 0 {
                    t += 1;
                    disc[u] = t;
                    low[u] = t;
                    sub[u] = (st[u] == SEA) as u32;
                    parent[u] = v as u32;
                    size += 1;
                    stack.push((u, 0));
                } else if u as u32 != parent[v] {
                    low[v] = low[v].min(disc[u]);
                }
            } else {
                stack.pop();
                if let Some(&(p, _)) = stack.last() {
                    low[p] = low[p].min(low[v]);
                    sub[p] += sub[v];
                    if low[v] >= disc[p] && st[p] == UNK && sub[v] > 0 && (sea_k as u32) > sub[v] {
                        set.push((p, SEA));
                    }
                }
            }
        }
        (size, sub[root] as usize)
    }
}

// ---------------------------------------------------------------------------
// Unique boards of any size

/// Sea groups larger than this are left to the whole-board connectivity pass.
const SEA_GROUP: usize = 64;

/// Rounds of mending before a board is given up.
const MEND_ROUNDS: usize = 2000;
/// Decisions this close to a changed cell are made again.
const RESET: usize = 8;
/// Spots mended in one round are this far apart.
const APART: usize = 3;
/// Island sizes grown for [`mend`]: at first, and at a place stuck before.
const MENDED: [(usize, usize); 2] = [(1, 2), (1, 1)];

/// A board with exactly one solution. Up to [`PROVE_LIMIT`] cells the board
/// of `make` is proved already and is taken where there is one; otherwise
/// small islands are grown, solved by [`Local`], and regrown where the
/// solver is stuck until it decides every cell.
fn make_unique(w: usize, h: usize, rng: &mut Rng) -> Result<Made, String> {
    let n = w * h;
    if n <= PROVE_LIMIT
        && let Ok(made) = make(w, h, rng)
    {
        return Ok(made);
    }
    for _attempt in 0..1000 {
        let mut g = Gen::new(w, h);
        if !g.settle((0..n as u32).collect(), MENDED[0], rng) || !mend(&mut g, rng) {
            continue;
        }
        let sea = g.isl.iter().map(|&k| k == NONE).collect();
        let num = g.numbers();
        let clues = (0..n).filter(|&i| num[i] > 0).map(|i| (i as u32, num[i])).collect();
        return Ok((sea, clues));
    }
    Err("could not generate a board of this size".into())
}

/// Solve the whole board; while cells stay undecided, clear the islands
/// around them and grow others, single cells where a place is stuck again.
/// The last solve starts from the numbers alone and decides every cell,
/// which is the proof.
fn mend(g: &mut Gen, rng: &mut Rng) -> bool {
    let (w, h, n) = (g.w, g.h, g.w * g.h);
    let mut stuck = vec![false; n];
    let mut taken = vec![0u32; n];
    g.place_clues(rng);
    let mut was_sea: Vec<bool> = (0..n).map(|i| g.is_sea(i)).collect();
    let mut s = Local::new(w, h, g.numbers());
    s.solve();
    let mut proof = true;
    for round in 1..=MEND_ROUNDS as u32 {
        let mut open: Vec<u32> = (0..n as u32).filter(|&i| s.st[i as usize] == UNK).collect();
        if open.is_empty() {
            if proof && !s.bad {
                return true;
            }
            // Nothing left open: solve afresh, which is the proof.
            s = Local::new(w, h, g.numbers());
            s.solve();
            proof = true;
            continue;
        }
        rng.shuffle(&mut open);
        // Spots apart from each other, grouped by how often they were stuck.
        let mut regions: [Vec<u32>; 2] = Default::default();
        for &c in &open {
            let c = c as usize;
            if taken[c] == round {
                continue;
            }
            let level = stuck[c] as usize;
            stuck[c] = true;
            let (x, y) = (c % w, c / w);
            for yy in y.saturating_sub(APART)..(y + APART + 1).min(h) {
                for xx in x.saturating_sub(APART)..(x + APART + 1).min(w) {
                    taken[yy * w + xx] = round;
                }
            }
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = yy * w + xx;
                    regions[level].push(i as u32);
                    let id = g.isl[i];
                    if id != NONE {
                        g.clear(id, &mut regions[level]);
                    }
                }
            }
        }
        for (level, mut region) in regions.into_iter().enumerate() {
            if region.is_empty() {
                continue;
            }
            region.sort_unstable();
            region.dedup();
            if !g.settle(region, MENDED[level], rng) {
                return false;
            }
        }
        g.place_clues(rng);
        let num = g.numbers();
        let changed: Vec<usize> = (0..n).filter(|&i| num[i] != s.num[i] || g.is_sea(i) != was_sea[i]).collect();
        for &c in &changed {
            was_sea[c] = g.is_sea(c);
        }
        s.update(&num, &changed);
        proof = false;
    }
    false
}

/// The deductions of [`Solver`] made cell by cell: only what lies beside a
/// decided cell is looked at again, so a solve is linear in the board. Each
/// rule is sound, so a fully decided state is the only solution.
struct Local {
    w: usize,
    h: usize,
    num: Vec<u32>,
    st: Vec<u8>,
    /// Cells to look at.
    todo: Vec<u32>,
    queued: Vec<bool>,
    /// Groups of decided cells of one kind joined by sides: a forest with the
    /// size and the number at each root, and a ring through each group.
    parent: Vec<u32>,
    size: Vec<u32>,
    value: Vec<u32>,
    ring: Vec<u32>,
    /// The sum of the numbers.
    land: usize,
    /// For each number's cell, the cells its island could still grow to, and
    /// for each cell the numbers' cells that could reach it.
    reaches: Vec<Vec<u32>>,
    who: Vec<Vec<u32>>,
    /// Numbers whose reach must be looked at again.
    stale: Vec<u32>,
    is_stale: Vec<bool>,
    mark: Vec<u32>,
    epoch: u32,
    bad: bool,
    /// Room for the searches of `grow_of`.
    cells: Vec<usize>,
    dist: Vec<u32>,
}

impl Local {
    fn new(w: usize, h: usize, num: Vec<u32>) -> Self {
        let n = w * h;
        let land = num.iter().map(|&v| v as usize).sum();
        Local {
            w,
            h,
            st: vec![UNK; n],
            todo: Vec::new(),
            queued: vec![false; n],
            parent: (0..n as u32).collect(),
            size: vec![1; n],
            value: num.clone(),
            num,
            ring: (0..n as u32).collect(),
            land,
            reaches: vec![Vec::new(); n],
            who: vec![Vec::new(); n],
            stale: Vec::new(),
            is_stale: vec![false; n],
            mark: vec![0; n],
            epoch: 0,
            bad: false,
            cells: Vec::new(),
            dist: Vec::new(),
        }
    }

    fn root(&mut self, mut i: usize) -> usize {
        while self.parent[i] as usize != i {
            self.parent[i] = self.parent[self.parent[i] as usize];
            i = self.parent[i] as usize;
        }
        i
    }

    fn push(&mut self, c: usize) {
        if !self.queued[c] {
            self.queued[c] = true;
            self.todo.push(c as u32);
        }
    }

    fn touch(&mut self, c: usize) {
        for k in 0..self.who[c].len() {
            let a = self.who[c][k] as usize;
            if !self.is_stale[a] {
                self.is_stale[a] = true;
                self.stale.push(a as u32);
            }
        }
    }

    fn set(&mut self, c: usize, v: u8) {
        if self.st[c] != UNK {
            self.bad |= self.st[c] != v;
            return;
        }
        self.st[c] = v;
        self.push(c);
        self.touch(c);
        let (nb, m) = nbrs(self.w, self.h, c);
        for &u in &nb[..m] {
            self.push(u);
            self.touch(u);
            if self.st[u] != v {
                continue;
            }
            self.join(c, u);
        }
    }

    /// Make the groups of two neighbouring cells of one kind one group.
    fn join(&mut self, c: usize, u: usize) {
        let (a, b) = (self.root(c), self.root(u));
        if a == b {
            return;
        }
        let (a, b) = if self.size[a] < self.size[b] { (b, a) } else { (a, b) };
        self.parent[b] = a as u32;
        self.size[a] += self.size[b];
        self.bad |= self.value[a] > 0 && self.value[b] > 0;
        self.value[a] = self.value[a].max(self.value[b]);
        self.ring.swap(a, b);
    }

    /// The unknown cells beside the group of `c`, at most `out.len()` of
    /// them.
    fn beside(&mut self, c: usize, out: &mut Vec<usize>) {
        self.epoch += 1;
        out.clear();
        let mut v = c;
        loop {
            crate::work::tick(1);
            let (nb, m) = nbrs(self.w, self.h, v);
            for &u in &nb[..m] {
                if self.st[u] == UNK && self.mark[u] != self.epoch {
                    self.mark[u] = self.epoch;
                    out.push(u);
                }
            }
            v = self.ring[v] as usize;
            if v == c {
                break;
            }
        }
    }

    /// Unknown cell `c` is sea when as land it would join two numbers or
    /// overfill one.
    fn joins(&mut self, c: usize) {
        let (nb, m) = nbrs(self.w, self.h, c);
        let mut roots = [usize::MAX; 4];
        let (mut k, mut numbers, mut size, mut number) = (0, 0, 1, self.num[c]);
        numbers += (number > 0) as u32;
        for &u in &nb[..m] {
            if self.st[u] != LAND {
                continue;
            }
            let r = self.root(u);
            if roots[..k].contains(&r) {
                continue;
            }
            roots[k] = r;
            k += 1;
            size += self.size[r];
            if self.value[r] > 0 {
                numbers += 1;
                number = self.value[r];
            }
        }
        if numbers >= 2 || (numbers == 1 && size > number) {
            self.set(c, SEA);
        }
    }

    fn group(&mut self, c: usize, around: &mut Vec<usize>) {
        let r = self.root(c);
        let (size, value) = (self.size[r] as usize, self.value[r] as usize);
        if self.st[c] == SEA {
            let total = self.st.len() - self.land;
            if size > SEA_GROUP || size >= total {
                return;
            }
            self.beside(c, around);
            match around.len() {
                0 => self.bad = true,
                1 => self.set(around[0], SEA),
                _ => {}
            }
            return;
        }
        if value > 0 && size > value {
            self.bad = true;
            return;
        }
        self.beside(c, around);
        if value > 0 && size == value {
            for &u in around.iter() {
                self.set(u, SEA);
            }
        } else if around.is_empty() {
            self.bad = true;
        } else if around.len() == 1 {
            self.set(around[0], LAND);
        } else {
            for &u in around.iter() {
                self.joins(u);
            }
        }
    }

    fn examine(&mut self, c: usize, around: &mut Vec<usize>) {
        let (w, h) = (self.w, self.h);
        let (x, y) = (c % w, c / w);
        if self.st[c] != LAND {
            for by in y.saturating_sub(1)..=y.min(h - 2) {
                for bx in x.saturating_sub(1)..=x.min(w - 2) {
                    let b = by * w + bx;
                    let block = [b, b + 1, b + w, b + w + 1];
                    let seas = block.iter().filter(|&&c| self.st[c] == SEA).count();
                    if seas == 4 {
                        self.bad = true;
                    } else if seas == 3
                        && let Some(&u) = block.iter().find(|&&c| self.st[c] == UNK)
                    {
                        self.set(u, LAND);
                    }
                }
            }
        }
        if self.st[c] == UNK {
            self.joins(c);
        } else {
            self.group(c, around);
        }
        let (nb, m) = nbrs(w, h, c);
        for &u in &nb[..m] {
            if self.st[u] != UNK {
                self.group(u, around);
            }
        }
    }

    /// Look again at how far the island of the number at `a` can grow: it
    /// must be able to reach its size, and takes every cell it can reach when
    /// that is just enough. Unknown cells that no number reaches are sea.
    fn grow_of(&mut self, a: usize, cells: &mut Vec<usize>, dist: &mut Vec<u32>) {
        self.is_stale[a] = false;
        let r = self.root(a);
        let rem = self.num[a].saturating_sub(self.size[r]);
        self.epoch += 1;
        let e = self.epoch;
        cells.clear();
        dist.clear();
        if rem > 0 {
            let mut v = a;
            loop {
                self.mark[v] = e;
                cells.push(v);
                dist.push(0);
                v = self.ring[v] as usize;
                if v == a {
                    break;
                }
            }
        }
        let own = cells.len();
        let mut head = 0;
        while head < cells.len() {
            let (v, d) = (cells[head], dist[head]);
            head += 1;
            crate::work::tick(1);
            if d == rem {
                continue;
            }
            let (nb, m) = nbrs(self.w, self.h, v);
            for &u in &nb[..m] {
                if self.mark[u] == e {
                    continue;
                }
                let open = match self.st[u] {
                    UNK => {
                        let (nb2, m2) = nbrs(self.w, self.h, u);
                        nb2[..m2].iter().all(|&x| {
                            self.st[x] != LAND || {
                                let q = self.root(x);
                                q == r || self.value[q] == 0
                            }
                        })
                    }
                    LAND => {
                        let q = self.root(u);
                        self.value[q] == 0
                    }
                    _ => false,
                };
                if open {
                    self.mark[u] = e;
                    cells.push(u);
                    dist.push(d + 1);
                }
            }
        }
        let reached = cells.len() - own;
        let old = std::mem::take(&mut self.reaches[a]);
        for &u in &old {
            let u = u as usize;
            if self.mark[u] != e || self.st[u] == SEA {
                self.who[u].retain(|&b| b as usize != a);
                if self.who[u].is_empty() && self.st[u] == UNK {
                    self.set(u, SEA);
                }
            }
        }
        for &u in &cells[own..] {
            if !self.who[u].contains(&(a as u32)) {
                self.who[u].push(a as u32);
            }
        }
        self.reaches[a] = cells[own..].iter().map(|&u| u as u32).collect();
        if reached < rem as usize {
            self.bad = true;
        } else if rem > 0 && reached == rem as usize {
            for &u in &cells[own..] {
                self.set(u, LAND);
            }
        }
    }

    /// Deduce everything from the numbers alone.
    fn solve(&mut self) {
        let n = self.st.len();
        let all: Vec<usize> = (0..n).filter(|&c| self.num[c] > 0).collect();
        for &c in &all {
            self.set(c, LAND);
        }
        self.reach(&all);
        for c in 0..n {
            if self.st[c] == UNK && self.who[c].is_empty() {
                self.set(c, SEA);
            }
        }
        self.run();
    }

    fn reach(&mut self, numbers: &[usize]) {
        let (mut cells, mut dist) = (std::mem::take(&mut self.cells), std::mem::take(&mut self.dist));
        for &a in numbers {
            self.grow_of(a, &mut cells, &mut dist);
        }
        (self.cells, self.dist) = (cells, dist);
    }

    /// Follow up every decided cell until nothing more follows.
    fn run(&mut self) {
        let mut around = Vec::new();
        loop {
            if let Some(c) = self.todo.pop() {
                let c = c as usize;
                self.queued[c] = false;
                crate::work::tick(1);
                self.examine(c, &mut around);
            } else if let Some(a) = self.stale.pop() {
                self.reach(&[a as usize]);
            } else {
                break;
            }
        }
    }

    /// Take over a mended board, keeping what was decided far from the
    /// cells that changed. The result is a guide to where to mend next and
    /// no proof: a kept decision may have followed from a changed cell.
    fn update(&mut self, num: &[u32], changed: &[usize]) {
        let (w, h, n) = (self.w, self.h, self.st.len());
        self.epoch += 1;
        let e = self.epoch;
        let mut reset = Vec::new();
        for &c in changed {
            let (x, y) = (c % w, c / w);
            for yy in y.saturating_sub(RESET)..(y + RESET + 1).min(h) {
                for xx in x.saturating_sub(RESET)..(x + RESET + 1).min(w) {
                    let i = yy * w + xx;
                    if self.mark[i] != e {
                        self.mark[i] = e;
                        reset.push(i);
                    }
                }
            }
        }
        // The numbers whose reach met the reset cells, or lies in them.
        let mut stale = Vec::new();
        for &c in &reset {
            let (nb, m) = nbrs(w, h, c);
            for &u in [c].iter().chain(&nb[..m]) {
                stale.extend(self.who[u].iter().map(|&a| a as usize));
            }
            if self.num[c] > 0 || num[c] > 0 {
                stale.push(c);
            }
        }
        stale.sort_unstable();
        stale.dedup();
        for &a in &stale {
            for u in std::mem::take(&mut self.reaches[a]) {
                self.who[u as usize].retain(|&b| b as usize != a);
            }
        }
        for &c in changed {
            self.land = self.land + num[c] as usize - self.num[c] as usize;
            self.num[c] = num[c];
        }
        for &c in &reset {
            self.st[c] = UNK;
        }
        for i in 0..n {
            (self.parent[i], self.size[i], self.value[i], self.ring[i]) = (i as u32, 1, self.num[i], i as u32);
        }
        for c in 0..n {
            if self.st[c] == UNK {
                continue;
            }
            for u in [c + 1, c + w] {
                if u < n && (u != c + 1 || u % w != 0) && self.st[u] == self.st[c] {
                    self.join(c, u);
                }
            }
        }
        for &c in &reset {
            if self.num[c] > 0 {
                self.set(c, LAND);
            }
            self.push(c);
            let (nb, m) = nbrs(w, h, c);
            for &u in &nb[..m] {
                self.push(u);
            }
        }
        stale.retain(|&a| self.num[a] > 0);
        self.reach(&stale);
        for &c in &reset {
            if self.st[c] == UNK && self.who[c].is_empty() {
                self.set(c, SEA);
            }
        }
        self.run();
    }
}

// ---------------------------------------------------------------------------
// Play

const EMPTY: u8 = 0;
const SHADED: u8 = 1;
const DOT: u8 = 2;

fn parse(desc: &[u8]) -> Result<NuriGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let n = w * h;
    let bits = r.take(n.div_ceil(8))?;
    let sol: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 == 1).collect();
    let k = r.range(1, n)?;
    let mut num = vec![0u32; n];
    let mut pos = 0;
    for j in 0..k {
        pos += r.range(if j == 0 { 0 } else { 1 }, n - 1)?;
        if pos >= n {
            return Err(corrupt());
        }
        num[pos] = r.range(1, n)? as u32;
    }
    if !valid(w, h, &|i| sol[i], &num) {
        return Err(corrupt());
    }
    let expected = sol.iter().filter(|&&s| s).count();
    Ok(NuriGame {
        w,
        h,
        num,
        sol,
        st: vec![EMPTY; n],
        expected,
        shaded: 0,
        pools: 0,
        solved: false,
        stroke: None,
        cursor: Cursor::new(w, h),
    })
}

struct NuriGame {
    w: usize,
    h: usize,
    /// The number in each cell, 0 for none.
    num: Vec<u32>,
    sol: Vec<bool>,
    st: Vec<u8>,
    /// Sea cells in any solution: cells minus the sum of the numbers.
    expected: usize,
    shaded: usize,
    /// 2×2 blocks entirely shaded.
    pools: usize,
    solved: bool,
    /// What the current press sets cells to.
    stroke: Option<u8>,
    cursor: Cursor,
}

enum NuriMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl NuriGame {
    fn pool_at(&self, b: usize) -> bool {
        let w = self.w;
        [b, b + 1, b + w, b + w + 1].iter().all(|&c| self.st[c] == SHADED)
    }

    /// Top-left cells of the 2×2 blocks containing cell `i`.
    fn blocks(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = (i % self.w, i / self.w);
        let (w, h) = (self.w, self.h);
        (y.saturating_sub(1)..=y.min(h - 2))
            .flat_map(move |by| (x.saturating_sub(1)..=x.min(w - 2)).map(move |bx| by * w + bx))
    }

    fn in_pool(&self, i: usize) -> bool {
        self.st[i] == SHADED && self.blocks(i).any(|b| self.pool_at(b))
    }

    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        self.shaded = self.st.iter().filter(|&&s| s == SHADED).count();
        self.pools = (0..h - 1).flat_map(|y| (0..w - 1).map(move |x| y * w + x)).filter(|&b| self.pool_at(b)).count();
    }

    fn refresh(&mut self) {
        self.solved = self.shaded == self.expected
            && self.pools == 0
            && valid(self.w, self.h, &|i| self.st[i] == SHADED, &self.num);
    }

    fn click(&self, i: usize, button: Button) -> Act<NuriMove> {
        if self.num[i] > 0 {
            return Act::None;
        }
        let mark = match button {
            Button::Left => SHADED,
            Button::Right => DOT,
            Button::Middle => return Act::None,
        };
        Act::Move(NuriMove::Set(i as u32, if self.st[i] == mark { EMPTY } else { mark }))
    }

    fn paint(&self, x: f32, y: f32) -> Act<NuriMove> {
        let (Some(i), Some(v)) = (cell_at(x, y, self.w, self.h), self.stroke) else { return Act::None };
        if self.num[i] > 0 || self.st[i] == v {
            return Act::None;
        }
        Act::Move(NuriMove::Set(i as u32, v))
    }

    fn fill(&self, i: usize, t: &Theme) -> u32 {
        if self.st[i] != SHADED {
            t.cell
        } else if self.pools > 0 && self.in_pool(i) {
            t.err
        } else {
            t.ink
        }
    }
}

impl Rules for NuriGame {
    type Move = NuriMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<NuriMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag repeats what the press did.
                self.stroke = match act {
                    Act::Move(NuriMove::Set(_, v)) => Some(v),
                    _ => None,
                };
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, button } if button != Button::Middle => self.paint(x, y),
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &NuriMove) -> Option<String> {
        let NuriMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            SHADED => "shaded",
            DOT => "dot",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: NuriMove) -> NuriMove {
        match mv {
            NuriMove::Set(i, v) => {
                let i = i as usize;
                let old = self.st[i];
                let before = self.blocks(i).filter(|&b| self.pool_at(b)).count();
                self.st[i] = v;
                let after = self.blocks(i).filter(|&b| self.pool_at(b)).count();
                self.pools = self.pools + after - before;
                self.shaded = self.shaded + (v == SHADED) as usize - (old == SHADED) as usize;
                self.refresh();
                NuriMove::Set(i as u32, old)
            }
            NuriMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                self.refresh();
                NuriMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.solved
    }

    fn solve_move(&self) -> NuriMove {
        NuriMove::All(self.sol.iter().map(|&s| if s { SHADED } else { EMPTY }).collect())
    }

    fn solve_steps(&self) -> Option<Vec<NuriMove>> {
        crate::game::cell_steps(
            &self.st,
            |i, s| crate::game::mark(self.sol[i], s, SHADED, EMPTY),
            |i, v| NuriMove::Set(i as u32, v),
        )
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} sea cells", self.shaded, self.expected);
        if self.pools > 0 {
            s.push_str(&format!(", {} pool{}", self.pools, if self.pools == 1 { "" } else { "s" }));
        }
        if self.solved {
            s.push_str(", solved");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        let flat = s > 1 || v.scale < DETAIL_SCALE;
        // Shaded runs; pools tinted only when drawn in detail. Without detail
        // there are no numbers or dots, so their cells are toned instead.
        let colour = |i: usize| match () {
            () if !flat => self.fill(i, t),
            () if self.st[i] == SHADED => t.ink,
            () if self.num[i] > 0 => t.ink_soft,
            () if self.st[i] == DOT => t.accent,
            () => t.cell,
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let col = colour(y * w + x);
                let start = x;
                x += s;
                while x < x1 && colour(y * w + x) == col {
                    x += s;
                }
                if col != t.cell {
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, col);
                }
            }
        }
        c.grid(v, t, w, h, 0, 0);
        if flat {
            self.cursor.draw(v, t, c);
            return;
        }
        let text = v.scale >= TEXT_SCALE;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if self.num[i] > 0 && text {
                    let d = self.num[i];
                    let size = if d >= 100 {
                        0.4
                    } else if d >= 10 {
                        0.5
                    } else {
                        0.6
                    };
                    c.num(cx, cy, size, t.ink, d as u64);
                } else if self.st[i] == DOT {
                    c.disc(cx, cy, 0.09, t.accent);
                }
            }
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    fn game(w: usize, h: usize, seed: &str) -> NuriGame {
        parse(&generate("nurikabe", &format!("w={w},h={h}"), seed).unwrap()).unwrap()
    }

    /// An independent check of the four rules.
    fn obeys_rules(g: &NuriGame) -> bool {
        let (w, h) = (g.w, g.h);
        let n = w * h;
        let mut parent: Vec<usize> = (0..n).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for i in 0..n {
            for j in [i + 1, i + w] {
                let same_row = j != i + 1 || j % w != 0;
                if j < n && same_row && g.sol[i] == g.sol[j] {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a] = b;
                }
            }
        }
        let mut size = vec![0; n];
        let mut nums = vec![0; n];
        let mut value = vec![0; n];
        for i in 0..n {
            let r = root(&mut parent, i);
            size[r] += 1;
            if g.num[i] > 0 {
                if g.sol[i] {
                    return false;
                }
                nums[r] += 1;
                value[r] = g.num[i] as usize;
            }
        }
        let seas = (0..n).filter(|&i| g.sol[i] && root(&mut parent, i) == i).count();
        let islands_ok = (0..n).all(|i| g.sol[i] || root(&mut parent, i) != i || (nums[i] == 1 && value[i] == size[i]));
        let no_pool = (0..h - 1).all(|y| {
            (0..w - 1).all(|x| {
                let b = y * w + x;
                !(g.sol[b] && g.sol[b + 1] && g.sol[b + w] && g.sol[b + w + 1])
            })
        });
        seas == 1 && islands_ok && no_pool
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (w, h) in [(3, 3), (4, 3), (5, 5), (7, 7), (10, 10), (15, 12), (3, 20), (60, 40)] {
            for seed in 0..6 {
                let g = game(w, h, &format!("r{seed}"));
                assert!(obeys_rules(&g), "{w}x{h} seed {seed}");
            }
        }
    }

    /// Count the shadings that keep the rules, by trying every subset of
    /// unnumbered cells of the right size.
    fn brute_force(g: &NuriGame) -> usize {
        let n = g.w * g.h;
        let free: Vec<usize> = (0..n).filter(|&i| g.num[i] == 0).collect();
        assert!(free.len() <= 22);
        let mut count = 0;
        for mask in 0u32..1 << free.len() {
            if mask.count_ones() as usize != g.expected {
                continue;
            }
            let mut sea = vec![false; n];
            for (k, &i) in free.iter().enumerate() {
                sea[i] = mask >> k & 1 == 1;
            }
            if valid(g.w, g.h, &|i| sea[i], &g.num) {
                count += 1;
                assert_eq!(sea, g.sol);
            }
        }
        count
    }

    #[test]
    fn small_boards_have_exactly_one_solution() {
        for (w, h) in [(3, 3), (4, 4), (5, 4), (5, 5)] {
            for seed in 0..5 {
                let g = game(w, h, &format!("u{seed}"));
                if (0..w * h).filter(|&i| g.num[i] == 0).count() <= 22 {
                    assert_eq!(brute_force(&g), 1, "{w}x{h} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn proven_boards_are_decided_by_the_solver() {
        for (w, h) in [(10, 10), (25, 20)] {
            let g = game(w, h, "p");
            let p = Solver::new(w, h, &g.num);
            let mut st = p.start();
            p.solve(&mut st).unwrap();
            assert!(st.iter().zip(&g.sol).all(|(&s, &sea)| s == if sea { SEA } else { LAND }));
        }
    }

    fn click(game: &mut dyn Game, i: usize, w: usize, button: Button) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn clicking_the_solution_wins() {
        for (w, h) in [(5, 5), (10, 10), (40, 30)] {
            let desc = generate("nurikabe", &format!("w={w},h={h}"), "click").unwrap();
            let g = parse(&desc).unwrap();
            let mut game = load("nurikabe", &desc).unwrap();
            let sea: Vec<usize> = (0..w * h).filter(|&i| g.sol[i]).collect();
            // A dot first, then shading over it.
            click(&mut *game, sea[0], w, Button::Right);
            for &i in &sea {
                assert!(!game.solved());
                click(&mut *game, i, w, Button::Left);
            }
            assert!(game.solved(), "{w}x{h}: {}", game.status());
            // A numbered cell does not take shading.
            let numbered = (0..w * h).find(|&i| g.num[i] > 0).unwrap();
            click(&mut *game, numbered, w, Button::Left);
            assert!(game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("nurikabe", "", "keys").unwrap();
        let g = parse(&desc).unwrap();
        let mut game = load("nurikabe", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for i in (0..g.sol.len()).filter(|&i| g.sol[i]) {
            assert!(!game.solved());
            press_at(&mut *game, g.w, &mut at, i, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn dragging_repeats_the_first_change() {
        let desc = generate("nurikabe", "w=10,h=10", "drag").unwrap();
        let g = parse(&desc).unwrap();
        let mut game = load("nurikabe", &desc).unwrap();
        let row: Vec<usize> = (0..10).filter(|&x| g.num[x] == 0).collect();
        let at = |x: usize| (x as f32 + 0.5, 0.5);
        let (x, y) = at(row[0]);
        game.input(&Input::Down { x, y, button: Button::Left });
        for &c in &row[1..] {
            let (x, y) = at(c);
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        game.input(&Input::Up { x, y, button: Button::Left });
        assert!(game.status().starts_with(&format!("{} of", row.len())), "{}", game.status());
        game.undo();
        assert!(game.status().starts_with("0 of"));
    }

    /// A 3×3 board with a 3 on top: the column under it is a valid island
    /// but splits the sea; the L-shape is the solution.
    #[test]
    fn a_sea_in_two_parts_does_not_win() {
        let mut out = Writer::new();
        out.var(3);
        out.var(3);
        // Island (0,0), (1,0), (1,1); the rest is sea.
        let sea = [2usize, 3, 5, 6, 7, 8];
        let bits: u16 = sea.iter().map(|&i| 1u16 << i).sum();
        out.bytes(&bits.to_le_bytes());
        out.var(1);
        out.var(1);
        out.var(3);
        let mut game = load("nurikabe", &out.0).unwrap();
        for i in [0, 2, 3, 5, 6, 8] {
            click(&mut *game, i, 3, Button::Left);
        }
        assert!(game.status().starts_with("6 of 6"));
        assert!(!game.solved(), "split sea accepted");
        click(&mut *game, 0, 3, Button::Left);
        click(&mut *game, 7, 3, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn pools_are_counted() {
        let desc = generate("nurikabe", "w=10,h=10", "pool").unwrap();
        let g = parse(&desc).unwrap();
        let mut game = load("nurikabe", &desc).unwrap();
        let b =
            (0..81).map(|k| k / 9 * 10 + k % 9).find(|&b| [b, b + 1, b + 10, b + 11].iter().all(|&c| g.num[c] == 0));
        let b = b.unwrap();
        for c in [b, b + 1, b + 10, b + 11] {
            click(&mut *game, c, 10, Button::Left);
        }
        assert!(game.status().contains("1 pool"), "{}", game.status());
    }

    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        // Hashes of descriptions taken before there was the choice.
        for (params, seed, before) in [
            ("", "s1", 0x78192832u32),
            ("w=3,h=3", "s2", 0x15E8282B),
            ("w=5,h=5", "s1", 0xC49B9E23),
            ("w=15,h=12", "s2", 0x46C65137),
            ("w=25,h=20", "s1", 0xF21E0CFF),
            ("w=50,h=40", "s2", 0xAEDA4409),
            ("w=41,h=49", "s1", 0x1DFAC966),
            ("w=100,h=70", "s2", 0x770CF20A),
            ("w=3,h=700", "s1", 0x0F9957AB),
            ("w=600,h=400", "s2", 0x8989B9A5),
        ] {
            let hash = |params: &str| {
                let d = generate("nurikabe", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    /// Count the solutions of a board by placing each number's island in
    /// every possible way, apart from the others, and checking the sea.
    fn count(w: usize, h: usize, num: &[u32]) -> usize {
        fn islands(w: usize, h: usize, num: &[u32], at: usize) -> Vec<u64> {
            let mut level = vec![1u64 << at];
            for _ in 1..num[at] {
                let mut next = Vec::new();
                for &m in &level {
                    for c in (0..w * h).filter(|&c| m >> c & 1 == 0 && num[c] == 0) {
                        let (nb, k) = nbrs(w, h, c);
                        if nb[..k].iter().any(|&u| m >> u & 1 == 1) {
                            next.push(m | 1 << c);
                        }
                    }
                }
                next.sort_unstable();
                next.dedup();
                level = next;
            }
            level
        }
        let around = |m: u64| {
            (0..w * h).filter(|&c| m >> c & 1 == 1).fold(m, |all, c| {
                let (nb, k) = nbrs(w, h, c);
                nb[..k].iter().fold(all, |all, &u| all | 1 << u)
            })
        };
        fn place(lists: &[Vec<(u64, u64)>], land: u64, done: &dyn Fn(u64) -> bool) -> usize {
            match lists.split_first() {
                None => done(land) as usize,
                Some((first, rest)) => {
                    first.iter().filter(|&&(_, near)| near & land == 0).map(|&(m, _)| place(rest, land | m, done)).sum()
                }
            }
        }
        let lists: Vec<Vec<(u64, u64)>> = (0..w * h)
            .filter(|&c| num[c] > 0)
            .map(|c| islands(w, h, num, c).into_iter().map(|m| (m, around(m))).collect())
            .collect();
        place(&lists, 0, &|land| valid(w, h, &|i| land >> i & 1 == 0, num))
    }

    /// The board `mend` makes, at sizes too small to need it otherwise.
    fn mended(w: usize, h: usize, seed: u64) -> (Vec<bool>, Vec<u32>) {
        let mut rng = Rng::new(seed);
        loop {
            let mut g = Gen::new(w, h);
            if g.settle((0..(w * h) as u32).collect(), MENDED[0], &mut rng) && mend(&mut g, &mut rng) {
                return ((0..w * h).map(|i| g.is_sea(i)).collect(), g.numbers());
            }
        }
    }

    #[test]
    fn mended_boards_and_boards_with_the_choice_have_one_solution() {
        for (w, h) in [(3, 3), (4, 4), (5, 4), (5, 5), (6, 5), (3, 10)] {
            for seed in 0..40 {
                let (sea, num) = mended(w, h, seed);
                assert!(valid(w, h, &|i| sea[i], &num));
                assert_eq!(count(w, h, &num), 1, "mended {w}x{h} seed {seed}");
                let desc = generate("nurikabe", &format!("w={w},h={h},unique=on"), &format!("b{seed}")).unwrap();
                assert_eq!(count(w, h, &parse(&desc).unwrap().num), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn large_boards_with_the_choice_are_proved() {
        for (w, h) in [(60, 40), (100, 70), (3, 900), (900, 3), (600, 400)] {
            let (g, done) = crate::work::counted(|| {
                parse(&generate("nurikabe", &format!("w={w},h={h},unique=on"), "big").unwrap())
            });
            let g = g.unwrap();
            assert!(obeys_rules(&g), "{w}x{h}");
            let mut s = Local::new(w, h, g.num.clone());
            s.solve();
            assert!(!s.bad && s.st.iter().zip(&g.sol).all(|(&c, &sea)| c == if sea { SEA } else { LAND }), "{w}x{h}");
            crate::work::within(done, 3000, w * h);
        }
    }

    #[test]
    fn a_large_board_generates_quickly() {
        let (g, done) = crate::work::counted(|| game(600, 400, "big"));
        assert!(obeys_rules(&g));
        crate::work::within(done, 120, 600 * 400);
    }

    /// Draws the whole board far out and returns the rectangles' colours; all
    /// of them and every line must lie on the board, and there must be no more
    /// than one command per sample and a few.
    fn far(g: &dyn Fn(&View, &mut Canvas), (w, h): (f32, f32)) -> Vec<u32> {
        let view = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 0.7 };
        let mut c = Canvas::default();
        g(&view, &mut c);
        let samples = (w / view.stride() as f32 + 1.0) * (h / view.stride() as f32 + 1.0);
        let (mut at, mut n, mut colours) = (0, 0, Vec::new());
        while at < c.cmds.len() {
            let a = &c.cmds[at..];
            match a[0] as u32 {
                1 => {
                    assert!(a[1] >= 0.0 && a[2] >= 0.0 && a[1] + a[3] <= w && a[2] + a[4] <= h, "{:?}", &a[1..5]);
                    colours.push(a[5] as u32);
                    at += 6;
                }
                2 => {
                    assert!(a[1].min(a[2]) >= -0.1 && a[3] <= w + 0.1 && a[4] <= h + 0.1, "{:?}", &a[1..5]);
                    at += 7;
                }
                op => panic!("op {op} far out"),
            }
            n += 1;
        }
        assert!((n as f32) <= samples + 16.0, "{n} commands for {samples} samples");
        colours
    }

    #[test]
    fn a_far_view_shows_clues_sea_and_dots() {
        let mut g = game(600, 400, "far");
        let t = Theme::LIGHT;
        let seen = far(&|v, c| g.draw(v, &t, c), g.size());
        assert!(seen.contains(&t.ink_soft) && !seen.contains(&t.ink));
        g.st.iter_mut().zip(&g.num).enumerate().for_each(|(i, (st, &n))| {
            if n == 0 {
                *st = if i / 600 < 200 { SHADED } else { DOT };
            }
        });
        g.recount();
        let seen = far(&|v, c| g.draw(v, &t, c), g.size());
        assert!([t.ink, t.ink_soft, t.accent].iter().all(|col| seen.contains(col)));
    }
}
