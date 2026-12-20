//! LITS: shade one tetromino in every region so that all shaded cells form
//! one connected group, no 2×2 block is shaded and equal shapes never touch.
//!
//! Generation:
//! 1. Shade a connected set of tetrominoes: start with one, then keep
//!    covering a random free cell next to the set with a random shape,
//!    orientation and anchor, rejecting placements that overlap, complete a
//!    2×2 block or touch a tetromino of the same shape. A frontier cell with
//!    no valid placement is retired for good (constraints only grow), so
//!    the pass is linear.
//! 2. Every tetromino seeds a region; the clear cells are absorbed by random
//!    frontier growth, so each region holds exactly one tetromino.
//! 3. Up to [`UNIQUE_LIMIT`] cells the clear cells are first handed to the
//!    neighbouring region where they allow the fewest rivals (placements
//!    that would fit with every other tetromino as it is). A local search
//!    then moves clear cells (with any part of the region they would cut
//!    off) between regions, keeping moves that do not add rivals, and now
//!    and then lets a region take one of its rivals as its tetromino, which
//!    unsticks cells in corners. Once no rival is left, a solver (per region
//!    the placements still possible; cells in all of them shaded, in none
//!    clear; 2×2, same-shape and connectivity pruning; bounded search)
//!    proves the answer unique, or names an answer differing in several
//!    regions whose cells are moved next. Larger boards accept any valid
//!    answer.
//!
//! With `unique` on, the tetrominoes and regions start the same way, and a
//! solver that looks only around what changed ([`Local`]) runs on them.
//! Where a region is left with several placements, a clear cell of it moves
//! to a neighbour and the deductions there are redone. The board is taken
//! only when a solve from nothing decides every cell.
//!
//! Winning is by the rules: counters of 2×2 blocks, of regions whose shaded
//! count is not four and of equal shapes touching, then one flood for
//! connectivity when they are all zero.

use std::sync::OnceLock;

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct Lits;

const MIN_SIDE: usize = 4;
const MAX_SIDE: usize = 2000;
/// Boards up to this many cells get a proven unique solution.
const UNIQUE_LIMIT: usize = 250;
/// Search nodes allowed per uniqueness proof.
const BUDGET: usize = 3000;
/// Region reshaping steps per shading, how often the search is tried
/// between improvements, and shadings tried.
const STEPS: usize = 4000;
const SEARCH_EVERY: usize = 50;
const ATTEMPTS: usize = 200;
/// Most cells one reshaping step moves.
const MAX_MOVED: usize = 6;
/// One reshaping step in this many swaps a region's tetromino for a rival.
const SWAP_ONE_IN: usize = 4;
const NONE: u32 = u32::MAX;
/// Shape kinds: 0 L, 1 I, 2 T, 3 S, then the square and "not a tetromino".
const SQUARE: u8 = 4;
const BAD: u8 = 255;
/// `PALETTE` index for L, I, T and S.
const KIND_COLOUR: [usize; 4] = [5, 1, 4, 2];

static UNIQUE: [&str; 2] = ["off", "on"];

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 8),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Lits {
    fn id(&self) -> &'static str {
        "lits"
    }
    fn name(&self) -> &'static str {
        "LITS"
    }
    fn blurb(&self) -> &'static str {
        "Shade one tetromino in every region so that all shaded cells connect, no 2×2 block is shaded \
         and equal shapes never touch."
    }
    fn help(&self) -> &'static str {
        "Left click shades a cell or clears it; right click marks a dot for a cell you know stays clear; \
         drag to repeat. Every outlined region needs exactly four connected shaded cells in an L, I, T or S \
         shape (mirror images count as the same shape, the square is not allowed). All shaded cells must \
         connect, no 2×2 block may be fully shaded, and two equal shapes in different regions may not \
         share a side. A finished region takes its shape's colour. With unique solution on there is exactly one \
         solution, at every size, and it can be reached by deduction without guessing. With it off, boards up to \
         250 cells nearly always have one solution and on larger ones any answer keeping the rules wins. Keys: the arrows move a frame, \
         Enter clicks its cell, X right-clicks it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6×6", "w=6,h=6,unique=on"),
            ("8×8", "w=8,h=8,unique=on"),
            ("10×10", "w=10,h=10,unique=on"),
            ("15×12", "w=15,h=12,unique=on"),
            ("25×20", "w=25,h=20,unique=on"),
            ("100×70", "w=100,h=70,unique=on"),
            ("600×400", "w=600,h=400,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (region, sol) = if p.get("unique") == 1 { make_unique(w, h, rng)? } else { make(w, h, rng) };
        let n = w * h;
        let mut bits = vec![0u8; (3 * n).div_ceil(8)];
        let mut set = |k: usize| bits[k / 8] |= 1 << (k % 8);
        for i in 0..n {
            let (x, y) = (i % w, i / w);
            if x + 1 < w && region[i] != region[i + 1] {
                set(3 * i);
            }
            if y + 1 < h && region[i] != region[i + w] {
                set(3 * i + 1);
            }
            if sol[i] {
                set(3 * i + 2);
            }
        }
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&bits);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(build(desc)?))
    }
}

fn build(desc: &[u8]) -> Result<LitsGame, String> {
    {
        let mut r = Reader::new(desc);
        let w = r.range(MIN_SIDE, MAX_SIDE)?;
        let h = r.range(MIN_SIDE, MAX_SIDE)?;
        let n = w * h;
        let bits = r.take((3 * n).div_ceil(8))?;
        let bit = |k: usize| bits[k / 8] >> (k % 8) & 1 != 0;
        // Regions are the components of the grid without its walls.
        let mut region = vec![NONE; n];
        let mut nreg = 0u32;
        let mut stack = Vec::new();
        for s in 0..n {
            if region[s] != NONE {
                continue;
            }
            region[s] = nreg;
            stack.push(s);
            while let Some(i) = stack.pop() {
                let (x, y) = (i % w, i / w);
                let mut join = |j: usize| {
                    if region[j] == NONE {
                        region[j] = nreg;
                        stack.push(j);
                    }
                };
                if x + 1 < w && !bit(3 * i) {
                    join(i + 1);
                }
                if y + 1 < h && !bit(3 * i + 1) {
                    join(i + w);
                }
                if x > 0 && !bit(3 * (i - 1)) {
                    join(i - 1);
                }
                if y > 0 && !bit(3 * (i - w) + 1) {
                    join(i - w);
                }
            }
            nreg += 1;
        }
        let sol: Vec<u8> = (0..n).map(|i| bit(3 * i + 2) as u8).collect();
        let mut game = LitsGame {
            w,
            h,
            region,
            nreg: nreg as usize,
            sol,
            state: vec![0; n],
            shaded: vec![Vec::new(); nreg as usize],
            pos: vec![0; n],
            kind: vec![BAD; nreg as usize],
            blocks: 0,
            bad: 0,
            done: 0,
            touch: 0,
            won: false,
            stroke: 0,
            cursor: Cursor::new(w, h),
        };
        game.recount();
        Ok(game)
    }
}

type Shape = [(i32, i32); 4];

/// Sort by (y, x) and shift so the first cell is at the origin: equal up to
/// translation exactly when equal after this.
fn normalize(c: &mut Shape) {
    c.sort_by_key(|&(x, y)| (y, x));
    let (x0, y0) = c[0];
    for p in c.iter_mut() {
        *p = (p.0 - x0, p.1 - y0);
    }
}

/// The 19 fixed tetromino orientations with their kind.
fn orients() -> &'static [(u8, Shape)] {
    static O: OnceLock<Vec<(u8, Shape)>> = OnceLock::new();
    O.get_or_init(|| {
        let base: [Shape; 5] = [
            [(0, 0), (0, 1), (0, 2), (1, 2)],
            [(0, 0), (1, 0), (2, 0), (3, 0)],
            [(0, 0), (1, 0), (2, 0), (1, 1)],
            [(1, 0), (2, 0), (0, 1), (1, 1)],
            [(0, 0), (1, 0), (0, 1), (1, 1)],
        ];
        let mut out: Vec<(u8, Shape)> = Vec::new();
        for (k, b) in base.iter().enumerate() {
            for t in 0..8 {
                let mut c = b.map(|(x, y)| {
                    let (x, y) = if t & 4 != 0 { (-x, y) } else { (x, y) };
                    match t & 3 {
                        0 => (x, y),
                        1 => (-y, x),
                        2 => (-x, -y),
                        _ => (y, -x),
                    }
                });
                normalize(&mut c);
                if !out.iter().any(|(_, o)| *o == c) {
                    out.push((k as u8, c));
                }
            }
        }
        out
    })
}

/// The kind of four cells: 0..=3 for L, I, T, S, [`SQUARE`], or [`BAD`].
fn shape_of(cells: &[u32], w: usize) -> u8 {
    if cells.len() != 4 {
        return BAD;
    }
    let mut c: Shape = [(0, 0); 4];
    for (p, &i) in c.iter_mut().zip(cells) {
        *p = ((i as usize % w) as i32, (i as usize / w) as i32);
    }
    normalize(&mut c);
    orients().iter().find(|(_, o)| *o == c).map_or(BAD, |&(k, _)| k)
}

