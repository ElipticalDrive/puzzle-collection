//! Thermometers: fill thermometers with mercury, from the bulb and without
//! gaps, so that every row and column holds the number of filled cells given
//! beside it.
//!
//! The player's state is one fill level per thermometer, so the no-gap rule
//! holds by construction and winning is just every line count matching.
//!
//! Generation:
//! 1. Cover the grid with random paths of a few cells; cells left alone join
//!    the end of a neighbouring path where they can.
//! 2. Pick a random bulb end and a random level for each thermometer.
//! 3. Up to [`PROOF_LIMIT`] cells, make the solution unique: deduce line by
//!    line, and re-roll the levels of thermometers that stay open (keeping a
//!    change when it leaves fewer cells open) until deduction, helped by a
//!    small search at the end, finds exactly one answer. Without `unique`,
//!    larger boards accept any answer that matches the counts.
//! 4. With `unique`, a larger board (or a smaller one on which step 3 fails)
//!    gets its levels from [`Solver::pin`]: the lines are taken in a random
//!    order, and each is given as its count the fewest or the most cells it
//!    can still hold, which decides all of it. Deduction can follow the same
//!    steps, and is run from the counts alone as the proof.

use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct Thermometers;

const MIN_SIDE: usize = 3;
const MAX_SIDE: usize = 1000;
/// Boards of up to this many cells are generated with a proven unique answer.
const PROOF_LIMIT: usize = 625;
/// Longest thermometer that taking in a lone cell may produce.
const MAX_LEN: usize = 7;
/// Width of the margin holding the counts.
const M: f32 = 1.0;
const NONE: u32 = u32::MAX;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 6),
    ParamSpec::choice("bent", "Bent", &["off", "on"], 0),
    ParamSpec::choice("unique", "Unique solution", &["off", "on"], 0).added(),
];

