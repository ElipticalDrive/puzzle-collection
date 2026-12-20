//! Same Game: click groups of two or more touching tiles of one colour to
//! remove them; tiles above fall and empty columns close up to the left.
//! Clear the whole board.
//!
//! The board is a `Vec` of columns, each stored bottom-up as a `Vec<u8>` of
//! colours (1..=c), with empty columns removed. Falling and closing up are
//! then just removals from vectors: a move costs the height of the columns
//! it touches, plus O(w) pointer moves when a column disappears.
//!
//! Generation with `soluble` on runs a game backwards. Starting from an
//! empty board it inserts blocks of one colour (one to three neighbouring
//! columns, each given one to four tiles at the same height; or the same
//! as brand-new columns), tiles above moving up. An insertion is kept only
//! if the block touches no other tile of its colour, so that in forward
//! play it is exactly one group, whose removal gives back the board before
//! the insertion. The clicks, in reverse order of insertion, clear the
//! board. Random insertions run until they keep failing; then a search
//! over every placement fills what it can, so only a few columns may stay
//! a little short. Small boards are built several times and the fullest
//! kept.

use std::cell::Cell;
use std::collections::HashSet;

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct SameGame;

const MAX_SIDE: usize = 1000;
const MAX_COLOURS: usize = 9;
/// How long a removal (or its undo) is shown.
const FALL_MS: u32 = 150;
/// Above this many tiles left, the status does not look for a legal move.
const STUCK_LIMIT: usize = 1 << 16;
/// Consecutive failed insertions after which generation stops.
const FAIL_STREAK: usize = 400;
/// Boards are built several times, the fullest kept, up to about this many
/// tiles placed in all ...
const BUILD_BUDGET: usize = 1_000_000;
/// ... and at most this many times.
const MAX_TRIES: usize = 100;

static SOLUBLE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 10),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 8),
    ParamSpec::int("c", "Colours", 2, MAX_COLOURS as i64, 3),
    ParamSpec::choice("soluble", "Soluble", &SOLUBLE, 1),
];

impl Puzzle for SameGame {
    fn id(&self) -> &'static str {
        "samegame"
    }
    fn name(&self) -> &'static str {
        "Same Game"
    }
    fn blurb(&self) -> &'static str {
        "Remove groups of touching same-coloured tiles until the board is empty."
    }
    fn help(&self) -> &'static str {
        "Click a group of two or more tiles of one colour joined by their sides to remove it. \
         Tiles above fall down, and when a column empties the columns to its right close up to the left. \
         Clear the whole board. With 'soluble' on, the board is built backwards from a sequence of clicks, \
         so it can always be cleared (a few columns may start a little short); \
         with it off the tiles are random and may not clear. \
         Keys: the arrows move a frame, Enter clicks its cell. \
         Solve goes on from where you are, a group to an undo step (or several on larger boards), if it finds a way \
         to clear the board from there, and else goes back to the start first. A board of random tiles for which \
         it finds no way is cleared in one step."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("10x8, 3 colours", "w=10,h=8,c=3,soluble=on"),
            ("5x5, 3 colours", "w=5,h=5,c=3,soluble=on"),
            ("15x10, 3 colours", "w=15,h=10,c=3,soluble=on"),
            ("15x10, 4 colours", "w=15,h=10,c=4,soluble=on"),
            ("20x15, 4 colours", "w=20,h=15,c=4,soluble=on"),
            ("40x30, 5 colours", "w=40,h=30,c=5,soluble=on"),
            ("200x150, 6 colours", "w=200,h=150,c=6,soluble=on"),
            ("600x400, 6 colours", "w=600,h=400,c=6,soluble=on"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, c) = (p.usize("w"), p.usize("h"), p.usize("c"));
        let soluble = p.get("soluble") == 1;
        let (cols, clicks) = if soluble {
            build(w, h, c, rng)
        } else {
            let cols = (0..w).map(|_| (0..h).map(|_| rng.below(c) as u8 + 1).collect()).collect();
            (cols, Vec::new())
        };
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(c as u64);
        out.var(soluble as u64);
        out.var(cols.len() as u64);
        for col in &cols {
            out.var(col.len() as u64);
        }
        let tiles: Vec<u8> = cols.iter().flatten().copied().collect();
        for pair in tiles.chunks(2) {
            out.u8(pair[0] | pair.get(1).map_or(0, |b| b << 4));
        }
        out.var(clicks.len() as u64);
        for &(x, j) in &clicks {
            out.var(x as u64);
            out.var(j as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let c = r.range(2, MAX_COLOURS)?;
        r.range(0, 1)?;
        let n = r.range(1, w)?;
        let mut lens = Vec::with_capacity(n);
        for _ in 0..n {
            lens.push(r.range(1, h)?);
        }
        let total: usize = lens.iter().sum();
        let bytes = r.take(total.div_ceil(2))?;
        let mut cols = Vec::with_capacity(n);
        let mut i = 0;
        for &len in &lens {
            let mut col = Vec::with_capacity(len);
            for _ in 0..len {
                let q = (bytes[i / 2] >> (4 * (i % 2))) & 15;
                if q == 0 || q as usize > c {
                    return Err("puzzle description is corrupt".into());
                }
                col.push(q);
                i += 1;
            }
            cols.push(col);
        }
        let k = r.range(0, total / 2)?;
        let mut clicks = Vec::with_capacity(k);
        for _ in 0..k {
            clicks.push((r.range(0, w - 1)? as u32, r.range(0, h - 1)? as u32));
        }
        Ok(Session::boxed(Board {
            w,
            h,
            start: cols.clone(),
            cols,
            left: total,
            moves: 0,
            clicks,
            stuck: Cell::new(0),
            last: None,
            cursor: Cursor::new(w, h),
        }))
    }
}