/// Neighbours of cell `i`, and how many there are.
fn adj(i: usize, w: usize, h: usize) -> ([usize; 4], usize) {
    let (x, y) = (i % w, i / w);
    let mut out = [0; 4];
    let mut m = 0;
    if x > 0 {
        out[m] = i - 1;
        m += 1;
    }
    if x + 1 < w {
        out[m] = i + 1;
        m += 1;
    }
    if y > 0 {
        out[m] = i - w;
        m += 1;
    }
    if y + 1 < h {
        out[m] = i + w;
        m += 1;
    }
    (out, m)
}

/// Whether some 2×2 block containing a cell of `cells` is full, where a cell
/// counts as shaded if it is in `cells` or `shaded(j)` says so.
fn makes_block(cells: &[usize; 4], w: usize, h: usize, shaded: impl Fn(usize) -> bool) -> bool {
    let on = |j: usize| cells.contains(&j) || shaded(j);
    cells.iter().any(|&i| {
        let (x, y) = (i % w, i / w);
        (x.saturating_sub(1)..=x.min(w - 2)).any(|bx| {
            (y.saturating_sub(1)..=y.min(h - 2)).any(|by| {
                let t = by * w + bx;
                on(t) && on(t + 1) && on(t + w) && on(t + w + 1)
            })
        })
    })
}

/// The cells of orientation `off` placed so that its cell `a` lies on `c`.
fn place(w: usize, h: usize, c: usize, off: &Shape, a: usize) -> Option<[usize; 4]> {
    let bx = (c % w) as i32 - off[a].0;
    let by = (c / w) as i32 - off[a].1;
    let mut out = [0; 4];
    for (o, &(dx, dy)) in out.iter_mut().zip(off) {
        let (x, y) = (bx + dx, by + dy);
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return None;
        }
        *o = y as usize * w + x as usize;
    }
    Some(out)
}

/// A maximal connected set of tetrominoes: the tetromino id of every cell
/// (or [`NONE`]) and each tetromino's kind.
fn shade(w: usize, h: usize, rng: &mut Rng) -> (Vec<u32>, Vec<u8>) {
    let or = orients();
    let mut combos: Vec<(usize, usize)> =
        (0..or.len()).filter(|&o| or[o].0 != SQUARE).flat_map(|o| (0..4).map(move |a| (o, a))).collect();
    let mut owner = vec![NONE; w * h];
    let mut kinds: Vec<u8> = Vec::new();
    let mut frontier = vec![rng.below(w * h) as u32];
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let c = frontier[f] as usize;
        if owner[c] != NONE {
            frontier.swap_remove(f);
            continue;
        }
        rng.shuffle(&mut combos);
        let mut placed = false;
        for &(o, a) in &combos {
            let (k, off) = &or[o];
            let Some(cells) = place(w, h, c, off, a) else { continue };
            if cells.iter().any(|&i| owner[i] != NONE) {
                continue;
            }
            let touches = cells.iter().any(|&i| {
                let (nb, m) = adj(i, w, h);
                nb[..m].iter().any(|&j| owner[j] != NONE && kinds[owner[j] as usize] == *k)
            });
            if touches || makes_block(&cells, w, h, |j| owner[j] != NONE) {
                continue;
            }
            let id = kinds.len() as u32;
            kinds.push(*k);
            for &i in &cells {
                owner[i] = id;
            }
            for &i in &cells {
                let (nb, m) = adj(i, w, h);
                frontier.extend(nb[..m].iter().filter(|&&j| owner[j] == NONE).map(|&j| j as u32));
            }
            placed = true;
            break;
        }
        if !placed {
            frontier.swap_remove(f);
        }
    }
    (owner, kinds)
}

/// Regions seeded by the tetrominoes, grown over the clear cells at random.
fn grow(w: usize, h: usize, owner: &[u32], rng: &mut Rng) -> Vec<u32> {
    let mut region = owner.to_vec();
    let mut frontier: Vec<u32> = (0..w * h).filter(|&i| owner[i] != NONE).map(|i| i as u32).collect();
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let (nb, m) = adj(i, w, h);
        let mut free = [0; 4];
        let mut k = 0;
        for &j in &nb[..m] {
            if region[j] == NONE {
                free[k] = j;
                k += 1;
            }
        }
        if k == 0 {
            frontier.swap_remove(f);
            continue;
        }
        let j = free[rng.below(k)];
        region[j] = region[i];
        frontier.push(j as u32);
    }
    region
}

/// Regions for boards that get a uniqueness proof: like [`grow`], but each
/// clear cell joins the neighbouring region where it gives the fewest
/// placements that would also fit with every other tetromino as it is.
fn grow_tight(w: usize, h: usize, owner: &[u32], kinds: &[u8], rng: &mut Rng) -> Vec<u32> {
    let n = w * h;
    let mut region = owner.to_vec();
    let mut queued = vec![false; n];
    let mut pending: Vec<usize> = Vec::new();
    let enqueue = |c: usize, region: &[u32], queued: &mut [bool], pending: &mut Vec<usize>| {
        let (nb, m) = adj(c, w, h);
        for &j in &nb[..m] {
            if region[j] == NONE && !queued[j] {
                queued[j] = true;
                pending.push(j);
            }
        }
    };
    for (c, &o) in owner.iter().enumerate() {
        if o != NONE {
            enqueue(c, &region, &mut queued, &mut pending);
        }
    }
    let total = owner.iter().filter(|&&o| o != NONE).count();
    let mut seen = vec![false; n];
    let mut stack = Vec::new();
    let mut riv = Vec::new();
    while !pending.is_empty() {
        let c = pending.swap_remove(rng.below(pending.len()));
        let (nb, m) = adj(c, w, h);
        let mut rs: Vec<u32> = nb[..m].iter().map(|&j| region[j]).filter(|&r| r != NONE).collect();
        rs.sort_unstable();
        rs.dedup();
        rng.shuffle(&mut rs);
        let mut best = (usize::MAX, rs[0]);
        for &r in &rs {
            region[c] = r;
            let k = rivals(w, h, c, r, &region, owner, kinds, total, &mut seen, &mut stack, &mut riv);
            if k < best.0 {
                best = (k, r);
            }
            if k == 0 {
                break;
            }
        }
        region[c] = best.1;
        enqueue(c, &region, &mut queued, &mut pending);
    }
    region
}

/// Placements in region `r` through cell `c` that fit with every other
/// tetromino of the answer (no 2×2, no equal shapes touching, connected).
#[allow(clippy::too_many_arguments)]
fn rivals(
    w: usize,
    h: usize,
    c: usize,
    r: u32,
    region: &[u32],
    owner: &[u32],
    kinds: &[u8],
    total: usize,
    seen: &mut [bool],
    stack: &mut Vec<usize>,
    riv: &mut Vec<(u8, [usize; 4])>,
) -> usize {
    let or = orients();
    let mut count = 0;
    riv.clear();
    for (k, off) in or {
        if *k == SQUARE {
            continue;
        }
        for a in 0..4 {
            let Some(p) = place(w, h, c, off, a) else { continue };
            if p.iter().any(|&i| region[i] != r) {
                continue;
            }
            let on = |j: usize| p.contains(&j) || (owner[j] != NONE && owner[j] != r);
            let touches = p.iter().any(|&i| {
                let (nb, m) = adj(i, w, h);
                nb[..m]
                    .iter()
                    .any(|&j| !p.contains(&j) && owner[j] != NONE && owner[j] != r && kinds[owner[j] as usize] == *k)
            });
            if touches || makes_block(&p, w, h, |j| owner[j] != NONE && owner[j] != r) {
                continue;
            }
            seen.iter_mut().for_each(|s| *s = false);
            seen[p[0]] = true;
            stack.push(p[0]);
            let mut reached = 1;
            while let Some(i) = stack.pop() {
                let (nb, m) = adj(i, w, h);
                for &j in &nb[..m] {
                    if !seen[j] && on(j) {
                        seen[j] = true;
                        reached += 1;
                        stack.push(j);
                    }
                }
            }
            if reached == total {
                count += 1;
                riv.push((*k, p));
            }
        }
    }
    count
}

/// Region ids and the solution. Proven unique up to [`UNIQUE_LIMIT`] cells.
fn make(w: usize, h: usize, rng: &mut Rng) -> (Vec<u32>, Vec<bool>) {
    let mut last = None;
    for _ in 0..ATTEMPTS {
        let (mut owner, mut kinds) = shade(w, h, rng);
        if w * h > UNIQUE_LIMIT {
            let sol = owner.iter().map(|&o| o != NONE).collect();
            return (grow(w, h, &owner, rng), sol);
        }
        let mut region = grow_tight(w, h, &owner, &kinds, rng);
        let ok = improve(w, h, &mut region, &mut owner, &mut kinds, rng);
        let sol: Vec<bool> = owner.iter().map(|&o| o != NONE).collect();
        if ok {
            return (region, sol);
        }
        last = Some((region, sol));
    }
    last.expect("at least one attempt")
}

