//! Map Coloring: colour every region so that no two neighbours match.
//!
//! Unlike the classic four-colour version, the number of colours is a
//! parameter (3 to 64), and everything here is linear in the size of the
//! map so that maps of millions of cells generate and play smoothly.
//!
//! Generation:
//! 1. Grow `n` regions from random seed cells until the grid is full.
//! 2. Colour the region graph greedily. A region with no free colour first
//!    tries to recolour one neighbour; failing that it is merged with all
//!    neighbours of its rarest neighbouring colour, which is always a valid
//!    step. So any number of colours from 3 up always succeeds. The regions
//!    lost that way, when 3 or 4 colours are asked for, are made up by
//!    cutting large ones in two ([`split`]).
//! 3. Hand out pre-coloured regions until the rest follows by pure
//!    deduction ("only one colour left here"), which makes the solution
//!    unique. Small maps then drop every clue that is not needed.
//!
//! Uniqueness is only on offer with 3 or 4 colours. A region is forced only
//! when its neighbours wear all the other colours, and a map's regions have
//! about six neighbours, so with more colours nearly everything would have
//! to be given. From 5 colours up at most [`GIVEN_PERCENT`] of the regions
//! are given and any proper colouring wins.
//!
//! Borders run along a lattice of tiles ([`Lattice`]): the grid's squares, or
//! those squares cut in two along a diagonal, so that borders also run at 45
//! degrees. Everything but the drawing sees only tiles and their shared edges.
//!
//! The parameter is the number of colours on offer: the map can always be
//! coloured with them, but need not use or require them all.

use crate::cursor::frame;
use crate::draw::{colour as colour_of, tint};
use crate::game::cell_at;
use crate::save::{NEW_DRAGS, NEW_TARGET, OLD_DRAGS};
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    Tool, View, Writer, key,
};
use std::collections::HashSet;

pub struct Map;

/// The most regions a board of this size is given: one for every two squares.
fn most_regions(w: usize, h: usize) -> usize {
    w * h / 2
}

const FADE_MS: u32 = 100;
/// No colour: of a region the last move did not change.
const KEPT: u8 = u8::MAX;
const MAX_SIDE: usize = 3000;
const MAX_COLOURS: usize = 64;
/// Above this many colours some look alike, so coloured regions show numbers.
const NUMBERED_ABOVE: usize = 12;
/// The screen pixels a cell needs for a region's number to be read.
const NUMBER_PIXELS: f32 = 14.0;
/// The size of a region's number in half a square.
const HALF_NUMBER: f32 = 0.34;
/// Above this many regions the quadratic clue-pruning pass is skipped.
const PRUNE_LIMIT: usize = 4000;
/// The dot marking a given region, and its number; dark in both themes, as they sit on a palette colour.
const GIVEN_DOT: u32 = 0x1B1C1F;
/// With 5 or more colours, the largest share of regions that may be given.
const GIVEN_PERCENT: usize = 30;

static SPEC: [ParamSpec; 5] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 30),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 20),
    ParamSpec::int("n", "Regions", 2, (MAX_SIDE * MAX_SIDE / 2) as i64, 40),
    ParamSpec::int("c", "Colours", 3, MAX_COLOURS as i64, 4),
    ParamSpec::int("m", "Borders (1 square, 2 diagonal too)", 1, 2, 1).added(),
];

