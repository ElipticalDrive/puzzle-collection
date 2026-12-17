//! Map Coloring: colour every region so that no two neighbours match.
//!
//! Unlike the classic four-colour version, the number of colours is a
//! parameter (3 to 12), and everything here is linear in the size of the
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

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool,
    View, Writer,
};

pub struct Map;

const MAX_SIDE: usize = 3000;
/// Above this many regions the quadratic clue-pruning pass is skipped.
const PRUNE_LIMIT: usize = 4000;
/// The dot marking a given region; dark in both themes, as it sits on a palette colour.
const GIVEN_DOT: u32 = 0x1B1C1F;
/// With 5 or more colours, the largest share of regions that may be given.
const GIVEN_PERCENT: usize = 30;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 30),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 20),
    ParamSpec::int("n", "Regions", 2, (MAX_SIDE * MAX_SIDE / 2) as i64, 40),
    ParamSpec::int("c", "Colours", 3, 12, 4),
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
        "Pick a colour from the toolbar (or press 1-9), then click or drag across regions to paint them. \
         Click a region again, or right-click it, to clear it. Dotted regions are given and cannot change. \
         With 3 or 4 colours there is exactly one solution; with more, any proper colouring wins."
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
        let c = r.range(3, 12)?;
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
        let mut game = MapGame { w, h, c, cells, adj, clue, sol, col, rep, conflicts: 0, blank: 0, tool: 0, stroke: 0 };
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

/// Colour the regions with `c` colours, merging regions where that is the
/// only way. Returns the relabelled cells and each region's colour (1..=c).
fn colour(w: usize, h: usize, mut cells: Vec<u32>, n: usize, c: usize, rng: &mut Rng) -> (Vec<u32>, Vec<u8>) {
    let adj = Adj::build(w, h, &cells, n);
    let full: u64 = (1 << c) - 1;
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
        let mut count = [0u32; 13];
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
fn propagate(adj: &Adj, sol: &[u8], cand: &mut [u16], done: &mut [bool], stack: &mut Vec<u32>) -> usize {
    let mut known = 0;
    while let Some(r) = stack.pop() {
        let r = r as usize;
        if done[r] {
            continue;
        }
        done[r] = true;
        known += 1;
        let bit = 1u16 << (sol[r] - 1);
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
    let full: u16 = (1 << c) - 1;
    let mut clue = vec![false; n];
    let mut cand = vec![full; n];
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
    let mut cand = vec![(1u16 << c) - 1; n];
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
    /// The colour the current drag paints.
    stroke: u8,
}

enum MapMove {
    Set(u32, u8),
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

    fn paint(&self, x: f32, y: f32) -> Act<MapMove> {
        let Some(i) = cell_at(x, y, self.w, self.h) else { return Act::None };
        let r = self.cells[i];
        if self.clue[r as usize] || self.col[r as usize] == self.stroke {
            return Act::None;
        }
        Act::Move(MapMove::Set(r, self.stroke))
    }

    fn fill(&self, region: u32, t: &Theme) -> u32 {
        match self.col[region as usize] {
            0 => t.cell,
            k => PALETTE[k as usize - 1],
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
                let Some(i) = cell_at(x, y, self.w, self.h) else { return Act::None };
                let here = self.col[self.cells[i] as usize];
                self.stroke = match button {
                    Button::Left if self.tool < self.c && here != self.tool as u8 + 1 => self.tool as u8 + 1,
                    Button::Middle => return Act::None,
                    _ => 0,
                };
                self.paint(x, y)
            }
            Input::Drag { x, y, button } if button != Button::Middle => self.paint(x, y),
            Input::Key(k) => {
                let tool = match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
                    Some(0) => self.c,
                    Some(d) if d as usize <= self.c => d as usize - 1,
                    _ => return Act::None,
                };
                self.tool = tool;
                Act::Redraw
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: MapMove) -> MapMove {
        match mv {
            MapMove::Set(r, k) => {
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
                MapMove::Set(r, old)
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
            (0..self.c).map(|k| Tool { label: (k + 1).to_string(), color: Some(PALETTE[k]) }).collect();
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
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = y * w + x;
                    let r = self.cells[i] as usize;
                    if self.clue[r] && self.rep[r] == i as u32 {
                        c.disc(x as f32 + 0.5, y as f32 + 0.5, 0.15, GIVEN_DOT);
                    }
                }
            }
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for c in 3..=12 {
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
}
