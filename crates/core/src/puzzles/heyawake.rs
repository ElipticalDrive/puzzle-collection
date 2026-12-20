//! Heyawake: shade cells in a grid of rectangular rooms so that no two
//! shaded cells touch by a side, the unshaded cells stay connected, every
//! numbered room holds that many shaded cells, and no straight line of
//! unshaded cells passes through two room borders.
//!
//! Generation (the shading comes first, the rooms are fitted to it):
//! 1. A shaded set: random cells, never two touching, kept only where a
//!    local test shows the unshaded cells stay connected.
//! 2. Rooms by recursive cuts down to rectangles of 1×1 to 4×4. A cut is
//!    taken only where every unshaded run across it reaches no other
//!    border, so the line rule holds by construction; where no cut does,
//!    a cell of an offending run is shaded (clearing neighbours where the
//!    line rule allows). Rooms that still cannot be cut stay larger.
//! 3. Up to [`PROVE_LIMIT`] cells a solver with a player's deductions
//!    (room counts, the line rule, connectivity, and bounded probes: try a
//!    value, refute it) must finish from the numbers. Where it stalls, the
//!    room of an undecided cell is cut in two, which adds a number; if no
//!    cut keeps the line rule, the cut is made anyway and the cells around
//!    it are shaded anew by a small search. Up to [`PRUNE_LIMIT`] cells
//!    numbers are then hidden while the solver still finishes. Larger
//!    boards show every number and any shading that keeps the rules wins.
//!
//! With `unique` on, boards above [`PROVE_LIMIT`] cells are proved as well,
//! by [`Prover`], tile by tile (see [`make_large`]), up to [`UNIQUE_LIMIT`].
//!
//! (Rooms first and a shading repaired afterwards, as first planned, did
//! not settle: clearing cells to free a shade kept opening new runs.)

use std::collections::VecDeque;

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Heyawake;

const MAX_SIDE: usize = 1000;
/// Above this many cells the solution is not proven unique.
const PROVE_LIMIT: usize = 1600;
/// Above this many cells every room shows its number.
const PRUNE_LIMIT: usize = 600;
/// Up to this many cells the solver's probes also use connectivity.
const DEEP_LIMIT: usize = 200;
/// Probes per solver run, per cell of the board.
const PROBES_PER_CELL: usize = 2;
const ATTEMPTS: usize = 40;
/// Rooms tried for a cut that reshades its surroundings, per refinement step.
const RESHADE_TRIES: usize = 6;
/// Search steps for reshading around one cut.
const RESHADE_NODES: usize = 400;
/// The largest board `unique` is offered for: above it generating can take
/// more than ten seconds.
const UNIQUE_LIMIT: usize = 60_000;
/// Cells a probe of the large boards' prover may decide before it gives up.
const PROBE_CELLS: usize = 200;
/// How far from a cell its neighbours may go round to reach each other.
const DETOUR: usize = 8;
/// Stuck places shaded anew farther than this also have rooms joined.
const MERGE_FROM: usize = 3;
/// Side of the tiles a large board is proved in.
const TILE: usize = 12;
/// Tries at a tile before the tile before it is opened again.
const PASSES: usize = 30;
/// Tries at a tile between joining its rooms again.
const REJOIN: usize = 6;
/// Tiles opened again before the board is started afresh.
const BACKS: usize = 50;
/// Largest room side the generator makes (the solver enumerates rooms of up to 16 cells).
const ROOM_SIDE: usize = 4;

static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 8),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Heyawake {
    fn id(&self) -> &'static str {
        "heyawake"
    }
    fn name(&self) -> &'static str {
        "Heyawake"
    }
    fn blurb(&self) -> &'static str {
        "Shade cells so that none touch, the rest stay connected, each numbered room holds that many, \
         and no line of unshaded cells crosses two room borders."
    }
    fn help(&self) -> &'static str {
        "Left click shades a cell or clears it; right click marks it with a dot (surely unshaded). Drag to \
         repeat. A number counts the shaded cells in its room. Shaded cells that touch and rooms with too \
         many shaded cells turn red. Any shading that keeps the rules wins. With unique solution on there is \
         exactly one, which follows by deduction; it is offered up to 60000 cells (300×200). With it off \
         there is one up to 1600 cells (40×40), and larger boards show every number and may have several. Keys: the arrows move a \
         frame, Enter clicks its cell, X right-clicks it."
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
            ("600×400", "w=600,h=400,unique=off"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn adjust(&self, p: &mut Params) {
        if p.usize("w") * p.usize("h") > UNIQUE_LIMIT {
            p.set("unique", 0);
        }
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let unique = p.get("unique") == 1 && w * h <= UNIQUE_LIMIT;
        // Up to the limit every board is proved as it is: on and off make the same one.
        let (rects, sol, shown) = if unique && w * h > PROVE_LIMIT {
            make_large(w, h, rng)?
        } else {
            match make(w, h, rng) {
                Err(_) if unique => make_large(w, h, rng)?,
                made => made?,
            }
        };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(rects.len() as u64);
        for r in &rects {
            out.var(r.x as u64);
            out.var(r.y as u64);
            out.var(r.w as u64);
            out.var(r.h as u64);
        }
        out.bytes(&pack(&sol));
        out.bytes(&pack(&shown));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let d = decode(desc)?;
        let mut cnt = vec![0i32; d.rects.len()];
        for (i, &b) in d.sol.iter().enumerate() {
            cnt[d.room[i] as usize] += b as i32;
        }
        let num: Vec<i32> = cnt.iter().zip(&d.shown).map(|(&c, &s)| if s { c } else { -1 }).collect();
        let n = d.w * d.h;
        let mut game = HeyGame {
            w: d.w,
            h: d.h,
            numbered: num.iter().filter(|&&k| k >= 0).count(),
            room: d.room,
            rects: d.rects,
            num,
            sol: d.sol,
            st: vec![0; n],
            cnt: vec![0; cnt.len()],
            touch: 0,
            off: 0,
            verdict: Verdict::Open,
            batch: false,
            stroke: 0,
            cursor: Cursor::new(d.w, d.h),
        };
        game.recount();
        Ok(Session::boxed(game))
    }
}

fn pack(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, &b) in bits.iter().enumerate() {
        out[i / 8] |= (b as u8) << (i % 8);
    }
    out
}

fn unpack(bytes: &[u8], n: usize) -> Vec<bool> {
    (0..n).map(|i| bytes[i / 8] >> (i % 8) & 1 == 1).collect()
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    fn cells(self, w: usize) -> impl Iterator<Item = usize> {
        let (x, y, rw, rh) = (self.x as usize, self.y as usize, self.w as usize, self.h as usize);
        (y..y + rh).flat_map(move |yy| (x..x + rw).map(move |xx| yy * w + xx))
    }
}

struct Decoded {
    w: usize,
    h: usize,
    rects: Vec<Rect>,
    room: Vec<u32>,
    sol: Vec<bool>,
    shown: Vec<bool>,
}

fn decode(desc: &[u8]) -> Result<Decoded, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(4, MAX_SIDE)?;
    let h = r.range(4, MAX_SIDE)?;
    let n = w * h;
    let nr = r.range(1, n)?;
    let mut room = vec![u32::MAX; n];
    let mut rects = Vec::with_capacity(nr);
    for id in 0..nr {
        let x = r.range(0, w - 1)?;
        let y = r.range(0, h - 1)?;
        let rw = r.range(1, w - x)?;
        let rh = r.range(1, h - y)?;
        let rect = Rect { x: x as u32, y: y as u32, w: rw as u32, h: rh as u32 };
        for i in rect.cells(w) {
            if room[i] != u32::MAX {
                return Err(corrupt());
            }
            room[i] = id as u32;
        }
        rects.push(rect);
    }
    if room.contains(&u32::MAX) {
        return Err(corrupt());
    }
    let sol = unpack(r.take(n.div_ceil(8))?, n);
    let shown = unpack(r.take(nr.div_ceil(8))?, nr);
    Ok(Decoded { w, h, rects, room, sol, shown })
}

fn neighbours(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)]
        .into_iter()
        .flatten()
}

/// A stretch of a line: a whole room segment with one cell either side.
/// If all of it is unshaded, a run crosses two borders.
#[derive(Clone, Copy)]
struct Win {
    start: u32,
    len: u32,
    step: u32,
}

impl Win {
    fn cells(self) -> impl Iterator<Item = usize> {
        (0..self.len as usize).map(move |k| self.start as usize + k * self.step as usize)
    }
}

/// Report each place where an unshaded run in this line crosses a second
/// border; stop early when `found` returns true (and return true).
fn scan_line(
    room: &[u32],
    black: &impl Fn(usize) -> bool,
    start: usize,
    step: usize,
    len: usize,
    found: &mut impl FnMut(Win) -> bool,
) -> bool {
    let (mut in_run, mut borders, mut seg) = (false, 0, 0);
    for k in 0..len {
        let i = start + k * step;
        if black(i) {
            in_run = false;
            continue;
        }
        if !in_run {
            (in_run, borders, seg) = (true, 0, k);
            continue;
        }
        if room[i - step] != room[i] {
            borders += 1;
            if borders >= 2 {
                let win =
                    Win { start: (start + (seg - 1) * step) as u32, len: (k - seg + 2) as u32, step: step as u32 };
                if found(win) {
                    return true;
                }
            }
            seg = k;
        }
    }
    false
}

fn scan(w: usize, h: usize, room: &[u32], black: impl Fn(usize) -> bool, mut found: impl FnMut(Win) -> bool) -> bool {
    (0..h).any(|y| scan_line(room, &black, y * w, 1, w, &mut found))
        || (0..w).any(|x| scan_line(room, &black, x, w, h, &mut found))
}

fn line_ok(w: usize, h: usize, room: &[u32], black: impl Fn(usize) -> bool) -> bool {
    !scan(w, h, room, black, |_| true)
}

