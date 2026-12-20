//! Aquarium: fill the tanks with level water so that every row and column
//! holds the number of filled cells given outside the grid.
//!
//! A tank's state is one number, how many of its rows (from the bottom) hold
//! water, so the level rule cannot be broken and a move only touches the
//! cells between the old and the new level.
//!
//! Generation: tanks are grown as random connected regions of 2 to about 12
//! cells, each gets a random level, and the counts follow. Up to
//! [`PROVE_CELLS`] cells a solver proves that the counts decide every level.
//! It keeps a range of levels per tank and, for each row and column, keeps
//! only the levels whose cell count can still add up to the line's number
//! together with the other tanks in it, then searches within a node limit.
//! While it fails, the tanks around an undecided one are redrawn (or just
//! refilled), keeping changes that do not leave more cells undecided.
//! Larger boards keep the first draw, and any answer matching the numbers
//! wins.
//!
//! With `unique` on, every board has exactly one solution. Up to
//! [`PROVE_CELLS`] cells it is searched for as above, for a few restarts.
//! Otherwise, or when those fail, the levels are chosen to suit the tanks
//! ([`peel`]): rows and columns are taken in a random order, and each is made
//! to hold the fewest or the most cells it still can, which settles every
//! tank in it. The line's number alone says which levels do that, so a player
//! (or the line rule) can follow the same order; after all rows every tank is
//! settled.

use crate::game::cell_at;
use crate::work;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct Aquarium;

const MAX_SIDE: usize = 2000;
/// Boards up to this many cells, with no side over [`PROVE_SIDE`], have
/// exactly one solution.
const PROVE_CELLS: usize = 400;
/// The solver keeps the reachable line sums in the bits of a `u128`.
const PROVE_SIDE: usize = 100;
/// Search nodes spent on one candidate board before it counts as too hard.
const NODE_LIMIT: usize = 200;
/// Changes tried before starting over with new tanks.
const REPAIRS: usize = 600;
const RESTARTS: usize = 300;
/// Restarts tried with `unique` on before [`peel`] makes the board instead.
const UNIQUE_RESTARTS: usize = 3;
const WATER: u32 = PALETTE[1];
const FREE: u32 = u32::MAX;

static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 6),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Aquarium {
    fn id(&self) -> &'static str {
        "aquarium"
    }
    fn name(&self) -> &'static str {
        "Aquarium"
    }
    fn blurb(&self) -> &'static str {
        "Fill the tanks with level water so that each row and column has the shown number of filled cells."
    }
    fn help(&self) -> &'static str {
        "Click a cell to fill its tank with water up to that row; click the top row of the water to lower it by \
         one. Right-click (or press and hold) to mark that row of the tank and everything above it as surely \
         empty, and again to remove the mark. Dragging repeats either action. With unique solution on there is \
         exactly one solution at every size; on large boards it can be found a row or column at a time, each \
         holding as few or as many cells as it still can. With it off, boards of up to 400 cells (sides up to \
         100) have one solution too, and on larger ones any answer matching the numbers wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5,unique=on"),
            ("6×6", "w=6,h=6,unique=on"),
            ("8×8", "w=8,h=8,unique=on"),
            ("10×10", "w=10,h=10,unique=on"),
            ("15×15", "w=15,h=15,unique=on"),
            ("30×20", "w=30,h=20,unique=on"),
            ("100×70", "w=100,h=70,unique=on"),
            ("1000×700", "w=1000,h=700,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (tanks, levels) = if p.get("unique") == 1 {
            unique_answer(w, h, rng)
        } else if proves(w, h) {
            let found = unique_board(w, h, RESTARTS, rng);
            found.ok_or("no puzzle with a single solution found; try another seed or size")?.tanks()
        } else {
            Board::random(w, h, rng).tanks()
        };

        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(levels.len() as u64);
        // Tank ids, run-length encoded in row-major order.
        let mut i = 0;
        while i < tanks.of.len() {
            let mut j = i + 1;
            while j < tanks.of.len() && tanks.of[j] == tanks.of[i] {
                j += 1;
            }
            out.var(tanks.of[i] as u64);
            out.var((j - i) as u64);
            i = j;
        }
        for &k in &levels {
            out.var(k as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let corrupt = || "puzzle description is corrupt".to_string();
        let mut r = Reader::new(desc);
        let w = r.range(3, MAX_SIDE)?;
        let h = r.range(3, MAX_SIDE)?;
        let n = r.range(1, w * h)?;
        let mut of = Vec::with_capacity(w * h);
        while of.len() < w * h {
            let id = r.range(0, n - 1)? as u32;
            let run = r.range(1, w * h - of.len())?;
            of.resize(of.len() + run, id);
        }
        // Connected tanks, which also bounds the size of the row tables.
        if !connected(w, h, &of, n) {
            return Err(corrupt());
        }
        let tanks = Tanks::build(w, h, of, n);
        let mut sol = Vec::with_capacity(n);
        for t in 0..n {
            sol.push(r.range(0, tanks.height(t))? as u32);
        }
        Ok(Session::boxed(Tank::new(w, h, tanks, sol)))
    }
}

fn proves(w: usize, h: usize) -> bool {
    w * h <= PROVE_CELLS && w.max(h) <= PROVE_SIDE
}

fn neighbours(w: usize, h: usize, i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)]
        .into_iter()
        .flatten()
}