/// Local search over region shapes. A clear cell moves to a neighbouring
/// region when that leaves fewer placements through it that would fit with
/// every other tetromino as it is (rivals). When no cell has a rival left,
/// the solver tries to prove the answer unique. False if the steps ran out.
fn improve(w: usize, h: usize, region: &mut [u32], owner: &mut [u32], kinds: &mut [u8], rng: &mut Rng) -> bool {
    let n = w * h;
    let nreg = kinds.len();
    let total = owner.iter().filter(|&&o| o != NONE).count();
    let mut seen = vec![false; n];
    let mut seen2 = vec![false; n];
    let mut stack = Vec::new();
    let mut riv = Vec::new();
    let mut clear: Vec<usize> = (0..n).filter(|&c| owner[c] == NONE).collect();
    if clear.is_empty() {
        return false;
    }
    let mut hot: Vec<usize> = Vec::new();
    let mut step = 0;
    while step < STEPS {
        if hot.is_empty() || step % SEARCH_EVERY == 0 {
            hot.clear();
            for &c in &clear {
                if rivals(w, h, c, region[c], region, owner, kinds, total, &mut seen, &mut stack, &mut riv) > 0 {
                    hot.push(c);
                }
            }
            if hot.is_empty() {
                let solver = Solver::new(w, h, region, nreg);
                let mut st = solver.initial();
                let mut found = Vec::new();
                let res =
                    if solver.propagate(&mut st) { solver.count(st, &mut BUDGET.clone(), &mut found) } else { None };
                if res == Some(1) {
                    return true;
                }
                // An answer differing in several regions: move the cells it
                // shades and ours does not.
                hot = found.iter().flat_map(|f| clear.iter().copied().filter(|&c| f[c] == SH)).collect();
                if hot.is_empty() {
                    hot = clear.clone();
                }
            }
        }
        step += 1;
        let c = if rng.below(2) == 0 { hot[rng.below(hot.len())] } else { clear[rng.below(clear.len())] };
        let r = region[c];
        // Now and then the region takes a rival through c as its tetromino
        // instead: the cells that were stuck become shaded.
        if rng.below(SWAP_ONE_IN) == 0
            && rivals(w, h, c, r, region, owner, kinds, total, &mut seen, &mut stack, &mut riv) > 0
        {
            let (k, p) = riv[rng.below(riv.len())];
            for o in owner.iter_mut() {
                if *o == r {
                    *o = NONE;
                }
            }
            for &i in &p {
                owner[i] = r;
            }
            kinds[r as usize] = k;
            clear = (0..n).filter(|&c| owner[c] == NONE).collect();
            hot.clear();
            continue;
        }
        let (nb, m) = adj(c, w, h);
        let mut others: Vec<u32> = nb[..m].iter().map(|&j| region[j]).filter(|&x| x != r).collect();
        if others.is_empty() {
            continue;
        }
        // Cells of the region cut off by taking c go along with it.
        let start = (0..n).find(|&i| owner[i] == r).expect("its tetromino");
        seen2.iter_mut().for_each(|s| *s = false);
        seen2[c] = true;
        seen2[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (nb, m) = adj(i, w, h);
            for &j in &nb[..m] {
                if !seen2[j] && region[j] == r {
                    seen2[j] = true;
                    stack.push(j);
                }
            }
        }
        let mut moved = vec![c];
        let mut k = 0;
        while k < moved.len() && moved.len() <= MAX_MOVED {
            let (nb, m) = adj(moved[k], w, h);
            k += 1;
            for &j in &nb[..m] {
                if !seen2[j] && region[j] == r {
                    seen2[j] = true;
                    moved.push(j);
                }
            }
        }
        if moved.len() > MAX_MOVED {
            continue;
        }
        let mut here = 0;
        for &x in &moved {
            here += rivals(w, h, x, r, region, owner, kinds, total, &mut seen, &mut stack, &mut riv);
        }
        rng.shuffle(&mut others);
        for &to in &others {
            for &x in &moved {
                region[x] = to;
            }
            let mut there = 0;
            for &x in &moved {
                there += rivals(w, h, x, to, region, owner, kinds, total, &mut seen, &mut stack, &mut riv);
            }
            // Downhill or sideways, now and then a step up out of a dead end.
            let up = there.saturating_sub(here);
            if up <= 3 && rng.below(1 << (3 * up)) == 0 {
                break;
            }
            for &x in &moved {
                region[x] = r;
            }
        }
    }
    false
}

/// A tetromino placement inside one region.
#[derive(Clone, Copy)]
struct Pl {
    c: [u32; 4],
    k: u8,
}

const UNK: u8 = 0;
const SH: u8 = 1;
const CL: u8 = 2;

#[derive(Clone)]
struct St {
    cell: Vec<u8>,
    pl: Vec<Vec<Pl>>,
}

struct Solver<'a> {
    w: usize,
    h: usize,
    reg: &'a [u32],
    cells_of: Vec<Vec<u32>>,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, reg: &'a [u32], nreg: usize) -> Self {
        let mut cells_of = vec![Vec::new(); nreg];
        for (i, &r) in reg.iter().enumerate() {
            cells_of[r as usize].push(i as u32);
        }
        Solver { w, h, reg, cells_of }
    }

    /// Every non-square placement inside each region, each anchored on its
    /// first cell in reading order so it is listed once.
    fn initial(&self) -> St {
        let or = orients();
        let mut pl = vec![Vec::new(); self.cells_of.len()];
        for (r, cells) in self.cells_of.iter().enumerate() {
            for &c in cells {
                for (k, off) in or {
                    if *k == SQUARE {
                        continue;
                    }
                    let Some(p) = place(self.w, self.h, c as usize, off, 0) else { continue };
                    if p.iter().all(|&i| self.reg[i] == r as u32) {
                        pl[r].push(Pl { c: p.map(|i| i as u32), k: *k });
                    }
                }
            }
        }
        St { cell: vec![UNK; self.w * self.h], pl }
    }

    /// Deduce to a fixed point. False on a contradiction.
    fn propagate(&self, st: &mut St) -> bool {
        let (w, h) = (self.w, self.h);
        let mut cnt = vec![0u32; w * h];
        loop {
            let mut changed = false;
            let mask: Vec<u8> = st.pl.iter().map(|ps| ps.iter().fold(0u8, |m, p| m | 1 << p.k)).collect();
            for r in 0..st.pl.len() {
                let cells = &self.cells_of[r];
                let shaded = cells.iter().filter(|&&c| st.cell[c as usize] == SH).count();
                let cell = &st.cell;
                let before = st.pl[r].len();
                st.pl[r].retain(|p| {
                    let pc = p.c.map(|c| c as usize);
                    if pc.iter().any(|&c| cell[c] == CL) || pc.iter().filter(|&&c| cell[c] == SH).count() != shaded {
                        return false;
                    }
                    let clash = pc.iter().any(|&i| {
                        let (nb, m) = adj(i, w, h);
                        nb[..m].iter().any(|&j| {
                            let rj = self.reg[j] as usize;
                            rj != r && cell[j] == SH && mask[rj] == 1 << p.k
                        })
                    });
                    !clash && !makes_block(&pc, w, h, |j| cell[j] == SH)
                });
                let n = st.pl[r].len();
                if n == 0 {
                    return false;
                }
                changed |= n != before;
                for p in &st.pl[r] {
                    for &c in &p.c {
                        cnt[c as usize] += 1;
                    }
                }
                for &c in cells {
                    let c = c as usize;
                    let v = if cnt[c] as usize == n {
                        SH
                    } else if cnt[c] == 0 {
                        CL
                    } else {
                        UNK
                    };
                    cnt[c] = 0;
                    if v != UNK && st.cell[c] != v {
                        if st.cell[c] != UNK {
                            return false;
                        }
                        st.cell[c] = v;
                        changed = true;
                    }
                }
            }
            // Three shaded cells of a 2×2 block clear the fourth.
            for by in 0..h - 1 {
                for bx in 0..w - 1 {
                    let t = by * w + bx;
                    let b = [t, t + 1, t + w, t + w + 1];
                    let s = b.iter().filter(|&&j| st.cell[j] == SH).count();
                    if s == 4 {
                        return false;
                    }
                    if s == 3
                        && let Some(&j) = b.iter().find(|&&j| st.cell[j] == UNK)
                    {
                        st.cell[j] = CL;
                        changed = true;
                    }
                }
            }
            if changed {
                continue;
            }
            // Connectivity: shaded cells share one component of non-clear
            // cells, and placements elsewhere are impossible.
            let mut comp = vec![NONE; w * h];
            let mut stack = Vec::new();
            let mut main = NONE;
            let mut ncomp = 0;
            for s in 0..w * h {
                if st.cell[s] == CL || comp[s] != NONE {
                    continue;
                }
                comp[s] = ncomp;
                stack.push(s);
                while let Some(i) = stack.pop() {
                    if st.cell[i] == SH {
                        if main != NONE && main != ncomp {
                            return false;
                        }
                        main = ncomp;
                    }
                    let (nb, m) = adj(i, w, h);
                    for &j in &nb[..m] {
                        if st.cell[j] != CL && comp[j] == NONE {
                            comp[j] = ncomp;
                            stack.push(j);
                        }
                    }
                }
                ncomp += 1;
            }
            if main == NONE || ncomp == 1 {
                return true;
            }
            for ps in st.pl.iter_mut() {
                let before = ps.len();
                ps.retain(|p| comp[p.c[0] as usize] == main);
                if ps.is_empty() {
                    return false;
                }
                changed |= ps.len() != before;
            }
            if !changed {
                return true;
            }
        }
    }

    /// Number of solutions, capped at 2; `None` if the budget ran out.
    fn count(&self, st: St, budget: &mut usize, found: &mut Vec<Vec<u8>>) -> Option<usize> {
        let mut stack = vec![st];
        while let Some(mut s) = stack.pop() {
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            if !self.propagate(&mut s) {
                continue;
            }
            let pick = (0..s.pl.len()).filter(|&r| s.pl[r].len() > 1).min_by_key(|&r| s.pl[r].len());
            let Some(r) = pick else {
                found.push(s.cell);
                if found.len() >= 2 {
                    return Some(2);
                }
                continue;
            };
            for &p in &s.pl[r] {
                let mut t = s.clone();
                t.pl[r] = vec![p];
                stack.push(t);
            }
        }
        Some(found.len())
    }
}

