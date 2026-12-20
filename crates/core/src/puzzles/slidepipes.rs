//! Sliding Pipes: shift whole rows and columns until the pipes form one network.
//!
//! Every cell holds a pipe piece. Shifting a row or column by one moves each
//! of its pieces a cell along; the piece pushed off one end returns at the
//! other. Pieces never turn. The goal is an arrangement in which every
//! connection meets a connection, none points off the board (unless `wrap`
//! is on, where the board's edges join up) and all cells hang together in one
//! network. The generator's network is a spanning tree and the number of
//! connections never changes, so such an arrangement is always a tree. Any
//! arrangement like that wins, not only the generator's.
//!
//! Everything is linear in the line shifted. A shift keeps the number of
//! mismatched edges up to date by recounting the edges along that line only
//! (O(w) or O(h)); a flood fill for connectivity runs only at zero
//! mismatches. Cells wired to the source are highlighted on boards of up to
//! 2^18 cells (flooded after every move there), not above.
//!
//! Bits: Right 1, Down 2, Left 4, Up 8.
//!
//! A shift is shown by the line's pieces sliding into place; one leaving the
//! board at one end comes in at the other, cut off at the board's edge.
//!
//! The cells are tiles ([`Tiles`]): a tile says what each of a piece's four
//! sides has (nothing, a connection, a loose end), whether it is powered and
//! whether it is the source. A sliding line's cells show the empty tile and its
//! pieces are drawn over them.
//!
//! World layout: the board is offset by one cell each way, the ring around
//! it holds the arrows that shift a line.

use super::rowshift::{self, Shifted};
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, TileGrid, Tiles,
    View, Writer,
};

pub struct SlidePipes;

const MAX_SIDE: usize = 1000;
const MAX_MOVES: usize = 100_000;
/// Boards with more cells than this do not track the powered set.
const TRACK_LIMIT: usize = 1 << 18;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;
/// Below this the arrows around the board are left out.
const ARROW_SCALE: f32 = 6.0;
/// How long the pieces of a shifted line take to slide, in milliseconds.
const SLIDE_MS: u32 = 130;
/// How far past the board's edge a sliding piece may reach, in cells: it shows
/// at both ends while it wraps.
const SPILL: f32 = 0.08;
/// Half the width of the frame around the board.
const FRAME_HALF: f32 = 0.035;
/// How much of a pipe's end is drawn again over the frame: the frame's half,
/// with room for a frame a whole pixel wide, down to [`DETAIL_SCALE`].
const STUB: f32 = 0.1;

static WRAP: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 4),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 4),
    ParamSpec::choice("wrap", "Wrap around", &WRAP, 0),
    ParamSpec::int("moves", "Scramble shifts (0: automatic)", 0, MAX_MOVES as i64, 0),
];

