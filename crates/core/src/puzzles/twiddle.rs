//! Rotating Blocks: turn k×k blocks of numbered tiles a quarter turn at a
//! time until the tiles read in order.
//!
//! The board is scrambled by random turns from the solved arrangement, so it
//! is always solvable. Each turn costs O(k²), including the count of tiles
//! in place, which is what `solved` reads. Nothing is promised about the
//! length of the shortest solution; any sequence of turns that ends with the
//! tiles in order wins (with `rows`, any order within each row; with
//! `orient`, every tile also upright).

use std::collections::{HashMap, VecDeque};

use super::rowshift::{meet, meet_cap};
use crate::cursor;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Twiddle;

const MAX_SIDE: usize = 1500;
const MAX_K: usize = 6;
const MAX_MOVES: usize = 1_000_000;
const INSET: f32 = 0.05;
const MAX_TEXT: f32 = 0.55;
const MIN_TEXT_PX: f32 = 6.0;
const TURN_MS: u32 = 140;
const SHRINK: f32 = 0.1;

static SPEC: [ParamSpec; 6] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 3),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 3),
    ParamSpec::int("k", "Block size", 2, MAX_K as i64, 2),
    ParamSpec::choice("rows", "Number by row only", &["off", "on"], 0),
    ParamSpec::choice("orient", "Tile orientation", &["off", "on"], 0),
    ParamSpec::int("moves", "Scramble turns (0 = automatic)", 0, MAX_MOVES as i64, 0),
];

/// The block asked for, at most as large as the board's shorter side.
fn block(w: usize, h: usize, k: usize) -> usize {
    k.min(w).min(h)
}

