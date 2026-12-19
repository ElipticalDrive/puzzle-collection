//! Spiral Galaxies: divide the grid along cell edges into regions, each
//! holding exactly one dot at its centre of symmetry (the region maps onto
//! itself under a half turn about its dot).
//!
//! Coordinates of dots are doubled: a dot at `(dx, dy)` sits at world point
//! `(dx / 2, dy / 2)`, so cell centres are odd/odd, edge midpoints odd/even
//! and corners even/even. The half turn about a dot takes cell `(x, y)` to
//! `(dx - 1 - x, dy - 1 - y)`.
//!
//! Generation:
//! 1. Seed dots at random positions whose minimal region (the 1, 2 or 4
//!    cells touching the dot) is free, then grow: pick a random cell on a
//!    region's frontier and add a free neighbour together with its mirror
//!    image. Leftover cells get new dots, grown the same way.
//! 2. Up to [`SOLVE_LIMIT`] cells, a solver proves the division unique: each
//!    cell keeps the set of dots that could own it; a dot is dropped from a
//!    cell whose mirror image lacks it or which is cut off from the dot, and
//!    a cell left with one dot decides its mirror image. Hard puzzles add a
//!    bounded search (assume a dot, propagate, drop it on a contradiction).
//!    Regions holding undecided cells are split into smaller ones and the
//!    solver runs again, until everything is decided.
//! 3. Above the limit any valid division wins.
//!
//! Play: the player draws walls on edges. A region closed by walls that holds
//! one dot, is symmetric about it and has no wall inside is shaded as
//! complete, whatever the rest of the board looks like. A move floods (with an
//! explicit stack) only the regions beside the toggled edge; a flood gives up
//! at a second dot or beyond [`MAX_GALAXY`] cells (the solution's largest
//! galaxy, if that is bigger). Solved: every cell is in a shaded region.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Galaxies;

const MAX_SIDE: usize = 1000;
/// Up to this many cells the solution is proven unique.
const SOLVE_LIMIT: usize = 2500;
/// Hard puzzles' search: trial assumptions per solver run.
const TRIAL_BUDGET: usize = 3000;
/// One seed attempt per this many cells.
const SEED_DIV: usize = 12;
/// Rounds that split only some of the ambiguous regions before all are split.
const GENTLE_ROUNDS: usize = 30;
const FREE: u32 = u32::MAX;
/// A dot removed during generation.
const DEAD: (u32, u32) = (0, 0);
/// Largest region the merging step makes.
const MAX_MERGE: usize = 40;
const MERGE_PASSES: usize = 6;
/// Regions beyond this many cells are not examined during play.
const MAX_GALAXY: usize = 4096;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
];

impl Puzzle for Galaxies {
    fn id(&self) -> &'static str {
        "galaxies"
    }
    fn name(&self) -> &'static str {
        "Spiral Galaxies"
    }
    fn blurb(&self) -> &'static str {
        "Divide the grid into regions that each hold one dot and look the same when turned half a turn around it."
    }
    fn help(&self) -> &'static str {
        "Click an edge between two cells to draw or erase a wall; drag along edges to draw several. Every region \
         the walls enclose must hold exactly one dot and map onto itself when turned half a turn around that \
         dot. Once no wall end is left loose, finished regions are tinted. Boards of up to 2500 cells (50x50) \
         have exactly one solution, found by reasoning (hard ones may need a case tried ahead); larger boards \
         accept any valid division. Keys: the arrows move a frame, Enter draws or erases the wall on the right of its \
         cell, X the one below it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5 easy", "w=5,h=5,diff=easy"),
            ("7x7 easy", "w=7,h=7,diff=easy"),
            ("7x7 hard", "w=7,h=7,diff=hard"),
            ("10x10 easy", "w=10,h=10,diff=easy"),
            ("10x10 hard", "w=10,h=10,diff=hard"),
            ("15x15 hard", "w=15,h=15,diff=hard"),
            ("25x20 hard", "w=25,h=20,diff=hard"),
            ("100x70", "w=100,h=70,diff=easy"),
            ("500x350", "w=500,h=350,diff=easy"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let g = make(w, h, p.get("diff") == 1, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(g.dots.len() as u64);
        for &(dx, dy) in &g.dots {
            out.var(dx as u64);
            out.var(dy as u64);
        }
        // Region ids, run-length encoded in row-major order.
        let mut i = 0;
        while i < g.owner.len() {
            let mut j = i + 1;
            while j < g.owner.len() && g.owner[j] == g.owner[i] {
                j += 1;
            }
            out.var(g.owner[i] as u64);
            out.var((j - i) as u64);
            i = j;
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(decode(desc)?))
    }
}

fn decode(desc: &[u8]) -> Result<GalaxiesGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let n = w * h;
    let nd = r.range(2, n)?;
    let mut dots = Vec::with_capacity(nd);
    for _ in 0..nd {
        let dx = r.range(1, 2 * w - 1)? as u32;
        let dy = r.range(1, 2 * h - 1)? as u32;
        dots.push((dx, dy));
    }
    if dots.windows(2).any(|p| (p[0].1, p[0].0) >= (p[1].1, p[1].0)) {
        return Err(corrupt());
    }
    let mut owner = Vec::with_capacity(n);
    while owner.len() < n {
        let id = r.range(0, nd - 1)? as u32;
        let run = r.range(1, n - owner.len())?;
        owner.resize(owner.len() + run, id);
    }
    let b = Board::new(w, h, dots);
    for (d, &p) in b.dots.iter().enumerate() {
        if core(p).any(|(x, y)| owner[y * w + x] != d as u32) {
            return Err(corrupt());
        }
    }
    let sol = b.walls_of(&owner);
    let mut chk = Check::default();
    if !chk.run(&b, &sol) {
        return Err(corrupt());
    }
    let mut size = vec![0usize; nd];
    for &o in &owner {
        size[o as usize] += 1;
    }
    let limit = size.into_iter().fold(MAX_GALAXY, usize::max);
    Ok(GalaxiesGame {
        walls: vec![0; b.edges()],
        shaded: vec![false; n],
        seen: vec![0; n],
        stamp: 0,
        region: Vec::new(),
        stack: Vec::new(),
        complete: 0,
        covered: 0,
        limit,
        b,
        sol,
        cursor: Cursor::new(w, h),
        stroke: None,
    })
}

/// The cells touching a dot: 1, 2 or 4 of them.
fn core((dx, dy): (u32, u32)) -> impl Iterator<Item = (usize, usize)> {
    let (dx, dy) = (dx as usize, dy as usize);
    let xs = (dx - 1) / 2..=dx / 2;
    let ys = (dy - 1) / 2..=dy / 2;
    ys.flat_map(move |y| xs.clone().map(move |x| (x, y)))
}

/// The mirror image of cell `c` under a half turn about dot `p`.
fn mirror(w: usize, h: usize, (dx, dy): (u32, u32), c: usize) -> Option<usize> {
    let (x, y) = (c % w, c / w);
    let mx = (dx as usize).checked_sub(1 + x)?;
    let my = (dy as usize).checked_sub(1 + y)?;
    (mx < w && my < h).then_some(my * w + mx)
}