/// The backwards builder: a board and the clicks that clear it.
struct Builder {
    w: usize,
    h: usize,
    c: usize,
    cols: Vec<Vec<u8>>,
    full: usize,
    tiles: usize,
    clicks: Vec<(u32, u32)>,
}

/// After inserting `k` tiles at height `j` into `old`, the tile at height
/// `r`: `None` if it is one of the inserted ones or there is none.
fn after(old: &[u8], j: usize, k: usize, r: usize) -> Option<u8> {
    if r < j {
        old.get(r).copied()
    } else if r < j + k {
        None
    } else {
        old.get(r - k).copied()
    }
}

impl Builder {
    /// Insert a block of one colour on a common base `j`: `ks[i]` tiles into
    /// column `a + i` (or into new columns opened at `a` if `new`), in a
    /// colour that leaves the block a group of its own. Returns whether it
    /// was placed.
    fn place(&mut self, a: usize, j: usize, ks: &[usize], new: bool, rng: &mut Rng) -> bool {
        let m = ks.len();
        let b = a + m;
        if ks.iter().sum::<usize>() < 2 {
            return false;
        }
        let none: &[u8] = &[];
        let old = |i: usize| if new { none } else { self.cols[a + i].as_slice() };
        if (0..m).any(|i| old(i).len() < j || old(i).len() + ks[i] > self.h) {
            return false;
        }
        let left = a.checked_sub(1).map_or(none, |i| self.cols[i].as_slice());
        let right = self.cols.get(if new { a } else { b }).map_or(none, Vec::as_slice);
        // The neighbour of the block's column `i` at height `r` on side `d`.
        let side = |i: usize, d: isize, r: usize| -> Option<u8> {
            let n = i as isize + d;
            if n < 0 {
                left.get(r).copied()
            } else if n as usize >= m {
                right.get(r).copied()
            } else {
                after(old(n as usize), j, ks[n as usize], r)
            }
        };
        let fits = |q: u8| {
            (0..m).all(|i| {
                let col = old(i);
                (j == 0 || col[j - 1] != q)
                    && col.get(j) != Some(&q)
                    && (j..j + ks[i]).all(|r| side(i, -1, r) != Some(q) && side(i, 1, r) != Some(q))
            })
        };
        let start = rng.below(self.c);
        let Some(q) = (0..self.c).map(|t| ((start + t) % self.c) as u8 + 1).find(|&q| fits(q)) else {
            return false;
        };
        for (i, &k) in ks.iter().enumerate() {
            let x = a + i;
            if new {
                self.cols.insert(x, vec![q; k]);
            } else {
                self.cols[x].splice(j..j, std::iter::repeat_n(q, k));
            }
            if self.cols[x].len() == self.h {
                self.full += 1;
            }
            self.tiles += k;
        }
        self.clicks.push((a as u32, j as u32));
        true
    }

    /// A random non-full column, the shorter of two picks (keeps the
    /// columns growing evenly, which leaves fewer holes at the end).
    fn pick(&self, rng: &mut Rng) -> usize {
        let (n, h) = (self.cols.len(), self.h);
        let mut one = || {
            let mut x = rng.below(n);
            while self.cols[x].len() == h {
                x = (x + 1) % n;
            }
            x
        };
        let (x, y) = (one(), one());
        if self.cols[y].len() < self.cols[x].len() { y } else { x }
    }

    fn attempt(&mut self, rng: &mut Rng) -> bool {
        let (w, h, n) = (self.w, self.h, self.cols.len());
        if n < w && (n == 0 || self.full == n || rng.below(w) >= n) {
            let m = 1 + rng.below((w - n).min(3));
            let k = (if m == 1 { 2 } else { 1 } + rng.below(2)).min(h);
            let p = rng.below(n + 1);
            return self.place(p, 0, &[k, k, k][..m], true, rng);
        }
        if self.full == n {
            return false;
        }
        let x = self.pick(rng);
        let (mut a, mut b) = (x, x + 1);
        for _ in 0..rng.below(3) {
            if b < n && self.cols[b].len() < h {
                b += 1;
            } else if a > 0 && self.cols[a - 1].len() < h {
                a -= 1;
            }
        }
        let mut ks = [0; 3];
        for (i, k) in ks[..b - a].iter_mut().enumerate() {
            let room = (h - self.cols[a + i].len()).min(if b - a == 1 { 4 } else { 2 });
            *k = 1 + rng.below(room);
        }
        let low = self.cols[a..b].iter().map(Vec::len).min().unwrap();
        self.place(a, rng.below(low + 1), &ks[..b - a], false, rng)
    }

