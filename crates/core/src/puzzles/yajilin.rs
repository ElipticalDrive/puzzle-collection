//! Yajilin: shade some cells and draw one closed loop through the centres of
//! all the others. Shaded cells never touch by a side; a clue cell's number
//! says how many shaded cells lie in its arrow's direction. Clue cells are
//! neither shaded nor on the loop.
//!
//! Generation:
//! 1. The loop is the outline of a random set of the squares between cell
//!    centres, kept a disc: a square joins (or leaves) only where what the
//!    set (or the rest of the plane) touches of its outline is one stretch
//!    holding at least one side, so the outline stays one simple loop.
//!    Squares touching the set by one side go first, which makes thin
//!    branches whose outline passes nearly every cell; if more than a third
//!    of the cells are off the loop, any square bringing cells onto it is
//!    added. Then branch tips are clipped, first where no cell nearby is off
//!    the loop, until about a quarter of the cells are off it.
//! 2. Cells off the loop, in random order: shaded if no neighbour is shaded,
//!    else a clue. A clue's number counts to the board's edge, so to keep
//!    numbers small it looks along at most [`RAY_CAP`] cells; one farther
//!    than that from every edge looks to the nearest. Of the directions
//!    left it takes the one that tells the most (the fewest shadings of
//!    that line agree with its count). A corner of a long side has no short
//!    ray, so there it is shaded and its neighbours are the clues.
//!    No number exceeds [`CLUE_CAP`]: a clue that would looks another way,
//!    or shaded cells of its ray become clues. Boards too wide for that in
//!    both directions ([`sparse`], unproven ones) instead shade each line
//!    along the short side mostly within one stretch of it, at a random
//!    place, and put the clues mostly outside (see [`mark_sparse`]).
//! 3. Up to [`SOLVE_LIMIT`] cells a solver proves the answer unique (cells:
//!    shaded / loop / unknown, edges: line / no line / unknown; clue counts
//!    along a line, shaded cells' neighbours are loop, loop cells have two
//!    lines, no loop closes early, every row and column cut is crossed an
//!    even number of times; then a bounded look-ahead of one assumption).
//!    Where it stalls, shaded cells become clues looking at undecided cells,
//!    and squares near cells whose lines are undecided are toggled so that
//!    some cells leave the loop; then it runs again, a bounded number of
//!    rounds, else a new board. Larger boards accept any valid answer.
//!
//! With the unique setting on, the board is made as in 1 and 2, then mended
//! where [`Solver::settle`] is stuck (a shaded cell becomes a clue, else the
//! loop changes there), going on from what was decided, until a solve from
//! nothing decides everything ([`make_unique`]).
//!
//! Winning is by the rules: counters of clues whose count is off, of
//! touching shaded pairs and of cells that are neither shaded nor crossed by
//! two lines. Only when the last is zero is the loop walked.

use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer, key,
};

pub struct Yajilin;

const MIN_SIDE: usize = 3;
const MAX_SIDE: usize = 1000;
/// Up to this many cells the answer is proven unique.
const SOLVE_LIMIT: usize = 1600;
/// Look-ahead work per proof, in solver steps per cell.
const STEPS_PER_CELL: u64 = 3000;
/// Whole boards tried before an unproven one is accepted.
const ATTEMPTS: usize = 40;
/// Rounds of adding clues and reshaping the loop per board.
const ROUNDS: usize = 60;
/// The unique setting is offered up to this many cells (300x200), which take
/// some seconds.
const UNIQUE_CELLS: usize = 60_000;
/// Boards tried with the unique setting, and rounds of mending on each.
const UNIQUE_ATTEMPTS: usize = 40;
const UNIQUE_ROUNDS: usize = 150;
/// How far one assumption is followed by [`Solver::settle`].
const PROBE_STEPS: u64 = 40;
/// No two places mended in one round are nearer than this.
const MEND_APART: usize = 2;
/// How far around a changed loop [`make_unique`] forgets what was decided.
const FORGET: usize = 3;
/// A clue looks along at most this many cells where one of its directions
/// is that short, else along its shortest.
const RAY_CAP: usize = 12;
/// No clue's number is larger, on any board.
const CLUE_CAP: usize = 9;
/// The loud stretch of a line on a [`sparse`] board is at least a
/// `1 / LOUD_MIN` of the line, plus up to a `1 / LOUD_SPREAD` of it.
const LOUD_MIN: usize = 4;
const LOUD_SPREAD: usize = 4;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;

static UNIQUE: [&str; 2] = ["off", "on"];

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 7),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

// Solution cell kinds; a clue is `CLUE + direction`.
const LOOP_CELL: u8 = 0;
const SHADED: u8 = 1;
const CLUE: u8 = 2;

// Edge states (solver and play).
const UNK: u8 = 0;
const YES: u8 = 1;
const NO: u8 = 2;
// Solver cell states (UNK as above).
const SH: u8 = 1;
const LP: u8 = 2;
const CL: u8 = 3;

/// Directions: right, down, left, up.
const DIRS: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// The edge id and the neighbour on side `d` of cell `i`, if inside the grid.
/// The right edge of `i` is `2i`, its down edge `2i + 1`.
fn side(w: usize, h: usize, i: usize, d: usize) -> Option<(usize, usize)> {
    let (x, y) = (i % w, i / w);
    match d {
        0 if x + 1 < w => Some((2 * i, i + 1)),
        1 if y + 1 < h => Some((2 * i + 1, i + w)),
        2 if x > 0 => Some((2 * (i - 1), i - 1)),
        3 if y > 0 => Some((2 * (i - w) + 1, i - w)),
        _ => None,
    }
}

/// The two cells of edge `e`.
fn ends(w: usize, e: usize) -> (usize, usize) {
    let i = e / 2;
    (i, if e & 1 == 0 { i + 1 } else { i + w })
}

fn edge_exists(w: usize, h: usize, e: usize) -> bool {
    let i = e / 2;
    if e & 1 == 0 { i % w + 1 < w } else { i / w + 1 < h }
}

/// The cells a clue at `i` looking in direction `d` sees, nearest first.
fn ray(w: usize, h: usize, i: usize, d: usize) -> impl Iterator<Item = usize> {
    let (dx, dy) = DIRS[d];
    let (mut x, mut y) = ((i % w) as isize, (i / w) as isize);
    std::iter::from_fn(move || {
        x += dx;
        y += dy;
        (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h).then(|| y as usize * w + x as usize)
    })
}

/// The number of cells in [`ray`].
fn ray_len(w: usize, h: usize, i: usize, d: usize) -> usize {
    let (x, y) = (i % w, i / w);
    [w - 1 - x, h - 1 - y, x, y][d]
}

/// The longest ray a clue at `i` may look along: [`RAY_CAP`], or its
/// shortest where all are longer.
fn reach(w: usize, h: usize, i: usize) -> usize {
    let shortest = (0..4).map(|d| ray_len(w, h, i, d)).filter(|&len| len > 0).min();
    shortest.unwrap_or(0).max(RAY_CAP)
}

/// Whether `i` is a corner with no ray within [`RAY_CAP`]: never a clue.
fn far_corner(w: usize, h: usize, i: usize) -> bool {
    let (x, y) = (i % w, i / w);
    (x == 0 || x == w - 1) && (y == 0 || y == h - 1) && reach(w, h, i) > RAY_CAP
}

/// Whether the board is unproven and has cells so far from every edge that a
/// ray of ordinary shading could count more than [`CLUE_CAP`].
fn sparse(w: usize, h: usize) -> bool {
    w * h > SOLVE_LIMIT && (w.min(h) - 1) / 2 > 2 * CLUE_CAP
}

fn is_clue(k: u8) -> bool {
    k >= CLUE
}