/// Cells a candidate must be able to reach outside its region, and the
/// largest group of shaded cells still looked at for a single way out.
const OPEN_CAP: usize = 12;
const EXIT_CAP: usize = 64;
/// Regions are not mended past this size where another choice exists.
const WIDE: usize = 14;
/// The longest list of placements a neighbour is checked against.
const SUPPORT_CAP: usize = 12;
/// Passes without fewer stuck regions before a new shading, and shadings.
const PATIENCE: usize = 60;
/// Times a region is found open before regions near it are changed too.
const STUBBORN: usize = 1;
/// Cells searched to see that a changed answer is still connected.
const REACH: usize = 4000;
/// With more than one region in this many open, they are all mended before
/// one solve of the whole board.
const BATCH: usize = 10;
const SHADINGS: usize = 4000;

/// Whether placement `p` of kind `k` in region `r` fits beside the other
/// regions' tetrominoes of the answer: no 2×2 block, no equal shape touching.
#[allow(clippy::too_many_arguments)]
fn fits(w: usize, h: usize, p: &[usize; 4], k: u8, r: u32, region: &[u32], sol: &[bool], kinds: &[u8]) -> bool {
    let other = |j: usize| sol[j] && region[j] != r;
    !p.iter().any(|&i| {
        let (nb, m) = adj(i, w, h);
        nb[..m].iter().any(|&j| !p.contains(&j) && other(j) && kinds[region[j] as usize] == k)
    }) && !makes_block(p, w, h, other)
}

/// Regions grown over the clear cells from the tetrominoes, each cell joining
/// the neighbour where it adds the fewest rivals.
fn grow_near(w: usize, h: usize, owner: &[u32], sol: &[bool], kinds: &[u8], rng: &mut Rng) -> Vec<u32> {
    let mut region = owner.to_vec();
    let mut pending: Vec<usize> = Vec::new();
    for (c, &o) in owner.iter().enumerate() {
        if o != NONE {
            let (nb, m) = adj(c, w, h);
            pending.extend(nb[..m].iter().filter(|&&j| owner[j] == NONE));
        }
    }
    while !pending.is_empty() {
        let c = pending.swap_remove(rng.below(pending.len()));
        if region[c] != NONE {
            continue;
        }
        let (nb, m) = adj(c, w, h);
        let mut rs: Vec<u32> = nb[..m].iter().map(|&j| region[j]).filter(|&r| r != NONE).collect();
        rs.sort_unstable();
        rs.dedup();
        rng.shuffle(&mut rs);
        let mut best = (usize::MAX, rs[0]);
        if rs.len() > 1 {
            for &r in &rs {
                region[c] = r;
                let mut k = 0;
                for (kind, off) in orients() {
                    for a in 0..4 {
                        if *kind != SQUARE
                            && let Some(p) = place(w, h, c, off, a)
                            && p.iter().all(|&i| region[i] == r)
                            && fits(w, h, &p, *kind, r, &region, sol, kinds)
                        {
                            k += 1;
                        }
                    }
                }
                if k < best.0 {
                    best = (k, r);
                }
            }
        }
        region[c] = best.1;
        pending.extend(nb[..m].iter().filter(|&&j| region[j] == NONE));
    }
    region
}

/// A solver that only looks around what changed, over an answer it may mend.
/// Every deduction holds for all solutions, so a run from nothing that decides
/// every cell proves the answer unique.
struct Local {
    w: usize,
    h: usize,
    region: Vec<u32>,
    cells_of: Vec<Vec<u32>>,
    /// The answer: shaded cells, and each region's shape.
    sol: Vec<bool>,
    kinds: Vec<u8>,
    cell: Vec<u8>,
    pl: Vec<Vec<Pl>>,
    mask: Vec<u8>,
    queue: Vec<u32>,
    queued: Vec<bool>,
    fresh: Vec<usize>,
    seen: Vec<u32>,
    stamp: u32,
    flood: Vec<usize>,
}

impl Local {
    fn new(w: usize, h: usize, region: Vec<u32>, sol: Vec<bool>, kinds: Vec<u8>) -> Self {
        let n = w * h;
        let nreg = kinds.len();
        let mut cells_of = vec![Vec::new(); nreg];
        for (i, &r) in region.iter().enumerate() {
            cells_of[r as usize].push(i as u32);
        }
        Local {
            w,
            h,
            region,
            cells_of,
            sol,
            kinds,
            cell: vec![UNK; n],
            pl: vec![Vec::new(); nreg],
            mask: vec![15; nreg],
            queue: Vec::new(),
            queued: vec![false; nreg],
            fresh: Vec::new(),
            seen: vec![0; n],
            stamp: 0,
            flood: Vec::new(),
        }
    }

    fn enqueue(&mut self, r: usize) {
        if !self.queued[r] {
            self.queued[r] = true;
            self.queue.push(r as u32);
        }
    }

    /// Forget what is known of region `r` and list all its placements.
    fn reset(&mut self, r: usize) {
        for &c in &self.cells_of[r] {
            self.cell[c as usize] = UNK;
        }
        let mut pl = std::mem::take(&mut self.pl[r]);
        pl.clear();
        for &c in &self.cells_of[r] {
            for (k, off) in orients() {
                if *k != SQUARE
                    && let Some(p) = place(self.w, self.h, c as usize, off, 0)
                    && p.iter().all(|&i| self.region[i] == r as u32)
                {
                    pl.push(Pl { c: p.map(|i| i as u32), k: *k });
                }
            }
        }
        self.pl[r] = pl;
        self.mask[r] = 15;
        self.enqueue(r);
    }

    fn set(&mut self, c: usize, v: u8) -> bool {
        if self.cell[c] == v {
            return true;
        }
        if self.cell[c] != UNK {
            return false;
        }
        self.cell[c] = v;
        self.fresh.push(c);
        true
    }

    /// Whether a placement can still join the rest: from it, past cells that
    /// are not clear and not of its region, [`OPEN_CAP`] cells are reachable.
    fn open(&mut self, p: &[usize; 4], r: u32) -> bool {
        let want = OPEN_CAP.min(4 * self.cells_of.len());
        self.stamp += 1;
        self.flood.clear();
        for &i in p {
            self.seen[i] = self.stamp;
            self.flood.push(i);
        }
        let mut at = 0;
        while at < self.flood.len() && self.flood.len() < want {
            let (nb, m) = adj(self.flood[at], self.w, self.h);
            at += 1;
            for &j in &nb[..m] {
                if self.seen[j] != self.stamp && self.cell[j] != CL && self.region[j] != r {
                    self.seen[j] = self.stamp;
                    self.flood.push(j);
                }
            }
        }
        self.flood.len() >= want
    }

    /// A group of shaded cells with one way out takes it; with none it must
    /// be everything.
    fn exit(&mut self, s: usize) -> bool {
        let total = 4 * self.cells_of.len();
        self.stamp += 1;
        self.flood.clear();
        self.flood.push(s);
        self.seen[s] = self.stamp;
        let mut way = None;
        let mut at = 0;
        while at < self.flood.len() {
            if self.flood.len() > EXIT_CAP {
                return true;
            }
            let (nb, m) = adj(self.flood[at], self.w, self.h);
            at += 1;
            for &j in &nb[..m] {
                if self.seen[j] == self.stamp || self.cell[j] == CL {
                    continue;
                }
                if self.cell[j] == SH {
                    self.seen[j] = self.stamp;
                    self.flood.push(j);
                } else if way.is_some_and(|x| x != j) {
                    return true;
                } else {
                    way = Some(j);
                }
            }
        }
        match way {
            _ if self.flood.len() >= total => true,
            Some(j) => self.set(j, SH),
            None => false,
        }
    }