impl Puzzle for Map {
    fn id(&self) -> &'static str {
        "map"
    }
    fn name(&self) -> &'static str {
        "Map Coloring"
    }
    fn blurb(&self) -> &'static str {
        "Colour every region so that no two regions sharing a border have the same colour."
    }
    fn help(&self) -> &'static str {
        "Pick a colour from the toolbar (press 1-9 for the first nine, [ and ] to step through all of them), \
         then click a region to paint it. \
         Click it again, or right-click it, to clear it. To copy a colour, drag from a region that has it and \
         let go on the region that is to get it: only that one changes, not those passed on the way. Dragging \
         from an empty region clears the one you let go on. While you drag, the region you began in is framed \
         and stripes show what the one under the pointer will get; to call it off, let go on the framed region \
         or outside the board. Dragging with the right button clears every region passed. Dotted regions are given and cannot change. \
         With Borders set to 2, borders also run diagonally. Regions that only touch at a corner \
         are not neighbours. \
         With 3 or 4 colours there is exactly one solution; with more, any proper colouring wins. \
         The map can always be coloured with the colours offered, but need not use them all. \
         With more than 12 colours a coloured region also shows its colour's number, if you zoom in enough. \
         Keys: the arrows move the cursor to the next region that way (or to the board's edge), and W, A, S, D \
         move it one cell (or half a cell, where cells are cut by diagonals); the region under it is outlined. Enter clicks that region, X or Backspace clears it. \
         [ and ] reach every colour, 0 chooses the eraser."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn animated(&self) -> bool {
        true
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Small, 4 colours", "w=20,h=15,n=30,c=4,m=1"),
            ("Medium, 4 colours", "w=30,h=20,n=60,c=4,m=1"),
            ("Tight, 3 colours", "w=30,h=20,n=60,c=3,m=1"),
            ("Diagonal borders, 4 colours", "w=30,h=20,n=60,c=4,m=2"),
            ("Large, 5 colours", "w=60,h=40,n=300,c=5,m=1"),
            ("Huge, 6 colours", "w=200,h=140,n=4000,c=6,m=1"),
            ("Continental, 8 colours", "w=1000,h=700,n=100000,c=8,m=1"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("n", p.get("n").min(most_regions(p.usize("w"), p.usize("h")) as i64));
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, c) = (p.usize("w"), p.usize("h"), p.usize("c"));
        let n = p.usize("n").clamp(2, most_regions(w, h));
        let grid = Lattice { w, h, m: p.usize("m") };
        let (cells, sol) = loop {
            let mut cells = grow(&grid, n, rng);
            if grid.m > 1 {
                smooth(&grid, &mut cells);
            }
            let (mut cells, mut sol) = colour(&grid, cells, n, c, rng);
            // Colouring may have merged regions: the map gets its count back,
            // or is grown anew.
            if split(&grid, &mut cells, &mut sol, n, c, rng) {
                break (cells, sol);
            }
        };
        let adj = Adj::build(&grid, &cells, sol.len());
        let clue = clues(&adj, &sol, c, rng);

        let mut out = Writer::new();
        // Square maps have no mark, as from before there were others.
        if grid.m > 1 {
            out.var(0);
            out.var(grid.m as u64);
        }
        out.var(w as u64);
        out.var(h as u64);
        out.var(c as u64);
        out.var(sol.len() as u64);
        // Region ids, run-length encoded in row-major order.
        let mut i = 0;
        while i < cells.len() {
            let mut j = i + 1;
            while j < cells.len() && cells[j] == cells[i] {
                j += 1;
            }
            out.var(cells[i] as u64);
            out.var((j - i) as u64);
            i = j;
        }
        for (s, given) in sol.iter().zip(&clue) {
            out.u8(*s | if *given { 0x80 } else { 0 });
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn parse(desc: &[u8]) -> Result<MapGame, String> {
    let mut r = Reader::new(desc);
    let (mut w, mut m) = (r.range(0, MAX_SIDE)?, 1);
    if w == 0 {
        m = r.range(2, 2)?;
        w = r.range(2, MAX_SIDE)?;
    } else if w == 1 {
        return Err("puzzle description is corrupt".into());
    }
    let h = r.range(2, MAX_SIDE)?;
    let c = r.range(3, MAX_COLOURS)?;
    let grid = Lattice { w, h, m };
    let tiles = grid.tiles();
    let n = r.range(1, tiles)?;
    let mut cells = Vec::with_capacity(tiles);
    while cells.len() < tiles {
        let id = r.range(0, n - 1)? as u32;
        let run = r.range(1, tiles - cells.len())?;
        cells.resize(cells.len() + run, id);
    }
    let mut sol = Vec::with_capacity(n);
    let mut clue = Vec::with_capacity(n);
    for &b in r.take(n)? {
        let s = b & 0x7F;
        if s == 0 || s as usize > c {
            return Err("puzzle description is corrupt".into());
        }
        sol.push(s);
        clue.push(b & 0x80 != 0);
    }
    let adj = Adj::build(&grid, &cells, n);
    let mut rep = vec![u32::MAX; n];
    for (i, &id) in cells.iter().enumerate() {
        let first = &mut rep[id as usize];
        // The first tile; better, the first whole square.
        let whole = |i: usize| m == 1 || (i.is_multiple_of(2) && cells[i + 1] == id);
        if *first == u32::MAX || (whole(i) && !whole(*first as usize)) {
            *first = i as u32;
        }
    }
    let col: Vec<u8> = sol.iter().zip(&clue).map(|(&s, &given)| if given { s } else { 0 }).collect();
    let cursor = Cursor::new(grid.row(), h);
    let mut game = MapGame {
        w,
        h,
        grid,
        c,
        cells,
        adj,
        clue,
        sol,
        col,
        rep,
        conflicts: 0,
        blank: 0,
        tool: 0,
        press: None,
        target_only: true,
        target_marked: false,
        at_once: false,
        marked: false,
        faded: Vec::new(),
        had: vec![KEPT; n],
        cursor,
    };
    game.recount();
    Ok(game)
}

/// The tiles regions are made of, `m` to each square of a `w`×`h` grid.
///
/// With `m` = 1 they are the squares, numbered by rows. With `m` = 2 each
/// square is cut in two by a diagonal, falling ("\") where x + y is even and
/// rising ("/") where it is odd, so that diagonals go on from square to square.
/// The left half of square `i` is tile 2i, the right half 2i + 1; every half
/// has a whole side of the square on its own side, and either the top or the
/// bottom. So tiles t and t + 1 of one row always share an edge, and so do the
/// tiles t and t + [`Lattice::row`] where t has the bottom side.
#[derive(Clone, Copy)]
struct Lattice {
    w: usize,
    h: usize,
    m: usize,
}

impl Lattice {
    fn tiles(&self) -> usize {
        self.w * self.h * self.m
    }

    /// Tiles in one row of squares.
    fn row(&self) -> usize {
        self.w * self.m
    }

    /// The square a tile is in.
    fn square(&self, t: usize) -> (usize, usize) {
        (t % self.row() / self.m, t / self.row())
    }

    /// Whether a half square has the bottom side (else the top one).
    fn low(&self, t: usize) -> bool {
        let (x, y) = self.square(t);
        (x + y + t).is_multiple_of(2)
    }

    /// The tile with the left side of a square.
    fn left(&self, x: usize, y: usize) -> usize {
        y * self.row() + x * self.m
    }

    fn right(&self, x: usize, y: usize) -> usize {
        self.left(x, y) + self.m - 1
    }

    /// The tile with the top side of a square.
    fn top(&self, x: usize, y: usize) -> usize {
        self.left(x, y) + if self.m == 1 { 0 } else { 1 - (x + y) % 2 }
    }

    fn bottom(&self, x: usize, y: usize) -> usize {
        self.left(x, y) + if self.m == 1 { 0 } else { (x + y) % 2 }
    }

    /// The tile over the edge that an arrow key points at; up and down, a half
    /// square without an edge on that side leads to its other half.
    fn beside(&self, t: usize, arrow: u32) -> Option<usize> {
        let row = self.row();
        let cut = self.m == 2 && self.low(t) != (arrow == key::DOWN);
        match arrow {
            key::LEFT => (!t.is_multiple_of(row)).then(|| t - 1),
            key::RIGHT => (!(t + 1).is_multiple_of(row)).then_some(t + 1),
            _ if cut => Some(t ^ 1),
            key::UP => t.checked_sub(row),
            _ => (t + row < self.tiles()).then_some(t + row),
        }
    }

    /// The tiles over the edges of a tile.
    fn around(&self, t: usize) -> [Option<usize>; 4] {
        if self.m == 2 {
            let [a, b, c] = self.triangle(t).1;
            [a, b, c, None]
        } else {
            [key::LEFT, key::RIGHT, key::UP, key::DOWN].map(|arrow| self.beside(t, arrow))
        }
    }

    /// The tile of a square at (u, v) in it, each 0 to 1.
    fn within(&self, (x, y): (usize, usize), (u, v): (f32, f32)) -> usize {
        let right = self.m == 2 && if (x + y).is_multiple_of(2) { u > v } else { u + v > 1.0 };
        self.left(x, y) + right as usize
    }

    fn tile_at(&self, x: f32, y: f32) -> Option<usize> {
        let i = cell_at(x, y, self.w, self.h)?;
        Some(self.within((i % self.w, i / self.w), (x.fract(), y.fract())))
    }

    /// The corners of a half square, the right angle first, and the tile over
    /// the edge from each corner to the next.
    fn triangle(&self, t: usize) -> ([(f32, f32); 3], [Option<usize>; 3]) {
        let (x, y) = self.square(t);
        let (right, low) = (t % 2, self.low(t) as usize);
        let at = |dx: usize, dy: usize| ((x + dx) as f32, (y + dy) as f32);
        let corners = [at(right, low), at(right, 1 - low), at(1 - right, low)];
        let side = self.beside(t, if right == 1 { key::RIGHT } else { key::LEFT });
        let end = self.beside(t, if low == 1 { key::DOWN } else { key::UP });
        (corners, [side, Some(t ^ 1), end])
    }
}

/// The distance from the sides of a half square to its middle.
const INRADIUS: f32 = 1.0 - std::f32::consts::FRAC_1_SQRT_2;

/// The middle of a half square, as far from each side.
fn middle(corners: &[(f32, f32); 3]) -> (f32, f32) {
    let [(x, y), (_, far_y), (far_x, _)] = *corners;
    (x + (far_x - x) * INRADIUS, y + (far_y - y) * INRADIUS)
}

/// The triangle `by` inside this one, at most shrunk to its middle.
fn inset(corners: &[(f32, f32); 3], by: f32) -> [(f32, f32); 3] {
    let (mx, my) = middle(corners);
    let f = (1.0 - by / INRADIUS).max(0.0);
    corners.map(|(x, y)| (mx + (x - mx) * f, my + (y - my) * f))
}

/// Fill the grid with `n` regions by random growth from `n` seed tiles.
fn grow(grid: &Lattice, n: usize, rng: &mut Rng) -> Vec<u32> {
    const FREE: u32 = u32::MAX;
    let (tiles, row) = (grid.tiles(), grid.row());
    let mut cells = vec![FREE; tiles];
    let mut frontier: Vec<u32> = Vec::with_capacity(n * 2);
    let mut placed = 0;
    while placed < n {
        let i = rng.below(tiles);
        if cells[i] == FREE {
            cells[i] = placed as u32;
            frontier.push(i as u32);
            placed += 1;
        }
    }
    // Each step either claims one tile or retires one frontier entry.
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let x = i % row;
        let (up, down) = if grid.m == 1 { (true, true) } else { (!grid.low(i), grid.low(i)) };
        let mut free = [0usize; 4];
        let mut m = 0;
        if x > 0 && cells[i - 1] == FREE {
            free[m] = i - 1;
            m += 1;
        }
        if x + 1 < row && cells[i + 1] == FREE {
            free[m] = i + 1;
            m += 1;
        }
        if up && i >= row && cells[i - row] == FREE {
            free[m] = i - row;
            m += 1;
        }
        if down && i + row < tiles && cells[i + row] == FREE {
            free[m] = i + row;
            m += 1;
        }
        if m == 0 {
            frontier.swap_remove(f);
            continue;
        }
        let j = free[rng.below(m)];
        cells[j] = cells[i];
        frontier.push(j as u32);
    }
    cells
}

/// Take the teeth off the borders between half squares: one that hangs on its
/// region by a single edge and has the same other region over both others goes
/// to that region. A region loses only such ends, so it stays in one piece and
/// keeps at least one tile.
fn smooth(grid: &Lattice, cells: &mut [u32]) {
    let row = grid.row();
    for _ in 0..2 {
        for t in 0..cells.len() {
            let x = t % row;
            if x == 0 || x + 1 == row {
                continue;
            }
            let Some(over) =
                (if grid.low(t) { Some(t + row).filter(|&o| o < cells.len()) } else { t.checked_sub(row) })
            else {
                continue;
            };
            let (a, b, c, own) = (cells[t - 1], cells[t + 1], cells[over], cells[t]);
            for (hold, p, q) in [(a, b, c), (b, a, c), (c, a, b)] {
                if hold == own && p != own && p == q {
                    cells[t] = p;
                    break;
                }
            }
        }
    }
}

/// Cut regions in two until there are `n`, keeping each in one
/// piece and the colouring proper; false if no region can be cut any more.
///
/// The part cut off is a branch of a spanning tree of its region, so both it
/// and the rest are whole; it takes a colour that none of its neighbours has.
fn split(grid: &Lattice, cells: &mut [u32], sol: &mut Vec<u8>, n: usize, c: usize, rng: &mut Rng) -> bool {
    // Buffers for all regions: the tiles a tree has, the tree and its sums.
    let mut seen = vec![false; cells.len()];
    let (mut tree, mut taken, mut weight) = (Vec::new(), Vec::new(), Vec::new());
    while sol.len() < n {
        let before = sol.len();
        // The tiles of region r are tiles[off[r]..off[r + 1]].
        let mut off = vec![0usize; before + 1];
        for &r in cells.iter() {
            off[r as usize + 1] += 1;
        }
        for r in 0..before {
            off[r + 1] += off[r];
        }
        let mut next = off.clone();
        let mut tiles = vec![0u32; cells.len()];
        for (t, &r) in cells.iter().enumerate() {
            tiles[next[r as usize]] = t as u32;
            next[r as usize] += 1;
        }
        // The largest first, equals by number: counted into places by size.
        let largest = (0..before).map(|r| off[r + 1] - off[r]).max().unwrap_or(0);
        let mut place = vec![0usize; largest + 1];
        for r in 0..before {
            place[off[r + 1] - off[r]] += 1;
        }
        let mut sum = 0;
        for p in place.iter_mut().rev() {
            sum += std::mem::replace(p, sum);
        }
        let mut order = vec![0usize; before];
        for r in 0..before {
            let p = &mut place[off[r + 1] - off[r]];
            order[*p] = r;
            *p += 1;
        }
        for r in order {
            let size = off[r + 1] - off[r];
            if sol.len() == n || size < 2 {
                break;
            }
            // The tree, breadth first: each tile with its parent's place.
            tree.clear();
            tree.push((tiles[off[r] + rng.below(size)] as usize, 0));
            seen[tree[0].0] = true;
            // The colours a branch may not take: its region's and its neighbours'.
            taken.clear();
            taken.resize(size, 1u64 << (sol[r] - 1));
            let mut head = 0;
            while head < tree.len() {
                for t in grid.around(tree[head].0).into_iter().flatten() {
                    let other = cells[t] as usize;
                    if other != r {
                        taken[head] |= 1 << (sol[other] - 1);
                    } else if !std::mem::replace(&mut seen[t], true) {
                        tree.push((t, head));
                    }
                }
                head += 1;
            }
            for &(t, _) in &tree {
                seen[t] = false;
            }
            weight.clear();
            weight.resize(size, 1usize);
            for i in (1..size).rev() {
                let up = tree[i].1;
                weight[up] += weight[i];
                taken[up] |= taken[i];
            }
            let Some(top) =
                (1..size).filter(|&i| all(c) & !taken[i] != 0).min_by_key(|&i| (2 * weight[i]).abs_diff(size))
            else {
                continue;
            };
            let id = sol.len() as u32;
            sol.push(rng.bit(all(c) & !taken[top]) as u8 + 1);
            cells[tree[top].0] = id;
            for &(t, up) in &tree[top + 1..] {
                if cells[tree[up].0] == id {
                    cells[t] = id;
                }
            }
        }
        if sol.len() == before {
            return false;
        }
    }
    true
}

/// Region adjacency in compressed sparse row form.
struct Adj {
    off: Vec<u32>,
    list: Vec<u32>,
}

impl Adj {
    fn build(grid: &Lattice, cells: &[u32], n: usize) -> Adj {
        let mut pairs: Vec<u64> = Vec::new();
        let mut last = [u64::MAX; 2];
        let mut push = |a: u32, b: u32, slot: usize, pairs: &mut Vec<u64>| {
            let key = ((a.min(b) as u64) << 32) | a.max(b) as u64;
            // Long shared borders repeat the same pair; skip the obvious repeats.
            if last[slot] != key {
                last[slot] = key;
                pairs.push(key);
            }
        };
        let row = grid.row();
        for y in 0..grid.h {
            for x in 0..row {
                let i = y * row + x;
                if x + 1 < row && cells[i] != cells[i + 1] {
                    push(cells[i], cells[i + 1], 0, &mut pairs);
                }
                if y + 1 < grid.h && cells[i] != cells[i + row] && (grid.m == 1 || grid.low(i)) {
                    push(cells[i], cells[i + row], 1, &mut pairs);
                }
            }
        }
        sort_pairs(&mut pairs, n);
        pairs.dedup();
        let mut off = vec![0u32; n + 1];
        for &p in &pairs {
            off[(p >> 32) as usize + 1] += 1;
            off[(p & 0xFFFF_FFFF) as usize + 1] += 1;
        }
        for i in 0..n {
            off[i + 1] += off[i];
        }
        let mut next = off.clone();
        let mut list = vec![0u32; pairs.len() * 2];
        for &p in &pairs {
            let (a, b) = ((p >> 32) as usize, (p & 0xFFFF_FFFF) as usize);
            list[next[a] as usize] = b as u32;
            next[a] += 1;
            list[next[b] as usize] = a as u32;
            next[b] += 1;
        }
        Adj { off, list }
    }

    fn of(&self, r: usize) -> &[u32] {
        &self.list[self.off[r] as usize..self.off[r + 1] as usize]
    }
}

/// Sort pairs of regions below `n`, the first in the high half: they are put
/// into the places of their first region, then sorted among those few.
fn sort_pairs(pairs: &mut Vec<u64>, n: usize) {
    let mut end = vec![0usize; n + 1];
    for &p in pairs.iter() {
        end[(p >> 32) as usize + 1] += 1;
    }
    for i in 0..n {
        end[i + 1] += end[i];
    }
    let mut sorted = vec![0u64; pairs.len()];
    for &p in pairs.iter() {
        let at = &mut end[(p >> 32) as usize];
        sorted[*at] = p;
        *at += 1;
    }
    // Each region's end has moved to where the next one began.
    let mut start = 0;
    for &e in &end[..n] {
        sorted[start..e].sort_unstable();
        start = e;
    }
    *pairs = sorted;
}

fn find(parent: &mut [u32], mut r: u32) -> u32 {
    while parent[r as usize] != r {
        let up = parent[parent[r as usize] as usize];
        parent[r as usize] = up;
        r = up;
    }
    r
}

/// The set of all `c` colours, colour `k` being bit `k - 1`.
fn all(c: usize) -> u64 {
    u64::MAX >> (64 - c)
}

/// Colour the regions with `c` colours, merging regions where that is the
/// only way. Returns the relabelled cells and each region's colour (1..=c).
fn colour(grid: &Lattice, mut cells: Vec<u32>, n: usize, c: usize, rng: &mut Rng) -> (Vec<u32>, Vec<u8>) {
    let adj = Adj::build(grid, &cells, n);
    let full = all(c);
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut col = vec![0u8; n];
    // Neighbour lists of merged regions (raw ids; resolve through `find`).
    let mut merged: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();

    // Breadth-first order keeps the number of coloured neighbours low.
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let start = rng.below(n);
    seen[start] = true;
    order.push(start as u32);
    let mut head = 0;
    while head < order.len() {
        let r = order[head] as usize;
        head += 1;
        for &nb in adj.of(r) {
            if !seen[nb as usize] {
                seen[nb as usize] = true;
                order.push(nb);
            }
        }
    }

    let mut scratch: Vec<u32> = Vec::new();
    for &r in &order {
        if col[find(&mut parent, r) as usize] != 0 {
            continue;
        }
        // Distinct neighbouring regions of r (r is still unmerged here).
        scratch.clear();
        for &nb in adj.of(r as usize) {
            scratch.push(find(&mut parent, nb));
        }
        scratch.sort_unstable();
        scratch.dedup();
        let mut used = 0u64;
        let mut count = [0u32; MAX_COLOURS + 1];
        for &nb in &scratch {
            let k = col[nb as usize];
            if k != 0 {
                used |= 1 << (k - 1);
                count[k as usize] += 1;
            }
        }
        if full & !used != 0 {
            col[r as usize] = rng.bit(full & !used) as u8 + 1;
            continue;
        }
        // Stuck. Try to free a colour by recolouring a neighbour that is the
        // only one wearing it.
        let mut freed = 0u8;
        for &nb in &scratch {
            let k = col[nb as usize];
            if count[k as usize] != 1 {
                continue;
            }
            let mut around = 0u64;
            let list = merged.get(&nb).map(Vec::as_slice).unwrap_or_else(|| adj.of(nb as usize));
            for &x in list {
                let x = find(&mut parent, x);
                if x != nb && col[x as usize] != 0 {
                    around |= 1 << (col[x as usize] - 1);
                }
            }
            let free = full & !around & !(1 << (k - 1));
            if free != 0 {
                col[nb as usize] = rng.bit(free) as u8 + 1;
                freed = k;
                break;
            }
        }
        if freed != 0 {
            col[r as usize] = freed;
            continue;
        }
        // Merge r with every neighbour of its rarest neighbouring colour.
        // Those neighbours are mutually non-adjacent and nothing else around
        // r wears that colour, so the union can keep it.
        let k = (1..=c).min_by_key(|&k| count[k]).unwrap() as u8;
        let mut list: Vec<u32> = adj.of(r as usize).to_vec();
        for &nb in &scratch {
            if col[nb as usize] == k {
                match merged.remove(&nb) {
                    Some(mut l) => list.append(&mut l),
                    None => list.extend_from_slice(adj.of(nb as usize)),
                }
                parent[nb as usize] = r;
            }
        }
        col[r as usize] = k;
        merged.insert(r, list);
    }

    // Relabel the surviving regions 0.. in order of first appearance.
    let mut label = vec![u32::MAX; n];
    let mut out = Vec::new();
    for cell in cells.iter_mut() {
        let root = find(&mut parent, *cell) as usize;
        if label[root] == u32::MAX {
            label[root] = out.len() as u32;
            out.push(col[root]);
        }
        *cell = label[root];
    }
    (cells, out)
}

/// Deduce colours from the clues by "only one colour left". Regions listed
/// in `stack` are known; returns how many regions end up known.
fn propagate(adj: &Adj, sol: &[u8], cand: &mut [u64], done: &mut [bool], stack: &mut Vec<u32>) -> usize {
    let mut known = 0;
    while let Some(r) = stack.pop() {
        let r = r as usize;
        if done[r] {
            continue;
        }
        done[r] = true;
        known += 1;
        let bit = 1u64 << (sol[r] - 1);
        for &nb in adj.of(r) {
            let nb = nb as usize;
            if !done[nb] && cand[nb] & bit != 0 {
                cand[nb] &= !bit;
                if cand[nb].count_ones() == 1 {
                    stack.push(nb as u32);
                }
            }
        }
    }
    known
}

/// Choose which regions are given, so that the rest follows by deduction.
fn clues(adj: &Adj, sol: &[u8], c: usize, rng: &mut Rng) -> Vec<bool> {
    let n = sol.len();
    let mut clue = vec![false; n];
    let mut cand = vec![all(c); n];
    let mut done = vec![false; n];
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    let mut stack = Vec::new();
    let budget = if c <= 4 { n } else { n * GIVEN_PERCENT / 100 };
    let (mut given, mut known) = (0, 0);
    for &r in &order {
        if given == budget {
            break;
        }
        if !done[r as usize] {
            clue[r as usize] = true;
            given += 1;
            stack.push(r);
            known += propagate(adj, sol, &mut cand, &mut done, &mut stack);
        }
    }
    if known == n && n <= PRUNE_LIMIT {
        for &r in &order {
            if !clue[r as usize] {
                continue;
            }
            clue[r as usize] = false;
            if !deducible(adj, sol, &clue, c) {
                clue[r as usize] = true;
            }
        }
    }
    clue
}

/// Whether the whole map follows from `clue` by single-candidate deduction
/// (which also proves the solution unique).
fn deducible(adj: &Adj, sol: &[u8], clue: &[bool], c: usize) -> bool {
    let n = sol.len();
    let mut cand = vec![all(c); n];
    let mut done = vec![false; n];
    let mut stack: Vec<u32> = (0..n as u32).filter(|&r| clue[r as usize]).collect();
    propagate(adj, sol, &mut cand, &mut done, &mut stack) == n
}

struct MapGame {
    w: usize,
    h: usize,
    grid: Lattice,
    c: usize,
    /// The region of each tile of `grid`.
    cells: Vec<u32>,
    adj: Adj,
    clue: Vec<bool>,
    sol: Vec<u8>,
    /// Current colour of each region, 0 for none. Clues hold their colour.
    col: Vec<u8>,
    /// One tile of each region, where its clue dot is drawn: the left half
    /// of a whole square if it has one.
    rep: Vec<u32>,
    /// Number of adjacent region pairs sharing a colour.
    conflicts: usize,
    blank: usize,
    /// Selected colour, or `c` for the eraser.
    tool: usize,
    /// The button held on the board.
    press: Option<Press>,
    /// A drag changes the board as it goes, as in journals written before
    /// drags waited for the release (see `save::NEW_DRAGS`).
    at_once: bool,
    /// The journal has been told that its drags wait.
    marked: bool,
    /// A left drag colours only the region it is released on, not all it
    /// passes as in journals written before (see `save::NEW_TARGET`).
    target_only: bool,
    /// The journal has been told that.
    target_marked: bool,
    /// The regions the last move changed, with the colours they had.
    faded: Vec<u32>,
    /// By region: the colour it had before the last move, or [`KEPT`].
    had: Vec<u8>,
    cursor: Cursor,
}

struct Press {
    button: Button,
    region: u32,
    /// The colour a drag from here paints, 0 to clear.
    colour: u8,
    /// Where the pointer was last.
    last: (f32, f32),
    /// No other region entered yet.
    stayed: bool,
    /// The regions a release will set to `colour`, in the order passed; of a
    /// drag that colours its target only, the one under the pointer.
    held: Vec<u32>,
    /// The same regions, to look up.
    seen: HashSet<u32>,
}

impl Press {
    fn hold(&mut self, r: u32) -> bool {
        let new = self.seen.insert(r);
        if new {
            self.held.push(r);
        }
        new
    }
}

enum MapMove {
    Set(u32, u8),
    /// Several regions set at once, in this order.
    Paint(Vec<(u32, u8)>),
    All(Vec<u8>),
}

impl MapGame {
    fn recount(&mut self) {
        self.blank = self.col.iter().filter(|&&k| k == 0).count();
        let mut twice = 0;
        for r in 0..self.col.len() {
            if self.col[r] != 0 {
                twice += self.adj.of(r).iter().filter(|&&nb| self.col[nb as usize] == self.col[r]).count();
            }
        }
        self.conflicts = twice / 2;
    }

    fn region_at(&self, x: f32, y: f32) -> Option<u32> {
        self.grid.tile_at(x, y).map(|i| self.cells[i])
    }

    fn takes(&self, r: u32, colour: u8) -> bool {
        !self.clue[r as usize] && self.col[r as usize] != colour
    }

    fn set(&self, r: u32, colour: u8) -> Act<MapMove> {
        if self.takes(r, colour) { Act::Move(MapMove::Set(r, colour)) } else { Act::None }
    }

    /// Whether `p` is a drag that carries its colour to where it is released.
    fn carries(&self, p: &Press) -> bool {
        self.target_only && p.button == Button::Left
    }

    /// Take up every region on the straight way of the pointer from where it was
    /// to (x, y), to paint at once or to hold for the release: a fast drag reports points that lie regions apart.
    /// A drag that carries its colour holds the region at (x, y) alone.
    fn drag_to(&mut self, x: f32, y: f32) -> Act<MapMove> {
        let Some(mut p) = self.press.take() else { return Act::None };
        let (fx, fy) = std::mem::replace(&mut p.last, (x, y));
        let (dx, dy) = (x - fx, y - fy);
        let (mut cx, mut cy) = (fx.floor() as i64, fy.floor() as i64);
        let (tx, ty) = (x.floor() as i64, y.floor() as i64);
        let (sx, sy) = ((tx - cx).signum(), (ty - cy).signum());
        // How far along the way, 0 to 1, the next column and the next row begin.
        let mut at_x = ((cx + (sx > 0) as i64) as f32 - fx) / dx;
        let mut at_y = ((cy + (sy > 0) as i64) as f32 - fy) / dy;
        // Bounded, for points far outside the board.
        let steps = ((tx - cx).abs() + (ty - cy).abs()).min(4 * (self.w + self.h) as i64);
        let mut painted: Vec<(u32, u8)> = Vec::new();
        let mut entered = 0.0;
        let mut more = false;
        let (carries, stayed) = (self.carries(&p), p.stayed);
        for _ in 0..=steps {
            let across = cx != tx && (cy == ty || at_x <= at_y);
            let left = if (cx, cy) == (tx, ty) {
                1.0
            } else if across {
                at_x
            } else {
                at_y
            };
            if let Some(i) = cell_at(cx as f32, cy as f32, self.w, self.h) {
                // A straight way crosses a square's diagonal at most once, so
                // the tiles where it enters and leaves are all it passes.
                let tile = |t: f32| {
                    let at = |from: f32, d: f32, to: f32, c: i64| {
                        (if t == 1.0 { to } else { from + d * t } - c as f32).clamp(0.0, 1.0)
                    };
                    self.grid.within((i % self.w, i / self.w), (at(fx, dx, x, cx), at(fy, dy, y, cy)))
                };
                let (first, last) = (tile(entered), tile(left));
                for t in [first, last].into_iter().take(1 + (first != last) as usize) {
                    let r = self.cells[t];
                    p.stayed &= r == p.region;
                    if carries || !self.takes(r, p.colour) {
                        continue;
                    }
                    if !self.at_once {
                        more |= p.hold(r);
                    } else if painted.last().is_none_or(|&(last, _)| last != r) {
                        painted.push((r, p.colour));
                    }
                }
            }
            entered = left;
            if across {
                cx += sx;
                at_x += 1.0 / dx.abs();
            } else {
                cy += sy;
                at_y += 1.0 / dy.abs();
            }
        }
        if carries {
            let under = self.region_at(x, y).filter(|&r| r != p.region && self.takes(r, p.colour));
            // The frame round the source appears with the first other region.
            more = stayed != p.stayed || p.held.first().copied() != under;
            p.held.clear();
            p.seen.clear();
            if let Some(r) = under {
                p.hold(r);
            }
        }
        self.press = Some(p);
        if painted.is_empty() { Act::None.or_redraw(more) } else { Act::Move(MapMove::Paint(painted)) }
    }

    /// What letting go at (x, y) does.
    fn release(&mut self, x: f32, y: f32) -> Act<MapMove> {
        let Some(p) = self.press.take() else { return Act::None };
        let home = self.region_at(x, y) == Some(p.region);
        if p.stayed && home && p.button == Button::Left {
            return self.click(p.region);
        }
        if self.carries(&p) {
            let act = match self.region_at(x, y) {
                Some(r) if r != p.region => self.set(r, p.colour),
                _ => Act::None,
            };
            return act.or_redraw(!p.stayed);
        }
        // Back where it began: the drag is called off.
        let off = home && !p.stayed;
        let list: Vec<(u32, u8)> = if off {
            Vec::new()
        } else {
            p.held.iter().filter(|&&r| self.takes(r, p.colour)).map(|&r| (r, p.colour)).collect()
        };
        match list[..] {
            [] => Act::None.or_redraw(!p.held.is_empty()),
            // The right button on one region is a click too.
            [(r, k)] if p.stayed => Act::Move(MapMove::Set(r, k)),
            _ => Act::Move(MapMove::Paint(list)),
        }
    }

    /// What a press and release on region `r` does: paint it with the chosen
    /// colour, or clear it if it has that colour or the eraser is chosen.
    fn click(&self, r: u32) -> Act<MapMove> {
        let chosen = self.tool as u8 + 1;
        let clear = self.tool >= self.c || self.col[r as usize] == chosen;
        self.set(r, if clear { 0 } else { chosen })
    }

    /// An arrow key with the cursor shown on tile `from`: to the first tile of
    /// another region that way, or to the board's edge where there is none.
    fn jump(&mut self, from: usize, code: u32) -> Act<MapMove> {
        let mut to = from;
        while let Some(next) = self.grid.beside(to, code) {
            to = next;
            if self.cells[to] != self.cells[from] {
                break;
            }
        }
        self.go(from, to)
    }

    fn go(&mut self, from: usize, to: usize) -> Act<MapMove> {
        if to == from {
            return Act::None;
        }
        self.cursor.go(to);
        Act::Redraw
    }

    fn key(&mut self, k: u32) -> Act<MapMove> {
        // W, A, S, D step one tile, so that every region can be reached.
        let step = match char::from_u32(k).map(|ch| ch.to_ascii_lowercase()) {
            Some('a') => Some(key::LEFT),
            Some('w') => Some(key::UP),
            Some('d') => Some(key::RIGHT),
            Some('s') => Some(key::DOWN),
            _ => None,
        };
        if let (Some(code), Some(i)) = (step, self.cursor.cell()) {
            return self.go(i, self.grid.beside(i, code).unwrap_or(i));
        }
        if let Some(code) = step {
            return if self.cursor.key(code) == Keyed::Moved { Act::Redraw } else { Act::None };
        }
        if let Some(i) = self.cursor.cell() {
            if (key::LEFT..=key::DOWN).contains(&k) {
                return self.jump(i, k);
            }
            if k == key::BACKSPACE {
                return self.set(self.cells[i], 0);
            }
        }
        // While hidden, Backspace only shows the cursor, as X does.
        match self.cursor.key(if k == key::BACKSPACE { 'x' as u32 } else { k }) {
            Keyed::Press(i, Button::Right) => self.set(self.cells[i], 0),
            Keyed::Press(i, _) => self.click(self.cells[i]),
            Keyed::Moved => Act::Redraw,
            Keyed::Nothing => {
                self.tool = match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
                    Some(0) => self.c,
                    Some(d) if d as usize <= self.c => d as usize - 1,
                    _ => return Act::None,
                };
                Act::Redraw
            }
        }
    }

    /// The box around the region under the cursor. It costs as much as the
    /// region is large.
    fn region_rect(&self) -> Option<[f32; 4]> {
        let at = self.cursor.cell()?;
        let region = self.cells[at];
        let mut seen = std::collections::HashSet::from([at]);
        let mut todo = vec![at];
        let (mut x0, mut y0, mut x1, mut y1) = (self.w, self.h, 0, 0);
        while let Some(i) = todo.pop() {
            let (x, y) = self.grid.square(i);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            for arrow in key::LEFT..=key::DOWN {
                if let Some(j) = self.grid.beside(i, arrow)
                    && self.cells[j] == region
                    && seen.insert(j)
                {
                    todo.push(j);
                }
            }
        }
        Some([x0 as f32, y0 as f32, x1 as f32, y1 as f32])
    }

    /// The border of the region under the cursor, inside it, in two colours so
    /// that one differs from its fill. Only the cells in view are looked at.
    fn outline(&self, region: u32, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s != 1 {
            return;
        }
        let width = c.tiny(v).map_or(0.16, |px| 3.0 / px);
        if self.grid.m == 2 {
            for y in y0..y1 {
                for i in self.grid.left(x0, y)..self.grid.left(x1, y) {
                    if self.cells[i] == region {
                        self.outline_half(i, width, t, c);
                    }
                }
            }
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if self.cells[i] != region {
                    continue;
                }
                let (fx, fy) = (x as f32, y as f32);
                let other = |j: usize| self.cells[j] != region;
                for (nth, colour) in [t.accent, t.cell].into_iter().enumerate() {
                    let d = width * [0.5, 1.375][nth];
                    let width = if nth == 0 { width } else { width * 0.75 };
                    if y == 0 || other(i - w) {
                        c.line(fx, fy + d, fx + 1.0, fy + d, width, colour);
                    }
                    if y + 1 == h || other(i + w) {
                        c.line(fx, fy + 1.0 - d, fx + 1.0, fy + 1.0 - d, width, colour);
                    }
                    if x == 0 || other(i - 1) {
                        c.line(fx + d, fy, fx + d, fy + 1.0, width, colour);
                    }
                    if x + 1 == w || other(i + 1) {
                        c.line(fx + 1.0 - d, fy, fx + 1.0 - d, fy + 1.0, width, colour);
                    }
                }
            }
        }
    }

    /// [`MapGame::outline`] for one half square of the region.
    fn outline_half(&self, i: usize, width: f32, t: &Theme, c: &mut Canvas) {
        let (corners, over) = self.grid.triangle(i);
        let border = over.map(|o| o.is_none_or(|o| self.cells[o] != self.cells[i]));
        let (mx, my) = middle(&corners);
        for (nth, colour) in [t.accent, t.cell].into_iter().enumerate() {
            let d = width * [0.5, 1.375][nth];
            let width = if nth == 0 { width } else { width * 0.75 };
            let inner = inset(&corners, d);
            for k in (0..3).filter(|&k| border[k]) {
                let (from, to) = (corners[k], corners[(k + 1) % 3]);
                // Into the tile, at right angles to the edge.
                let length = (to.0 - from.0).hypot(to.1 - from.1);
                let (nx, ny) = ((from.1 - to.1) / length, (to.0 - from.0) / length);
                let side = d * ((mx - from.0) * nx + (my - from.1) * ny).signum();
                // To where the next border's line is, else as far as the edge goes.
                let end = |corner: usize, next: usize| {
                    let (x, y) = corners[corner];
                    if border[next] { inner[corner] } else { (x + nx * side, y + ny * side) }
                };
                let (a, b) = (end(k, (k + 2) % 3), end((k + 1) % 3, (k + 1) % 3));
                c.line(a.0, a.1, b.0, b.1, width, colour);
            }
        }
    }

    /// The cursor's frame: round its square, or inside its half square.
    fn draw_cursor(&self, v: &View, t: &Theme, c: &mut Canvas) {
        if self.grid.m == 1 {
            return self.cursor.draw(v, t, c);
        }
        let Some(i) = self.cursor.cell() else { return };
        let (x, y) = self.grid.square(i);
        let (x, y) = (x as f32, y as f32);
        if c.tiny(v).is_some() {
            return frame(v, t, c, (x, y), 1.0);
        }
        if x > v.x1 || y > v.y1 || x + 1.0 < v.x0 || y + 1.0 < v.y0 {
            return;
        }
        let (corners, _) = self.grid.triangle(i);
        for (by, width, colour) in [(0.04, 0.07, t.accent), (0.105, 0.035, t.cell)] {
            let p = inset(&corners, by);
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                c.line(a.0, a.1, b.0, b.1, width, colour);
            }
        }
    }

    /// Colour one region, keeping the counts; returns the colour it had.
    fn recolour(&mut self, r: u32, k: u8) -> u8 {
        let old = self.col[r as usize];
        for &nb in self.adj.of(r as usize) {
            let other = self.col[nb as usize];
            if other != 0 {
                if other == old {
                    self.conflicts -= 1;
                }
                if other == k {
                    self.conflicts += 1;
                }
            }
        }
        self.blank = self.blank + (k == 0) as usize - (old == 0) as usize;
        self.col[r as usize] = k;
        old
    }

    /// [`MapGame::recolour`], noting what the region had, to fade from.
    fn change(&mut self, r: u32, k: u8) -> u8 {
        let old = self.recolour(r, k);
        if self.had[r as usize] == KEPT {
            self.had[r as usize] = old;
            self.faded.push(r);
        }
        old
    }

    /// The colour a region is shown in, with `left` of its last change of
    /// colour still to go. One a drag holds is shown part way to what it gets.
    fn fill(&self, region: u32, t: &Theme, left: f32) -> u32 {
        let own = |k: u8| match k {
            0 => t.cell,
            k => colour_of(k as usize - 1),
        };
        let now = self.col[region as usize];
        if let Some(p) = &self.press
            && p.seen.contains(&region)
        {
            return match p.colour {
                0 if now == 0 => t.cell,
                0 => tint(own(now), t.cell, 1, 3),
                k => tint(own(k), t.cell, 1, 2),
            };
        }
        if left > 0.0 && self.had[region as usize] != KEPT {
            let old = self.had[region as usize];
            // In sixteenths, so that few colours are made.
            let part = (left * 16.0).round().min(16.0) as u32;
            return match now {
                0 => tint(own(old), t.cell, part, 16),
                k => tint(own(k), own(old), 16 - part, 16),
            };
        }
        own(now)
    }

    /// Stripes over the regions a drag holds: what they show is not yet set.
    fn stripes(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let Some(p) = self.press.as_ref().filter(|p| !p.held.is_empty()) else { return };
        let (x0, y0, x1, y1, _) = v.cells(self.w, self.h);
        let colour = match p.colour {
            0 => t.cell,
            k => colour_of(k as usize - 1),
        };
        for y in y0..y1 {
            for i in self.grid.left(x0, y)..self.grid.left(x1, y) {
                if !p.seen.contains(&self.cells[i]) {
                    continue;
                }
                let (x, _) = self.grid.square(i);
                let (x, y) = (x as f32, y as f32);
                if self.grid.m == 1 {
                    c.line(x + 0.14, y + 0.86, x + 0.86, y + 0.14, 0.2, colour);
                } else {
                    let (mx, my) = middle(&self.grid.triangle(i).0);
                    c.line(mx - 0.1, my + 0.1, mx + 0.1, my - 0.1, 0.12, colour);
                }
            }
        }
    }
}