    /// Look through every placement (from a random starting column and
    /// height) for one that fits; used once random attempts keep failing.
    fn exhaustive(&mut self, rng: &mut Rng) -> bool {
        let (w, h, n) = (self.w, self.h, self.cols.len());
        let start = rng.below(n.max(1));
        for t in 0..n {
            let x = (start + t) % n;
            for m in 1..=3.min(n - x) {
                let rooms: Vec<usize> = self.cols[x..x + m].iter().map(|c| (h - c.len()).min(3)).collect();
                if rooms[m - 1] == 0 {
                    break;
                }
                let low = self.cols[x..x + m].iter().map(Vec::len).min().unwrap();
                let combos: usize = rooms.iter().product();
                for code in 0..combos {
                    let mut ks = [0; 3];
                    let mut rest = code;
                    for i in 0..m {
                        ks[i] = 1 + rest % rooms[i];
                        rest /= rooms[i];
                    }
                    let j0 = rng.below(low + 1);
                    for u in 0..=low {
                        if self.place(x, (j0 + u) % (low + 1), &ks[..m], false, rng) {
                            return true;
                        }
                    }
                }
            }
        }
        if n < w {
            for p in 0..=n {
                if self.place(p, 0, &[2], true, rng) || (n + 2 <= w && self.place(p, 0, &[1, 1], true, rng)) {
                    return true;
                }
            }
        }
        false
    }
}

/// Build a board backwards from a clearing sequence. Returns the columns
/// and the clicks in play order, as (column, height from the bottom).
fn build(w: usize, h: usize, c: usize, rng: &mut Rng) -> (Vec<Vec<u8>>, Vec<(u32, u32)>) {
    let tries = (BUILD_BUDGET / (w * h)).clamp(1, MAX_TRIES);
    let mut best: Option<Builder> = None;
    for _ in 0..tries {
        let mut b = Builder { w, h, c, cols: Vec::new(), full: 0, tiles: 0, clicks: Vec::new() };
        let mut streak = 0;
        while b.tiles < w * h && streak < FAIL_STREAK {
            if b.attempt(rng) {
                streak = 0;
            } else {
                streak += 1;
            }
        }
        while b.tiles < w * h && b.exhaustive(rng) {}
        if best.as_ref().is_none_or(|best| b.tiles > best.tiles) {
            best = Some(b);
        }
        if best.as_ref().is_some_and(|b| b.tiles == w * h) {
            break;
        }
    }
    let mut b = best.unwrap();
    b.clicks.reverse();
    (b.cols, b.clicks)
}

struct Board {
    w: usize,
    h: usize,
    /// Non-empty columns, left-aligned, each bottom-up.
    cols: Vec<Vec<u8>>,
    left: usize,
    moves: usize,
    /// The columns at the start.
    start: Vec<Vec<u8>>,
    /// A clearing sequence from the start (empty when not soluble).
    clicks: Vec<(u32, u32)>,
    /// Whether a legal move exists: 0 unknown, 1 stuck, 2 not stuck.
    stuck: Cell<u8>,
    /// What the last move moved, for its animation.
    last: Option<Motion>,
    cursor: Cursor,
}

/// A removed group, or with `back` one put back: the colour, the cells and
/// the emptied columns as in [`SgMove::Insert`].
struct Motion {
    q: u8,
    cells: Vec<(u32, u32)>,
    emptied: Vec<u32>,
    back: bool,
}

enum SgMove {
    /// Remove these tiles, given as (column, height) sorted, all of one colour.
    Remove(u8, Vec<(u32, u32)>),
    /// Put them back, first reopening the listed columns (ascending).
    Insert(u8, Vec<(u32, u32)>, Vec<u32>),
    All(Vec<Vec<u8>>, usize),
}

/// The most tiles looked at in [`clearing`], and positions kept at each move.
const BEAM_WORK: usize = 100_000_000;
const BEAM: usize = 100;

/// A position of [`clearing`]: columns of `h` cells from the bottom up, 0
/// above the tiles.
struct Heap {
    cells: Vec<u8>,
    /// The number of the group each tile belongs to, from 1.
    group: Vec<u16>,
    /// The first tile and the size of every group.
    groups: Vec<(u32, u32)>,
    /// The click that led here, and the position it was made in.
    from: (u32, usize),
}

impl Heap {
    fn new(cells: Vec<u8>, h: usize, from: (u32, usize)) -> Heap {
        let mut group = vec![0u16; cells.len()];
        let mut groups = Vec::new();
        let mut stack = Vec::new();
        for i in 0..cells.len() {
            if cells[i] == 0 || group[i] != 0 {
                continue;
            }
            let name = groups.len() as u16 + 1;
            let mut size = 0;
            group[i] = name;
            stack.push(i);
            while let Some(i) = stack.pop() {
                size += 1;
                let mut look = |j: usize| {
                    if cells[j] == cells[i] && group[j] == 0 {
                        group[j] = name;
                        stack.push(j);
                    }
                };
                if i % h > 0 {
                    look(i - 1);
                }
                if i % h + 1 < h {
                    look(i + 1);
                }
                if i >= h {
                    look(i - h);
                }
                if i + h < cells.len() {
                    look(i + h);
                }
            }
            groups.push((i as u32, size));
        }
        Heap { cells, group, groups, from }
    }

