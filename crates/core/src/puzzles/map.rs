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
//!    step. So any number of colours from 3 up always succeeds, at the cost
//!    of a few regions when 3 colours are asked for.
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
//! The parameter is the number of colours on offer: the map can always be
//! coloured with them, but need not use or require them all.

use crate::draw::colour as colour_of;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    Tool, View, Writer, key,
};

pub struct Map;

const MAX_SIDE: usize = 3000;
const MAX_COLOURS: usize = 64;
/// Above this many colours some look alike, so coloured regions show numbers.
const NUMBERED_ABOVE: usize = 12;
/// The screen pixels a cell needs for a region's number to be read.
const NUMBER_PIXELS: f32 = 14.0;
/// Above this many regions the quadratic clue-pruning pass is skipped.
const PRUNE_LIMIT: usize = 4000;
/// The dot marking a given region, and its number; dark in both themes, as they sit on a palette colour.
const GIVEN_DOT: u32 = 0x1B1C1F;
/// With 5 or more colours, the largest share of regions that may be given.
const GIVEN_PERCENT: usize = 30;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 30),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 20),
    ParamSpec::int("n", "Regions", 2, (MAX_SIDE * MAX_SIDE / 2) as i64, 40),
    ParamSpec::int("c", "Colours", 3, MAX_COLOURS as i64, 4),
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
         Click it again, or right-click it, to clear it. Drag from a coloured region to copy its colour onto \
         the regions you pass; drag from an empty one to clear them. Dotted regions are given and cannot change. \
         With 3 or 4 colours there is exactly one solution; with more, any proper colouring wins. \
         The map can always be coloured with the colours offered, but need not use them all. \
         With more than 12 colours a coloured region also shows its colour's number, if you zoom in enough. \
         Keys: the arrows move the cursor to the next region that way (or to the board's edge), and W, A, S, D \
         move it one cell; the region under it is outlined. Enter clicks that region, X or Backspace clears it. \
         [ and ] reach every colour, 0 chooses the eraser."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Small, 4 colours", "w=20,h=15,n=30,c=4"),
            ("Medium, 4 colours", "w=30,h=20,n=60,c=4"),
            ("Tight, 3 colours", "w=30,h=20,n=60,c=3"),
            ("Large, 5 colours", "w=60,h=40,n=300,c=5"),
            ("Huge, 6 colours", "w=200,h=140,n=4000,c=6"),
            ("Continental, 8 colours", "w=1000,h=700,n=100000,c=8"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, c) = (p.usize("w"), p.usize("h"), p.usize("c"));
        let n = p.usize("n").clamp(2, w * h / 2);
        let cells = grow(w, h, n, rng);
        let (cells, sol) = colour(w, h, cells, n, c, rng);
        let adj = Adj::build(w, h, &cells, sol.len());
        let clue = clues(&adj, &sol, c, rng);

        let mut out = Writer::new();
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
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let c = r.range(3, MAX_COLOURS)?;
        let n = r.range(1, w * h)?;
        let mut cells = Vec::with_capacity(w * h);
        while cells.len() < w * h {
            let id = r.range(0, n - 1)? as u32;
            let run = r.range(1, w * h - cells.len())?;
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
        let adj = Adj::build(w, h, &cells, n);
        let mut rep = vec![u32::MAX; n];
        for (i, &id) in cells.iter().enumerate() {
            if rep[id as usize] == u32::MAX {
                rep[id as usize] = i as u32;
            }
        }
        let col: Vec<u8> = sol.iter().zip(&clue).map(|(&s, &given)| if given { s } else { 0 }).collect();
        let cursor = Cursor::new(w, h);
        let mut game =
            MapGame { w, h, c, cells, adj, clue, sol, col, rep, conflicts: 0, blank: 0, tool: 0, press: None, cursor };
        game.recount();
        Ok(Session::boxed(game))
    }
}