impl Puzzle for Twiddle {
    fn id(&self) -> &'static str {
        "twiddle"
    }
    fn name(&self) -> &'static str {
        "Rotating Blocks"
    }
    fn blurb(&self) -> &'static str {
        "Turn square blocks of tiles a quarter turn at a time until the numbers read in order."
    }
    fn help(&self) -> &'static str {
        "Left-click turns the block whose centre is nearest the pointer anticlockwise, right-click turns it \
         clockwise (for even block sizes block centres are the grid points, for odd sizes the cell centres). \
         Put the tiles in order, row by row. With rows on, tiles carry only their row number and any order \
         within a row wins; with orientation on, a mark on each tile's edge shows which way is up and every \
         tile must also end upright. Every puzzle is scrambled by random turns, so it can always be solved; \
         any arrangement that meets the goal wins. \
         Keys: the arrows move a frame around a block, Enter turns it as a left click does, X as a right click. \
         Solve goes on from where you are, a turn to an undo step or several to one on larger boards; the way is \
         not proven shortest. Where none is found (tiles with orientation more than a few turns away, 2x2 blocks on \
         more than 2500 tiles, larger blocks on more than 49 tiles) it is all one step."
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
            ("3x3, 2x2 blocks", "w=3,h=3,k=2,rows=off,orient=off,moves=0"),
            ("3x3, 2x2 blocks, orientation", "w=3,h=3,k=2,rows=off,orient=on,moves=0"),
            ("4x4, 2x2 blocks", "w=4,h=4,k=2,rows=off,orient=off,moves=0"),
            ("4x4, 2x2 blocks, rows only", "w=4,h=4,k=2,rows=on,orient=off,moves=0"),
            ("4x4, 3x3 blocks", "w=4,h=4,k=3,rows=off,orient=off,moves=0"),
            ("5x5, 3x3 blocks", "w=5,h=5,k=3,rows=off,orient=off,moves=0"),
            ("30x20, 2x2 blocks", "w=30,h=20,k=2,rows=off,orient=off,moves=0"),
            ("1500x1000, 2x2 blocks", "w=1500,h=1000,k=2,rows=off,orient=off,moves=0"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("k", block(p.usize("w"), p.usize("h"), p.usize("k")) as i64);
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let k = block(w, h, p.usize("k"));
        let (rows, orient) = (p.get("rows") == 1, p.get("orient") == 1);
        let moves = match p.usize("moves") {
            0 => 4 * w * h,
            m => m,
        };
        let tiles = scramble(w, h, k, rows, orient, moves, rng, &mut |_, _, _| {})?;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(k as u64);
        out.u8(rows as u8 | (orient as u8) << 1);
        for &t in &tiles {
            out.var(t as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let k = r.range(2, MAX_K.min(w).min(h))?;
        let flags = r.range(0, 3)?;
        let (rows, orient) = (flags & 1 != 0, flags & 2 != 0);
        let n = w * h;
        let labels = if rows { h } else { n };
        let mut seen = vec![0u32; labels];
        let mut tiles = Vec::with_capacity(n);
        for _ in 0..n {
            let v = r.range(0, labels * 4 - 1)?;
            if !orient && v & 3 != 0 {
                return Err("puzzle description is corrupt".into());
            }
            seen[v >> 2] += 1;
            tiles.push(v as u32);
        }
        let each = if rows { w as u32 } else { 1 };
        if seen.iter().any(|&c| c != each) {
            return Err("puzzle description is corrupt".into());
        }
        let mut game = TwiddleGame {
            w,
            h,
            k,
            rows,
            orient,
            tiles,
            right: 0,
            moves: 0,
            turned: None,
            cursor: Cursor::new(w - k + 1, h - k + 1),
        };
        game.right = game.count_right();
        Ok(Session::boxed(game))
    }
}

/// A turn of the block with top-left cell (x, y). `cw` is clockwise.
fn turn(tiles: &mut [u32], w: usize, k: usize, x: usize, y: usize, cw: bool, orient: bool) {
    let mut old = [0u32; MAX_K * MAX_K];
    for r in 0..k {
        for c in 0..k {
            old[r * k + c] = tiles[(y + r) * w + x + c];
        }
    }
    for r in 0..k {
        for c in 0..k {
            // Clockwise: (r, c) goes to (c, k-1-r). Anticlockwise: to (k-1-c, r).
            let (nr, nc) = if cw { (c, k - 1 - r) } else { (k - 1 - c, r) };
            let mut t = old[r * k + c];
            if orient {
                // Orientation counts clockwise quarter turns from upright.
                t = (t & !3) | ((t + if cw { 1 } else { 3 }) & 3);
            }
            tiles[(y + nr) * w + x + nc] = t;
        }
    }
}

fn target(rows: bool, w: usize, i: usize) -> u32 {
    (if rows { i / w } else { i }) as u32 * 4
}

/// The solved board turned at random `moves` times (more if that leaves it
/// solved). `log` sees every turn as (x, y, clockwise).
#[allow(clippy::too_many_arguments)]
fn scramble(
    w: usize,
    h: usize,
    k: usize,
    rows: bool,
    orient: bool,
    moves: usize,
    rng: &mut Rng,
    log: &mut dyn FnMut(usize, usize, bool),
) -> Result<Vec<u32>, String> {
    let mut tiles: Vec<u32> = (0..w * h).map(|i| target(rows, w, i)).collect();
    let (nx, ny) = (w - k + 1, h - k + 1);
    let mut last: Option<(usize, usize, bool)> = None;
    let mut done = 0;
    let mut extra = 0;
    loop {
        if done >= moves {
            let solved = tiles.iter().enumerate().all(|(i, &t)| t == target(rows, w, i));
            if !solved {
                return Ok(tiles);
            }
            extra += 1;
            if extra > 10_000 {
                return Err("could not scramble the board".into());
            }
        }
        let (x, y, cw) = (rng.below(nx), rng.below(ny), rng.below(2) == 1);
        if last == Some((x, y, !cw)) {
            continue;
        }
        last = Some((x, y, cw));
        turn(&mut tiles, w, k, x, y, cw, orient);
        log(x, y, cw);
        done += 1;
    }
}

/// A turn: the block's top-left cell, and whether it is clockwise.
type Turn = (usize, usize, bool);

/// The most tiles of a board whose way is looked for tile by tile.
const MAX_WAY: usize = 2500;

/// Puts a board in order tile by tile with turns of 2×2 blocks: the first row
/// of what is left while more than three are, then the first column, and what
/// remains is small enough to search.
struct Way {
    w: usize,
    tiles: Vec<u32>,
    /// What every cell has to hold.
    want: Vec<u32>,
    /// The cells not done yet: columns and rows `x0..x1`, `y0..y1` but for `fixed`.
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    fixed: Vec<bool>,
    steps: Vec<Turn>,
}

impl Way {
    fn find(tiles: &[u32], want: Vec<u32>, w: usize, h: usize) -> Option<Vec<Turn>> {
        let fixed = vec![false; tiles.len()];
        let mut way = Way { w, tiles: tiles.to_vec(), want, x0: 0, y0: 0, x1: w, y1: h, fixed, steps: Vec::new() };
        // Two rows need four columns to reach every order.
        let least = |other: usize| if other == 2 { 4 } else { 3 };
        while way.y1 - way.y0 > least(w) {
            let line: Vec<usize> = (0..w).map(|x| way.y0 * w + x).collect();
            way.line(&line)?;
            way.y0 += 1;
        }
        while way.x1 - way.x0 > least(way.y1 - way.y0) {
            let line: Vec<usize> = (way.y0..way.y1).map(|y| y * w + way.x0).collect();
            way.line(&line)?;
            way.x0 += 1;
        }
        way.rest()?;
        Some(way.steps)
    }

    fn turn(&mut self, (x, y, cw): Turn) {
        turn(&mut self.tiles, self.w, 2, x, y, cw, false);
        // A turn taken back at once is none.
        if self.steps.last() == Some(&(x, y, !cw)) {
            self.steps.pop();
        } else {
            self.steps.push((x, y, cw));
        }
    }

    /// The turns that move the tile at `i` and no fixed one, and where each takes it.
    fn turns(&self, i: usize) -> impl Iterator<Item = (Turn, usize)> + '_ {
        let (w, cx, cy) = (self.w, i % self.w, i / self.w);
        let xs = cx.saturating_sub(1).max(self.x0)..(cx + 1).min(self.x1 - 1);
        let ys = cy.saturating_sub(1).max(self.y0)..(cy + 1).min(self.y1 - 1);
        let blocks = ys.flat_map(move |y| xs.clone().map(move |x| (x, y)));
        let free = move |&(x, y): &(usize, usize)| [0, 1, w, w + 1].iter().all(|d| !self.fixed[y * w + x + d]);
        blocks.filter(free).flat_map(move |(x, y)| [true, false].map(|cw| ((x, y, cw), moved(w, (x, y, cw), i))))
    }

    /// Bring the nearest tile like the one cell `to` wants to a cell that
    /// `fits`; returns where it then is.
    fn fetch(&mut self, to: usize, fits: impl Fn(usize) -> bool) -> Option<usize> {
        let label = self.want[to];
        // Outwards from `to`, so that each way found reads forwards.
        let mut on: Vec<Option<(Turn, usize)>> = vec![None; self.tiles.len()];
        let mut queue = VecDeque::from([to]);
        let mut seen = vec![false; self.tiles.len()];
        seen[to] = true;
        let mut at = loop {
            let i = queue.pop_front()?;
            if self.tiles[i] == label && !self.fixed[i] {
                break i;
            }
            crate::work::tick(1);
            for ((x, y, cw), j) in self.turns(i) {
                if !std::mem::replace(&mut seen[j], true) {
                    on[j] = Some(((x, y, !cw), i));
                    queue.push_back(j);
                }
            }
        };
        while !fits(at) {
            let (turn, next) = on[at]?;
            self.turn(turn);
            at = next;
        }
        Some(at)
    }

    /// Fill a line of cells; the last two at once, as one alone has no block.
    fn line(&mut self, line: &[usize]) -> Option<()> {
        let (single, pair) = line.split_at(line.len() - 2);
        for &i in single {
            self.fetch(i, |at| at == i)?;
            self.fixed[i] = true;
        }
        let (a, b, w) = (pair[0], pair[1], self.w);
        // The first to its place, where it is in nobody's way, and the second
        // into the 3×3 cells at the line's end.
        let (bx, by) = (b % w, b / w);
        let (left, top) = if b == a + 1 {
            ((bx + 1).saturating_sub(3).max(self.x0), by)
        } else {
            (bx, (by + 1).saturating_sub(3).max(self.y0))
        };
        let (right, under) = ((left + 3).min(self.x1), (top + 3).min(self.y1));
        let near = |i: usize| (left..right).contains(&(i % w)) && (top..under).contains(&(i / w));
        let p = self.fetch(a, |at| at == a)?;
        self.fixed[p] = true;
        let q = self.approach(b, near);
        self.fixed[p] = false;
        let q = q?;
        // Then search where the two go.
        let mut from = HashMap::from([((p, q), None)]);
        let mut queue = VecDeque::from([(p, q)]);
        while !from.contains_key(&(a, b)) {
            let (p, q) = queue.pop_front()?;
            crate::work::tick(1);
            let turns: Vec<Turn> = self.turns(p).chain(self.turns(q)).map(|(t, _)| t).collect();
            for t in turns {
                let next = (moved(w, t, p), moved(w, t, q));
                let inside = near(t.1 * w + t.0) && near((t.1 + 1) * w + t.0 + 1);
                if inside && !from.contains_key(&next) {
                    from.insert(next, Some((t, (p, q))));
                    queue.push_back(next);
                }
            }
        }
        let mut turns = Vec::new();
        let mut at = (a, b);
        while let Some(&Some((t, before))) = from.get(&at) {
            turns.push(t);
            at = before;
        }
        turns.into_iter().rev().for_each(|t| self.turn(t));
        line.iter().for_each(|&i| self.fixed[i] = true);
        Some(())
    }

    /// Bring the tile cell `to` wants from the nearest place it has near `to`
    /// to some cell that is `near`.
    fn approach(&mut self, to: usize, near: impl Fn(usize) -> bool) -> Option<usize> {
        let label = self.want[to];
        let mut on: Vec<Option<(Turn, usize)>> = vec![None; self.tiles.len()];
        let mut seen: Vec<bool> = (0..self.tiles.len()).map(&near).collect();
        let mut queue: VecDeque<usize> = (0..self.tiles.len()).filter(|&i| near(i) && !self.fixed[i]).collect();
        let mut at = loop {
            let i = queue.pop_front()?;
            if self.tiles[i] == label {
                break i;
            }
            for ((x, y, cw), j) in self.turns(i) {
                if !std::mem::replace(&mut seen[j], true) {
                    on[j] = Some(((x, y, !cw), i));
                    queue.push_back(j);
                }
            }
        };
        while let Some((turn, next)) = on[at] {
            self.turn(turn);
            at = next;
        }
        Some(at)
    }

    /// Search the way for what is left.
    fn rest(&mut self) -> Option<()> {
        let (w, x0, y0, x1, y1) = (self.w, self.x0, self.y0, self.x1, self.y1);
        let part = |all: &[u32]| (y0..y1).flat_map(|y| all[y * w + x0..y * w + x1].to_vec()).collect::<Vec<u32>>();
        let found = turns_between(&part(&self.tiles), &part(&self.want), (x1 - x0, y1 - y0), 2, false)?;
        found.into_iter().for_each(|(x, y, cw)| self.turn((x + x0, y + y0, cw)));
        Some(())
    }
}