impl Puzzle for Thermometers {
    fn id(&self) -> &'static str {
        "thermometers"
    }
    fn name(&self) -> &'static str {
        "Thermometers"
    }
    fn blurb(&self) -> &'static str {
        "Fill the thermometers so that every row and column holds the given number of filled cells."
    }
    fn help(&self) -> &'static str {
        "Mercury fills a thermometer from its round bulb without gaps. Click a cell to fill up to it; click the \
         end of the mercury to take one cell back. Right-click a cell to mark it and the rest of the tube as \
         surely empty (dots), and again to remove the mark. Dragging repeats either action. Any filling that \
         matches the numbers wins. With unique solution on there is exactly one such filling, at every size; \
         boards of more than 625 cells can then be solved by looking for rows and columns that must hold as \
         few or as many cells as they still can."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4×4", "w=4,h=4,bent=off,unique=on"),
            ("6×6", "w=6,h=6,bent=off,unique=on"),
            ("8×8", "w=8,h=8,bent=off,unique=on"),
            ("6×6 bent", "w=6,h=6,bent=on,unique=on"),
            ("10×10 bent", "w=10,h=10,bent=on,unique=on"),
            ("20×15", "w=20,h=15,bent=off,unique=on"),
            ("100×70", "w=100,h=70,bent=off,unique=on"),
            ("1000×700", "w=1000,h=700,bent=off,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, bent) = (p.usize("w"), p.usize("h"), p.get("bent") == 1);
        let (tubes, levels) = make(w, h, bent, p.get("unique") == 1, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(tubes.len() as u64);
        for (t, &level) in levels.iter().enumerate() {
            let cells = tubes.of(t);
            out.var(cells[0] as u64);
            out.var(cells.len() as u64);
            for pair in cells.windows(2) {
                let (a, b) = (pair[0] as usize, pair[1] as usize);
                // Left, right, up, down.
                out.u8(if b + 1 == a {
                    0
                } else if b == a + 1 {
                    1
                } else if b + w == a {
                    2
                } else {
                    3
                });
            }
            out.var(level as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, tubes, sol) = decode(desc)?;
        Ok(Session::boxed(ThermoGame::new(w, h, tubes, sol)))
    }
}

/// The thermometers: thermometer `t` is `cells[start[t]..start[t + 1]]`, bulb first.
struct Tubes {
    cells: Vec<u32>,
    start: Vec<u32>,
}

impl Tubes {
    fn len(&self) -> usize {
        self.start.len() - 1
    }

    fn of(&self, t: usize) -> &[u32] {
        &self.cells[self.start[t] as usize..self.start[t + 1] as usize]
    }

    fn size(&self, t: usize) -> u32 {
        self.start[t + 1] - self.start[t]
    }
}

fn decode(desc: &[u8]) -> Result<(usize, usize, Tubes, Vec<u32>), String> {
    let corrupt = || String::from("puzzle description is corrupt");
    let mut r = Reader::new(desc);
    let w = r.range(MIN_SIDE, MAX_SIDE)?;
    let h = r.range(MIN_SIDE, MAX_SIDE)?;
    let n = r.range(1, w * h)?;
    let mut tubes = Tubes { cells: Vec::new(), start: vec![0] };
    let mut sol = Vec::new();
    let mut used = vec![false; w * h];
    for _ in 0..n {
        let mut i = r.range(0, w * h - 1)?;
        let len = r.range(1, w * h - tubes.cells.len())?;
        for k in 0..len {
            if k > 0 {
                let (x, y) = (i % w, i / w);
                i = match r.u8()? {
                    0 if x > 0 => i - 1,
                    1 if x + 1 < w => i + 1,
                    2 if y > 0 => i - w,
                    3 if y + 1 < h => i + w,
                    _ => return Err(corrupt()),
                };
            }
            if used[i] {
                return Err(corrupt());
            }
            used[i] = true;
            tubes.cells.push(i as u32);
        }
        tubes.start.push(tubes.cells.len() as u32);
        sol.push(r.range(0, len)? as u32);
    }
    if tubes.cells.len() != w * h {
        return Err(corrupt());
    }
    Ok((w, h, tubes, sol))
}

fn neighbours(w: usize, h: usize, i: usize) -> [u32; 4] {
    let (x, y) = (i % w, i / w);
    [
        if x > 0 { (i - 1) as u32 } else { NONE },
        if x + 1 < w { (i + 1) as u32 } else { NONE },
        if y > 0 { (i - w) as u32 } else { NONE },
        if y + 1 < h { (i + w) as u32 } else { NONE },
    ]
}

/// Cover the grid with paths, each in a random direction.
fn cover(w: usize, h: usize, bent: bool, rng: &mut Rng) -> Tubes {
    let n = w * h;
    let mut owner = vec![NONE; n];
    let mut paths: Vec<Vec<u32>> = Vec::new();
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    for &c in &order {
        if owner[c as usize] != NONE {
            continue;
        }
        let id = paths.len() as u32;
        owner[c as usize] = id;
        let target = 2 + rng.below(5);
        let mut path = vec![c];
        let mut dirs = [0, 1, 2, 3];
        rng.shuffle(&mut dirs);
        let around = neighbours(w, h, c as usize);
        let free = |owner: &[u32], j: u32| j != NONE && owner[j as usize] == NONE;
        let Some(&dir) = dirs.iter().find(|&&d| free(&owner, around[d])) else {
            paths.push(path);
            continue;
        };
        // Grow from one end, then from the other.
        for end in 0..2 {
            while path.len() < target {
                let tail = path[path.len() - 1] as usize;
                let near = neighbours(w, h, tail);
                let next = if bent {
                    let mut open = [0u32; 4];
                    let mut m = 0;
                    for j in near {
                        if free(&owner, j) {
                            open[m] = j;
                            m += 1;
                        }
                    }
                    if m == 0 {
                        break;
                    }
                    open[rng.below(m)]
                } else {
                    // Opposite directions differ in the lowest bit.
                    let j = near[dir ^ end];
                    if !free(&owner, j) {
                        break;
                    }
                    j
                };
                owner[next as usize] = id;
                path.push(next);
            }
            path.reverse();
        }
        paths.push(path);
    }

    // Lone cells join the end of a neighbouring path where possible.
    for p in 0..paths.len() {
        if paths[p].len() != 1 {
            continue;
        }
        let c = paths[p][0] as usize;
        let mut near = neighbours(w, h, c);
        rng.shuffle(&mut near);
        for j in near {
            if j == NONE {
                continue;
            }
            let q = owner[j as usize] as usize;
            let other = &paths[q];
            let len = other.len();
            if len >= MAX_LEN || (other[0] != j && other[len - 1] != j) {
                continue;
            }
            let at_front = other[0] == j && len > 1;
            if !bent && len > 1 {
                let inner = if at_front { other[1] } else { other[len - 2] };
                if inner as usize + c != 2 * j as usize {
                    continue;
                }
            }
            paths[q].insert(if at_front { 0 } else { len }, c as u32);
            paths[p].clear();
            owner[c] = q as u32;
            break;
        }
    }

    let mut tubes = Tubes { cells: Vec::with_capacity(n), start: vec![0] };
    for path in paths.iter_mut().filter(|p| !p.is_empty()) {
        if rng.below(2) == 0 {
            path.reverse();
        }
        tubes.cells.extend_from_slice(path);
        tubes.start.push(tubes.cells.len() as u32);
    }
    tubes
}

/// Filled cells per row (first `h` entries) and per column.
fn counts(w: usize, h: usize, tubes: &Tubes, levels: &[u32]) -> Vec<u32> {
    let mut need = vec![0; h + w];
    for (t, &level) in levels.iter().enumerate() {
        for &i in &tubes.of(t)[..level as usize] {
            need[i as usize / w] += 1;
            need[h + i as usize % w] += 1;
        }
    }
    need
}

/// The part of one thermometer that lies in one line.
struct Part {
    tube: u32,
    /// Its positions along the thermometer, ascending: `pos[from..to]`.
    from: u32,
    to: u32,
}

/// Deduction over a range of possible levels `lo..=hi` for each thermometer.
/// Lines are numbered rows first, then columns.
struct Solver {
    parts: Vec<Part>,
    pos: Vec<u32>,
    /// `parts[line_start[l]..line_start[l + 1]]` lie in line `l`.
    line_start: Vec<u32>,
    /// The lines each thermometer crosses.
    lines: Vec<Vec<u32>>,
    size: Vec<u32>,
    need: Vec<u32>,
    lo: Vec<u32>,
    hi: Vec<u32>,
    queue: Vec<u32>,
    queued: Vec<bool>,
    /// Earlier ranges, for backtracking.
    trail: Vec<(u32, u32, u32)>,
}

impl Solver {
    fn new(w: usize, h: usize, tubes: &Tubes) -> Solver {
        // (line, thermometer, position along it)
        let mut all: Vec<(u32, u32, u32)> = Vec::with_capacity(2 * w * h);
        for t in 0..tubes.len() {
            for (p, &i) in tubes.of(t).iter().enumerate() {
                all.push((i / w as u32, t as u32, p as u32));
                all.push((h as u32 + i % w as u32, t as u32, p as u32));
            }
        }
        all.sort_unstable();
        let mut parts: Vec<Part> = Vec::new();
        let mut line_start = vec![0u32; h + w + 1];
        let mut lines = vec![Vec::new(); tubes.len()];
        let mut pos = Vec::with_capacity(all.len());
        for (k, &(l, t, p)) in all.iter().enumerate() {
            if k == 0 || (all[k - 1].0, all[k - 1].1) != (l, t) {
                parts.push(Part { tube: t, from: k as u32, to: k as u32 });
                line_start[l as usize + 1] += 1;
                lines[t as usize].push(l);
            }
            parts.last_mut().expect("just pushed").to += 1;
            pos.push(p);
        }
        for l in 0..h + w {
            line_start[l + 1] += line_start[l];
        }
        let size: Vec<u32> = (0..tubes.len()).map(|t| tubes.size(t)).collect();
        Solver {
            parts,
            pos,
            line_start,
            lines,
            lo: vec![0; size.len()],
            hi: size.clone(),
            size,
            need: vec![0; h + w],
            queue: Vec::new(),
            queued: vec![false; h + w],
            trail: Vec::new(),
        }
    }

    fn touch(&mut self, t: usize) {
        for &l in &self.lines[t] {
            if !self.queued[l as usize] {
                self.queued[l as usize] = true;
                self.queue.push(l);
            }
        }
    }

    fn narrow(&mut self, t: usize, lo: u32, hi: u32) {
        self.trail.push((t as u32, self.lo[t], self.hi[t]));
        self.lo[t] = lo;
        self.hi[t] = hi;
        self.touch(t);
    }

    fn undo_to(&mut self, mark: usize) {
        while self.trail.len() > mark {
            let (t, lo, hi) = self.trail.pop().expect("longer than mark");
            self.lo[t as usize] = lo;
            self.hi[t as usize] = hi;
        }
    }

    /// Forget all deductions and take new counts.
    fn reset(&mut self, need: Vec<u32>) {
        self.need = need;
        self.lo.fill(0);
        self.hi.copy_from_slice(&self.size);
        self.trail.clear();
        self.queue.clear();
        self.queue.extend(0..self.need.len() as u32);
        self.queued.fill(true);
    }

    /// Apply the line rule until nothing changes. False on a contradiction.
    fn propagate(&mut self) -> bool {
        while let Some(l) = self.queue.pop() {
            self.queued[l as usize] = false;
            if !self.line(l as usize) {
                for &q in &self.queue {
                    self.queued[q as usize] = false;
                }
                self.queue.clear();
                return false;
            }
        }
        true
    }

    /// The line rule on line `l`. False on a contradiction.
    ///
    /// The other thermometers of a line give at least their `lo` and at most
    /// their `hi` cells, which bounds what each one may and must contribute.
    fn line(&mut self, l: usize) -> bool {
        let range = self.line_start[l] as usize..self.line_start[l + 1] as usize;
        let (mut min, mut max) = (0u32, 0u32);
        for p in &self.parts[range.clone()] {
            let at = &self.pos[p.from as usize..p.to as usize];
            let t = p.tube as usize;
            min += at.partition_point(|&q| q < self.lo[t]) as u32;
            max += at.partition_point(|&q| q < self.hi[t]) as u32;
        }
        let need = self.need[l];
        if min > need || max < need {
            return false;
        }
        for k in range {
            let p = &self.parts[k];
            let (t, from, to) = (p.tube as usize, p.from as usize, p.to as usize);
            let (lo, hi) = (self.lo[t], self.hi[t]);
            let at = &self.pos[from..to];
            let a = at.partition_point(|&q| q < lo) as u32;
            let b = at.partition_point(|&q| q < hi) as u32;
            if a == b {
                continue;
            }
            let most = need - (min - a);
            let least = need.saturating_sub(max - b);
            let new_hi = if b > most { at[most as usize] } else { hi };
            let new_lo = if a < least { at[least as usize - 1] + 1 } else { lo };
            if new_lo > new_hi {
                return false;
            }
            if (new_lo, new_hi) != (lo, hi) {
                min += at.partition_point(|&q| q < new_lo) as u32 - a;
                max -= b - at.partition_point(|&q| q < new_hi) as u32;
                self.narrow(t, new_lo, new_hi);
            }
        }
        true
    }

    /// Choose counts, and with them levels, that deduction can find again:
    /// each line in turn, in a random order, is given the fewest or the most
    /// cells it can still hold. Either decides all its cells, so later lines
    /// do not change it, and after the last row every level is decided. A
    /// count of nothing or of the whole line is passed over where the other
    /// choice is neither. Returns the counts and the order of the lines; the
    /// levels are in `lo`.
    fn pin(&mut self, w: usize, h: usize, rng: &mut Rng) -> (Vec<u32>, Vec<u32>) {
        let mut order: Vec<u32> = (0..(h + w) as u32).collect();
        rng.shuffle(&mut order);
        self.lo.fill(0);
        self.hi.copy_from_slice(&self.size);
        let mut need = vec![0; h + w];
        for &l in &order {
            let l = l as usize;
            let range = self.line_start[l] as usize..self.line_start[l + 1] as usize;
            let (mut min, mut max) = (0, 0);
            for p in &self.parts[range.clone()] {
                let at = &self.pos[p.from as usize..p.to as usize];
                let t = p.tube as usize;
                min += at.partition_point(|&q| q < self.lo[t]) as u32;
                max += at.partition_point(|&q| q < self.hi[t]) as u32;
            }
            let len = if l < h { w } else { h } as u32;
            let most = if min == 0 && max < len {
                true
            } else if max == len && min > 0 {
                false
            } else {
                rng.below(2) == 0
            };
            need[l] = if most { max } else { min };
            for p in &self.parts[range] {
                let at = &self.pos[p.from as usize..p.to as usize];
                let t = p.tube as usize;
                let a = at.partition_point(|&q| q < self.lo[t]);
                let b = at.partition_point(|&q| q < self.hi[t]);
                if a == b {
                    continue;
                }
                if most {
                    self.lo[t] = at[b - 1] + 1;
                } else {
                    self.hi[t] = at[a];
                }
            }
        }
        (need, order)
    }

    /// Levels still in doubt, summed over all thermometers.
    fn open(&self) -> u32 {
        self.lo.iter().zip(&self.hi).map(|(a, b)| b - a).sum()
    }

    /// Whether a search of at most `budget` nodes, starting from the current
    /// deductions, shows that there is exactly one solution.
    fn only_one(&mut self, budget: usize) -> bool {
        // (trail length, thermometer, range to try)
        let mut todo: Vec<(usize, usize, u32, u32)> = Vec::new();
        let (mut found, mut nodes) = (0, 0);
        loop {
            let open = (0..self.lo.len()).filter(|&t| self.lo[t] < self.hi[t]).min_by_key(|&t| self.hi[t] - self.lo[t]);
            match open {
                Some(t) => {
                    let (lo, hi, mark) = (self.lo[t], self.hi[t], self.trail.len());
                    let mid = (lo + hi) / 2;
                    todo.push((mark, t, mid + 1, hi));
                    todo.push((mark, t, lo, mid));
                }
                None => {
                    found += 1;
                    if found == 2 {
                        return false;
                    }
                }
            }
            loop {
                let Some((mark, t, lo, hi)) = todo.pop() else { return found == 1 };
                nodes += 1;
                if nodes > budget {
                    return false;
                }
                self.undo_to(mark);
                self.narrow(t, lo, hi);
                if self.propagate() {
                    break;
                }
            }
        }
    }
}

fn roll(len: u32, rng: &mut Rng) -> u32 {
    rng.below(len as usize + 1) as u32
}

/// A level for a thermometer that stayed open: full or empty more often, as
/// those decide more.
fn reroll(len: u32, rng: &mut Rng) -> u32 {
    match rng.below(4) {
        0 => 0,
        1 => len,
        _ => roll(len, rng),
    }
}

/// Look for levels with a single solution on this layout.
fn settle(w: usize, h: usize, tubes: &Tubes, levels: &mut [u32], rng: &mut Rng) -> bool {
    const ROUNDS: usize = 1500;
    const SEARCH_OPEN: u32 = 40;
    const SEARCH_NODES: usize = 400;
    let mut s = Solver::new(w, h, tubes);
    let mut best = u32::MAX;
    let mut kept = levels.to_vec();
    let mut unsure: Vec<u32> = Vec::new();
    for _ in 0..ROUNDS {
        s.reset(counts(w, h, tubes, levels));
        let sound = s.propagate();
        debug_assert!(sound, "the levels themselves match the counts");
        let open = s.open();
        let changed: Vec<u32> = (0..tubes.len() as u32).filter(|&t| s.lo[t as usize] < s.hi[t as usize]).collect();
        if open == 0 || (open <= SEARCH_OPEN && s.only_one(SEARCH_NODES)) {
            return true;
        }
        if open <= best {
            best = open;
            kept.copy_from_slice(levels);
            unsure = changed;
        } else {
            levels.copy_from_slice(&kept);
        }
        for _ in 0..1 + rng.below(3) {
            let t = unsure[rng.below(unsure.len())] as usize;
            levels[t] = reroll(tubes.size(t), rng);
        }
    }
    false
}

/// A layout and its solution levels. With `unique` they are the only levels
/// matching their counts, at any size.
fn make(w: usize, h: usize, bent: bool, unique: bool, rng: &mut Rng) -> (Tubes, Vec<u32>) {
    const LAYOUTS: usize = 60;
    let mut tries = 0;
    loop {
        // With `unique`, what did not settle in all the layouts is pinned.
        if unique && (w * h > PROOF_LIMIT || tries >= LAYOUTS) {
            return make_pinned(w, h, bent, rng);
        }
        let tubes = cover(w, h, bent, rng);
        let mut levels: Vec<u32> = (0..tubes.len()).map(|t| roll(tubes.size(t), rng)).collect();
        tries += 1;
        // Should no layout settle, the last one is used as it is: any answer
        // that matches the counts wins.
        let done = w * h > PROOF_LIMIT || settle(w, h, &tubes, &mut levels, rng) || (!unique && tries == LAYOUTS);
        // An all-empty answer would start solved.
        if done && levels.iter().any(|&l| l > 0) {
            return (tubes, levels);
        }
    }
}

/// A layout with levels from [`Solver::pin`], proved by deduction alone.
fn make_pinned(w: usize, h: usize, bent: bool, rng: &mut Rng) -> (Tubes, Vec<u32>) {
    loop {
        let tubes = cover(w, h, bent, rng);
        let mut s = Solver::new(w, h, &tubes);
        let (need, order) = s.pin(w, h, rng);
        let levels = s.lo.clone();
        debug_assert_eq!(need, counts(w, h, &tubes, &levels));
        // The proof: from the counts alone, one pass of the line rule over the
        // lines in that order decides every level. It only ever narrows by
        // what the counts force, so nothing else matches them.
        s.reset(need);
        if order.iter().all(|&l| s.line(l as usize)) && s.open() == 0 && levels.iter().any(|&l| l > 0) {
            return (tubes, levels);
        }
    }
}

/// What the current drag does.
#[derive(Clone, Copy)]
enum Stroke {
    None,
    /// Move the mercury of this thermometer.
    Fill(u32),
    Mark,
    Unmark,
}

struct ThermoGame {
    w: usize,
    h: usize,
    tubes: Tubes,
    /// Thermometer of each cell, and the cell's place along it.
    tube: Vec<u32>,
    place: Vec<u32>,
    sol: Vec<u32>,
    level: Vec<u32>,
    /// Cells from this place on are marked empty; the length for no mark.
    cap: Vec<u32>,
    /// Counts wanted and present, rows first, then columns.
    need: Vec<u32>,
    have: Vec<u32>,
    rows_met: usize,
    cols_met: usize,
    stroke: Stroke,
}

enum ThermoMove {
    Set { tube: u32, level: u32, cap: u32 },
    All(Vec<u32>, Vec<u32>),
}

impl ThermoGame {
    fn new(w: usize, h: usize, tubes: Tubes, sol: Vec<u32>) -> ThermoGame {
        let mut tube = vec![0; w * h];
        let mut place = vec![0; w * h];
        for t in 0..tubes.len() {
            for (p, &i) in tubes.of(t).iter().enumerate() {
                tube[i as usize] = t as u32;
                place[i as usize] = p as u32;
            }
        }
        let need = counts(w, h, &tubes, &sol);
        let level = vec![0; tubes.len()];
        let cap = (0..tubes.len()).map(|t| tubes.size(t)).collect();
        let mut game = ThermoGame {
            w,
            h,
            tubes,
            tube,
            place,
            sol,
            level,
            cap,
            need,
            have: Vec::new(),
            rows_met: 0,
            cols_met: 0,
            stroke: Stroke::None,
        };
        game.recount();
        game
    }

    fn recount(&mut self) {
        self.have = counts(self.w, self.h, &self.tubes, &self.level);
        let met = |r: std::ops::Range<usize>| r.filter(|&l| self.have[l] == self.need[l]).count();
        self.rows_met = met(0..self.h);
        self.cols_met = met(self.h..self.h + self.w);
    }

    /// Change the count of line `l` by one cell.
    fn count(&mut self, l: usize, more: bool) {
        let was = self.have[l] == self.need[l];
        if more {
            self.have[l] += 1;
        } else {
            self.have[l] -= 1;
        }
        let is = self.have[l] == self.need[l];
        let met = if l < self.h { &mut self.rows_met } else { &mut self.cols_met };
        *met = *met + is as usize - was as usize;
    }

    fn cell(&self, x: f32, y: f32) -> Option<usize> {
        crate::game::cell_at(x - M, y - M, self.w, self.h)
    }

    fn set(&self, t: usize, level: u32, cap: u32) -> Act<ThermoMove> {
        if (level, cap) == (self.level[t], self.cap[t]) {
            Act::None
        } else {
            Act::Move(ThermoMove::Set { tube: t as u32, level, cap })
        }
    }

    /// Fill thermometer `t` up to and including place `p`.
    fn fill_to(&self, t: usize, p: u32) -> Act<ThermoMove> {
        let cap = if p >= self.cap[t] { self.tubes.size(t) } else { self.cap[t] };
        self.set(t, p + 1, cap)
    }

    /// Mark place `p` of thermometer `t` and beyond as empty.
    fn mark(&self, t: usize, p: u32) -> Act<ThermoMove> {
        if p >= self.cap[t] {
            return Act::None;
        }
        self.set(t, self.level[t].min(p), p)
    }
}

impl Rules for ThermoGame {
    type Move = ThermoMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + M, self.h as f32 + M)
    }

    fn input(&mut self, input: &Input) -> Act<ThermoMove> {
        match *input {
            Input::Down { x, y, button } => {
                self.stroke = Stroke::None;
                let Some(i) = self.cell(x, y) else { return Act::None };
                let (t, p) = (self.tube[i] as usize, self.place[i]);
                match button {
                    Button::Left => {
                        self.stroke = Stroke::Fill(t as u32);
                        if self.level[t] == p + 1 { self.set(t, p, self.cap[t]) } else { self.fill_to(t, p) }
                    }
                    // A click on the first marked cell takes the mark away.
                    Button::Right if p == self.cap[t] => {
                        self.stroke = Stroke::Unmark;
                        self.set(t, self.level[t], self.tubes.size(t))
                    }
                    Button::Right => {
                        self.stroke = Stroke::Mark;
                        if p > self.cap[t] { self.set(t, self.level[t], self.tubes.size(t)) } else { self.mark(t, p) }
                    }
                    Button::Middle => Act::None,
                }
            }
            Input::Drag { x, y, .. } => {
                let Some(i) = self.cell(x, y) else { return Act::None };
                let (t, p) = (self.tube[i] as usize, self.place[i]);
                match self.stroke {
                    Stroke::Fill(from) if from as usize == t => self.fill_to(t, p),
                    Stroke::Mark => self.mark(t, p),
                    Stroke::Unmark if p >= self.cap[t] => self.set(t, self.level[t], self.tubes.size(t)),
                    _ => Act::None,
                }
            }
            Input::Up { .. } => {
                self.stroke = Stroke::None;
                Act::None
            }
            Input::Key(_) => Act::None,
        }
    }

    fn label(&self, mv: &ThermoMove) -> Option<String> {
        let ThermoMove::Set { tube, level, cap } = *mv else { return None };
        let t = tube as usize;
        // A thermometer is named by its bulb.
        let i = *self.tubes.cells.get(*self.tubes.start.get(t)? as usize)? as usize;
        let at = format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        Some(if level != *self.level.get(t)? {
            format!("{at} filled to {level}")
        } else if cap < self.tubes.size(t) {
            format!("{at} empty above {cap}")
        } else {
            format!("{at} marks cleared")
        })
    }

    fn apply(&mut self, mv: ThermoMove) -> ThermoMove {
        match mv {
            ThermoMove::Set { tube, level, cap } => {
                let t = tube as usize;
                let (old, old_cap) = (self.level[t], self.cap[t]);
                let first = self.tubes.start[t] as usize;
                for k in old.min(level)..old.max(level) {
                    let i = self.tubes.cells[first + k as usize] as usize;
                    self.count(i / self.w, level > old);
                    self.count(self.h + i % self.w, level > old);
                }
                self.level[t] = level;
                self.cap[t] = cap;
                ThermoMove::Set { tube, level: old, cap: old_cap }
            }
            ThermoMove::All(level, cap) => {
                let level = std::mem::replace(&mut self.level, level);
                let cap = std::mem::replace(&mut self.cap, cap);
                self.recount();
                ThermoMove::All(level, cap)
            }
        }
    }

    fn solved(&self) -> bool {
        self.rows_met == self.h && self.cols_met == self.w
    }

    fn solve_move(&self) -> ThermoMove {
        ThermoMove::All(self.sol.clone(), (0..self.tubes.len()).map(|t| self.tubes.size(t)).collect())
    }

    fn solve_steps(&self) -> Option<Vec<ThermoMove>> {
        crate::game::cell_steps(
            &self.level,
            |i, _| self.sol[i],
            |t, level| ThermoMove::Set { tube: t as u32, level, cap: self.cap[t].max(level) },
        )
    }

    fn status(&self) -> String {
        format!("Rows {} of {}, columns {} of {} match.", self.rows_met, self.h, self.cols_met, self.w)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let g = View { x0: v.x0 - M, y0: v.y0 - M, x1: v.x1 - M, y1: v.y1 - M, scale: v.scale };
        let (x0, y0, x1, y1, s) = g.cells(w, h);
        let mercury = PALETTE[0];
        let filled = |i: usize| self.place[i] < self.level[self.tube[i] as usize];
        if x0 < x1 && y0 < y1 {
            c.rect(M + x0 as f32, M + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        }
        if s > 1 || v.scale < 6.0 {
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    if !filled(y * w + x) {
                        x += s;
                        continue;
                    }
                    let start = x;
                    while x < x1 && filled(y * w + x) {
                        x += s;
                    }
                    let (width, height) = ((x.min(w) - start) as f32, s.min(h - y) as f32);
                    c.rect(M + start as f32, M + y as f32, width, height, mercury);
                }
            }
            self.frame(t, c);
            return;
        }
        for x in x0..=x1 {
            c.line(M + x as f32, M + y0 as f32, M + x as f32, M + y1 as f32, 0.0, t.grid);
        }
        for y in y0..=y1 {
            c.line(M + x0 as f32, M + y as f32, M + x1 as f32, M + y as f32, 0.0, t.grid);
        }
        let centre = |i: usize| (M + (i % w) as f32 + 0.5, M + (i / w) as f32 + 0.5);
        // Glass outline, glass, mercury: tube width and bulb radius of each.
        let layers = [(0.56, 0.40, t.ink_soft), (0.42, 0.33, t.given), (0.32, 0.27, mercury)];
        for (layer, &(width, bulb, colour)) in layers.iter().enumerate() {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    if layer == 2 && !filled(i) {
                        continue;
                    }
                    let tube = self.tube[i] as usize;
                    let p = self.place[i] as usize;
                    let cells = self.tubes.of(tube);
                    let (cx, cy) = centre(i);
                    c.disc(cx, cy, if p == 0 { bulb } else { width / 2.0 }, colour);
                    // Both joints, so that one cut by the view's edge is drawn.
                    let before = p.checked_sub(1).map(|q| cells[q] as usize);
                    let after = cells.get(p + 1).map(|&j| j as usize);
                    for (j, own) in [(before, false), (after, true)] {
                        let Some(j) = j else { continue };
                        let seen = (x0..x1).contains(&(j % w)) && (y0..y1).contains(&(j / w));
                        if (own || !seen) && (layer < 2 || filled(j)) {
                            let (jx, jy) = centre(j);
                            c.line(cx, cy, jx, jy, width, colour);
                        }
                    }
                }
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if self.place[i] >= self.cap[self.tube[i] as usize] {
                    let (cx, cy) = centre(i);
                    c.disc(cx, cy, 0.1, t.ink);
                }
            }
        }
        if v.scale >= 9.0 {
            let number = |c: &mut Canvas, x: f32, y: f32, l: usize| {
                let (have, need) = (self.have[l], self.need[l]);
                let colour = if have > need {
                    t.err
                } else if have == need {
                    t.ink_soft
                } else {
                    t.ink
                };
                let digits = need.checked_ilog10().unwrap_or(0) + 1;
                c.num(x, y, 0.62f32.min(0.95 / (digits as f32 * 0.55)), colour, need as u64);
            };
            for x in x0..x1 {
                number(c, M + x as f32 + 0.5, M * 0.5, h + x);
            }
            for y in y0..y1 {
                number(c, M * 0.5, M + y as f32 + 0.5, y);
            }
        }
        self.frame(t, c);
    }
}