impl Rules for MapGame {
    type Move = MapMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.region_rect()
    }

    fn input(&mut self, input: &Input) -> Act<MapMove> {
        match *input {
            Input::Key(NEW_DRAGS) => {
                self.at_once = false;
                Act::None.or_redraw(!std::mem::replace(&mut self.marked, true))
            }
            Input::Key(OLD_DRAGS) => {
                self.at_once = true;
                self.target_only = false;
                Act::None
            }
            Input::Key(NEW_TARGET) => {
                self.target_only = true;
                Act::None.or_redraw(!std::mem::replace(&mut self.target_marked, true))
            }
            Input::Down { x, y, button } => {
                self.press = None;
                let hidden = self.cursor.pointer(self.grid.tile_at(x, y));
                let Some(r) = self.region_at(x, y) else { return Act::None.or_redraw(hidden) };
                if button == Button::Middle {
                    return Act::None.or_redraw(hidden);
                }
                let left = button == Button::Left;
                let colour = if left { self.col[r as usize] } else { 0 };
                let mut p = Press {
                    button,
                    region: r,
                    colour,
                    last: (x, y),
                    stayed: true,
                    held: Vec::new(),
                    seen: HashSet::new(),
                };
                // The left button waits to see whether this is a click or a
                // drag. The right one clears: at release, or in an old journal
                // at once.
                let act = if left {
                    Act::None
                } else if self.at_once {
                    self.set(r, 0)
                } else {
                    Act::None.or_redraw(self.takes(r, 0) && p.hold(r))
                };
                self.press = Some(p);
                act.or_redraw(hidden)
            }
            Input::Drag { x, y, button } if self.press.as_ref().is_some_and(|p| p.button == button) => {
                self.drag_to(x, y)
            }
            Input::Up { x, y, .. } if !self.at_once => self.release(x, y),
            Input::Up { x, y, .. } => match self.press.take() {
                Some(p) if p.stayed && p.button == Button::Left && self.region_at(x, y) == Some(p.region) => {
                    self.click(p.region)
                }
                _ => Act::None,
            },
            Input::Key(k) => self.key(k),
            _ => Act::None,
        }
    }

    fn label(&self, mv: &MapMove) -> Option<String> {
        match mv {
            MapMove::Set(r, k) => {
                // The region is named by its first square.
                let i = *self.rep.get(*r as usize)? as usize / self.grid.m;
                let at = format!("r{}c{}", i / self.w + 1, i % self.w + 1);
                Some(match k {
                    0 => format!("{at} cleared"),
                    _ => format!("{at} colour {k}"),
                })
            }
            MapMove::Paint(list) if list.iter().all(|&(_, k)| k == 0) => {
                Some(format!("{} regions cleared", list.len()))
            }
            MapMove::Paint(list) => Some(format!("{} regions painted", list.len())),
            MapMove::All(_) => None,
        }
    }

    fn apply(&mut self, mv: MapMove) -> MapMove {
        for r in self.faded.drain(..) {
            self.had[r as usize] = KEPT;
        }
        match mv {
            MapMove::Set(r, k) => MapMove::Set(r, self.change(r, k)),
            MapMove::Paint(list) => {
                let mut old: Vec<(u32, u8)> = list.into_iter().map(|(r, k)| (r, self.change(r, k))).collect();
                old.reverse();
                MapMove::Paint(old)
            }
            MapMove::All(new) => {
                let old = std::mem::replace(&mut self.col, new);
                self.recount();
                MapMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.blank == 0 && self.conflicts == 0
    }

    fn solve_move(&self) -> MapMove {
        MapMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<MapMove>> {
        crate::game::cell_steps(&self.col, |i, _| self.sol[i], |i, v| MapMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let n = self.col.len();
        let mut s = format!("{} of {} regions coloured", n - self.blank, n);
        if self.conflicts > 0 {
            s.push_str(&format!(", {} clashing border{}", self.conflicts, if self.conflicts == 1 { "" } else { "s" }));
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> =
            (0..self.c).map(|k| Tool { label: (k + 1).to_string(), color: Some(colour_of(k)) }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.c);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 0.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.faded.is_empty() { 0 } else { FADE_MS }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

impl MapGame {
    /// The board with `left` of the last change of colour still to go.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        // Fills: one rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let row = &self.cells[self.grid.left(0, y)..self.grid.left(w, y)];
            let shade = |x: usize| self.fill(row[x * self.grid.m], t, left);
            let mut x = x0;
            while x < x1 {
                let colour = shade(x);
                let start = x;
                x += s;
                while x < x1 && shade(x) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if self.grid.m == 2 && s == 1 && v.scale >= 4.0 {
            // The squares have their left half's colour so far; the right one
            // goes over it, so that nothing else shows through the cut.
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = self.grid.left(x, y);
                    if self.cells[i] == self.cells[i + 1] {
                        continue;
                    }
                    let colour = self.fill(self.cells[i + 1], t, left);
                    if colour != self.fill(self.cells[i], t, left) {
                        let ([p, q, r], _) = self.grid.triangle(i + 1);
                        c.tri(p, q, r, colour);
                    }
                }
            }
        }
        if s == 1 && v.scale >= 4.0 {
            self.stripes(v, t, c);
            // Borders, merged into runs. kind 1: plain, 2: two equal colours meet.
            let kind = |a: u32, b: u32| -> u8 {
                if a == b {
                    0
                } else if self.col[a as usize] != 0 && self.col[a as usize] == self.col[b as usize] {
                    2
                } else {
                    1
                }
            };
            let style = |k: u8| if k == 2 { (0.22, t.err) } else { (0.06, t.grid_bold) };
            let at = |a: usize, b: usize| kind(self.cells[a], self.cells[b]);
            let level = |x: usize, y: usize| at(self.grid.bottom(x, y - 1), self.grid.top(x, y));
            let upright = |x: usize, y: usize| at(self.grid.right(x - 1, y), self.grid.left(x, y));
            if self.grid.m == 2 {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = self.grid.left(x, y);
                        let k = at(i, i + 1);
                        if k != 0 {
                            let (width, colour) = style(k);
                            let ([_, (ax, ay), (bx, by)], _) = self.grid.triangle(i);
                            // At the board's edge its square end would stick out of the frame.
                            let trim = |px: f32, py: f32, to: (f32, f32)| {
                                let edge = px == 0.0 || py == 0.0 || px == w as f32 || py == h as f32;
                                let d = if edge { width * 0.5 * std::f32::consts::FRAC_1_SQRT_2 } else { 0.0 };
                                (px + (to.0 - px) * d, py + (to.1 - py) * d)
                            };
                            let (a, b) = (trim(ax, ay, (bx, by)), trim(bx, by, (ax, ay)));
                            c.line(a.0, a.1, b.0, b.1, width, colour);
                        }
                    }
                }
            }
            for y in y0.max(1)..y1 {
                let mut x = x0;
                while x < x1 {
                    let k = level(x, y);
                    let start = x;
                    x += 1;
                    while x < x1 && level(x, y) == k {
                        x += 1;
                    }
                    if k != 0 {
                        let (width, colour) = style(k);
                        c.line(start as f32, y as f32, x as f32, y as f32, width, colour);
                    }
                }
            }
            for x in x0.max(1)..x1 {
                let mut y = y0;
                while y < y1 {
                    let k = upright(x, y);
                    let start = y;
                    y += 1;
                    while y < y1 && upright(x, y) == k {
                        y += 1;
                    }
                    if k != 0 {
                        let (width, colour) = style(k);
                        c.line(x as f32, start as f32, x as f32, y as f32, width, colour);
                    }
                }
            }
        }
        if s == 1 && v.scale >= 10.0 {
            // Numbers, in the tile that also holds a given region's dot.
            let shown = c.shown.max(v.scale);
            for y in y0..y1 {
                for i in self.grid.left(x0, y)..self.grid.left(x1, y) {
                    let r = self.cells[i] as usize;
                    if self.rep[r] != i as u32 {
                        continue;
                    }
                    let (x, _) = self.grid.square(i);
                    let (fx, fy) = (x as f32, y as f32);
                    // In a lone half square everything is smaller.
                    let half = self.grid.m == 2 && self.cells[i ^ 1] != self.cells[i];
                    let size = if half { HALF_NUMBER } else { 0.62 };
                    let numbered = self.c > NUMBERED_ABOVE && shown * size >= NUMBER_PIXELS * 0.62;
                    let number = if numbered { self.col[r] } else { 0 };
                    let ((mx, my), (px, py), small) = if half {
                        let (corners, _) = self.grid.triangle(i);
                        (middle(&corners), inset(&corners, 0.1)[0], 0.06)
                    } else {
                        // Out of the number's way, in the corner.
                        ((fx + 0.5, fy + 0.5), (fx + 0.16, fy + 0.16), 0.1)
                    };
                    if number != 0 {
                        c.num(mx, if half { my } else { fy + 0.55 }, size, GIVEN_DOT, number as u64);
                    }
                    if self.clue[r] {
                        let (x, y, radius) = if number != 0 { (px, py, small) } else { (mx, my, 0.15) };
                        c.disc(x, y, radius, GIVEN_DOT);
                    }
                }
            }
        }
        c.frame(t, w, h);
        // The region a drag takes its colour from, once it has left it.
        if let Some(p) = self.press.as_ref().filter(|p| !p.stayed && self.carries(p)) {
            self.outline(p.region, v, t, c);
        }
        if let Some(at) = self.cursor.cell() {
            self.outline(self.cells[at], v, t, c);
        }
        self.draw_cursor(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PALETTE, Play, Saved};

    fn make(w: usize, h: usize, n: usize, c: usize, seed: u64) -> (Adj, Vec<u8>, Vec<bool>, usize) {
        let mut rng = Rng::new(seed);
        let grid = Lattice { w, h, m: 1 };
        let cells = grow(&grid, n, &mut rng);
        let (cells, sol) = colour(&grid, cells, n, c, &mut rng);
        let adj = Adj::build(&grid, &cells, sol.len());
        let clue = clues(&adj, &sol, c, &mut rng);
        (adj, sol, clue, n)
    }

    #[test]
    fn region_count_is_shown_as_capped_and_no_board_changes() {
        // FNV-1a of boards made before the cap was part of normalizing.
        let before: [(&str, u64); 4] = [
            ("w=10,h=10,n=500", 0x1eed74ab8a802229),
            ("w=10,h=10,n=30", 0xd737f11d529c0e2d),
            ("w=5,h=5", 0x2e295a42de69c33b),
            ("w=12,h=9,n=999,c=3,m=2", 0x7ea8eaea103def2f),
        ];
        for (params, want) in before {
            let desc = crate::generate("map", params, "cap").unwrap();
            let got = desc.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            assert_eq!(got, want, "{params}");
            let shown = crate::normalize("map", params).unwrap();
            assert_eq!(crate::normalize("map", &shown).unwrap(), shown);
        }
        let n = |p: &str| crate::normalize("map", p).unwrap();
        assert_eq!(n("w=10,h=10,n=500"), "w=10,h=10,n=50,c=4,m=1");
        assert_eq!(n("w=5,h=5"), "w=5,h=5,n=12,c=4,m=1");
        assert_eq!(n("w=10,h=10,n=30"), "w=10,h=10,n=30,c=4,m=1");
    }

    #[test]
    fn a_save_with_an_uncapped_region_count_resumes() {
        // As saved before the cap was part of normalizing: the parameters and the mark name n=500.
        let params = "w=10,h=10,n=500,c=4,m=1";
        let desc = crate::generate("map", params, "cap").unwrap();
        let play = Play::new("map", params, "cap", &desc).unwrap();
        let save = play.save();
        let saved = Saved::parse(&save).unwrap();
        assert_eq!(saved.params, params);
        saved.resume(&desc).unwrap();
    }

    #[test]
    fn colourings_are_proper_and_clues_decide_them() {
        for c in (3..=12).chain([13, 33, 64]) {
            for seed in 0..6 {
                let (adj, sol, clue, asked) = make(40, 30, 150, c, seed * 31 + c as u64);
                assert!(sol.len() <= asked && sol.len() > asked / 2, "{} regions of {asked} left", sol.len());
                for r in 0..sol.len() {
                    assert!(sol[r] >= 1 && sol[r] as usize <= c);
                    for &nb in adj.of(r) {
                        assert_ne!(sol[r], sol[nb as usize], "neighbours share a colour (c={c})");
                    }
                }
                let given = clue.iter().filter(|g| **g).count();
                if c <= 4 {
                    assert!(deducible(&adj, &sol, &clue, c));
                    assert!(given * 2 < sol.len(), "{given} of {} regions given (c={c})", sol.len());
                } else {
                    assert!(given * 100 <= sol.len() * GIVEN_PERCENT);
                }
                if seed == 0 {
                    println!("c={c}: {} regions, {given} given", sol.len());
                }
            }
        }
    }

    #[test]
    fn maps_have_the_regions_asked_for() {
        let sizes = [(2, 2), (3, 2), (2, 9), (7, 5), (20, 15), (30, 20), (64, 41)];
        for (w, h) in sizes {
            for n in [2, 3, w * h / 10, w * h / 5, w * h / 2] {
                let n = n.clamp(2, w * h / 2);
                for c in [3, 4, 5, 6, 64] {
                    for (m, seed) in (0..16).map(|i| (1 + i / 8, i % 8)) {
                        let params = format!("w={w},h={h},n={n},c={c},m={m}");
                        let game = parse(&crate::generate("map", &params, &seed.to_string()).unwrap()).unwrap();
                        assert_eq!(game.sol.len(), n, "{params} seed {seed}");
                        for r in 0..n {
                            assert!(game.adj.of(r).iter().all(|&o| game.sol[o as usize] != game.sol[r]), "{params}");
                        }
                        // Every region is in one piece.
                        let mut left: Vec<bool> = vec![true; game.cells.len()];
                        let mut pieces = 0;
                        for start in 0..left.len() {
                            if !std::mem::take(&mut left[start]) {
                                continue;
                            }
                            pieces += 1;
                            let mut stack = vec![start];
                            while let Some(t) = stack.pop() {
                                for o in game.grid.around(t).into_iter().flatten() {
                                    if game.cells[o] == game.cells[start] && std::mem::take(&mut left[o]) {
                                        stack.push(o);
                                    }
                                }
                            }
                        }
                        assert_eq!(pieces, n, "{params} seed {seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_map_of_64_colours_is_won_by_replaying_it() {
        let desc = crate::generate("map", "w=60,h=40,n=300,c=64", "seed").unwrap();
        let mut play = Play::new("map", "w=60,h=40,n=300,c=64", "seed", &desc).unwrap();
        let mut reader = Reader::new(&desc);
        for _ in 0..3 {
            reader.range(0, 100).unwrap();
        }
        let n = reader.range(1, 2400).unwrap();
        // The solution and the given marks are the last byte of each region.
        let sol = &desc[desc.len() - n..];
        let mut cells = Vec::new();
        while cells.len() < 2400 {
            let id = reader.range(0, n - 1).unwrap();
            let run = reader.range(1, 2400).unwrap();
            cells.resize(cells.len() + run, id);
        }
        assert!(sol.iter().any(|s| s & 0x7F > 32), "no high colour in use");
        let tools = play.game().tools();
        assert_eq!(tools.len(), 65);
        // Each region: choose its colour with the tool, then click one of its cells.
        for (r, &s) in sol.iter().enumerate() {
            if s & 0x80 != 0 {
                continue;
            }
            let i = cells.iter().position(|&id| id == r).unwrap();
            let (x, y) = ((i % 60) as f32 + 0.5, (i / 60) as f32 + 0.5);
            play.set_tool(s as usize - 1);
            play.input(&Input::Down { x, y, button: Button::Left });
            play.input(&Input::Up { x, y, button: Button::Left });
        }
        assert!(play.game().solved());
        let saved = play.save();
        assert!(Saved::parse(&saved).unwrap().resume(&desc).unwrap().game().solved());
        // With numbers when zoomed in, without them when not.
        let texts = |scale: f32| {
            let mut c = Canvas::default();
            play.game().draw(&View { x0: 0.0, y0: 0.0, x1: 60.0, y1: 40.0, scale }, &Theme::LIGHT, &mut c);
            c.text.len()
        };
        assert!(texts(20.0) >= n);
        assert_eq!(texts(8.0), 0);
    }

    /// FNV-1a, to compare long outputs with what they were.
    fn hash(bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes.into_iter().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3))
    }

    /// Boards, pictures and saves of maps with square borders are what they
    /// were before borders could be diagonal (values taken then).
    #[test]
    fn square_maps_are_what_they_were() {
        const WERE: [(&str, [u64; 3]); 4] = [
            ("", [14987902855245725401, 11672313181926378367, 9451385184279869376]),
            ("w=20,h=15,n=30,c=4", [5287363852922757136, 342709975979765357, 4961464530580559366]),
            ("w=47,h=31,n=300,c=20", [13356721518801962588, 10632107582016509337, 11519575853479635864]),
            ("w=200,h=140,n=4000,c=6", [10085417928328310440, 8077391406413962295, 2874706343004718632]),
        ];
        for (params, were) in WERE {
            let desc = crate::generate("map", params, "golden").unwrap();
            let mut play = Play::new("map", params, "golden", &desc).unwrap();
            // The values are of then; the strokes replay as they did.
            play.as_before_release_drags();
            let (w, h) = play.game().size();
            let mut rng = Rng::new(1);
            for k in 0..300 {
                let (x, y) = (rng.below(w as usize * 64) as f32 / 64.0, rng.below(h as usize * 64) as f32 / 64.0);
                let button = if k % 7 == 0 { Button::Right } else { Button::Left };
                play.set_tool(k % 3);
                play.input(&Input::Down { x, y, button });
                if k % 3 == 0 {
                    let x = rng.below(w as usize * 64) as f32 / 64.0;
                    play.input(&Input::Drag { x, y, button });
                }
                play.input(&Input::Up { x, y, button });
                if k % 5 == 0 {
                    for code in [key::DOWN, key::RIGHT, key::DOWN, 'd' as u32, key::UP, 's' as u32, key::ENTER] {
                        play.input(&Input::Key(code));
                    }
                }
            }
            let mut pictures = Vec::new();
            for scale in [0.7, 3.0, 8.0, 30.0] {
                for theme in [&Theme::LIGHT, &Theme::DARK] {
                    let mut c = Canvas::default();
                    play.input(&Input::Key('d' as u32));
                    play.game().draw(&View { x0: 1.5, y0: 0.0, x1: w, y1: h, scale }, theme, &mut c);
                    pictures.extend(c.cmds.iter().flat_map(|v| v.to_bits().to_le_bytes()));
                    pictures.extend(c.text);
                }
            }
            // A save names its parameters, which did not end in ",m=1" then.
            let save = play.save();
            let at = save.windows(4).position(|s| s == b",m=1").unwrap();
            let length = save.windows(3).position(|s| s == b"map").unwrap() + 3;
            let mut old = save.clone();
            old.drain(at..at + 4);
            old[length] -= 4;
            let sum = old[5..].iter().fold(0x811C_9DC5_u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
            old[1..5].copy_from_slice(&sum.to_le_bytes());
            assert_eq!([hash(desc.clone()), hash(pictures), hash(old.clone())], were, "{params}");
            assert_eq!(Saved::parse(&old).unwrap().resume(&desc).unwrap().save(), save);
        }
    }

    /// Square maps that the colouring merged no regions of are what they were
    /// before merged maps got their regions back (values taken then).
    #[test]
    fn square_maps_without_merges_are_what_they_were() {
        const WERE: [(&str, &str, u64); 11] = [
            ("w=2,h=2,n=2,c=3", "0", 0x7490a9d5450686da),
            ("w=13,h=9,n=20,c=3", "7", 0xa44fc9693f765612),
            ("w=20,h=15,n=30,c=4", "0", 0x487582f2e5444fdb),
            ("w=20,h=15,n=30,c=4", "1", 0xb1f67abbad72471b),
            ("w=30,h=20,n=300,c=6", "0", 0x8931fa38ce7e5dbc),
            ("w=30,h=20,n=300,c=6", "1", 0xfebe4d20d9de877d),
            ("w=47,h=31,n=200,c=4", "2", 0x9f02cec8b9159d96),
            ("w=47,h=31,n=200,c=4", "6", 0xd9fa713633f264f3),
            ("w=200,h=140,n=4000,c=6", "0", 0x966e0edc389aa648),
            ("w=200,h=140,n=4000,c=6", "1", 0x95ed86c3fc0d842f),
            ("w=2,h=2,n=2,c=3", "1", 0x7490a7d545068374),
        ];
        for (params, seed, were) in WERE {
            assert_eq!(hash(crate::generate("map", params, seed).unwrap()), were, "{params} {seed}");
        }
    }

    /// A generated map and its parts, as `load` reads them.
    fn half_squares(params: &str, seed: &str) -> (Vec<u8>, MapGame) {
        let desc = crate::generate("map", params, seed).unwrap();
        let game = parse(&desc).unwrap();
        assert_eq!(game.grid.m, 2);
        (desc, game)
    }

    /// The tiles at each edge, an edge being its two corners: from the corners
    /// alone, whatever the numbering of the tiles.
    fn edges(grid: &Lattice) -> std::collections::BTreeMap<[(i32, i32); 2], Vec<usize>> {
        let mut edges = std::collections::BTreeMap::new();
        for t in 0..grid.tiles() {
            let corners = grid.triangle(t).0.map(|(x, y)| (x as i32, y as i32));
            for k in 0..3 {
                let mut edge = [corners[k], corners[(k + 1) % 3]];
                edge.sort();
                edges.entry(edge).or_insert_with(Vec::new).push(t);
            }
        }
        edges
    }

    #[test]
    fn half_squares_have_the_neighbours_their_edges_give() {
        for (w, h) in [(2, 2), (5, 4), (4, 5)] {
            let grid = Lattice { w, h, m: 2 };
            let edges = edges(&grid);
            assert!(edges.values().all(|tiles| tiles.len() <= 2));
            assert_eq!(edges.len(), w * (h + 1) + h * (w + 1) + w * h);
            for t in 0..grid.tiles() {
                let (corners, over) = grid.triangle(t);
                for k in 0..3 {
                    let mut edge = [corners[k], corners[(k + 1) % 3]].map(|(x, y)| (x as i32, y as i32));
                    edge.sort();
                    assert_eq!(edges[&edge].iter().copied().find(|&o| o != t), over[k], "tile {t}, edge {k}");
                }
            }
        }
    }

    #[test]
    fn regions_of_half_squares_are_whole_and_neighbours_by_edges() {
        for (params, seed) in [
            ("w=30,h=20,n=60,c=4,m=2", "a"),
            ("w=30,h=20,n=60,c=3,m=2", "b"),
            ("w=31,h=21,n=300,c=3,m=2", "c"),
            ("w=20,h=33,n=330,c=7,m=2", "d"),
            ("w=2,h=2,n=2,c=4,m=2", "e"),
        ] {
            let (_, game) = half_squares(params, seed);
            let n = game.sol.len();
            let mut parent: Vec<u32> = (0..game.cells.len() as u32).collect();
            let mut near = vec![std::collections::BTreeSet::new(); n];
            let (mut slanting, mut borders) = (0, 0);
            for (edge, tiles) in edges(&game.grid) {
                let [a, b] = tiles[..] else { continue };
                let (p, q) = (game.cells[a], game.cells[b]);
                if p == q {
                    let (a, b) = (find(&mut parent, a as u32), find(&mut parent, b as u32));
                    parent[a as usize] = b;
                } else {
                    near[p as usize].insert(q);
                    near[q as usize].insert(p);
                    borders += 1;
                    slanting += (edge[0].0 != edge[1].0 && edge[0].1 != edge[1].1) as usize;
                }
            }
            let pieces = (0..parent.len() as u32).filter(|&t| find(&mut parent, t) == t).count();
            assert_eq!(pieces, n, "{params}: a region is in several pieces");
            for (r, near) in near.iter().enumerate() {
                let mut listed = game.adj.of(r).to_vec();
                listed.sort();
                assert!(listed.iter().eq(near), "{params}: the neighbours of region {r}");
                assert!(near.iter().all(|&o| game.sol[o as usize] != game.sol[r]));
            }
            if n > 2 {
                assert!(slanting * 5 > borders, "{params}: {slanting} of {borders} border edges are diagonal");
            }
            if game.c <= 4 {
                assert!(deducible(&game.adj, &game.sol, &game.clue, game.c));
            }
        }
    }

    #[test]
    fn a_point_is_in_the_half_square_round_it() {
        let grid = Lattice { w: 7, h: 6, m: 2 };
        for t in 0..grid.tiles() {
            let (corners, _) = grid.triangle(t);
            // Near each corner, near the middle of each side, and the middle.
            let mut inside = vec![middle(&corners)];
            for p in inset(&corners, 0.01) {
                inside.push(p);
            }
            for k in 0..3 {
                let p = inset(&corners, 0.01);
                inside.push(((p[k].0 + p[(k + 1) % 3].0) / 2.0, (p[k].1 + p[(k + 1) % 3].1) / 2.0));
            }
            for (x, y) in inside {
                assert_eq!(grid.tile_at(x, y), Some(t), "({x}, {y})");
            }
        }
        assert_eq!((grid.tile_at(-0.1, 1.0), grid.tile_at(7.0, 1.0)), (None, None));
    }

    /// What is seen at the middle of each tile, by painting the fills in order.
    fn seen(game: &MapGame) -> Vec<u32> {
        let mut c = Canvas::default();
        let (w, h) = game.size();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 20.0 }, &Theme::LIGHT, &mut c);
        let mut seen = vec![0; game.grid.tiles()];
        let mut i = 0;
        while i < c.cmds.len() {
            let a = &c.cmds[i..];
            if a[0] == 1.0 {
                for y in a[2] as usize..(a[2] + a[4]) as usize {
                    for x in a[1] as usize..(a[1] + a[3]) as usize {
                        seen[game.grid.left(x, y)] = a[5] as u32;
                        seen[game.grid.right(x, y)] = a[5] as u32;
                    }
                }
            } else if a[0] == 6.0 {
                let third = |k: usize| (a[k] + a[k + 2] + a[k + 4]) / 3.0;
                seen[game.grid.tile_at(third(1), third(2)).unwrap()] = a[7] as u32;
            }
            i += [0, 6, 7, 5, 7, 6, 8][a[0] as usize];
        }
        seen
    }

    #[test]
    fn half_squares_are_drawn_in_their_regions_colours() {
        let (_, mut game) = half_squares("w=20,h=15,n=60,c=5,m=2", "draw");
        for _ in 0..2 {
            let want: Vec<u32> = game.cells.iter().map(|&r| game.fill(r, &Theme::LIGHT, 0.0)).collect();
            assert!(seen(&game) == want);
            game.apply(game.solve_move());
        }
        assert!(game.solved());
    }

    #[test]
    fn a_drag_paints_what_lies_on_its_way_over_half_squares() {
        let (_, mut game) = half_squares("w=20,h=15,n=150,c=5,m=2", "drag");
        let mut rng = Rng::new(5);
        for _ in 0..300 {
            let mut point = || (rng.below(2000) as f32 / 100.0 + 0.003, rng.below(1500) as f32 / 100.0 + 0.001);
            let ((ax, ay), (bx, by)) = (point(), point());
            let region = game.region_at(ax, ay).unwrap();
            let (button, last) = (Button::Right, (ax, ay));
            let (held, seen) = (Vec::new(), HashSet::new());
            game.press = Some(Press { button, region, colour: 9, last, stayed: true, held, seen });
            game.drag_to(bx, by);
            let painted = game.press.take().unwrap().held;
            // A close look along the way may miss a corner just touched, so
            // what it finds must be among the painted, in order, and what is
            // painted besides must be next to the way.
            let mut left = painted.iter();
            let mut last = u32::MAX;
            let mut found = Vec::new();
            for k in 0..=2000 {
                let f = k as f32 / 2000.0;
                let r = game.region_at(ax + (bx - ax) * f, ay + (by - ay) * f).unwrap();
                if r != last && !game.clue[r as usize] && !found.contains(&r) {
                    found.push(r);
                    assert!(left.any(|&p| p == r), "({ax}, {ay}) to ({bx}, {by}) misses region {r}");
                    last = r;
                }
            }
            for &r in &painted {
                let near = (0..=2000).any(|k| {
                    let f = k as f32 / 2000.0;
                    let (x, y) = (ax + (bx - ax) * f, ay + (by - ay) * f);
                    [(0.0, 0.0), (0.02, 0.0), (-0.02, 0.0), (0.0, 0.02), (0.0, -0.02)]
                        .iter()
                        .any(|(dx, dy)| game.region_at(x + dx, y + dy) == Some(r))
                });
                assert!(near, "({ax}, {ay}) to ({bx}, {by}) paints region {r} beside it");
            }
        }
    }

    #[test]
    fn a_map_of_half_squares_is_won_by_clicks_or_keys_and_replayed() {
        let params = "w=12,h=9,n=40,c=4,m=2";
        let (desc, game) = half_squares(params, "win");
        for keys in [false, true] {
            let mut play = Play::new("map", params, "win", &desc).unwrap();
            let start = play.save();
            let key = |play: &mut Play, k: char| play.input(&Input::Key(k as u32));
            if keys {
                assert!(key(&mut play, 'd'));
            }
            let mut at = 0;
            for r in (0..game.sol.len()).filter(|&r| !game.clue[r]) {
                // Any tile of the region will do; take the last.
                let t = game.cells.iter().rposition(|&id| id as usize == r).unwrap();
                if keys {
                    while game.grid.square(at).1 != game.grid.square(t).1 {
                        let (code, letter) = if at < t { (key::DOWN, 's') } else { (key::UP, 'w') };
                        assert!(key(&mut play, letter));
                        at = game.grid.beside(at, code).unwrap();
                    }
                    while at != t {
                        assert!(key(&mut play, if at < t { 'd' } else { 'a' }));
                        at = if at < t { at + 1 } else { at - 1 };
                    }
                    key(&mut play, (b'0' + game.sol[r]) as char);
                    assert!(play.input(&Input::Key(key::ENTER)));
                } else {
                    assert!(!play.game().solved());
                    let (x, y) = middle(&game.grid.triangle(t).0);
                    play.set_tool(game.sol[r] as usize - 1);
                    play.input(&Input::Down { x, y, button: Button::Left });
                    play.input(&Input::Up { x, y, button: Button::Left });
                }
            }
            assert!(play.game().solved());
            let save = play.save();
            assert!(save != start);
            let back = Saved::parse(&save).unwrap().resume(&desc).unwrap();
            assert!(back.game().solved());
            assert_eq!(back.save(), save);
        }
    }

    /// An arrow pressed until it does nothing ends at the edge it points to.
    #[test]
    fn arrows_lead_over_half_squares_to_every_edge() {
        let (_, mut game) = half_squares("w=12,h=9,n=40,c=4,m=2", "keys");
        game.key(key::UP);
        type There = fn(usize, usize) -> bool;
        let ends: [(u32, There); 4] = [
            (key::DOWN, |_, y| y == 8),
            (key::RIGHT, |x, _| x == 11),
            (key::UP, |_, y| y == 0),
            (key::LEFT, |x, _| x == 0),
        ];
        for (code, there) in ends {
            let mut from = game.cursor.cell().unwrap();
            while let Act::Redraw = game.key(code) {
                let to = game.cursor.cell().unwrap();
                assert!(game.cells[to] != game.cells[from] || game.grid.beside(to, code).is_none());
                from = to;
            }
            let (x, y) = game.grid.square(from);
            assert!(there(x, y), "arrow {code} stopped at ({x}, {y})");
        }
    }

    #[test]
    fn a_frame_of_half_squares_costs_what_is_in_view() {
        let cost = |params: &str| {
            let game = half_squares(params, "view").1;
            let mut c = Canvas::default();
            game.draw(&View { x0: 10.0, y0: 10.0, x1: 50.0, y1: 40.0, scale: 20.0 }, &Theme::LIGHT, &mut c);
            c.cmds.len()
        };
        let (small, large) = (cost("w=60,h=50,n=430,c=6,m=2"), cost("w=1000,h=700,n=100000,c=6,m=2"));
        assert!(large < 2 * small, "{small} numbers on a small board, {large} on a large one");
    }

    /// `cargo test --release -p efpc-core --lib map::tests::frame_times -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn frame_times() {
        for m in [1, 2] {
            let desc = crate::generate("map", &format!("w=1000,h=700,n=100000,c=8,m={m}"), "time").unwrap();
            let mut game = parse(&desc).unwrap();
            game.apply(game.solve_move());
            for scale in [1.5, 2.0, 4.0, 10.0, 30.0] {
                let mut c = Canvas::default();
                let view = View { x0: 0.0, y0: 0.0, x1: 1920.0 / scale, y1: 1080.0 / scale, scale };
                let start = std::time::Instant::now();
                for _ in 0..20 {
                    c.clear();
                    game.draw(&view, &Theme::LIGHT, &mut c);
                }
                println!("m={m}, {scale} px a cell: {:.2?} a frame, {} numbers", start.elapsed() / 20, c.cmds.len());
                game.change(game.cells[0], 0);
                let start = std::time::Instant::now();
                for _ in 0..20 {
                    c.clear();
                    game.draw_anim(&view, &Theme::LIGHT, &mut c, 0.5);
                }
                println!("    fading: {:.2?} a frame", start.elapsed() / 20);
            }
        }
    }

    #[test]
    fn pruned_clues_are_all_needed() {
        let (adj, sol, mut clue, _) = make(30, 20, 60, 4, 7);
        for r in 0..clue.len() {
            if clue[r] {
                clue[r] = false;
                assert!(!deducible(&adj, &sol, &clue, 4), "clue {r} was not needed");
                clue[r] = true;
            }
        }
    }

    #[test]
    fn three_colours_keep_most_regions() {
        let (_, sol, _, asked) = make(100, 100, 1000, 3, 3);
        assert!(sol.len() * 10 >= asked * 7, "{} of {asked} regions survived", sol.len());
    }

    /// Regions side by side as columns one cell wide, one row high: given in
    /// colour 1, then four empty ones.
    fn strip() -> Vec<u8> {
        let mut out = Writer::new();
        for v in [5, 2, 4, 5] {
            out.var(v);
        }
        // Two rows of the same five columns.
        for r in (0..5).chain(0..5) {
            out.var(r);
            out.var(1);
        }
        for b in [0x81, 2, 1, 2, 1] {
            out.u8(b);
        }
        out.0
    }

    fn pointer(x: f32, kind: u8, button: Button) -> Input {
        let y = 0.5;
        match kind {
            0 => Input::Down { x, y, button },
            1 => Input::Drag { x, y, button },
            _ => Input::Up { x, y, button },
        }
    }

    /// Press at the first column, drag through the others, release at the last.
    fn stroke(game: &mut dyn Game, path: &[usize], button: Button) {
        let x = |c: usize| c as f32 + 0.5;
        game.input(&pointer(x(path[0]), 0, button));
        for &c in &path[1..] {
            game.input(&pointer(x(c), 1, button));
        }
        game.input(&pointer(x(path[path.len() - 1]), 2, button));
    }

    fn click(game: &mut dyn Game, column: usize) {
        stroke(game, &[column], Button::Left);
    }

    /// The colour of each column (0 for empty), read from the fills drawn.
    fn colours(game: &dyn Game) -> [usize; 5] {
        let mut c = Canvas::default();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: 5.0, y1: 2.0, scale: 3.0 }, &Theme::LIGHT, &mut c);
        let mut out = [0; 5];
        for r in c.cmds.chunks(6).take_while(|r| r[0] == 1.0).filter(|r| r[2] == 0.0) {
            let k = PALETTE.iter().position(|&p| p as f32 == r[5]).map_or(0, |k| k + 1);
            out[r[1] as usize..(r[1] + r[3]) as usize].fill(k);
        }
        out
    }

    #[test]
    fn a_drag_colours_only_the_region_it_is_released_on() {
        let mut game = Map.load(&strip()).unwrap();
        // Over five regions.
        stroke(game.as_mut(), &[0, 1, 2, 3, 4], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 1]);
        assert!(game.undo());
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        assert!(game.redo());
        // Another colour, carried in one leap past the others onto a given
        // region, which keeps its own, then onto one that has a colour.
        game.set_tool(1);
        click(game.as_mut(), 1);
        stroke(game.as_mut(), &[1, 0], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 2, 0, 0, 1]);
        stroke(game.as_mut(), &[1, 4], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 2, 0, 0, 2]);
        assert!(game.undo());
        assert_eq!(colours(game.as_ref()), [1, 2, 0, 0, 1]);
        // From an empty region: the one released on is cleared, no other.
        stroke(game.as_mut(), &[2, 3, 4], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 2, 0, 0, 0]);
    }

    #[test]
    fn a_drag_back_to_its_start_or_off_the_board_does_nothing() {
        let mut game = Map.load(&strip()).unwrap();
        let before = (colours(game.as_ref()), game.epoch());
        stroke(game.as_mut(), &[0, 4, 0], Button::Left);
        assert_eq!((colours(game.as_ref()), game.epoch()), before);
        game.input(&pointer(0.5, 0, Button::Left));
        game.input(&pointer(3.5, 1, Button::Left));
        game.input(&pointer(7.0, 1, Button::Left));
        // Redrawn, to take the frame away.
        assert!(game.input(&pointer(7.0, 2, Button::Left)));
        assert_eq!((colours(game.as_ref()), game.epoch()), before);
    }

    #[test]
    fn a_held_drag_shows_its_colour_under_the_pointer_alone() {
        let mut game = parse(&strip()).unwrap();
        let fills = |g: &MapGame| -> Vec<u32> { (0..5).map(|r| g.fill(r, &Theme::LIGHT, 0.0)).collect() };
        let empty = fills(&game);
        game.input(&pointer(0.5, 0, Button::Left));
        for x in 1..5 {
            game.input(&pointer(x as f32 + 0.5, 1, Button::Left));
            let now = fills(&game);
            assert!((0..5).all(|r| (now[r] != empty[r]) == (r == x)), "at {x}: {now:?}");
            assert_eq!(game.col[x], 0);
        }
        // Back on the source: no preview.
        game.input(&pointer(0.5, 1, Button::Left));
        assert_eq!(fills(&game), empty);
    }

    #[test]
    fn a_right_drag_clears_all_it_passes() {
        let mut game = Map.load(&strip()).unwrap();
        for x in 1..5 {
            click(game.as_mut(), x);
        }
        let moves = game.epoch();
        stroke(game.as_mut(), &[1, 4, 1], Button::Right);
        assert_eq!((colours(game.as_ref()), game.epoch()), ([1; 5], moves));
        stroke(game.as_mut(), &[1, 4], Button::Right);
        assert_eq!((colours(game.as_ref()), game.epoch()), ([1, 0, 0, 0, 0], moves + 1));
    }

    #[test]
    fn a_click_paints_on_release_and_clears_its_own_colour() {
        let mut game = Map.load(&strip()).unwrap();
        game.input(&pointer(1.5, 0, Button::Left));
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        game.input(&pointer(1.9, 1, Button::Left));
        game.input(&pointer(1.9, 2, Button::Left));
        assert_eq!(colours(game.as_ref()), [1, 1, 0, 0, 0]);
        game.set_tool(1);
        click(game.as_mut(), 1);
        assert_eq!(colours(game.as_ref()), [1, 2, 0, 0, 0]);
        click(game.as_mut(), 1);
        click(game.as_mut(), 0);
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        click(game.as_mut(), 2);
        game.set_tool(4);
        click(game.as_mut(), 2);
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        game.set_tool(0);
        click(game.as_mut(), 3);
        stroke(game.as_mut(), &[3], Button::Right);
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        // Leaving and coming back is a drag, not a click.
        stroke(game.as_mut(), &[1, 2, 1], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
    }

    #[test]
    fn a_change_of_colour_fades_and_a_restart_does_not() {
        let mut game = Map.load(&strip()).unwrap();
        let frame = |game: &dyn Game, t: Option<f32>| {
            let mut c = Canvas::default();
            let view = View { x0: 0.0, y0: 0.0, x1: 5.0, y1: 2.0, scale: 20.0 };
            match t {
                Some(t) => game.draw_anim(&view, &Theme::LIGHT, &mut c, t),
                None => game.draw(&view, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        assert_eq!(game.anim_ms(), 0);
        let empty = frame(game.as_ref(), None);
        click(game.as_mut(), 1);
        for _ in 0..3 {
            assert_eq!(game.anim_ms(), FADE_MS);
            assert!(frame(game.as_ref(), Some(1.0)) == frame(game.as_ref(), None));
            assert!(frame(game.as_ref(), Some(0.5)) != frame(game.as_ref(), None));
            assert!(game.undo());
            assert!(frame(game.as_ref(), Some(0.0)) != empty);
            assert!(game.redo());
        }
        assert!(game.restart());
        assert_eq!(game.anim_ms(), 0);
    }

    #[test]
    fn a_saved_game_with_drags_replays() {
        let desc = strip();
        let mut play = Play::new("map", "", "", &desc).unwrap();
        for (x, kind) in [(0.5, 0), (2.5, 1), (2.5, 2), (4.5, 0), (4.5, 2)] {
            play.input(&pointer(x, kind, Button::Left));
        }
        let saved = play.save();
        let again = Saved::parse(&saved).unwrap().resume(&desc).unwrap();
        assert_eq!(colours(again.game()), [1, 0, 1, 0, 1]);
    }

    #[test]
    fn a_map_is_won_by_keys_alone_and_replayed() {
        let params = "w=30,h=20,n=60,c=5";
        let desc = crate::generate("map", params, "keys").unwrap();
        let mut play = Play::new("map", params, "keys", &desc).unwrap();
        let mut reader = Reader::new(&desc);
        for _ in 0..3 {
            reader.range(0, 100).unwrap();
        }
        let n = reader.range(1, 600).unwrap();
        let mut cells = Vec::new();
        while cells.len() < 600 {
            let id = reader.range(0, n - 1).unwrap();
            let run = reader.range(1, 600).unwrap();
            cells.resize(cells.len() + run, id);
        }
        let sol = &desc[desc.len() - n..];
        let key = |play: &mut Play, k: u32| play.input(&Input::Key(k));
        assert!(key(&mut play, 'd' as u32));
        let (mut x, mut y) = (0, 0);
        for (r, &s) in sol.iter().enumerate() {
            let i = cells.iter().position(|&id| id == r).unwrap();
            let (tx, ty) = (i % 30, i / 30);
            while x != tx {
                assert!(key(&mut play, if tx > x { 'd' } else { 'a' } as u32));
                x = if tx > x { x + 1 } else { x - 1 };
            }
            while y != ty {
                assert!(key(&mut play, if ty > y { 's' } else { 'w' } as u32));
                y = if ty > y { y + 1 } else { y - 1 };
            }
            if s & 0x80 != 0 {
                // A given region: neither key changes it.
                let moves = play.game().epoch();
                for k in [key::ENTER, 'x' as u32, key::BACKSPACE] {
                    assert!(!key(&mut play, k), "region {r} is given");
                }
                assert_eq!(play.game().epoch(), moves);
            } else {
                key(&mut play, '0' as u32 + s as u32);
                assert!(key(&mut play, key::ENTER));
            }
        }
        assert!(sol.iter().any(|s| s & 0x80 != 0));
        assert!(play.game().solved());
        let back = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
        assert!(back.game().solved());
        assert_eq!(back.save(), play.save());
    }

    #[test]
    fn an_arrow_leaves_a_large_region_in_one_press() {
        // One row of 3000: 2999 cells of one region, then one of another.
        let mut out = Writer::new();
        for v in [3000, 2, 4, 2, 0, 2999, 1, 1, 0, 2999, 1, 1] {
            out.var(v);
        }
        out.u8(1);
        out.u8(2);
        let mut game = Map.load(&out.0).unwrap();
        let shown = |game: &dyn Game| {
            let mut c = Canvas::default();
            game.draw(&View { x0: 0.0, y0: 0.0, x1: 3000.0, y1: 2.0, scale: 20.0 }, &Theme::LIGHT, &mut c);
            c.cmds
        };
        let press = |game: &mut dyn Game, k: u32| game.input(&Input::Key(k));
        assert!(press(game.as_mut(), key::RIGHT));
        assert!(press(game.as_mut(), key::RIGHT));
        assert!(press(game.as_mut(), key::ENTER));
        assert_eq!(game.status(), "1 of 2 regions coloured");
        // In the other region now: nothing further that way.
        assert!(!press(game.as_mut(), key::RIGHT));
        let there = shown(game.as_ref());
        assert!(press(game.as_mut(), key::LEFT));
        assert_ne!(shown(game.as_ref()), there);
        // To the edge of the same region where there is no other.
        assert!(press(game.as_mut(), key::LEFT));
        assert!(!press(game.as_mut(), key::LEFT));
        assert!(press(game.as_mut(), key::RIGHT));
        assert!(press(game.as_mut(), key::BACKSPACE));
        assert_eq!(game.status(), "0 of 2 regions coloured");
    }
}