/// The most cells of a board on which [`cycles`] are used.
const MAX_CYCLES: usize = 49;

/// A way with blocks of any size on a board that has room for two that share
/// only a corner cell: a turn of one, of the other, and both back again moves
/// just three tiles round. Turns made before that and taken back after it
/// bring any three cells there.
fn cycles(tiles: &[u32], want: &[u32], w: usize, h: usize, k: usize) -> Option<Vec<Turn>> {
    let n = w * h;
    if w.min(h) < 2 * k - 1 || n > MAX_CYCLES {
        return None;
    }
    let turns: Vec<Turn> =
        (0..=h - k).flat_map(|y| (0..=w - k).flat_map(move |x| [(x, y, false), (x, y, true)])).collect();
    // Where each turn takes the tile of each cell.
    let to: Vec<Vec<usize>> = turns
        .iter()
        .map(|&(x, y, cw)| {
            let mut now: Vec<u32> = (0..n as u32).collect();
            turn(&mut now, w, k, x, y, cw, false);
            let mut to = vec![0; n];
            now.iter().enumerate().for_each(|(i, &from)| to[from as usize] = i);
            to
        })
        .collect();
    // With odd blocks a tile never leaves the cells of its colour, as on a
    // chessboard, and the corner may always be of the first colour. Two blocks
    // that share two cells, one of each, move three tiles of both.
    let class = |i: usize| if k % 2 == 1 { (i % w + i / w) % 2 } else { 0 };
    // For every three cells the turn that brings them nearer to a place that
    // works, breadth first from those: cells a, b, c stand for the tiles of a
    // going to b, of b to c and of c to a.
    let code = |[a, b, c]: [usize; 3]| (a * n + b) * n + c;
    let mut on: Vec<Option<(u32, u16)>> = vec![None; n * n * n];
    let mut queue = VecDeque::new();
    let mut corners: Vec<[usize; 4]> = Vec::new();
    for shared in 1..=1 + k % 2 {
        for (i, &(ax, ay, _)) in turns.iter().enumerate() {
            for (j, &(bx, by, _)) in turns.iter().enumerate() {
                let (dx, dy) = (ax.abs_diff(bx), ay.abs_diff(by));
                if (dx.max(dy), dx.min(dy)) != (k - 1, k - shared) {
                    continue;
                }
                let four = [i, j, i ^ 1, j ^ 1];
                let end = |c: usize| four.iter().fold(c, |c, &t| to[t][c]);
                for start in (0..n).filter(|&c| end(c) != c && class(c) + 1 >= shared) {
                    let three = [start, end(start), end(end(start))];
                    if on[code(three)].is_none() {
                        on[code(three)] = Some((0, corners.len() as u16));
                        queue.push_back(three);
                    }
                }
                corners.push(four);
            }
        }
        while let Some(three) = queue.pop_front() {
            let (far, _) = on[code(three)].expect("it is in the queue");
            for (t, to) in to.iter().enumerate() {
                let next = three.map(|c| to[c]);
                if on[code(next)].is_none() {
                    on[code(next)] = Some((far + 1, (t ^ 1) as u16));
                    queue.push_back(next);
                }
            }
        }
    }
    // Where every tile goes.
    let homes = |now: &[u32]| -> Option<Vec<usize>> {
        let mut home: Vec<usize> = (0..n).map(|i| if now[i] == want[i] { i } else { n }).collect();
        let mut taken: Vec<bool> = home.iter().map(|&t| t < n).collect();
        for i in 0..n {
            if home[i] == n {
                let to = (0..n).find(|&c| !taken[c] && want[c] == now[i] && class(c) == class(i))?;
                (home[i], taken[to]) = (to, true);
            }
        }
        // Threes can make only even permutations: tiles that look alike may
        // change places for that.
        for side in 0..2 {
            let mine = || (0..n).filter(|&i| class(i) == side);
            let mut seen = vec![false; n];
            let mut odd = false;
            for i in mine() {
                let mut c = i;
                let mut first = true;
                while !std::mem::replace(&mut seen[c], true) {
                    odd ^= !first;
                    first = false;
                    c = home[c];
                }
            }
            if odd {
                let (i, j) = mine().find_map(|i| mine().find(|&j| j < i && now[i] == now[j]).map(|j| (i, j)))?;
                home.swap(i, j);
            }
        }
        Some(home)
    };
    let mut way = Vec::new();
    let mut home = homes(tiles).or_else(|| {
        // A turn changes what is odd.
        let mut now = tiles.to_vec();
        let (x, y, cw) = turns[0];
        turn(&mut now, w, k, x, y, cw, false);
        way.push(0);
        homes(&now)
    })?;
    // The second colour first, as that may move tiles of the first.
    for side in [1, 0] {
        loop {
            let wrong: Vec<usize> = (0..n).filter(|&i| home[i] != i && class(i) == side).collect();
            if wrong.is_empty() {
                break;
            }
            // The three that put the most in place for the fewest turns.
            let mut best: Option<(u32, [usize; 3])> = None;
            for &a in &wrong {
                for &c in &wrong {
                    let b = home[a];
                    let Some((far, _)) = on[code([a, b, c])].filter(|_| c != a && c != b) else { continue };
                    let right = 1 + (home[b] == c) as u32 + (home[c] == a) as u32;
                    let cost = (2 * far + 4) * 6 / right;
                    if best.is_none_or(|(least, _)| cost < least) {
                        best = Some((cost, [a, b, c]));
                    }
                }
            }
            let (_, mut at) = best?;
            let mut there = Vec::new();
            let four = loop {
                let (far, t) = on[code(at)].expect("it was reached");
                if far == 0 {
                    break corners[t as usize];
                }
                there.push(t as usize);
                at = at.map(|c| to[t as usize][c]);
            };
            let back: Vec<usize> = there.iter().rev().map(|t| t ^ 1).collect();
            for t in there.into_iter().chain(four).chain(back) {
                way.push(t);
                let mut next = home.clone();
                (0..n).for_each(|c| next[to[t][c]] = home[c]);
                home = next;
            }
        }
    }
    // A turn and its opposite running are none.
    let mut out: Vec<usize> = Vec::new();
    for t in way {
        if out.last() == Some(&(t ^ 1)) {
            out.pop();
        } else {
            out.push(t);
        }
    }
    Some(out.into_iter().map(|t| turns[t]).collect())
}