/// Whether each of the ids `0..n` is used and forms one connected region.
fn connected(w: usize, h: usize, of: &[u32], n: usize) -> bool {
    let mut seen = vec![false; of.len()];
    let mut found = vec![false; n];
    let mut stack = Vec::new();
    for start in 0..of.len() {
        if seen[start] {
            continue;
        }
        let id = of[start];
        if std::mem::replace(&mut found[id as usize], true) {
            return false;
        }
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            for j in neighbours(w, h, i) {
                if !seen[j] && of[j] == id {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    found.iter().all(|&f| f)
}

/// The tanks of a board, each with its cells ordered from the bottom up.
struct Tanks {
    /// Tank of each cell.
    of: Vec<u32>,
    /// Cells of tank `t`: `cells[start[t]..start[t + 1]]`.
    cells: Vec<u32>,
    start: Vec<u32>,
    /// Bottom row of each tank.
    bottom: Vec<u32>,
    /// `upto[first[t] + k]`: how many cells of tank `t` hold water at level
    /// `k`, for `k` in `0..=height(t)`.
    upto: Vec<u32>,
    first: Vec<u32>,
}

impl Tanks {
    fn build(w: usize, h: usize, of: Vec<u32>, n: usize) -> Tanks {
        let mut start = vec![0u32; n + 1];
        let mut bottom = vec![0u32; n];
        let mut top = vec![u32::MAX; n];
        for (i, &t) in of.iter().enumerate() {
            let (t, y) = (t as usize, (i / w) as u32);
            start[t + 1] += 1;
            bottom[t] = y;
            top[t] = top[t].min(y);
        }
        for t in 0..n {
            start[t + 1] += start[t];
        }
        let mut next = start.clone();
        let mut cells = vec![0u32; of.len()];
        for y in (0..h).rev() {
            for (i, &t) in of.iter().enumerate().skip(y * w).take(w) {
                let t = t as usize;
                cells[next[t] as usize] = i as u32;
                next[t] += 1;
            }
        }
        let mut first = Vec::with_capacity(n + 1);
        let mut upto = Vec::new();
        for t in 0..n {
            first.push(upto.len() as u32);
            let own = &cells[start[t] as usize..start[t + 1] as usize];
            let mut done = 0;
            upto.push(0);
            for k in 0..=bottom[t] - top[t] {
                let y = (bottom[t] - k) as usize;
                while done < own.len() && own[done] as usize / w == y {
                    done += 1;
                }
                upto.push(done as u32);
            }
        }
        first.push(upto.len() as u32);
        Tanks { of, cells, start, bottom, upto, first }
    }

    fn len(&self) -> usize {
        self.bottom.len()
    }

    fn height(&self, t: usize) -> usize {
        (self.first[t + 1] - self.first[t]) as usize - 1
    }

    fn own(&self, t: usize) -> &[u32] {
        &self.cells[self.start[t] as usize..self.start[t + 1] as usize]
    }

    /// Number of cells of tank `t` filled at level `k`.
    fn filled(&self, t: usize, k: usize) -> usize {
        self.upto[self.first[t] as usize + k] as usize
    }

    /// Row and column counts when each tank has the given level.
    fn counts(&self, w: usize, h: usize, levels: &[u32]) -> (Vec<u32>, Vec<u32>) {
        let (mut rows, mut cols) = (vec![0u32; h], vec![0u32; w]);
        for (t, &k) in levels.iter().enumerate() {
            for &i in &self.own(t)[..self.filled(t, k as usize)] {
                rows[i as usize / w] += 1;
                cols[i as usize % w] += 1;
            }
        }
        (rows, cols)
    }
}

/// Give every `FREE` cell a tank: random connected regions of 2 to 12 cells,
/// a stranded single cell joining a neighbour. `order` lists the cells that
/// may be free; `next` is the first unused id.
fn grow(w: usize, h: usize, id: &mut [u32], order: &[u32], next: &mut u32, rng: &mut Rng) {
    let mut frontier: Vec<usize> = Vec::new();
    for &seed in order {
        let seed = seed as usize;
        if id[seed] != FREE {
            continue;
        }
        let target = 2 + rng.below(11);
        id[seed] = *next;
        let mut size = 1;
        frontier.clear();
        frontier.extend(neighbours(w, h, seed));
        while size < target && !frontier.is_empty() {
            let i = frontier.swap_remove(rng.below(frontier.len()));
            if id[i] == FREE {
                id[i] = *next;
                size += 1;
                frontier.extend(neighbours(w, h, i));
            }
        }
        if size > 1 {
            *next += 1;
            continue;
        }
        let mut near = [0u32; 4];
        let mut m = 0;
        for j in neighbours(w, h, seed) {
            if id[j] != FREE {
                near[m] = id[j];
                m += 1;
            }
        }
        // With no taken neighbour the cell stays a tank of its own.
        if m > 0 {
            id[seed] = near[rng.below(m)];
        } else {
            *next += 1;
        }
    }
}

/// A board being generated: a tank id per cell and, per id, the first row
/// holding water (`h` or more for an empty tank).
#[derive(Clone)]
struct Board {
    w: usize,
    h: usize,
    id: Vec<u32>,
    surface: Vec<u32>,
}

impl Board {
    fn random(w: usize, h: usize, rng: &mut Rng) -> Board {
        let mut board = Board { w, h, id: vec![FREE; w * h], surface: Vec::new() };
        let mut order: Vec<u32> = (0..(w * h) as u32).collect();
        rng.shuffle(&mut order);
        let mut next = 0;
        grow(w, h, &mut board.id, &order, &mut next, rng);
        board.surface = vec![u32::MAX; next as usize];
        board.pour(0, rng);
        // An all-empty answer would start solved.
        let (_, levels) = board.tanks();
        if levels.iter().all(|&k| k == 0) {
            board.surface[board.id[0] as usize] = 0;
        }
        board
    }

    /// Random levels for the ids from `from` up.
    fn pour(&mut self, from: usize, rng: &mut Rng) {
        let mut top = vec![u32::MAX; self.surface.len()];
        let mut bottom = vec![0u32; self.surface.len()];
        for (i, &t) in self.id.iter().enumerate() {
            let y = (i / self.w) as u32;
            top[t as usize] = top[t as usize].min(y);
            bottom[t as usize] = y;
        }
        for t in from..self.surface.len() {
            if top[t] != u32::MAX {
                self.surface[t] = top[t] + rng.below((bottom[t] - top[t]) as usize + 2) as u32;
            }
        }
    }

    /// The tanks, numbered in order of first appearance, and their levels.
    fn tanks(&self) -> (Tanks, Vec<u32>) {
        let mut label = vec![FREE; self.surface.len()];
        let mut surface = Vec::new();
        let of: Vec<u32> = self
            .id
            .iter()
            .map(|&t| {
                if label[t as usize] == FREE {
                    label[t as usize] = surface.len() as u32;
                    surface.push(self.surface[t as usize]);
                }
                label[t as usize]
            })
            .collect();
        let tanks = Tanks::build(self.w, self.h, of, surface.len());
        let levels = (0..tanks.len())
            .map(|t| (tanks.bottom[t] + 1).saturating_sub(surface[t]).min(tanks.height(t) as u32))
            .collect();
        (tanks, levels)
    }

    /// Redraw the tanks of cell `i` and of up to two of its neighbours.
    fn redraw(&mut self, i: usize, rng: &mut Rng) {
        let (w, h) = (self.w, self.h);
        let mut gone = vec![self.id[i]];
        let near: Vec<usize> =
            (0..w * h).filter(|&j| self.id[j] == gone[0]).flat_map(|j| neighbours(w, h, j)).collect();
        for _ in 0..1 + rng.below(2) {
            let t = self.id[near[rng.below(near.len())]];
            if !gone.contains(&t) {
                gone.push(t);
            }
        }
        let mut freed: Vec<u32> = (0..(w * h) as u32).filter(|&j| gone.contains(&self.id[j as usize])).collect();
        for &j in &freed {
            self.id[j as usize] = FREE;
        }
        rng.shuffle(&mut freed);
        let from = self.surface.len();
        let mut next = from as u32;
        grow(w, h, &mut self.id, &freed, &mut next, rng);
        self.surface.resize(next as usize, u32::MAX);
        self.pour(from, rng);
    }
}

/// One tank's share of a row or column.
struct Entry {
    tank: u32,
    /// `table[at + k]` is the number of its cells in the line filled at level `k`.
    at: u32,
}

struct Solver {
    /// Rows, then columns: the number wanted and the tanks in the line.
    lines: Vec<(u32, Vec<Entry>)>,
    table: Vec<u32>,
    /// Lines each tank has cells in.
    touches: Vec<Vec<u32>>,
}

/// Lowest and highest level still possible for each tank.
type Ranges = Vec<(u32, u32)>;

impl Solver {
    fn new(w: usize, h: usize, tanks: &Tanks, levels: &[u32]) -> Solver {
        let (rows, cols) = tanks.counts(w, h, levels);
        let mut lines: Vec<(u32, Vec<Entry>)> = rows.into_iter().chain(cols).map(|c| (c, Vec::new())).collect();
        let mut table = Vec::new();
        let mut touches = vec![Vec::new(); tanks.len()];
        for t in 0..tanks.len() {
            let own = tanks.own(t);
            let mut seen: Vec<u32> = own.iter().flat_map(|&i| [i / w as u32, h as u32 + i % w as u32]).collect();
            seen.sort_unstable();
            seen.dedup();
            for &line in &seen {
                let at = table.len() as u32;
                for k in 0..=tanks.height(t) {
                    let n = own[..tanks.filled(t, k)]
                        .iter()
                        .filter(|&&i| {
                            let i = i as usize;
                            line as usize == if (line as usize) < h { i / w } else { h + i % w }
                        })
                        .count();
                    table.push(n as u32);
                }
                lines[line as usize].1.push(Entry { tank: t as u32, at });
            }
            touches[t] = seen;
        }
        Solver { lines, table, touches }
    }

    /// Narrow the ranges until no line can narrow them further. False if
    /// some line cannot reach its number.
    fn propagate(&self, range: &mut Ranges, mut queue: Vec<u32>) -> bool {
        let mut queued = vec![false; self.lines.len()];
        for &l in &queue {
            queued[l as usize] = true;
        }
        let (mut before, mut after) = (Vec::new(), Vec::new());
        while let Some(l) = queue.pop() {
            queued[l as usize] = false;
            let (want, entries) = &self.lines[l as usize];
            let want = *want;
            let mask = u128::MAX >> (127 - want);
            // Sums the entries before (and after) each one can make.
            let step = |sums: u128, e: &Entry, range: &Ranges| {
                let (lo, hi) = range[e.tank as usize];
                let (mut out, mut last) = (0u128, u32::MAX);
                for k in lo..=hi {
                    let n = self.table[(e.at + k) as usize];
                    if n != last && n <= want {
                        out |= sums << n;
                        last = n;
                    }
                }
                out & mask
            };
            before.clear();
            before.push(1u128);
            for e in entries {
                before.push(step(before[before.len() - 1], e, range));
            }
            if before[entries.len()] >> want & 1 == 0 {
                return false;
            }
            after.clear();
            after.push(1u128);
            for e in entries.iter().rev() {
                after.push(step(after[after.len() - 1], e, range));
            }
            for (j, e) in entries.iter().enumerate() {
                let t = e.tank as usize;
                let (lo, hi) = range[t];
                if lo == hi {
                    continue;
                }
                let rest = after[entries.len() - 1 - j];
                let fits = |k: u32| {
                    let n = self.table[(e.at + k) as usize];
                    // Bit s of `before` pairs with bit `want - n - s` of `rest`.
                    n <= want && before[j] & (rest.reverse_bits() >> (127 - (want - n))) != 0
                };
                // Against the sums of this pass, which only over-estimate.
                let Some(new_lo) = (lo..=hi).find(|&k| fits(k)) else { return false };
                let new_hi = (new_lo..=hi).rev().find(|&k| fits(k)).unwrap_or(new_lo);
                if (new_lo, new_hi) != (lo, hi) {
                    range[t] = (new_lo, new_hi);
                    for &other in &self.touches[t] {
                        if !queued[other as usize] {
                            queued[other as usize] = true;
                            queue.push(other);
                        }
                    }
                }
            }
        }
        true
    }

    /// Solutions found, up to two, within `limit` search nodes; `None` if the
    /// limit was hit first.
    fn count(&self, root: Ranges, limit: usize) -> Option<usize> {
        let mut stack = vec![root];
        let (mut found, mut nodes) = (0, 0);
        while let Some(range) = stack.pop() {
            let open = (0..range.len()).filter(|&t| range[t].0 < range[t].1).min_by_key(|&t| range[t].1 - range[t].0);
            let Some(t) = open else {
                found += 1;
                if found == 2 {
                    break;
                }
                continue;
            };
            for k in range[t].0..=range[t].1 {
                nodes += 1;
                if nodes > limit {
                    return None;
                }
                let mut next = range.clone();
                next[t] = (k, k);
                if self.propagate(&mut next, self.touches[t].clone()) {
                    stack.push(next);
                }
            }
        }
        Some(found)
    }
}

/// How far a board is from a proven unique answer: 0 when proven, otherwise
/// the number of cells left undecided by deduction, and one such cell.
fn judge(board: &Board, rng: &mut Rng) -> (usize, usize) {
    let (w, h) = (board.w, board.h);
    let (tanks, levels) = board.tanks();
    let solver = Solver::new(w, h, &tanks, &levels);
    let mut range: Ranges = (0..tanks.len()).map(|t| (0, tanks.height(t) as u32)).collect();
    let sound = solver.propagate(&mut range, (0..(w + h) as u32).collect());
    debug_assert!(sound, "the solver rejected the generated answer");
    let mut open = Vec::new();
    for (t, &(lo, hi)) in range.iter().enumerate() {
        let own = tanks.own(t);
        open.extend_from_slice(&own[tanks.filled(t, lo as usize)..tanks.filled(t, hi as usize)]);
    }
    if open.is_empty() || solver.count(range, NODE_LIMIT) == Some(1) {
        (0, 0)
    } else {
        (open.len(), open[rng.below(open.len())] as usize)
    }
}

fn unique_board(w: usize, h: usize, restarts: usize, rng: &mut Rng) -> Option<Board> {
    for _ in 0..restarts {
        let mut board = Board::random(w, h, rng);
        let (mut score, mut cell) = judge(&board, rng);
        for _ in 0..REPAIRS {
            if score == 0 {
                break;
            }
            let mut next = board.clone();
            next.redraw(cell, rng);
            if next.tanks().1.iter().all(|&k| k == 0) {
                continue;
            }
            let (s, c) = judge(&next, rng);
            // A slightly worse board now and then gets out of dead ends.
            if s <= score || rng.below(40) == 0 {
                (board, score, cell) = (next, s, c);
            }
        }
        if score == 0 {
            return Some(board);
        }
    }
    None
}

/// Tanks and levels with exactly one solution, at any size.
fn unique_answer(w: usize, h: usize, rng: &mut Rng) -> (Tanks, Vec<u32>) {
    let found = if proves(w, h) { unique_board(w, h, UNIQUE_RESTARTS, rng) } else { None };
    if let Some(board) = found {
        return board.tanks();
    }
    let (tanks, _) = Board::random(w, h, rng).tanks();
    let levels = peel(w, h, &tanks, rng);
    (tanks, levels)
}

/// Levels, not all zero, that the row and column numbers alone decide. Each
/// line in turn, in a random order, is given the fewest or the most cells it
/// can hold with the ranges left by the lines before it, whichever is nearer
/// half of it. Only one choice of levels within the ranges has that number.
fn peel(w: usize, h: usize, tanks: &Tanks, rng: &mut Rng) -> Vec<u32> {
    let mut order: Vec<usize> = (0..w + h).collect();
    loop {
        rng.shuffle(&mut order);
        let mut lo = vec![0u32; tanks.len()];
        let mut hi: Vec<u32> = (0..tanks.len()).map(|t| tanks.height(t) as u32).collect();
        for &line in &order {
            let (from, step, n) = if line < h { (line * w, 1, w) } else { (line - h, w, h) };
            // Each cell's tank and its row within the tank, from the bottom.
            let cells = || {
                (0..n).map(|k| {
                    let i = from + k * step;
                    let t = tanks.of[i] as usize;
                    (t, tanks.bottom[t] - (i / w) as u32)
                })
            };
            work::tick(n);
            let (mut least, mut most) = (0, 0);
            for (t, d) in cells() {
                least += (d < lo[t]) as usize;
                most += (d < hi[t]) as usize;
            }
            let (a, b) = ((2 * least).abs_diff(n), (2 * most).abs_diff(n));
            let fill = b < a || (b == a && rng.below(2) == 0);
            for (t, d) in cells() {
                if d >= lo[t] && d < hi[t] {
                    if fill {
                        lo[t] = d + 1;
                    } else {
                        hi[t] = d;
                    }
                }
            }
        }
        debug_assert_eq!(lo, hi);
        if lo.iter().any(|&k| k > 0) {
            return lo;
        }
    }
}

struct Tank {
    /// Far-out tone of each tank, 0 to 2, unlike its neighbours' where three are enough.
    tone: Vec<u8>,
    w: usize,
    h: usize,
    tanks: Tanks,
    sol: Vec<u32>,
    /// Water level of each tank.
    level: Vec<u32>,
    /// Rows of each tank, from the bottom, not marked as surely empty.
    cap: Vec<u32>,
    water: Vec<bool>,
    want_rows: Vec<u32>,
    want_cols: Vec<u32>,
    rows: Vec<u32>,
    cols: Vec<u32>,
    /// Lines holding their number.
    rows_met: usize,
    cols_met: usize,
    /// The button held and whether it adds (water, a mark) or takes away.
    stroke: Option<(Button, bool)>,
}

enum Move {
    Set { tank: u32, level: u32, cap: u32 },
    All(Vec<u32>, Vec<u32>),
}

/// How a row's or column's water stands against its number; the later, the more
/// it wants a look, so a bar that stands for several shows the greatest.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Fill {
    Done,
    Open,
    Over,
}

fn state(have: u32, want: u32) -> Fill {
    match have.cmp(&want) {
        std::cmp::Ordering::Less => Fill::Open,
        std::cmp::Ordering::Equal => Fill::Done,
        std::cmp::Ordering::Greater => Fill::Over,
    }
}

/// The colour `percent` of the way from `a` to `b`.
fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let part = |shift: u32| ((a >> shift & 255) * (100 - percent) + (b >> shift & 255) * percent) / 100;
    part(16) << 16 | part(8) << 8 | part(0)
}

/// Far-out colours: the three tones of untouched tanks, then a marked cell.
fn far_tones(t: &Theme) -> [u32; 4] {
    [0, 17, 34, 75].map(|percent| mix(t.cell, t.ink, percent))
}

/// Gives each tank in turn the first of three tones no earlier neighbour has.
fn tones(w: usize, h: usize, tanks: &Tanks) -> Vec<u8> {
    let mut tone: Vec<u8> = Vec::with_capacity(tanks.len());
    for t in 0..tanks.len() {
        let mut used = 0u32;
        for &i in tanks.own(t) {
            for j in neighbours(w, h, i as usize) {
                let other = tanks.of[j] as usize;
                if other < t {
                    used |= 1 << tone[other];
                }
            }
        }
        let free = used.trailing_ones();
        tone.push(if free < 3 { free as u8 } else { (t % 3) as u8 });
    }
    tone
}

impl Tank {
    fn new(w: usize, h: usize, tanks: Tanks, sol: Vec<u32>) -> Tank {
        let (want_rows, want_cols) = tanks.counts(w, h, &sol);
        let n = tanks.len();
        Tank {
            tone: tones(w, h, &tanks),
            w,
            h,
            sol,
            level: vec![0; n],
            cap: (0..n).map(|t| tanks.height(t) as u32).collect(),
            water: vec![false; w * h],
            rows: vec![0; h],
            cols: vec![0; w],
            rows_met: want_rows.iter().filter(|&&c| c == 0).count(),
            cols_met: want_cols.iter().filter(|&&c| c == 0).count(),
            want_rows,
            want_cols,
            tanks,
            stroke: None,
        }
    }

    /// Width of the column of row numbers and height of the row of column numbers.
    fn margins(&self) -> (f32, f32) {
        (if self.w > 99 { 1.6 } else { 1.0 }, 1.0)
    }

    fn pour(&mut self, t: usize, level: u32) {
        let old = self.tanks.filled(t, self.level[t] as usize);
        let new = self.tanks.filled(t, level as usize);
        let add = new > old;
        for &i in &self.tanks.cells[self.tanks.start[t] as usize..][old.min(new)..old.max(new)] {
            let (x, y) = (i as usize % self.w, i as usize / self.w);
            self.water[i as usize] = add;
            for (count, want, met) in [
                (&mut self.rows[y], self.want_rows[y], &mut self.rows_met),
                (&mut self.cols[x], self.want_cols[x], &mut self.cols_met),
            ] {
                *met -= (*count == want) as usize;
                *count = if add { *count + 1 } else { *count - 1 };
                *met += (*count == want) as usize;
            }
        }
        self.level[t] = level;
    }

    /// The tank under a point and the height of that row within it.
    fn hit(&self, x: f32, y: f32) -> Option<(usize, u32)> {
        let (mx, my) = self.margins();
        let i = cell_at(x - mx, y - my, self.w, self.h)?;
        let t = self.tanks.of[i] as usize;
        Some((t, self.tanks.bottom[t] - (i / self.w) as u32))
    }

    fn act(&self, x: f32, y: f32) -> Act<Move> {
        let (Some((button, add)), Some((t, d))) = (self.stroke, self.hit(x, y)) else { return Act::None };
        let full = self.tanks.height(t) as u32;
        let (level, cap) = (self.level[t], self.cap[t]);
        let (new_level, new_cap) = match (button, add) {
            (Button::Left, true) => (d + 1, if d < cap { cap } else { full }),
            (Button::Left, false) => (level.min(d), cap),
            (_, true) => (level.min(d), cap.min(d)),
            (_, false) => (level, full),
        };
        if (new_level, new_cap) == (level, cap) {
            return Act::None;
        }
        Act::Move(Move::Set { tank: t as u32, level: new_level, cap: new_cap })
    }
}

/// Calls `bar(start, length, state)` for the lines `from..to` of `n`, sampled
/// `s` together, joining neighbouring samples that stand alike.
fn bars(from: usize, to: usize, n: usize, s: usize, have: &[u32], want: &[u32], mut bar: impl FnMut(f32, f32, Fill)) {
    let worst = |a: usize| (a..(a + s).min(n)).map(|i| state(have[i], want[i])).max().unwrap_or(Fill::Done);
    let mut a = from;
    while a < to {
        let (start, fill) = (a, worst(a));
        a += s;
        while a < to && worst(a) == fill {
            a += s;
        }
        bar(start as f32, (a.min(n) - start) as f32, fill);
    }
}

impl Rules for Tank {
    type Move = Move;

    fn size(&self) -> (f32, f32) {
        let (mx, my) = self.margins();
        (self.w as f32 + mx, self.h as f32 + my)
    }

    fn label(&self, mv: &Move) -> Option<String> {
        let Move::Set { tank, level, cap } = *mv else { return None };
        let t = tank as usize;
        let (&old, &old_cap) = (self.level.get(t)?, self.cap.get(t)?);
        // The row `k` rows up from the tank's bottom (1 is the bottom row), named
        // by the tank's leftmost cell there.
        let (what, k) = if level > old {
            ("fill to", level)
        } else if level < old {
            if level == 0 { ("drain", 1) } else { ("drain to", level) }
        } else if cap < old_cap {
            ("dry from", cap + 1)
        } else if cap > old_cap {
            ("unmark", old_cap + 1)
        } else {
            return None;
        };
        let y = self.tanks.bottom[t].checked_sub(k.checked_sub(1)?)? as usize;
        let cells = &self.tanks.cells[self.tanks.start[t] as usize..self.tanks.start[t + 1] as usize];
        let x = cells.iter().map(|&i| i as usize).find(|&i| i / self.w == y)? % self.w;
        Some(format!("{what} r{}c{}", y + 1, x + 1))
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        match *input {
            Input::Down { x, y, button } => {
                self.stroke = None;
                let Some((t, d)) = self.hit(x, y) else { return Act::None };
                let add = match button {
                    Button::Left => self.level[t] != d + 1,
                    Button::Right => self.cap[t] != d,
                    Button::Middle => return Act::None,
                };
                self.stroke = Some((button, add));
                self.act(x, y)
            }
            Input::Drag { x, y, .. } => self.act(x, y),
            Input::Up { .. } => {
                self.stroke = None;
                Act::None
            }
            Input::Key(_) => Act::None,
        }
    }

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Set { tank, level, cap } => {
                let t = tank as usize;
                let inverse = Move::Set { tank, level: self.level[t], cap: self.cap[t] };
                self.pour(t, level);
                self.cap[t] = cap;
                inverse
            }
            Move::All(level, cap) => {
                let inverse = Move::All(self.level.clone(), std::mem::replace(&mut self.cap, cap));
                for (t, k) in level.into_iter().enumerate() {
                    self.pour(t, k);
                }
                inverse
            }
        }
    }

    fn solved(&self) -> bool {
        self.rows_met == self.h && self.cols_met == self.w
    }

    fn solve_move(&self) -> Move {
        let cap = (0..self.tanks.len()).map(|t| self.tanks.height(t) as u32).collect();
        Move::All(self.sol.clone(), cap)
    }

    fn solve_steps(&self) -> Option<Vec<Move>> {
        crate::game::cell_steps(
            &self.level,
            |i, _| self.sol[i],
            |t, level| Move::Set { tank: t as u32, level, cap: self.cap[t].max(level) },
        )
    }

    fn status(&self) -> String {
        format!("Rows {} of {}, columns {} of {} match.", self.rows_met, self.h, self.cols_met, self.w)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (mx, my) = self.margins();
        let inner = View { x0: v.x0 - mx, y0: v.y0 - my, x1: v.x1 - mx, y1: v.y1 - my, scale: v.scale };
        let (x0, y0, x1, y1, s) = inner.cells(w, h);
        let px = |x: usize| mx + x as f32;
        let py = |y: usize| my + y as f32;
        // Too small for tank borders: dry cells show their tank as one of three
        // tones, and a mark as a fourth.
        let far = far_tones(t);
        let flat = s > 1 || v.scale < 4.0;
        let fill = |i: usize| {
            if self.water[i] {
                return WATER;
            }
            if !flat {
                return t.cell;
            }
            let tank = self.tanks.of[i] as usize;
            if self.tanks.bottom[tank] - (i / w) as u32 >= self.cap[tank] {
                far[3]
            } else {
                far[self.tone[tank] as usize]
            }
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let colour = fill(y * w + x);
                let start = x;
                x += s;
                while x < x1 && fill(y * w + x) == colour {
                    x += s;
                }
                c.rect(px(start), py(y), (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s == 1 && v.scale >= 6.0 {
            for x in x0.max(1)..x1 {
                c.line(px(x), py(y0), px(x), py(y1), 0.0, t.grid);
            }
            for y in y0.max(1)..y1 {
                c.line(px(x0), py(y), px(x1), py(y), 0.0, t.grid);
            }
        }
        if !flat {
            let of = &self.tanks.of;
            // Tank borders, merged into runs.
            let mut runs = |lines: std::ops::Range<usize>, from: usize, to: usize, across: bool| {
                for a in lines {
                    let border = |b: usize| {
                        if across { of[(a - 1) * w + b] != of[a * w + b] } else { of[b * w + a - 1] != of[b * w + a] }
                    };
                    let mut b = from;
                    while b < to {
                        if !border(b) {
                            b += 1;
                            continue;
                        }
                        let start = b;
                        while b < to && border(b) {
                            b += 1;
                        }
                        let (lo, hi) = (start as f32 - 0.05, b as f32 + 0.05);
                        if across {
                            c.line(mx + lo, py(a), mx + hi, py(a), 0.1, t.grid_bold);
                        } else {
                            c.line(px(a), my + lo, px(a), my + hi, 0.1, t.grid_bold);
                        }
                    }
                }
            };
            runs(y0.max(1)..y1, x0, x1, true);
            runs(x0.max(1)..x1, y0, y1, false);
        }
        if s == 1 && v.scale >= 8.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let tank = self.tanks.of[y * w + x] as usize;
                    if self.tanks.bottom[tank] - y as u32 >= self.cap[tank] {
                        c.disc(px(x) + 0.5, py(y) + 0.5, 0.1, t.ink_soft);
                    }
                }
            }
        }
        // The frame.
        let (right, low) = (px(w), py(h));
        c.line(mx - 0.05, my, right + 0.05, my, 0.1, t.grid_bold);
        c.line(mx - 0.05, low, right + 0.05, low, 0.1, t.grid_bold);
        c.line(mx, my - 0.05, mx, low + 0.05, 0.1, t.grid_bold);
        c.line(right, my - 0.05, right, low + 0.05, 0.1, t.grid_bold);
        if s == 1 && v.scale >= 9.0 {
            let colour = |have: u32, want: u32| match state(have, want) {
                Fill::Open => t.ink,
                Fill::Done => t.ink_soft,
                Fill::Over => t.err,
            };
            // Smaller text for numbers of three or four digits.
            let size = |n: u32, room: f32| (room / (0.62 * (n.max(1).ilog10() + 1) as f32)).min(0.6);
            for y in y0..y1 {
                let n = self.want_rows[y];
                c.num(mx * 0.5, py(y) + 0.5, size(n, mx * 0.9), colour(self.rows[y], n), n as u64);
            }
            for x in x0..x1 {
                let n = self.want_cols[x];
                c.num(px(x) + 0.5, my * 0.5, size(n, 0.9), colour(self.cols[x], n), n as u64);
            }
        } else {
            // Too small for numbers: a bar per row and column says how it stands.
            let colour = |fill: Fill| match fill {
                Fill::Done => t.good,
                Fill::Open => t.ink_soft,
                Fill::Over => t.err,
            };
            bars(y0, y1, h, s, &self.rows, &self.want_rows, |at, len, fill| {
                c.rect(0.0, my + at, mx * 0.85, len, colour(fill));
            });
            bars(x0, x1, w, s, &self.cols, &self.want_cols, |at, len, fill| {
                c.rect(mx + at, 0.0, len, my * 0.85, colour(fill));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Puzzled {
        w: usize,
        h: usize,
        of: Vec<u32>,
        sol: Vec<u32>,
        desc: Vec<u8>,
    }

    fn make(w: usize, h: usize, seed: &str) -> Puzzled {
        make_with(&format!("w={w},h={h}"), seed)
    }

    fn make_with(params: &str, seed: &str) -> Puzzled {
        let desc = crate::generate("aquarium", params, seed).unwrap();
        let mut r = Reader::new(&desc);
        let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
        assert!(params.starts_with(&format!("w={w},h={h}")));
        let n = r.var().unwrap() as usize;
        let mut of = Vec::new();
        while of.len() < w * h {
            let id = r.var().unwrap() as u32;
            let run = r.var().unwrap() as usize;
            of.resize(of.len() + run, id);
        }
        let sol = (0..n).map(|_| r.var().unwrap() as u32).collect();
        Puzzled { w, h, of, sol, desc }
    }

    /// Rows and columns for the levels, computed from the rules alone.
    fn count(p: &Puzzled, levels: &[u32]) -> Vec<u32> {
        let mut bottom = vec![0; levels.len()];
        for (i, &t) in p.of.iter().enumerate() {
            bottom[t as usize] = i / p.w;
        }
        let mut out = vec![0; p.h + p.w];
        for (i, &t) in p.of.iter().enumerate() {
            if ((bottom[t as usize] - i / p.w) as u32) < levels[t as usize] {
                out[i / p.w] += 1;
                out[p.h + i % p.w] += 1;
            }
        }
        out
    }

    /// Solutions by trying every combination of levels.
    fn brute(p: &Puzzled) -> usize {
        let heights: Vec<u32> = (0..p.sol.len())
            .map(|t| {
                let rows: Vec<usize> = (0..p.of.len()).filter(|&i| p.of[i] as usize == t).map(|i| i / p.w).collect();
                (rows.iter().max().unwrap() - rows.iter().min().unwrap()) as u32 + 1
            })
            .collect();
        let want = count(p, &p.sol);
        let mut levels = vec![0; heights.len()];
        let mut found = 0;
        loop {
            found += (count(p, &levels) == want) as usize;
            let Some(t) = (0..levels.len()).find(|&t| levels[t] < heights[t]) else { return found };
            levels[t] += 1;
            levels[..t].fill(0);
        }
    }

    #[test]
    fn tanks_are_connected_and_of_modest_size() {
        for (w, h) in [(3, 3), (6, 6), (15, 15), (3, 40), (100, 70)] {
            let p = make(w, h, "shape");
            assert!(connected(w, h, &p.of, p.sol.len()), "{w}x{h}");
            let mut size = vec![0; p.sol.len()];
            for &t in &p.of {
                size[t as usize] += 1;
            }
            assert!(size.iter().all(|&s| (2..=20).contains(&s)), "{w}x{h}: {size:?}");
            assert!(p.sol.iter().any(|&k| k > 0), "{w}x{h}: all empty");
        }
    }

    #[test]
    fn small_boards_have_one_solution() {
        for (w, h) in [(3, 3), (4, 4), (5, 5), (6, 6), (8, 4)] {
            for seed in 0..8 {
                let p = make(w, h, &format!("b{seed}"));
                assert_eq!(brute(&p), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    fn click(game: &mut dyn Game, x: f32, y: f32, button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn clicking_the_solution_wins() {
        for (w, h) in [(5, 5), (10, 10), (20, 20), (120, 9)] {
            let p = make(w, h, "click");
            let mut game = crate::load("aquarium", &p.desc).unwrap();
            let mx = if w > 99 { 1.6 } else { 1.0 };
            for (t, &k) in p.sol.iter().enumerate() {
                assert!(!game.solved());
                if k == 0 {
                    continue;
                }
                // A cell in the topmost row that is to be filled.
                let bottom = (0..w * h).rev().find(|&i| p.of[i] as usize == t).unwrap() / w;
                let row = bottom + 1 - k as usize;
                let i = (row * w..(row + 1) * w).find(|&i| p.of[i] as usize == t).unwrap();
                click(&mut *game, mx + (i % w) as f32 + 0.5, 1.5 + row as f32, Button::Left);
                if game.solved() {
                    break;
                }
            }
            assert!(game.solved(), "{w}x{h}: {}", game.status());
            assert_eq!(game.status(), format!("Rows {h} of {h}, columns {w} of {w} match."));
        }
    }

    #[test]
    fn clicks_fill_lower_and_mark() {
        // One tank covering a 3x3 board, filled two rows deep in the answer.
        let tanks = Tanks::build(3, 3, vec![0; 9], 1);
        let mut g = Tank::new(3, 3, tanks, vec![2]);
        let press = |g: &mut Tank, y: f32, button: Button| {
            if let Act::Move(mv) = g.input(&Input::Down { x: 1.5, y, button }) {
                g.apply(mv);
            }
            g.input(&Input::Up { x: 1.5, y, button });
            (g.level[0], g.cap[0])
        };
        assert_eq!(press(&mut g, 1.5, Button::Left), (3, 3)); // top row
        assert_eq!(press(&mut g, 1.5, Button::Left), (2, 3)); // again: one lower
        assert!(g.solved());
        assert_eq!(press(&mut g, 2.5, Button::Right), (1, 1)); // marks the middle row up
        assert_eq!(press(&mut g, 2.5, Button::Right), (1, 3)); // removes the mark
        assert_eq!(press(&mut g, 3.5, Button::Right), (0, 0));
        assert_eq!(press(&mut g, 2.5, Button::Left), (2, 3)); // water removes the mark
    }

    #[test]
    fn huge_boards_generate_and_load() {
        let start = std::time::Instant::now();
        let p = make(1000, 700, "huge");
        let mut game = crate::load("aquarium", &p.desc).unwrap();
        assert!(game.solve() && game.solved() && game.undo());
        println!("1000x700: {:?}", start.elapsed());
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
    fn a_far_view_shows_tanks_water_and_marks() {
        let p = make(1000, 700, "far");
        let tanks = Tanks::build(p.w, p.h, p.of.clone(), p.sol.len());
        let mut g = Tank::new(p.w, p.h, tanks, p.sol.clone());
        let t = Theme::LIGHT;
        let seen = far(&|v, c| g.draw(v, &t, c), g.size());
        let far_of = far_tones(&t);
        assert!(far_of[..3].iter().all(|col| seen.contains(col)) && !seen.contains(&WATER));
        assert!(seen.contains(&t.ink_soft) && !seen.contains(&t.err));
        for (n, &k) in p.sol.iter().enumerate() {
            g.pour(n, k);
            g.cap[n] = k;
        }
        let seen = far(&|v, c| g.draw(v, &t, c), g.size());
        assert!([WATER, far_of[3], t.good].iter().all(|col| seen.contains(col)));
        assert!(!seen.contains(&t.err));
    }

    #[test]
    fn far_bars_show_the_worst_of_the_rows_they_stand_for() {
        let (have, want) = ([1, 1, 1, 1, 0, 3, 2], [1, 1, 1, 1, 2, 2, 2]);
        let seen = |from, s| {
            let mut got = Vec::new();
            bars(from, 7, 7, s, &have, &want, |at, len, fill| got.push((at as usize, len as usize, fill)));
            got
        };
        use Fill::*;
        assert_eq!(seen(0, 1), [(0, 4, Done), (4, 1, Open), (5, 1, Over), (6, 1, Done)]);
        assert_eq!(seen(0, 3), [(0, 3, Done), (3, 3, Over), (6, 1, Done)]);
        assert_eq!(seen(4, 2), [(4, 2, Over), (6, 1, Done)]);
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in [
            ("", "s1", 0xC112_2054u32),
            ("w=3,h=3", "s2", 0x3C10_4806),
            ("w=10,h=10", "s3", 0x3128_4CC5),
            ("w=20,h=20", "s4", 0x8AEA_423F),
            ("w=100,h=4", "s5", 0xFC2F_B46D),
            ("w=21,h=20", "s6", 0xD446_D9A4),
            ("w=101,h=3", "s7", 0x1066_D3E8),
            ("w=100,h=70", "s8", 0x72E1_29D3),
            ("w=1000,h=700", "s9", 0xB3BF_D5DC),
        ] {
            let hash = |params: &str| {
                let d = crate::generate("aquarium", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            let off = if params.is_empty() { "unique=off".into() } else { format!("{params},unique=off") };
            assert_eq!(hash(&off), before, "{params}");
        }
    }

    /// The line rule written again for the test: a row or column whose number
    /// is the fewest (or most) it can hold puts every tank in it at its
    /// fewest (or most). True if that alone settles every tank.
    fn lines_settle(p: &Puzzled) -> bool {
        let n = p.sol.len();
        let mut bottom = vec![0; n];
        let mut height = vec![0; n];
        for (i, &t) in p.of.iter().enumerate() {
            bottom[t as usize] = i / p.w;
        }
        for (i, &t) in p.of.iter().enumerate() {
            height[t as usize] = height[t as usize].max((bottom[t as usize] - i / p.w) as u32 + 1);
        }
        let want = count(p, &p.sol);
        let mut lines = vec![Vec::new(); p.h + p.w];
        for (i, &t) in p.of.iter().enumerate() {
            let cell = (t as usize, (bottom[t as usize] - i / p.w) as u32);
            lines[i / p.w].push(cell);
            lines[p.h + i % p.w].push(cell);
        }
        let (mut lo, mut hi) = (vec![0; n], height);
        let mut changed = true;
        while changed {
            changed = false;
            for (line, &want) in lines.iter().zip(&want) {
                let least = line.iter().filter(|&&(t, d)| d < lo[t]).count() as u32;
                let most = line.iter().filter(|&&(t, d)| d < hi[t]).count() as u32;
                if least == most || (want != least && want != most) {
                    continue;
                }
                for &(t, d) in line {
                    if d >= lo[t] && d < hi[t] {
                        if want == most {
                            lo[t] = d + 1;
                        } else {
                            hi[t] = d;
                        }
                        changed = true;
                    }
                }
            }
        }
        lo == hi && lo == p.sol
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        for (w, h) in [(3, 3), (4, 4), (5, 5), (6, 5), (10, 3), (3, 10)] {
            for n in 0..12 {
                let seed = format!("u{n}");
                let p = make_with(&format!("w={w},h={h},unique=on"), &seed);
                assert_eq!(brute(&p), 1, "{w}x{h} {seed}");
                // The same sizes made the way large boards are.
                let mut rng = Rng::new(n);
                let (tanks, _) = Board::random(w, h, &mut rng).tanks();
                let sol = peel(w, h, &tanks, &mut rng);
                let p = Puzzled { w, h, of: tanks.of, sol, desc: Vec::new() };
                assert_eq!(brute(&p), 1, "peeled {w}x{h} {seed}");
                assert!(lines_settle(&p), "peeled {w}x{h} {seed}");
            }
        }
    }

    #[test]
    fn a_large_unique_board_is_settled_line_by_line() {
        for (w, h) in [(21, 20), (101, 3), (3, 2000), (30, 20), (100, 70), (1000, 700)] {
            let (p, done) = work::counted(|| make_with(&format!("w={w},h={h},unique=on"), "large"));
            work::within(done, 3, w * h);
            assert!(connected(w, h, &p.of, p.sol.len()), "{w}x{h}");
            assert!(p.sol.iter().any(|&k| k > 0), "{w}x{h}: all empty");
            assert!(lines_settle(&p), "{w}x{h}");
            assert!(crate::load("aquarium", &p.desc).is_ok());
        }
    }
}