/// The board's fixed parts: size and dots (sorted by row, then column).
struct Board {
    w: usize,
    h: usize,
    dots: Vec<(u32, u32)>,
    /// `dots[row[dy]..row[dy + 1]]` are the dots in doubled row `dy`.
    row: Vec<u32>,
}

impl Board {
    fn new(w: usize, h: usize, dots: Vec<(u32, u32)>) -> Board {
        let mut row = vec![0u32; 2 * h + 2];
        for &(_, dy) in &dots {
            row[dy as usize + 1] += 1;
        }
        for i in 0..2 * h + 1 {
            row[i + 1] += row[i];
        }
        Board { w, h, dots, row }
    }

    fn row_dots(&self, dy: usize) -> &[(u32, u32)] {
        &self.dots[self.row[dy] as usize..self.row[dy + 1] as usize]
    }

    fn has_dot(&self, dx: usize, dy: usize) -> bool {
        dy <= 2 * self.h && self.row_dots(dy).binary_search_by_key(&(dx as u32), |p| p.0).is_ok()
    }

    /// Vertical edges come first, then horizontal ones.
    fn vedges(&self) -> usize {
        (self.w - 1) * self.h
    }

    fn edges(&self) -> usize {
        self.vedges() + self.w * (self.h - 1)
    }

    fn ve(&self, x: usize, y: usize) -> usize {
        y * (self.w - 1) + x
    }

    fn he(&self, x: usize, y: usize) -> usize {
        self.vedges() + y * self.w + x
    }

    /// The two cells an edge separates.
    fn cells(&self, e: usize) -> (usize, usize) {
        let w = self.w;
        if e < self.vedges() {
            let (x, y) = (e % (w - 1), e / (w - 1));
            (y * w + x, y * w + x + 1)
        } else {
            let e = e - self.vedges();
            (e, e + w)
        }
    }

    /// The doubled coordinates of an edge's midpoint and its two end vertices.
    fn geometry(&self, e: usize) -> ((usize, usize), usize, usize) {
        let (w, v) = (self.w, self.w + 1);
        if e < self.vedges() {
            let (x, y) = (e % (w - 1), e / (w - 1));
            ((2 * x + 2, 2 * y + 1), y * v + x + 1, (y + 1) * v + x + 1)
        } else {
            let e = e - self.vedges();
            let (x, y) = (e % w, e / w);
            ((2 * x + 1, 2 * y + 2), (y + 1) * v + x, (y + 1) * v + x + 1)
        }
    }

    fn walls_of(&self, owner: &[u32]) -> Vec<u8> {
        (0..self.edges())
            .map(|e| {
                let (a, b) = self.cells(e);
                (owner[a] != owner[b]) as u8
            })
            .collect()
    }
}

/// The full check of a set of walls: regions flooded and judged.
#[derive(Default)]
struct Check {
    comp: Vec<u32>,
    ok: Vec<bool>,
    good: usize,
    stack: Vec<u32>,
}

impl Check {
    /// Returns true when every region is correct (the board is solved).
    fn run(&mut self, b: &Board, walls: &[u8]) -> bool {
        let (w, h) = (b.w, b.h);
        let n = w * h;
        self.comp.clear();
        self.comp.resize(n, FREE);
        self.ok.clear();
        let open = |a: usize, bb: usize| -> bool {
            // Neighbouring cells a < bb; true if no wall between them.
            let e = if bb == a + 1 { b.ve(a % w, a / w) } else { b.he(a % w, a / w) };
            walls[e] == 0
        };
        let mut k = 0u32;
        for s in 0..n {
            if self.comp[s] != FREE {
                continue;
            }
            self.comp[s] = k;
            self.stack.push(s as u32);
            while let Some(c) = self.stack.pop() {
                crate::work::tick(1);
                let c = c as usize;
                let (x, y) = (c % w, c / w);
                let visit = |j: usize, comp: &mut Vec<u32>, stack: &mut Vec<u32>| {
                    if comp[j] == FREE {
                        comp[j] = k;
                        stack.push(j as u32);
                    }
                };
                if x > 0 && open(c - 1, c) {
                    visit(c - 1, &mut self.comp, &mut self.stack);
                }
                if x + 1 < w && open(c, c + 1) {
                    visit(c + 1, &mut self.comp, &mut self.stack);
                }
                if y > 0 && open(c - w, c) {
                    visit(c - w, &mut self.comp, &mut self.stack);
                }
                if y + 1 < h && open(c, c + w) {
                    visit(c + w, &mut self.comp, &mut self.stack);
                }
            }
            k += 1;
        }
        let k = k as usize;
        // Per region: number of dots, the last dot seen, and whether it is broken.
        let mut count = vec![0u32; k];
        let mut dot = vec![0u32; k];
        let mut bad = vec![false; k];
        for (d, &p) in b.dots.iter().enumerate() {
            let mut cells = core(p).map(|(x, y)| self.comp[y * w + x] as usize);
            let first = cells.next().expect("a dot touches a cell");
            count[first] += 1;
            dot[first] = d as u32;
            for other in cells {
                if other != first {
                    bad[first] = true;
                    bad[other] = true;
                }
            }
        }
        for c in 0..n {
            let r = self.comp[c] as usize;
            if count[r] == 1 && !bad[r] {
                let p = b.dots[dot[r] as usize];
                if mirror(w, h, p, c).is_none_or(|m| self.comp[m] as usize != r) {
                    bad[r] = true;
                }
            }
        }
        for (e, &wall) in walls.iter().enumerate() {
            if wall != 0 {
                let (a, bb) = b.cells(e);
                if self.comp[a] == self.comp[bb] {
                    bad[self.comp[a] as usize] = true;
                }
            }
        }
        self.ok.extend((0..k).map(|r| count[r] == 1 && !bad[r]));
        self.good = self.ok.iter().filter(|&&o| o).count();
        self.good == k
    }
}

/// A generated division.
struct Gen {
    dots: Vec<(u32, u32)>,
    owner: Vec<u32>,
    /// Whether the solver proved the division unique (read by the tests).
    #[cfg_attr(not(test), allow(dead_code))]
    proven: bool,
}