/// Where a turn of a 2×2 block takes the tile at `i`.
fn moved(w: usize, (x, y, cw): Turn, i: usize) -> usize {
    let a = y * w + x;
    let ring = [a, a + 1, a + w + 1, a + w];
    match ring.iter().position(|&c| c == i) {
        Some(k) => ring[(k + if cw { 1 } else { 3 }) % 4],
        None => i,
    }
}

/// A shortest way of turns from one board to another, if it is short.
fn turns_between(from: &[u32], to: &[u32], (w, h): (usize, usize), k: usize, orient: bool) -> Option<Vec<Turn>> {
    let (nx, ny) = (w - k + 1, h - k + 1);
    let nth = |mv: usize| (mv / 2 % nx, mv / 2 / nx, mv % 2 == 1);
    let play = |pos: &mut [u32], mv: usize, back: bool| {
        let (x, y, cw) = nth(mv);
        turn(pos, w, k, x, y, cw != back, orient);
    };
    Some(meet(from, to, 2 * nx * ny, play, meet_cap(w * h))?.into_iter().map(nth).collect())
}

enum Move {
    /// Turn the block at (x, y); `undo` marks the move that takes one back.
    Turn {
        x: u32,
        y: u32,
        cw: bool,
        undo: bool,
    },
    All {
        tiles: Vec<u32>,
        moves: usize,
    },
}