impl Puzzle for SlidePipes {
    fn id(&self) -> &'static str {
        "slidepipes"
    }
    fn name(&self) -> &'static str {
        "Sliding Pipes"
    }
    fn blurb(&self) -> &'static str {
        "Shift rows and columns of pipe pieces until they join into one network with no loose ends."
    }
    fn help(&self) -> &'static str {
        "Click an arrow in the margin to shift its row or column one cell that way (left click) or the other \
         way (right click); the piece pushed off one end returns at the other. You can also drag a piece along \
         its row or column. Pieces never turn. Every connection must meet a connection, none may point off the \
         board (unless wrap is on, when the edges join up), and all pieces must form one network. Any such \
         arrangement wins, not only the one the puzzle was made from. Small red dots mark loose ends; the \
         square is the source, and pieces wired to it are highlighted (not tracked above about 260 000 cells). \
         Solve goes on from where you are, each line it shifts (by any number of cells) being an undo step, or \
         many to one on larger boards (beyond about 200×150: all at once); the way is not proven shortest."
    }
    fn animated(&self) -> bool {
        true
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4×4", "w=4,h=4,wrap=off,moves=0"),
            ("3×3", "w=3,h=3,wrap=off,moves=0"),
            ("5×5", "w=5,h=5,wrap=off,moves=0"),
            ("4×4 wrap", "w=4,h=4,wrap=on,moves=0"),
            ("7×7", "w=7,h=7,wrap=off,moves=0"),
            ("20×15", "w=20,h=15,wrap=off,moves=0"),
            ("100×70", "w=100,h=70,wrap=off,moves=0"),
            ("1000×700", "w=1000,h=700,wrap=off,moves=0"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let wrap = p.get("wrap") == 1;
        let n = w * h;
        let moves = match p.usize("moves") {
            0 => 3 * (w + h),
            m => m,
        };
        let masks = grow(w, h, wrap, rng);
        let mut perm: Vec<u32> = (0..n as u32).collect();
        let mut last = (false, usize::MAX, false);
        let mut done = 0;
        loop {
            // After the requested shifts, go on until the board is not solved.
            if done >= moves && !is_solved(w, h, wrap, &masks, &perm) {
                break;
            }
            let vert = rng.below(2) == 1;
            let line = rng.below(if vert { w } else { h });
            let fwd = rng.below(2) == 1;
            if (vert, line) == (last.0, last.1) && fwd != last.2 {
                continue;
            }
            last = (vert, line, fwd);
            rotate_line(&mut perm, w, h, vert, line, if fwd { 1 } else { -1 });
            done += 1;
        }
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.u8(wrap as u8);
        out.bytes(&masks);
        for &q in &perm {
            out.var(q as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

/// Rotate row or column `line` by `k` places towards higher coordinates.
fn rotate_line<T: Copy>(a: &mut [T], w: usize, h: usize, vert: bool, line: usize, k: i64) {
    let (base, stride, len) = if vert { (line, w, h) } else { (line * w, 1, w) };
    let k = k.rem_euclid(len as i64) as usize;
    if k == 0 {
        return;
    }
    let old: Vec<T> = (0..len).map(|j| a[base + j * stride]).collect();
    for (j, &v) in old.iter().enumerate() {
        a[base + (j + k) % len * stride] = v;
    }
}

/// The neighbour of cell `i` in direction `d` (0 right, 1 down, 2 left, 3 up).
fn nb(w: usize, h: usize, wrap: bool, i: usize, d: usize) -> Option<usize> {
    let (x, y) = (i % w, i / w);
    match d {
        0 if x + 1 < w => Some(i + 1),
        0 => wrap.then(|| i + 1 - w),
        1 if y + 1 < h => Some(i + w),
        1 => wrap.then_some(x),
        2 if x > 0 => Some(i - 1),
        2 => wrap.then(|| i + w - 1),
        _ if y > 0 => Some(i - w),
        _ => wrap.then(|| (h - 1) * w + x),
    }
}

/// 1 if the edge of cell `i` towards `d` disagrees with its neighbour (or
/// leaves the board), else 0.
fn edge(w: usize, h: usize, wrap: bool, cm: &[u8], i: usize, d: usize) -> usize {
    let mine = (cm[i] >> d) & 1;
    let theirs = nb(w, h, wrap, i, d).map_or(0, |j| (cm[j] >> ((d + 2) & 3)) & 1);
    (mine != theirs) as usize
}

/// All mismatched edges of the board.
fn count_mismatches(w: usize, h: usize, wrap: bool, cm: &[u8]) -> usize {
    let mut n = 0;
    for i in 0..w * h {
        crate::work::tick(1);
        n += edge(w, h, wrap, cm, i, 0) + edge(w, h, wrap, cm, i, 1);
        if !wrap {
            if i % w == 0 {
                n += edge(w, h, wrap, cm, i, 2);
            }
            if i < w {
                n += edge(w, h, wrap, cm, i, 3);
            }
        }
    }
    n
}

/// Mismatched edges touching row or column `line`, each counted once.
fn line_mismatches(w: usize, h: usize, wrap: bool, cm: &[u8], vert: bool, line: usize) -> usize {
    let mut n = 0;
    if vert {
        for y in 0..h {
            let i = y * w + line;
            n += edge(w, h, wrap, cm, i, 0) + edge(w, h, wrap, cm, i, 1) + edge(w, h, wrap, cm, i, 2);
        }
        if !wrap {
            n += edge(w, h, wrap, cm, line, 3);
        }
    } else {
        for x in 0..w {
            let i = line * w + x;
            n += edge(w, h, wrap, cm, i, 0) + edge(w, h, wrap, cm, i, 1) + edge(w, h, wrap, cm, i, 3);
        }
        if !wrap {
            n += edge(w, h, wrap, cm, line * w, 2);
        }
    }
    n
}

/// Flood from `start` through matched edges; marks `seen`, returns how many.
fn flood(w: usize, h: usize, wrap: bool, cm: &[u8], start: usize, seen: &mut [bool]) -> usize {
    let mut stack = vec![start as u32];
    seen[start] = true;
    let mut count = 0;
    while let Some(i) = stack.pop() {
        let i = i as usize;
        count += 1;
        crate::work::tick(1);
        for d in 0..4 {
            if cm[i] >> d & 1 == 0 {
                continue;
            }
            if let Some(j) = nb(w, h, wrap, i, d)
                && !seen[j]
                && cm[j] >> ((d + 2) & 3) & 1 == 1
            {
                seen[j] = true;
                stack.push(j as u32);
            }
        }
    }
    count
}

fn centre(w: usize, h: usize) -> usize {
    h / 2 * w + w / 2
}

/// Whether `perm` (the piece in each cell) is a valid network.
fn is_solved(w: usize, h: usize, wrap: bool, masks: &[u8], perm: &[u32]) -> bool {
    let cm: Vec<u8> = perm.iter().map(|&q| masks[q as usize]).collect();
    if count_mismatches(w, h, wrap, &cm) != 0 {
        return false;
    }
    let src = perm.iter().position(|&q| q as usize == centre(w, h)).unwrap_or(0);
    flood(w, h, wrap, &cm, src, &mut vec![false; w * h]) == w * h
}

/// A random spanning tree grown from the centre cell, as masks.
fn grow(w: usize, h: usize, wrap: bool, rng: &mut Rng) -> Vec<u8> {
    let n = w * h;
    let mut masks = vec![0u8; n];
    let mut seen = vec![false; n];
    let c = centre(w, h);
    seen[c] = true;
    let mut frontier = vec![c as u32];
    while !frontier.is_empty() {
        crate::work::tick(1);
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let mut free = [(0usize, 0usize); 4];
        let mut m = 0;
        for d in 0..4 {
            if let Some(j) = nb(w, h, wrap, i, d).filter(|&j| !seen[j]) {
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

fn parse(desc: &[u8]) -> Result<SlideGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let wrap = r.range(0, 1)? == 1;
    let n = w * h;
    let masks = r.take(n)?.to_vec();
    if masks.iter().any(|&m| m > 15) {
        return Err(corrupt());
    }
    let mut cur = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    for _ in 0..n {
        let q = r.range(0, n - 1)?;
        if std::mem::replace(&mut seen[q], true) {
            return Err(corrupt());
        }
        cur.push(q as u32);
    }
    // The stored network must be a spanning tree: no mismatches, n-1 edges, connected.
    let ends: usize = masks.iter().map(|m| m.count_ones() as usize).sum();
    if ends != 2 * (n - 1)
        || count_mismatches(w, h, wrap, &masks) != 0
        || flood(w, h, wrap, &masks, centre(w, h), &mut vec![false; n]) != n
    {
        return Err(corrupt());
    }
    let cm: Vec<u8> = cur.iter().map(|&q| masks[q as usize]).collect();
    let source = centre(w, h) as u32;
    let src_pos = cur.iter().position(|&q| q == source).unwrap_or(0);
    let mism = count_mismatches(w, h, wrap, &cm);
    let powered = if n <= TRACK_LIMIT { vec![false; n] } else { Vec::new() };
    let mut game = SlideGame {
        w,
        h,
        wrap,
        masks,
        cur,
        cm,
        src_pos,
        mism,
        ends: vec![0; n],
        powered,
        lit: 0,
        solved: false,
        moves: 0,
        drag: None,
        slid: None,
        batch: false,
    };
    game.refresh();
    game.look_all();
    Ok(game)
}

struct Drag {
    sx: f32,
    sy: f32,
    x: usize,
    y: usize,
    /// 0 undecided, 1 along the row, 2 along the column.
    axis: u8,
    done: i32,
}

struct SlideGame {
    w: usize,
    h: usize,
    wrap: bool,
    /// Solved mask of every piece (a piece is named by its solved cell).
    masks: Vec<u8>,
    /// The piece in every cell.
    cur: Vec<u32>,
    /// Mask of the piece in every cell.
    cm: Vec<u8>,
    /// The cell holding the source piece.
    src_pos: usize,
    /// Mismatched edges, as in [`count_mismatches`].
    mism: usize,
    /// What each cell's piece has on its sides, see [`SlideGame::ends_of`].
    ends: Vec<u8>,
    /// Cells wired to the source; empty when the board is too big to track.
    powered: Vec<bool>,
    lit: usize,
    solved: bool,
    moves: u64,
    drag: Option<Drag>,
    /// The line the last move shifted and by how far, for its animation.
    slid: Option<(bool, usize, i32)>,
    /// Between moves nobody looks at: [`SlideGame::refresh`] waits.
    batch: bool,
}

enum SlideMove {
    /// Shift a row (`vert` false) or column by `k` places towards higher
    /// coordinates; `undo` takes the moves back off the count.
    Shift { vert: bool, line: u32, k: i32, undo: bool },
    /// Replace the arrangement (and the move count).
    All(Vec<u32>, u64),
}

impl SlideGame {
    fn tracked(&self) -> bool {
        !self.powered.is_empty()
    }

    /// Recompute the powered set and the cached solved flag.
    fn refresh(&mut self) {
        if self.batch {
            return;
        }
        let (w, h, n) = (self.w, self.h, self.w * self.h);
        if self.tracked() {
            self.powered.fill(false);
            self.lit = flood(w, h, self.wrap, &self.cm, self.src_pos, &mut self.powered);
            self.solved = self.mism == 0 && self.lit == n;
        } else {
            let mut seen = vec![false; n];
            self.solved = self.mism == 0 && flood(w, h, self.wrap, &self.cm, self.src_pos, &mut seen) == n;
        }
    }

    fn colour(&self, i: usize, t: &Theme) -> u32 {
        if self.tracked() && self.powered[i] { t.accent } else { t.ink_soft }
    }

    /// The sides of cell `i`'s piece as digits to base 3, side 0 the lowest:
    /// no connection, one that is met, or a loose end.
    fn ends_of(&self, i: usize) -> u8 {
        (0..4).rev().fold(0, |code, d| {
            let side =
                if self.cm[i] >> d & 1 == 0 { 0 } else { 1 + edge(self.w, self.h, self.wrap, &self.cm, i, d) as u8 };
            code * 3 + side
        })
    }

    fn look_all(&mut self) {
        for i in 0..self.ends.len() {
            self.ends[i] = self.ends_of(i);
        }
    }

    /// Recompute `ends` after a shift of `line`: in it and in the lines beside it.
    fn look_around(&mut self, vert: bool, line: usize) {
        let (w, h) = (self.w, self.h);
        let (lines, len) = if vert { (w, h) } else { (h, w) };
        for step in [lines - 1, 0, 1] {
            let beside = (line + step) % lines;
            if !self.wrap && beside.abs_diff(line) > 1 {
                continue;
            }
            for j in 0..len {
                let i = if vert { j * w + beside } else { beside * w + j };
                self.ends[i] = self.ends_of(i);
            }
        }
    }

    /// The tile cell `i` shows.
    fn tile(&self, i: usize) -> u16 {
        let lit = self.tracked() && self.powered[i];
        self.ends[i] as u16 * ENDS + lit as u16 * LIT + if i == self.src_pos { SOURCE } else { 0 }
    }

    fn rebuild(&mut self) {
        self.cm = self.cur.iter().map(|&q| self.masks[q as usize]).collect();
        let source = centre(self.w, self.h) as u32;
        self.src_pos = self.cur.iter().position(|&q| q == source).unwrap_or(0);
        self.mism = count_mismatches(self.w, self.h, self.wrap, &self.cm);
        self.look_all();
    }

    fn shift(&mut self, vert: bool, line: usize, k: i32) {
        let (w, h, wrap) = (self.w, self.h, self.wrap);
        let before = line_mismatches(w, h, wrap, &self.cm, vert, line);
        rotate_line(&mut self.cur, w, h, vert, line, k as i64);
        rotate_line(&mut self.cm, w, h, vert, line, k as i64);
        let after = line_mismatches(w, h, wrap, &self.cm, vert, line);
        self.mism = self.mism + after - before;
        let (sx, sy) = (self.src_pos % w, self.src_pos / w);
        if (vert && sx == line) || (!vert && sy == line) {
            let source = centre(w, h) as u32;
            let (base, stride, len) = if vert { (line, w, h) } else { (line * w, 1, w) };
            if let Some(j) = (0..len).find(|&j| self.cur[base + j * stride] == source) {
                self.src_pos = base + j * stride;
            }
        }
        self.look_around(vert, line);
    }
}

impl SlideGame {
    /// A way that gives every piece a cell for one of its look and brings them
    /// there one by one.
    fn plain_way(&self) -> Option<Vec<Shifted>> {
        let mut wanted: [Vec<u32>; 16] = Default::default();
        for i in (0..self.cm.len()).rev().filter(|&i| self.cm[i] != self.masks[i]) {
            wanted[self.masks[i] as usize].push(i as u32);
        }
        let cell = |(i, (&now, &m)): (usize, (&u8, &u8))| {
            if now == m { Some(i as u32) } else { wanted[now as usize].pop() }
        };
        let mut to: Vec<u32> = self.cm.iter().zip(&self.masks).enumerate().map(cell).collect::<Option<_>>()?;
        rowshift::way(&to, self.w, self.h).or_else(|| {
            // On a board of odd sides half the orders cannot be reached: let
            // two pieces that look alike change places.
            let mut first = [None; 16];
            let twins = self.cm.iter().enumerate().find_map(|(i, &m)| {
                let twin = first[m as usize].replace(i);
                twin.map(|j| (i, j))
            });
            let (i, j) = twins?;
            to.swap(i, j);
            rowshift::way(&to, self.w, self.h)
        })
    }
}

impl Rules for SlideGame {
    type Move = SlideMove;

    /// Its red is for the loose ends there are to join: the board begins full of them.
    fn is_mistake(&self, _: [f32; 4]) -> bool {
        false
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0, self.h as f32 + 2.0)
    }

    fn input(&mut self, input: &Input) -> Act<SlideMove> {
        let (w, h) = (self.w as i64, self.h as i64);
        match *input {
            Input::Down { x, y, button } => {
                self.drag = None;
                if button == Button::Middle {
                    return Act::None;
                }
                if let Some(i) = cell_at(x - 1.0, y - 1.0, self.w, self.h) {
                    self.drag = Some(Drag { sx: x, sy: y, x: i % self.w, y: i / self.w, axis: 0, done: 0 });
                    return Act::None;
                }
                let (cx, cy) = (x.floor() as i64 - 1, y.floor() as i64 - 1);
                // The arrow's own direction: +1 towards higher coordinates.
                let (vert, line, dir) = if (0..w).contains(&cx) && cy == -1 {
                    (true, cx, -1)
                } else if (0..w).contains(&cx) && cy == h {
                    (true, cx, 1)
                } else if (0..h).contains(&cy) && cx == -1 {
                    (false, cy, -1)
                } else if (0..h).contains(&cy) && cx == w {
                    (false, cy, 1)
                } else {
                    return Act::None;
                };
                let k = if button == Button::Left { dir } else { -dir };
                Act::Move(SlideMove::Shift { vert, line: line as u32, k, undo: false })
            }
            Input::Drag { x, y, .. } => {
                let Some(d) = self.drag.as_mut() else { return Act::None };
                let (dx, dy) = (x - d.sx, y - d.sy);
                if d.axis == 0 {
                    if dx.abs().max(dy.abs()) < 0.5 {
                        return Act::None;
                    }
                    d.axis = if dx.abs() >= dy.abs() { 1 } else { 2 };
                }
                let along = if d.axis == 1 { dx } else { dy };
                let target = along.round().clamp(-1e6, 1e6) as i32;
                let k = target - d.done;
                if k == 0 {
                    return Act::None;
                }
                d.done = target;
                let (vert, line) = if d.axis == 1 { (false, d.y) } else { (true, d.x) };
                Act::Move(SlideMove::Shift { vert, line: line as u32, k, undo: false })
            }
            Input::Up { .. } => {
                self.drag = None;
                Act::None
            }
            Input::Key(_) => Act::None,
        }
    }

    fn label(&self, mv: &SlideMove) -> Option<String> {
        let SlideMove::Shift { vert, line, k, .. } = *mv else { return None };
        let (what, way) = match (vert, k < 0) {
            (false, false) => ("row", "right"),
            (false, true) => ("row", "left"),
            (true, false) => ("column", "down"),
            (true, true) => ("column", "up"),
        };
        Some(format!("{what} {} {way} {}", u64::from(line) + 1, k.unsigned_abs()))
    }

    fn apply(&mut self, mv: SlideMove) -> SlideMove {
        match mv {
            SlideMove::Shift { vert, line, k, undo } => {
                let len = if vert { self.h } else { self.w } as i64;
                // A whole number of turns changes nothing and shows nothing.
                let slide = (k as i64 % len) as i32;
                self.slid = (slide != 0).then_some((vert, line as usize, slide));
                if slide != 0 {
                    self.shift(vert, line as usize, k);
                    self.refresh();
                }
                let count = k.unsigned_abs() as u64;
                self.moves = if undo { self.moves.saturating_sub(count) } else { self.moves + count };
                SlideMove::Shift { vert, line, k: -k, undo: !undo }
            }
            SlideMove::All(new, moves) => {
                let old = std::mem::replace(&mut self.cur, new);
                let old_moves = std::mem::replace(&mut self.moves, moves);
                self.rebuild();
                self.refresh();
                self.slid = None;
                SlideMove::All(old, old_moves)
            }
        }
    }

    fn solved(&self) -> bool {
        self.solved
    }

    fn solve_move(&self) -> SlideMove {
        SlideMove::All((0..(self.w * self.h) as u32).collect(), self.moves)
    }

    /// To the generator's network; pieces that look alike stand in for each other.
    fn solve_steps(&self) -> Option<Vec<SlideMove>> {
        let looks = |masks: &[u8]| masks.iter().map(|&m| m as u32).collect::<Vec<u32>>();
        let steps =
            rowshift::short_way(&looks(&self.cm), &looks(&self.masks), self.w, self.h).or_else(|| self.plain_way())?;
        let shift = |(vert, line, k): Shifted| SlideMove::Shift { vert, line: line as u32, k: k as i32, undo: false };
        Some(steps.into_iter().map(shift).collect())
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
        self.refresh();
    }

    fn status(&self) -> String {
        let m = self.moves;
        let moves = format!("{m} move{}", if m == 1 { "" } else { "s" });
        if self.tracked() {
            format!("{} of {} connected, {moves}", self.lit, self.w * self.h)
        } else {
            format!("{} loose end{}, {moves}", self.mism, if self.mism == 1 { "" } else { "s" })
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 0.0);
    }

    fn tiles(&self) -> Option<&dyn Tiles> {
        Some(self)
    }

    fn anim_ms(&self) -> u32 {
        if self.slid.is_some() { SLIDE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

impl SlideGame {
    /// The board with the pieces of the last shifted line still `left` of the
    /// way short of where they now are (0: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let bv = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let (x0, y0, x1, y1, s) = bv.cells(w, h);
        c.rect(1.0 + x0 as f32, 1.0 + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        let fine = s == 1 && v.scale >= DETAIL_SCALE;
        if fine {
            let (fx0, fy0, fx1, fy1) = (x0 as f32 + 1.0, y0 as f32 + 1.0, x1 as f32 + 1.0, y1 as f32 + 1.0);
            for x in x0..=x1 {
                c.line(x as f32 + 1.0, fy0, x as f32 + 1.0, fy1, 0.0, t.grid);
            }
            for y in y0..=y1 {
                c.line(fx0, y as f32 + 1.0, fx1, y as f32 + 1.0, 0.0, t.grid);
            }
        }
        self.frame(t, c);
        if !fine {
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
                    c.rect(start as f32 + 1.0, y as f32 + 1.0, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            return;
        }
        let slid = self.slid.filter(|_| left > 0.0);
        for y in y0..y1 {
            for x in x0..x1 {
                if slid.is_some_and(|(vert, line, _)| line == if vert { x } else { y }) {
                    continue;
                }
                piece(c, t, self.tile(y * w + x), x as f32 + 1.0, y as f32 + 1.0, None);
            }
        }
        if let Some((vert, line, k)) = slid {
            self.sliding(&bv, t, c, (vert, line, k), left);
        }
        self.arrows(&bv, t, c);
    }

    fn frame(&self, t: &Theme, c: &mut Canvas) {
        let colour = if self.wrap { t.accent } else { t.grid_bold };
        let (fw, fh, e) = (self.w as f32 + 1.0, self.h as f32 + 1.0, FRAME_HALF);
        c.line(1.0 - e, 1.0, fw + e, 1.0, 2.0 * e, colour);
        c.line(1.0 - e, fh, fw + e, fh, 2.0 * e, colour);
        c.line(1.0, 1.0 - e, 1.0, fh + e, 2.0 * e, colour);
        c.line(fw, 1.0 - e, fw, fh + e, 2.0 * e, colour);
    }

    /// The pieces of the shifted line, `left` of the way short of their cells.
    /// `bv` is the view in cells.
    fn sliding(&self, bv: &View, t: &Theme, c: &mut Canvas, (vert, line, k): (bool, usize, i32), left: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, _) = bv.cells(w, h);
        let (len, a0, a1, b0, b1) = if vert { (h, y0, y1, x0, x1) } else { (w, x0, x1, y0, y1) };
        // Pieces from out of view may slide in, so the whole line is looked at.
        if !(b0..b1).contains(&line) {
            return;
        }
        for j in 0..len {
            let at = (j as f32 - k as f32 * left).rem_euclid(len as f32);
            // Past the last cell a piece shows at both ends.
            for p in [at, at - len as f32] {
                if p <= a0 as f32 - 1.0 || p >= a1 as f32 {
                    continue;
                }
                let (i, fx, fy) = if vert {
                    (j * w + line, line as f32 + 1.0, p + 1.0)
                } else {
                    (line * w + j, p + 1.0, line as f32 + 1.0)
                };
                piece(c, t, self.tile(i), fx, fy, Some((vert, len as f32 + 1.0)));
            }
        }
    }

    /// The arrows around the board. `bv` is the view in cells.
    fn arrows(&self, bv: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, _) = bv.cells(w, h);
        if bv.scale >= ARROW_SCALE {
            for x in x0..x1 {
                let cx = x as f32 + 1.5;
                arrow(c, cx, 0.5, 0.0, -1.0, t.ink_soft);
                arrow(c, cx, h as f32 + 1.5, 0.0, 1.0, t.ink_soft);
            }
            for y in y0..y1 {
                let cy = y as f32 + 1.5;
                arrow(c, 0.5, cy, -1.0, 0.0, t.ink_soft);
                arrow(c, w as f32 + 1.5, cy, 1.0, 0.0, t.ink_soft);
            }
        }
    }

    /// Where a connection leads off the board, its end lies over the frame:
    /// drawn again after the frame where that was drawn over the tiles.
    fn stubs(&self, bv: &View, t: &Theme, c: &mut Canvas, sliding: Option<(bool, usize)>) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, _) = bv.cells(w, h);
        let mut stub = |x: usize, y: usize, d: usize| {
            let i = y * w + x;
            if self.cm[i] >> d & 1 == 0 || sliding.is_some_and(|(vert, line)| line == if vert { x } else { y }) {
                return;
            }
            let (dx, dy) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][d];
            let (cx, cy) = (x as f32 + 1.5, y as f32 + 1.5);
            let (a, b) = (0.5 - STUB, 0.5);
            c.line(cx + dx * a, cy + dy * a, cx + dx * b, cy + dy * b, 0.2, self.colour(i, t));
            // The stub covers part of a loose end's dot.
            if edge(w, h, self.wrap, &self.cm, i, d) == 1 {
                c.disc(cx + dx * 0.38, cy + dy * 0.38, 0.08, t.err);
            }
        };
        for (y, d, seen) in [(0, 3, y0 == 0), (h - 1, 1, y1 == h)] {
            if seen {
                (x0..x1).for_each(|x| stub(x, y, d));
            }
        }
        for (x, d, seen) in [(0, 2, x0 == 0), (w - 1, 0, x1 == w)] {
            if seen {
                (y0..y1).for_each(|y| stub(x, y, d));
            }
        }
    }
}

/// A tile is the sides' code times [`ENDS`], plus [`LIT`] and [`SOURCE`].
/// Without connections it is an empty cell.
const LIT: u16 = 1;
const SOURCE: u16 = 2;
const ENDS: u16 = 4;

/// The piece of a tile with its cell's top left corner at (fx, fy). A sliding
/// piece is cut to the board: `clip` is the axis (`true`: vertical) and
/// the board's far edge along it. What is round or lies across the motion
/// shrinks as it nears an edge, reaching at most [`SPILL`] past it.
fn piece(c: &mut Canvas, t: &Theme, tile: u16, fx: f32, fy: f32, clip: Option<(bool, f32)>) {
    let mut sides = [0; 4];
    let mut code = tile / ENDS;
    for side in &mut sides {
        *side = code % 3;
        code /= 3;
    }
    let ends = sides.iter().filter(|&&side| side > 0).count();
    let colour = if tile & LIT != 0 { t.accent } else { t.ink_soft };
    let (cx, cy) = (fx + 0.5, fy + 0.5);
    // How far from a point something may reach along the motion.
    let room = |x: f32, y: f32| {
        clip.map_or(f32::INFINITY, |(vert, far)| {
            let at = if vert { y } else { x };
            (at - 1.0).min(far - at) + SPILL
        })
    };
    let cut = |x: f32, y: f32| match clip {
        Some((false, far)) => (x.clamp(1.0, far), y),
        Some((true, far)) => (x, y.clamp(1.0, far)),
        None => (x, y),
    };
    for (d, (ex, ey)) in [(fx + 1.0, cy), (cx, fy + 1.0), (fx, cy), (cx, fy)].into_iter().enumerate() {
        if sides[d] > 0 {
            let ((ax, ay), (bx, by)) = (cut(cx, cy), cut(ex, ey));
            let across = clip.is_some_and(|(vert, _)| (d % 2 == 1) != vert);
            let width = if across { 0.2f32.min(2.0 * room(cx, cy)) } else { 0.2 };
            if (ax, ay) != (bx, by) && width > 0.0 {
                c.line(ax, ay, bx, by, width, colour);
            }
        }
    }
    let r = room(cx, cy);
    if r > 0.0 {
        c.disc(cx, cy, r.min(if ends == 1 { 0.19 } else { 0.12 }), colour);
        if tile & SOURCE != 0 {
            let half = r.min(0.17);
            c.rect(cx - half, cy - half, 2.0 * half, 2.0 * half, t.ink);
        }
    }
    // Loose ends: connections that meet nothing.
    for (d, (dx, dy)) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)].into_iter().enumerate() {
        let (px, py) = (cx + dx * 0.38, cy + dy * 0.38);
        let r = room(px, py).min(0.08);
        if sides[d] == 2 && r > 0.0 {
            c.disc(px, py, r, t.err);
        }
    }
}

/// An arrow centred on (cx, cy) pointing along the unit vector (dx, dy).
fn arrow(c: &mut Canvas, cx: f32, cy: f32, dx: f32, dy: f32, colour: u32) {
    let (tx, ty) = (cx + dx * 0.22, cy + dy * 0.22);
    c.line(cx - dx * 0.22, cy - dy * 0.22, tx, ty, 0.08, colour);
    for side in [-1.0f32, 1.0] {
        c.line(tx, ty, tx - dx * 0.18 - dy * 0.15 * side, ty - dy * 0.18 + dx * 0.15 * side, 0.08, colour);
    }
}

impl Tiles for SlideGame {
    fn grid(&self) -> TileGrid {
        TileGrid { x: 1.0, y: 1.0, w: self.w, h: self.h }
    }

    fn count(&self) -> usize {
        81 * ENDS as usize
    }

    fn draw_tile(&self, tile: usize, t: &Theme, c: &mut Canvas) {
        c.rect(0.0, 0.0, 1.0, 1.0, t.cell);
        for at in [0.0, 1.0] {
            c.line(at, 0.0, at, 1.0, 0.0, t.grid);
            c.line(0.0, at, 1.0, at, 0.0, t.grid);
        }
        if tile >= ENDS as usize {
            piece(c, t, tile as u16, 0.0, 0.0, None);
        }
    }

    fn row(&self, y: usize, x0: usize, moving: bool, out: &mut [u16]) {
        let sliding = self.slid.filter(|_| moving);
        for (x, out) in (x0..).zip(out) {
            let gone = sliding.is_some_and(|(vert, line, _)| line == if vert { x } else { y });
            *out = if gone { 0 } else { self.tile(y * self.w + x) };
        }
    }

    fn draw_over(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        let bv = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let slid = self.slid.filter(|_| t < 1.0);
        self.frame(th, c);
        self.stubs(&bv, th, c, slid.map(|(vert, line, _)| (vert, line)));
        if let Some(slid) = slid {
            self.sliding(&bv, th, c, slid, 1.0 - t);
        }
        self.arrows(&bv, th, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    fn desc(params: &str, seed: &str) -> Vec<u8> {
        generate("slidepipes", params, seed).unwrap()
    }

    fn game(params: &str, seed: &str) -> SlideGame {
        parse(&desc(params, seed)).unwrap()
    }

    #[test]
    fn solved_arrangement_is_a_tree_without_mismatches() {
        for params in ["w=3,h=3", "w=4,h=4,wrap=on", "w=7,h=5", "w=9,h=6,wrap=on", "w=3,h=30"] {
            for seed in 0..10 {
                let mut g = game(params, &format!("t{seed}"));
                let (w, h, n) = (g.w, g.h, g.w * g.h);
                assert!(!g.solved, "{params} seed {seed} starts solved");
                g.cur = (0..n as u32).collect();
                g.rebuild();
                g.refresh();
                assert_eq!(g.mism, 0);
                assert_eq!(g.masks.iter().map(|m| m.count_ones() as usize).sum::<usize>(), 2 * (n - 1));
                assert_eq!(flood(w, h, g.wrap, &g.masks, centre(w, h), &mut vec![false; n]), n);
                assert!(g.solved);
            }
        }
    }

    #[test]
    fn incremental_mismatches_match_a_full_count_and_shifts_undo() {
        for params in ["w=5,h=4", "w=4,h=6,wrap=on", "w=3,h=3,wrap=on"] {
            let mut g = game(params, "inc");
            let mut rng = Rng::new(5);
            let start = (g.cur.clone(), g.mism, g.src_pos);
            for _ in 0..300 {
                let vert = rng.below(2) == 1;
                let line = rng.below(if vert { g.w } else { g.h }) as u32;
                let k = rng.below(5) as i32 - 2;
                let before = (g.cur.clone(), g.mism, g.src_pos);
                let inv = g.apply(SlideMove::Shift { vert, line, k, undo: false });
                assert_eq!(g.mism, count_mismatches(g.w, g.h, g.wrap, &g.cm), "{params}");
                assert_eq!(g.cur[g.src_pos] as usize, centre(g.w, g.h));
                g.apply(inv);
                assert_eq!((g.cur.clone(), g.mism, g.src_pos), before);
                assert_eq!(g.moves, 0);
                g.apply(SlideMove::Shift { vert, line, k, undo: false });
                g.moves = 0;
            }
            assert_ne!(g.cur, start.0);
        }
    }

    fn click(g: &mut dyn Game, x: f32, y: f32, button: Button) {
        g.input(&Input::Down { x, y, button });
        g.input(&Input::Up { x, y, button });
    }

    #[test]
    fn undoing_a_known_scramble_through_input_wins() {
        for wrap in [false, true] {
            let (w, h) = (5usize, 4usize);
            let mut r = Rng::new(3);
            let mut masks = grow(w, h, wrap, &mut r);
            masks.shrink_to_fit();
            let mut perm: Vec<u32> = (0..(w * h) as u32).collect();
            let shifts =
                [(false, 1usize, 1i64), (true, 3, -1), (false, 0, 1), (true, 0, 1), (false, 1, 1), (true, 4, -1)];
            for &(vert, line, k) in &shifts {
                rotate_line(&mut perm, w, h, vert, line, k);
            }
            let mut d = Writer::new();
            d.var(w as u64);
            d.var(h as u64);
            d.u8(wrap as u8);
            d.bytes(&masks);
            for &q in &perm {
                d.var(q as u64);
            }
            let mut g = load("slidepipes", &d.0).unwrap();
            assert!(!g.solved());
            for &(vert, line, k) in shifts.iter().rev() {
                // Undo by the arrow that shifts the other way.
                let (x, y) = match (vert, k > 0) {
                    (false, true) => (0.5, line as f32 + 1.5),
                    (false, false) => (w as f32 + 1.5, line as f32 + 1.5),
                    (true, true) => (line as f32 + 1.5, 0.5),
                    (true, false) => (line as f32 + 1.5, h as f32 + 1.5),
                };
                click(&mut *g, x, y, Button::Left);
            }
            assert!(g.solved(), "wrap {wrap}");
            assert_eq!(g.status(), format!("{} of {} connected, 6 moves", w * h, w * h));
            // The right button shifts the other way, and undo takes it back.
            click(&mut *g, 0.5, 1.5, Button::Right);
            assert_eq!(g.status().rsplit(", ").next().unwrap(), "7 moves");
            g.undo();
            assert!(g.solved());
        }
    }

    #[test]
    fn dragging_a_piece_shifts_its_line() {
        let mut g = game("w=6,h=5", "drag");
        let before = g.cur.clone();
        let mut inverses = Vec::new();
        // Press on cell (2, 3), drag two cells right.
        for inp in [
            Input::Down { x: 3.5, y: 4.5, button: Button::Left },
            Input::Drag { x: 4.0, y: 4.6, button: Button::Left },
            Input::Drag { x: 4.6, y: 4.6, button: Button::Left },
            Input::Drag { x: 5.5, y: 4.5, button: Button::Left },
            Input::Up { x: 5.5, y: 4.5, button: Button::Left },
        ] {
            if let Act::Move(mv) = g.input(&inp) {
                inverses.push(g.apply(mv));
            }
        }
        assert_eq!(g.moves, 2);
        for x in 0..6 {
            assert_eq!(g.cur[3 * 6 + (x + 2) % 6], before[3 * 6 + x]);
        }
        assert_eq!(g.mism, count_mismatches(6, 5, false, &g.cm));
        while let Some(inv) = inverses.pop() {
            g.apply(inv);
        }
        assert_eq!((g.cur.clone(), g.moves), (before, 0));
    }

    #[test]
    fn a_shift_slides_its_line_and_wraps_inside_the_board() {
        let mut g = load("slidepipes", &desc("w=4,h=3", "anim")).unwrap();
        let shot = |g: &dyn Game, t: Option<f32>| {
            let (w, h) = g.size();
            let v = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 40.0 };
            let mut c = Canvas::default();
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        assert_eq!(g.anim_ms(), 0);
        // The arrow right of the top row.
        click(&mut *g, 5.5, 1.5, Button::Left);
        for undo in [false, true] {
            if undo {
                assert!(g.undo());
            }
            assert_eq!(g.anim_ms(), SLIDE_MS);
            assert_ne!(shot(&*g, Some(0.5)), shot(&*g, None));
            assert_eq!(shot(&*g, Some(1.0)), shot(&*g, None));
        }
        assert!(g.solve());
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn solve_works_and_bad_descriptions_fail() {
        let mut g = load("slidepipes", &desc("w=5,h=5,wrap=on", "s")).unwrap();
        assert!(g.solve() && g.solved());
        let mut d = desc("w=3,h=3", "s");
        let n = d.len();
        d[n - 1] = d[n - 2];
        assert!(load("slidepipes", &d).is_err());
        assert!(load("slidepipes", &[3, 3, 0, 1, 2]).is_err());
    }

    #[test]
    fn the_largest_preset_generates_quickly() {
        let (g, done) = crate::work::counted(|| parse(&desc("w=1000,h=700", "big")).unwrap());
        assert!(!g.solved && !g.tracked());
        crate::work::within(done, 12, 1000 * 700);
    }

    /// A picture of `size` world units at `scale` pixels each: every shape
    /// that holds a pixel's middle paints it, in order.
    struct Picture {
        w: usize,
        scale: f32,
        pixels: Vec<f32>,
    }

    impl Picture {
        fn new((w, h): (f32, f32), scale: f32) -> Picture {
            let (w, h) = ((w * scale) as usize, (h * scale) as usize);
            Picture { w, scale, pixels: vec![-1.0; w * h] }
        }

        /// Paint `cmds`, moved by `at`, on the pixels within `clip` (x0, y0, x1, y1).
        fn paint(&mut self, cmds: &[f32], at: (f32, f32), clip: [f32; 4]) {
            let mut rest = cmds;
            while let Some(&kind) = rest.first() {
                let len = match kind as u32 {
                    1 => 6,
                    2 => 7,
                    3 => 5,
                    other => panic!("command {other}"),
                };
                let (cmd, after) = rest.split_at(len);
                rest = after;
                // No middle of a pixel lies on an edge of a shape.
                let mid = |p: usize| (p as f32 + 0.513) / self.scale;
                for (p, pixel) in self.pixels.iter_mut().enumerate() {
                    let (x, y) = (mid(p % self.w), mid(p / self.w));
                    if x < clip[0] || y < clip[1] || x >= clip[2] || y >= clip[3] {
                        continue;
                    }
                    let (x, y) = (x - at.0, y - at.1);
                    let inside = match len {
                        6 => x >= cmd[1] && y >= cmd[2] && x < cmd[1] + cmd[3] && y < cmd[2] + cmd[4],
                        5 => (x - cmd[1]).hypot(y - cmd[2]) < cmd[3],
                        _ => {
                            let (dx, dy) = (cmd[3] - cmd[1], cmd[4] - cmd[2]);
                            let long = dx.hypot(dy);
                            let along = ((x - cmd[1]) * dx + (y - cmd[2]) * dy) / long;
                            let off = ((x - cmd[1]) * dy - (y - cmd[2]) * dx) / long;
                            let half = (cmd[5] / 2.0).max(0.5 / self.scale);
                            (0.0..=long).contains(&along) && off.abs() < half
                        }
                    };
                    if inside {
                        *pixel = cmd[len - 1];
                    }
                }
            }
        }
    }

    #[test]
    fn the_tiles_show_the_picture_draw_does() {
        let all = [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY];
        for (params, seed) in [("w=5,h=4", "a"), ("w=4,h=6,wrap=on", "b"), ("w=8,h=3", "c")] {
            let mut g = game(params, seed);
            // At rest, then a row and a column in the middle of a drag.
            let shifts = [None, Some((false, 1, 1)), Some((true, 2, -2))];
            for shift in shifts {
                if let Some((vert, line, k)) = shift {
                    g.apply(SlideMove::Shift { vert, line, k, undo: false });
                }
                for (scale, t) in [(8.0, 1.0), (13.0, 0.3), (40.0, 0.5), (40.0, 1.0)] {
                    let (w, h) = g.size();
                    let v = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale };
                    let mut c = Canvas::default();
                    g.draw_anim(&v, &Theme::LIGHT, &mut c, t);
                    let mut drawn = Picture::new(g.size(), scale);
                    drawn.paint(&c.cmds, (0.0, 0.0), all);
                    let mut tiled = Picture::new(g.size(), scale);
                    let moving = t < 1.0 && g.anim_ms() > 0;
                    for y in 0..g.h {
                        let mut row = vec![0; g.w];
                        g.row(y, 0, moving, &mut row);
                        for (x, &tile) in row.iter().enumerate() {
                            assert!((tile as usize) < g.count());
                            let (fx, fy) = (x as f32 + 1.0, y as f32 + 1.0);
                            c.clear();
                            g.draw_tile(tile as usize, &Theme::LIGHT, &mut c);
                            tiled.paint(&c.cmds, (fx, fy), [fx, fy, fx + 1.0, fy + 1.0]);
                        }
                    }
                    c.clear();
                    g.draw_over(&v, &Theme::LIGHT, &mut c, t);
                    tiled.paint(&c.cmds, (0.0, 0.0), all);
                    // Outside the board's cells `draw` paints nothing under its shapes either.
                    let wrong = drawn.pixels.iter().zip(&tiled.pixels).filter(|(a, b)| a != b).count();
                    assert_eq!(wrong, 0, "{params} {shift:?} scale {scale} t {t}");
                }
            }
        }
    }

    #[test]
    fn the_cached_sides_follow_every_shift() {
        for params in ["w=3,h=3", "w=5,h=4", "w=4,h=6,wrap=on"] {
            let mut g = game(params, "looks");
            let mut rng = Rng::new(9);
            for _ in 0..200 {
                let vert = rng.below(2) == 1;
                let line = rng.below(if vert { g.w } else { g.h }) as u32;
                g.apply(SlideMove::Shift { vert, line, k: rng.below(5) as i32 - 2, undo: false });
                for i in 0..g.w * g.h {
                    assert_eq!(g.ends[i], g.ends_of(i), "{params} cell {i}");
                }
            }
        }
    }

    #[test]
    fn solve_shifts_back_the_lines_that_are_wrong() {
        use crate::Input;
        use crate::puzzles::rowshift::solve_after;
        let press = [Input::Down { x: 0.5, y: 2.5, button: Button::Left }];
        for wrap in ["off", "on"] {
            // Scrambled by two shifts, and a third by the player.
            let params = format!("w=6,h=5,wrap={wrap},moves=2");
            for seed in 0..6 {
                let desc = generate("slidepipes", &params, &seed.to_string()).unwrap();
                let (entries, moves) = solve_after("slidepipes", &params, &desc, &[]);
                assert!(entries == moves && moves <= 2, "{params} {seed}: {moves}");
                let (entries, moves) = solve_after("slidepipes", &params, &desc, &press);
                assert!(entries == moves && moves <= 3, "{params} {seed}: {moves}");
            }
        }
        for params in ["w=3,h=3", "w=5,h=5", "w=7,h=9", "w=8,h=5,wrap=on", "w=30,h=21"] {
            let (entries, moves) = solve_after("slidepipes", params, &desc(params, "s"), &press);
            assert_eq!(entries, moves.div_ceil(moves.div_ceil(crate::SOLVE_ENTRIES)), "{params}");
        }
    }
}