    /// The cells once group number `name` is gone.
    fn without(&self, name: u16, h: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.cells.len());
        for (col, group) in self.cells.chunks(h).zip(self.group.chunks(h)) {
            let at = out.len();
            out.extend(col.iter().zip(group).filter(|&(&q, &g)| q != 0 && g != name).map(|(&q, _)| q));
            if out.len() > at {
                out.resize(at + h, 0);
            }
        }
        out
    }

    /// How far from clear it looks: a group takes a click of its own unless it
    /// meets another, and a colour with one tile left can never go.
    fn cost(&self) -> usize {
        let mut count = [0u32; MAX_COLOURS + 1];
        let mut single = 0;
        for &(i, size) in &self.groups {
            count[self.cells[i as usize] as usize] += size;
            single += (size == 1) as usize;
        }
        if count.contains(&1) { usize::MAX } else { self.groups.len() + single }
    }
}

/// Clicks that clear the board, if going on at every move from the few most
/// promising positions finds any.
fn clearing(cols: &[Vec<u8>], h: usize) -> Option<Vec<(u32, u32)>> {
    let tiles: usize = cols.iter().map(Vec::len).sum();
    let width = (BEAM_WORK / tiles.saturating_pow(3).max(1)).min(BEAM);
    if width == 0 {
        return None;
    }
    let mut cells = Vec::new();
    for col in cols {
        cells.extend(col.iter().copied().chain(std::iter::repeat_n(0, h - col.len())));
    }
    let mut rounds = vec![vec![Heap::new(cells, h, (0, 0))]];
    loop {
        let mut next: Vec<(usize, Heap)> = Vec::new();
        let mut seen = HashSet::new();
        for (k, heap) in rounds[rounds.len() - 1].iter().enumerate() {
            for (g, &(i, size)) in heap.groups.iter().enumerate().filter(|(_, g)| g.1 > 1) {
                let cells = heap.without(g as u16 + 1, h);
                if cells.is_empty() {
                    let mut way = vec![i];
                    let mut k = k;
                    for round in rounds[1..].iter().rev() {
                        let (click, before) = round[k].from;
                        way.push(click);
                        k = before;
                    }
                    let place = |i: u32| (i / h as u32, i % h as u32);
                    return Some(way.into_iter().rev().map(place).collect());
                }
                debug_assert!(size > 1);
                if !seen.contains(&cells) {
                    seen.insert(cells.clone());
                    let heap = Heap::new(cells, h, (i, k));
                    let cost = heap.cost();
                    if cost < usize::MAX {
                        next.push((cost, heap));
                    }
                }
            }
        }
        if next.is_empty() {
            return None;
        }
        next.sort_by_key(|(cost, _)| *cost);
        next.truncate(width);
        rounds.push(next.into_iter().map(|(_, heap)| heap).collect());
    }
}

impl Board {
    /// A board at its start, with no clicks known to clear it.
    fn bare(w: usize, h: usize, cols: Vec<Vec<u8>>) -> Board {
        Board {
            w,
            h,
            left: cols.iter().map(Vec::len).sum(),
            moves: 0,
            start: cols.clone(),
            cols,
            clicks: Vec::new(),
            stuck: Cell::new(0),
            last: None,
            cursor: Cursor::new(w, h),
        }
    }

    /// Make the clicks that clear the board; the moves they are.
    fn play(&mut self, clicks: &[(u32, u32)]) -> Option<Vec<SgMove>> {
        let mut moves = Vec::with_capacity(clicks.len());
        for &(x, j) in clicks {
            let (x, j) = (x as usize, j as usize);
            let (q, group) = (self.at(x, j), if self.at(x, j) == 0 { Vec::new() } else { self.group(x, j) });
            if group.len() < 2 {
                return None;
            }
            moves.push(SgMove::Remove(q, group.clone()));
            self.apply(SgMove::Remove(q, group));
        }
        self.solved().then_some(moves)
    }

    fn at(&self, x: usize, j: usize) -> u8 {
        self.cols.get(x).and_then(|c| c.get(j)).copied().unwrap_or(0)
    }