/// Generate a division of a `w`×`h` grid, proven unique up to [`SOLVE_LIMIT`].
fn make(w: usize, h: usize, hard: bool, rng: &mut Rng) -> Gen {
    let n = w * h;
    let mut owner = vec![FREE; n];
    let mut dots: Vec<(u32, u32)> = Vec::new();
    let all: Vec<u32> = (0..n as u32).collect();
    fill((w, h), &mut owner, &mut dots, &all, None, true, rng);
    compact(&mut owner, &mut dots);
    let mut proven = false;
    let mut round = 0;
    loop {
        let mut split: Vec<u32> = Vec::new();
        if dots.len() < 2 {
            split.push(0);
        } else if n <= SOLVE_LIMIT {
            let mut s = Solver::new(w, h, &dots);
            let mut ok = s.propagate();
            if ok && s.open > 0 && hard {
                ok = s.search(TRIAL_BUDGET);
            }
            debug_assert!(ok, "the solver contradicted a valid division");
            if s.open == 0 {
                proven = true;
                break;
            }
            let mut amb = vec![false; dots.len()];
            for c in 0..n {
                if s.cnt[c] > 1 {
                    amb[owner[c] as usize] = true;
                }
            }
            split = (0..dots.len() as u32).filter(|&r| amb[r as usize]).collect();
            if round < GENTLE_ROUNDS {
                rng.shuffle(&mut split);
                split.truncate(split.len().div_ceil(2));
            }
        } else {
            break;
        }
        round += 1;
        // Bucket the cells of the regions to split.
        let mut pick = vec![false; dots.len()];
        for &r in &split {
            pick[r as usize] = true;
        }
        let mut cells: Vec<Vec<u32>> = vec![Vec::new(); dots.len()];
        for c in 0..n {
            if pick[owner[c] as usize] {
                cells[owner[c] as usize].push(c as u32);
            }
        }
        for &r in &split {
            let list = &cells[r as usize];
            let forbid = dots[r as usize];
            for &c in list {
                owner[c as usize] = FREE;
            }
            dots[r as usize] = DEAD;
            fill((w, h), &mut owner, &mut dots, list, Some(forbid), round <= GENTLE_ROUNDS, rng);
        }
        compact(&mut owner, &mut dots);
    }
    // Sort the dots by row, then column, and renumber the regions to match.
    let mut order: Vec<u32> = (0..dots.len() as u32).collect();
    order.sort_unstable_by_key(|&d| (dots[d as usize].1, dots[d as usize].0));
    let mut map = vec![0u32; dots.len()];
    for (i, &d) in order.iter().enumerate() {
        map[d as usize] = i as u32;
    }
    let dots = order.iter().map(|&d| dots[d as usize]).collect();
    for o in owner.iter_mut() {
        *o = map[*o as usize];
    }
    Gen { dots, owner, proven }
}

/// Divide the free cells `cells` into new symmetric regions. With `forbid`,
/// the first seed is placed elsewhere, so the cells (one old region) cannot
/// come back as the same region.
fn fill(
    (w, h): (usize, usize),
    owner: &mut [u32],
    dots: &mut Vec<(u32, u32)>,
    cells: &[u32],
    forbid: Option<(u32, u32)>,
    merging: bool,
    rng: &mut Rng,
) {
    let first = dots.len() as u32;
    let mut frontier: Vec<u32> = Vec::new();
    let place = |p: (u32, u32), owner: &mut [u32], dots: &mut Vec<(u32, u32)>, frontier: &mut Vec<u32>| -> bool {
        if p.0 < 1 || p.1 < 1 || p.0 as usize > 2 * w - 1 || p.1 as usize > 2 * h - 1 {
            return false;
        }
        if core(p).any(|(x, y)| owner[y * w + x] != FREE) {
            return false;
        }
        let id = dots.len() as u32;
        dots.push(p);
        for (x, y) in core(p) {
            owner[y * w + x] = id;
            frontier.push((y * w + x) as u32);
        }
        true
    };
    // The 9 dot positions whose minimal region holds cell c.
    let around = |c: u32, k: usize| -> (u32, u32) {
        let (x, y) = (c as usize % w, c as usize / w);
        ((2 * x + k % 3) as u32, (2 * y + k / 3) as u32)
    };
    let mut placed = false;
    for _ in 0..cells.len() / SEED_DIV + 1 {
        let c = cells[rng.below(cells.len())];
        let p = around(c, rng.below(9));
        if Some(p) != forbid && place(p, owner, dots, &mut frontier) {
            placed = true;
        }
    }
    if !placed && forbid.is_some() {
        let start = rng.below(cells.len());
        for k in 0..cells.len() {
            let c = cells[(start + k) % cells.len()];
            let p = around(c, 4);
            if Some(p) != forbid && place(p, owner, dots, &mut frontier) {
                break;
            }
        }
    }
    grow(w, h, owner, dots, &mut frontier, rng);
    let mut order = cells.to_vec();
    rng.shuffle(&mut order);
    for c in order {
        if owner[c as usize] != FREE {
            continue;
        }
        let k0 = rng.below(9);
        let ok = (0..9).any(|k| place(around(c, (k0 + k) % 9), owner, dots, &mut frontier));
        debug_assert!(ok, "a free cell's own centre is always a place for a dot");
        grow(w, h, owner, dots, &mut frontier, rng);
    }
    if merging {
        merge(w, h, owner, dots, cells, first, rng);
    }
}

/// Drop dead dots ([`DEAD`]) and renumber the regions.
fn compact(owner: &mut [u32], dots: &mut Vec<(u32, u32)>) {
    let mut map = vec![FREE; dots.len()];
    let mut kept = Vec::with_capacity(dots.len());
    for (d, &p) in dots.iter().enumerate() {
        if p != DEAD {
            map[d] = kept.len() as u32;
            kept.push(p);
        }
    }
    *dots = kept;
    for o in owner.iter_mut() {
        *o = map[*o as usize];
    }
}