/// Whether shading `i` keeps the unshaded cells connected, judged from its
/// 8 surrounding cells: its unshaded side neighbours must lie in one
/// unbroken arc of unshaded ring cells. (Sufficient, not necessary.)
fn keeps_connected(black: &[bool], i: usize, w: usize, h: usize) -> bool {
    const RING: [(isize, isize); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];
    let (x, y) = ((i % w) as isize, (i / w) as isize);
    let open: [bool; 8] = std::array::from_fn(|k| {
        let (cx, cy) = (x + RING[k].0, y + RING[k].1);
        cx >= 0 && cy >= 0 && (cx as usize) < w && (cy as usize) < h && !black[cy as usize * w + cx as usize]
    });
    let Some(gap) = (0..8).find(|&k| !open[k]) else { return true };
    // Walk the ring from a closed cell; count arcs that hold a side neighbour.
    let (mut arcs, mut in_arc, mut has_side) = (0, false, false);
    for step in 1..=8 {
        let k = (gap + step) % 8;
        if open[k] {
            in_arc = true;
            has_side |= k % 2 == 0;
        } else if in_arc {
            arcs += has_side as usize;
            (in_arc, has_side) = (false, false);
        }
    }
    arcs <= 1
}

/// Shade every cell of `order` that touches no shaded cell and keeps the
/// unshaded ones connected.
fn fill(black: &mut [bool], order: &[u32], w: usize, h: usize) {
    for &i in order {
        let i = i as usize;
        if !black[i] && !neighbours(i, w, h).any(|j| black[j]) && keeps_connected(black, i, w, h) {
            black[i] = true;
        }
    }
}

/// A random shaded set: no two touching, the rest connected, as dense as
/// the random order allows.
fn shade(w: usize, h: usize, rng: &mut Rng) -> Vec<bool> {
    let mut black = vec![false; w * h];
    let mut order: Vec<u32> = (0..(w * h) as u32).collect();
    rng.shuffle(&mut order);
    fill(&mut black, &order, w, h);
    black
}

/// Whether the border between `p` and `p + step` keeps the line rule for
/// `black`: the unshaded run through it crosses no other border.
fn border_ok(w: usize, h: usize, room: &[u32], black: &[bool], p: usize, step: usize) -> bool {
    let q = p + step;
    if black[p] || black[q] {
        return true;
    }
    let (pos, len) = if step == 1 { (p % w, w) } else { (p / w, h) };
    let (mut k, mut i) = (pos, p);
    while k > 0 && !black[i - step] {
        if room[i - step] != room[i] {
            return false;
        }
        i -= step;
        k -= 1;
    }
    let (mut k, mut i) = (pos + 1, q);
    while k + 1 < len && !black[i + step] {
        if room[i + step] != room[i] {
            return false;
        }
        i += step;
        k += 1;
    }
    true
}

/// Borders crossed by the unshaded run through `j` along `step`, counting
/// `j` itself as unshaded.
fn run_borders(w: usize, h: usize, room: &[u32], black: &[bool], j: usize, step: usize) -> usize {
    let (pos, len) = if step == 1 { (j % w, w) } else { (j / w, h) };
    let mut borders = 0;
    let (mut k, mut i) = (pos, j);
    while k > 0 && !black[i - step] {
        borders += (room[i - step] != room[i]) as usize;
        i -= step;
        k -= 1;
    }
    let (mut k, mut i) = (pos, j);
    while k + 1 < len && !black[i + step] {
        borders += (room[i + step] != room[i]) as usize;
        i += step;
        k += 1;
    }
    borders
}

/// Shade `c`, clearing shaded neighbours where the line rule allows it;
/// false (and nothing changed) when that cannot keep all the rules.
fn try_shade(w: usize, h: usize, room: &[u32], black: &mut [bool], c: usize) -> bool {
    if black[c] {
        return true;
    }
    let mut cleared = [0usize; 4];
    let mut nc = 0;
    let mut ok = true;
    for j in neighbours(c, w, h) {
        if black[j] {
            black[j] = false;
            cleared[nc] = j;
            nc += 1;
            if run_borders(w, h, room, black, j, 1) > 1 || run_borders(w, h, room, black, j, w) > 1 {
                ok = false;
                break;
            }
        }
    }
    if ok && keeps_connected(black, c, w, h) {
        black[c] = true;
        return true;
    }
    for &j in &cleared[..nc] {
        black[j] = true;
    }
    false
}

/// Make the border between `p` and `p + step` keep the line rule by
/// shading a cell of the run through it.
fn fix_border(w: usize, h: usize, room: &[u32], black: &mut [bool], p: usize, step: usize) -> bool {
    for _ in 0..3 {
        if border_ok(w, h, room, black, p, step) {
            return true;
        }
        // Cells of the run from the border out to the first other border, either side.
        let (pos, len) = if step == 1 { (p % w, w) } else { (p / w, h) };
        let mut cand = vec![p, p + step];
        let (mut k, mut i) = (pos, p);
        while k > 0 && !black[i - step] && room[i - step] == room[i] {
            i -= step;
            k -= 1;
            cand.push(i);
        }
        if k > 0 && !black[i - step] {
            cand.push(i - step);
        }
        let (mut k, mut i) = (pos + 1, p + step);
        while k + 1 < len && !black[i + step] && room[i + step] == room[i] {
            i += step;
            k += 1;
            cand.push(i);
        }
        if k + 1 < len && !black[i + step] {
            cand.push(i + step);
        }
        if !cand.iter().any(|&c| try_shade(w, h, room, black, c)) {
            return false;
        }
    }
    border_ok(w, h, room, black, p, step)
}

/// Cut room `r` in two where the shading `black` still keeps the line rule;
/// the second part becomes a new room. `dirs` allows vertical and
/// horizontal cuts. Cuts leaving both parts at least 2 wide come first,
/// mostly.
#[allow(clippy::too_many_arguments)]
fn split(
    w: usize,
    h: usize,
    rects: &mut Vec<Rect>,
    room: &mut [u32],
    black: &mut [bool],
    r: usize,
    dirs: (bool, bool),
    fix: bool,
    rng: &mut Rng,
) -> bool {
    let rect = rects[r];
    let vertical = (1..rect.w).filter(|_| dirs.0).map(|c| (true, c));
    let horizontal = (1..rect.h).filter(|_| dirs.1).map(|c| (false, c));
    let mut cuts: Vec<(u8, bool, u32)> = vertical
        .chain(horizontal)
        .map(|(v, c)| {
            let len = if v { rect.w } else { rect.h };
            let thin = (c < 2 || len - c < 2) && len >= 4 && rng.below(4) != 0;
            (thin as u8, v, c)
        })
        .collect();
    rng.shuffle(&mut cuts);
    cuts.sort_by_key(|c| c.0);
    let id = rects.len() as u32;
    for (_, vertical, cut) in cuts {
        let (a, b) = if vertical {
            (Rect { w: cut, ..rect }, Rect { x: rect.x + cut, w: rect.w - cut, ..rect })
        } else {
            (Rect { h: cut, ..rect }, Rect { y: rect.y + cut, h: rect.h - cut, ..rect })
        };
        for i in b.cells(w) {
            room[i] = id;
        }
        let pairs: Vec<(usize, usize)> = if vertical {
            (rect.y..rect.y + rect.h).map(|y| (y as usize * w + b.x as usize - 1, 1)).collect()
        } else {
            (rect.x..rect.x + rect.w).map(|x| ((b.y as usize - 1) * w + x as usize, w)).collect()
        };
        let ok = if fix {
            pairs.iter().all(|&(p, step)| fix_border(w, h, room, black, p, step))
        } else {
            pairs.iter().all(|&(p, step)| border_ok(w, h, room, black, p, step))
        };
        if ok {
            rects[r] = a;
            rects.push(b);
            return true;
        }
        for i in b.cells(w) {
            room[i] = r as u32;
        }
    }
    false
}

/// Rooms for the shading `black` by recursive cuts, each keeping the line
/// rule, down to rectangles of at most [`ROOM_SIDE`] a side where possible.
fn rooms(w: usize, h: usize, black: &mut [bool], rng: &mut Rng) -> (Vec<Rect>, Vec<u32>) {
    let mut rects = vec![Rect { x: 0, y: 0, w: w as u32, h: h as u32 }];
    let mut room = vec![0u32; w * h];
    let mut stack = vec![0usize];
    while let Some(r) = stack.pop() {
        let (rw, rh) = (rects[r].w as usize, rects[r].h as usize);
        if rw <= ROOM_SIDE && rh <= ROOM_SIDE {
            let area = rw * rh;
            if area <= 2 || rng.below(100) < if area <= 6 { 75 } else { 30 } {
                continue;
            }
        }
        let dirs = if rw > ROOM_SIDE && rh <= ROOM_SIDE {
            (true, false)
        } else if rh > ROOM_SIDE && rw <= ROOM_SIDE {
            (false, true)
        } else {
            (true, true)
        };
        let done = split(w, h, &mut rects, &mut room, black, r, dirs, false, rng)
            || (dirs != (true, true) && split(w, h, &mut rects, &mut room, black, r, (true, true), false, rng))
            || split(w, h, &mut rects, &mut room, black, r, dirs, true, rng);
        if done {
            stack.push(r);
            stack.push(rects.len() - 1);
        }
    }
    (rects, room)
}

fn counts(rects: &[Rect], sol: &[bool], w: usize) -> Vec<i32> {
    rects.iter().map(|r| r.cells(w).filter(|&i| sol[i]).count() as i32).collect()
}

/// Rooms, solution, and which rooms show their number.
type Made = (Vec<Rect>, Vec<bool>, Vec<bool>);

fn make(w: usize, h: usize, rng: &mut Rng) -> Result<Made, String> {
    let n = w * h;
    for _ in 0..ATTEMPTS {
        let mut sol = shade(w, h, rng);
        let (mut rects, mut room) = rooms(w, h, &mut sol, rng);
        if n > PROVE_LIMIT {
            let shown = vec![true; rects.len()];
            return Ok((rects, sol, shown));
        }
        if !refine(w, h, &mut rects, &mut room, &mut sol, rng) {
            continue;
        }
        let mut shown = vec![true; rects.len()];
        if n <= PRUNE_LIMIT {
            let num = counts(&rects, &sol, w);
            let mut order: Vec<usize> = (0..rects.len()).collect();
            rng.shuffle(&mut order);
            let mut masked = num.clone();
            for &r in &order {
                masked[r] = -1;
                let solver = Solver::new(w, h, &room, &rects, &masked);
                let mut st = vec![UNK; n];
                if solver.solve(&mut st, &mut (n * PROBES_PER_CELL)) != Some(true) {
                    masked[r] = num[r];
                }
            }
            for (s, &k) in shown.iter_mut().zip(&masked) {
                *s = k >= 0;
            }
        }
        return Ok((rects, sol, shown));
    }
    Err("could not generate a Heyawake board; try another seed".into())
}