    /// The group containing a tile, sorted.
    fn group(&self, x: usize, j: usize) -> Vec<(u32, u32)> {
        let q = self.at(x, j);
        let mut seen = HashSet::new();
        let mut stack = vec![(x as u32, j as u32)];
        seen.insert((x as u32, j as u32));
        let mut out = Vec::new();
        while let Some((x, j)) = stack.pop() {
            out.push((x, j));
            let nbs = [(x.wrapping_sub(1), j), (x + 1, j), (x, j.wrapping_sub(1)), (x, j + 1)];
            for (nx, nj) in nbs {
                if self.at(nx as usize, nj as usize) == q && seen.insert((nx, nj)) {
                    stack.push((nx, nj));
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// Only the left button does anything, and only on a group.
    fn click(&self, i: usize, button: Button) -> Act<SgMove> {
        let (x, j) = (i % self.w, self.h - 1 - i / self.w);
        if button != Button::Left || self.at(x, j) == 0 {
            return Act::None;
        }
        let group = self.group(x, j);
        if group.len() < 2 {
            return Act::None;
        }
        Act::Move(SgMove::Remove(self.at(x, j), group))
    }

    fn any_move(&self) -> bool {
        for (x, col) in self.cols.iter().enumerate() {
            for (j, &q) in col.iter().enumerate() {
                if col.get(j + 1) == Some(&q) || self.at(x + 1, j) == q {
                    return true;
                }
            }
        }
        false
    }
}

/// Runs of equal column in sorted (column, height) cells.
fn by_column(cells: &[(u32, u32)]) -> impl Iterator<Item = &[(u32, u32)]> {
    cells.chunk_by(|a, b| a.0 == b.0)
}

impl Rules for Board {
    type Move = SgMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<SgMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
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

    fn label(&self, mv: &SgMove) -> Option<String> {
        let SgMove::Remove(_, cells) = mv else { return None };
        // Sorted by column.
        let (first, last) = (u64::from(cells.first()?.0) + 1, u64::from(cells.last()?.0) + 1);
        Some(if first == last {
            format!("{} from column {first}", cells.len())
        } else {
            format!("{} from columns {first}-{last}", cells.len())
        })
    }

    fn apply(&mut self, mv: SgMove) -> SgMove {
        self.stuck.set(0);
        match mv {
            SgMove::Remove(q, cells) => {
                let mut emptied = Vec::new();
                for run in by_column(&cells) {
                    let x = run[0].0 as usize;
                    let col = &mut self.cols[x];
                    let mut gone = run.iter().map(|&(_, j)| j as usize).peekable();
                    let mut i = 0;
                    col.retain(|_| {
                        let keep = gone.peek() != Some(&i);
                        if !keep {
                            gone.next();
                        }
                        i += 1;
                        keep
                    });
                    if col.is_empty() {
                        emptied.push(x as u32);
                    }
                }
                for &x in emptied.iter().rev() {
                    self.cols.remove(x as usize);
                }
                self.left -= cells.len();
                self.moves += 1;
                self.last = Some(Motion { q, cells: cells.clone(), emptied: emptied.clone(), back: false });
                SgMove::Insert(q, cells, emptied)
            }
            SgMove::Insert(q, cells, emptied) => {
                for &x in &emptied {
                    self.cols.insert(x as usize, Vec::new());
                }
                for run in by_column(&cells) {
                    let col = &mut self.cols[run[0].0 as usize];
                    let old = std::mem::take(col);
                    let mut old = old.into_iter();
                    let mut add = run.iter().map(|&(_, j)| j as usize).peekable();
                    let mut out = Vec::with_capacity(old.len() + run.len());
                    loop {
                        if add.peek() == Some(&out.len()) {
                            add.next();
                            out.push(q);
                        } else if let Some(t) = old.next() {
                            out.push(t);
                        } else {
                            break;
                        }
                    }
                    *col = out;
                }
                self.left += cells.len();
                self.moves -= 1;
                self.last = Some(Motion { q, cells: cells.clone(), emptied, back: true });
                SgMove::Remove(q, cells)
            }
            SgMove::All(cols, moves) => {
                let old = std::mem::replace(&mut self.cols, cols);
                let old_moves = std::mem::replace(&mut self.moves, moves);
                self.left = self.cols.iter().map(Vec::len).sum();
                self.last = None;
                SgMove::All(old, old_moves)
            }
        }
    }

    fn solved(&self) -> bool {
        self.left == 0
    }

    fn solve_move(&self) -> SgMove {
        SgMove::All(Vec::new(), self.moves)
    }

    /// The rest of the stored clicks if the player is on their way, else any
    /// way found on a small board, else back to the start.
    fn solve_steps(&self) -> Option<Vec<SgMove>> {
        let mut g = Board::bare(self.w, self.h, self.start.clone());
        let mut moves = Vec::new();
        for (k, &click) in self.clicks.iter().enumerate() {
            if g.left <= self.left {
                if g.left == self.left && g.cols == self.cols {
                    return g.play(&self.clicks[k..]);
                }
                break;
            }
            let (x, j) = (click.0 as usize, click.1 as usize);
            if g.at(x, j) == 0 {
                return None;
            }
            let mv = || SgMove::Remove(g.at(x, j), g.group(x, j));
            moves.push(mv());
            let mv = mv();
            g.apply(mv);
        }
        if let Some(clicks) = clearing(&self.cols, self.h) {
            return Board::bare(self.w, self.h, self.cols.clone()).play(&clicks);
        }
        let rest = g.play(&self.clicks[moves.len()..]).filter(|_| !self.clicks.is_empty())?;
        Some([SgMove::All(self.start.clone(), 0)].into_iter().chain(moves).chain(rest).collect())
    }

    fn status(&self) -> String {
        let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
        if self.left == 0 {
            return format!("Board cleared in {}", plural(self.moves, "move"));
        }
        let mut s = format!("{} left, {}", plural(self.left, "tile"), plural(self.moves, "move"));
        if self.left <= STUCK_LIMIT {
            if self.stuck.get() == 0 {
                self.stuck.set(if self.any_move() { 2 } else { 1 });
            }
            if self.stuck.get() == 1 {
                s.push_str(", no moves left");
            }
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, cv: &mut Canvas) {
        self.paint(v, t, cv, 0.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.last.is_some() { FALL_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, cv: &mut Canvas, t: f32) {
        self.paint(v, th, cv, 1.0 - t);
    }
}

impl Board {
    /// The board with the last move still `left` of the way from done (0: at
    /// rest): the group shrinking away (or growing back), tiles and columns
    /// that much short of their new places.
    fn paint(&self, v: &View, t: &Theme, cv: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let motion = self.last.as_ref().filter(|_| left > 0.0 && v.stride() == 1);
        let mut v = *v;
        if let Some(m) = motion {
            // A tile may come from a place just out of view.
            let (dx, dy) = (m.emptied.len() as f32, m.cells.len().min(h) as f32);
            v = View { x0: v.x0 - dx, y0: v.y0 - dy, x1: v.x1 + dx, y1: v.y1 + dy, scale: v.scale };
        }
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if x1 > x0 && y1 > y0 {
            cv.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        }
        let g = if s == 1 && v.scale >= 6.0 { 0.06 } else { 0.0 };
        // The group first, so that what moves into its place covers it.
        if let Some(m) = motion {
            let size = (1.0 - 2.0 * g) * if m.back { 1.0 - left } else { left };
            for &(x, j) in &m.cells {
                let (x, y) = (x as usize, h - 1 - j as usize);
                if x >= x0 && x < x1 && y >= y0 && y < y1 {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    cv.rect(cx - size / 2.0, cy - size / 2.0, size, size, PALETTE[m.q as usize - 1]);
                }
            }
        }
        let tile = |x: usize, y: usize| self.at(x, h - 1 - y);
        for x in (x0..x1.min(self.cols.len())).step_by(s) {
            // The column this one was (or, undoing, comes from), and the
            // heights removed from (or put back into) it.
            let mut from = x;
            let mut gone: &[(u32, u32)] = &[];
            if let Some(m) = motion {
                let old = if m.back {
                    let before = m.emptied.partition_point(|&e| (e as usize) < x);
                    from = x - before;
                    x
                } else {
                    for &e in &m.emptied {
                        from += (e as usize <= from) as usize;
                    }
                    from
                };
                let lo = m.cells.partition_point(|c| (c.0 as usize) < old);
                let hi = m.cells.partition_point(|c| (c.0 as usize) <= old);
                gone = &m.cells[lo..hi];
            }
            // The colour at row `y` (0: nothing to draw here) and how many
            // cells the tile moves down, or up when putting back.
            let at = |y: usize| -> (u8, usize) {
                let q = tile(x, y);
                let Some(m) = motion else { return (q, 0) };
                if q == 0 || gone.is_empty() {
                    return (q, 0);
                }
                let r = h - 1 - y;
                // How many of `gone` lie below this tile.
                let (mut n, mut end) = (0, gone.len());
                while n < end {
                    let mid = (n + end) / 2;
                    let below = gone[mid].1 as usize - if m.back { 0 } else { mid };
                    if below < r || (!m.back && below == r) {
                        n = mid + 1;
                    } else {
                        end = mid;
                    }
                }
                let put_back = m.back && gone.get(n).is_some_and(|c| c.1 as usize == r);
                (if put_back { 0 } else { q }, n)
            };
            let px = x as f32 + (from as f32 - x as f32) * left;
            let way = if motion.is_some_and(|m| m.back) { left } else { -left };
            // Vertical runs of one colour (or of one sampled colour) are
            // merged when the tiles are small.
            let merge = !(s == 1 && v.scale >= 12.0);
            let mut y = y0;
            while y < y1 {
                let (q, n) = at(y);
                let start = y;
                y += s;
                while merge && y < y1 && at(y) == (q, n) {
                    y += s;
                }
                if q != 0 {
                    let (fw, fh) = (s.min(w - x) as f32, (y.min(h) - start) as f32);
                    let py = start as f32 + n as f32 * way;
                    cv.rect(px + g, py + g, fw - 2.0 * g, fh - 2.0 * g, PALETTE[q as usize - 1]);
                }
            }
        }
        cv.frame(t, w, h);
        self.cursor.draw(&v, t, cv);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    fn board(desc: &[u8]) -> Board {
        // Rebuild the rules directly (the Session hides them).
        let mut r = Reader::new(desc);
        let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
        let _ = (r.var(), r.var());
        let n = r.var().unwrap() as usize;
        let lens: Vec<usize> = (0..n).map(|_| r.var().unwrap() as usize).collect();
        let total: usize = lens.iter().sum();
        let bytes = r.take(total.div_ceil(2)).unwrap();
        let mut i = 0;
        let cols = lens
            .iter()
            .map(|&len| {
                (0..len)
                    .map(|_| {
                        i += 1;
                        (bytes[(i - 1) / 2] >> (4 * ((i - 1) % 2))) & 15
                    })
                    .collect()
            })
            .collect();
        let k = r.var().unwrap() as usize;
        let clicks = (0..k).map(|_| (r.var().unwrap() as u32, r.var().unwrap() as u32)).collect();
        Board { clicks, ..Board::bare(w, h, cols) }
    }

    fn gen_desc(params: &str, seed: &str) -> Vec<u8> {
        crate::generate("samegame", params, seed).unwrap()
    }

    fn click(game: &mut dyn Game, h: usize, x: u32, j: u32) -> bool {
        let (fx, fy) = (x as f32 + 0.5, (h - 1 - j as usize) as f32 + 0.5);
        let moved = game.input(&Input::Down { x: fx, y: fy, button: Button::Left });
        game.input(&Input::Up { x: fx, y: fy, button: Button::Left });
        moved
    }

    #[test]
    fn stored_clicks_clear_generated_boards() {
        for (w, h, c) in [(3, 3, 3), (5, 5, 3), (10, 8, 3), (15, 10, 4), (20, 15, 5), (7, 30, 9), (40, 6, 6)] {
            for seed in 0..12 {
                let params = format!("w={w},h={h},c={c}");
                let desc = gen_desc(&params, &seed.to_string());
                let b = board(&desc);
                assert!(
                    b.left * 10 >= w * h * 9 || b.left + w >= w * h,
                    "{params}: only {} of {} tiles",
                    b.left,
                    w * h
                );
                assert!(b.cols.iter().all(|col| col.len() <= h && col.iter().all(|&q| q >= 1 && q as usize <= c)));
                let mut game = crate::load("samegame", &desc).unwrap();
                for &(x, j) in &b.clicks {
                    assert!(!game.solved());
                    assert!(click(&mut *game, h, x, j), "{params} seed {seed}: click ({x},{j}) did nothing");
                }
                assert!(game.solved(), "{params} seed {seed}: clicks did not clear the board");
                assert!(game.status().starts_with("Board cleared"));
            }
        }
    }

    fn handmade(cols: Vec<Vec<u8>>) -> Board {
        Board::bare(4, 3, cols)
    }

    fn snapshot(game: &dyn Game) -> Vec<u32> {
        let mut cv = Canvas::default();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: 4.0, y1: 3.0, scale: 32.0 }, &Theme::LIGHT, &mut cv);
        cv.cmds.iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn keys_alone_win() {
        let desc = gen_desc("", "keys");
        let b = board(&desc);
        let mut game = crate::load("samegame", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for &(x, j) in &b.clicks {
            assert!(!game.solved());
            press_at(&mut *game, b.w, &mut at, (b.h - 1 - j as usize) * b.w + x as usize, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn a_single_tile_does_not_click_away() {
        let mut game = Session::new(handmade(vec![vec![1, 2], vec![2, 1], vec![1, 2]]));
        assert!(!click(&mut game, 3, 0, 0));
        assert!(!click(&mut game, 3, 1, 1));
        assert!(!game.can_undo());
        assert!(game.status().ends_with("no moves left"), "{}", game.status());
    }

    #[test]
    fn undo_restores_after_gravity_and_closing() {
        // Column 1 is all ones and touches the one in column 2 at height 1:
        // removing them empties column 1 and drops column 2's top tile.
        let start = vec![vec![3, 2], vec![1, 1], vec![2, 1, 3], vec![1]];
        let mut b = handmade(start.clone());
        let Act::Move(mv) = b.input(&Input::Down { x: 1.5, y: 2.5, button: Button::Left }) else { panic!("no move") };
        let inv = b.apply(mv);
        assert_eq!(b.cols, vec![vec![3, 2], vec![2, 3], vec![1]]);
        assert_eq!((b.left, b.moves), (5, 1));
        let again = b.apply(inv);
        assert_eq!(b.cols, start);
        assert_eq!((b.left, b.moves), (8, 0));
        b.apply(again);
        assert_eq!(b.cols, vec![vec![3, 2], vec![2, 3], vec![1]]);

        let mut game = Session::new(handmade(start));
        let before = snapshot(&game);
        assert!(click(&mut game, 3, 1, 0));
        assert_eq!(game.status(), "5 tiles left, 1 move, no moves left");
        assert_ne!(snapshot(&game), before);
        assert!(game.undo());
        assert_eq!(snapshot(&game), before);
        assert_eq!(game.status(), "8 tiles left, 0 moves");
    }

    /// The commands of a frame: at rest, or `t` of the last move done.
    fn rects(game: &dyn Game, t: Option<f32>) -> Vec<u32> {
        let mut cv = Canvas::default();
        let view = View { x0: 0.0, y0: 0.0, x1: 4.0, y1: 3.0, scale: 32.0 };
        match t {
            Some(t) => game.draw_anim(&view, &Theme::LIGHT, &mut cv, t),
            None => game.draw(&view, &Theme::LIGHT, &mut cv),
        }
        cv.cmds.iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn removal_and_undo_are_animated_and_solve_is_not() {
        let mut game = Session::new(handmade(vec![vec![3, 2], vec![1, 1], vec![2, 1, 3], vec![1]]));
        assert_eq!(game.anim_ms(), 0);
        assert!(click(&mut game, 3, 1, 0));
        for step in ["move", "undo", "redo"] {
            match step {
                "undo" => assert!(game.undo()),
                "redo" => assert!(game.redo()),
                _ => {}
            }
            assert_eq!(game.anim_ms(), FALL_MS, "{step}");
            assert_ne!(rects(&game, Some(0.5)), rects(&game, None), "{step}");
            assert_eq!(rects(&game, Some(1.0)), rects(&game, None), "{step}");
        }
        assert!(game.undo());
        // A game without stored clicks solves to the empty board too.
        assert!(game.solve());
        assert_eq!(game.anim_ms(), 0);
    }

    #[test]
    fn a_motion_starts_from_where_the_tiles_were() {
        // At t near 0 the frame holds the tiles of the board before the move.
        let start = vec![vec![3, 2], vec![1, 1], vec![2, 1, 3], vec![1]];
        let places = |game: &dyn Game, t: Option<f32>| {
            let bits = rects(game, t);
            let mut cv: Vec<[i32; 2]> = Vec::new();
            let floats: Vec<f32> = bits.iter().map(|&b| f32::from_bits(b)).collect();
            for x in 0..4 {
                for y in 0..3 {
                    let at = [x as f32 + 0.06, y as f32 + 0.06];
                    if floats.windows(2).any(|p| (p[0] - at[0]).abs() < 0.01 && (p[1] - at[1]).abs() < 0.01) {
                        cv.push([x, y]);
                    }
                }
            }
            cv
        };
        let mut game = Session::new(handmade(start));
        let before = places(&game, None);
        assert!(click(&mut game, 3, 1, 0));
        let after = places(&game, None);
        assert_eq!(places(&game, Some(0.001)), before);
        assert!(game.undo());
        assert_eq!(places(&game, Some(0.001)), after);
    }

    #[test]
    fn largest_preset_generates_and_clears() {
        let start = std::time::Instant::now();
        let desc = gen_desc("w=600,h=400,c=6,soluble=on", "big");
        let took = start.elapsed();
        let mut b = board(&desc);
        println!("600x400: generated in {took:.2?}, {} tiles, {} clicks", b.left, b.clicks.len());
        assert!(b.left * 10 >= 600 * 400 * 9);
        for &(x, j) in &b.clicks.clone() {
            let group = b.group(x as usize, j as usize);
            assert!(group.len() >= 2);
            b.apply(SgMove::Remove(b.at(x as usize, j as usize), group));
        }
        assert!(b.solved() && b.cols.is_empty());
    }

    #[test]
    fn solve_goes_on_from_here_or_from_the_start() {
        use crate::puzzles::rowshift::solve_after;
        let press = |h: usize, (x, j): (u32, u32)| {
            let (x, y) = (x as f32 + 0.5, (h - 1 - j as usize) as f32 + 0.5);
            Input::Down { x, y, button: Button::Left }
        };
        for params in ["w=6,h=5,c=3", "w=10,h=8,c=3", "w=40,h=30,c=5"] {
            for seed in 0..6 {
                let desc = gen_desc(params, &seed.to_string());
                let b = board(&desc);
                let all: Vec<Input> = b.clicks.iter().map(|&c| press(b.h, c)).collect();
                // On the stored way its rest is what is left.
                let half = &all[..all.len() / 2];
                assert_eq!(solve_after("samegame", params, &desc, half).0, all.len() - half.len());
            }
        }
        // A wrong click: what is left can no longer be cleared.
        let stuck = handmade(vec![vec![1, 2, 2], vec![1, 1], vec![2, 2, 1]]);
        let mut g = Board { clicks: vec![(0, 1), (2, 0), (0, 0)], ..stuck };
        let Act::Move(mv) = g.click(8, Button::Left) else { panic!("no group") };
        g.apply(mv);
        let steps = g.solve_steps();
        assert_eq!(clearing(&g.cols, 3).is_none(), matches!(steps.unwrap()[0], SgMove::All(..)));
        // Random tiles with no way known: one move.
        assert!(handmade(vec![vec![1, 2], vec![2, 1]]).solve_steps().is_none());
    }

    #[test]
    fn clicks_found_clear_the_board() {
        for (params, least) in [("w=5,h=5,c=3", 18), ("w=10,h=8,c=3", 15)] {
            let found = (0..20).filter(|seed| {
                let b = board(&gen_desc(params, &seed.to_string()));
                let way = clearing(&b.cols, b.h);
                way.is_some_and(|way| Board::bare(b.w, b.h, b.cols).play(&way).is_some())
            });
            let n = found.count();
            assert!(n >= least, "{params}: {n} of 20");
        }
    }
}