    /// What follows from the cells just decided.
    fn follow(&mut self) -> bool {
        let (w, h) = (self.w, self.h);
        while let Some(c) = self.fresh.pop() {
            let (x, y) = (c % w, c / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    self.enqueue(self.region[ny * w + nx] as usize);
                }
            }
            let (nb, m) = adj(c, w, h);
            if self.cell[c] == SH {
                for by in y.saturating_sub(1)..=y.min(h - 2) {
                    for bx in x.saturating_sub(1)..=x.min(w - 2) {
                        let t = by * w + bx;
                        let b = [t, t + 1, t + w, t + w + 1];
                        match b.iter().filter(|&&j| self.cell[j] == SH).count() {
                            4 => return false,
                            3 => {
                                if let Some(&j) = b.iter().find(|&&j| self.cell[j] == UNK)
                                    && !self.set(j, CL)
                                {
                                    return false;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                if !self.exit(c) {
                    return false;
                }
            } else {
                for &j in &nb[..m] {
                    if self.cell[j] == SH && !self.exit(j) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Whether every region beside `p` still has a placement that goes with
    /// it: no equal shape touching, no 2×2 block.
    fn supported(&self, p: &[usize; 4], k: u8, r: usize) -> bool {
        let (w, h) = (self.w, self.h);
        let mut beside = [usize::MAX; 16];
        let mut n = 0;
        for &i in p {
            let (x, y) = (i % w, i / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let q = self.region[ny * w + nx] as usize;
                    if q != r && n < beside.len() && !beside[..n].contains(&q) {
                        beside[n] = q;
                        n += 1;
                    }
                }
            }
        }
        beside[..n].iter().all(|&q| {
            let rest = &self.pl[q];
            rest.is_empty()
                || rest.len() > SUPPORT_CAP
                || rest.iter().any(|o| {
                    let oc = o.c.map(|c| c as usize);
                    let touches = o.k == k
                        && oc.iter().any(|&i| {
                            let (nb, m) = adj(i, w, h);
                            nb[..m].iter().any(|j| p.contains(j))
                        });
                    !touches && !makes_block(&oc, w, h, |j| p.contains(&j) || self.cell[j] == SH)
                })
        })
    }

    /// Drop the placements of region `r` that no longer fit and decide the
    /// cells the rest agree on.
    fn revise(&mut self, r: usize) -> bool {
        let (w, h) = (self.w, self.h);
        let shaded = self.cells_of[r].iter().filter(|&&c| self.cell[c as usize] == SH).count();
        let mut pl = std::mem::take(&mut self.pl[r]);
        let before = pl.len();
        crate::work::tick(before + 1);
        pl.retain(|p| {
            let pc = p.c.map(|c| c as usize);
            if pc.iter().any(|&c| self.cell[c] == CL) || pc.iter().filter(|&&c| self.cell[c] == SH).count() != shaded {
                return false;
            }
            let clash = pc.iter().any(|&i| {
                let (nb, m) = adj(i, w, h);
                nb[..m].iter().any(|&j| {
                    let rj = self.region[j] as usize;
                    rj != r && self.cell[j] == SH && self.mask[rj] == 1 << p.k
                })
            });
            !clash
                && !makes_block(&pc, w, h, |j| self.cell[j] == SH)
                && self.open(&pc, r as u32)
                && self.supported(&pc, p.k, r)
        });
        let n = pl.len();
        let mask = pl.iter().fold(0u8, |m, p| m | 1 << p.k);
        let mut ok = n > 0;
        // Neighbours look at a short list, and at a single shape.
        let narrowed = mask != self.mask[r] && mask.count_ones() == 1 || n < before && n <= SUPPORT_CAP;
        self.mask[r] = mask;
        for at in 0..self.cells_of[r].len() {
            if !ok {
                break;
            }
            let c = self.cells_of[r][at];
            let in_ = pl.iter().filter(|p| p.c.contains(&c)).count();
            if in_ == n {
                ok = self.set(c as usize, SH);
            } else if in_ == 0 {
                ok = self.set(c as usize, CL);
            }
        }
        self.pl[r] = pl;
        if ok && narrowed {
            for at in 0..self.cells_of[r].len() {
                let (nb, m) = adj(self.cells_of[r][at] as usize, w, h);
                for &j in &nb[..m] {
                    if self.region[j] as usize != r {
                        self.enqueue(self.region[j] as usize);
                    }
                }
            }
        }
        ok
    }

    /// Deduce until nothing changes. False on a contradiction, which only
    /// knowledge left over from before a mend can cause.
    fn run(&mut self) -> bool {
        let mut ok = self.follow();
        let mut at = 0;
        while ok && at < self.queue.len() {
            let r = self.queue[at] as usize;
            at += 1;
            self.queued[r] = false;
            ok = self.revise(r) && self.follow();
        }
        for &r in &self.queue[at..] {
            self.queued[r as usize] = false;
        }
        self.queue.clear();
        self.fresh.clear();
        ok
    }

    /// Solve from nothing; the regions left open.
    fn prove(&mut self) -> Vec<u32> {
        for r in 0..self.pl.len() {
            self.reset(r);
        }
        let ok = self.run();
        debug_assert!(ok, "the answer contradicts itself");
        (0..self.pl.len() as u32).filter(|&r| !ok || self.pl[r as usize].len() != 1).collect()
    }

    /// Placements of region `r` through any of `through` that fit the answer
    /// and what is known.
    fn fitting(&self, through: &[usize], r: u32) -> usize {
        let (w, h) = (self.w, self.h);
        let mut count = 0;
        for &c in through {
            for (k, off) in orients() {
                for a in 0..4 {
                    if *k != SQUARE
                        && let Some(p) = place(w, h, c, off, a)
                        && p.iter().all(|&i| self.region[i] == r && self.cell[i] != CL)
                        && fits(w, h, &p, *k, r, &self.region, &self.sol, &self.kinds)
                    {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    /// Change the board where region `r` is open: move a clear cell (with what
    /// it would cut off) to a neighbouring region. The cells that changed.
    fn mend(&mut self, r: usize, rng: &mut Rng) -> Vec<usize> {
        let (w, h) = (self.w, self.h);
        let own: Vec<usize> = self.cells_of[r].iter().map(|&c| c as usize).collect();
        let outside = |g: &Local, c: usize| {
            let (nb, m) = adj(c, w, h);
            nb[..m].iter().any(|&j| g.region[j] as usize != r)
        };
        let mut border: Vec<usize> = own.iter().copied().filter(|&c| !self.sol[c] && outside(self, c)).collect();
        rng.shuffle(&mut border);
        // Cells of a rival placement first: moving one removes that rival.
        if !self.pl[r].is_empty() {
            let pick = rng.below(self.pl[r].len());
            let n = self.pl[r].len();
            let rival = (0..n).map(|i| self.pl[r][(pick + i) % n].c).find(|c| c.iter().any(|&c| !self.sol[c as usize]));
            if let Some(rival) = rival {
                border.sort_by_key(|&c| !rival.contains(&(c as u32)));
            }
        }
        // The move that gives the fewest new placements in the taking region.
        let mut best: Option<(usize, u32, Vec<usize>)> = None;
        for &c in &border {
            // What stays is what the tetromino reaches without `c`.
            self.stamp += 1;
            self.flood.clear();
            let start = own.iter().copied().find(|&i| self.sol[i]).expect("its tetromino");
            self.seen[c] = self.stamp;
            self.seen[start] = self.stamp;
            self.flood.push(start);
            let mut at = 0;
            while at < self.flood.len() {
                let (nb, m) = adj(self.flood[at], w, h);
                at += 1;
                for &j in &nb[..m] {
                    if self.seen[j] != self.stamp && self.region[j] as usize == r {
                        self.seen[j] = self.stamp;
                        self.flood.push(j);
                    }
                }
            }
            if own.len() - self.flood.len() > MAX_MOVED {
                continue;
            }
            let moved: Vec<usize> = own.iter().copied().filter(|&i| i == c || self.seen[i] != self.stamp).collect();
            let (nb, m) = adj(c, w, h);
            let mut to: Vec<u32> = nb[..m].iter().map(|&j| self.region[j]).filter(|&q| q as usize != r).collect();
            rng.shuffle(&mut to);
            for &q in &to {
                for &x in &moved {
                    self.region[x] = q;
                    self.cell[x] = UNK;
                }
                let wide = self.cells_of[q as usize].len() + moved.len() > WIDE;
                let k = self.fitting(&moved, q) + 1000 * wide as usize;
                for &x in &moved {
                    self.region[x] = r as u32;
                }
                if best.as_ref().is_none_or(|b| k < b.0) {
                    best = Some((k, q, moved.clone()));
                }
            }
            if best.as_ref().is_some_and(|b| b.0 == 0) {
                break;
            }
        }
        // No move without a new rival: rather another tetromino, if one fits.
        if best.as_ref().is_some_and(|b| b.0 > 0) {
            let changed = self.swap(r, rng);
            if !changed.is_empty() {
                return changed;
            }
        }
        if let Some((_, q, moved)) = best {
            for &x in &moved {
                self.region[x] = q;
                self.cells_of[q as usize].push(x as u32);
            }
            self.cells_of[r].retain(|&x| self.region[x as usize] == r as u32);
            return moved;
        }
        self.swap(r, rng)
    }

    /// Where no cell of `r` can leave: take another placement as its
    /// tetromino, if the answer stays one.
    fn swap(&mut self, r: usize, rng: &mut Rng) -> Vec<usize> {
        let (w, h) = (self.w, self.h);
        let old: Vec<usize> = self.cells_of[r].iter().map(|&c| c as usize).filter(|&c| self.sol[c]).collect();
        let mut all = self.pl[r].clone();
        rng.shuffle(&mut all);
        for p in all {
            let pc = p.c.map(|c| c as usize);
            // The list may be from before a move out of the region.
            if pc.iter().any(|&c| self.region[c] != r as u32)
                || pc.iter().all(|&c| self.sol[c])
                || !fits(w, h, &pc, p.k, r as u32, &self.region, &self.sol, &self.kinds)
            {
                continue;
            }
            for &c in &old {
                self.sol[c] = false;
            }
            for &c in &pc {
                self.sol[c] = true;
            }
            if self.still_joined(&old, pc[0]) {
                self.kinds[r] = p.k;
                return old.into_iter().chain(pc).collect();
            }
            for &c in &pc {
                self.sol[c] = false;
            }
            for &c in &old {
                self.sol[c] = true;
            }
        }
        Vec::new()
    }

    /// Whether the shaded cells are still one group after those of `old` were
    /// replaced: all that touched them are reached from `from`, within
    /// [`REACH`] cells.
    fn still_joined(&mut self, old: &[usize], from: usize) -> bool {
        let (w, h) = (self.w, self.h);
        let mut want: Vec<usize> = Vec::new();
        for &c in old {
            let (nb, m) = adj(c, w, h);
            want.extend(nb[..m].iter().filter(|&&j| self.sol[j]));
        }
        want.sort_unstable();
        want.dedup();
        let mut left = want.len();
        self.stamp += 1;
        self.flood.clear();
        self.flood.push(from);
        self.seen[from] = self.stamp;
        left -= want.binary_search(&from).is_ok() as usize;
        let mut at = 0;
        while left > 0 && at < self.flood.len() && at < REACH {
            let (nb, m) = adj(self.flood[at], w, h);
            at += 1;
            for &j in &nb[..m] {
                if self.seen[j] != self.stamp && self.sol[j] {
                    self.seen[j] = self.stamp;
                    self.flood.push(j);
                    left -= want.binary_search(&j).is_ok() as usize;
                }
            }
        }
        left == 0
    }

    /// Forget the regions around `changed` and deduce them afresh.
    fn again(&mut self, changed: &[usize]) -> bool {
        let (w, h) = (self.w, self.h);
        let mut near: Vec<u32> = Vec::new();
        for &c in changed {
            let (x, y) = (c % w, c / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    near.push(self.region[ny * w + nx]);
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        for &r in &near {
            self.reset(r as usize);
        }
        // Shaded groups beside what was forgotten may have one way out again.
        for &r in &near {
            for at in 0..self.cells_of[r as usize].len() {
                let (nb, m) = adj(self.cells_of[r as usize][at] as usize, w, h);
                for &j in &nb[..m] {
                    if self.cell[j] == SH && !self.exit(j) {
                        self.fresh.clear();
                        return false;
                    }
                }
            }
        }
        self.run()
    }
}

/// Like [`make`], but the board has exactly one solution: it is mended where
/// the solver is stuck until a solve from nothing decides every cell.
fn make_unique(w: usize, h: usize, rng: &mut Rng) -> Result<(Vec<u32>, Vec<bool>), String> {
    for _ in 0..SHADINGS {
        let (owner, kinds) = shade(w, h, rng);
        let sol: Vec<bool> = owner.iter().map(|&o| o != NONE).collect();
        let region = grow_near(w, h, &owner, &sol, &kinds, rng);
        let mut g = Local::new(w, h, region, sol, kinds);
        let (mut best, mut since) = (usize::MAX, 0);
        // Solve from nothing once, then only where the board changes; again
        // from nothing to accept it, or after a contradiction.
        let mut fresh = true;
        let mut times = vec![0u16; g.pl.len()];
        let mut open = g.prove();
        while since < PATIENCE {
            if open.is_empty() {
                if fresh {
                    return Ok((g.region, g.sol));
                }
                (open, fresh) = (g.prove(), true);
                continue;
            }
            if open.len() < best {
                (best, since) = (open.len(), 0);
            } else {
                since += 1;
            }
            rng.shuffle(&mut open);
            let mut broke = false;
            let batch = open.len() > g.pl.len().div_ceil(BATCH);
            for &r in &open {
                if g.pl[r as usize].len() == 1 {
                    continue;
                }
                let mut changed = g.mend(r as usize, rng);
                // A region that stays open may need its surroundings changed.
                times[r as usize] += 1;
                let t = times[r as usize] as usize;
                if t > STUBBORN {
                    let reach = 1 + t / 8;
                    for turn in 0..1 + t / 3 {
                        let c = g.cells_of[r as usize][rng.below(g.cells_of[r as usize].len())] as usize;
                        let x = (c % w + rng.below(2 * reach + 1)).saturating_sub(reach).min(w - 1);
                        let y = (c / w + rng.below(2 * reach + 1)).saturating_sub(reach).min(h - 1);
                        let q = g.region[y * w + x] as usize;
                        changed.extend(if turn % 2 == 0 { g.swap(q, rng) } else { g.mend(q, rng) });
                    }
                }
                if !batch && !changed.is_empty() && !g.again(&changed) {
                    broke = true;
                    break;
                }
            }
            broke |= batch;
            fresh = broke;
            open = if broke {
                g.prove()
            } else {
                (0..g.pl.len() as u32).filter(|&r| g.pl[r as usize].len() != 1).collect()
            };
        }
    }
    Err("no board with one solution was found; try another seed or size".into())
}

struct LitsGame {
    w: usize,
    h: usize,
    region: Vec<u32>,
    nreg: usize,
    sol: Vec<u8>,
    /// 0 empty, 1 shaded, 2 dot.
    state: Vec<u8>,
    /// Shaded cells of each region, and each shaded cell's index there.
    shaded: Vec<Vec<u32>>,
    pos: Vec<u32>,
    /// Each region's shape (0..=3) when it holds exactly one, else [`BAD`].
    kind: Vec<u8>,
    /// Fully shaded 2×2 blocks.
    blocks: usize,
    /// Regions whose shaded count is not four.
    bad: usize,
    /// Regions holding a valid tetromino.
    done: usize,
    /// Side contacts between equal shapes of different regions.
    touch: usize,
    won: bool,
    /// What the current drag sets cells to.
    stroke: u8,
    cursor: Cursor,
}

enum LitsMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl LitsGame {
    fn on(&self, i: usize) -> bool {
        self.state[i] == 1
    }

    /// Full 2×2 blocks containing cell `i`.
    fn blocks_at(&self, i: usize) -> usize {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        let mut n = 0;
        for bx in x.saturating_sub(1)..=x.min(w - 2) {
            for by in y.saturating_sub(1)..=y.min(h - 2) {
                let t = by * w + bx;
                n += (self.on(t) && self.on(t + 1) && self.on(t + w) && self.on(t + w + 1)) as usize;
            }
        }
        n
    }

    /// Contacts between region `r`'s tetromino and equal shapes next to it.
    fn contacts(&self, r: usize) -> usize {
        let k = self.kind[r];
        if k == BAD {
            return 0;
        }
        let mut n = 0;
        for &c in &self.shaded[r] {
            let (nb, m) = adj(c as usize, self.w, self.h);
            for &j in &nb[..m] {
                let rj = self.region[j] as usize;
                n += (rj != r && self.on(j) && self.kind[rj] == k) as usize;
            }
        }
        n
    }

    fn settle(&mut self, r: usize) {
        let s = &self.shaded[r];
        let k = if s.len() == 4 { shape_of(s, self.w) } else { BAD };
        self.kind[r] = if k < SQUARE { k } else { BAD };
        if self.kind[r] != BAD {
            self.done += 1;
            self.touch += self.contacts(r);
        }
    }

    fn unsettle(&mut self, r: usize) {
        if self.kind[r] != BAD {
            self.done -= 1;
            self.touch -= self.contacts(r);
            self.kind[r] = BAD;
        }
    }

    fn connected(&self) -> bool {
        let Some(&start) = self.shaded.iter().find_map(|s| s.first()) else { return false };
        let mut seen = vec![false; self.w * self.h];
        let mut stack = vec![start as usize];
        seen[start as usize] = true;
        let mut count = 1;
        while let Some(i) = stack.pop() {
            let (nb, m) = adj(i, self.w, self.h);
            for &j in &nb[..m] {
                if self.on(j) && !seen[j] {
                    seen[j] = true;
                    count += 1;
                    stack.push(j);
                }
            }
        }
        count == 4 * self.nreg
    }

    fn check(&mut self) {
        self.won = self.blocks == 0 && self.bad == 0 && self.touch == 0 && self.done == self.nreg && self.connected();
    }

    fn recount(&mut self) {
        for s in self.shaded.iter_mut() {
            s.clear();
        }
        for i in 0..self.state.len() {
            if self.on(i) {
                let s = &mut self.shaded[self.region[i] as usize];
                self.pos[i] = s.len() as u32;
                s.push(i as u32);
            }
        }
        self.kind.iter_mut().for_each(|k| *k = BAD);
        (self.done, self.touch, self.blocks) = (0, 0, 0);
        self.bad = self.shaded.iter().filter(|s| s.len() != 4).count();
        for r in 0..self.nreg {
            self.settle(r);
        }
        let (w, h) = (self.w, self.h);
        for by in 0..h - 1 {
            for bx in 0..w - 1 {
                let t = by * w + bx;
                self.blocks += (self.on(t) && self.on(t + 1) && self.on(t + w) && self.on(t + w + 1)) as usize;
            }
        }
        self.check();
    }

    /// A press on cell `i`: the left button shades or clears it, the right one
    /// sets or removes a dot.
    fn click(&self, i: usize, button: Button) -> Act<LitsMove> {
        let new = match button {
            Button::Left => (self.state[i] != 1) as u8,
            Button::Right => 2 * (self.state[i] != 2) as u8,
            Button::Middle => return Act::None,
        };
        Act::Move(LitsMove::Set(i as u32, new))
    }

    fn paint(&self, x: f32, y: f32) -> Act<LitsMove> {
        match cell_at(x, y, self.w, self.h) {
            Some(i) if self.state[i] != self.stroke => Act::Move(LitsMove::Set(i as u32, self.stroke)),
            _ => Act::None,
        }
    }

    fn fill(&self, i: usize, t: &Theme) -> u32 {
        if !self.on(i) {
            return t.cell;
        }
        if self.blocks_at(i) > 0 {
            return t.err;
        }
        match self.kind[self.region[i] as usize] {
            BAD => t.ink,
            k => PALETTE[KIND_COLOUR[k as usize]],
        }
    }
}

impl Rules for LitsGame {
    type Move = LitsMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<LitsMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag from here repeats what the press did.
                if let Act::Move(LitsMove::Set(_, new)) = act {
                    self.stroke = new;
                }
                act.or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, button } if button != Button::Middle => self.paint(x, y),
            _ => Act::None,
        }
    }

    fn label(&self, mv: &LitsMove) -> Option<String> {
        let LitsMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            1 => "shaded",
            2 => "dot",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: LitsMove) -> LitsMove {
        match mv {
            LitsMove::Set(i, s) => {
                let i = i as usize;
                let old = self.state[i];
                if (old == 1) == (s == 1) {
                    self.state[i] = s;
                    return LitsMove::Set(i as u32, old);
                }
                let r = self.region[i] as usize;
                self.unsettle(r);
                self.bad -= (self.shaded[r].len() != 4) as usize;
                self.blocks -= self.blocks_at(i);
                self.state[i] = s;
                self.blocks += self.blocks_at(i);
                if s == 1 {
                    self.pos[i] = self.shaded[r].len() as u32;
                    self.shaded[r].push(i as u32);
                } else {
                    let p = self.pos[i] as usize;
                    self.shaded[r].swap_remove(p);
                    if let Some(&moved) = self.shaded[r].get(p) {
                        self.pos[moved as usize] = p as u32;
                    }
                }
                self.bad += (self.shaded[r].len() != 4) as usize;
                self.settle(r);
                self.check();
                LitsMove::Set(i as u32, old)
            }
            LitsMove::All(new) => {
                let old = std::mem::replace(&mut self.state, new);
                self.recount();
                LitsMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.won
    }

    fn solve_move(&self) -> LitsMove {
        LitsMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<LitsMove>> {
        crate::game::cell_steps(
            &self.state,
            |i, s| crate::game::mark(self.sol[i] == 1, s, 1, 0),
            |i, v| LitsMove::Set(i as u32, v),
        )
    }

    fn status(&self) -> String {
        format!("{} of {} regions done.", self.done, self.nreg)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s > 1 {
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let on = self.on(y * w + x);
                    let start = x;
                    x += s;
                    while x < x1 && self.on(y * w + x) == on {
                        x += s;
                    }
                    let colour = if on { t.ink } else { t.cell };
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            c.frame(t, w, h);
            self.cursor.draw(v, t, c);
            return;
        }
        for y in y0..y1 {
            let mut x = x0;
            while x < x1 {
                let colour = self.fill(y * w + x, t);
                let start = x;
                x += 1;
                while x < x1 && self.fill(y * w + x, t) == colour {
                    x += 1;
                }
                c.rect(start as f32, y as f32, (x - start) as f32, 1.0, colour);
            }
        }
        if v.scale >= 6.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    if self.state[y * w + x] == 2 {
                        c.disc(x as f32 + 0.5, y as f32 + 0.5, 0.1, t.ink_soft);
                    }
                }
            }
        }
        c.grid(v, t, w, h, 0, 0);
        if v.scale >= 3.0 {
            // Region borders, merged into runs; 2 marks equal shapes touching.
            let kind = |a: usize, b: usize| -> u8 {
                let (ra, rb) = (self.region[a] as usize, self.region[b] as usize);
                if ra == rb {
                    0
                } else if self.on(a) && self.on(b) && self.kind[ra] != BAD && self.kind[ra] == self.kind[rb] {
                    2
                } else {
                    1
                }
            };
            let style = |k: u8| if k == 2 { (0.2, t.err) } else { (0.07, t.grid_bold) };
            for y in y0.max(1)..y1 {
                let mut x = x0;
                while x < x1 {
                    let k = kind((y - 1) * w + x, y * w + x);
                    let start = x;
                    x += 1;
                    while x < x1 && kind((y - 1) * w + x, y * w + x) == k {
                        x += 1;
                    }
                    if k != 0 {
                        let (width, colour) = style(k);
                        c.line(start as f32 - 0.035, y as f32, x as f32 + 0.035, y as f32, width, colour);
                    }
                }
            }
            for x in x0.max(1)..x1 {
                let mut y = y0;
                while y < y1 {
                    let k = kind(y * w + x - 1, y * w + x);
                    let start = y;
                    y += 1;
                    while y < y1 && kind(y * w + x - 1, y * w + x) == k {
                        y += 1;
                    }
                    if k != 0 {
                        let (width, colour) = style(k);
                        c.line(x as f32, start as f32 - 0.035, x as f32, y as f32 + 0.035, width, colour);
                    }
                }
            }
        }
        c.frame(t, w, h);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;
    use crate::cursor::press_at;
    use crate::key;

    /// Check every rule on a region map and a shading.
    fn valid(w: usize, h: usize, region: &[u32], on: &[bool]) -> bool {
        let nreg = region.iter().max().map_or(0, |&m| m as usize + 1);
        let mut cells = vec![Vec::new(); nreg];
        for i in 0..w * h {
            if on[i] {
                cells[region[i] as usize].push(i as u32);
            }
        }
        let kinds: Vec<u8> = cells.iter().map(|c| shape_of(c, w)).collect();
        if kinds.iter().any(|&k| k >= SQUARE) {
            return false;
        }
        for i in 0..w * h {
            let (x, y) = (i % w, i / w);
            if x + 1 < w && y + 1 < h && on[i] && on[i + 1] && on[i + w] && on[i + w + 1] {
                return false;
            }
            let (nb, m) = adj(i, w, h);
            for &j in &nb[..m] {
                let (a, b) = (region[i] as usize, region[j] as usize);
                if on[i] && on[j] && a != b && kinds[a] == kinds[b] {
                    return false;
                }
            }
        }
        let start = (0..w * h).find(|&i| on[i]).unwrap();
        let mut seen = vec![false; w * h];
        let mut stack = vec![start];
        seen[start] = true;
        let mut n = 1;
        while let Some(i) = stack.pop() {
            let (nb, m) = adj(i, w, h);
            for &j in &nb[..m] {
                if on[j] && !seen[j] {
                    seen[j] = true;
                    n += 1;
                    stack.push(j);
                }
            }
        }
        n == 4 * nreg
    }

    /// Region ids relabelled 0.. so that `valid` can count them.
    fn relabel(region: &[u32]) -> Vec<u32> {
        let mut map = std::collections::BTreeMap::new();
        region
            .iter()
            .map(|r| {
                let n = map.len() as u32;
                *map.entry(*r).or_insert(n)
            })
            .collect()
    }

    #[test]
    fn nineteen_orientations_are_recognised() {
        // Each as rows of '#', with the expected kind.
        let shapes: [(&str, u8); 19] = [
            ("####", 1),
            ("#|#|#|#", 1),
            ("#.|#.|##", 0),
            ("###|#..", 0),
            ("##|.#|.#", 0),
            ("..#|###", 0),
            (".#|.#|##", 0),
            ("#..|###", 0),
            ("##|#.|#.", 0),
            ("###|..#", 0),
            ("###|.#.", 2),
            (".#|##|.#", 2),
            (".#.|###", 2),
            ("#.|##|#.", 2),
            (".##|##.", 3),
            ("#.|##|.#", 3),
            ("##.|.##", 3),
            (".#|##|#.", 3),
            ("##|##", SQUARE),
        ];
        assert_eq!(orients().len(), 19);
        let w = 8;
        for (pic, k) in shapes {
            let cells: Vec<u32> = pic
                .split('|')
                .enumerate()
                .flat_map(|(y, row)| {
                    row.chars().enumerate().filter(|c| c.1 == '#').map(move |(x, _)| (y * w + x + 9) as u32)
                })
                .collect();
            assert_eq!(shape_of(&cells, w), k, "{pic}");
        }
        assert_eq!(shape_of(&[0, 1, 2, 4], w), BAD);
        assert_eq!(shape_of(&[0, 1, 9, 10, 11], w), BAD);
    }

    #[test]
    fn solutions_keep_every_rule() {
        for (w, h) in [(4, 4), (6, 6), (8, 8), (15, 12), (40, 30)] {
            for seed in 0..4 {
                let mut rng = Rng::new(seed * 7 + w as u64);
                let (region, sol) = make(w, h, &mut rng);
                assert!(valid(w, h, &relabel(&region), &sol), "{w}x{h} seed {seed}");
            }
        }
    }

    /// All placements of a region by choosing 4 of its cells, independent of `orients`.
    fn brute_count(w: usize, h: usize, region: &[u32]) -> usize {
        let nreg = region.iter().max().unwrap() + 1;
        let mut opts: Vec<Vec<[u32; 4]>> = vec![Vec::new(); nreg as usize];
        for (r, opt) in opts.iter_mut().enumerate() {
            let cells: Vec<u32> = (0..w * h).filter(|&i| region[i] == r as u32).map(|i| i as u32).collect();
            let n = cells.len();
            for a in 0..n {
                for b in a + 1..n {
                    for c in b + 1..n {
                        for d in c + 1..n {
                            let q = [cells[a], cells[b], cells[c], cells[d]];
                            if shape_of(&q, w) < SQUARE {
                                opt.push(q);
                            }
                        }
                    }
                }
            }
        }
        let mut on = vec![false; w * h];
        let mut count = 0;
        // Odometer over the regions' choices.
        let mut idx = vec![0usize; nreg as usize];
        if opts.iter().any(|o| o.is_empty()) {
            return 0;
        }
        loop {
            on.iter_mut().for_each(|v| *v = false);
            for (r, &k) in idx.iter().enumerate() {
                for &c in &opts[r][k] {
                    on[c as usize] = true;
                }
            }
            if valid(w, h, region, &on) {
                count += 1;
            }
            let mut r = 0;
            loop {
                if r == idx.len() {
                    return count;
                }
                idx[r] += 1;
                if idx[r] < opts[r].len() {
                    break;
                }
                idx[r] = 0;
                r += 1;
            }
        }
    }

    #[test]
    fn small_boards_are_unique_by_brute_force() {
        for (w, h) in [(4, 4), (5, 4), (5, 5), (6, 5)] {
            for seed in 0..6 {
                let mut rng = Rng::new(seed * 13 + w as u64 * 3 + h as u64);
                let (region, sol) = make(w, h, &mut rng);
                let region = relabel(&region);
                assert!(valid(w, h, &region, &sol));
                assert_eq!(brute_count(w, h, &region), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn solver_counts_agree_with_brute_force_on_loose_regions() {
        for seed in 0..40 {
            let (w, h) = (5, 4 + seed as usize % 2);
            let mut rng = Rng::new(seed);
            let (owner, kinds) = shade(w, h, &mut rng);
            let region = grow(w, h, &owner, &mut rng);
            let solver = Solver::new(w, h, &region, kinds.len());
            let mut st = solver.initial();
            let count = if solver.propagate(&mut st) {
                solver.count(st, &mut usize::MAX.clone(), &mut Vec::new()).unwrap()
            } else {
                0
            };
            assert_eq!(count, brute_count(w, h, &region).min(2), "seed {seed}");
        }
    }

    #[test]
    fn proofs_hold_for_presets_within_the_limit() {
        for (w, h) in [(6, 6), (8, 8), (10, 10), (15, 12), (16, 15)] {
            for seed in 0..3 {
                let mut rng = Rng::new(seed + 100 * w as u64);
                let (region, _) = make(w, h, &mut rng);
                let region = relabel(&region);
                let nreg = *region.iter().max().unwrap() as usize + 1;
                let solver = Solver::new(w, h, &region, nreg);
                let mut st = solver.initial();
                assert!(solver.propagate(&mut st));
                assert_eq!(solver.count(st, &mut usize::MAX.clone(), &mut Vec::new()), Some(1), "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("lits", "", "keys").unwrap();
        let d = build(&desc).unwrap();
        let mut game = crate::load("lits", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for (i, &on) in d.sol.iter().enumerate() {
            press_at(&mut *game, d.w, &mut at, i, if on == 1 { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn clicking_the_solution_wins() {
        let desc = Lits.generate(&Params::parse(&SPEC, "w=10,h=10").unwrap(), &mut Rng::new(3)).unwrap();
        let mut game = crate::load("lits", &desc).unwrap();
        // Read the solution back from the description.
        let bits = &desc[2..];
        let on: Vec<usize> = (0..100).filter(|&i| bits[(3 * i + 2) / 8] >> ((3 * i + 2) % 8) & 1 != 0).collect();
        let click = |game: &mut Box<dyn Game>, i: usize, button: Button| {
            let (x, y) = ((i % 10) as f32 + 0.5, (i / 10) as f32 + 0.5);
            game.input(&Input::Down { x, y, button });
            game.input(&Input::Up { x, y, button });
        };
        // A stray dot and a stray shade, removed again.
        let off = (0..100).find(|i| !on.contains(i)).unwrap();
        click(&mut game, off, Button::Right);
        click(&mut game, off, Button::Left);
        for (n, &i) in on.iter().enumerate() {
            assert!(!game.solved());
            click(&mut game, i, Button::Left);
            if n + 1 < on.len() {
                assert!(!game.solved(), "solved before the last cell");
            }
        }
        assert!(!game.solved(), "stray shade still there");
        click(&mut game, off, Button::Left);
        assert!(game.solved(), "{}", game.status());
        assert!(game.status().starts_with(&format!("{} of {}", on.len() / 4, on.len() / 4)));
        click(&mut game, on[0], Button::Left);
        assert!(!game.solved());
    }

    fn unique(w: usize, h: usize, seed: u64) -> (Vec<u32>, Vec<bool>) {
        let (region, sol) = make_unique(w, h, &mut Rng::new(seed)).unwrap();
        let region = relabel(&region);
        assert!(valid(w, h, &region, &sol), "{w}x{h} seed {seed}");
        (region, sol)
    }

    #[test]
    fn with_unique_on_small_boards_have_one_solution() {
        for (w, h) in [(4, 4), (5, 4), (4, 7), (5, 5), (6, 5)] {
            for seed in 0..12 {
                let (region, _) = unique(w, h, seed * 13 + w as u64);
                assert_eq!(brute_count(w, h, &region), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    /// The other solver, searching, finds no second answer.
    #[test]
    fn with_unique_on_larger_boards_are_proved() {
        for (w, h) in [(16, 16), (25, 20), (40, 40), (100, 70), (4, 100)] {
            let (region, _) = unique(w, h, 1);
            let nreg = *region.iter().max().unwrap() as usize + 1;
            let mut g = Local::new(w, h, region.clone(), vec![false; w * h], vec![0; nreg]);
            let (open, done) = crate::work::counted(|| g.prove());
            assert!(open.is_empty(), "{w}x{h}: {} regions open", open.len());
            crate::work::within(done, 400, w * h);
            if w * h <= 500 {
                let solver = Solver::new(w, h, &region, nreg);
                let mut st = solver.initial();
                assert!(solver.propagate(&mut st));
                assert_eq!(solver.count(st, &mut usize::MAX.clone(), &mut Vec::new()), Some(1), "{w}x{h}");
            }
        }
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (params, seed, before) in [
            ("", "s1", 0x756D_2F51u32),
            ("w=4,h=4", "s2", 0x141F_5B66),
            ("w=6,h=6", "s3", 0xE3AE_E62D),
            ("w=15,h=12", "s4", 0xF20F_7E0C),
            ("w=16,h=15", "s5", 0x92E1_33B2),
            ("w=17,h=15", "s6", 0xAE1C_87D9),
            ("w=25,h=20", "s7", 0x17AE_4F70),
            ("w=100,h=70", "s8", 0x5A70_BD87),
            ("w=5,h=40", "s9", 0x687F_5CE8),
        ] {
            let hash = |params: &str| {
                let d = crate::generate("lits", params, seed).unwrap();
                d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
            };
            assert_eq!(hash(params), before, "{params}");
            assert_eq!(hash(&format!("{params},unique=off")), before, "{params}");
        }
    }

    /// Run with `--release -- --ignored --nocapture unique_shape`.
    #[test]
    #[ignore = "a measurement"]
    fn unique_shape() {
        for (w, h) in [(10, 10), (25, 20), (100, 70), (600, 400)] {
            for on in [false, true] {
                let mut rng = Rng::new(5);
                let (region, _) = if on { make_unique(w, h, &mut rng).unwrap() } else { make(w, h, &mut rng) };
                let mut size = std::collections::BTreeMap::new();
                for r in region {
                    *size.entry(r).or_insert(0usize) += 1;
                }
                let mut hist = [0usize; 7];
                for &s in size.values() {
                    hist[match s {
                        4 => 0,
                        5 => 1,
                        6 => 2,
                        7..=8 => 3,
                        9..=11 => 4,
                        12..=14 => 5,
                        _ => 6,
                    }] += 1;
                }
                let pct = hist.map(|c| 100 * c / size.len());
                println!("{w}x{h} on={on}: {} regions; % of size 4,5,6,7-8,9-11,12-14,15+: {pct:?}", size.len());
            }
        }
    }

    #[test]
    fn large_board_is_timed() {
        let start = std::time::Instant::now();
        let mut rng = Rng::new(1);
        let (region, sol) = make(600, 400, &mut rng);
        println!("600x400 in {:.2?}", start.elapsed());
        let shaded = sol.iter().filter(|&&s| s).count();
        assert_eq!(shaded % 4, 0);
        assert!(shaded * 4 > region.len(), "only {shaded} shaded");
        assert!(valid(600, 400, &relabel(&region), &sol));
    }
}