/// Split rooms until the solver finishes with every number shown.
fn refine(w: usize, h: usize, rects: &mut Vec<Rect>, room: &mut [u32], sol: &mut [bool], rng: &mut Rng) -> bool {
    let n = w * h;
    let mut st = vec![UNK; n];
    for _ in 0..n {
        let num = counts(rects, sol, w);
        let solver = Solver::new(w, h, room, rects, &num);
        let res = solver.solve(&mut st, &mut 0);
        match res {
            None => return false,
            Some(true) => return true,
            Some(false) => {}
        }
        let mut open: Vec<usize> = (0..n).filter(|&i| st[i] == UNK).collect();
        rng.shuffle(&mut open);
        if open.iter().any(|&i| split(w, h, rects, room, sol, room[i] as usize, (true, true), false, rng)) {
            continue;
        }
        // No cut keeps this shading: cut anyway and shade the area around the cut anew.
        if !open.iter().take(RESHADE_TRIES).any(|&i| reshade_split(w, h, rects, room, sol, room[i] as usize, rng)) {
            return false;
        }
        st.fill(UNK);
    }
    false
}
/// Cut room `r` in two even where that breaks the line rule, then shade
/// the cells near the room anew (their rooms' numbers are free) so that the
/// whole board keeps every rule.
fn reshade_split(
    w: usize,
    h: usize,
    rects: &mut Vec<Rect>,
    room: &mut [u32],
    sol: &mut [bool],
    r: usize,
    rng: &mut Rng,
) -> bool {
    let rect = rects[r];
    let mut cuts: Vec<(bool, u32)> = (1..rect.w).map(|c| (true, c)).chain((1..rect.h).map(|c| (false, c))).collect();
    rng.shuffle(&mut cuts);
    let id = rects.len() as u32;
    let (bx0, by0) = ((rect.x as usize).saturating_sub(2), (rect.y as usize).saturating_sub(2));
    let (bx1, by1) = (((rect.x + rect.w) as usize + 2).min(w), ((rect.y + rect.h) as usize + 2).min(h));
    for (vertical, cut) in cuts.into_iter().take(3) {
        let (a, b) = if vertical {
            (Rect { w: cut, ..rect }, Rect { x: rect.x + cut, w: rect.w - cut, ..rect })
        } else {
            (Rect { h: cut, ..rect }, Rect { y: rect.y + cut, h: rect.h - cut, ..rect })
        };
        for i in b.cells(w) {
            room[i] = id;
        }
        rects[r] = a;
        rects.push(b);
        let mut num = counts(rects, sol, w);
        let mut st: Vec<u8> = sol.iter().map(|&b| if b { BLACK } else { WHITE }).collect();
        for y in by0..by1 {
            for x in bx0..bx1 {
                st[y * w + x] = UNK;
                num[room[y * w + x] as usize] = -1;
            }
        }
        let solver = Solver::new(w, h, room, rects, &num);
        let found = if solver.init(&mut st) { solver.find(&st, RESHADE_NODES, rng) } else { None };
        if let Some(found) = found {
            let black: Vec<bool> = found.iter().map(|&s| s == BLACK).collect();
            if valid_shading(w, h, room, &black) {
                sol.copy_from_slice(&black);
                return true;
            }
        }
        rects.pop();
        rects[r] = rect;
        for i in b.cells(w) {
            room[i] = r as u32;
        }
    }
    false
}

/// No two shaded cells touch, the line rule holds and the unshaded cells are connected.
fn valid_shading(w: usize, h: usize, room: &[u32], black: &[bool]) -> bool {
    let n = w * h;
    if (0..n).any(|i| black[i] && neighbours(i, w, h).any(|j| black[j])) || !line_ok(w, h, room, |i| black[i]) {
        return false;
    }
    let Some(start) = (0..n).find(|&i| !black[i]) else { return false };
    let mut seen = vec![false; n];
    seen[start] = true;
    let mut stack = vec![start];
    let mut count = 1;
    while let Some(i) = stack.pop() {
        for j in neighbours(i, w, h) {
            if !black[j] && !seen[j] {
                seen[j] = true;
                count += 1;
                stack.push(j);
            }
        }
    }
    count == black.iter().filter(|b| !**b).count()
}