impl Puzzle for Yajilin {
    fn id(&self) -> &'static str {
        "yajilin"
    }
    fn name(&self) -> &'static str {
        "Yajilin"
    }
    fn blurb(&self) -> &'static str {
        "Shade cells that never touch and draw one loop through all the other cells; \
         each arrow clue counts the shaded cells in its direction."
    }
    fn help(&self) -> &'static str {
        "Click a cell to shade it (again to clear it); right-click it to mark it as not shaded. \
         Click the border between two cells to draw a line across it, right-click it to mark \"no line\"; \
         drag from cell to cell to draw the loop (dragging over lines removes them). \
         Shaded cells may not touch by a side, every other white cell is visited once by a single closed loop, \
         and a clue counts the shaded cells in its arrow's direction. \
         With unique solution on (offered up to 60000 cells, 300x200) there is exactly one solution, found by \
         deduction with some looking ahead. With it off, the same holds for boards up to 1600 cells (40x40) \
         save for a rare one, and on larger boards any answer that keeps the rules wins. No clue's number is above 9. \
         Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it; W, A, S and D draw or lift \
         the line from its cell up, left, down and right."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("6x6", "w=6,h=6,unique=on"),
            ("7x7", "w=7,h=7,unique=on"),
            ("10x10", "w=10,h=10,unique=on"),
            ("14x12", "w=14,h=12,unique=on"),
            ("25x20", "w=25,h=20,unique=on"),
            ("100x70", "w=100,h=70,unique=on"),
            ("600x400", "w=600,h=400,unique=off"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        if p.usize("w") * p.usize("h") > UNIQUE_CELLS {
            p.set("unique", 0);
        }
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (kind, sol) =
            if p.get("unique") == 1 && w * h <= UNIQUE_CELLS { make_unique(w, h, rng)? } else { make_board(w, h, rng) };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        for i in 0..w * h {
            let mut b = kind[i];
            if sol[2 * i] == YES {
                b |= 8;
            }
            if sol[2 * i + 1] == YES {
                b |= 16;
            }
            out.u8(b);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

// ---------------------------------------------------------------------------
// Generation

/// A board: per cell its kind, per edge YES or UNK.
fn make_board(w: usize, h: usize, rng: &mut Rng) -> (Vec<u8>, Vec<u8>) {
    let n = w * h;
    let tables = InfoTables::new(w.max(h));
    let mut last = None;
    for _ in 0..ATTEMPTS {
        let blob = Blob::grow(w, h, rng);
        let mut kind = vec![LOOP_CELL; n];
        let mut off: Vec<usize> = (0..n).filter(|&i| !blob.on_loop(i)).collect();
        rng.shuffle(&mut off);
        for &i in &off {
            kind[i] = CLUE;
        }
        if sparse(w, h) {
            mark_sparse(w, h, &mut kind, &off, &tables, rng);
        } else {
            for &i in &off {
                mark_off(w, h, &mut kind, i, &tables, rng);
            }
        }
        let mut blob = blob;
        if n > SOLVE_LIMIT {
            cap_counts(w, h, &mut kind, &tables, rng);
            return (kind, blob.edges());
        }
        for _ in 0..ROUNDS {
            cap_counts(w, h, &mut kind, &tables, rng);
            let want = clue_counts(w, h, &kind);
            let (cell, edge) = {
                let mut s = Solver::new(w, h, &kind, &want);
                if s.solve(STEPS_PER_CELL * n as u64) {
                    return (kind, blob.edges());
                }
                (s.cell, s.edge)
            };
            let clued = add_clues(w, h, &mut kind, &cell, &tables, rng);
            if !reshape(&mut blob, &mut kind, &cell, &edge, &tables, rng) && !clued {
                break;
            }
        }
        cap_counts(w, h, &mut kind, &tables, rng);
        last = Some((kind, blob.edges()));
    }
    last.expect("at least one attempt")
}

/// A board with exactly one solution, proven by [`Solver::settle`]: one made
/// as without the setting, then mended where the solver is stuck, going on
/// from what it had decided, until a solve from nothing decides everything.
fn make_unique(w: usize, h: usize, rng: &mut Rng) -> Result<(Vec<u8>, Vec<u8>), String> {
    let n = w * h;
    let tables = InfoTables::new(w.max(h));
    for _ in 0..UNIQUE_ATTEMPTS {
        let mut blob = Blob::grow(w, h, rng);
        let mut kind = vec![LOOP_CELL; n];
        let mut off: Vec<usize> = (0..n).filter(|&i| !blob.on_loop(i)).collect();
        rng.shuffle(&mut off);
        for &i in &off {
            kind[i] = CLUE;
        }
        if sparse(w, h) {
            mark_sparse(w, h, &mut kind, &off, &tables, rng);
        } else {
            for &i in &off {
                mark_off(w, h, &mut kind, i, &tables, rng);
            }
        }
        cap_counts(w, h, &mut kind, &tables, rng);
        let mut sol = blob.edges();
        // What the solver knows of the board as it now is.
        let mut cell = vec![UNK; n];
        let mut edge = vec![UNK; 2 * n];
        let mut fresh = true;
        let (mut least, mut stale) = (usize::MAX, 0);
        for _ in 0..UNIQUE_ROUNDS {
            let was_fresh = fresh;
            let want = clue_counts(w, h, &kind);
            {
                let mut s = Solver::new(w, h, &kind, &want);
                if !fresh {
                    for i in 0..n {
                        if cell[i] != UNK && s.cell[i] == UNK {
                            s.set_cell(i, cell[i]).expect("true of the answer");
                        }
                    }
                    for e in 0..2 * n {
                        if edge[e] != UNK && s.edge[e] == UNK {
                            s.set_edge(e, edge[e]).expect("true of the answer");
                        }
                    }
                }
                let sound = s.settle();
                assert!(sound, "the answer is a solution");
                if s.done() {
                    if fresh {
                        return Ok((kind, sol));
                    }
                    cell.fill(UNK);
                    edge.fill(UNK);
                    fresh = true;
                    continue;
                }
                cell.copy_from_slice(&s.cell);
                edge.copy_from_slice(&s.edge);
            }
            // No progress for some rounds: reach farther for the loop.
            let left = cell.iter().chain(&edge).filter(|&&v| v == UNK).count();
            if was_fresh {
                least = usize::MAX;
            }
            if left < least {
                (least, stale) = (left, 0);
            } else {
                stale += 1;
            }
            let before = blob.ins.clone();
            mend(&mut blob, &mut kind, &cell, &edge, (stale / 3).min(2) as isize, &tables, rng);
            cap_counts(w, h, &mut kind, &tables, rng);
            sol = blob.edges();
            // Where the loop changed, forget what was known around.
            for q in (0..before.len()).filter(|&q| before[q] != blob.ins[q]) {
                let (x, y) = (q % blob.sw, q / blob.sw);
                for v in y.saturating_sub(FORGET)..h.min(y + FORGET + 2) {
                    for u in x.saturating_sub(FORGET)..w.min(x + FORGET + 2) {
                        let i = v * w + u;
                        (cell[i], edge[2 * i], edge[2 * i + 1]) = (UNK, UNK, UNK);
                    }
                }
            }
            // Keep only what still holds.
            for i in 0..n {
                let truth = match kind[i] {
                    LOOP_CELL => LP,
                    SHADED => SH,
                    _ => CL,
                };
                if cell[i] != truth {
                    cell[i] = UNK;
                }
            }
            for e in 0..2 * n {
                let truth = if sol[e] == YES { YES } else { NO };
                if edge[e] != truth {
                    edge[e] = UNK;
                }
            }
            fresh = false;
        }
    }
    Err(format!("no {w}x{h} Yajilin board with a unique solution was found"))
}

/// Change the board at places the solver could not decide, apart from each
/// other: a clue looking at an undecided cell, or else the loop.
fn mend(blob: &mut Blob, kind: &mut [u8], cell: &[u8], edge: &[u8], far: isize, t: &InfoTables, rng: &mut Rng) {
    let (w, h) = (blob.w, blob.h);
    let n = w * h;
    let mut open: Vec<usize> = (0..n)
        .filter(|&i| {
            cell[i] == UNK || (cell[i] == LP && (0..4).any(|d| side(w, h, i, d).is_some_and(|(e, _)| edge[e] == UNK)))
        })
        .collect();
    crate::work::tick(n);
    rng.shuffle(&mut open);
    let mut taken = vec![false; n];
    for &u in &open {
        if taken[u] {
            continue;
        }
        let (x, y) = (u % w, u / w);
        for v in y.saturating_sub(MEND_APART)..h.min(y + MEND_APART + 1) {
            for a in x.saturating_sub(MEND_APART)..w.min(x + MEND_APART + 1) {
                taken[v * w + a] = true;
            }
        }
        let shade_open = cell[u] == UNK && kind[u] == SHADED;
        if shade_open && !far_corner(w, h, u) {
            kind[u] = CLUE;
            kind[u] = CLUE + best_direction(w, h, kind, u, t, rng);
            continue;
        }
        if cell[u] == UNK && aim_clue(w, h, kind, cell, u, rng) {
            continue;
        }
        if !twist(blob, kind, u, far, t, rng) {
            twist(blob, kind, u, far + 2, t, rng);
        }
    }
}

/// Make a shaded cell of `u`'s row or column, one the solver has not decided,
/// a clue looking at `u`. What it had decided stays true and derivable.
fn aim_clue(w: usize, h: usize, kind: &mut [u8], cell: &[u8], u: usize, rng: &mut Rng) -> bool {
    let mut made = Vec::new();
    for d in 0..4 {
        let back = (d + 2) % 4;
        for (steps, j) in ray(w, h, u, d).take(RAY_CAP).enumerate() {
            if kind[j] != SHADED || cell[j] != UNK || far_corner(w, h, j) || ray_len(w, h, j, back) > reach(w, h, j) {
                continue;
            }
            // Beyond the cell itself the ray should be short: it tells more.
            let near = steps + ray_len(w, h, j, back) <= 2 * RAY_CAP;
            if near && ray(w, h, j, back).filter(|&k| kind[k] == SHADED).take(CLUE_CAP + 1).count() <= CLUE_CAP {
                made.push((j, back as u8));
            }
        }
    }
    if made.is_empty() {
        return false;
    }
    let (j, d) = made[rng.below(made.len())];
    kind[j] = CLUE + d;
    true
}

/// Toggle a square of the loop near `u` (at most `far` more than touching
/// cells away) that takes some cell off the loop.
fn twist(blob: &mut Blob, kind: &mut [u8], u: usize, far: isize, t: &InfoTables, rng: &mut Rng) -> bool {
    let (w, h) = (blob.w, blob.h);
    let (ux, uy) = ((u % w) as isize, (u / w) as isize);
    let mut cands = Vec::new();
    for sy in uy - 2 - far..=uy + 1 + far {
        for sx in ux - 2 - far..=ux + 1 + far {
            if sx < 0 || sy < 0 || sx as usize >= blob.sw || sy as usize >= blob.sh {
                continue;
            }
            let q = sy as usize * blob.sw + sx as usize;
            // Far from the fault, a square may also bring cells back.
            if blob.fits(sx, sy).is_some() && (far > 3 || blob.frees(q)) {
                cands.push(q);
            }
        }
    }
    if cands.is_empty() {
        return false;
    }
    let q = cands[rng.below(cands.len())];
    let corners = blob.corners(q);
    let before: Vec<bool> = corners.iter().map(|&c| blob.on_loop(c)).collect();
    blob.toggle(q);
    for (k, &c) in corners.iter().enumerate() {
        match (before[k], blob.on_loop(c)) {
            (true, false) => mark_off(w, h, kind, c, t, rng),
            (false, true) => kind[c] = LOOP_CELL,
            _ => {}
        }
    }
    true
}

/// Kind for a cell that has just left the loop: shaded if no neighbour is,
/// else a clue looking the most telling way. A [`far_corner`] is shaded in
/// any case, and its shaded neighbours become clues.
fn mark_off(w: usize, h: usize, kind: &mut [u8], i: usize, t: &InfoTables, rng: &mut Rng) {
    let touching = (0..4).any(|d| side(w, h, i, d).is_some_and(|(_, j)| kind[j] == SHADED));
    if !touching {
        kind[i] = SHADED;
    } else if far_corner(w, h, i) {
        kind[i] = SHADED;
        for d in 0..4 {
            if let Some((_, j)) = side(w, h, i, d)
                && kind[j] == SHADED
            {
                kind[j] = CLUE;
                kind[j] = CLUE + best_direction(w, h, kind, j, t, rng);
            }
        }
    } else {
        kind[i] = CLUE;
        kind[i] = CLUE + best_direction(w, h, kind, i, t, rng);
    }
}

/// Shading for a [`sparse`] board, where `off` are the cells off the loop (in
/// random order), all clues so far. Lines run along the short side, and each
/// has a loud stretch of random place and length, which shades whatever no
/// neighbour forbids. The quiet rest, on either side of it, shades at most
/// [`CLUE_CAP`] cells a side, so its clues can look along their own line to
/// that edge. The other cells are clues: they lie mostly in the quiet parts,
/// which differ from line to line, so no columns or rows stand out.
fn mark_sparse(w: usize, h: usize, kind: &mut [u8], off: &[usize], t: &InfoTables, rng: &mut Rng) {
    let columns = h <= w;
    let (lines, len) = if columns { (w, h) } else { (h, w) };
    let place = |i: usize| if columns { (i % w, i / w) } else { (i / w, i % w) };
    // A stretch may run over an end of its line, where it is cut off.
    let loud: Vec<(usize, usize)> = (0..lines)
        .map(|_| {
            let long = len / LOUD_MIN + rng.below(len / LOUD_SPREAD + 1);
            let end = 1 + rng.below(len + long - 1);
            (end.saturating_sub(long), end.min(len))
        })
        .collect();
    // Shaded cells so far before and after each line's loud stretch.
    let mut used = vec![[0usize; 2]; lines];
    for quiet in [false, true] {
        for &i in off {
            let (line, along) = place(i);
            let (from, to) = loud[line];
            if (along < from || along >= to) != quiet
                || (0..4).any(|d| side(w, h, i, d).is_some_and(|(_, j)| kind[j] == SHADED))
            {
                continue;
            }
            if quiet {
                let used = &mut used[line][(along >= to) as usize];
                if *used == CLUE_CAP {
                    continue;
                }
                *used += 1;
            }
            kind[i] = SHADED;
        }
    }
    // Directions, from the finished shading. A short ray that tells the most;
    // else the smallest number, then the shortest way to the edge.
    let sums = Sums::new(w, h, kind);
    for &i in off {
        if kind[i] == SHADED {
            continue;
        }
        let rays: [(usize, usize); 4] = std::array::from_fn(|d| (ray_len(w, h, i, d), sums.count(i, d)));
        let fits = |d: &usize| rays[*d].0 > 0 && rays[*d].1 <= CLUE_CAP;
        let near = (0..4).filter(fits).filter(|&d| rays[d].0 <= RAY_CAP);
        let best = near
            .max_by(|&a, &b| t.info(rays[a].0, rays[a].1).total_cmp(&t.info(rays[b].0, rays[b].1)))
            .or_else(|| (0..4).filter(|&d| rays[d].0 > 0).min_by_key(|&d| (rays[d].1, rays[d].0)));
        kind[i] = CLUE + best.expect("a board has a ray") as u8;
    }
}

/// Keep every number at [`CLUE_CAP`] or below: such a clue looks another way,
/// or, if no direction allows it, the shaded cells of its ray nearest to it
/// become clues looking on the same way (so they count no more than it does).
/// Shading only shrinks, so no other clue's number grows.
fn cap_counts(w: usize, h: usize, kind: &mut [u8], t: &InfoTables, rng: &mut Rng) {
    let want = clue_counts(w, h, kind);
    let count = |kind: &[u8], i: usize, d: usize| ray(w, h, i, d).filter(|&j| kind[j] == SHADED).count();
    for i in (0..w * h).filter(|&i| want[i] as usize > CLUE_CAP) {
        if count(kind, i, (kind[i] - CLUE) as usize) <= CLUE_CAP {
            continue;
        }
        let counts: [usize; 4] = std::array::from_fn(|d| count(kind, i, d));
        let open: Vec<usize> = (0..4).filter(|&d| ray_len(w, h, i, d) > 0 && counts[d] <= CLUE_CAP).collect();
        if !open.is_empty() {
            let info = |d: usize| t.info(ray_len(w, h, i, d), counts[d]);
            let top = open.iter().map(|&d| info(d)).fold(f64::NEG_INFINITY, f64::max);
            let best: Vec<usize> = open.into_iter().filter(|&d| info(d) > top - 1e-9).collect();
            kind[i] = CLUE + best[rng.below(best.len())] as u8;
            continue;
        }
        let d = (0..4).filter(|&d| ray_len(w, h, i, d) > 0).min_by_key(|&d| counts[d]).expect("a ray");
        kind[i] = CLUE + d as u8;
        for j in ray(w, h, i, d).filter(|&j| kind[j] == SHADED).take(counts[d] - CLUE_CAP).collect::<Vec<_>>() {
            kind[j] = CLUE + d as u8;
        }
    }
}

/// Turn some shaded cells into clues that look at cells the solver could
/// not decide. False if none could be added.
fn add_clues(w: usize, h: usize, kind: &mut [u8], state: &[u8], t: &InfoTables, rng: &mut Rng) -> bool {
    let n = w * h;
    let mut open: Vec<usize> = (0..n).filter(|&i| state[i] == UNK).collect();
    rng.shuffle(&mut open);
    let mut added = 0;
    for &u in open.iter().take(1 + open.len() / 10) {
        if kind[u] == SHADED && !far_corner(w, h, u) && rng.below(2) == 0 {
            // An undecided shaded cell becomes a clue itself.
            kind[u] = CLUE;
            kind[u] = CLUE + best_direction(w, h, kind, u, t, rng);
            added += 1;
            continue;
        }
        // A shaded cell in the same row or column, looking at it.
        let mut cands: Vec<(usize, u8)> = Vec::new();
        for d in 0..4 {
            for j in ray(w, h, u, d) {
                let back = (d + 2) % 4;
                if kind[j] == SHADED && !far_corner(w, h, j) && ray_len(w, h, j, back) <= reach(w, h, j) {
                    cands.push((j, back as u8));
                }
            }
        }
        if cands.is_empty() {
            continue;
        }
        let (j, d) = cands[rng.below(cands.len())];
        kind[j] = CLUE + d;
        added += 1;
    }
    added > 0
}

/// Where the loop's course is undecided, change the loop nearby so that
/// some cells leave it. False if nothing could be changed.
fn reshape(blob: &mut Blob, kind: &mut [u8], cell: &[u8], edge: &[u8], t: &InfoTables, rng: &mut Rng) -> bool {
    let (w, h) = (blob.w, blob.h);
    let n = w * h;
    let mut open: Vec<usize> = (0..n)
        .filter(|&i| cell[i] == LP && (0..4).any(|d| side(w, h, i, d).is_some_and(|(e, _)| edge[e] == UNK)))
        .collect();
    rng.shuffle(&mut open);
    let mut changed = 0;
    for &u in open.iter().take(1 + open.len() / 6) {
        let (ux, uy) = ((u % w) as isize, (u / w) as isize);
        let mut cands = Vec::new();
        for sy in uy - 2..=uy + 1 {
            for sx in ux - 2..=ux + 1 {
                if sx < 0 || sy < 0 || sx as usize >= blob.sw || sy as usize >= blob.sh {
                    continue;
                }
                let q = sy as usize * blob.sw + sx as usize;
                if blob.fits(sx, sy).is_some() && blob.frees(q) {
                    cands.push(q);
                }
            }
        }
        if cands.is_empty() {
            continue;
        }
        let q = cands[rng.below(cands.len())];
        let corners = blob.corners(q);
        let before: Vec<bool> = corners.iter().map(|&c| blob.on_loop(c)).collect();
        blob.toggle(q);
        for (k, &c) in corners.iter().enumerate() {
            match (before[k], blob.on_loop(c)) {
                (true, false) => mark_off(w, h, kind, c, t, rng),
                (false, true) => kind[c] = LOOP_CELL,
                _ => {}
            }
        }
        changed += 1;
    }
    changed > 0
}

/// A set of the squares between cell centres (square (x, y) has the
/// centres of cells (x, y) and (x + 1, y + 1) as corners). It is kept a
/// disc, so its outline is one simple loop through cell centres.
struct Blob {
    w: usize,
    h: usize,
    sw: usize,
    sh: usize,
    ins: Vec<bool>,
    /// Squares in the set around each cell centre: the cell is on the loop
    /// when this is 1 to 3.
    around: Vec<u8>,
    /// Cells off the loop.
    off: usize,
}

impl Blob {
    fn get(&self, x: isize, y: isize) -> bool {
        x >= 0
            && y >= 0
            && (x as usize) < self.sw
            && (y as usize) < self.sh
            && self.ins[y as usize * self.sw + x as usize]
    }

    /// Whether square (x, y) may join (or leave) the set with the set
    /// staying a disc and its outline simple: what the set (or, to leave,
    /// the rest of the plane) touches of the square's outline is one stretch
    /// holding at least one side and not all of it. Returns the number of
    /// the square's sides the set touches.
    fn fits(&self, x: isize, y: isize) -> Option<usize> {
        let want = !self.get(x, y);
        let g = |dx: isize, dy: isize| self.get(x + dx, y + dy) == want;
        let (top, right, bottom, left) = (g(0, -1), g(1, 0), g(0, 1), g(-1, 0));
        let ring = [
            top || left || g(-1, -1),
            top,
            top || right || g(1, -1),
            right,
            right || bottom || g(1, 1),
            bottom,
            bottom || left || g(-1, 1),
            left,
        ];
        let sides = [top, right, bottom, left].iter().filter(|&&b| b).count();
        let starts = (0..8).filter(|&k| ring[k] && !ring[(k + 7) % 8]).count();
        (sides > 0 && starts == 1).then_some(if want { sides } else { 4 - sides })
    }

    fn corners(&self, q: usize) -> [usize; 4] {
        let (x, y, w) = (q % self.sw, q / self.sw, self.w);
        [y * w + x, y * w + x + 1, (y + 1) * w + x, (y + 1) * w + x + 1]
    }

    fn on_loop(&self, c: usize) -> bool {
        (1..4).contains(&self.around[c])
    }

    /// Whether toggling square `q` takes some cell off the loop.
    fn frees(&self, q: usize) -> bool {
        let t = if self.ins[q] { 1 } else { 3 };
        self.corners(q).iter().any(|&c| self.around[c] == t)
    }

    fn toggle(&mut self, q: usize) {
        let add = !self.ins[q];
        self.ins[q] = add;
        for c in self.corners(q) {
            let before = self.on_loop(c);
            if add {
                self.around[c] += 1;
            } else {
                self.around[c] -= 1;
            }
            match (before, self.on_loop(c)) {
                (true, false) => self.off += 1,
                (false, true) => self.off -= 1,
                _ => {}
            }
        }
    }

    fn neighbours(&self, q: usize, out: &mut Vec<u32>) {
        let (x, y, sw) = (q % self.sw, q / self.sw, self.sw);
        if x > 0 {
            out.push((q - 1) as u32);
        }
        if x + 1 < sw {
            out.push((q + 1) as u32);
        }
        if y > 0 {
            out.push((q - sw) as u32);
        }
        if y + 1 < self.sh {
            out.push((q + sw) as u32);
        }
    }

    /// Grow a random disc whose outline passes through most cells, with
    /// about a quarter of them (scattered) off it.
    fn grow(w: usize, h: usize, rng: &mut Rng) -> Blob {
        let (sw, sh) = (w - 1, h - 1);
        let n = w * h;
        let mut b = Blob { w, h, sw, sh, ins: vec![false; sw * sh], around: vec![0; n], off: n };
        let start = rng.below(sw * sh);
        b.toggle(start);
        let mut frontier = Vec::new();
        b.neighbours(start, &mut frontier);
        // Thin growth: squares touching by one side only. A square that
        // fails never passes later, as the set only grows.
        while !frontier.is_empty() {
            let f = rng.below(frontier.len());
            let q = frontier.swap_remove(f) as usize;
            if b.ins[q] || b.fits((q % sw) as isize, (q / sw) as isize) != Some(1) {
                continue;
            }
            b.toggle(q);
            b.neighbours(q, &mut frontier);
        }
        // Then any square that brings cells onto the loop, while too many are off.
        let mut order: Vec<u32> = (0..(sw * sh) as u32).collect();
        while b.off * 3 > n {
            rng.shuffle(&mut order);
            let mut added = false;
            for &q in &order {
                let q = q as usize;
                if b.off * 3 <= n {
                    break;
                }
                if b.ins[q] || b.fits((q % sw) as isize, (q / sw) as isize).is_none() {
                    continue;
                }
                let gain: isize =
                    b.corners(q).iter().map(|&c| (b.around[c] == 0) as isize - (b.around[c] == 3) as isize).sum();
                if gain > 0 {
                    b.toggle(q);
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        // Thin growth leaves almost every cell on the loop, in solid blocks
        // the loop could cross many ways. Clip branch tips (squares held by
        // one side), each freeing two touching cells, first where no cell
        // nearby is off the loop yet, until about a quarter are off it.
        let target = n / 4;
        for radius in [2isize, 1, 0] {
            rng.shuffle(&mut order);
            for &q in &order {
                if b.off >= target {
                    break;
                }
                let q = q as usize;
                if !b.ins[q] || b.fits((q % sw) as isize, (q / sw) as isize) != Some(1) {
                    continue;
                }
                let freed: Vec<usize> = b.corners(q).into_iter().filter(|&c| b.around[c] == 1).collect();
                let lonely = freed.iter().all(|&c| {
                    let (cx, cy) = ((c % w) as isize, (c / w) as isize);
                    (cy - radius..=cy + radius).all(|y| {
                        (cx - radius..=cx + radius).all(|x| {
                            x < 0 || y < 0 || x as usize >= w || y as usize >= h || {
                                let k = y as usize * w + x as usize;
                                freed.contains(&k) || b.on_loop(k)
                            }
                        })
                    })
                });
                if lonely {
                    b.toggle(q);
                }
            }
            if b.off >= target {
                break;
            }
        }
        b
    }

    /// The loop: edges with exactly one set square beside them.
    fn edges(&self) -> Vec<u8> {
        let (w, h) = (self.w, self.h);
        let mut sol = vec![UNK; 2 * w * h];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (xi, yi) = (x as isize, y as isize);
                if x + 1 < w && self.get(xi, yi - 1) != self.get(xi, yi) {
                    sol[2 * i] = YES;
                }
                if y + 1 < h && self.get(xi - 1, yi) != self.get(xi, yi) {
                    sol[2 * i + 1] = YES;
                }
            }
        }
        sol
    }
}

/// Logarithms for how much a count tells about a line.
struct InfoTables {
    /// ln of the number of ways to shade a line of `len` cells with no two touching.
    ln_free: Vec<f64>,
    ln_fact: Vec<f64>,
}

impl InfoTables {
    fn new(max: usize) -> InfoTables {
        let mut ln_free = Vec::with_capacity(max + 3);
        let (mut a, mut b) = (1.0f64, 2.0f64);
        for _ in 0..max + 3 {
            ln_free.push(a.ln());
            (a, b) = (b, a + b);
        }
        let mut ln_fact = vec![0.0f64; max + 3];
        for k in 1..max + 3 {
            ln_fact[k] = ln_fact[k - 1] + (k as f64).ln();
        }
        InfoTables { ln_free, ln_fact }
    }

    /// ln(possible shadings) - ln(shadings with `k` shaded) for a line of `len`.
    fn info(&self, len: usize, k: usize) -> f64 {
        let m = (len + 1).saturating_sub(k);
        let ln_with = if k > m { 0.0 } else { self.ln_fact[m] - self.ln_fact[k] - self.ln_fact[m - k] };
        self.ln_free[len] - ln_with
    }
}

/// The direction (among those with cells, within [`reach`]) whose count tells
/// the most.
fn best_direction(w: usize, h: usize, kind: &[u8], i: usize, t: &InfoTables, rng: &mut Rng) -> u8 {
    let mut best = Vec::with_capacity(4);
    let mut top = f64::NEG_INFINITY;
    let reach = reach(w, h, i);
    for d in 0..4 {
        let len = ray_len(w, h, i, d);
        if len == 0 || len > reach {
            continue;
        }
        let k = ray(w, h, i, d).filter(|&j| kind[j] == SHADED).count();
        let v = t.info(len, k);
        if v > top + 1e-9 {
            top = v;
            best.clear();
        }
        if v > top - 1e-9 {
            best.push(d as u8);
        }
    }
    best[rng.below(best.len())]
}

/// Prefix sums of the shading, for the shaded count along any ray.
struct Sums {
    w: usize,
    h: usize,
    /// Shaded cells before x in row y, and before y in column x.
    row: Vec<u32>,
    col: Vec<u32>,
}

impl Sums {
    fn new(w: usize, h: usize, kind: &[u8]) -> Sums {
        let mut row = vec![0u32; (w + 1) * h];
        let mut col = vec![0u32; (h + 1) * w];
        for y in 0..h {
            for x in 0..w {
                let s = (kind[y * w + x] == SHADED) as u32;
                row[y * (w + 1) + x + 1] = row[y * (w + 1) + x] + s;
                col[x * (h + 1) + y + 1] = col[x * (h + 1) + y] + s;
            }
        }
        Sums { w, h, row, col }
    }

    /// The shaded cells seen from `i` in direction `d`.
    fn count(&self, i: usize, d: usize) -> usize {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        let r = &self.row[y * (w + 1)..(y + 1) * (w + 1)];
        let c = &self.col[x * (h + 1)..(x + 1) * (h + 1)];
        (match d {
            0 => r[w] - r[x + 1],
            1 => c[h] - c[y + 1],
            2 => r[x],
            _ => c[y],
        }) as usize
    }
}

/// Each clue's number (0 for other cells).
fn clue_counts(w: usize, h: usize, kind: &[u8]) -> Vec<u32> {
    let sums = Sums::new(w, h, kind);
    (0..w * h).map(|i| if is_clue(kind[i]) { sums.count(i, (kind[i] - CLUE) as usize) as u32 } else { 0 }).collect()
}

// ---------------------------------------------------------------------------
// Solver

type Res = Result<(), ()>;

enum Undo {
    Cell(u32),
    Edge(u32),
    End(u32, u32, u32),
}

struct Solver<'a> {
    w: usize,
    h: usize,
    kind: &'a [u8],
    want: &'a [u32],
    cell: Vec<u8>,
    edge: Vec<u8>,
    /// Lines at each cell.
    yes: Vec<u8>,
    /// At a fragment's end cell: the other end and the fragment's line count.
    end: Vec<u32>,
    flen: Vec<u32>,
    unk_cells: usize,
    lp_cells: usize,
    yes_total: usize,
    /// Lines and undecided edges across each cut (see [`Solver::cut_of`]).
    cut_yes: Vec<u32>,
    cut_unk: Vec<u32>,
    /// Clue cells looking along each row (left/right) and column (up/down).
    row_clues: Vec<Vec<u32>>,
    col_clues: Vec<Vec<u32>>,
    /// Per clue cell: shaded and undecided cells of its ray.
    ray_sh: Vec<u32>,
    ray_unk: Vec<u32>,
    trail: Vec<Undo>,
    /// Work: cells `i`, clues `n + i`.
    queue: Vec<u32>,
    /// Clue and cut work, done when `queue` is empty (each scans a line).
    slow: Vec<u32>,
    queued: Vec<bool>,
    steps: u64,
    scratch: Vec<usize>,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, kind: &'a [u8], want: &'a [u32]) -> Solver<'a> {
        let n = w * h;
        let mut s = Solver {
            w,
            h,
            kind,
            want,
            cell: vec![UNK; n],
            edge: vec![UNK; 2 * n],
            yes: vec![0; n],
            end: vec![0; n],
            flen: vec![0; n],
            unk_cells: 0,
            lp_cells: 0,
            yes_total: 0,
            cut_yes: vec![0; w + h - 2],
            cut_unk: vec![0; w + h - 2],
            row_clues: vec![Vec::new(); h],
            col_clues: vec![Vec::new(); w],
            ray_sh: vec![0; n],
            ray_unk: vec![0; n],
            trail: Vec::new(),
            queue: Vec::new(),
            slow: Vec::new(),
            queued: vec![false; 2 * n + w + h],
            steps: 0,
            scratch: Vec::new(),
        };
        for (i, &k) in kind.iter().enumerate() {
            if is_clue(k) {
                s.cell[i] = CL;
                if (k - CLUE).is_multiple_of(2) {
                    s.row_clues[i / w].push(i as u32);
                } else {
                    s.col_clues[i % w].push(i as u32);
                }
            } else {
                s.unk_cells += 1;
            }
        }
        for (i, &k) in kind.iter().enumerate() {
            if is_clue(k) {
                let open = ray(w, h, i, (k - CLUE) as usize).filter(|&j| !is_clue(kind[j])).count();
                s.ray_unk[i] = open as u32;
            }
        }
        for (e, edge) in s.edge.iter_mut().enumerate().take(2 * n) {
            let (a, b) = ends(w, e);
            if !edge_exists(w, h, e) || is_clue(kind[a]) || is_clue(kind[b]) {
                *edge = NO;
            }
        }
        for e in 0..2 * n {
            if s.edge[e] == UNK {
                let k = s.cut_of(e);
                s.cut_unk[k] += 1;
            }
        }
        for (i, &k) in kind.iter().enumerate() {
            s.push(i);
            if is_clue(k) {
                s.push(n + i);
            }
        }
        for k in 0..w + h - 2 {
            s.push(2 * n + k);
        }
        s
    }

    fn push(&mut self, q: usize) {
        if !self.queued[q] {
            self.queued[q] = true;
            if q < self.w * self.h {
                self.queue.push(q as u32);
            } else {
                self.slow.push(q as u32);
            }
        }
    }

    /// Call `f` with each clue that sees cell `i`.
    fn seeing(&mut self, i: usize, mut f: impl FnMut(&mut Self, usize)) {
        let w = self.w;
        let (x, y) = (i % w, i / w);
        for k in 0..self.row_clues[y].len() {
            let c = self.row_clues[y][k] as usize;
            let cx = c % w;
            let d = self.kind[c] - CLUE;
            if (d == 0 && cx < x) || (d == 2 && cx > x) {
                f(self, c);
            }
        }
        for k in 0..self.col_clues[x].len() {
            let c = self.col_clues[x][k] as usize;
            let cy = c / w;
            let d = self.kind[c] - CLUE;
            if (d == 1 && cy < y) || (d == 3 && cy > y) {
                f(self, c);
            }
        }
    }

    fn set_cell(&mut self, i: usize, v: u8) -> Res {
        let cur = self.cell[i];
        if cur == v {
            return Ok(());
        }
        if cur != UNK {
            return Err(());
        }
        self.trail.push(Undo::Cell(i as u32));
        self.cell[i] = v;
        self.unk_cells -= 1;
        if v == LP {
            self.lp_cells += 1;
        }
        self.push(i);
        for d in 0..4 {
            if let Some((_, j)) = side(self.w, self.h, i, d) {
                self.push(j);
            }
        }
        let n = self.w * self.h;
        self.seeing(i, |s, c| {
            s.ray_unk[c] -= 1;
            s.ray_sh[c] += (v == SH) as u32;
            s.push(n + c);
        });
        Ok(())
    }

    fn set_edge(&mut self, e: usize, v: u8) -> Res {
        let cur = self.edge[e];
        if cur == v {
            return Ok(());
        }
        if cur != UNK {
            return Err(());
        }
        let (a, b) = ends(self.w, e);
        if v == NO {
            self.trail.push(Undo::Edge(e as u32));
            self.edge[e] = NO;
            let k = self.cut_of(e);
            self.cut_unk[k] -= 1;
            self.push(a);
            self.push(b);
            self.push_cut(e);
            return Ok(());
        }
        if self.yes[a] >= 2 || self.yes[b] >= 2 || self.cell[a] == SH || self.cell[b] == SH {
            return Err(());
        }
        let (ea, la) = if self.yes[a] == 0 { (a, 0) } else { (self.end[a] as usize, self.flen[a]) };
        let (eb, lb) = if self.yes[b] == 0 { (b, 0) } else { (self.end[b] as usize, self.flen[b]) };
        self.trail.push(Undo::Edge(e as u32));
        self.edge[e] = YES;
        let k = self.cut_of(e);
        self.cut_unk[k] -= 1;
        self.cut_yes[k] += 1;
        self.yes[a] += 1;
        self.yes[b] += 1;
        self.yes_total += 1;
        self.push(a);
        self.push(b);
        self.push_cut(e);
        if ea == b {
            // The loop closes: it must hold every line, and every cell off
            // it is shaded.
            if self.yes_total != la as usize + 1 {
                return Err(());
            }
            for i in 0..self.w * self.h {
                if self.cell[i] == CL {
                    continue;
                }
                if self.yes[i] == 2 {
                    self.set_cell(i, LP)?;
                } else if self.cell[i] == LP {
                    return Err(());
                } else {
                    self.set_cell(i, SH)?;
                }
            }
            return Ok(());
        }
        let len = la + lb + 1;
        for (p, q) in [(ea, eb), (eb, ea)] {
            self.trail.push(Undo::End(p as u32, self.end[p], self.flen[p]));
            self.end[p] = q as u32;
            self.flen[p] = len;
        }
        // Joining the new ends would close a loop that leaves lines or loop
        // cells outside.
        if self.yes_total > len as usize || self.lp_cells > len as usize + 1 {
            let (xa, ya, xb, yb) = (ea % self.w, ea / self.w, eb % self.w, eb / self.w);
            if xa.abs_diff(xb) + ya.abs_diff(yb) == 1 {
                let f = if ya == yb { 2 * ea.min(eb) } else { 2 * ea.min(eb) + 1 };
                if self.edge[f] == UNK {
                    self.set_edge(f, NO)?;
                }
            }
        }
        Ok(())
    }

    fn rollback(&mut self, mark: usize) {
        while self.trail.len() > mark {
            match self.trail.pop().expect("trail entry") {
                Undo::Cell(i) => {
                    let i = i as usize;
                    let v = self.cell[i];
                    if v == LP {
                        self.lp_cells -= 1;
                    }
                    self.seeing(i, |s, c| {
                        s.ray_unk[c] += 1;
                        s.ray_sh[c] -= (v == SH) as u32;
                    });
                    self.cell[i] = UNK;
                    self.unk_cells += 1;
                }
                Undo::Edge(e) => {
                    let e = e as usize;
                    if self.edge[e] == YES {
                        let (a, b) = ends(self.w, e);
                        self.yes[a] -= 1;
                        self.yes[b] -= 1;
                        self.yes_total -= 1;
                        let k = self.cut_of(e);
                        self.cut_yes[k] -= 1;
                    }
                    self.edge[e] = UNK;
                    let k = self.cut_of(e);
                    self.cut_unk[k] += 1;
                }
                Undo::End(i, end, len) => {
                    self.end[i as usize] = end;
                    self.flen[i as usize] = len;
                }
            }
        }
        self.clear_queues();
    }

    fn clear_queues(&mut self) {
        for &q in self.queue.iter().chain(&self.slow) {
            self.queued[q as usize] = false;
        }
        self.queue.clear();
        self.slow.clear();
    }

    fn run(&mut self) -> Res {
        self.run_up_to(u64::MAX)
    }

    /// [`Solver::run`], dropping what is left once `steps` passes `limit`.
    fn run_up_to(&mut self, limit: u64) -> Res {
        let n = self.w * self.h;
        while let Some(q) = self.queue.pop().or_else(|| self.slow.pop()) {
            let q = q as usize;
            self.queued[q] = false;
            self.steps += 1;
            let r = if q < n {
                self.check_cell(q)
            } else if q < 2 * n {
                self.check_clue(q - n)
            } else {
                self.check_cut(q - 2 * n)
            };
            if r.is_err() {
                self.clear_queues();
                return r;
            }
            if self.steps > limit {
                self.clear_queues();
                break;
            }
        }
        Ok(())
    }

    fn check_cell(&mut self, i: usize) -> Res {
        let c = self.cell[i];
        if c == CL {
            return Ok(());
        }
        let (w, h) = (self.w, self.h);
        let mut unk = [0usize; 4];
        let mut nu = 0;
        let mut sh_nb = false;
        for d in 0..4 {
            if let Some((e, j)) = side(w, h, i, d) {
                if self.edge[e] == UNK {
                    unk[nu] = e;
                    nu += 1;
                }
                sh_nb |= self.cell[j] == SH;
            }
        }
        let yes = self.yes[i] as usize;
        match c {
            SH => {
                if yes > 0 || sh_nb {
                    return Err(());
                }
                for &e in &unk[..nu] {
                    self.set_edge(e, NO)?;
                }
                for d in 0..4 {
                    if let Some((_, j)) = side(w, h, i, d)
                        && self.cell[j] != CL
                    {
                        self.set_cell(j, LP)?;
                    }
                }
            }
            LP => {
                if yes > 2 || yes + nu < 2 {
                    return Err(());
                }
                if yes == 2 {
                    for &e in &unk[..nu] {
                        self.set_edge(e, NO)?;
                    }
                } else if yes + nu == 2 {
                    for &e in &unk[..nu] {
                        self.set_edge(e, YES)?;
                    }
                }
            }
            _ => {
                if yes > 0 || sh_nb {
                    self.set_cell(i, LP)?;
                } else if nu < 2 {
                    self.set_cell(i, SH)?;
                }
            }
        }
        Ok(())
    }

    /// The cut edge `e` crosses: vertical cuts `0..w-1`, then horizontal.
    fn cut_of(&self, e: usize) -> usize {
        let (w, i) = (self.w, e / 2);
        if e & 1 == 0 { i % w } else { w - 1 + i / w }
    }

    fn push_cut(&mut self, e: usize) {
        let k = self.cut_of(e);
        self.push(2 * self.w * self.h + k);
    }

    /// A closed loop crosses every line between two columns (or rows) an
    /// even number of times.
    fn check_cut(&mut self, k: usize) -> Res {
        let (w, h) = (self.w, self.h);
        let odd = self.cut_yes[k] % 2 == 1;
        match self.cut_unk[k] {
            0 if odd => Err(()),
            1 => {
                let count = if k < w - 1 { h } else { w };
                let edge = |t: usize| if k < w - 1 { 2 * (t * w + k) } else { 2 * ((k - (w - 1)) * w + t) + 1 };
                let last = (0..count).map(edge).find(|&e| self.edge[e] == UNK).expect("an undecided edge");
                self.set_edge(last, if odd { YES } else { NO })
            }
            _ => Ok(()),
        }
    }

    fn check_clue(&mut self, c: usize) -> Res {
        let d = (self.kind[c] - CLUE) as usize;
        let k = self.want[c] as usize;
        // Too few decided for the line to say anything: not worth reading.
        let (sh, unk) = (self.ray_sh[c] as usize, self.ray_unk[c] as usize);
        if sh < k && sh + unk.saturating_sub(2 * sh) / 2 > k {
            self.steps += ray_len(self.w, self.h, c, d) as u64 / 8;
            return Ok(());
        }
        let mut cells = std::mem::take(&mut self.scratch);
        cells.clear();
        cells.extend(ray(self.w, self.h, c, d));
        self.steps += cells.len() as u64 / 8;
        let st = |s: &Self, p: usize| s.cell[cells[p]];
        let shaded = (0..cells.len()).filter(|&p| st(self, p) == SH).count();
        // Runs of unknown cells, trimmed of cells beside a shaded one.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut room = 0;
        let mut p = 0;
        while p < cells.len() {
            if st(self, p) != UNK {
                p += 1;
                continue;
            }
            let mut q = p;
            while q < cells.len() && st(self, q) == UNK {
                q += 1;
            }
            let a = p + (p > 0 && st(self, p - 1) == SH) as usize;
            let b = q - (q < cells.len() && st(self, q) == SH) as usize;
            if b > a {
                room += (b - a).div_ceil(2);
                runs.push((a, b));
            }
            p = q;
        }
        let r = if shaded > k || shaded + room < k {
            Err(())
        } else if shaded == k {
            let mut r = Ok(());
            for &j in &cells {
                if self.cell[j] == UNK {
                    r = r.and_then(|_| self.set_cell(j, LP));
                }
            }
            r
        } else if shaded + room == k {
            let mut r = Ok(());
            for &(a, b) in &runs {
                if (b - a) % 2 == 1 {
                    for (t, &j) in cells[a..b].iter().enumerate() {
                        let v = if t.is_multiple_of(2) { SH } else { LP };
                        r = r.and_then(|_| self.set_cell(j, v));
                    }
                }
            }
            r
        } else {
            Ok(())
        };
        self.scratch = cells;
        r
    }

    fn done(&self) -> bool {
        self.unk_cells == 0 && self.edge.iter().all(|&e| e != UNK)
    }

    /// Whether assuming `v` for cell or edge `q` fails; `q >= n` is edge `q - n`.
    fn fails(&mut self, q: usize, v: u8) -> bool {
        let n = self.w * self.h;
        let mark = self.trail.len();
        let r = if q < n { self.set_cell(q, v) } else { self.set_edge(q - n, v) }.and_then(|_| self.run());
        self.rollback(mark);
        r.is_err()
    }

    fn open(&self, q: usize) -> bool {
        let n = self.w * self.h;
        if q < n { self.cell[q] == UNK } else { self.edge[q - n] == UNK }
    }

    /// Like [`Solver::fails`], but giving up (false) after [`PROBE_STEPS`].
    fn fails_soon(&mut self, q: usize, v: u8) -> bool {
        let n = self.w * self.h;
        let mark = self.trail.len();
        let r = if q < n { self.set_cell(q, v) } else { self.set_edge(q - n, v) };
        let r = r.and_then(|_| self.run_up_to(self.steps + PROBE_STEPS));
        self.rollback(mark);
        r.is_err()
    }

    /// [`Solver::solve`] for large boards: assumptions are followed a bounded
    /// way, and after the first round only those near something new are
    /// tried. False on a contradiction; else [`Solver::done`] tells whether
    /// the answer is proven.
    fn settle(&mut self) -> bool {
        if self.run().is_err() {
            return false;
        }
        let (w, h) = (self.w, self.h);
        let n = w * h;
        let mut queued = vec![false; 3 * n];
        let mut work = std::collections::VecDeque::new();
        loop {
            for (q, waiting) in queued.iter_mut().enumerate() {
                if self.open(q) {
                    *waiting = true;
                    work.push_back(q as u32);
                }
            }
            let mut forced = false;
            while let Some(q) = work.pop_front() {
                let q = q as usize;
                queued[q] = false;
                let (a, b) = if q < n { (SH, LP) } else { (YES, NO) };
                for (try_v, other) in [(a, b), (b, a)] {
                    crate::work::tick(1);
                    if !self.open(q) || !self.fails_soon(q, try_v) {
                        continue;
                    }
                    forced = true;
                    let mark = self.trail.len();
                    let r = if q < n { self.set_cell(q, other) } else { self.set_edge(q - n, other) };
                    if r.and_then(|_| self.run()).is_err() {
                        return false;
                    }
                    for t in &self.trail[mark..] {
                        let i = match *t {
                            Undo::Cell(i) => i as usize,
                            Undo::Edge(e) => e as usize / 2,
                            Undo::End(..) => continue,
                        };
                        let (x, y) = (i % w, i / w);
                        for v in y.saturating_sub(2)..h.min(y + 3) {
                            for u in x.saturating_sub(2)..w.min(x + 3) {
                                let j = v * w + u;
                                for p in [j, n + 2 * j, n + 2 * j + 1] {
                                    if !queued[p] && self.open(p) {
                                        queued[p] = true;
                                        work.push_back(p as u32);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !forced {
                return true;
            }
        }
    }

    /// Solve by deduction, then by looking one assumption ahead. True when
    /// everything is decided (which proves the answer unique).
    fn solve(&mut self, budget: u64) -> bool {
        if self.run().is_err() {
            return false;
        }
        let n = self.w * self.h;
        loop {
            if self.done() {
                return true;
            }
            let mut progress = false;
            for q in 0..3 * n {
                let open = if q < n { self.cell[q] == UNK } else { self.edge[q - n] == UNK };
                if !open {
                    continue;
                }
                let (a, b) = if q < n { (SH, LP) } else { (YES, NO) };
                for (try_v, other) in [(a, b), (b, a)] {
                    let still = if q < n { self.cell[q] == UNK } else { self.edge[q - n] == UNK };
                    if still && self.fails(q, try_v) {
                        let r = if q < n { self.set_cell(q, other) } else { self.set_edge(q - n, other) };
                        if r.and_then(|_| self.run()).is_err() {
                            return false;
                        }
                        progress = true;
                    }
                }
                if self.steps > budget {
                    return false;
                }
            }
            if !progress {
                return false;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Play

/// Read and check a description.
fn parse(desc: &[u8]) -> Result<YajilinGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(MIN_SIDE, MAX_SIDE)?;
    let h = r.range(MIN_SIDE, MAX_SIDE)?;
    let n = w * h;
    let bytes = r.take(n)?;
    let mut kind = vec![0u8; n];
    let mut sol = vec![UNK; 2 * n];
    for (i, &b) in bytes.iter().enumerate() {
        if b & 7 > CLUE + 3 || b >> 5 != 0 {
            return Err(corrupt());
        }
        kind[i] = b & 7;
        for (bit, e) in [(8, 2 * i), (16, 2 * i + 1)] {
            if b & bit != 0 {
                if !edge_exists(w, h, e) {
                    return Err(corrupt());
                }
                sol[e] = YES;
            }
        }
    }
    let mut loop_cells = 0;
    for i in 0..n {
        let deg = (0..4).filter(|&d| side(w, h, i, d).is_some_and(|(e, _)| sol[e] == YES)).count();
        let ok = match kind[i] {
            LOOP_CELL => deg == 2,
            SHADED => deg == 0 && (0..4).all(|d| side(w, h, i, d).is_none_or(|(_, j)| kind[j] != SHADED)),
            _ => deg == 0,
        };
        if !ok {
            return Err(corrupt());
        }
        loop_cells += (kind[i] == LOOP_CELL) as usize;
    }
    if loop_cells == 0 || walk(w, h, &sol) != Some(loop_cells) {
        return Err(corrupt());
    }
    let want = clue_counts(w, h, &kind);
    let mut row_off = vec![0u32; h + 1];
    let mut col_off = vec![0u32; w + 1];
    for i in 0..n {
        if is_clue(kind[i]) {
            if (kind[i] - CLUE).is_multiple_of(2) {
                row_off[i / w + 1] += 1;
            } else {
                col_off[i % w + 1] += 1;
            }
        }
    }
    for y in 0..h {
        row_off[y + 1] += row_off[y];
    }
    for x in 0..w {
        col_off[x + 1] += col_off[x];
    }
    let mut row_list = vec![0u32; row_off[h] as usize];
    let mut col_list = vec![0u32; col_off[w] as usize];
    let (mut rn, mut cn) = (row_off.clone(), col_off.clone());
    for i in 0..n {
        if is_clue(kind[i]) {
            if (kind[i] - CLUE).is_multiple_of(2) {
                row_list[rn[i / w] as usize] = i as u32;
                rn[i / w] += 1;
            } else {
                col_list[cn[i % w] as usize] = i as u32;
                cn[i % w] += 1;
            }
        }
    }
    let clues = (0..n).filter(|&i| is_clue(kind[i])).count();
    let wrong = (0..n).filter(|&i| is_clue(kind[i]) && want[i] != 0).count();
    let mut g = YajilinGame {
        w,
        h,
        kind,
        want,
        sol,
        row_off,
        row_list,
        col_off,
        col_list,
        mark: vec![0; n],
        edge: vec![UNK; 2 * n],
        deg: vec![0; n],
        have: vec![0; n],
        clues,
        wrong,
        touching: 0,
        bad: n - clues,
        yes_total: 0,
        one_loop: false,
        cursor: Cursor::new(w, h),
        press: None,
        drag_cell: None,
        dragged: false,
        mode: UNK,
    };
    g.refresh();
    Ok(g)
}

/// Follow the lines from the first cell that has one; the number of cells
/// on that loop, or None if it is not a closed loop of degree-2 cells.
fn walk(w: usize, h: usize, e: &[u8]) -> Option<usize> {
    let n = w * h;
    let lines = |i: usize| (0..4).filter_map(move |d| side(w, h, i, d).filter(|&(f, _)| e[f] == YES));
    let start = (0..n).find(|&i| lines(i).next().is_some())?;
    let (mut prev, mut cur, mut len) = (usize::MAX, start, 0);
    loop {
        let mut it = lines(cur);
        let (Some((_, a)), Some((_, b)), None) = (it.next(), it.next(), it.next()) else { return None };
        let next = if a != prev { a } else { b };
        prev = cur;
        cur = next;
        len += 1;
        if cur == start {
            return Some(len);
        }
        if len > n {
            return None;
        }
    }
}

struct YajilinGame {
    w: usize,
    h: usize,
    /// Solution kinds (loop, shaded, clue + direction).
    kind: Vec<u8>,
    /// Each clue's number.
    want: Vec<u32>,
    sol: Vec<u8>,
    /// Clue cells looking along each row (left/right) and column (up/down).
    row_off: Vec<u32>,
    row_list: Vec<u32>,
    col_off: Vec<u32>,
    col_list: Vec<u32>,
    /// Per cell: 0, 1 shaded, 2 dot (not shaded).
    mark: Vec<u8>,
    /// Per edge: UNK, YES (line), NO (cross).
    edge: Vec<u8>,
    deg: Vec<u8>,
    /// Shaded cells each clue sees now.
    have: Vec<u32>,
    clues: usize,
    /// Clues whose count is off.
    wrong: usize,
    /// Pairs of side-adjacent shaded cells.
    touching: usize,
    /// White cells that are not shaded with no lines or unshaded with two.
    bad: usize,
    yes_total: usize,
    /// When `bad` is zero: whether the lines form a single loop.
    one_loop: bool,
    cursor: Cursor,
    press: Option<(f32, f32, Button)>,
    drag_cell: Option<usize>,
    dragged: bool,
    /// What the current drag sets edges to (UNK until decided).
    mode: u8,
}

/// A list of (id, new value): ids below `2n` are edges, the rest cell marks.
type YajilinMove = Vec<(u32, u8)>;

impl YajilinGame {
    fn n(&self) -> usize {
        self.w * self.h
    }

    fn is_bad(&self, i: usize) -> bool {
        !is_clue(self.kind[i]) && if self.mark[i] == 1 { self.deg[i] > 0 } else { self.deg[i] != 2 }
    }

    fn locked(&self, e: usize) -> bool {
        let (a, b) = ends(self.w, e);
        !edge_exists(self.w, self.h, e) || is_clue(self.kind[a]) || is_clue(self.kind[b])
    }

    fn refresh(&mut self) {
        self.one_loop = self.bad == 0 && self.yes_total > 0 && walk(self.w, self.h, &self.edge) == Some(self.yes_total);
    }

    fn solved_now(&self) -> bool {
        self.bad == 0 && self.wrong == 0 && self.touching == 0 && self.one_loop
    }

    /// Change the shaded count of the clues that see cell `i` by `delta`.
    fn recount_clues(&mut self, i: usize, delta: i32) {
        let w = self.w;
        let (x, y) = (i % w, i / w);
        let row = self.row_off[y] as usize..self.row_off[y + 1] as usize;
        let col = self.col_off[x] as usize..self.col_off[x + 1] as usize;
        let cells: Vec<u32> = self.row_list[row].iter().chain(&self.col_list[col]).copied().collect();
        for c in cells {
            let c = c as usize;
            let (cx, cy, d) = (c % w, c / w, self.kind[c] - CLUE);
            let sees = match d {
                0 => cy == y && cx < x,
                1 => cx == x && cy < y,
                2 => cy == y && cx > x,
                _ => cx == x && cy > y,
            };
            if sees {
                let before = self.have[c] != self.want[c];
                self.have[c] = (self.have[c] as i32 + delta) as u32;
                let after = self.have[c] != self.want[c];
                self.wrong = self.wrong + after as usize - before as usize;
            }
        }
    }

    fn set_mark(&mut self, i: usize, v: u8) {
        let old = self.mark[i];
        let bad_before = self.is_bad(i);
        self.mark[i] = v;
        self.bad = self.bad + self.is_bad(i) as usize - bad_before as usize;
        if (old == 1) != (v == 1) {
            let shaded_nb =
                (0..4).filter(|&d| side(self.w, self.h, i, d).is_some_and(|(_, j)| self.mark[j] == 1)).count();
            if v == 1 {
                self.touching += shaded_nb;
                self.recount_clues(i, 1);
            } else {
                self.touching -= shaded_nb;
                self.recount_clues(i, -1);
            }
        }
    }

    fn set_edge(&mut self, e: usize, v: u8) {
        let old = self.edge[e];
        self.edge[e] = v;
        if (old == YES) != (v == YES) {
            let (a, b) = ends(self.w, e);
            for i in [a, b] {
                let before = self.is_bad(i);
                if v == YES {
                    self.deg[i] += 1;
                } else {
                    self.deg[i] -= 1;
                }
                self.bad = self.bad + self.is_bad(i) as usize - before as usize;
            }
            if v == YES {
                self.yes_total += 1;
            } else {
                self.yes_total -= 1;
            }
        }
    }

    /// The edge (if any) or the cell under a point.
    fn hit(&self, x: f32, y: f32) -> Option<Result<usize, usize>> {
        if x < 0.0 || y < 0.0 || x >= self.w as f32 || y >= self.h as f32 {
            return None;
        }
        let (cx, cy) = (x as usize, y as usize);
        let (fx, fy) = (x - cx as f32, y - cy as f32);
        let i = cy * self.w + cx;
        let dists = [1.0 - fx, 1.0 - fy, fx, fy];
        let mut d = 0;
        for k in 1..4 {
            if dists[k] < dists[d] {
                d = k;
            }
        }
        if dists[d] < 0.3
            && let Some((e, _)) = side(self.w, self.h, i, d)
        {
            return Some(Ok(e));
        }
        Some(Err(i))
    }

    fn click(&self, x: f32, y: f32, button: Button) -> Act<YajilinMove> {
        match self.hit(x, y) {
            Some(Ok(e)) => self.click_edge(e, button),
            Some(Err(i)) => self.click_cell(i, button),
            None => Act::None,
        }
    }

    fn click_edge(&self, e: usize, button: Button) -> Act<YajilinMove> {
        if self.locked(e) {
            return Act::None;
        }
        let want = if button == Button::Left { YES } else { NO };
        let v = if self.edge[e] == want { UNK } else { want };
        Act::Move(vec![(e as u32, v)])
    }

    fn click_cell(&self, i: usize, button: Button) -> Act<YajilinMove> {
        if is_clue(self.kind[i]) {
            return Act::None;
        }
        let want = if button == Button::Left { 1 } else { 2 };
        let v = if self.mark[i] == want { 0 } else { want };
        let mut mv = Vec::new();
        if v == 1 {
            // Shading a cell lifts its lines.
            for d in 0..4 {
                if let Some((e, _)) = side(self.w, self.h, i, d)
                    && self.edge[e] == YES
                {
                    mv.push((e as u32, UNK));
                }
            }
        }
        mv.push(((2 * self.n() + i) as u32, v));
        Act::Move(mv)
    }

    /// W, A, S, D: a left click on that side of the cursor's cell. While the
    /// cursor is hidden they only show it, as its own keys do.
    fn side_key(&mut self, code: u32) -> Act<YajilinMove> {
        // In the order of `side`: right, down, left, up.
        let Some(d) = char::from_u32(code).and_then(|c| "dsaw".find(c.to_ascii_lowercase())) else {
            return Act::None;
        };
        let Some(i) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        side(self.w, self.h, i, d).map_or(Act::None, |(e, _)| self.click_edge(e, Button::Left))
    }

    /// Draw (or lift) lines from the drag's last cell to cell `j`, one grid
    /// step at a time (across, then down or up).
    fn drag_to(&mut self, j: usize) -> Act<YajilinMove> {
        let Some(mut i) = self.drag_cell else {
            self.drag_cell = Some(j);
            return Act::None;
        };
        if i == j {
            return Act::None;
        }
        self.dragged = true;
        let w = self.w;
        let mut mv = Vec::new();
        while i != j {
            let (x, y, tx, ty) = (i % w, i / w, j % w, j / w);
            let d = if x < tx {
                0
            } else if x > tx {
                2
            } else if y < ty {
                1
            } else {
                3
            };
            let (e, next) = side(w, self.h, i, d).expect("inside the grid");
            if !self.locked(e) {
                if self.mode == UNK {
                    self.mode = if self.edge[e] == YES { NO } else { YES };
                }
                let v = if self.mode == YES { YES } else { UNK };
                if self.edge[e] != v {
                    mv.push((e as u32, v));
                }
            }
            i = next;
        }
        self.drag_cell = Some(j);
        if mv.is_empty() { Act::None } else { Act::Move(mv) }
    }

    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        crate::game::cell_at(x, y, self.w, self.h)
    }

    fn shade_colour(&self, i: usize, t: &Theme) -> u32 {
        let touching = (0..4).any(|d| side(self.w, self.h, i, d).is_some_and(|(_, j)| self.mark[j] == 1));
        if touching { t.err } else { t.ink }
    }
}

impl Rules for YajilinGame {
    type Move = YajilinMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<YajilinMove> {
        match *input {
            Input::Down { x, y, button } => {
                let hidden = self.cursor.pointer(self.cell_at(x, y));
                if button == Button::Middle {
                    return Act::None.or_redraw(hidden);
                }
                self.press = Some((x, y, button));
                self.drag_cell = if button == Button::Left { self.cell_at(x, y) } else { None };
                self.dragged = false;
                self.mode = UNK;
                Act::None.or_redraw(hidden)
            }
            Input::Drag { x, y, button: Button::Left } if self.press.is_some() => match self.cell_at(x, y) {
                Some(j) => self.drag_to(j),
                None => Act::None,
            },
            Input::Up { .. } => {
                let Some((x, y, button)) = self.press.take() else { return Act::None };
                if self.dragged { Act::None } else { self.click(x, y, button) }
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click_cell(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => self.side_key(code),
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &YajilinMove) -> Option<String> {
        // Shading a cell clears its lines first: the cell, last, says it all.
        let &(id, v) = mv.last()?;
        let (id, n, w) = (id as usize, self.w * self.h, self.w);
        let at = |i: usize| format!("r{}c{}", i / w + 1, i % w + 1);
        if id >= 2 * n {
            let what = match v {
                1 => "shaded",
                2 => "dot",
                _ => "cleared",
            };
            return Some(format!("{} {what}", at(id - 2 * n)));
        }
        if mv.len() > 1 {
            return Some(format!("{} edges changed", mv.len()));
        }
        let what = match v {
            YES => "line",
            NO => "cross",
            _ => "clear",
        };
        let (a, b) = ends(w, id);
        Some(format!("{what} {}-{}", at(a), at(b)))
    }

    fn apply(&mut self, mv: YajilinMove) -> YajilinMove {
        let n = self.n();
        let mut inverse = Vec::with_capacity(mv.len());
        for &(id, v) in &mv {
            let id_u = id as usize;
            if id_u >= 2 * n {
                let i = id_u - 2 * n;
                inverse.push((id, self.mark[i]));
                self.set_mark(i, v);
            } else {
                inverse.push((id, self.edge[id_u]));
                self.set_edge(id_u, v);
            }
        }
        inverse.reverse();
        self.refresh();
        inverse
    }

    fn solved(&self) -> bool {
        self.solved_now()
    }

    fn solve_move(&self) -> YajilinMove {
        let n = self.n();
        let mut mv = Vec::new();
        for e in 0..2 * n {
            if self.edge[e] != self.sol[e] && !self.locked(e) {
                mv.push((e as u32, self.sol[e]));
            }
        }
        for i in 0..n {
            let want = (self.kind[i] == SHADED) as u8;
            if !is_clue(self.kind[i]) && self.mark[i] != want {
                mv.push(((2 * n + i) as u32, want));
            }
        }
        mv
    }

    fn solve_steps(&self) -> Option<Vec<YajilinMove>> {
        let n = self.n();
        let edges = (0..2 * n).filter(|&e| !self.locked(e)).map(|e| {
            let want = crate::game::mark(self.sol[e] == YES, self.edge[e], YES, UNK);
            (e, self.edge[e], want)
        });
        let cells = (0..n).filter(|&i| !is_clue(self.kind[i])).map(|i| {
            let want = crate::game::mark(self.kind[i] == SHADED, self.mark[i], 1, 0);
            (2 * n + i, self.mark[i], want)
        });
        let wrong = edges.chain(cells).filter(|(_, now, want)| now != want);
        Some(crate::game::pieces(wrong.map(|(id, _, want)| (id as u32, want)).collect()))
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} clues right", self.clues - self.wrong, self.clues);
        if self.touching > 0 {
            s.push_str(", shaded cells touch");
        }
        s.push_str(if self.bad > 0 {
            ", loop not finished"
        } else if self.one_loop {
            ", lines form one loop"
        } else {
            ", lines form more than one loop"
        });
        if self.solved_now() {
            s.push_str(". Solved!");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        let detail = s == 1 && v.scale >= DETAIL_SCALE;
        let fill = |i: usize| -> Option<u32> {
            if is_clue(self.kind[i]) {
                Some(t.given)
            } else if self.mark[i] == 1 {
                Some(if detail { self.shade_colour(i, t) } else { t.ink })
            } else if !detail && self.deg[i] > 0 {
                Some(t.accent)
            } else {
                None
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
                if let Some(colour) = colour {
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
        }
        if !detail {
            c.frame(t, w, h);
            self.cursor.draw(v, t, c);
            return;
        }
        c.grid(v, t, w, h, 0, 0);
        // Crosses, lines and dots; lines from the cell left of and above the view too.
        let (lx, ly) = (x0.saturating_sub(1), y0.saturating_sub(1));
        for y in ly..y1 {
            for x in lx..x1 {
                let i = y * w + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                for d in 0..2 {
                    let Some((e, j)) = side(w, h, i, d) else { continue };
                    let (mx, my) = if d == 0 { (cx + 0.5, cy) } else { (cx, cy + 0.5) };
                    if self.edge[e] == YES {
                        let bad = |k: usize| self.deg[k] > 2 || self.mark[k] == 1;
                        let colour = if bad(i) || bad(j) { t.err } else { t.accent };
                        let (ex, ey) = (mx * 2.0 - cx, my * 2.0 - cy);
                        c.line(cx, cy, ex, ey, 0.14, colour);
                    } else if self.edge[e] == NO {
                        let r = 0.08;
                        c.line(mx - r, my - r, mx + r, my + r, 0.035, t.ink_soft);
                        c.line(mx - r, my + r, mx + r, my - r, 0.035, t.ink_soft);
                    }
                }
                if x < x0 || y < y0 {
                    continue;
                }
                if self.deg[i] > 0 {
                    let colour = if self.deg[i] > 2 || self.mark[i] == 1 { t.err } else { t.accent };
                    c.disc(cx, cy, 0.07, colour);
                } else if self.mark[i] == 2 {
                    c.disc(cx, cy, 0.09, t.ink_soft);
                }
            }
        }
        if v.scale < 9.0 {
            self.cursor.draw(v, t, c);
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if !is_clue(self.kind[i]) {
                    continue;
                }
                let d = (self.kind[i] - CLUE) as usize;
                let colour = if self.have[i] > self.want[i] { t.err } else { t.ink };
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let want = self.want[i];
                let size = if want >= 100 { 0.3 } else { 0.46 };
                let (dx, dy) = (DIRS[d].0 as f32, DIRS[d].1 as f32);
                let ((ax, ay), (nx, ny)) = if d.is_multiple_of(2) {
                    ((cx, cy - 0.26), (cx, cy + 0.1))
                } else {
                    ((cx - 0.27, cy), (cx + 0.1, cy))
                };
                c.num(nx, ny, size, colour, want as u64);
                // The arrow: a shaft and two strokes of its head.
                let (l, hl, hw) = (0.17, 0.1, 0.08);
                let (tx, ty) = (ax + dx * l, ay + dy * l);
                c.line(ax - dx * l, ay - dy * l, tx, ty, 0.035, colour);
                for sgn in [-1.0, 1.0] {
                    c.line(tx, ty, tx - dx * hl - dy * hw * sgn, ty - dy * hl + dx * hw * sgn, 0.035, colour);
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
    use crate::{generate, load};

    fn board(w: usize, h: usize, seed: u64) -> (Vec<u8>, Vec<u8>) {
        make_board(w, h, &mut Rng::new(seed))
    }

    /// The rules, checked directly on a solution.
    fn obeys_rules(w: usize, h: usize, kind: &[u8], sol: &[u8]) {
        let n = w * h;
        let want = clue_counts(w, h, kind);
        let mut loop_cells = 0;
        for i in 0..n {
            let deg = (0..4).filter(|&d| side(w, h, i, d).is_some_and(|(e, _)| sol[e] == YES)).count();
            match kind[i] {
                LOOP_CELL => {
                    assert_eq!(deg, 2);
                    loop_cells += 1;
                }
                SHADED => {
                    assert_eq!(deg, 0);
                    for d in 0..4 {
                        assert!(side(w, h, i, d).is_none_or(|(_, j)| kind[j] != SHADED), "shaded cells touch");
                    }
                }
                k => {
                    assert_eq!(deg, 0);
                    let seen = ray(w, h, i, (k - CLUE) as usize).filter(|&j| kind[j] == SHADED).count();
                    assert_eq!(seen as u32, want[i]);
                }
            }
        }
        assert_eq!(walk(w, h, sol), Some(loop_cells), "one loop through every white cell");
    }

    #[test]
    fn solutions_keep_the_rules_and_are_proven() {
        for (w, h) in [(4, 4), (5, 4), (6, 6), (7, 7), (10, 10), (14, 12), (25, 20)] {
            for seed in 0..4 {
                let (kind, sol) = board(w, h, seed);
                obeys_rules(w, h, &kind, &sol);
                let want = clue_counts(w, h, &kind);
                let mut s = Solver::new(w, h, &kind, &want);
                assert!(s.solve(u64::MAX), "{w}x{h} seed {seed}: not proven");
                for i in 0..w * h {
                    let expect = match kind[i] {
                        LOOP_CELL => LP,
                        SHADED => SH,
                        _ => CL,
                    };
                    assert_eq!(s.cell[i], expect);
                }
                for (e, &v) in sol.iter().enumerate() {
                    assert_eq!(s.edge[e] == YES, v == YES);
                }
                let off = (0..w * h).filter(|&i| kind[i] != LOOP_CELL).count();
                if seed == 0 {
                    let clues = (0..w * h).filter(|&i| is_clue(kind[i])).count();
                    println!("{w}x{h}: {off} off the loop, {clues} clues");
                }
            }
        }
    }

    /// Every way to shade and loop the board, by brute force.
    fn count_solutions(w: usize, h: usize, kind: &[u8]) -> usize {
        let n = w * h;
        let want = clue_counts(w, h, kind);
        let free: Vec<usize> = (0..n).filter(|&i| !is_clue(kind[i])).collect();
        let mut shade = vec![false; n];
        let mut total = 0;
        fn rec(k: usize, free: &[usize], shade: &mut [bool], ctx: &dyn Fn(&[bool]) -> usize, w: usize) -> usize {
            if k == free.len() {
                return ctx(shade);
            }
            let i = free[k];
            let mut sum = rec(k + 1, free, shade, ctx, w);
            let left = !i.is_multiple_of(w) && shade[i - 1];
            let up = i >= w && shade[i - w];
            if !left && !up {
                shade[i] = true;
                sum += rec(k + 1, free, shade, ctx, w);
                shade[i] = false;
            }
            sum
        }
        let ctx = |shade: &[bool]| -> usize {
            for i in 0..n {
                if is_clue(kind[i]) {
                    let seen = ray(w, h, i, (kind[i] - CLUE) as usize).filter(|&j| shade[j]).count();
                    if seen as u32 != want[i] {
                        return 0;
                    }
                }
            }
            let white: Vec<bool> = (0..n).map(|i| !is_clue(kind[i]) && !shade[i]).collect();
            hamiltonian_cycles(w, h, &white)
        };
        total += rec(0, &free, &mut shade, &ctx, w);
        total
    }

    /// Cycles through every white cell (each counted once).
    fn hamiltonian_cycles(w: usize, h: usize, white: &[bool]) -> usize {
        let n = w * h;
        let count = white.iter().filter(|&&b| b).count();
        if count < 4 {
            return 0;
        }
        let nbs = |i: usize| (0..4).filter_map(move |d| side(w, h, i, d).map(|(_, j)| j)).filter(|&j| white[j]);
        if (0..n).any(|i| white[i] && nbs(i).count() < 2) {
            return 0;
        }
        let start = (0..n).find(|&i| white[i]).unwrap();
        let mut seen = vec![false; n];
        seen[start] = true;
        fn dfs(
            cur: usize,
            depth: usize,
            start: usize,
            count: usize,
            seen: &mut [bool],
            nbs: &dyn Fn(usize) -> Vec<usize>,
        ) -> usize {
            let mut sum = 0;
            for j in nbs(cur) {
                if j == start && depth == count {
                    sum += 1;
                } else if !seen[j] {
                    seen[j] = true;
                    sum += dfs(j, depth + 1, start, count, seen, nbs);
                    seen[j] = false;
                }
            }
            sum
        }
        let nb = |i: usize| nbs(i).collect::<Vec<_>>();
        dfs(start, 1, start, count, &mut seen, &nb) / 2
    }

    #[test]
    fn brute_force_agrees_the_answer_is_unique() {
        for (w, h, seeds) in [(4, 4, 6), (5, 5, 4), (6, 5, 3)] {
            for seed in 0..seeds {
                let (kind, _) = board(w, h, 100 + seed);
                assert_eq!(count_solutions(w, h, &kind), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    /// A board made with the unique setting.
    fn unique(w: usize, h: usize, seed: &str) -> YajilinGame {
        parse(&generate("yajilin", &format!("w={w},h={h},unique=on"), seed).unwrap()).unwrap()
    }

    #[test]
    fn brute_force_agrees_unique_boards_have_one_solution() {
        for (w, h, seeds) in [(3, 3, 40), (3, 5, 20), (4, 4, 30), (5, 5, 12), (6, 5, 6), (10, 3, 6)] {
            for seed in 0..seeds {
                let g = unique(w, h, &format!("u{seed}"));
                obeys_rules(w, h, &g.kind, &g.sol);
                assert_eq!(count_solutions(w, h, &g.kind), 1, "{w}x{h} seed {seed}");
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proven() {
        for (w, h) in [(50, 40), (100, 70), (3, 600)] {
            let (g, work) = crate::work::counted(|| unique(w, h, "large"));
            crate::work::within(work, 400, w * h);
            obeys_rules(w, h, &g.kind, &g.sol);
            let want = clue_counts(w, h, &g.kind);
            assert!(want.iter().all(|&k| k as usize <= CLUE_CAP));
            let mut s = Solver::new(w, h, &g.kind, &want);
            assert!(s.settle() && s.done(), "{w}x{h}: not proven");
            assert!((0..2 * w * h).all(|e| (s.edge[e] == YES) == (g.sol[e] == YES)));
            // Not unique by showing nearly everything.
            let shaded = g.kind.iter().filter(|&&k| k == SHADED).count();
            assert!(shaded * 10 >= w * h && g.clues * 5 <= w * h * 2, "{w}x{h}: {shaded} shaded, {} clues", g.clues);
        }
    }

    #[test]
    fn unique_is_offered_up_to_its_limit() {
        assert!(crate::normalize("yajilin", "w=300,h=200,unique=on").unwrap().contains("unique=on"));
        assert!(!crate::normalize("yajilin", "w=301,h=200,unique=on").unwrap().contains("unique=on"));
    }

    /// Without the setting, every board is what it was before there was one.
    #[test]
    fn unique_off_changes_nothing() {
        let fnv = |d: &[u8]| d.iter().fold(0xcbf29ce484222325u64, |a, &b| (a ^ b as u64).wrapping_mul(0x100000001b3));
        for (params, seed, before) in [
            ("w=3,h=3", "a", 0xf12e0b1f0b5b6758),
            ("w=6,h=6", "b", 0x7a66938dd97af82d),
            ("w=14,h=12", "c", 0x0ca9153e0502fa27),
            ("w=40,h=40", "a", 0x4dc794af94a7b669),
            ("w=41,h=40", "b", 0x776f9c49d92f3087),
            ("w=100,h=70", "c", 0x546bcff630980594),
            ("w=600,h=400", "a", 0xa799ec5cbdef2fe8),
        ] {
            for p in [params.to_string(), format!("{params},unique=off")] {
                assert_eq!(fnv(&generate("yajilin", &p, seed).unwrap()), before, "{p} {seed}");
            }
        }
    }

    fn centre(w: usize, i: usize) -> (f32, f32) {
        ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5)
    }

    fn click(game: &mut Box<dyn Game>, (x, y): (f32, f32), button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn entering_the_solution_by_clicks_wins() {
        let d = generate("yajilin", "w=7,h=7", "play").unwrap();
        let g = parse(&d).unwrap();
        let mut game = load("yajilin", &d).unwrap();
        let w = g.w;
        for (i, &kind) in g.kind.iter().enumerate().take(w * g.h) {
            if kind == SHADED {
                click(&mut game, centre(w, i), Button::Left);
            }
        }
        for (e, &sol) in g.sol.iter().enumerate().take(2 * w * g.h) {
            if sol == YES {
                assert!(!game.solved());
                let (x, y) = centre(w, e / 2);
                let p = if e & 1 == 0 { (x + 0.5, y) } else { (x, y + 0.5) };
                click(&mut game, p, Button::Right);
                click(&mut game, p, Button::Left);
            }
        }
        assert!(game.solved(), "{}", game.status());
        assert!(game.status().contains("one loop"));
        game.undo();
        assert!(!game.solved());
        game.redo();
        assert!(game.solved());
    }

    #[test]
    fn keys_alone_win() {
        let d = generate("yajilin", "", "keys").unwrap();
        let g = parse(&d).unwrap();
        let mut game = load("yajilin", &d).unwrap();
        let w = g.w;
        // A side's key only shows the hidden cursor.
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        for (i, &kind) in g.kind.iter().enumerate().take(w * g.h) {
            if kind == SHADED {
                press_at(game.as_mut(), w, &mut at, i, key::ENTER);
            }
        }
        for (e, &sol) in g.sol.iter().enumerate().take(2 * w * g.h) {
            if sol == YES {
                assert!(!game.solved());
                // By turns from both of the line's cells, with all four keys.
                let (a, b) = ends(w, e);
                let (i, code) = match (e % 2 == 0, e % 4 < 2) {
                    (true, true) => (a, 'd'),
                    (true, false) => (b, 'A'),
                    (false, true) => (a, 's'),
                    (false, false) => (b, 'w'),
                };
                press_at(game.as_mut(), w, &mut at, i, code as u32);
            }
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn dragging_draws_the_loop() {
        let d = generate("yajilin", "w=6,h=6", "drag").unwrap();
        let g = parse(&d).unwrap();
        let mut game = load("yajilin", &d).unwrap();
        let (w, h) = (g.w, g.h);
        for (i, &kind) in g.kind.iter().enumerate().take(w * h) {
            if kind == SHADED {
                click(&mut game, centre(w, i), Button::Left);
            }
        }
        let start = (0..w * h).find(|&i| g.kind[i] == LOOP_CELL).unwrap();
        let mut path = vec![start];
        let (mut prev, mut cur) = (usize::MAX, start);
        loop {
            let next = (0..4)
                .filter_map(|d| side(w, h, cur, d).filter(|&(e, _)| g.sol[e] == YES).map(|(_, j)| j))
                .find(|&j| j != prev)
                .unwrap();
            path.push(next);
            if next == start {
                break;
            }
            prev = cur;
            cur = next;
        }
        let (x, y) = centre(w, path[0]);
        game.input(&Input::Down { x, y, button: Button::Left });
        for &i in &path[1..] {
            let (x, y) = centre(w, i);
            game.input(&Input::Drag { x, y, button: Button::Left });
        }
        game.input(&Input::Up { x, y, button: Button::Left });
        assert!(game.solved(), "{}", game.status());
        assert!(game.undo());
        assert!(!game.solved());
    }

    #[test]
    fn two_loops_do_not_win() {
        // 4x4: rows 0-1 are one loop (the 4x2 outline); rows 2-3 alternate
        // shaded cells and clues. Two 2x2 loops cover the same cells.
        let (w, h) = (4, 4);
        let n = w * h;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        for i in 0..n {
            let (x, y) = (i % w, i / w);
            let mut b = if y < 2 {
                LOOP_CELL
            } else if (x + y) % 2 == 0 {
                SHADED
            } else {
                CLUE + 2 * (x % 2 == 0) as u8 // right or left, along the row
            };
            if y < 2 && x < 3 {
                b |= 8;
            }
            if y == 0 && (x == 0 || x == 3) {
                b |= 16;
            }
            out.u8(b);
        }
        let mut g = parse(&out.0).unwrap();
        let mut mv: YajilinMove = Vec::new();
        for (i, &kind) in g.kind.iter().enumerate().take(n) {
            if kind == SHADED {
                mv.push(((2 * n + i) as u32, 1));
            }
        }
        // Two squares: cells (0,0),(1,0),(0,1),(1,1) and (2,0),(3,0),(2,1),(3,1).
        for x0 in [0, 2] {
            mv.push((2 * x0 as u32, YES));
            mv.push((2 * (w + x0) as u32, YES));
            mv.push((2 * x0 as u32 + 1, YES));
            mv.push((2 * (x0 + 1) as u32 + 1, YES));
        }
        g.apply(mv);
        assert_eq!((g.bad, g.wrong, g.touching), (0, 0, 0), "every count and degree is right");
        assert!(!g.solved(), "two loops must not win");
        assert!(g.status().contains("more than one loop"));
        let fix = g.solve_move();
        g.apply(fix);
        assert!(g.solved());
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let d = generate("yajilin", "w=6,h=6", "x").unwrap();
        assert!(load("yajilin", &d[..d.len() - 1]).is_err());
        let mut bad = d.clone();
        bad[2] ^= 8;
        assert!(load("yajilin", &bad).is_err());
    }

    /// How many clues show each number.
    fn histogram(w: usize, h: usize, kind: &[u8]) -> Vec<usize> {
        let want = clue_counts(w, h, kind);
        let mut hist = vec![0; *want.iter().max().unwrap() as usize + 1];
        for i in (0..w * h).filter(|&i| is_clue(kind[i])) {
            hist[want[i] as usize] += 1;
        }
        hist
    }

    #[test]
    fn clue_numbers_stay_small() {
        let presets = Yajilin.presets().iter().map(|(_, p)| {
            let p = Params::parse(Yajilin.params(), p).unwrap();
            (p.usize("w"), p.usize("h"))
        });
        for (w, h) in presets.chain([(15, 15), (40, 40), (37, 300), (38, 300), (300, 38), (3, 1000)]) {
            let (kind, sol) = board(w, h, 1);
            obeys_rules(w, h, &kind, &sol);
            let hist = histogram(w, h, &kind);
            let count = |k| kind.iter().filter(|&&c| c == k).count();
            let (shaded, loops) = (count(SHADED), count(LOOP_CELL));
            println!("{w}x{h}: {shaded} shaded, {} clues, counts {hist:?}", w * h - shaded - loops);
            assert!(hist.len() <= CLUE_CAP + 1, "{w}x{h}: {hist:?}");
            assert!(shaded * 20 >= w * h, "{w}x{h}: only {shaded} shaded");
        }
    }

    #[test]
    fn capping_turns_shaded_cells_into_clues() {
        // A 41x1 line of alternate shading, the clue at its end.
        let (w, h) = (41, 1);
        let mut kind: Vec<u8> = (0..w).map(|x| if x % 2 == 1 { SHADED } else { LOOP_CELL }).collect();
        kind[0] = CLUE;
        cap_counts(w, h, &mut kind, &InfoTables::new(w), &mut Rng::new(1));
        let want = clue_counts(w, h, &kind);
        assert_eq!(want[0] as usize, CLUE_CAP);
        assert!(want.iter().all(|&k| k as usize <= CLUE_CAP));
    }

    /// Boards with a side under 39 keep the board their seed always gave.
    #[test]
    fn small_boards_keep_their_seeds() {
        let fnv = |d: &[u8]| d.iter().fold(0xcbf29ce484222325u64, |a, &b| (a ^ b as u64).wrapping_mul(0x100000001b3));
        let got: Vec<u64> = ["w=10,h=10", "w=25,h=20", "w=100,h=38", "w=38,h=100"]
            .iter()
            .map(|p| fnv(&generate("yajilin", p, "pin").unwrap()))
            .collect();
        assert_eq!(got, [387674196568382678, 5443487508720991947, 15860362865794614094, 4177655589096909576]);
    }

    /// Big boards' clues show no stripes: neither parity of columns or rows
    /// holds most of them, no column or row is without one, and about as many
    /// cells are off the loop as on small boards.
    #[test]
    fn big_boards_scatter_their_clues() {
        for (w, h) in [(60, 60), (100, 100)] {
            for seed in 0..4 {
                let (kind, sol) = board(w, h, seed);
                obeys_rules(w, h, &kind, &sol);
                assert!(clue_counts(w, h, &kind).iter().all(|&k| k as usize <= CLUE_CAP));
                let off = kind.iter().filter(|&&k| k != LOOP_CELL).count();
                let shaded = kind.iter().filter(|&&k| k == SHADED).count();
                let clues: Vec<usize> = (0..w * h).filter(|&i| is_clue(kind[i])).collect();
                let odd_columns = clues.iter().filter(|&&i| i % w % 2 == 1).count();
                let odd_rows = clues.iter().filter(|&&i| i / w % 2 == 1).count();
                let parity = [odd_columns, odd_rows].map(|k| k.max(clues.len() - k) * 100 / clues.len());
                let bare = (0..w).filter(|&x| clues.iter().all(|&i| i % w != x)).count()
                    + (0..h).filter(|&y| clues.iter().all(|&i| i / w != y)).count();
                println!(
                    "{w}x{h} seed {seed}: off {:.1}%, shaded {:.1}%, clues {}, parity {parity:?}%, bare lines {bare}",
                    off as f64 * 100.0 / (w * h) as f64,
                    shaded as f64 * 100.0 / (w * h) as f64,
                    clues.len()
                );
                assert!(off * 100 >= w * h * 22, "{w}x{h}: {off} off the loop");
                assert!(parity.iter().all(|&p| p < 60), "{w}x{h}: {parity:?}");
                assert_eq!(bare, 0);
            }
        }
    }

    #[test]
    fn large_board_generates_in_time() {
        let start = std::time::Instant::now();
        let d = generate("yajilin", "w=600,h=400", "big").unwrap();
        let g = parse(&d).unwrap();
        let off = g.kind.iter().filter(|&&k| k != LOOP_CELL).count();
        println!("600x400 in {:.2?}, {off} cells off the loop, {} clues", start.elapsed(), g.clues);
        assert!(off * 3 <= g.n() + g.n() / 10);
        assert!(!g.solved());
    }
}