struct TwiddleGame {
    w: usize,
    h: usize,
    k: usize,
    rows: bool,
    orient: bool,
    /// Label × 4 + orientation (clockwise quarter turns away from upright).
    tiles: Vec<u32>,
    /// Tiles in place (and upright with `orient`).
    right: usize,
    moves: usize,
    /// Block and direction (clockwise) of the last turn, for its animation.
    turned: Option<(u32, u32, bool)>,
    /// Over the top-left cells of the blocks, so `w - k + 1` wide.
    cursor: Cursor,
}

impl TwiddleGame {
    fn is_right(&self, i: usize, t: u32) -> bool {
        let want = target(self.rows, self.w, i);
        if self.orient { t == want } else { t >> 2 == want >> 2 }
    }

    fn count_right(&self) -> usize {
        self.tiles.iter().enumerate().filter(|&(i, &t)| self.is_right(i, t)).count()
    }

    fn block_right(&self, x: usize, y: usize) -> usize {
        let mut n = 0;
        for r in y..y + self.k {
            for c in x..x + self.k {
                let i = r * self.w + c;
                n += self.is_right(i, self.tiles[i]) as usize;
            }
        }
        n
    }

    /// What a click with `button` does to block `i`, numbered as the cursor's
    /// cells are.
    fn click(&self, i: usize, button: Button) -> Act<Move> {
        let cw = match button {
            Button::Left => false,
            Button::Right => true,
            Button::Middle => return Act::None,
        };
        let across = self.w - self.k + 1;
        Act::Move(Move::Turn { x: (i % across) as u32, y: (i / across) as u32, cw, undo: false })
    }

    /// The cursor's frame goes around its whole block, not one cell, so it is
    /// drawn here.
    fn draw_cursor(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let Some(i) = self.cursor.cell() else { return };
        let across = self.w - self.k + 1;
        cursor::frame(v, t, c, ((i % across) as f32, (i / across) as f32), self.k as f32);
    }