/// Merge neighbouring regions (both numbered from `first`, within `cells`)
/// whose union is symmetric about its own centre; the merged region gets a
/// dot there. Undoes much of the fragmentation growth leaves behind.
fn merge(w: usize, h: usize, owner: &mut [u32], dots: &mut [(u32, u32)], cells: &[u32], first: u32, rng: &mut Rng) {
    let k = dots.len() - first as usize;
    let mut list: Vec<Vec<u32>> = vec![Vec::new(); k];
    for &c in cells {
        let o = owner[c as usize];
        if o != FREE && o >= first {
            list[(o - first) as usize].push(c);
        }
    }
    let mut nbs: Vec<u32> = Vec::new();
    for _ in 0..MERGE_PASSES {
        let mut changed = false;
        let mut order: Vec<u32> = (0..k as u32).collect();
        rng.shuffle(&mut order);
        for r in order {
            let ri = r as usize;
            if list[ri].is_empty() || list[ri].len() >= MAX_MERGE {
                continue;
            }
            let rid = r + first;
            nbs.clear();
            for &c in &list[ri] {
                crate::work::tick(1);
                let c = c as usize;
                let (x, y) = (c % w, c / w);
                for j in [
                    (x > 0).then(|| c - 1),
                    (x + 1 < w).then(|| c + 1),
                    (y > 0).then(|| c - w),
                    (y + 1 < h).then(|| c + w),
                ]
                .into_iter()
                .flatten()
                {
                    let o = owner[j];
                    if o != rid && o != FREE && o >= first {
                        nbs.push(o);
                    }
                }
            }
            nbs.sort_unstable();
            nbs.dedup();
            rng.shuffle(&mut nbs);
            for &q in &nbs {
                let qi = (q - first) as usize;
                let size = list[ri].len() + list[qi].len();
                if size > MAX_MERGE {
                    continue;
                }
                let both = || list[ri].iter().chain(&list[qi]).map(|&c| c as usize);
                let sx: usize = both().map(|c| 2 * (c % w) + 1).sum();
                let sy: usize = both().map(|c| 2 * (c / w) + 1).sum();
                if !sx.is_multiple_of(size) || !sy.is_multiple_of(size) {
                    continue;
                }
                let p = ((sx / size) as u32, (sy / size) as u32);
                let inside = |c: usize| owner[c] == rid || owner[c] == q;
                if !core(p).all(|(x, y)| inside(y * w + x)) || !both().all(|c| mirror(w, h, p, c).is_some_and(inside)) {
                    continue;
                }
                let moved = std::mem::take(&mut list[qi]);
                for &c in &moved {
                    owner[c as usize] = rid;
                }
                list[ri].extend(moved);
                dots[ri + first as usize] = p;
                dots[qi + first as usize] = DEAD;
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Grow the regions on the frontier by pairs of mirror-image cells until stuck.
fn grow(w: usize, h: usize, owner: &mut [u32], dots: &[(u32, u32)], frontier: &mut Vec<u32>, rng: &mut Rng) {
    while !frontier.is_empty() {
        crate::work::tick(1);
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let r = owner[i];
        let p = dots[r as usize];
        let (x, y) = (i % w, i / w);
        let mut opts = [(0usize, 0usize); 4];
        let mut m = 0;
        let mut consider = |j: usize| {
            if owner[j] == FREE
                && let Some(k) = mirror(w, h, p, j)
                && owner[k] == FREE
                && k != j
            {
                opts[m] = (j, k);
                m += 1;
            }
        };
        if x > 0 {
            consider(i - 1);
        }
        if x + 1 < w {
            consider(i + 1);
        }
        if y > 0 {
            consider(i - w);
        }
        if y + 1 < h {
            consider(i + w);
        }
        if m == 0 {
            frontier.swap_remove(f);
            continue;
        }
        let (j, k) = opts[rng.below(m)];
        owner[j] = r;
        owner[k] = r;
        frontier.push(j as u32);
        frontier.push(k as u32);
    }
}

/// Deduction over the sets of dots each cell could belong to (bitsets per dot).
struct Solver<'a> {
    w: usize,
    h: usize,
    dots: &'a [(u32, u32)],
    words: usize,
    bits: Vec<u64>,
    cnt: Vec<u32>,
    /// Cells with more than one candidate.
    open: usize,
    /// Removed (dot, cell) pairs, for rolling back a trial.
    log: Vec<(u32, u32)>,
    pending: Vec<(u32, u32)>,
    single: Vec<u32>,
    dirty: Vec<bool>,
    dirty_list: Vec<u32>,
    bad: bool,
    seen: Vec<u32>,
    stamp: u32,
    queue: Vec<u32>,
    disc: Vec<u32>,
    low: Vec<u32>,
    sub: Vec<bool>,
    dfs: Vec<(u32, u8)>,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, dots: &'a [(u32, u32)]) -> Self {
        let n = w * h;
        let words = n.div_ceil(64);
        let nd = dots.len();
        let mut bits = vec![0u64; nd * words];
        let mut cnt = vec![0u32; n];
        for (d, &(dx, dy)) in dots.iter().enumerate() {
            // Cells whose mirror image is on the board form a rectangle.
            let (dx, dy) = (dx as usize, dy as usize);
            let (xa, xb) = (dx.saturating_sub(w), (dx - 1).min(w - 1));
            let (ya, yb) = (dy.saturating_sub(h), (dy - 1).min(h - 1));
            for y in ya..=yb {
                for x in xa..=xb {
                    let c = y * w + x;
                    bits[d * words + c / 64] |= 1 << (c % 64);
                    cnt[c] += 1;
                }
            }
        }
        let mut s = Solver {
            w,
            h,
            dots,
            words,
            bits,
            open: cnt.iter().filter(|&&k| k > 1).count(),
            single: (0..n as u32).filter(|&c| cnt[c as usize] == 1).collect(),
            bad: cnt.contains(&0),
            cnt,
            log: Vec::new(),
            pending: Vec::new(),
            dirty: vec![true; nd],
            dirty_list: (0..nd as u32).collect(),
            seen: vec![0; n],
            stamp: 0,
            queue: Vec::new(),
            disc: vec![0; n],
            low: vec![0; n],
            sub: vec![false; n],
            dfs: Vec::new(),
        };
        for (d, &p) in dots.iter().enumerate() {
            for (x, y) in core(p) {
                let c = y * w + x;
                for e in 0..nd {
                    if e != d && s.has(e, c) {
                        s.pending.push((e as u32, c as u32));
                    }
                }
            }
        }
        s
    }

    fn has(&self, d: usize, c: usize) -> bool {
        self.bits[d * self.words + c / 64] >> (c % 64) & 1 != 0
    }

    fn remove(&mut self, d: usize, c: usize) {
        if !self.has(d, c) {
            return;
        }
        self.bits[d * self.words + c / 64] &= !(1 << (c % 64));
        self.cnt[c] -= 1;
        self.log.push((d as u32, c as u32));
        match self.cnt[c] {
            0 => self.bad = true,
            1 => {
                self.open -= 1;
                self.single.push(c as u32);
            }
            _ => {}
        }
        if let Some(m) = mirror(self.w, self.h, self.dots[d], c)
            && self.has(d, m)
        {
            self.pending.push((d as u32, m as u32));
        }
        if !self.dirty[d] {
            self.dirty[d] = true;
            self.dirty_list.push(d as u32);
        }
    }

    /// Cell `c` has one candidate left: its mirror image belongs to it too.
    fn decide(&mut self, c: usize) {
        let Some(d) = (0..self.dots.len()).find(|&d| self.has(d, c)) else { return };
        match mirror(self.w, self.h, self.dots[d], c) {
            Some(m) => {
                for e in 0..self.dots.len() {
                    if e != d && self.has(e, m) {
                        self.pending.push((e as u32, m as u32));
                    }
                }
            }
            None => self.pending.push((d as u32, c as u32)),
        }
    }

    fn neighbours(&self, c: usize) -> [Option<usize>; 4] {
        let (x, y, w) = (c % self.w, c / self.w, self.w);
        [(x > 0).then(|| c - 1), (x + 1 < w).then(|| c + 1), (y > 0).then(|| c - w), (y + 1 < self.h).then(|| c + w)]
    }

    /// Drop dot `d` from every cell it cannot reach through its own candidates.
    fn connect(&mut self, d: usize) {
        let w = self.w;
        self.stamp += 1;
        self.queue.clear();
        for (x, y) in core(self.dots[d]) {
            let c = y * w + x;
            if !self.has(d, c) {
                self.bad = true;
                return;
            }
            if self.seen[c] != self.stamp {
                self.seen[c] = self.stamp;
                self.queue.push(c as u32);
            }
        }
        // Depth-first search from the dot's cells (one merged root), with
        // low links: a cell every path to a decided cell of `d` runs
        // through (an articulation point) must belong to `d` as well.
        let mut forced = Vec::new();
        let mut timer = 1u32;
        for r in 0..self.queue.len() {
            let r = self.queue[r] as usize;
            self.disc[r] = 0;
            self.low[r] = 0;
        }
        for r in 0..self.queue.len() {
            let r = self.queue[r] as usize;
            for start in self.neighbours(r).into_iter().flatten() {
                if self.seen[start] == self.stamp || !self.has(d, start) {
                    continue;
                }
                self.seen[start] = self.stamp;
                self.disc[start] = timer;
                self.low[start] = timer;
                timer += 1;
                self.sub[start] = self.cnt[start] == 1;
                self.dfs.push((start as u32, 0));
                while let Some(&(c, it)) = self.dfs.last() {
                    crate::work::tick(1);
                    let c = c as usize;
                    if it < 4 {
                        self.dfs.last_mut().unwrap().1 += 1;
                        let Some(k) = self.neighbours(c)[it as usize] else { continue };
                        if !self.has(d, k) {
                            continue;
                        }
                        if self.seen[k] != self.stamp {
                            self.seen[k] = self.stamp;
                            self.disc[k] = timer;
                            self.low[k] = timer;
                            timer += 1;
                            self.sub[k] = self.cnt[k] == 1;
                            self.dfs.push((k as u32, 0));
                        } else {
                            self.low[c] = self.low[c].min(self.disc[k]);
                        }
                        continue;
                    }
                    self.dfs.pop();
                    if let Some(&(p, _)) = self.dfs.last() {
                        let p = p as usize;
                        self.low[p] = self.low[p].min(self.low[c]);
                        if self.sub[c] {
                            self.sub[p] = true;
                            if self.low[c] >= self.disc[p] && self.cnt[p] > 1 {
                                forced.push(p);
                            }
                        }
                    }
                }
            }
        }
        for p in forced {
            for e in 0..self.dots.len() {
                if e != d && self.has(e, p) {
                    self.pending.push((e as u32, p as u32));
                }
            }
        }
        let mut cut = Vec::new();
        for wi in 0..self.words {
            let mut word = self.bits[d * self.words + wi];
            while word != 0 {
                let c = wi * 64 + word.trailing_zeros() as usize;
                word &= word - 1;
                if self.seen[c] != self.stamp {
                    cut.push(c);
                }
            }
        }
        for c in cut {
            self.remove(d, c);
        }
    }

    /// Deduce until nothing changes. False on a contradiction.
    fn propagate(&mut self) -> bool {
        loop {
            if self.bad {
                return false;
            }
            if let Some((d, c)) = self.pending.pop() {
                self.remove(d as usize, c as usize);
            } else if let Some(c) = self.single.pop() {
                if self.cnt[c as usize] == 1 {
                    self.decide(c as usize);
                }
            } else if let Some(d) = self.dirty_list.pop() {
                self.connect(d as usize);
                self.dirty[d as usize] = false;
            } else {
                return true;
            }
        }
    }

    fn rollback(&mut self, mark: usize) {
        while self.log.len() > mark {
            let (d, c) = self.log.pop().unwrap();
            let (d, c) = (d as usize, c as usize);
            self.bits[d * self.words + c / 64] |= 1 << (c % 64);
            self.cnt[c] += 1;
            if self.cnt[c] == 2 {
                self.open += 1;
            }
        }
        self.pending.clear();
        self.single.clear();
        for &d in &self.dirty_list {
            self.dirty[d as usize] = false;
        }
        self.dirty_list.clear();
        self.bad = false;
    }

    /// Bounded search: assume a candidate, propagate, drop it on a
    /// contradiction. Call at a fixed point. False on a contradiction.
    fn search(&mut self, mut budget: usize) -> bool {
        let n = self.w * self.h;
        let mut cands = Vec::new();
        loop {
            let mut progress = false;
            for c in 0..n {
                if self.cnt[c] <= 1 {
                    continue;
                }
                cands.clear();
                cands.extend((0..self.dots.len()).filter(|&d| self.has(d, c)));
                for &d in &cands {
                    if self.open == 0 {
                        return true;
                    }
                    if budget == 0 {
                        return true;
                    }
                    budget -= 1;
                    if self.cnt[c] <= 1 || !self.has(d, c) {
                        continue;
                    }
                    let mark = self.log.len();
                    for &e in &cands {
                        if e != d && self.has(e, c) {
                            self.pending.push((e as u32, c as u32));
                        }
                    }
                    let ok = self.propagate();
                    self.rollback(mark);
                    if !ok {
                        self.pending.push((d as u32, c as u32));
                        if !self.propagate() {
                            return false;
                        }
                        progress = true;
                    }
                }
            }
            if !progress || self.open == 0 {
                return true;
            }
        }
    }
}

struct GalaxiesGame {
    b: Board,
    /// The generator's walls, what Solve draws.
    sol: Vec<u8>,
    walls: Vec<u8>,
    /// Cells of complete galaxies.
    shaded: Vec<bool>,
    /// The number of complete galaxies and of the cells in them.
    complete: usize,
    covered: usize,
    /// The largest region examined.
    limit: usize,
    /// The last flood: `seen[c] == stamp` for its cells, listed in `region`.
    seen: Vec<u32>,
    stamp: u32,
    region: Vec<u32>,
    stack: Vec<u32>,
    cursor: Cursor,
    /// The wall state a drag sets.
    stroke: Option<u8>,
}

enum GalaxiesMove {
    Toggle(u32),
    All(Vec<u8>),
}

impl GalaxiesGame {
    /// The neighbours of `c` with the edge towards each.
    fn around(&self, c: usize) -> impl Iterator<Item = (usize, usize)> + use<> {
        let (w, h) = (self.b.w, self.b.h);
        let (x, y) = (c % w, c / w);
        [
            (x > 0).then(|| (c - 1, self.b.ve(x - 1, y))),
            (x + 1 < w).then(|| (c + 1, self.b.ve(x, y))),
            (y > 0).then(|| (c - w, self.b.he(x, y - 1))),
            (y + 1 < h).then(|| (c + w, self.b.he(x, y))),
        ]
        .into_iter()
        .flatten()
    }

    /// Flood the region of `start` into `region`. Returns whether it is a
    /// complete galaxy; gives up as soon as it cannot be one.
    fn flood(&mut self, start: usize) -> bool {
        let (w, h) = (self.b.w, self.b.h);
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen.fill(0);
            self.stamp = 1;
        }
        self.region.clear();
        self.stack.clear();
        self.stack.push(start as u32);
        self.seen[start] = self.stamp;
        let mut dot = None;
        while let Some(c) = self.stack.pop() {
            self.region.push(c);
            if self.region.len() > self.limit {
                return false;
            }
            let c = c as usize;
            // The dots touching this cell: all must be the same one.
            for k in 0..9 {
                let (dx, dy) = (2 * (c % w) + k % 3, 2 * (c / w) + k / 3);
                if self.b.has_dot(dx, dy) && *dot.get_or_insert((dx as u32, dy as u32)) != (dx as u32, dy as u32) {
                    return false;
                }
            }
            for (j, e) in self.around(c) {
                if self.walls[e] == 0 && self.seen[j] != self.stamp {
                    self.seen[j] = self.stamp;
                    self.stack.push(j as u32);
                }
            }
        }
        let Some(p) = dot else { return false };
        let inside = |c: usize| self.seen[c] == self.stamp;
        core(p).all(|(x, y)| inside(y * w + x))
            && self.region.iter().all(|&c| {
                let c = c as usize;
                mirror(w, h, p, c).is_some_and(inside) && self.around(c).all(|(j, e)| self.walls[e] == 0 || !inside(j))
            })
    }

    /// Shade the region of `c` if it is a complete galaxy.
    fn examine(&mut self, c: usize) {
        if self.flood(c) {
            for &c in &self.region {
                self.shaded[c as usize] = true;
            }
            self.complete += 1;
            self.covered += self.region.len();
        }
    }

    /// Take the shading off the galaxy holding `c`, if it has any. Called
    /// before the walls change, so the flood finds exactly that galaxy.
    fn unshade(&mut self, c: usize) {
        if self.shaded[c] {
            self.flood(c);
            for &c in &self.region {
                self.shaded[c as usize] = false;
            }
            self.complete -= 1;
            self.covered -= self.region.len();
        }
    }

    /// Judge the whole board, for a move that replaces every wall.
    fn judge_all(&mut self) {
        let mut chk = Check::default();
        chk.run(&self.b, &self.walls);
        let mut size = vec![0usize; chk.ok.len()];
        for &r in &chk.comp {
            size[r as usize] += 1;
        }
        self.complete = 0;
        self.covered = 0;
        for (r, &n) in size.iter().enumerate() {
            chk.ok[r] &= n <= self.limit;
            if chk.ok[r] {
                self.complete += 1;
                self.covered += n;
            }
        }
        for (s, &r) in self.shaded.iter_mut().zip(&chk.comp) {
            *s = chk.ok[r as usize];
        }
    }

    /// Whether a wall ends at the grid corner `(x, y)`, the border included.
    fn corner_walled(&self, x: usize, y: usize) -> bool {
        let (w, h) = (self.b.w, self.b.h);
        x == 0
            || y == 0
            || x == w
            || y == h
            || self.walls[self.b.ve(x - 1, y - 1)] != 0
            || self.walls[self.b.ve(x - 1, y)] != 0
            || self.walls[self.b.he(x - 1, y - 1)] != 0
            || self.walls[self.b.he(x, y - 1)] != 0
    }

    fn edge_at(&self, x: f32, y: f32) -> Option<usize> {
        let (w, h) = (self.b.w, self.b.h);
        if !(x >= 0.0 && y >= 0.0 && x <= w as f32 && y <= h as f32) {
            return None;
        }
        let near = |t: f32| {
            let f = t - t.floor();
            f.min(1.0 - f)
        };
        let (nx, ny) = (near(x), near(y));
        if nx.min(ny) > 0.3 {
            return None;
        }
        if nx <= ny {
            let (lx, cy) = (x.round() as usize, y.floor() as usize);
            (lx >= 1 && lx < w && cy < h).then(|| self.b.ve(lx - 1, cy))
        } else {
            let (cx, ly) = (x.floor() as usize, y.round() as usize);
            (ly >= 1 && ly < h && cx < w).then(|| self.b.he(cx, ly - 1))
        }
    }

    /// Draw or erase the wall on edge `e`; a drag goes on with the same.
    fn click(&mut self, e: usize) -> Act<GalaxiesMove> {
        self.stroke = Some(self.walls[e] ^ 1);
        Act::Move(GalaxiesMove::Toggle(e as u32))
    }

    fn fill(&self, c: usize, t: &Theme) -> u32 {
        if self.shaded[c] { t.good_bg } else { t.cell }
    }

    /// 0: no wall, 1: a wall, 2: a wall through a dot.
    fn wall_kind(&self, e: usize) -> u8 {
        if self.walls[e] == 0 {
            return 0;
        }
        let ((mx, my), _, _) = self.b.geometry(e);
        if self.b.has_dot(mx, my) { 2 } else { 1 }
    }

    fn cell_walled(&self, c: usize) -> bool {
        let (w, h) = (self.b.w, self.b.h);
        let (x, y) = (c % w, c / w);
        (x > 0 && self.walls[self.b.ve(x - 1, y)] != 0)
            || (x + 1 < w && self.walls[self.b.ve(x, y)] != 0)
            || (y > 0 && self.walls[self.b.he(x, y - 1)] != 0)
            || (y + 1 < h && self.walls[self.b.he(x, y)] != 0)
    }
}

impl Rules for GalaxiesGame {
    type Move = GalaxiesMove;

    fn size(&self) -> (f32, f32) {
        (self.b.w as f32, self.b.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &GalaxiesMove) -> Option<String> {
        let GalaxiesMove::Toggle(e) = *mv else { return None };
        let i = e as usize;
        let what = if *self.walls.get(i)? == 0 { "wall" } else { "no wall" };
        let (a, b) = self.b.cells(i);
        let at = |i: usize| format!("r{}c{}", i / self.b.w + 1, i % self.b.w + 1);
        Some(format!("{what} {}-{}", at(a), at(b)))
    }

    fn input(&mut self, input: &Input) -> Act<GalaxiesMove> {
        match *input {
            Input::Down { x, y, button } => {
                let hidden = self.cursor.pointer(cell_at(x, y, self.b.w, self.b.h));
                self.stroke = None;
                let e = self.edge_at(x, y).filter(|_| button != Button::Middle);
                e.map_or(Act::None, |e| self.click(e)).or_redraw(hidden)
            }
            // The pointer acts on edges, so the keys name one: Enter the side
            // right of the cursor's cell, X the side below.
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => {
                    let (w, h) = (self.b.w, self.b.h);
                    let (x, y) = (i % w, i / w);
                    let e = match button {
                        Button::Left => (x + 1 < w).then(|| self.b.ve(x, y)),
                        _ => (y + 1 < h).then(|| self.b.he(x, y)),
                    };
                    let act = e.map_or(Act::None, |e| self.click(e));
                    self.stroke = None;
                    act
                }
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, button: Button::Left | Button::Right } => match (self.stroke, self.edge_at(x, y)) {
                (Some(s), Some(e)) if self.walls[e] != s => Act::Move(GalaxiesMove::Toggle(e as u32)),
                _ => Act::None,
            },
            Input::Up { .. } => {
                self.stroke = None;
                Act::None
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: GalaxiesMove) -> GalaxiesMove {
        match mv {
            GalaxiesMove::Toggle(e) => {
                let i = e as usize;
                let (a, b) = self.b.cells(i);
                self.unshade(a);
                self.unshade(b);
                self.walls[i] ^= 1;
                self.examine(a);
                // The same region, unless the flood from `a` did not reach `b`.
                if self.seen[b] != self.stamp {
                    self.examine(b);
                }
                GalaxiesMove::Toggle(e)
            }
            GalaxiesMove::All(walls) => {
                let old = std::mem::replace(&mut self.walls, walls);
                self.judge_all();
                GalaxiesMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.covered == self.b.w * self.b.h
    }

    fn solve_move(&self) -> GalaxiesMove {
        GalaxiesMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<GalaxiesMove>> {
        crate::game::cell_steps(&self.walls, |i, _| self.sol[i], |e, _| GalaxiesMove::Toggle(e as u32))
    }

    fn status(&self) -> String {
        format!("{} of {} galaxies complete", self.complete, self.b.dots.len())
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

impl GalaxiesGame {
    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.b.w, self.b.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s > 1 {
            let colour = |i: usize| {
                if self.shaded[i] {
                    t.good_bg
                } else if self.cell_walled(i) {
                    t.accent_bg
                } else {
                    t.cell
                }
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
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, col);
                }
            }
            c.frame(t, w, h);
            return;
        }
        for y in y0..y1 {
            let mut x = x0;
            while x < x1 {
                let col = self.fill(y * w + x, t);
                let start = x;
                x += 1;
                while x < x1 && self.fill(y * w + x, t) == col {
                    x += 1;
                }
                c.rect(start as f32, y as f32, (x - start) as f32, 1.0, col);
            }
        }
        c.grid(v, t, w, h, 0, 0);
        let (width, e) = (0.12, 0.06);
        let style = |k: u8| if k == 2 { t.err } else { t.ink };
        for lx in x0.max(1)..=x1.min(w - 1) {
            let mut y = y0;
            while y < y1 {
                let k = self.wall_kind(self.b.ve(lx - 1, y));
                let start = y;
                y += 1;
                while y < y1 && self.wall_kind(self.b.ve(lx - 1, y)) == k {
                    y += 1;
                }
                if k != 0 {
                    c.line(lx as f32, start as f32 - e, lx as f32, y as f32 + e, width, style(k));
                }
            }
        }
        for ly in y0.max(1)..=y1.min(h - 1) {
            let mut x = x0;
            while x < x1 {
                let k = self.wall_kind(self.b.he(x, ly - 1));
                let start = x;
                x += 1;
                while x < x1 && self.wall_kind(self.b.he(x, ly - 1)) == k {
                    x += 1;
                }
                if k != 0 {
                    c.line(start as f32 - e, ly as f32, x as f32 + e, ly as f32, width, style(k));
                }
            }
        }
        if v.scale >= 3.0 {
            for dy in (2 * y0).max(1)..=(2 * y1).min(2 * h - 1) {
                let row = self.b.row_dots(dy);
                let from = row.partition_point(|p| (p.0 as usize) < 2 * x0);
                for &(dx, _) in &row[from..] {
                    let dx = dx as usize;
                    if dx > 2 * x1 {
                        break;
                    }
                    let crossed = match (dx % 2, dy % 2) {
                        (0, 0) => self.corner_walled(dx / 2, dy / 2),
                        (0, _) => self.walls[self.b.ve(dx / 2 - 1, dy / 2)] != 0,
                        (_, 0) => self.walls[self.b.he(dx / 2, dy / 2 - 1)] != 0,
                        _ => false,
                    };
                    let (cx, cy) = (dx as f32 / 2.0, dy as f32 / 2.0);
                    let under = self.fill((dy - 1) / 2 * w + (dx - 1) / 2, t);
                    c.disc(cx, cy, 0.2, under);
                    c.ring(cx, cy, 0.2, 0.08, if crossed { t.err } else { t.ink });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    fn solution_ok(w: usize, h: usize, g: &Gen) {
        let b = Board::new(w, h, g.dots.clone());
        for (d, &p) in g.dots.iter().enumerate() {
            assert!(core(p).all(|(x, y)| g.owner[y * w + x] == d as u32));
        }
        let walls = b.walls_of(&g.owner);
        let mut chk = Check::default();
        assert!(chk.run(&b, &walls), "{w}x{h}: a solution region is broken");
        assert_eq!(chk.ok.len(), g.dots.len());
    }

    #[test]
    fn solution_regions_are_symmetric_and_proven() {
        for (w, h) in [(3, 3), (5, 5), (7, 7), (10, 6), (15, 15), (25, 20)] {
            for hard in [false, true] {
                for seed in 0..4 {
                    let g = make(w, h, hard, &mut Rng::new(seed * 7 + w as u64));
                    solution_ok(w, h, &g);
                    assert!(g.proven, "{w}x{h} not proven");
                    assert!(g.dots.len() >= 2);
                }
            }
        }
        let g = make(120, 80, false, &mut Rng::new(3));
        solution_ok(120, 80, &g);
        assert!(!g.proven);
    }

    /// Count divisions (up to 2) by plain search, independent of the solver.
    fn brute(w: usize, h: usize, dots: &[(u32, u32)]) -> usize {
        let n = w * h;
        let mut own = vec![FREE; n];
        for (d, &p) in dots.iter().enumerate() {
            for (x, y) in core(p) {
                own[y * w + x] = d as u32;
            }
        }
        fn connected(w: usize, h: usize, own: &[u32], dots: &[(u32, u32)]) -> bool {
            for (d, &p) in dots.iter().enumerate() {
                let (x, y) = core(p).next().unwrap();
                let mut seen = vec![false; own.len()];
                let mut stack = vec![y * w + x];
                seen[y * w + x] = true;
                let mut reached = 0;
                while let Some(c) = stack.pop() {
                    reached += 1;
                    let (cx, cy) = (c % w, c / w);
                    let nbs = [
                        (cx > 0).then(|| c - 1),
                        (cx + 1 < w).then(|| c + 1),
                        (cy > 0).then(|| c - w),
                        (cy + 1 < h).then(|| c + w),
                    ];
                    for j in nbs.into_iter().flatten() {
                        if !seen[j] && own[j] == d as u32 {
                            seen[j] = true;
                            stack.push(j);
                        }
                    }
                }
                if reached != own.iter().filter(|&&o| o == d as u32).count() {
                    return false;
                }
            }
            true
        }
        fn rec(w: usize, h: usize, own: &mut Vec<u32>, dots: &[(u32, u32)], from: usize, found: &mut usize) {
            let Some(c) = (from..own.len()).find(|&c| own[c] == FREE) else {
                if connected(w, h, own, dots) {
                    *found += 1;
                }
                return;
            };
            for (d, &p) in dots.iter().enumerate() {
                if *found >= 2 {
                    return;
                }
                if let Some(m) = mirror(w, h, p, c)
                    && own[m] == FREE
                    && m != c
                {
                    own[c] = d as u32;
                    own[m] = d as u32;
                    rec(w, h, own, dots, c + 1, found);
                    own[c] = FREE;
                    own[m] = FREE;
                }
            }
        }
        let mut found = 0;
        rec(w, h, &mut own, dots, 0, &mut found);
        found
    }

    #[test]
    fn brute_force_agrees_with_uniqueness() {
        for (w, h) in [(3, 3), (4, 4), (5, 4), (5, 5)] {
            for hard in [false, true] {
                for seed in 0..12 {
                    let g = make(w, h, hard, &mut Rng::new(seed));
                    assert!(g.proven);
                    assert_eq!(brute(w, h, &g.dots), 1, "{w}x{h} hard={hard} seed {seed}: {:?}", g.dots);
                }
            }
        }
    }

    fn click(game: &mut Box<dyn Game>, x: f32, y: f32) {
        game.input(&Input::Down { x, y, button: Button::Left });
        game.input(&Input::Up { x, y, button: Button::Left });
    }

    fn midpoint(b: &Board, e: usize) -> (f32, f32) {
        let ((mx, my), _, _) = b.geometry(e);
        (mx as f32 / 2.0, my as f32 / 2.0)
    }

    #[test]
    fn clicking_the_solution_walls_wins() {
        for params in ["w=7,h=7,diff=easy", "w=10,h=8,diff=hard", "w=60,h=40,diff=easy"] {
            let desc = crate::generate("galaxies", params, "click").unwrap();
            let mut game = crate::load("galaxies", &desc).unwrap();
            // Rebuild the solution's walls from the description.
            let mut r = Reader::new(&desc);
            let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
            let nd = r.var().unwrap() as usize;
            let dots: Vec<(u32, u32)> = (0..nd).map(|_| (r.var().unwrap() as u32, r.var().unwrap() as u32)).collect();
            let mut owner = Vec::new();
            while owner.len() < w * h {
                let id = r.var().unwrap() as u32;
                let run = r.var().unwrap() as usize;
                owner.resize(owner.len() + run, id);
            }
            let b = Board::new(w, h, dots);
            let walls = b.walls_of(&owner);
            let list: Vec<usize> = (0..walls.len()).filter(|&e| walls[e] != 0).collect();
            for (k, &e) in list.iter().enumerate() {
                assert!(!game.solved());
                let (x, y) = midpoint(&b, e);
                click(&mut game, x + 0.05, y - 0.04);
                if k + 1 < list.len() {
                    assert!(!game.solved(), "{params}: solved before the last wall");
                }
            }
            assert!(game.solved(), "{params}");
            assert_eq!(game.status(), format!("{nd} of {nd} galaxies complete"));
            // An extra wall inside a region breaks it.
            let extra = (0..walls.len()).find(|&e| walls[e] == 0).unwrap();
            let (x, y) = midpoint(&b, extra);
            click(&mut game, x, y);
            assert!(!game.solved());
            game.undo();
            assert!(game.solved());
        }
    }

    /// A 3x3 board with dots at the middles of column 0 and of columns 1-2.
    fn three_by_three() -> Vec<u8> {
        let mut out = Writer::new();
        for v in [3, 3, 2, 1, 3, 4, 3] {
            out.var(v);
        }
        for _ in 0..3 {
            out.var(0);
            out.var(1);
            out.var(1);
            out.var(2);
        }
        out.0
    }

    #[test]
    fn an_asymmetric_division_does_not_win() {
        let desc = three_by_three();
        let mut game = Galaxies.load(&desc).unwrap();
        assert!(!game.solved());
        assert_eq!(game.status(), "0 of 2 galaxies complete");
        // Column 0 plus cell (1, 0) against the rest: one dot each, neither symmetric.
        click(&mut game, 1.0, 1.5);
        click(&mut game, 1.0, 2.5);
        click(&mut game, 1.5, 1.0);
        click(&mut game, 2.0, 0.5);
        assert_eq!(game.status(), "0 of 2 galaxies complete");
        assert!(!game.solved());
        // Moving the wall to the column line is right.
        click(&mut game, 2.0, 0.5);
        click(&mut game, 1.5, 1.0);
        assert_eq!(game.status(), "0 of 2 galaxies complete");
        click(&mut game, 1.0, 0.5);
        assert!(game.solved());
        assert_eq!(game.status(), "2 of 2 galaxies complete");
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("galaxies", "", "keys").unwrap();
        let g = decode(&desc).unwrap();
        let mut game = crate::load("galaxies", &desc).unwrap();
        assert!(game.input(&Input::Key(key::ENTER)) && !game.can_undo());
        let mut at = 0;
        for e in (0..g.sol.len()).filter(|&e| g.sol[e] != 0) {
            assert!(!game.solved());
            let code = if e < g.b.vedges() { key::ENTER } else { 'x' as u32 };
            press_at(game.as_mut(), g.b.w, &mut at, g.b.cells(e).0, code);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn dragging_draws_and_erases_walls() {
        let mut game = Galaxies.load(&three_by_three()).unwrap();
        let b = Button::Left;
        game.input(&Input::Down { x: 1.0, y: 0.4, button: b });
        game.input(&Input::Drag { x: 1.05, y: 1.5, button: b });
        game.input(&Input::Drag { x: 0.98, y: 2.6, button: b });
        game.input(&Input::Up { x: 0.98, y: 2.6, button: b });
        assert!(game.solved());
        assert!(game.undo());
        assert_eq!(game.status(), "0 of 2 galaxies complete");
        assert!(!game.can_undo());
    }

    /// Which galaxy each cell of a description's solution belongs to.
    fn owners(desc: &[u8]) -> Vec<u32> {
        let mut r = Reader::new(desc);
        let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
        for _ in 0..2 * r.var().unwrap() {
            r.var().unwrap();
        }
        let mut owner = Vec::new();
        while owner.len() < w * h {
            let id = r.var().unwrap() as u32;
            let run = r.var().unwrap() as usize;
            owner.resize(owner.len() + run, id);
        }
        owner
    }

    #[test]
    fn complete_galaxies_are_shaded_while_others_are_open() {
        for params in ["w=7,h=7,diff=easy", "w=10,h=8,diff=hard", "w=60,h=40,diff=easy"] {
            let desc = crate::generate("galaxies", params, "shade").unwrap();
            let owner = owners(&desc);
            let mut game = decode(&desc).unwrap();
            let walls: Vec<usize> = (0..game.sol.len()).filter(|&e| game.sol[e] != 0).collect();
            // Every wall but one: the two galaxies beside it are one open region.
            let open = walls[walls.len() / 2];
            for &e in walls.iter().filter(|&&e| e != open) {
                game.apply(GalaxiesMove::Toggle(e as u32));
            }
            let shaded = |g: &GalaxiesGame, gone: &[u32]| {
                for (c, o) in owner.iter().enumerate() {
                    assert_eq!(g.shaded[c], !gone.contains(o), "{params}: cell {c}");
                }
            };
            let beside = |g: &GalaxiesGame, e: usize| {
                let (a, b) = g.b.cells(e);
                [owner[a], owner[b]]
            };
            let gone = beside(&game, open);
            shaded(&game, &gone);
            assert!(!game.solved());
            game.apply(GalaxiesMove::Toggle(open as u32));
            shaded(&game, &[]);
            assert!(game.solved(), "{params}");
            // Removing a wall unshades its two sides and nothing else.
            for &e in walls.iter().step_by(7) {
                game.apply(GalaxiesMove::Toggle(e as u32));
                shaded(&game, &beside(&game, e));
                game.apply(GalaxiesMove::Toggle(e as u32));
                shaded(&game, &[]);
            }
            // A stray wall inside a galaxy unshades only that one.
            if let Some(e) = (0..game.sol.len()).find(|&e| game.sol[e] == 0) {
                game.apply(GalaxiesMove::Toggle(e as u32));
                shaded(&game, &beside(&game, e));
                assert!(!game.solved());
                // A whole new wall state is judged the same way.
                let walls = game.walls.clone();
                game.apply(GalaxiesMove::All(walls));
                shaded(&game, &beside(&game, e));
            }
        }
    }

    #[test]
    fn large_board_is_quick() {
        let ((desc, mut game), done) = crate::work::counted(|| {
            let desc = crate::generate("galaxies", "w=500,h=350,diff=easy", "big").unwrap();
            let game = crate::load("galaxies", &desc).unwrap();
            (desc, game)
        });
        println!("500x350: {} bytes, {}", desc.len(), game.status());
        crate::work::within(done, 15, 500 * 350);
        assert!(game.solve() && game.solved());
    }
}