impl ThermoGame {
    fn frame(&self, t: &Theme, c: &mut Canvas) {
        let (w, h, width) = (self.w as f32, self.h as f32, 0.07);
        let e = width / 2.0;
        c.line(M - e, M, M + w + e, M, width, t.grid_bold);
        c.line(M - e, M + h, M + w + e, M + h, width, t.grid_bold);
        c.line(M, M - e, M, M + h + e, width, t.grid_bold);
        c.line(M + w, M - e, M + w, M + h + e, width, t.grid_bold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    fn board(params: &str, seed: &str) -> (Vec<u8>, usize, usize, Tubes, Vec<u32>) {
        let desc = generate("thermometers", params, seed).unwrap();
        let (w, h, tubes, sol) = decode(&desc).unwrap();
        (desc, w, h, tubes, sol)
    }

    #[test]
    fn thermometers_tile_the_grid_as_paths() {
        for bent in ["off", "on"] {
            for seed in 0..5 {
                let (_, w, h, tubes, sol) = board(&format!("w=30,h=17,bent={bent}"), &seed.to_string());
                let mut seen = vec![0; w * h];
                let mut lone = 0;
                for (t, &level) in sol.iter().enumerate() {
                    let cells = tubes.of(t);
                    assert!(!cells.is_empty() && cells.len() <= MAX_LEN && level as usize <= cells.len());
                    lone += (cells.len() == 1) as usize;
                    for &i in cells {
                        seen[i as usize] += 1;
                    }
                    let step = |p: &[u32]| p[1] as i64 - p[0] as i64;
                    for pair in cells.windows(2) {
                        let (a, b) = (pair[0] as usize, pair[1] as usize);
                        assert_eq!((a % w).abs_diff(b % w) + (a / w).abs_diff(b / w), 1);
                    }
                    if bent == "off" {
                        assert!(cells.windows(3).all(|c| step(&c[0..2]) == step(&c[1..3])), "bent thermometer");
                    }
                }
                assert!(seen.iter().all(|&n| n == 1));
                assert!(lone * 10 < w * h, "{lone} lone bulbs");
            }
        }
    }

    /// Number of level assignments matching the counts, up to 2.
    fn brute(w: usize, h: usize, tubes: &Tubes, need: &[u32]) -> usize {
        fn go(w: usize, h: usize, tubes: &Tubes, t: usize, left: &mut [u32], open: &mut [u32]) -> usize {
            // A line that cannot reach its count any more ends this branch.
            if left.iter().zip(open.iter()).any(|(a, b)| a > b) {
                return 0;
            }
            if t == tubes.len() {
                return left.iter().all(|&n| n == 0) as usize;
            }
            let cells = tubes.of(t);
            for &i in cells {
                open[i as usize / w] -= 1;
                open[h + i as usize % w] -= 1;
            }
            let mut found = 0;
            let mut level = 0;
            loop {
                found += go(w, h, tubes, t + 1, left, open);
                if found >= 2 || level == cells.len() {
                    break;
                }
                let i = cells[level] as usize;
                if left[i / w] == 0 || left[h + i % w] == 0 {
                    break;
                }
                left[i / w] -= 1;
                left[h + i % w] -= 1;
                level += 1;
            }
            for &i in &cells[..level] {
                left[i as usize / w] += 1;
                left[h + i as usize % w] += 1;
            }
            for &i in cells {
                open[i as usize / w] += 1;
                open[h + i as usize % w] += 1;
            }
            found
        }
        let mut left = need.to_vec();
        let mut open: Vec<u32> = (0..h + w).map(|l| if l < h { w } else { h } as u32).collect();
        go(w, h, tubes, 0, &mut left, &mut open)
    }

    #[test]
    fn brute_force_finds_one_solution() {
        for params in ["w=4,h=4,bent=off", "w=4,h=4,bent=on", "w=6,h=6,bent=off", "w=6,h=6,bent=on", "w=7,h=5,bent=on"]
        {
            for seed in 0..12 {
                let (_, w, h, tubes, sol) = board(params, &seed.to_string());
                assert_eq!(brute(w, h, &tubes, &counts(w, h, &tubes, &sol)), 1, "{params} seed {seed}");
            }
        }
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        for params in ["w=3,h=3", "w=4,h=4", "w=5,h=5", "w=6,h=5", "w=3,h=10", "w=10,h=3"] {
            for bent in ["off", "on"] {
                for seed in 0..40 {
                    let (_, w, h, tubes, sol) = board(&format!("{params},bent={bent},unique=on"), &seed.to_string());
                    assert_eq!(brute(w, h, &tubes, &counts(w, h, &tubes, &sol)), 1, "{params} {bent} seed {seed}");
                    // The path that large boards take, on the same small size.
                    let (tubes, sol) = make_pinned(w, h, bent == "on", &mut Rng::new(1000 + seed));
                    assert_eq!(brute(w, h, &tubes, &counts(w, h, &tubes, &sol)), 1, "pinned {params} seed {seed}");
                }
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proven() {
        for params in ["w=26,h=25,bent=off", "w=100,h=70,bent=on", "w=80,h=40,bent=off", "w=200,h=150,bent=off"] {
            for seed in 0..3 {
                let (_, w, h, tubes, sol) = board(&format!("{params},unique=on"), &seed.to_string());
                let need = counts(w, h, &tubes, &sol);
                // Counts of nothing or of a whole line are the exception.
                let whole = (0..h + w).filter(|&l| need[l] == 0 || need[l] as usize == if l < h { w } else { h });
                assert!(whole.count() * 5 < h + w, "{params} seed {seed}");
                let mut s = Solver::new(w, h, &tubes);
                s.reset(need);
                assert!(s.propagate() && s.open() == 0, "{params} seed {seed}");
            }
        }
    }

    #[test]
    fn a_board_without_unique_is_what_it_was() {
        for (params, seed, before) in [
            ("w=4,h=4,bent=off", "a", 0x7b04a0e80609d4a7_u64),
            ("w=4,h=4,bent=off", "b", 0xe8314ac990c7bbd4),
            ("w=6,h=6,bent=on", "a", 0x85114ec60ec02eb4),
            ("w=6,h=6,bent=on", "7", 0x43422c1e62504059),
            ("w=10,h=10,bent=on", "b", 0x44df3cddd5a6eb77),
            ("w=20,h=15,bent=off", "7", 0xd879ab5ffbfd9176),
            ("w=25,h=25,bent=on", "a", 0x157eb689f35d9643),
            ("w=25,h=25,bent=on", "b", 0xcadd39399708dc0b),
            ("w=26,h=25,bent=off", "a", 0x5a56e6788caed683),
            ("w=26,h=25,bent=off", "7", 0xf45574d2fa6ee889),
            ("w=100,h=70,bent=off", "b", 0x15dd2dfa220a9a24),
        ] {
            let hash = |params: &str| {
                let d = generate("thermometers", params, seed).unwrap();
                d.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
            };
            assert_eq!(hash(params), before, "{params} {seed}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params} {seed}");
        }
    }

    #[test]
    fn large_provable_boards_are_proven() {
        for params in ["w=25,h=25,bent=off", "w=25,h=25,bent=on", "w=100,h=6,bent=on", "w=3,h=208,bent=off"] {
            for seed in 0..3 {
                let (_, w, h, tubes, sol) = board(params, &seed.to_string());
                let mut s = Solver::new(w, h, &tubes);
                s.reset(counts(w, h, &tubes, &sol));
                assert!(s.propagate() && s.only_one(400), "{params} seed {seed}");
            }
        }
    }

    fn click(game: &mut Box<dyn Game>, w: usize, cell: u32, button: Button) {
        let (x, y) = (M + (cell as usize % w) as f32 + 0.5, M + (cell as usize / w) as f32 + 0.5);
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn clicking_the_solution_wins() {
        for params in ["w=6,h=6,bent=on", "w=30,h=25,bent=off"] {
            let (desc, w, _, tubes, sol) = board(params, "play");
            let mut game = load("thermometers", &desc).unwrap();
            let start = game.status();
            for (t, &level) in sol.iter().enumerate() {
                assert!(!game.solved());
                if level > 0 {
                    click(&mut game, w, tubes.of(t)[level as usize - 1], Button::Left);
                }
                if game.solved() {
                    break;
                }
            }
            assert!(game.solved(), "{params}");
            assert_ne!(game.status(), start);
            game.restart();
            assert_eq!(game.status(), start);
        }
    }

    #[test]
    fn clicks_lower_and_mark() {
        let tubes = Tubes { cells: vec![0, 1, 2, 3, 4, 5, 6, 7, 8], start: vec![0, 3, 6, 9] };
        let mut g = ThermoGame::new(3, 3, tubes, vec![3, 0, 0]);
        let press = |g: &mut ThermoGame, x: f32, button| {
            if let Act::Move(mv) = g.input(&Input::Down { x: M + x, y: M + 0.5, button }) {
                g.apply(mv);
            }
            (g.level[0], g.cap[0])
        };
        assert_eq!(press(&mut g, 2.5, Button::Left), (3, 3));
        assert!(g.solved());
        assert_eq!(press(&mut g, 2.5, Button::Left), (2, 3), "the end steps back");
        assert_eq!(press(&mut g, 0.5, Button::Left), (1, 3));
        assert_eq!(press(&mut g, 0.5, Button::Left), (0, 3), "the bulb empties");
        press(&mut g, 2.5, Button::Left);
        assert_eq!(press(&mut g, 1.5, Button::Right), (1, 1), "a mark lowers the mercury");
        assert_eq!(press(&mut g, 1.5, Button::Right), (1, 3), "and comes off again");
        press(&mut g, 1.5, Button::Right);
        assert_eq!(press(&mut g, 2.5, Button::Left), (3, 3), "filling past a mark lifts it");
    }
}