    /// The board with the block of the last turn still `left` of its quarter
    /// turn short of where it now is (0: at rest). The tiles' centres travel
    /// on arcs around the block's centre; the squares stay upright, but the
    /// orientation marks turn with them.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h, k) = (self.w, self.h, self.k);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let turned = self.turned.filter(|_| left > 0.0 && s == 1);
        c.rect(0.0, 0.0, w as f32, h as f32, t.grid);
        let labels = if self.rows { h } else { w * h };
        let digits = labels.to_string().len() as f32;
        let size = MAX_TEXT.min(if self.orient { 0.85 } else { 1.4 } / digits);
        let text = s == 1 && v.scale * size >= MIN_TEXT_PX;
        let inset = if s == 1 && v.scale >= 6.0 { INSET } else { 0.0 };
        let marks = s == 1 && v.scale >= 8.0 && self.orient;
        // Tile `i` with its top-left corner at (fx, fy), turned by `angle`.
        let tile_at = |c: &mut Canvas, i: usize, fx: f32, fy: f32, angle: f32| {
            let tile = self.tiles[i];
            let colour = if self.is_right(i, tile) { t.good_bg } else { t.cell };
            let (cw, ch) = (s.min(w - i % w) as f32, s.min(h - i / w) as f32);
            // Halfway through a turn the squares draw in, so that diagonal
            // neighbours do not run together.
            let shrink = SHRINK * (2.0 * angle).sin().abs();
            let edge = inset + shrink;
            c.rect(fx + edge, fy + edge, cw - 2.0 * edge, ch - 2.0 * edge, colour);
            if text {
                c.num(fx + 0.5, fy + 0.5, size, t.ink, (tile >> 2) as u64 + 1);
            }
            if marks {
                // A bar along the tile's own top edge: top, right, bottom, left.
                let scale = 1.0 - 2.0 * shrink;
                let (a, b, d) = (-0.3 * scale, 0.3 * scale, 0.36 * scale);
                let col = if tile & 3 == 0 { t.good } else { t.accent };
                let ends = match tile & 3 {
                    0 => [(a, -d), (b, -d)],
                    1 => [(d, a), (d, b)],
                    2 => [(a, d), (b, d)],
                    _ => [(-d, a), (-d, b)],
                };
                let (sin, cos) = angle.sin_cos();
                let [p, q] = ends.map(|(x, y)| (fx + 0.5 + x * cos - y * sin, fy + 0.5 + x * sin + y * cos));
                c.line(p.0, p.1, q.0, q.1, 0.1, col);
            }
        };
        let in_block = |x: usize, y: usize| {
            turned.is_some_and(|(bx, by, _)| {
                (bx as usize..bx as usize + k).contains(&x) && (by as usize..by as usize + k).contains(&y)
            })
        };
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                if !in_block(x, y) {
                    tile_at(c, y * w + x, x as f32, y as f32, 0.0);
                }
            }
        }
        c.frame(t, w, h);
        // The turning block goes on top: it sweeps over its neighbours. All of
        // it is drawn, since a tile may pass through the view from outside.
        if let Some((bx, by, cw)) = turned {
            let (bx, by) = (bx as usize, by as usize);
            let angle = if cw { -left } else { left } * std::f32::consts::FRAC_PI_2;
            let (sin, cos) = angle.sin_cos();
            let half = k as f32 / 2.0;
            let (mx, my) = (bx as f32 + half, by as f32 + half);
            for y in by..by + k {
                for x in bx..bx + k {
                    let (dx, dy) = (x as f32 + 0.5 - mx, y as f32 + 0.5 - my);
                    let (px, py) = (mx + dx * cos - dy * sin, my + dx * sin + dy * cos);
                    tile_at(c, y * w + x, px - 0.5, py - 0.5, angle);
                }
            }
        }
        self.draw_cursor(v, t, c);
    }
}