/// Fill the grid with `n` regions by random growth from `n` seed cells.
fn grow(w: usize, h: usize, n: usize, rng: &mut Rng) -> Vec<u32> {
    const FREE: u32 = u32::MAX;
    let mut cells = vec![FREE; w * h];
    let mut frontier: Vec<u32> = Vec::with_capacity(n * 2);
    let mut placed = 0;
    while placed < n {
        let i = rng.below(w * h);
        if cells[i] == FREE {
            cells[i] = placed as u32;
            frontier.push(i as u32);
            placed += 1;
        }
    }
    // Each step either claims one cell or retires one frontier entry.
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let i = frontier[f] as usize;
        let (x, y) = (i % w, i / w);
        let mut free = [0usize; 4];
        let mut m = 0;
        if x > 0 && cells[i - 1] == FREE {
            free[m] = i - 1;
            m += 1;
        }
        if x + 1 < w && cells[i + 1] == FREE {
            free[m] = i + 1;
            m += 1;
        }
        if y > 0 && cells[i - w] == FREE {
            free[m] = i - w;
            m += 1;
        }
        if y + 1 < h && cells[i + w] == FREE {
            free[m] = i + w;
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

/// Region adjacency in compressed sparse row form.
struct Adj {
    off: Vec<u32>,
    list: Vec<u32>,
}

impl Adj {
    fn build(w: usize, h: usize, cells: &[u32], n: usize) -> Adj {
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
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if x + 1 < w && cells[i] != cells[i + 1] {
                    push(cells[i], cells[i + 1], 0, &mut pairs);
                }
                if y + 1 < h && cells[i] != cells[i + w] {
                    push(cells[i], cells[i + w], 1, &mut pairs);
                }
            }
        }
        pairs.sort_unstable();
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
fn colour(w: usize, h: usize, mut cells: Vec<u32>, n: usize, c: usize, rng: &mut Rng) -> (Vec<u32>, Vec<u8>) {
    let adj = Adj::build(w, h, &cells, n);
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
    c: usize,
    cells: Vec<u32>,
    adj: Adj,
    clue: Vec<bool>,
    sol: Vec<u8>,
    /// Current colour of each region, 0 for none. Clues hold their colour.
    col: Vec<u8>,
    /// One cell of each region, where its clue dot is drawn.
    rep: Vec<u32>,
    /// Number of adjacent region pairs sharing a colour.
    conflicts: usize,
    blank: usize,
    /// Selected colour, or `c` for the eraser.
    tool: usize,
    /// The button held on the board.
    press: Option<Press>,
    cursor: Cursor,
}

struct Press {
    button: Button,
    region: u32,
    /// The colour a drag from here paints, 0 to clear.
    colour: u8,
    /// Where the pointer was last.
    last: (f32, f32),
    /// Left button only: no other region entered yet, so a release here is a click.
    click: bool,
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
        cell_at(x, y, self.w, self.h).map(|i| self.cells[i])
    }

    fn takes(&self, r: u32, colour: u8) -> bool {
        !self.clue[r as usize] && self.col[r as usize] != colour
    }

    fn set(&self, r: u32, colour: u8) -> Act<MapMove> {
        if self.takes(r, colour) { Act::Move(MapMove::Set(r, colour)) } else { Act::None }
    }

    /// Paint every region on the straight way of the pointer from where it was
    /// to (x, y): a fast drag reports points that lie regions apart.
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
        for step in 0..=steps {
            if step > 0 {
                if cx != tx && (cy == ty || at_x <= at_y) {
                    cx += sx;
                    at_x += 1.0 / dx.abs();
                } else {
                    cy += sy;
                    at_y += 1.0 / dy.abs();
                }
            }
            let Some(r) = self.region_at(cx as f32, cy as f32) else { continue };
            p.click &= r == p.region;
            if self.takes(r, p.colour) && painted.last().is_none_or(|&(last, _)| last != r) {
                painted.push((r, p.colour));
            }
        }
        self.press = Some(p);
        if painted.is_empty() { Act::None } else { Act::Move(MapMove::Paint(painted)) }
    }

    /// What a press and release on region `r` does: paint it with the chosen
    /// colour, or clear it if it has that colour or the eraser is chosen.
    fn click(&self, r: u32) -> Act<MapMove> {
        let chosen = self.tool as u8 + 1;
        let clear = self.tool >= self.c || self.col[r as usize] == chosen;
        self.set(r, if clear { 0 } else { chosen })
    }

    /// An arrow key with the cursor shown on cell `from`: to the first cell of
    /// another region that way, or to the board's edge where there is none.
    fn jump(&mut self, from: usize, code: u32) -> Act<MapMove> {
        let (x, y) = (from % self.w, from / self.w);
        let (cells_left, step) = match code {
            key::LEFT => (x, -1),
            key::RIGHT => (self.w - 1 - x, 1),
            key::UP => (y, -(self.w as isize)),
            _ => (self.h - 1 - y, self.w as isize),
        };
        let mut to = from;
        for _ in 0..cells_left {
            to = to.wrapping_add_signed(step);
            if self.cells[to] != self.cells[from] {
                break;
            }
        }
        if to == from {
            return Act::None;
        }
        self.cursor.go(to);
        Act::Redraw
    }

    fn key(&mut self, k: u32) -> Act<MapMove> {
        // W, A, S, D step one cell, so that every region can be reached.
        let step = match char::from_u32(k).map(|ch| ch.to_ascii_lowercase()) {
            Some('a') => Some(key::LEFT),
            Some('w') => Some(key::UP),
            Some('d') => Some(key::RIGHT),
            Some('s') => Some(key::DOWN),
            _ => None,
        };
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

    /// The border of the region under the cursor, inside it, in two colours so
    /// that one differs from its fill. Only the cells in view are looked at.
    fn outline(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let Some(at) = self.cursor.cell() else { return };
        if s != 1 {
            return;
        }
        let region = self.cells[at];
        let width = c.tiny(v).map_or(0.16, |px| 3.0 / px);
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

    fn fill(&self, region: u32, t: &Theme) -> u32 {
        match self.col[region as usize] {
            0 => t.cell,
            k => colour_of(k as usize - 1),
        }
    }
}

impl Rules for MapGame {
    type Move = MapMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn input(&mut self, input: &Input) -> Act<MapMove> {
        match *input {
            Input::Down { x, y, button } => {
                self.press = None;
                let hidden = self.cursor.pointer(cell_at(x, y, self.w, self.h));
                let Some(r) = self.region_at(x, y) else { return Act::None.or_redraw(hidden) };
                if button == Button::Middle {
                    return Act::None.or_redraw(hidden);
                }
                let left = button == Button::Left;
                let colour = if left { self.col[r as usize] } else { 0 };
                self.press = Some(Press { button, region: r, colour, last: (x, y), click: left });
                // The right button clears at once; the left one waits to see
                // whether this is a click or a drag.
                if left { Act::None.or_redraw(hidden) } else { self.set(r, 0).or_redraw(hidden) }
            }
            Input::Drag { x, y, button } if self.press.as_ref().is_some_and(|p| p.button == button) => {
                self.drag_to(x, y)
            }
            Input::Up { x, y, .. } => match self.press.take() {
                Some(p) if p.click && self.region_at(x, y) == Some(p.region) => self.click(p.region),
                _ => Act::None,
            },
            Input::Key(k) => self.key(k),
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: MapMove) -> MapMove {
        match mv {
            MapMove::Set(r, k) => MapMove::Set(r, self.recolour(r, k)),
            MapMove::Paint(list) => {
                let mut old: Vec<(u32, u8)> = list.into_iter().map(|(r, k)| (r, self.recolour(r, k))).collect();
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
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        // Fills: one rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let row = &self.cells[y * w..(y + 1) * w];
            let mut x = x0;
            while x < x1 {
                let colour = self.fill(row[x], t);
                let start = x;
                x += s;
                while x < x1 && self.fill(row[x], t) == colour {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s == 1 && v.scale >= 4.0 {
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
            for y in y0.max(1)..y1 {
                let mut x = x0;
                while x < x1 {
                    let k = kind(self.cells[(y - 1) * w + x], self.cells[y * w + x]);
                    let start = x;
                    x += 1;
                    while x < x1 && kind(self.cells[(y - 1) * w + x], self.cells[y * w + x]) == k {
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
                    let k = kind(self.cells[y * w + x - 1], self.cells[y * w + x]);
                    let start = y;
                    y += 1;
                    while y < y1 && kind(self.cells[y * w + x - 1], self.cells[y * w + x]) == k {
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
            // Numbers, in the cell that also holds a given region's dot.
            let numbered = self.c > NUMBERED_ABOVE && (c.shown.max(v.scale)) >= NUMBER_PIXELS;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let r = self.cells[i] as usize;
                    if self.rep[r] != i as u32 {
                        continue;
                    }
                    let (fx, fy) = (x as f32, y as f32);
                    let number = if numbered { self.col[r] } else { 0 };
                    if number != 0 {
                        c.num(fx + 0.5, fy + 0.55, 0.62, GIVEN_DOT, number as u64);
                    }
                    if self.clue[r] {
                        // Out of the number's way, in the corner.
                        let (at, radius) = if number != 0 { (0.16, 0.1) } else { (0.5, 0.15) };
                        c.disc(fx + at, fy + at, radius, GIVEN_DOT);
                    }
                }
            }
        }
        c.frame(t, w, h);
        self.outline(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PALETTE, Play, Saved};

    fn make(w: usize, h: usize, n: usize, c: usize, seed: u64) -> (Adj, Vec<u8>, Vec<bool>, usize) {
        let mut rng = Rng::new(seed);
        let cells = grow(w, h, n, &mut rng);
        let (cells, sol) = colour(w, h, cells, n, c, &mut rng);
        let adj = Adj::build(w, h, &cells, sol.len());
        let clue = clues(&adj, &sol, c, &mut rng);
        (adj, sol, clue, n)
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
    fn a_drag_copies_the_colour_it_starts_on() {
        let mut game = Map.load(&strip()).unwrap();
        stroke(game.as_mut(), &[0, 1, 2], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 1, 1, 0, 0]);
        // From a region that is not given, past the given one, which stays.
        assert!(game.undo());
        click(game.as_mut(), 4);
        game.set_tool(1);
        click(game.as_mut(), 3);
        stroke(game.as_mut(), &[3, 2, 1, 0], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 2, 2, 2, 1]);
        // One Undo takes back the whole drag.
        assert!(game.undo());
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 2, 1]);
        assert!(game.redo());
        assert_eq!(colours(game.as_ref()), [1, 2, 2, 2, 1]);
    }

    #[test]
    fn a_fast_drag_misses_no_region_and_one_from_an_empty_region_clears() {
        let mut game = Map.load(&strip()).unwrap();
        stroke(game.as_mut(), &[0, 4], Button::Left);
        assert_eq!(colours(game.as_ref()), [1; 5]);
        assert!(game.undo());
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        assert!(game.redo());
        click(game.as_mut(), 1);
        stroke(game.as_mut(), &[1, 4, 0], Button::Left);
        assert_eq!(colours(game.as_ref()), [1, 0, 0, 0, 0]);
        assert!(game.undo());
        assert_eq!(colours(game.as_ref()), [1, 0, 1, 1, 1]);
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
    fn a_saved_game_with_drags_replays() {
        let desc = strip();
        let mut play = Play::new("map", "", "", &desc).unwrap();
        for (x, kind) in [(0.5, 0), (2.5, 1), (2.5, 2), (4.5, 0), (4.5, 2)] {
            play.input(&pointer(x, kind, Button::Left));
        }
        let saved = play.save();
        let again = Saved::parse(&saved).unwrap().resume(&desc).unwrap();
        assert_eq!(colours(again.game()), [1, 1, 1, 0, 1]);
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