/// What a room's number `k` (-1 when hidden) forces in it; false on a contradiction.
fn room_forced(w: usize, h: usize, rect: Rect, k: i32, st: &mut [u8], q: &mut Vec<u32>) -> bool {
    if k < 0 || rect.w * rect.h > 16 {
        return true;
    }
    let mut unk = [0usize; 16];
    let (mut nu, mut blacks) = (0, 0);
    for i in rect.cells(w) {
        match st[i] {
            BLACK => blacks += 1,
            // Undecided, so this cannot fail.
            UNK if neighbours(i, w, h).any(|j| st[j] == BLACK) => _ = set(st, q, i, WHITE),
            UNK => {
                unk[nu] = i;
                nu += 1;
            }
            _ => {}
        }
    }
    let need = k - blacks;
    if need < 0 || need as usize > nu {
        return false;
    }
    if nu == 0 {
        return true;
    }
    let mut adj = [0u32; 16];
    for a in 0..nu {
        for b in 0..nu {
            let (p, q) = (unk[a], unk[b]);
            if p + 1 == q && q % w != 0 || q + 1 == p && p % w != 0 || p + w == q || q + w == p {
                adj[a] |= 1 << b;
            }
        }
    }
    let mut acc = (u32::MAX, 0u32, false);
    choose(0, need as usize, 0, nu, &adj, &mut acc);
    if !acc.2 {
        return false;
    }
    for (a, &i) in unk[..nu].iter().enumerate() {
        let ok = if acc.0 >> a & 1 == 1 {
            set(st, q, i, BLACK)
        } else if acc.1 >> a & 1 == 0 {
            set(st, q, i, WHITE)
        } else {
            true
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Rooms as the large boards' generator holds them.
struct Board {
    w: usize,
    h: usize,
    rects: Vec<Rect>,
    room: Vec<u32>,
    /// Each room's number, -1 when hidden.
    num: Vec<i32>,
    /// Rooms whose number has forced a cell.
    used: Vec<bool>,
    /// The tile each room belongs to; the generator proves tile after tile.
    tile: Vec<u32>,
}

impl Board {
    fn new(w: usize, h: usize, rects: Vec<Rect>, room: Vec<u32>, num: Vec<i32>) -> Board {
        let used = vec![false; rects.len()];
        let tile = vec![0; rects.len()];
        Board { w, h, rects, room, num, used, tile }
    }

    fn count(&self, sol: &[bool], r: usize) -> i32 {
        self.rects[r].cells(self.w).filter(|&i| sol[i]).count() as i32
    }

    /// Count the last room, just cut from `from`, and `from` again.
    fn cut(&mut self, sol: &[bool], from: usize) {
        self.num[from] = self.count(sol, from);
        self.num.push(self.count(sol, self.rects.len() - 1));
        // What the whole room's number forced needs both numbers.
        self.used.push(self.used[from]);
        self.tile.push(self.tile[from]);
    }

    /// The rooms of the tiles `from..=to`.
    fn rooms_of(&self, from: u32, to: u32) -> Vec<usize> {
        (0..self.rects.len()).filter(|&r| (from..=to).contains(&self.tile[r])).collect()
    }

    fn diagonals(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        [
            (x > 0 && y > 0).then(|| i - w - 1),
            (x + 1 < w && y > 0).then(|| i - w + 1),
            (x > 0 && y + 1 < h).then(|| i + w - 1),
            (x + 1 < w && y + 1 < h).then(|| i + w + 1),
        ]
        .into_iter()
        .flatten()
    }

    fn on_edge(&self, i: usize) -> bool {
        let (x, y) = (i % self.w, i / self.w);
        x == 0 || y == 0 || x + 1 == self.w || y + 1 == self.h
    }

    /// The cells at most `by` away from the rectangle.
    fn around(&self, r: Rect, by: usize) -> impl Iterator<Item = usize> + use<> {
        let w = self.w;
        let (x0, y0) = ((r.x as usize).saturating_sub(by), (r.y as usize).saturating_sub(by));
        let (x1, y1) = (((r.x + r.w) as usize + by).min(w), ((r.y + r.h) as usize + by).min(self.h));
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| y * w + x))
    }
}

/// The deductions of [`Solver`] made local, for boards of any size: every
/// step costs what it changes. Connectivity is the rule that shaded cells,
/// joined by their corners and by the border, never close a ring (a
/// union-find that can be rolled back).
struct Prover {
    st: Vec<u8>,
    /// Cells in the order decided; those before `head` are followed up.
    trail: Vec<u32>,
    head: usize,
    /// Union-find over the cells and, last, the border.
    parent: Vec<u32>,
    size: Vec<u32>,
    /// The members of each set, as rings.
    next: Vec<u32>,
    joined: Vec<bool>,
    unions: Vec<(u32, u32)>,
    rooms: Vec<u32>,
    dirty: Vec<bool>,
    /// Cells to probe.
    probes: VecDeque<u32>,
    waiting: Vec<bool>,
    /// Only rooms of these tiles, and lines lying wholly in them, are used.
    upto: u32,
}

impl Prover {
    fn new(b: &Board) -> Prover {
        let n = b.w * b.h;
        let mut size = vec![1u32; n + 1];
        size[n] = n as u32 + 1;
        Prover {
            st: vec![UNK; n],
            trail: Vec::with_capacity(n),
            head: 0,
            parent: (0..=n as u32).collect(),
            size,
            next: (0..=n as u32).collect(),
            joined: vec![false; n],
            unions: Vec::new(),
            rooms: Vec::new(),
            dirty: vec![false; b.rects.len()],
            probes: VecDeque::new(),
            waiting: vec![false; n],
            upto: 0,
        }
    }

    fn find(&self, mut i: usize) -> usize {
        while self.parent[i] as usize != i {
            i = self.parent[i] as usize;
        }
        i
    }

    /// Whether shading `i` would close a ring.
    #[allow(clippy::explicit_counter_loop)]
    fn closes(&self, b: &Board, i: usize) -> bool {
        let mut roots = [usize::MAX; 5];
        let mut k = 0;
        let border = b.on_edge(i).then(|| b.w * b.h);
        for j in b.diagonals(i).filter(|&j| self.joined[j]).chain(border) {
            let r = self.find(j);
            if roots[..k].contains(&r) {
                return true;
            }
            roots[k] = r;
            k += 1;
        }
        false
    }

    /// Add the shaded `i` to the sets; cells that would now close a ring are unshaded.
    fn join(&mut self, b: &Board, i: usize) -> bool {
        if self.closes(b, i) {
            return false;
        }
        self.joined[i] = true;
        let mut near = Vec::new();
        let border = b.on_edge(i).then(|| b.w * b.h);
        for j in b.diagonals(i).filter(|&j| self.joined[j]).chain(border) {
            let (mut big, mut small) = (self.find(i), self.find(j));
            if self.size[big] < self.size[small] {
                std::mem::swap(&mut big, &mut small);
            }
            let mut m = small;
            loop {
                near.extend(b.diagonals(m).filter(|&d| self.st[d] == UNK));
                m = self.next[m] as usize;
                if m == small {
                    break;
                }
            }
            self.parent[small] = big as u32;
            self.size[big] += self.size[small];
            self.next.swap(big, small);
            self.unions.push((small as u32, big as u32));
        }
        for d in near {
            if self.st[d] == UNK && self.closes(b, d) {
                set(&mut self.st, &mut self.trail, d, WHITE);
            }
        }
        true
    }

    /// The line rule on the windows holding `i`: one per room segment in or
    /// beside which it lies.
    fn lines(&mut self, b: &Board, i: usize) -> bool {
        let (x, y) = (i % b.w, i / b.w);
        for (step, pos, len) in [(1, x, b.w), (b.w, y, b.h)] {
            let first = i - pos * step;
            let across = |a: usize| {
                let r = b.rects[b.room[first + a * step] as usize];
                if step == 1 { (r.x as usize, r.w as usize) } else { (r.y as usize, r.h as usize) }
            };
            let own = across(pos);
            let before = (pos > 0 && b.room[i - step] != b.room[i]).then(|| across(pos - 1));
            let after = (pos + 1 < len && b.room[i + step] != b.room[i]).then(|| across(pos + 1));
            for (start, size) in [Some(own), before, after].into_iter().flatten() {
                if start == 0 || start + size >= len {
                    continue;
                }
                if (start - 1..=start + size).any(|a| b.tile[b.room[first + a * step] as usize] > self.upto) {
                    continue;
                }
                let (mut open, mut last, mut shaded) = (0, 0, false);
                for a in start - 1..=start + size {
                    let c = first + a * step;
                    match self.st[c] {
                        BLACK => shaded = true,
                        UNK => (open, last) = (open + 1, c),
                        _ => {}
                    }
                }
                if !shaded && open == 0 {
                    return false;
                }
                if !shaded && open == 1 {
                    set(&mut self.st, &mut self.trail, last, BLACK);
                }
            }
        }
        true
    }

    fn mark(&mut self, r: u32) {
        if !self.dirty[r as usize] {
            self.dirty[r as usize] = true;
            self.rooms.push(r);
        }
    }

    /// Follow up what was decided, at most `limit` cells of it; false on a contradiction.
    fn propagate(&mut self, b: &mut Board, limit: usize) -> bool {
        let end = self.head.saturating_add(limit);
        let mut ok = true;
        while ok {
            if self.head < self.trail.len() {
                if self.head >= end {
                    break;
                }
                let i = self.trail[self.head] as usize;
                self.head += 1;
                if self.st[i] == BLACK {
                    ok = neighbours(i, b.w, b.h).all(|j| set(&mut self.st, &mut self.trail, j, WHITE))
                        && self.join(b, i);
                }
                ok = ok && self.lines(b, i);
                self.mark(b.room[i]);
                for j in neighbours(i, b.w, b.h) {
                    self.mark(b.room[j]);
                }
            } else if let Some(r) = self.rooms.pop() {
                let r = r as usize;
                self.dirty[r] = false;
                if b.tile[r] > self.upto {
                    continue;
                }
                let before = self.trail.len();
                ok = room_forced(b.w, b.h, b.rects[r], b.num[r], &mut self.st, &mut self.trail);
                b.used[r] |= !ok || self.trail.len() > before;
            } else {
                break;
            }
        }
        for r in self.rooms.drain(..) {
            self.dirty[r as usize] = false;
        }
        ok
    }

    fn undo(&mut self, trail: usize, unions: usize) {
        while self.unions.len() > unions {
            let (small, big) = self.unions.pop().expect("longer than the mark");
            let (small, big) = (small as usize, big as usize);
            self.next.swap(big, small);
            self.parent[small] = small as u32;
            self.size[big] -= self.size[small];
        }
        for &i in &self.trail[trail..] {
            self.st[i as usize] = UNK;
            self.joined[i as usize] = false;
        }
        self.trail.truncate(trail);
        self.head = trail;
    }

    fn wait(&mut self, b: &Board, i: usize) {
        if self.st[i] == UNK && !self.waiting[i] && b.tile[b.room[i] as usize] <= self.upto {
            self.waiting[i] = true;
            self.probes.push_back(i as u32);
        }
    }

    /// Propagate for good and probe again near what that decides.
    fn keep(&mut self, b: &mut Board) -> bool {
        let from = self.trail.len().min(self.head);
        if !self.propagate(b, usize::MAX) {
            return false;
        }
        for k in from..self.trail.len() {
            let i = self.trail[k] as usize;
            let cell = Rect { x: (i % b.w) as u32, y: (i / b.w) as u32, w: 1, h: 1 };
            for j in b.around(cell, 2) {
                self.wait(b, j);
            }
        }
        true
    }

    /// Look at the rooms of the tiles from `from` on, and at what lies around them.
    fn start(&mut self, b: &mut Board, from: u32) -> bool {
        for r in b.rooms_of(from, self.upto) {
            self.mark(r as u32);
            for i in b.around(b.rects[r], 1) {
                if !self.lines(b, i) {
                    return false;
                }
                self.wait(b, i);
            }
        }
        self.keep(b)
    }

    /// Try both colours of the waiting cells and keep what the other refutes,
    /// until none waits. False on a contradiction.
    fn run(&mut self, b: &mut Board) -> bool {
        while let Some(i) = self.probes.pop_front() {
            let i = i as usize;
            self.waiting[i] = false;
            for v in [BLACK, WHITE] {
                if self.st[i] != UNK {
                    break;
                }
                let (trail, unions) = (self.trail.len(), self.unions.len());
                set(&mut self.st, &mut self.trail, i, v);
                let ok = self.propagate(b, PROBE_CELLS);
                self.undo(trail, unions);
                if !ok {
                    set(&mut self.st, &mut self.trail, i, BLACK + WHITE - v);
                    if !self.keep(b) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Take back everything after a mark.
    fn back(&mut self, trail: usize, unions: usize) {
        self.undo(trail, unions);
        for i in self.probes.drain(..) {
            self.waiting[i as usize] = false;
        }
    }

    /// Cut a room near the open cell `i`, keeping the solution. What was
    /// deduced still holds: the rules only get stricter.
    fn tighten(&mut self, b: &mut Board, sol: &mut [bool], i: usize, from: u32, rng: &mut Rng) -> bool {
        let cell = Rect { x: (i % b.w) as u32, y: (i / b.w) as u32, w: 1, h: 1 };
        let near = std::iter::once(i).chain(b.around(cell, 2));
        for c in near.collect::<Vec<_>>() {
            let r = b.room[c] as usize;
            let rect = b.rects[r];
            if b.tile[r] < from
                || b.tile[r] > self.upto
                || !split(b.w, b.h, &mut b.rects, &mut b.room, sol, r, (true, true), false, rng)
            {
                continue;
            }
            b.cut(sol, r);
            self.dirty.push(false);
            for j in b.around(rect, 1) {
                self.mark(b.room[j]);
                if !self.lines(b, j) {
                    return false;
                }
            }
            for j in b.around(rect, 2) {
                self.wait(b, j);
            }
            return true;
        }
        false
    }
}

/// Rooms and a shading with one solution, at any size. The board is proved
/// tile by tile, in reading order, using only the rooms reached so far: a
/// cell once proved keeps its colour, and the rules that proved it stay. So
/// the whole run is one proof of the finished board, and what has to be
/// changed, where the deductions stop, is taken back only as far as the last
/// proved tile. There rooms are cut, which a proof survives, and where no cut
/// keeps the shading, the cells not yet proved are shaded anew.
fn make_large(w: usize, h: usize, rng: &mut Rng) -> Result<Made, String> {
    let n = w * h;
    let across = w.div_ceil(TILE);
    let tiles = (across * h.div_ceil(TILE)) as u32;
    'attempt: for _ in 0..ATTEMPTS {
        let mut sol = shade(w, h, rng);
        let (rects, room) = rooms(w, h, &mut sol, rng);
        let num = counts(&rects, &sol, w);
        let mut b = Board::new(w, h, rects, room, num);
        for (t, r) in b.tile.iter_mut().zip(&b.rects) {
            *t = (r.y as usize / TILE * across + r.x as usize / TILE) as u32;
        }
        let mut p = Prover::new(&b);
        // Where each tile's proof began.
        let mut marks: Vec<(usize, usize)> = Vec::new();
        let mut backs = 0;
        let mut k = 0;
        while k < tiles {
            marks.push((p.trail.len(), p.unions.len()));
            p.upto = k;
            let mut from = k;
            let mut pass = 0;
            loop {
                if !(p.start(&mut b, from) && p.run(&mut b)) {
                    return Err("the Heyawake prover contradicted itself".into());
                }
                let mut open: Vec<usize> = b
                    .rooms_of(from, k)
                    .into_iter()
                    .flat_map(|r| b.rects[r].cells(w))
                    .filter(|&i| p.st[i] == UNK)
                    .collect();
                rng.shuffle(&mut open);
                let mut stuck = Vec::new();
                for i in open {
                    while p.st[i] == UNK {
                        if !p.tighten(&mut b, &mut sol, i, from, rng) {
                            stuck.push(i);
                            break;
                        }
                        if !(p.keep(&mut b) && p.run(&mut b)) {
                            return Err("the Heyawake prover contradicted itself".into());
                        }
                    }
                }
                if stuck.is_empty() {
                    break;
                }
                pass += 1;
                if pass == PASSES {
                    // Too much is fixed around the place: open the tile before as well.
                    backs += 1;
                    if from == 0 || backs > BACKS {
                        continue 'attempt;
                    }
                    from -= 1;
                    pass = 0;
                }
                // Tiles proved together share a mark: they open together.
                while from > 0 && marks[from as usize - 1] == marks[from as usize] {
                    from -= 1;
                }
                let (trail, unions) = marks[from as usize];
                p.back(trail, unions);
                // The tiles opened again began no later than this.
                marks[from as usize..].fill((trail, unions));
                // Cuts pile up over the tries and pin the shading: join them again.
                if pass % REJOIN == 0 {
                    let cells: Vec<usize> = b.rooms_of(from, k).into_iter().flat_map(|r| b.rects[r].cells(w)).collect();
                    for i in cells {
                        if rng.below(3) == 0 {
                            let r = b.room[i] as usize;
                            merge(&mut b, r, from);
                        }
                    }
                }
                reshade(&mut b, &mut sol, &stuck, &p.st, from, 2 + pass / 2 % 7, rng);
                p.dirty.resize(b.rects.len(), false);
                for r in b.rooms_of(from, tiles - 1) {
                    b.num[r] = b.count(&sol, r);
                }
            }
            marks.truncate(k as usize + 1);
            k += 1;
        }
        // Every cell proved, or the board is not used.
        if p.trail.len() != n || (0..b.rects.len()).any(|r| b.num[r] != b.count(&sol, r)) {
            continue;
        }
        // A number that never forced a cell is not needed for the proof.
        let shown = b.used.clone();
        return Ok((b.rects, sol, shown));
    }
    Err("could not generate a Heyawake board; try another seed".into())
}

/// Cut a room at each stuck place and shade the cells around it anew so that
/// the rules hold again. Only what is open in `st`, and rooms of tiles from
/// `from` on, are changed.
fn reshade(b: &mut Board, sol: &mut [bool], stuck: &[usize], st: &[u8], from: u32, by: usize, rng: &mut Rng) {
    let (w, h) = (b.w, b.h);
    let mut done = vec![false; w * h];
    for &i in stuck {
        if done[i] {
            continue;
        }
        let cell = Rect { x: (i % w) as u32, y: (i / w) as u32, w: 1, h: 1 };
        let mut near: Vec<usize> = b.around(cell, 2).filter(|&c| b.tile[b.room[c] as usize] >= from).collect();
        rng.shuffle(&mut near);
        // A place that stays open gets other shading and other rooms.
        if by > MERGE_FROM {
            stir(b, sol, st, cell, by, rng);
            near.iter().any(|&c| {
                let r = b.room[c] as usize;
                merge(b, r, from)
            });
        }
        let near: Vec<usize> = b.around(cell, 2).filter(|&c| b.tile[b.room[c] as usize] >= from).collect();
        if !(0..RESHADE_TRIES.min(near.len())).any(|_| {
            let c = near[rng.below(near.len())];
            cut_anew(b, sol, st, b.room[c] as usize, rng)
        }) {
            // No cut works here: other numbers may still say more.
            stir(b, sol, st, cell, by, rng);
        }
        for j in b.around(cell, by + 2) {
            done[j] = true;
        }
    }
}

/// Join room `r` to a room beside it that makes a rectangle of at most
/// [`ROOM_SIDE`] a side. Every line rule still holds: a border goes.
fn merge(b: &mut Board, r: usize, from: u32) -> bool {
    let a = b.rects[r];
    let beside = b.around(a, 1).map(|c| b.room[c] as usize).find(|&q| {
        let o = b.rects[q];
        q != r
            && b.tile[q] >= from
            && ((o.x == a.x && o.w == a.w && (o.y + o.h == a.y || a.y + a.h == o.y) && o.h + a.h <= ROOM_SIDE as u32)
                || (o.y == a.y
                    && o.h == a.h
                    && (o.x + o.w == a.x || a.x + a.w == o.x)
                    && o.w + a.w <= ROOM_SIDE as u32))
    });
    let Some(q) = beside else { return false };
    let (o, keep, gone) = (b.rects[q], r.min(q), r.max(q));
    let (x, y) = (a.x.min(o.x), a.y.min(o.y));
    let joined = Rect { x, y, w: (a.x + a.w).max(o.x + o.w) - x, h: (a.y + a.h).max(o.y + o.h) - y };
    b.rects[keep] = joined;
    b.tile[keep] = b.tile[keep].max(b.tile[gone]);
    b.tile.swap_remove(gone);
    b.rects.swap_remove(gone);
    b.num.swap_remove(gone);
    b.used.swap_remove(gone);
    for c in joined.cells(b.w) {
        b.room[c] = keep as u32;
    }
    if let Some(&moved) = b.rects.get(gone) {
        for c in moved.cells(b.w) {
            b.room[c] = gone as u32;
        }
    }
    true
}

/// Cut room `r` anywhere, then find a shading for the cells near it that
/// keeps every rule. False, with nothing changed, when none was found.
fn cut_anew(b: &mut Board, sol: &mut [bool], st: &[u8], r: usize, rng: &mut Rng) -> bool {
    let w = b.w;
    let rect = b.rects[r];
    let mut cuts: Vec<(bool, u32)> = (1..rect.w).map(|c| (true, c)).chain((1..rect.h).map(|c| (false, c))).collect();
    rng.shuffle(&mut cuts);
    for (vertical, cut) in cuts.into_iter().take(3) {
        let (first, second) = if vertical {
            (Rect { w: cut, ..rect }, Rect { x: rect.x + cut, w: rect.w - cut, ..rect })
        } else {
            (Rect { h: cut, ..rect }, Rect { y: rect.y + cut, h: rect.h - cut, ..rect })
        };
        let id = b.rects.len() as u32;
        for i in second.cells(w) {
            b.room[i] = id;
        }
        b.rects[r] = first;
        b.rects.push(second);
        if shade_anew(b, sol, st, rect, rng) {
            b.cut(sol, r);
            return true;
        }
        b.rects.pop();
        b.rects[r] = rect;
        for i in second.cells(w) {
            b.room[i] = r as u32;
        }
    }
    false
}

/// Change the shading near `rect` by small steps: turn a cell over and repair
/// the lines around it. Every rule holds after each step.
fn stir(b: &Board, sol: &mut [bool], st: &[u8], rect: Rect, by: usize, rng: &mut Rng) {
    let area: Vec<usize> = b.around(rect, by).filter(|&i| st[i] == UNK).collect();
    if area.is_empty() {
        return;
    }
    for _ in 0..area.len() / 4 + 1 {
        let c = area[rng.below(area.len())];
        let cell = Rect { x: (c % b.w) as u32, y: (c / b.w) as u32, w: 1, h: 1 };
        let near: Vec<usize> = b.around(cell, 4).filter(|&i| st[i] == UNK).collect();
        let was: Vec<bool> = near.iter().map(|&i| sol[i]).collect();
        let turned = if sol[c] {
            sol[c] = false;
            true
        } else {
            for j in neighbours(c, b.w, b.h).filter(|&j| st[j] == UNK) {
                sol[j] = false;
            }
            sol[c] = may_shade(b, sol, c);
            sol[c]
        };
        let mut nodes = RESHADE_NODES / 8;
        if !(turned && cover(b, sol, &near, &near, if sol[c] { usize::MAX } else { c }, &mut nodes, rng)) {
            for (&i, &v) in near.iter().zip(&was) {
                sol[i] = v;
            }
        }
    }
}

/// Shade the open cells at most 2 from `rect` anew, keeping every rule. False,
/// with nothing changed, when the search found no way.
fn shade_anew(b: &Board, sol: &mut [bool], st: &[u8], rect: Rect, rng: &mut Rng) -> bool {
    let area: Vec<usize> = b.around(rect, 2).filter(|&i| st[i] == UNK).collect();
    let was: Vec<bool> = area.iter().map(|&i| sol[i]).collect();
    for &i in &area {
        sol[i] = false;
    }
    let mut nodes = RESHADE_NODES;
    // Lines a new border made may hold no cell that can change.
    let look: Vec<usize> = b.around(rect, 2).collect();
    if cover(b, sol, &look, &area, usize::MAX, &mut nodes, rng) {
        let mut order: Vec<u32> = area.iter().map(|&i| i as u32).collect();
        rng.shuffle(&mut order);
        // More shading breaks no line.
        for c in order {
            let c = c as usize;
            if may_shade(b, sol, c) {
                sol[c] = true;
            }
        }
        return true;
    }
    for (&i, &v) in area.iter().zip(&was) {
        sol[i] = v;
    }
    false
}

/// Whether `c` may be shaded: no shaded neighbour, and the cells beside it
/// still reach each other within [`DETOUR`] cells of it, so no unshaded cell
/// is cut off. (Sufficient, not necessary.)
fn may_shade(b: &Board, sol: &[bool], c: usize) -> bool {
    let (w, h) = (b.w, b.h);
    if sol[c] || neighbours(c, w, h).any(|j| sol[j]) {
        return false;
    }
    if keeps_connected(sol, c, w, h) {
        return true;
    }
    const SIDE: usize = 2 * DETOUR + 1;
    let (x0, y0) = ((c % w).saturating_sub(DETOUR), (c / w).saturating_sub(DETOUR));
    let local = |i: usize| {
        let (x, y) = ((i % w).checked_sub(x0)?, (i / w).checked_sub(y0)?);
        (x < SIDE && y < SIDE).then(|| y * SIDE + x)
    };
    let mut seen = [false; SIDE * SIDE];
    let mut stack = [0usize; SIDE * SIDE];
    let mut len = 0;
    if let Some(start) = neighbours(c, w, h).next() {
        seen[local(start).expect("beside c")] = true;
        stack[0] = start;
        len = 1;
    }
    while len > 0 {
        len -= 1;
        for j in neighbours(stack[len], w, h) {
            if j != c
                && !sol[j]
                && let Some(k) = local(j).filter(|&k| !seen[k])
            {
                seen[k] = true;
                stack[len] = j;
                len += 1;
            }
        }
    }
    neighbours(c, w, h).all(|j| seen[local(j).expect("beside c")])
}

/// A line window through a cell of `area` with no shaded cell, as its first
/// cell, length and step.
fn bare_window(b: &Board, sol: &[bool], area: &[usize]) -> Option<(usize, usize, usize)> {
    for &i in area {
        let (x, y) = (i % b.w, i / b.w);
        for (step, pos, len) in [(1, x, b.w), (b.w, y, b.h)] {
            let first = i - pos * step;
            let across = |a: usize| {
                let r = b.rects[b.room[first + a * step] as usize];
                if step == 1 { (r.x as usize, r.w as usize) } else { (r.y as usize, r.h as usize) }
            };
            for a in [Some(pos), pos.checked_sub(1), (pos + 1 < len).then_some(pos + 1)].into_iter().flatten() {
                let (start, size) = across(a);
                if start == 0 || start + size >= len || pos + 1 < start || pos > start + size {
                    continue;
                }
                if !(start - 1..=start + size).any(|c| sol[first + c * step]) {
                    return Some((first + (start - 1) * step, size + 2, step));
                }
            }
        }
    }
    None
}

/// Shade cells of `area` until every line window through it holds one, by a
/// randomized search of at most `nodes` steps. Shaded cells never touch and
/// the rest stay connected.
fn cover(
    b: &Board,
    sol: &mut [bool],
    look: &[usize],
    area: &[usize],
    not: usize,
    nodes: &mut usize,
    rng: &mut Rng,
) -> bool {
    let Some((start, len, step)) = bare_window(b, sol, look) else { return true };
    let mut cells: Vec<usize> = (0..len).map(|k| start + k * step).filter(|c| area.contains(c)).collect();
    rng.shuffle(&mut cells);
    for c in cells {
        if *nodes == 0 {
            return false;
        }
        if c == not || !may_shade(b, sol, c) {
            continue;
        }
        *nodes -= 1;
        sol[c] = true;
        if cover(b, sol, look, area, not, nodes, rng) {
            return true;
        }
        sol[c] = false;
    }
    false
}

const UNK: u8 = 0;
const WHITE: u8 = 1;
const BLACK: u8 = 2;

fn set(st: &mut [u8], q: &mut Vec<u32>, i: usize, v: u8) -> bool {
    if st[i] == v {
        true
    } else if st[i] != UNK {
        false
    } else {
        st[i] = v;
        q.push(i as u32);
        true
    }
}

/// Choose `left` more mutually non-adjacent cells among `nu`; record which
/// are in every choice (`and`) and in some choice (`or`).
fn choose(start: usize, left: usize, chosen: u32, nu: usize, adj: &[u32; 16], acc: &mut (u32, u32, bool)) {
    if left == 0 {
        acc.0 &= chosen;
        acc.1 |= chosen;
        acc.2 = true;
        return;
    }
    let full = (1u32 << nu) - 1;
    for a in start..nu {
        if nu - a < left || (acc.2 && acc.0 == 0 && acc.1 == full) {
            return;
        }
        if chosen & adj[a] == 0 {
            choose(a + 1, left - 1, chosen | 1 << a, nu, adj, acc);
        }
    }
}

/// Deduction with the rules a player uses.
struct Solver<'a> {
    w: usize,
    h: usize,
    room: &'a [u32],
    rects: &'a [Rect],
    /// Each room's number, -1 when hidden.
    num: &'a [i32],
    wins: Vec<Win>,
    /// Up to six windows per cell, `u32::MAX` for none.
    cell_wins: Vec<[u32; 6]>,
    /// Probes check connectivity too (small boards).
    deep: bool,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, room: &'a [u32], rects: &'a [Rect], num: &'a [i32]) -> Solver<'a> {
        let mut wins = Vec::new();
        let mut line = |start: usize, step: usize, len: usize| {
            // Room segments along the line; each inner one gives a window.
            let mut segs = vec![0usize];
            for k in 1..len {
                if room[start + k * step] != room[start + (k - 1) * step] {
                    segs.push(k);
                }
            }
            segs.push(len);
            for s in 1..segs.len().saturating_sub(2) {
                let (a, b) = (segs[s], segs[s + 1]);
                wins.push(Win { start: (start + (a - 1) * step) as u32, len: (b - a + 2) as u32, step: step as u32 });
            }
        };
        for y in 0..h {
            line(y * w, 1, w);
        }
        for x in 0..w {
            line(x, w, h);
        }
        let mut cell_wins = vec![[u32::MAX; 6]; w * h];
        for (k, win) in wins.iter().enumerate() {
            for i in win.cells() {
                if let Some(slot) = cell_wins[i].iter_mut().find(|s| **s == u32::MAX) {
                    *slot = k as u32;
                }
            }
        }
        Solver { w, h, room, rects, num, wins, cell_wins, deep: w * h <= DEEP_LIMIT }
    }

    fn room_check(&self, r: usize, st: &mut [u8], q: &mut Vec<u32>) -> bool {
        room_forced(self.w, self.h, self.rects[r], self.num[r], st, q)
    }

    fn win_check(&self, k: usize, st: &mut [u8], q: &mut Vec<u32>) -> bool {
        let (mut last, mut open) = (0, 0);
        for i in self.wins[k].cells() {
            match st[i] {
                BLACK => return true,
                UNK => {
                    open += 1;
                    last = i;
                }
                _ => {}
            }
        }
        match open {
            0 => false,
            1 => set(st, q, last, BLACK),
            _ => true,
        }
    }

    /// Local rules until nothing changes; false on a contradiction.
    fn local(&self, st: &mut [u8], q: &mut Vec<u32>, dirty: &mut [bool], rq: &mut Vec<u32>) -> bool {
        loop {
            while let Some(i) = q.pop() {
                let i = i as usize;
                if st[i] == BLACK {
                    for j in neighbours(i, self.w, self.h) {
                        if !set(st, q, j, WHITE) {
                            return false;
                        }
                    }
                }
                for &k in &self.cell_wins[i] {
                    if k != u32::MAX && !self.win_check(k as usize, st, q) {
                        return false;
                    }
                }
                // A cell's colour matters to its own room and, when black, to its neighbours' rooms.
                for r in std::iter::once(self.room[i]).chain(neighbours(i, self.w, self.h).map(|j| self.room[j])) {
                    if !dirty[r as usize] {
                        dirty[r as usize] = true;
                        rq.push(r);
                    }
                }
            }
            let Some(r) = rq.pop() else { return true };
            dirty[r as usize] = false;
            if !self.room_check(r as usize, st, q) {
                return false;
            }
        }
    }

    /// Connectivity: an undecided cut cell between white cells is white; an
    /// undecided cell cut off from every white is black. `None` on a
    /// contradiction, else whether anything changed.
    fn connect(&self, st: &mut [u8], q: &mut Vec<u32>) -> Option<bool> {
        let (w, h, n) = (self.w, self.h, self.w * self.h);
        let Some(root) = (0..n).find(|&i| st[i] == WHITE) else { return Some(false) };
        let mut disc = vec![u32::MAX; n];
        let mut low = vec![0u32; n];
        let mut wsub = vec![0u32; n];
        let mut stack: Vec<(u32, u8)> = vec![(root as u32, 0)];
        disc[root] = 0;
        wsub[root] = 1;
        let mut t = 1;
        let mut marks = Vec::new();
        while let Some(top) = stack.last_mut() {
            let v = top.0 as usize;
            if top.1 < 4 {
                let dir = top.1;
                top.1 += 1;
                let (x, y) = (v % w, v / w);
                let u = match dir {
                    0 if x > 0 => v - 1,
                    1 if x + 1 < w => v + 1,
                    2 if y > 0 => v - w,
                    3 if y + 1 < h => v + w,
                    _ => continue,
                };
                if st[u] == BLACK {
                    continue;
                }
                if disc[u] == u32::MAX {
                    disc[u] = t;
                    low[u] = t;
                    t += 1;
                    wsub[u] = (st[u] == WHITE) as u32;
                    stack.push((u as u32, 0));
                } else {
                    low[v] = low[v].min(disc[u]);
                }
            } else {
                stack.pop();
                if let Some(&(p, _)) = stack.last() {
                    let p = p as usize;
                    low[p] = low[p].min(low[v]);
                    wsub[p] += wsub[v];
                    // Removing p cuts v's subtree, which holds a white, from the root.
                    if low[v] >= disc[p] && wsub[v] > 0 && st[p] == UNK {
                        marks.push(p);
                    }
                }
            }
        }
        let mut changed = false;
        for i in 0..n {
            if disc[i] == u32::MAX {
                match st[i] {
                    WHITE => return None,
                    UNK => {
                        set(st, q, i, BLACK);
                        changed = true;
                    }
                    _ => {}
                }
            }
        }
        for p in marks {
            if st[p] == UNK {
                set(st, q, p, WHITE);
                changed = true;
            } else if st[p] == BLACK {
                return None;
            }
        }
        Some(changed)
    }

    fn propagate(&self, st: &mut [u8], q: &mut Vec<u32>) -> bool {
        let mut dirty = vec![false; self.rects.len()];
        let mut rq = Vec::new();
        loop {
            if !self.local(st, q, &mut dirty, &mut rq) {
                return false;
            }
            match self.connect(st, q) {
                None => return false,
                Some(true) => {}
                Some(false) => return true,
            }
        }
    }

    /// Every rule checked once for the decided cells, then propagated; false
    /// on a contradiction.
    fn init(&self, st: &mut [u8]) -> bool {
        let n = self.w * self.h;
        let mut q: Vec<u32> = (0..n as u32).filter(|&i| st[i as usize] != UNK).collect();
        (0..self.rects.len()).all(|r| self.room_check(r, st, &mut q))
            && (0..self.wins.len()).all(|k| self.win_check(k, st, &mut q))
            && self.propagate(st, &mut q)
    }

    /// Some complete shading extending `st` (already initialised), by a
    /// randomized depth-first search of at most `nodes` steps.
    fn find(&self, st: &[u8], mut nodes: usize, rng: &mut Rng) -> Option<Vec<u8>> {
        let mut stack = vec![st.to_vec()];
        while let Some(cur) = stack.pop() {
            let Some(i) = cur.iter().position(|&s| s == UNK) else { return Some(cur) };
            let first = if rng.below(3) != 0 { BLACK } else { WHITE };
            // The preferred value goes on the stack last, so it is tried first.
            for v in [BLACK + WHITE - first, first] {
                if nodes == 0 {
                    return None;
                }
                nodes -= 1;
                let mut next = cur.clone();
                let mut q = Vec::new();
                set(&mut next, &mut q, i, v);
                if self.propagate(&mut next, &mut q) {
                    stack.push(next);
                }
            }
        }
        None
    }

    /// Deduce from `st`; `Some(true)` when every cell is decided, `Some(false)`
    /// when stuck (or out of probes), `None` on a contradiction.
    fn solve(&self, st: &mut [u8], budget: &mut usize) -> Option<bool> {
        let n = self.w * self.h;
        if !self.init(st) {
            return None;
        }
        let mut trial = vec![UNK; n];
        // Shallow probes use the local rules only: connectivity per probe costs the whole board.
        let mut dirty = vec![false; self.rects.len()];
        let mut rq = Vec::new();
        loop {
            let mut progress = false;
            let mut any = false;
            for i in 0..n {
                if st[i] != UNK {
                    continue;
                }
                any = true;
                if *budget == 0 {
                    return Some(false);
                }
                *budget -= 1;
                for v in [BLACK, WHITE] {
                    trial.copy_from_slice(st);
                    let mut tq = Vec::new();
                    set(&mut trial, &mut tq, i, v);
                    let ok = if self.deep {
                        self.propagate(&mut trial, &mut tq)
                    } else {
                        let ok = self.local(&mut trial, &mut tq, &mut dirty, &mut rq);
                        dirty.fill(false);
                        rq.clear();
                        ok
                    };
                    if !ok {
                        let mut q = Vec::new();
                        set(st, &mut q, i, BLACK + WHITE - v);
                        if !self.propagate(st, &mut q) {
                            return None;
                        }
                        progress = true;
                        break;
                    }
                }
            }
            if !any {
                return Some(true);
            }
            if !progress {
                return Some(false);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Counters say there are touching shades or wrong rooms.
    Open,
    /// A run of unshaded cells crosses two borders.
    Line,
    /// The unshaded cells fall apart.
    Split,
    Solved,
}

struct HeyGame {
    w: usize,
    h: usize,
    room: Vec<u32>,
    rects: Vec<Rect>,
    num: Vec<i32>,
    numbered: usize,
    sol: Vec<bool>,
    /// 0 empty, 1 shaded, 2 dot.
    st: Vec<u8>,
    /// Shaded cells per room.
    cnt: Vec<i32>,
    /// Pairs of side-adjacent shaded cells.
    touch: usize,
    /// Numbered rooms whose count is off.
    off: usize,
    verdict: Verdict,
    /// Several moves are being applied: whether they solve is looked at after the last.
    batch: bool,
    stroke: u8,
    cursor: Cursor,
}

enum HeyMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl HeyGame {
    fn is_off(&self, r: usize) -> bool {
        self.num[r] >= 0 && self.cnt[r] != self.num[r]
    }

    fn black_nb(&self, i: usize) -> usize {
        neighbours(i, self.w, self.h).filter(|&j| self.st[j] == 1).count()
    }

    fn recount(&mut self) {
        self.cnt.fill(0);
        self.touch = 0;
        for i in 0..self.st.len() {
            if self.st[i] == 1 {
                self.cnt[self.room[i] as usize] += 1;
                if i % self.w + 1 < self.w && self.st[i + 1] == 1 {
                    self.touch += 1;
                }
                if i + self.w < self.st.len() && self.st[i + self.w] == 1 {
                    self.touch += 1;
                }
            }
        }
        self.off = (0..self.rects.len()).filter(|&r| self.is_off(r)).count();
        self.refresh();
    }

    fn set(&mut self, i: usize, new: u8) {
        let old = self.st[i];
        if (old == 1) != (new == 1) {
            let r = self.room[i] as usize;
            let was = self.is_off(r);
            if new == 1 {
                self.touch += self.black_nb(i);
                self.cnt[r] += 1;
            } else {
                self.touch -= self.black_nb(i);
                self.cnt[r] -= 1;
            }
            self.off = self.off + self.is_off(r) as usize - was as usize;
        }
        self.st[i] = new;
    }

    /// The full checks, only when the counters allow a win.
    fn refresh(&mut self) {
        if self.batch {
            return;
        }
        self.verdict = if self.touch > 0 || self.off > 0 {
            Verdict::Open
        } else if !line_ok(self.w, self.h, &self.room, |i| self.st[i] == 1) {
            Verdict::Line
        } else if !self.flood() {
            Verdict::Split
        } else {
            Verdict::Solved
        };
    }

    fn flood(&self) -> bool {
        let Some(start) = self.st.iter().position(|&s| s != 1) else { return false };
        let total = self.st.iter().filter(|&&s| s != 1).count();
        let mut seen = vec![false; self.st.len()];
        seen[start] = true;
        let mut stack = vec![start];
        let mut count = 1;
        while let Some(i) = stack.pop() {
            for j in neighbours(i, self.w, self.h) {
                if self.st[j] != 1 && !seen[j] {
                    seen[j] = true;
                    count += 1;
                    stack.push(j);
                }
            }
        }
        count == total
    }

    /// A press on cell `i`: the left button shades or clears it, the right one
    /// sets or removes a dot.
    fn click(&self, i: usize, button: Button) -> Act<HeyMove> {
        let new = match button {
            Button::Left => (self.st[i] != 1) as u8,
            Button::Right => {
                if self.st[i] == 2 {
                    0
                } else {
                    2
                }
            }
            Button::Middle => return Act::None,
        };
        Act::Move(HeyMove::Set(i as u32, new))
    }

    fn paint(&self, x: f32, y: f32) -> Act<HeyMove> {
        match cell_at(x, y, self.w, self.h) {
            Some(i) if self.st[i] != self.stroke => Act::Move(HeyMove::Set(i as u32, self.stroke)),
            _ => Act::None,
        }
    }

    fn fill(&self, i: usize, t: &Theme) -> u32 {
        match self.st[i] {
            1 if self.black_nb(i) > 0 => t.err,
            1 => t.ink,
            _ => t.cell,
        }
    }

    fn flat(&self, i: usize, t: &Theme) -> u32 {
        if self.st[i] == 1 { t.ink } else { t.cell }
    }
}

impl Rules for HeyGame {
    type Move = HeyMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &HeyMove) -> Option<String> {
        let HeyMove::Set(i, v) = *mv else { return None };
        let what = match v {
            1 => "black",
            2 => "dot",
            _ => "cleared",
        };
        Some(format!("r{}c{} {what}", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<HeyMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let act = cell.map_or(Act::None, |i| self.click(i, button));
                // A drag from here repeats what the press did.
                if let Act::Move(HeyMove::Set(_, new)) = act {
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

    fn apply(&mut self, mv: HeyMove) -> HeyMove {
        match mv {
            HeyMove::Set(i, s) => {
                let old = self.st[i as usize];
                self.set(i as usize, s);
                self.refresh();
                HeyMove::Set(i, old)
            }
            HeyMove::All(new) => {
                let old = std::mem::replace(&mut self.st, new);
                self.recount();
                HeyMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.verdict == Verdict::Solved
    }

    fn solve_move(&self) -> HeyMove {
        HeyMove::All(self.sol.iter().map(|&b| b as u8).collect())
    }

    fn solve_steps(&self) -> Option<Vec<HeyMove>> {
        crate::game::cell_steps(
            &self.st,
            |i, s| crate::game::mark(self.sol[i], s, 1, 0),
            |i, v| HeyMove::Set(i as u32, v),
        )
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
        self.refresh();
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} rooms right.", self.numbered - self.off, self.numbered);
        if self.touch > 0 {
            s.push_str(&format!(
                " {} touching pair{} of shaded cells.",
                self.touch,
                if self.touch == 1 { "" } else { "s" }
            ));
        }
        s.push_str(match self.verdict {
            Verdict::Open => "",
            Verdict::Line => " A line of unshaded cells crosses two room borders.",
            Verdict::Split => " The unshaded cells are not all connected.",
            Verdict::Solved => " Solved.",
        });
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let colour = |i: usize| if s == 1 { self.fill(i, t) } else { self.flat(i, t) };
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
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
            if v.scale >= 3.0 {
                // Room borders, merged into runs.
                let width = 0.07;
                for y in y0.max(1)..y1 {
                    let mut x = x0;
                    while x < x1 {
                        let wall = |x: usize| self.room[(y - 1) * w + x] != self.room[y * w + x];
                        let (start, on) = (x, wall(x));
                        x += 1;
                        while x < x1 && wall(x) == on {
                            x += 1;
                        }
                        if on {
                            c.line(
                                start as f32 - width / 2.0,
                                y as f32,
                                x as f32 + width / 2.0,
                                y as f32,
                                width,
                                t.grid_bold,
                            );
                        }
                    }
                }
                for x in x0.max(1)..x1 {
                    let mut y = y0;
                    while y < y1 {
                        let wall = |y: usize| self.room[y * w + x - 1] != self.room[y * w + x];
                        let (start, on) = (y, wall(y));
                        y += 1;
                        while y < y1 && wall(y) == on {
                            y += 1;
                        }
                        if on {
                            c.line(
                                x as f32,
                                start as f32 - width / 2.0,
                                x as f32,
                                y as f32 + width / 2.0,
                                width,
                                t.grid_bold,
                            );
                        }
                    }
                }
            }
            if v.scale >= 5.0 {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = y * w + x;
                        if self.st[i] == 2 {
                            c.disc(x as f32 + 0.5, y as f32 + 0.5, 0.1, t.ink_soft);
                        }
                        if v.scale < 9.0 {
                            continue;
                        }
                        let r = self.room[i] as usize;
                        let rect = self.rects[r];
                        if self.num[r] < 0 || rect.x as usize != x || rect.y as usize != y {
                            continue;
                        }
                        let col = if self.cnt[r] > self.num[r] {
                            t.err
                        } else if self.cnt[r] == self.num[r] {
                            t.ink_soft
                        } else if self.st[i] == 1 {
                            t.cell
                        } else {
                            t.ink
                        };
                        c.num(x as f32 + 0.24, y as f32 + 0.27, 0.36, col, self.num[r] as u64);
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

    fn sample(w: usize, h: usize, seed: &str) -> Decoded {
        let desc = crate::generate("heyawake", &format!("w={w},h={h}"), seed).unwrap();
        decode(&desc).unwrap()
    }

    fn connected(w: usize, h: usize, black: &[bool]) -> bool {
        let n = w * h;
        let Some(start) = (0..n).find(|&i| !black[i]) else { return false };
        let mut seen = vec![false; n];
        seen[start] = true;
        let mut stack = vec![start];
        let mut count = 1;
        while let Some(i) = stack.pop() {
            for j in neighbours(i, w, h) {
                if !black[j] && !seen[j] {
                    seen[j] = true;
                    count += 1;
                    stack.push(j);
                }
            }
        }
        count == black.iter().filter(|b| !**b).count()
    }

    /// The four rules, checked naively.
    fn valid(d: &Decoded, black: &[bool]) -> bool {
        let (w, h) = (d.w, d.h);
        for i in 0..w * h {
            if black[i] && neighbours(i, w, h).any(|j| black[j]) {
                return false;
            }
        }
        for (r, rect) in d.rects.iter().enumerate() {
            let want = rect.cells(w).filter(|&i| d.sol[i]).count();
            if d.shown[r] && rect.cells(w).filter(|&i| black[i]).count() != want {
                return false;
            }
        }
        // Every maximal white run, by brute force: count distinct room changes.
        for line in (0..h).map(|y| (y * w, 1, w)).chain((0..w).map(|x| (x, w, h))) {
            let (start, step, len) = line;
            let mut changes = 0;
            for k in 0..len {
                let i = start + k * step;
                if black[i] {
                    changes = 0;
                } else if k > 0 && !black[i - step] && d.room[i] != d.room[i - step] {
                    changes += 1;
                    if changes >= 2 {
                        return false;
                    }
                }
            }
        }
        connected(w, h, black)
    }

    fn count_answers(d: &Decoded, limit: usize) -> usize {
        let n = d.w * d.h;
        let mut black = vec![false; n];
        let mut found = 0;
        // Explicit stack over cells: (index, next choice).
        let mut stack: Vec<(usize, u8)> = vec![(0, 0)];
        while let Some(&mut (i, ref mut choice)) = stack.last_mut() {
            if i == n {
                if valid(d, &black) {
                    found += 1;
                    if found >= limit {
                        return found;
                    }
                }
                stack.pop();
                continue;
            }
            if *choice == 2 {
                black[i] = false;
                stack.pop();
                continue;
            }
            let b = *choice == 1;
            *choice += 1;
            black[i] = b;
            if b && ((i % d.w > 0 && black[i - 1]) || (i >= d.w && black[i - d.w])) {
                continue;
            }
            stack.push((i + 1, 0));
        }
        found
    }

    #[test]
    fn solutions_obey_the_rules() {
        for (w, h) in [(4, 4), (6, 6), (8, 8), (15, 12), (25, 20), (70, 50)] {
            for seed in ["a", "b", "c"] {
                let d = sample(w, h, seed);
                assert!(valid(&d, &d.sol), "{w}x{h} {seed}");
                if w * h <= PROVE_LIMIT {
                    let num: Vec<i32> = counts(&d.rects, &d.sol, w)
                        .iter()
                        .zip(&d.shown)
                        .map(|(&k, &s)| if s { k } else { -1 })
                        .collect();
                    let solver = Solver::new(w, h, &d.room, &d.rects, &num);
                    let mut st = vec![UNK; w * h];
                    assert_eq!(solver.solve(&mut st, &mut (w * h * PROBES_PER_CELL)), Some(true), "{w}x{h} {seed}");
                    assert!(st.iter().zip(&d.sol).all(|(&s, &b)| (s == BLACK) == b));
                }
            }
        }
    }

    #[test]
    fn small_boards_have_one_answer() {
        for (w, h, seeds) in [(4, 4, 6), (5, 5, 6), (6, 5, 3)] {
            for seed in 0..seeds {
                let d = sample(w, h, &format!("u{seed}"));
                assert_eq!(count_answers(&d, 2), 1, "{w}x{h} u{seed}");
            }
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("heyawake", "", "keys").unwrap();
        let d = decode(&desc).unwrap();
        let mut game = crate::load("heyawake", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for (i, &on) in d.sol.iter().enumerate() {
            press_at(&mut *game, d.w, &mut at, i, if on { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn clicking_the_solution_wins() {
        let desc = crate::generate("heyawake", "w=8,h=8", "play").unwrap();
        let d = decode(&desc).unwrap();
        let mut game = crate::load("heyawake", &desc).unwrap();
        let cells: Vec<usize> = (0..64).filter(|&i| d.sol[i]).collect();
        // A wrong shade first, then cleared again by a second click.
        let wrong = (0..64).find(|&i| !d.sol[i]).unwrap();
        for i in std::iter::once(wrong).chain(std::iter::once(wrong)).chain(cells.iter().copied()) {
            assert!(!game.solved());
            let (x, y) = ((i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5);
            game.input(&Input::Down { x, y, button: Button::Left });
            game.input(&Input::Up { x, y, button: Button::Left });
        }
        assert!(game.solved(), "{}", game.status());
        // A dot on an unshaded cell keeps it solved; shading one breaks it.
        let (x, y) = ((wrong % 8) as f32 + 0.5, (wrong / 8) as f32 + 0.5);
        game.input(&Input::Down { x, y, button: Button::Right });
        game.input(&Input::Up { x, y, button: Button::Right });
        assert!(game.solved());
        game.input(&Input::Down { x, y, button: Button::Left });
        game.input(&Input::Up { x, y, button: Button::Left });
        assert!(!game.solved());
    }

    /// Hashes of boards from before the setting `unique` came.
    const BEFORE: [(&str, &str, u32); 10] = [
        ("", "s1", 0xB02D_A569),
        ("", "s2", 0xCC0D_9CFE),
        ("w=25,h=20", "s1", 0x0C30_572E),
        ("w=25,h=20", "s2", 0xD705_8DE3),
        ("w=40,h=40", "s1", 0x5D48_D94C),
        ("w=40,h=40", "s2", 0x4A9C_BAD5),
        ("w=41,h=40", "s1", 0x651C_DE47),
        ("w=41,h=40", "s2", 0x8E01_1152),
        ("w=100,h=70", "s1", 0xB42F_0139),
        ("w=100,h=70", "s2", 0x27A2_370A),
    ];

    #[test]
    fn unique_off_is_unchanged() {
        for (params, seed, before) in BEFORE {
            for params in [params.to_string(), format!("{params},unique=off")] {
                let d = crate::generate("heyawake", &params, seed).unwrap();
                let hash = d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
                assert_eq!(hash, before, "{params} {seed}");
            }
        }
    }

    /// Whether the large boards' prover finishes from the shown numbers.
    fn proved(w: usize, h: usize, rects: Vec<Rect>, room: Vec<u32>, sol: &[bool], shown: &[bool]) -> bool {
        let num = counts(&rects, sol, w).iter().zip(shown).map(|(&k, &s)| if s { k } else { -1 }).collect();
        let mut b = Board::new(w, h, rects, room, num);
        let mut p = Prover::new(&b);
        p.start(&mut b, 0) && p.run(&mut b) && p.st.iter().zip(sol).all(|(&s, &on)| s == if on { BLACK } else { WHITE })
    }

    /// The small boards of the large boards' generator, counted by brute force.
    #[test]
    fn the_tiled_proof_leaves_one_answer() {
        for (w, h) in [(4, 4), (5, 5), (6, 5), (4, 7)] {
            for seed in 0..12 {
                let (rects, sol, shown) = make_large(w, h, &mut Rng::from_text(&format!("t{seed}"))).unwrap();
                let mut room = vec![0; w * h];
                for (r, rect) in rects.iter().enumerate() {
                    rect.cells(w).for_each(|i| room[i] = r as u32);
                }
                let d = Decoded { w, h, rects, room, sol, shown };
                assert!(valid(&d, &d.sol), "{w}x{h} t{seed}");
                assert_eq!(count_answers(&d, 2), 1, "{w}x{h} t{seed}");
            }
        }
    }

    #[test]
    fn unique_boards_above_the_limit_are_proved() {
        for (w, h) in [(41, 40), (100, 70), (4, 500)] {
            let desc = crate::generate("heyawake", &format!("w={w},h={h},unique=on"), "p").unwrap();
            let d = decode(&desc).unwrap();
            assert!(valid(&d, &d.sol), "{w}x{h}");
            assert!(proved(w, h, d.rects, d.room, &d.sol, &d.shown), "{w}x{h}");
        }
    }

    #[test]
    fn unique_is_switched_off_above_its_limit() {
        let off = crate::normalize("heyawake", "w=600,h=400,unique=on").unwrap();
        assert!(off.contains("unique=off"), "{off}");
    }

    #[test]
    fn large_board_generates() {
        let start = std::time::Instant::now();
        let d = sample(600, 400, "big");
        println!("600x400 in {:.2?}", start.elapsed());
        assert!(d.shown.iter().all(|&s| s));
        assert!(valid(&d, &d.sol));
    }
}