impl Rules for TwiddleGame {
    type Move = Move;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let [x, y, ..] = self.cursor.rect()?;
        let k = self.k as f32;
        Some([x, y, x + k, y + k])
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        match *input {
            Input::Down { x, y, button } => {
                let half = self.k as f32 / 2.0;
                let pick = |p: f32, n: usize| ((p - half + 0.5).floor().max(0.0) as usize).min(n - self.k);
                let block =
                    cell_at(x, y, self.w, self.h).map(|_| pick(y, self.h) * (self.w - self.k + 1) + pick(x, self.w));
                let hidden = self.cursor.pointer(block);
                block.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &Move) -> Option<String> {
        let Move::Turn { x, y, cw, .. } = *mv else { return None };
        let way = if cw { "right" } else { "left" };
        Some(format!("r{}c{} turned {way}", u64::from(y) + 1, u64::from(x) + 1))
    }

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Turn { x, y, cw, undo } => {
                let (xu, yu) = (x as usize, y as usize);
                let before = self.block_right(xu, yu);
                turn(&mut self.tiles, self.w, self.k, xu, yu, cw, self.orient);
                self.right = self.right + self.block_right(xu, yu) - before;
                self.moves = if undo { self.moves - 1 } else { self.moves + 1 };
                self.turned = Some((x, y, cw));
                Move::Turn { x, y, cw: !cw, undo: !undo }
            }
            Move::All { tiles, moves } => {
                let old = std::mem::replace(&mut self.tiles, tiles);
                let old_moves = std::mem::replace(&mut self.moves, moves);
                self.right = self.count_right();
                self.turned = None;
                Move::All { tiles: old, moves: old_moves }
            }
        }
    }

    fn solved(&self) -> bool {
        self.right == self.w * self.h
    }

    fn solve_move(&self) -> Move {
        let tiles = (0..self.w * self.h).map(|i| target(self.rows, self.w, i)).collect();
        Move::All { tiles, moves: self.moves + 1 }
    }

    /// A shortest way if it is short, else a plain one if there is a method.
    fn solve_steps(&self) -> Option<Vec<Move>> {
        let (w, h) = (self.w, self.h);
        let want: Vec<u32> = (0..w * h).map(|i| target(self.rows, w, i)).collect();
        let turns = turns_between(&self.tiles, &want, (w, h), self.k, self.orient).or_else(|| match self.k {
            _ if self.orient => None,
            2 if w * h <= MAX_WAY => Way::find(&self.tiles, want, w, h),
            k => cycles(&self.tiles, &want, w, h, k),
        })?;
        let step = |(x, y, cw): Turn| Move::Turn { x: x as u32, y: y as u32, cw, undo: false };
        Some(turns.into_iter().map(step).collect())
    }

    fn status(&self) -> String {
        format!(
            "{} of {} tiles in place, {} move{}.",
            self.right,
            self.w * self.h,
            self.moves,
            if self.moves == 1 { "" } else { "s" }
        )
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 0.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.turned.is_some() { TURN_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "twiddle",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=3,h=4,k=3", 0x4f4dac7c3312c789), ("w=5,h=5,k=2", 0xdc3e3a06741a224f)],
            // A text over the cap and what is shown for it.
            &[("w=3,h=4,k=5", "w=3,h=4,k=3"), ("w=6,h=2,k=4", "w=6,h=2,k=2")],
        );
    }

    fn describe(w: usize, h: usize, k: usize, rows: bool, orient: bool, tiles: &[u32]) -> Vec<u8> {
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(k as u64);
        out.u8(rows as u8 | (orient as u8) << 1);
        for &t in tiles {
            out.var(t as u64);
        }
        out.0
    }

    fn click(g: &mut dyn Game, x: f32, y: f32, button: Button) {
        g.input(&Input::Down { x, y, button });
        g.input(&Input::Up { x, y, button });
    }

    #[test]
    fn four_turns_restore_and_opposites_cancel() {
        for k in 2..=6 {
            for orient in [false, true] {
                let n = k + 2;
                let start: Vec<u32> = (0..n * n).map(|i| (i * 4) as u32).collect();
                let mut t = start.clone();
                for cw in [false, true] {
                    for _ in 0..4 {
                        turn(&mut t, n, k, 1, 2.min(n - k), cw, orient);
                    }
                    assert_eq!(t, start);
                }
                turn(&mut t, n, k, 1, 1, true, orient);
                assert_ne!(t, start);
                turn(&mut t, n, k, 1, 1, false, orient);
                assert_eq!(t, start);
            }
        }
    }

    #[test]
    fn turning_moves_tiles_the_right_way() {
        // 2x2: [0 1 / 2 3]; clockwise gives [2 0 / 3 1].
        let mut t = vec![0, 4, 8, 12];
        turn(&mut t, 2, 2, 0, 0, true, false);
        assert_eq!(t, vec![8, 0, 12, 4]);
        // Orientation: a clockwise turn adds a quarter turn.
        let mut t = vec![0, 4, 8, 12];
        turn(&mut t, 2, 2, 0, 0, true, true);
        assert_eq!(t, vec![9, 1, 13, 5]);
    }

    fn undo_by_clicks(w: usize, h: usize, k: usize, rows: bool, orient: bool, moves: usize, seed: u64) {
        let mut rng = Rng::new(seed);
        let mut log = Vec::new();
        let tiles = scramble(w, h, k, rows, orient, moves, &mut rng, &mut |x, y, cw| log.push((x, y, cw))).unwrap();
        let mut g = Twiddle.load(&describe(w, h, k, rows, orient, &tiles)).unwrap();
        assert!(!g.solved());
        for (x, y, cw) in log.into_iter().rev() {
            let (px, py) = (x as f32 + k as f32 / 2.0, y as f32 + k as f32 / 2.0);
            click(&mut *g, px, py, if cw { Button::Left } else { Button::Right });
        }
        assert!(g.solved(), "{w}x{h} k{k} rows={rows} orient={orient}");
        assert!(g.status().starts_with(&format!("{} of {}", w * h, w * h)));
    }

    #[test]
    fn undoing_the_scramble_by_clicks_solves() {
        for (w, h, k) in [(3, 3, 2), (4, 4, 3), (5, 5, 3), (6, 4, 4), (7, 7, 6), (2, 5, 2), (9, 8, 5)] {
            for (rows, orient) in [(false, false), (true, false), (false, true), (true, true)] {
                undo_by_clicks(w, h, k, rows, orient, 0, (w * 7 + k) as u64);
            }
        }
        undo_by_clicks(2, 2, 2, false, false, 1, 3);
        undo_by_clicks(2, 2, 2, false, true, 4, 3);
    }

    #[test]
    fn keys_alone_win() {
        // The default puzzle's size, scrambled here so the turns are known.
        let (w, h, k) = (3, 3, 2);
        let mut log = Vec::new();
        let tiles = scramble(w, h, k, false, false, 4 * w * h, &mut Rng::new(7), &mut |x, y, cw| log.push((x, y, cw)));
        let mut g = Twiddle.load(&describe(w, h, k, false, false, &tiles.unwrap())).unwrap();
        g.input(&Input::Key(key::RIGHT));
        let (mut at, across) = (0, w - k + 1);
        for (x, y, cw) in log.into_iter().rev() {
            let press = if cw { key::ENTER } else { 'x' as u32 };
            press_at(g.as_mut(), across, &mut at, y * across + x, press);
        }
        assert!(g.solved(), "{}", g.status());
    }

    #[test]
    fn never_starts_solved() {
        for seed in 0..50 {
            let mut rng = Rng::new(seed);
            let t = scramble(2, 2, 2, false, false, 4, &mut rng, &mut |_, _, _| {}).unwrap();
            assert!((0..4).any(|i| t[i] != (i * 4) as u32));
        }
    }

    #[test]
    fn rows_accept_any_order_within_a_row() {
        // 3x2, k2, rows: tiles hold row labels. Row 0 = [0 0 0], row 1 = [1 1 1], always interchangeable.
        let mut g = Twiddle.load(&describe(3, 2, 2, true, false, &[0, 4, 4, 0, 0, 4])).unwrap();
        assert!(!g.solved());
        assert!(g.solve());
        assert!(g.solved());
        // Solved by rows without matching a unique arrangement: tiles equal per row.
        let mut rng = Rng::new(1);
        let tiles = scramble(4, 4, 2, true, false, 40, &mut rng, &mut |_, _, _| {}).unwrap();
        let mut sorted = tiles.clone();
        sorted.sort();
        let g = Twiddle.load(&describe(4, 4, 2, true, false, &sorted)).unwrap();
        assert!(g.solved());
        // Wrong multiset of labels is rejected.
        assert!(Twiddle.load(&describe(2, 2, 2, true, false, &[0, 0, 0, 4])).is_err());
        assert!(Twiddle.load(&describe(2, 2, 2, false, false, &[0, 4, 8, 8])).is_err());
        assert!(Twiddle.load(&describe(2, 2, 2, false, false, &[1, 4, 8, 12])).is_err());
    }

    #[test]
    fn orientation_must_be_upright() {
        let g = Twiddle.load(&describe(2, 2, 2, false, true, &[0, 4, 8, 13])).unwrap();
        assert!(!g.solved());
        let g = Twiddle.load(&describe(2, 2, 2, false, true, &[0, 4, 8, 12])).unwrap();
        assert!(g.solved());
    }

    #[test]
    fn click_picks_nearest_block_centre() {
        // 4x4, k2: clicking near the grid point (3, 3) turns the block at (2, 2) only.
        let mut rng = Rng::new(9);
        let tiles = scramble(4, 4, 2, false, false, 30, &mut rng, &mut |_, _, _| {}).unwrap();
        let mut g = Twiddle.load(&describe(4, 4, 2, false, false, &tiles)).unwrap();
        click(&mut *g, 3.9, 3.9, Button::Left);
        click(&mut *g, 3.9, 3.9, Button::Right);
        assert!(g.undo());
        assert!(g.undo());
        assert!(!g.can_undo());
        // The status counts moves; undone, they are gone.
        assert!(g.status().ends_with("0 moves."));
    }

    #[test]
    fn a_turn_is_seen_halfway_and_ends_at_rest() {
        let shot = |g: &dyn Game, t: Option<f32>| {
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: 3.0, y1: 3.0, scale: 40.0 }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            (c.cmds, c.text)
        };
        for orient in [false, true] {
            let mut g = Twiddle.load(&describe(3, 3, 2, false, orient, &[4, 0, 8, 12, 16, 20, 24, 28, 32])).unwrap();
            assert_eq!(g.anim_ms(), 0);
            click(&mut *g, 1.0, 1.0, Button::Left);
            for _ in 0..2 {
                assert_eq!(g.anim_ms(), TURN_MS);
                assert_ne!(shot(&*g, Some(0.5)), shot(&*g, None));
                assert_eq!(shot(&*g, Some(1.0)), shot(&*g, None));
                assert!(g.undo() || g.redo());
            }
            assert!(g.solve());
            assert_eq!(g.anim_ms(), 0);
        }
    }

    #[test]
    fn largest_preset_is_quick_and_valid() {
        let t = std::time::Instant::now();
        let desc = crate::generate("twiddle", "w=1500,h=1000,k=2,rows=off,orient=off,moves=0", "big").unwrap();
        let mut g = crate::load("twiddle", &desc).unwrap();
        println!("1500x1000 generated and loaded in {:?}", t.elapsed());
        assert!(!g.solved());
        assert!(g.solve() && g.solved());
        assert!(g.status().contains("1500000 of 1500000"));
    }

    #[test]
    fn solve_turns_back_what_is_wrong() {
        use crate::puzzles::rowshift::solve_after;
        let press = |x, button| Input::Down { x, y: 1.0, button };
        for (params, most) in [
            ("w=5,h=5,k=2,moves=2", 2),
            ("w=5,h=5,k=2,orient=on,moves=2", 2),
            ("w=6,h=5,k=4,moves=2", 2),
            ("w=4,h=4,k=2,rows=on,moves=2", 2),
        ] {
            let desc = crate::generate("twiddle", params, "s").unwrap();
            let (entries, moves) = solve_after("twiddle", params, &desc, &[]);
            assert!(entries == moves && moves <= most, "{params}: {moves}");
            let wrong = [press(1.0, Button::Left), press(3.0, Button::Right)];
            let (entries, moves) = solve_after("twiddle", params, &desc, &wrong);
            assert!(entries == moves && moves <= most + 2, "{params}: {moves}");
        }
        // Far from done, tile by tile.
        for params in
            ["w=6,h=5,k=2", "w=2,h=9,k=2", "w=8,h=2,k=2", "w=5,h=7,k=2,rows=on", "w=5,h=5,k=3", "w=6,h=5,k=3,rows=on"]
        {
            for seed in 0..12 {
                let desc = crate::generate("twiddle", params, &seed.to_string()).unwrap();
                let (entries, moves) = solve_after("twiddle", params, &desc, &[press(1.0, Button::Left)]);
                assert!(entries == moves && (2..400).contains(&moves), "{params} {seed}: {moves}");
            }
        }
        let desc = crate::generate("twiddle", "w=30,h=20,k=2", "s").unwrap();
        let (entries, moves) = solve_after("twiddle", "", &desc, &[]);
        assert_eq!(entries, moves.div_ceil(moves.div_ceil(crate::SOLVE_ENTRIES)));
        assert!(moves > 1000);
        // Too far for a search and no method: one move.
        let desc = crate::generate("twiddle", "w=6,h=6,k=2,orient=on", "s").unwrap();
        assert_eq!(solve_after("twiddle", "", &desc, &[]), (1, 1));
    }
}
