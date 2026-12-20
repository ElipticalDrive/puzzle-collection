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
//! Borders run along a lattice of tiles ([`Lattice`]): the grid's squares;
//! those squares cut in two along a diagonal, so that borders also run at 45
//! degrees; or a paving of the grid with rectangles of 1×1 to 1×s and s×1,
//! each cut along a diagonal, whose slopes are then 1/s to s. Every border runs
//! from corner to corner of the grid, so regions meet in those points alone.
//! Everything but the drawing sees only tiles and their shared edges.
//!
//! The parameter is the number of colours on offer: the map can always be
//! coloured with them. A flat map need not use or require them all; none needs
//! more than four. On a surface with holes ([`map_surface`]), offered from 5
//! colours up, as many regions as there are colours touch each other. There a
//! region may be seen in several pieces, joined where nobody sees them.

use crate::cursor::frame;
use crate::draw::{blend, colour as colour_of, tint};
use crate::game::cell_at;
use crate::puzzles::map_body::{Body, Fills, Look, MOST_CELLS, Paints, is};
use crate::puzzles::map_relief::{Lit, Relief};
use crate::puzzles::map_surface::{self, HOLE, Piece};
use crate::save::{NEW_DRAGS, NEW_TARGET, OLD_DRAGS};
use crate::{
    Act, Button, Canvas, Cursor, Frame, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Solid, Spot, Theme, Tool, Turn, Typed, View, Writer, key,
};
use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::ops::Range;

pub struct Map;

/// The most regions a board is given: one for every two squares, or with
/// slopes past 1, where triangles have up to four squares, for every four.
fn most_regions(w: usize, h: usize, slopes: usize) -> usize {
    (w * h / if slopes > 1 { 4 } else { 2 }).max(2)
}

/// The largest slope. The halves of a 1×8 rectangle are four squares each, as
/// much as a region has at the most regions, and no thinner than is easily
/// seen; 1/8 and 1/9 would differ by less than a degree.
const MAX_SLOPE: usize = 8;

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

static SPEC: [ParamSpec; 6] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 30),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 20),
    ParamSpec::int("n", "Regions", 2, (MAX_SIDE * MAX_SIDE / 2) as i64, 40),
    ParamSpec::int("c", "Colours", 3, MAX_COLOURS as i64, 4),
    // Was the directions in 90 degrees: 1 square, 2 diagonal too.
    ParamSpec::int("s", "Border slopes x, 1/x up to", 0, MAX_SLOPE as i64, 0).added().was("m", 1),
    ParamSpec::choice(
        "surface",
        "Surface (with holes: from 5 colours, slopes 0)",
        &["flat", "holes", "round-holes"],
        0,
    )
    .added()
    .unsaid(),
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
         Border slopes: at 0 borders are level and upright, at 1 they also run at 45 degrees, at 2 also with \
         slopes 1/2 and 2, at 3 also 1/3 and 3, and so on up to 8. From 2 up there is at most one region \
         for every four cells, else for every two. Regions that only touch at a corner \
         are not neighbours. \
         A region without colour whose neighbours \
         have all the colours between them is marked in red: something round it has to change. \
         With 3 or 4 colours there is exactly one solution; with more, any proper colouring wins. \
         The map can always be coloured with the colours offered, but need not use them all. \
         On a surface with holes as many regions touch each other as there are colours, so all of them are needed. \
         The board is then the top of a slab: at its edges and round its holes regions go on to the underside, and \
         one may come up again somewhere else, its pieces being one region, coloured together. \
         Round holes lie anywhere and differ in size, plain holes lie in rows. \
         Nothing is hidden there: regions that touch underneath also touch on top. \
         Pieces of one region are framed together under the pointer, and have the same letter while they have no colour. \
         The slab is round at its edges: a net lies evenly on its skin, so its lines crowd where that turns down, and \
         light falls on it from the upper left. The switch Relief above the board leaves both out. \
         The switch 3D shows the slab itself, with its underside: drag with the right button, or with two fingers, to \
         turn it; a double click beside it, or Fit, sets it upright again. Everything else is done on it as on the flat board, on either side: a click \
         underneath colours the whole region, and so do the keys, whose cursor is on the side in front. \
         Borders on such a surface are level and upright, and there is at most one region for every four cells. \
         With more than 12 colours a coloured region also shows its colour's number, if you zoom in enough. \
         Keys: the arrows move the cursor to the next region that way (or to the board's edge), and W, A, S, D \
         move it one cell (or one triangle, where borders slant); the region under it is outlined. Enter clicks that region, X or Backspace clears it. \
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
            ("Small, 4 colours", "w=20,h=15,n=30,c=4,s=0,surface=flat"),
            ("Medium, 4 colours", "w=30,h=20,n=60,c=4,s=0,surface=flat"),
            ("Tight, 3 colours", "w=30,h=20,n=60,c=3,s=0,surface=flat"),
            ("Diagonal borders, 4 colours", "w=30,h=20,n=60,c=4,s=1,surface=flat"),
            ("Slanting borders, 4 colours", "w=30,h=20,n=60,c=4,s=3,surface=flat"),
            ("One hole, 5 colours", "w=30,h=20,n=50,c=5,s=0,surface=round-holes"),
            ("One hole, 7 colours", "w=40,h=30,n=90,c=7,s=0,surface=round-holes"),
            ("Two holes, 8 colours", "w=60,h=40,n=240,c=8,s=0,surface=round-holes"),
            ("Large, 5 colours, flat", "w=60,h=40,n=300,c=5,s=0,surface=flat"),
            ("Huge, 6 colours", "w=200,h=140,n=4000,c=6,s=0,surface=round-holes"),
            ("Continental, 8 colours", "w=1000,h=700,n=100000,c=8,s=0,surface=round-holes"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        let c = p.usize("c");
        if holes(p) {
            p.set("s", 0);
            let (long, short) = map_surface::least_sides(c, laid_out(p));
            let (w, h) = (p.usize("w"), p.usize("h"));
            let (w, h) = if w >= h { (w.max(long), h.max(short)) } else { (w.max(short), h.max(long)) };
            p.set("w", w as i64);
            p.set("h", h as i64);
            p.set("n", p.usize("n").clamp(c, map_surface::most_regions(w, h)) as i64);
            return;
        }
        p.set("surface", 0);
        p.set("n", p.get("n").min(most_regions(p.usize("w"), p.usize("h"), p.usize("s")) as i64));
    }

    fn actual(&self, desc: &[u8], params: &Params) -> Params {
        let mut p = params.clone();
        // On a surface room can be short for the last few regions.
        if holes(params) {
            let mut r = Reader::new(desc);
            let mut header = [0; 6];
            if header.iter_mut().all(|v| r.var().map(|read| *v = read).is_ok()) {
                p.set("n", header[5] as i64);
            }
        }
        p
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        if holes(p) {
            let mut p = p.clone();
            self.adjust(&mut p);
            let forces = laid_out(&p);
            return Ok(with_holes(p.usize("w"), p.usize("h"), p.usize("n"), p.usize("c"), forces, rng));
        }
        let (w, h, c, s) = (p.usize("w"), p.usize("h"), p.usize("c"), p.usize("s"));
        let n = p.usize("n").clamp(2, most_regions(w, h, s));
        let (grid, paving, cells, sol) = loop {
            let paving = if s > 1 { rng.next_u64() } else { 0 };
            let grid = Lattice::new(w, h, s, paving);
            let mut cells = if s > 1 { grow_triangles(&grid, n, rng) } else { grow(&grid, n, rng) };
            match s {
                0 => {}
                1 => smooth(&grid, &mut cells),
                _ => smooth_triangles(&grid, &mut cells),
            }
            let start = rng.below(n) as u32;
            let (mut cells, mut sol) = colour(&grid, cells, n, c, vec![start], rng);
            // Colouring may have merged regions: the map gets its count back,
            // or is grown anew.
            if split(&grid, &mut cells, &mut sol, n, c, rng) {
                break (grid, paving, cells, sol);
            }
        };
        let adj = Adj::build(&grid, &cells, sol.len());
        let clue = clues(&adj, &sol, c, rng);

        let mut out = Writer::new();
        // Square maps have no mark, as from before there were others.
        if s > 0 {
            out.var(0);
            out.var(s as u64 + 1);
        }
        if s > 1 {
            out.var(paving);
        }
        out.var(w as u64);
        out.var(h as u64);
        out.var(c as u64);
        out.var(sol.len() as u64);
        // Region ids, run-length encoded in row-major order; of the parts a
        // tile has in several squares, the first stands for all.
        let cells: Vec<u32> = (0..cells.len()).filter(|&t| grid.anchor(t) == t).map(|t| cells[t]).collect();
        write_cells(&cells, &mut out);
        write_colours(&sol, &clue, &mut out);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

/// Whether the map is asked for on a surface with holes, and can be.
fn holes(p: &Params) -> bool {
    p.get("surface") > 0 && p.usize("c") >= map_surface::LEAST_COLOURS
}

/// Whether the holes lie where forces put them, not in rows.
fn laid_out(p: &Params) -> bool {
    p.get("surface") == 2
}

/// Region ids, run-length encoded; of a hole the number of regions.
fn write_cells(cells: &[u32], out: &mut Writer) {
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
}

fn write_colours(sol: &[u8], clue: &[bool], out: &mut Writer) {
    for (s, given) in sol.iter().zip(clue) {
        out.u8(*s | if *given { 0x80 } else { 0 });
    }
}

/// The description of a map on a surface with holes: marked 0, 1, then as a
/// map of squares, and last the cells of the underside, which play does not
/// need: they show that the surface is there.
fn with_holes(w: usize, h: usize, n: usize, c: usize, forces: bool, rng: &mut Rng) -> Vec<u8> {
    let grid = Lattice::new(w, h, 0, 0);
    let (cells, count) = map_surface::grown(w, h, n, c, forces, rng);
    // The regions that all touch each other get their colours first: they need
    // them all, and whatever is merged later, these stay apart.
    let mut first: Vec<u32> = (0..c as u32).collect();
    rng.shuffle(&mut first);
    let (mut cells, mut sol) = colour(&grid, cells, count, c, first, rng);
    split(&grid, &mut cells, &mut sol, n, c, rng);
    let clue = clues(&Adj::build(&grid, &cells, sol.len()), &sol, c, rng);
    for cell in cells.iter_mut().filter(|c| **c == HOLE) {
        *cell = sol.len() as u32;
    }
    let mut out = Writer::new();
    for v in [0, 1, w, h, c, sol.len()] {
        out.var(v as u64);
    }
    let (top, under) = cells.split_at(grid.tiles());
    write_cells(top, &mut out);
    write_colours(&sol, &clue, &mut out);
    write_cells(under, &mut out);
    out.0
}

fn parse(desc: &[u8]) -> Result<MapGame, String> {
    let mut r = Reader::new(desc);
    let (mut w, mut s, mut paving) = (r.range(0, MAX_SIDE)?, 0, 0);
    let mut surface = false;
    if w == 0 {
        s = r.range(1, MAX_SLOPE + 1)? - 1;
        surface = s == 0;
        if s > 1 {
            paving = r.var()?;
        }
        w = r.range(2, MAX_SIDE)?;
    } else if w == 1 {
        return Err("puzzle description is corrupt".into());
    }
    let h = r.range(2, MAX_SIDE)?;
    let c = r.range(3, MAX_COLOURS)?;
    let grid = Lattice::new(w, h, s, paving);
    let tiles = if s > 1 { (0..grid.tiles()).filter(|&t| grid.anchor(t) == t).count() } else { grid.tiles() };
    let n = r.range(1, tiles)?;
    let mut cells = Vec::with_capacity(grid.tiles());
    while cells.len() < tiles {
        let id = r.range(0, if surface { n } else { n - 1 })?;
        let run = r.range(1, tiles - cells.len())?;
        cells.resize(cells.len() + run, if id == n { HOLE } else { id as u32 });
    }
    if s > 1 {
        let mut ids = cells.into_iter();
        cells = vec![0; grid.tiles()];
        for t in 0..cells.len() {
            let first = grid.anchor(t);
            cells[t] = if first == t { ids.next().unwrap_or(0) } else { cells[first] };
        }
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
    let mut under = Vec::new();
    if surface {
        // The underside, which has the same shape.
        let mut at = 0;
        while at < tiles {
            let id = r.range(0, n)?;
            let run = r.range(1, tiles - at)?;
            if cells[at..at + run].iter().any(|&top| (top == HOLE) != (id == n)) {
                return Err("puzzle description is corrupt".into());
            }
            if tiles <= MOST_CELLS {
                under.resize(at + run, if id == n { HOLE } else { id as u32 });
            }
            at += run;
        }
    }
    let pieces = surface.then(|| map_surface::pieces(&cells, w, h, n));
    let mut wraps = vec![false; if surface { n } else { 0 }];
    for piece in pieces.iter().flatten().filter(|p| p.name > 0) {
        wraps[piece.region as usize] = true;
    }
    let adj = Adj::build(&grid, &cells, n);
    let mut rep = vec![u32::MAX; n];
    for (i, &id) in cells.iter().enumerate().filter(|c| *c.1 != HOLE) {
        let first = &mut rep[id as usize];
        // The first tile; better, the first whole square.
        let whole = |i: usize| s == 0 || (i.is_multiple_of(2) && cells[i + 1] == id);
        if *first == u32::MAX || (whole(i) && !whole(*first as usize)) {
            *first = i as u32;
        }
    }
    if s > 1 {
        // In a triangle its middle is in the square with the right angle.
        for i in rep.iter_mut().filter(|i| **i != u32::MAX) {
            if cells[*i as usize] != cells[*i as usize ^ 1] {
                *i = grid.widest(*i as usize) as u32;
            }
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
        pieces,
        wraps,
        relief: OnceCell::new(),
        under,
        body: RefCell::default(),
        over: None,
        conflicts: 0,
        stuck: vec![false; n],
        none_left: 0,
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

/// How a square is cut in two: it is the `nth` of the `length` squares of a
/// rectangle one square wide, cut along a diagonal. Packed into a byte, three
/// bits each for `length` - 1 and `nth`, then `steep` and `rising`.
#[derive(Clone, Copy, PartialEq)]
struct Cut(u8);

impl Cut {
    /// Not cut yet: no rectangle of one square has an eighth one.
    const FREE: Cut = Cut(7 << 3);

    fn new(length: usize, nth: usize, steep: bool, rising: bool) -> Cut {
        Cut(((length - 1) | (nth << 3) | ((steep as usize) << 6) | ((rising as usize) << 7)) as u8)
    }

    fn length(self) -> usize {
        (self.0 & 7) as usize + 1
    }

    fn nth(self) -> usize {
        ((self.0 >> 3) & 7) as usize
    }

    /// The rectangle stands; a single square counts as standing.
    fn steep(self) -> bool {
        (self.0 >> 6) & 1 == 1
    }

    /// Cut from the bottom left to the top right ("/"), else "\".
    fn rising(self) -> bool {
        self.0 >> 7 == 1
    }

    /// The half with the rectangle's whole side that an arrow points at.
    fn half(self, arrow: u32) -> usize {
        (match (arrow, self.steep()) {
            (key::LEFT, true) | (key::UP, false) => false,
            (key::RIGHT, true) | (key::DOWN, false) => true,
            (key::LEFT | key::UP, _) => !self.rising(),
            _ => self.rising(),
        }) as usize
    }

    /// Whether the rectangle goes on over the side an arrow points at.
    fn goes_on(self, arrow: u32) -> bool {
        match (arrow, self.steep()) {
            (key::LEFT, false) | (key::UP, true) => self.nth() > 0,
            (key::RIGHT, false) | (key::DOWN, true) => self.nth() + 1 < self.length(),
            _ => false,
        }
    }
}

/// Pave a `w`×`h` grid with rectangles of 1×1, 1×k and k×1 squares, k up to
/// `slopes`, each cut along a diagonal: the longest first, each length on about
/// the same area, so that all slopes get about the same length of cuts.
///
/// Boards keep only `seed`: what this makes of it must never change.
fn pave(w: usize, h: usize, slopes: usize, seed: u64) -> Vec<Cut> {
    let mut rng = Rng::new(seed);
    let mut cuts = vec![Cut::FREE; w * h];
    for k in (2..=slopes).rev() {
        let mut left = (w * h).div_ceil(slopes * k);
        // As many again for those that meet others.
        for _ in 0..2 * left {
            let (i, steep) = (rng.below(w * h), rng.below(2) == 0);
            let (room, stride) = if steep { (h - i / w, w) } else { (w - i % w, 1) };
            if k > room || (0..k).any(|nth| cuts[i + nth * stride] != Cut::FREE) {
                continue;
            }
            let rising = rng.below(2) == 1;
            for nth in 0..k {
                cuts[i + nth * stride] = Cut::new(k, nth, steep, rising);
            }
            left -= 1;
            if left == 0 {
                break;
            }
        }
    }
    for cut in cuts.iter_mut().filter(|c| **c == Cut::FREE) {
        *cut = Cut::new(1, 0, true, rng.below(2) == 1);
    }
    cuts
}

/// The tiles regions are made of, on a `w`×`h` grid of squares.
///
/// With `slopes` = 0 they are the squares, numbered by rows. Else each square
/// is cut in two ([`Cut`]), square i into the tiles 2i (the left half, or the
/// upper one where a lying rectangle is cut) and 2i + 1. With `slopes` = 1 the
/// cuts are the squares' diagonals, falling ("\") where x + y is even and
/// rising ("/") where it is odd, so that diagonals go on from square to square;
/// tiles t and t + 1 of one row then always share an edge, and so do the tiles
/// t and t + [`Lattice::row`] where t has the bottom side.
///
/// With more slopes the squares are those of longer rectangles ([`pave`]).
/// There the halves of a rectangle, triangles, are what regions are made of:
/// the parts one has in several squares, all odd or all even, always belong to
/// the same region, and its [`Lattice::anchor`] stands for it.
struct Lattice {
    w: usize,
    h: usize,
    /// Tiles in a square.
    m: usize,
    slopes: usize,
    /// How each square is cut, with `slopes` above 1.
    cuts: Vec<Cut>,
}

impl Lattice {
    fn new(w: usize, h: usize, slopes: usize, paving: u64) -> Lattice {
        let cuts = if slopes > 1 { pave(w, h, slopes, paving) } else { Vec::new() };
        Lattice { w, h, m: 1 + (slopes > 0) as usize, slopes, cuts }
    }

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

    /// The first tile in a square.
    fn first(&self, x: usize, y: usize) -> usize {
        y * self.row() + x * self.m
    }

    /// How a square is cut, where squares are.
    fn cut(&self, x: usize, y: usize) -> Cut {
        if self.slopes > 1 { self.cuts[y * self.w + x] } else { Cut::new(1, 0, true, (x + y) % 2 == 1) }
    }

    fn cut_of(&self, t: usize) -> Cut {
        let (x, y) = self.square(t);
        self.cut(x, y)
    }

    /// Whether a half square has the bottom side (else the top one).
    fn low(&self, t: usize) -> bool {
        let (x, y) = self.square(t);
        (x + y + t).is_multiple_of(2)
    }

    /// The squares a tile's rectangle is long.
    fn length(&self, t: usize) -> usize {
        if self.slopes > 1 { self.cut_of(t).length() } else { 1 }
    }

    /// From a tile's part in one square to that in the next.
    fn stride(&self, cut: Cut) -> usize {
        if cut.steep() { self.row() } else { 2 }
    }

    /// The first part of the tile that `t` is a part of.
    fn anchor(&self, t: usize) -> usize {
        if self.slopes < 2 {
            return t;
        }
        let cut = self.cut_of(t);
        t - cut.nth() * self.stride(cut)
    }

    /// The part of a tile with its right angle.
    fn widest(&self, t: usize) -> usize {
        let cut = self.cut_of(t);
        let far = cut.half(if cut.steep() { key::DOWN } else { key::RIGHT }) == t % 2;
        self.anchor(t) + if far { (cut.length() - 1) * self.stride(cut) } else { 0 }
    }

    /// Give a tile, with all its parts, to a region.
    fn claim(&self, cells: &mut [u32], t: usize, region: u32) {
        if self.slopes < 2 {
            cells[t] = region;
            return;
        }
        let (cut, first) = (self.cut_of(t), self.anchor(t));
        for nth in 0..cut.length() {
            cells[first + nth * self.stride(cut)] = region;
        }
    }

    /// The square over the side of one that an arrow points at.
    fn over(&self, (x, y): (usize, usize), arrow: u32) -> Option<(usize, usize)> {
        match arrow {
            key::LEFT => (x > 0).then(|| (x - 1, y)),
            key::RIGHT => (x + 1 < self.w).then_some((x + 1, y)),
            key::UP => (y > 0).then(|| (x, y - 1)),
            _ => (y + 1 < self.h).then_some((x, y + 1)),
        }
    }

    /// The tiles on both sides of a square's side, its own first; none at the
    /// board's edge and where a rectangle goes on.
    fn across(&self, x: usize, y: usize, arrow: u32) -> Option<(usize, usize)> {
        let (ox, oy) = self.over((x, y), arrow)?;
        let (from, to) = (self.first(x, y), self.first(ox, oy));
        if self.m == 1 {
            return Some((from, to));
        }
        let back = match arrow {
            key::LEFT => key::RIGHT,
            key::RIGHT => key::LEFT,
            key::UP => key::DOWN,
            _ => key::UP,
        };
        let cut = self.cut(x, y);
        (!cut.goes_on(arrow)).then(|| (from + cut.half(arrow), to + self.cut(ox, oy).half(back)))
    }

    /// The tile over the edge that an arrow key points at; a half square
    /// without an edge on that side leads to its other half.
    fn beside(&self, t: usize, arrow: u32) -> Option<usize> {
        let (x, y) = self.square(t);
        if self.m == 1 {
            return self.across(x, y, arrow).map(|(_, to)| to);
        }
        let cut = self.cut(x, y);
        if cut.goes_on(arrow) {
            let (ox, oy) = self.over((x, y), arrow)?;
            Some(self.first(ox, oy) + t % 2)
        } else if cut.half(arrow) != t % 2 {
            Some(t ^ 1)
        } else {
            self.across(x, y, arrow).map(|(_, to)| to)
        }
    }

    /// [`Lattice::beside`], but past the other parts of the same tile; `t` at
    /// the board's edge.
    fn step(&self, t: usize, arrow: u32) -> usize {
        let mut to = t;
        while let Some(next) = self.beside(to, arrow) {
            to = next;
            if self.anchor(to) != self.anchor(t) {
                return to;
            }
        }
        t
    }

    /// The tiles over the edges of a square or half square.
    fn around(&self, t: usize) -> [Option<usize>; 4] {
        if self.m == 2 {
            let side = self.beside(t, if t % 2 == 1 { key::RIGHT } else { key::LEFT });
            let end = self.beside(t, if self.low(t) { key::DOWN } else { key::UP });
            [side, Some(t ^ 1), end, None]
        } else {
            [key::LEFT, key::RIGHT, key::UP, key::DOWN].map(|arrow| self.beside(t, arrow))
        }
    }

    /// Show `see` the tiles over the edges of a tile, each with the length of
    /// the edge; one that has several edges with it is shown for each.
    fn near(&self, t: usize, mut see: impl FnMut(usize, f32)) {
        if self.slopes < 2 {
            for o in self.around(t).into_iter().flatten() {
                see(o, 1.0);
            }
            return;
        }
        let (cut, first) = (self.cut_of(t), self.anchor(t));
        see(first ^ 1, ((cut.length().pow(2) + 1) as f32).sqrt());
        for nth in 0..cut.length() {
            let part = first + nth * self.stride(cut);
            let (x, y) = self.square(part);
            for arrow in [key::LEFT, key::RIGHT, key::UP, key::DOWN] {
                if let Some((from, to)) = self.across(x, y, arrow)
                    && from == part
                {
                    see(self.anchor(to), 1.0);
                }
            }
        }
    }

    /// The tile of a square at (u, v) in it, each 0 to 1.
    fn within(&self, (x, y): (usize, usize), (u, v): (f32, f32)) -> usize {
        let first = self.first(x, y);
        if self.m == 1 {
            return first;
        }
        let cut = self.cut(x, y);
        let (k, nth) = (cut.length() as f32, cut.nth() as f32);
        // Across the rectangle, `k` times, and along it.
        let (a, b) = if cut.steep() { (u * k, v + nth) } else { (v * k, u + nth) };
        first + if cut.rising() { a + b > k } else { a > b } as usize
    }

    fn tile_at(&self, x: f32, y: f32) -> Option<usize> {
        let i = cell_at(x, y, self.w, self.h)?;
        Some(self.within((i % self.w, i / self.w), (x.fract(), y.fract())))
    }

    /// The corners of the triangle a tile is: the right angle, then the one
    /// above or below it, then the one beside it.
    fn triangle(&self, t: usize) -> [(f32, f32); 3] {
        let (x, y) = self.square(t);
        let (cut, half) = (self.cut(x, y), t % 2);
        let (right, low) = ((cut.half(key::RIGHT) == half) as usize, (cut.half(key::DOWN) == half) as usize);
        let (k, nth) = (cut.length(), cut.nth());
        let (x, y, w, h) = if cut.steep() { (x, y - nth, 1, k) } else { (x - nth, y, k, 1) };
        let at = |dx: usize, dy: usize| ((x + dx * w) as f32, (y + dy * h) as f32);
        [at(right, low), at(right, 1 - low), at(1 - right, low)]
    }

    /// Whether a square is the first of its rectangle in a view that begins at
    /// the square `from`: what is drawn once for all of it is drawn there.
    fn leads(&self, (x, y): (usize, usize), from: (usize, usize)) -> bool {
        if self.slopes < 2 {
            return true;
        }
        let cut = self.cut(x, y);
        cut.nth() == 0 || if cut.steep() { y == from.1 } else { x == from.0 }
    }

    /// In a rectangle of several squares: the middle of a tile's part in one of
    /// them, and the room about it for a mark. Nothing where that is too thin.
    fn part(&self, t: usize) -> Option<(f32, f32, f32)> {
        let k = self.length(t);
        if k == 1 {
            return None;
        }
        let ((x, y), cut) = (self.square(t), self.cut_of(t));
        let [(cx, cy), ..] = self.triangle(t);
        let (mx, my) = (x as f32 + 0.5, y as f32 + 0.5);
        let steep = cut.steep();
        let wide = 1.0 - if steep { (my - cy).abs() } else { (mx - cx).abs() } / k as f32;
        let off = |from: f32, to: f32| from + (to - from).signum() * wide / 2.0;
        (wide > 0.35).then(|| if steep { (off(cx, mx), my, 0.14 * wide) } else { (mx, off(cy, my), 0.14 * wide) })
    }
}

/// The distance from the sides of half a square to its middle.
const INRADIUS: f32 = 1.0 - std::f32::consts::FRAC_1_SQRT_2;

/// [`INRADIUS`] of any of the lattice's triangles, the right angle first.
fn inradius(corners: &[(f32, f32); 3]) -> f32 {
    let [(x, y), (_, far_y), (far_x, _)] = *corners;
    let (a, b) = ((far_x - x).abs(), (far_y - y).abs());
    if a == b { INRADIUS * a } else { (a + b - a.hypot(b)) / 2.0 }
}

/// The middle of a triangle, as far from each side.
fn middle(corners: &[(f32, f32); 3]) -> (f32, f32) {
    let [(x, y), (_, far_y), (far_x, _)] = *corners;
    let r = inradius(corners);
    (x + (far_x - x).signum() * r, y + (far_y - y).signum() * r)
}

/// The triangle `by` inside this one, at most shrunk to its middle.
fn inset(corners: &[(f32, f32); 3], by: f32) -> [(f32, f32); 3] {
    let (mx, my) = middle(corners);
    let f = (1.0 - by / inradius(corners)).max(0.0);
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

/// [`grow`] for tiles in several squares: each step claims a whole triangle.
fn grow_triangles(grid: &Lattice, n: usize, rng: &mut Rng) -> Vec<u32> {
    const FREE: u32 = u32::MAX;
    let mut cells = vec![FREE; grid.tiles()];
    let mut frontier: Vec<u32> = Vec::with_capacity(n * 2);
    while frontier.len() < n {
        let t = grid.anchor(rng.below(cells.len()));
        if cells[t] == FREE {
            grid.claim(&mut cells, t, frontier.len() as u32);
            frontier.push(t as u32);
        }
    }
    let mut free = Vec::new();
    while !frontier.is_empty() {
        let f = rng.below(frontier.len());
        let t = frontier[f] as usize;
        free.clear();
        grid.near(t, |o, _| {
            if cells[o] == FREE {
                free.push(o);
            }
        });
        if free.is_empty() {
            frontier.swap_remove(f);
            continue;
        }
        let o = free[rng.below(free.len())];
        let region = cells[t];
        grid.claim(&mut cells, o, region);
        frontier.push(o as u32);
    }
    cells
}

/// [`smooth`] for tiles in several squares: a triangle that only one other of
/// its region touches goes to the region it has the most border with, if that
/// is more than with its own.
fn smooth_triangles(grid: &Lattice, cells: &mut [u32]) {
    let mut lengths: Vec<(u32, f32)> = Vec::new();
    for _ in 0..2 {
        for t in 0..cells.len() {
            if grid.anchor(t) != t {
                continue;
            }
            let own = cells[t];
            let (mut hold, mut several, mut held) = (None, false, 0.0);
            lengths.clear();
            grid.near(t, |o, length| {
                let r = cells[o];
                if r == own {
                    several |= hold.is_some_and(|h| h != o);
                    hold = Some(o);
                    held += length;
                } else if let Some(l) = lengths.iter_mut().find(|l| l.0 == r) {
                    l.1 += length;
                } else {
                    lengths.push((r, length));
                }
            });
            if hold.is_none() || several {
                continue;
            }
            if let Some(&(r, length)) = lengths.iter().max_by(|a, b| a.1.total_cmp(&b.1))
                && length > held
            {
                grid.claim(cells, t, r);
            }
        }
    }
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

/// The tiles of the board with their regions, without holes and underside.
fn top_cells<'a>(grid: &Lattice, cells: &'a [u32]) -> impl Iterator<Item = (usize, &'a u32)> {
    cells[..grid.tiles()].iter().enumerate().filter(|c| *c.1 != HOLE)
}

/// Cut regions in two until there are `n`, keeping each in one
/// piece and the colouring proper; false if no region can be cut any more.
///
/// The part cut off is a branch of a spanning tree of its region, so both it
/// and the rest are whole; it takes a colour that none of its neighbours has.
///
/// On a surface with holes, where the cells of the underside follow those of
/// the top, only regions are cut that are not on the underside too.
fn split(grid: &Lattice, cells: &mut [u32], sol: &mut Vec<u8>, n: usize, c: usize, rng: &mut Rng) -> bool {
    // Buffers for all regions: the tiles a tree has, the tree and its sums.
    let mut seen = vec![false; cells.len()];
    let (mut tree, mut taken, mut weight) = (Vec::new(), Vec::new(), Vec::new());
    while sol.len() < n {
        let before = sol.len();
        let mut below = vec![false; before];
        for &r in cells[grid.tiles()..].iter().filter(|r| **r != HOLE) {
            below[r as usize] = true;
        }
        // The tiles of region r are tiles[off[r]..off[r + 1]].
        let mut off = vec![0usize; before + 1];
        for (_, &r) in top_cells(grid, cells).filter(|&(t, _)| grid.anchor(t) == t) {
            off[r as usize + 1] += 1;
        }
        for r in 0..before {
            off[r + 1] += off[r];
        }
        let mut next = off.clone();
        let mut tiles = vec![0u32; cells.len()];
        for (t, &r) in top_cells(grid, cells).filter(|&(t, _)| grid.anchor(t) == t) {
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
            if below[r] {
                continue;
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
                grid.near(tree[head].0, |t, _| {
                    let other = cells[t] as usize;
                    if cells[t] == HOLE {
                        return;
                    }
                    if other != r {
                        taken[head] |= 1 << (sol[other] - 1);
                    } else if !std::mem::replace(&mut seen[t], true) {
                        tree.push((t, head));
                    }
                });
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
            grid.claim(cells, tree[top].0, id);
            for &(t, up) in &tree[top + 1..] {
                if cells[tree[up].0] == id {
                    grid.claim(cells, t, id);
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
        if grid.slopes > 1 {
            for y in 0..grid.h {
                for x in 0..grid.w {
                    let i = grid.first(x, y);
                    let cut = (grid.cut(x, y).nth() == 0).then_some((i, i + 1));
                    let sides = [cut, grid.across(x, y, key::RIGHT), grid.across(x, y, key::DOWN)];
                    for (slot, (a, b)) in sides.into_iter().enumerate().filter_map(|(k, s)| Some((k / 2, s?))) {
                        if cells[a] != cells[b] {
                            push(cells[a], cells[b], slot, &mut pairs);
                        }
                    }
                }
            }
        }
        for y in (0..grid.h).filter(|_| grid.slopes < 2) {
            for x in 0..row {
                let i = y * row + x;
                if cells[i] == HOLE {
                    continue;
                }
                if x + 1 < row && cells[i] != cells[i + 1] && cells[i + 1] != HOLE {
                    push(cells[i], cells[i + 1], 0, &mut pairs);
                }
                if y + 1 < grid.h
                    && cells[i] != cells[i + row]
                    && cells[i + row] != HOLE
                    && (grid.m == 1 || grid.low(i))
                {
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

pub(super) fn find(parent: &mut [u32], mut r: u32) -> u32 {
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
/// It begins with the regions `first`; `cells` may go on after the grid's.
fn colour(
    grid: &Lattice,
    mut cells: Vec<u32>,
    n: usize,
    c: usize,
    first: Vec<u32>,
    rng: &mut Rng,
) -> (Vec<u32>, Vec<u8>) {
    let adj = Adj::build(grid, &cells, n);
    let full = all(c);
    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut col = vec![0u8; n];
    // Neighbour lists of merged regions (raw ids; resolve through `find`).
    let mut merged: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();

    // Breadth-first order keeps the number of coloured neighbours low.
    let mut order = first;
    order.reserve(n);
    let mut seen = vec![false; n];
    for &r in &order {
        seen[r as usize] = true;
    }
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
    for cell in cells.iter_mut().filter(|c| **c != HOLE) {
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
    /// The region of each tile of `grid`, or [`HOLE`].
    cells: Vec<u32>,
    adj: Adj,
    clue: Vec<bool>,
    sol: Vec<u8>,
    /// Current colour of each region, 0 for none. Clues hold their colour.
    col: Vec<u8>,
    /// One tile of each region, where its clue dot is drawn: the left half
    /// of a whole square if it has one.
    rep: Vec<u32>,
    /// On a surface with holes: the pieces regions are seen in, and by region
    /// whether there are several.
    pieces: Option<Vec<Piece>>,
    wraps: Vec<bool>,
    /// The surface's shape as it is drawn, from the first time it is.
    relief: OnceCell<Relief>,
    /// The regions on the surface's underside, if it is not too large to be
    /// shown as a solid, and that solid while it is.
    under: Vec<u32>,
    body: RefCell<Option<Body>>,
    /// The region under the pointer, if it is in several pieces.
    over: Option<u32>,
    /// Number of adjacent region pairs sharing a colour.
    conflicts: usize,
    /// By region: it has no colour and its neighbours have all of them, and
    /// how many are so.
    stuck: Vec<bool>,
    none_left: usize,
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
        for r in 0..self.col.len() {
            self.check_stuck(r);
        }
    }

    /// Note whether a colour is left for region `r`; only its neighbours are
    /// looked at.
    fn check_stuck(&mut self, r: usize) {
        let mut stuck = self.col[r] == 0 && !self.clue[r];
        if stuck {
            let every = all(self.c);
            let mut has = 0;
            stuck = self.adj.of(r).iter().any(|&nb| {
                if let Some(k) = self.col[nb as usize].checked_sub(1) {
                    has |= 1 << k;
                }
                has == every
            });
        }
        #[cfg(test)]
        let stuck = stuck && !tests::UNMARKED.get();
        self.none_left = self.none_left + stuck as usize - self.stuck[r] as usize;
        self.stuck[r] = stuck;
    }

    fn region_at(&self, x: f32, y: f32) -> Option<u32> {
        self.tile_at(x, y).map(|i| self.cells[i])
    }

    /// The tile at a point, none in a hole.
    fn tile_at(&self, x: f32, y: f32) -> Option<usize> {
        self.grid.tile_at(x, y).filter(|&i| self.cells[i] != HOLE)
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
                    if carries || r == HOLE || !self.takes(r, p.colour) {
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
            if self.cells[to] != self.cells[from] && self.cells[to] != HOLE {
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
            let mut to = self.grid.step(i, code);
            // Over a hole; none is at the board's edge.
            while self.cells[to] == HOLE {
                to = self.grid.step(to, code);
            }
            return self.go(i, to);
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
                for x in x0..x1 {
                    if self.grid.leads((x, y), (x0, y0)) {
                        for i in [self.grid.first(x, y), self.grid.first(x, y) + 1] {
                            if self.cells[i] == region {
                                self.outline_half(i, width, t, c);
                            }
                        }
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

    /// [`MapGame::outline`] for one triangle of the region.
    fn outline_half(&self, i: usize, width: f32, t: &Theme, c: &mut Canvas) {
        let corners = self.grid.triangle(i);
        let (mx, my) = middle(&corners);
        // Each side in pieces one square long, but the slanting one whole, and
        // whether another region is over the piece.
        let pieces = |k: usize| {
            let ((ax, ay), (bx, by)) = (corners[k], corners[(k + 1) % 3]);
            if k == 1 { 1 } else { ((bx - ax).abs() + (by - ay).abs()) as usize }
        };
        let piece = |k: usize, nth: usize| {
            let ((ax, ay), (bx, by)) = (corners[k], corners[(k + 1) % 3]);
            let at = |nth: usize| {
                let f = nth as f32 / pieces(k) as f32;
                (ax + (bx - ax) * f, ay + (by - ay) * f)
            };
            (at(nth), at(nth + 1))
        };
        let is_border = |k: usize, nth: usize| {
            let over = if k == 1 {
                Some(i ^ 1)
            } else {
                let ((ax, ay), (bx, by)) = piece(k, nth);
                // The square on this side of the piece.
                let nudge = |a: f32, b: f32, to: f32| if a == b { a + (to - a).signum() * 0.5 } else { (a + b) / 2.0 };
                let (x, y) = (nudge(ax, bx, mx), nudge(ay, by, my));
                let arrow = match k {
                    0 if mx < ax => key::RIGHT,
                    0 => key::LEFT,
                    _ if my < ay => key::DOWN,
                    _ => key::UP,
                };
                self.grid.beside(self.grid.first(x as usize, y as usize) + i % 2, arrow)
            };
            over.is_none_or(|o| self.cells[o] != self.cells[i])
        };
        for (nth, colour) in [t.accent, t.cell].into_iter().enumerate() {
            let d = width * [0.5, 1.375][nth];
            let width = if nth == 0 { width } else { width * 0.75 };
            let inner = inset(&corners, d);
            for k in 0..3 {
                for nth in (0..pieces(k)).filter(|&nth| is_border(k, nth)) {
                    let (from, to) = piece(k, nth);
                    // Into the tile, at right angles to the edge.
                    let length = (to.0 - from.0).hypot(to.1 - from.1);
                    let (nx, ny) = ((from.1 - to.1) / length, (to.0 - from.0) / length);
                    let side = d * ((mx - from.0) * nx + (my - from.1) * ny).signum();
                    // At a corner to where the next border's line is, else as far as the edge goes.
                    let along = |(x, y): (f32, f32)| (x + nx * side, y + ny * side);
                    let (before, after) = ((k + 2) % 3, (k + 1) % 3);
                    let a = if nth == 0 && is_border(before, pieces(before) - 1) { inner[k] } else { along(from) };
                    let b = if nth + 1 == pieces(k) && is_border(after, 0) { inner[after] } else { along(to) };
                    c.line(a.0, a.1, b.0, b.1, width, colour);
                }
            }
        }
    }

    /// The cursor's frame: round its square, or inside its triangle.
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
        let corners = self.grid.triangle(i);
        let [(ax, ay), (_, by), (bx, _)] = corners;
        if ax.min(bx) > v.x1 || ay.min(by) > v.y1 || ax.max(bx) < v.x0 || ay.max(by) < v.y0 {
            return;
        }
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
        self.check_stuck(r as usize);
        for i in self.adj.off[r as usize]..self.adj.off[r as usize + 1] {
            self.check_stuck(self.adj.list[i as usize] as usize);
        }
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
        self.fill_of(region, t, left, colour_of, tint)
    }

    /// The same with the shared colours as `shade` gives them, mixed by `tint`.
    fn fill_of(
        &self,
        region: u32,
        t: &Theme,
        left: f32,
        shade: impl Fn(usize) -> u32,
        tint: fn(u32, u32, u32, u32) -> u32,
    ) -> u32 {
        let own = |k: u8| match k {
            0 => t.cell,
            k => shade(k as usize - 1),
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
        if self.stuck[region as usize] {
            return t.err_bg;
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

    /// What shows that the board bends down at its edges and holes: the line's
    /// colour creeps into cells there, and borders go on over the edge.
    /// Where the board is in relief the shading has come down to there already.
    fn draw_rims(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32, lit: Option<&Lit>) {
        const BANDS: [(f32, u32); 3] = [(0.36, 1), (0.22, 2), (0.1, 3)];
        const BEYOND: f32 = 0.2;
        let (x0, y0, x1, y1, _) = v.cells(self.w, self.h);
        let at = |x: usize, y: usize| -> Option<u32> {
            let inside = x < self.w && y < self.h;
            inside.then(|| self.cells[y * self.w + x]).filter(|&r| r != HOLE)
        };
        for y in y0..y1 {
            for x in x0..x1 {
                let Some(r) = at(x, y) else { continue };
                let (fx, fy) = (x as f32, y as f32);
                let open = [
                    at(x.wrapping_sub(1), y).is_none(),
                    at(x + 1, y).is_none(),
                    at(x, y.wrapping_sub(1)).is_none(),
                    at(x, y + 1).is_none(),
                ];
                if open == [false; 4] {
                    continue;
                }
                let fill = lit.and_then(|l| l.colour(x, y)).unwrap_or_else(|| self.fill(r, t, left));
                for &(d, part) in if lit.is_some() { &BANDS[..0] } else { &BANDS[..] } {
                    let colour = tint(t.grid_bold, fill, part, 8);
                    if open[0] {
                        c.rect(fx, fy, d, 1.0, colour);
                    }
                    if open[1] {
                        c.rect(fx + 1.0 - d, fy, d, 1.0, colour);
                    }
                    if open[2] {
                        c.rect(fx, fy, 1.0, d, colour);
                    }
                    if open[3] {
                        c.rect(fx, fy + 1.0 - d, 1.0, d, colour);
                    }
                }
                // Of two cells side by side at the same edge the second draws.
                let border = |o: Option<u32>| o.is_some_and(|o| o != r);
                if x > 0 && border(at(x - 1, y)) {
                    if open[2] && at(x - 1, y.wrapping_sub(1)).is_none() {
                        c.line(fx, fy, fx, fy - BEYOND, 0.06, t.grid_bold);
                    }
                    if open[3] && at(x - 1, y + 1).is_none() {
                        c.line(fx, fy + 1.0, fx, fy + 1.0 + BEYOND, 0.06, t.grid_bold);
                    }
                }
                if y > 0 && border(at(x, y - 1)) {
                    if open[0] && at(x.wrapping_sub(1), y - 1).is_none() {
                        c.line(fx, fy, fx - BEYOND, fy, 0.06, t.grid_bold);
                    }
                    if open[1] && at(x + 1, y - 1).is_none() {
                        c.line(fx + 1.0, fy, fx + 1.0 + BEYOND, fy, 0.06, t.grid_bold);
                    }
                }
            }
        }
    }

    /// Stripes over the regions a drag holds: what they show is not yet set.
    fn stripes(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let Some(p) = self.press.as_ref().filter(|p| !p.held.is_empty()) else { return };
        let (x0, y0, x1, y1, _) = v.cells(self.w, self.h);
        let colour = match p.colour {
            0 => t.cell,
            k => colour_of(k as usize - 1),
        };
        self.hatch((x0..x1, y0..y1), 1.0, (1.0, colour), c, |r| p.seen.contains(&r));
    }

    /// Lines across the regions that no colour is left for, running down where
    /// a drag's stripes run up, and thinner: in the mistakes' colour, which
    /// borders have only where colours clash.
    fn hatch_stuck(&self, v: &View, t: &Theme, c: &mut Canvas) {
        if self.none_left == 0 {
            return;
        }
        let (x0, y0, x1, y1, _) = v.cells(self.w, self.h);
        let held = |r: u32| self.press.as_ref().is_some_and(|p| p.seen.contains(&r));
        self.hatch((x0..x1, y0..y1), -1.0, (0.6, t.err), c, |r| self.stuck.get(r as usize) == Some(&true) && !held(r));
    }

    /// A line across each tile in view of the regions `wanted`, rising or
    /// (`slope` -1) falling, `thick` times as thick as a drag's stripes.
    fn hatch(
        &self,
        (xs, ys): (Range<usize>, Range<usize>),
        slope: f32,
        (thick, colour): (f32, u32),
        c: &mut Canvas,
        wanted: impl Fn(u32) -> bool,
    ) {
        for y in ys {
            for i in self.grid.first(xs.start, y)..self.grid.first(xs.end, y) {
                if !wanted(self.cells[i]) {
                    continue;
                }
                let (x, _) = self.grid.square(i);
                let (x, y) = (x as f32, y as f32);
                let mut line = |mx: f32, my: f32, d: f32, width: f32| {
                    c.line(mx - d, my + slope * d, mx + d, my - slope * d, width * thick, colour);
                };
                if self.grid.m == 1 {
                    let (a, b) = if slope > 0.0 { (y + 0.86, y + 0.14) } else { (y + 0.14, y + 0.86) };
                    c.line(x + 0.14, a, x + 0.86, b, 0.2 * thick, colour);
                } else if let Some((mx, my, d)) = self.grid.part(i) {
                    line(mx, my, d, 1.2 * d);
                } else if self.grid.length(i) == 1 {
                    let (mx, my) = middle(&self.grid.triangle(i));
                    line(mx, my, 0.1, 0.12);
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

    fn hover(&mut self, at: Option<(f32, f32)>) -> bool {
        let over = at.filter(|_| self.pieces.is_some()).and_then(|(x, y)| self.region_at(x, y));
        // On the solid also one that goes on underneath.
        let below = |r: u32| self.body.borrow().as_ref().is_some_and(|b| b.below[r as usize]);
        let over = over.filter(|&r| self.wraps[r as usize] || below(r));
        std::mem::replace(&mut self.over, over) != over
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
                let hidden = self.cursor.pointer(self.tile_at(x, y));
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
        if self.none_left > 0 {
            let regions = if self.none_left == 1 { "region" } else { "regions" };
            s.push_str(&format!(", {} {regions} with no colour left", self.none_left));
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

    fn solid(&self) -> Option<&dyn Solid> {
        self.pieces.is_some().then_some(self)
    }

    fn anim_ms(&self) -> u32 {
        if self.faded.is_empty() { 0 } else { FADE_MS }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

impl MapGame {
    /// Do something with the solid, which is made if it is not there.
    fn with_body<T>(&self, act: impl FnOnce(&mut Body) -> T) -> T {
        let make = || {
            let pieces = self.pieces.as_deref().unwrap_or_default();
            Body::new(&self.cells, &self.under, (self.w, self.h), self.col.len(), pieces)
        };
        act(self.body.borrow_mut().get_or_insert_with(make))
    }

    /// The point of the board where a press does what one on a cell of the solid's face does:
    /// there, or of a region's cell underneath, where the region is on top.
    fn point_for(&self, body: &Body, face: usize, cell: usize) -> Spot {
        let part = body.faces[face][cell];
        let at = if self.cells[cell] == part { cell } else { self.rep[part as usize] as usize };
        Spot { x: (at % self.w) as f32 + 0.5, y: (at / self.w) as f32 + 0.5, part }
    }

    /// The regions with a frame round them, as [`MapGame::paint`] draws them.
    fn framed(&self, body: &Body) -> [Option<u32>; 2] {
        let source = self.press.as_ref().filter(|p| !p.stayed && self.carries(p)).map(|p| p.region);
        let under = body.cursor.map(|i| body.faces[1][i]);
        let cursor = under.or_else(|| self.cursor.cell().map(|i| self.cells[i]));
        [source, cursor.or(self.over.filter(|_| source.is_none()))]
    }

    /// How every cell of both faces looks, and the fills' colours.
    fn looks(&self, body: &Body, t: &Theme, shades: &[u32], left: f32, px: f32) -> (Vec<Look>, Fills) {
        let (w, h) = (self.w, self.h);
        let mut fills = Fills::default();
        let few = self.c <= NUMBERED_ABOVE;
        let shade = |k: usize| shades.get(k).copied().unwrap_or_else(|| colour_of(k));
        let framed = self.framed(body);
        let held = self.press.as_ref().filter(|p| !p.held.is_empty());
        let regions: Vec<Look> = (0..self.col.len() as u32)
            .map(|r| {
                let fill = self.fill_of(r, t, left, shade, blend);
                let kind = if fill == t.cell { 2 } else { !few as usize };
                let mut marks = if framed.contains(&Some(r)) { is::FRAMED } else { 0 };
                if held.is_some_and(|p| p.seen.contains(&r)) {
                    marks |= is::HELD;
                } else if self.stuck[r as usize] {
                    marks |= is::STUCK;
                }
                Look { fill: fills.number(fill, kind), marks }
            })
            .collect();
        let mut looks = vec![Look::default(); 2 * w * h];
        for (cells, looks) in body.faces.iter().zip(looks.chunks_mut(w * h)) {
            for i in (0..w * h).filter(|&i| cells[i] != HOLE) {
                let r = cells[i];
                looks[i] = Look { fill: regions[r as usize].fill, marks: looks[i].marks | regions[r as usize].marks };
                let mut meet = |j: usize, here: u16, there: u16| {
                    if cells[j] != r && cells[j] != HOLE {
                        let own = self.col[r as usize];
                        let both = if own != 0 && own == self.col[cells[j] as usize] { is::CLASH } else { 0 };
                        looks[i].marks |= here * (is::BORDER | both);
                        looks[j].marks |= there * (is::BORDER | both);
                    }
                };
                if i % w + 1 < w {
                    meet(i + 1, 2, 1);
                }
                if i + w < w * h {
                    meet(i + w, 8, 4);
                }
            }
        }
        let numbered = self.numbered(px);
        for (face, marks) in [self.pieces.as_ref(), Some(&body.marks)].into_iter().enumerate() {
            for p in marks.into_iter().flatten().filter(|p| self.clue[p.region as usize]) {
                let aside = numbered && self.col[p.region as usize] != 0;
                looks[face * w * h + p.cell as usize].marks |= if aside { is::GIVEN_ASIDE } else { is::GIVEN };
            }
        }
        let cursor = body.cursor.map(|i| w * h + i).or(self.cursor.cell());
        if let Some(i) = cursor {
            looks[i].marks |= is::CURSOR;
        }
        (looks, fills)
    }

    /// Whether coloured regions of the solid have their colour's number where a cell is so large.
    fn numbered(&self, px: f32) -> bool {
        self.c > NUMBERED_ABOVE && px >= NUMBER_PIXELS
    }

    /// Where an arrow (or W, A, S, D, one cell) leads from a cell of the underside.
    fn go_below(&self, cells: &[u32], from: usize, code: u32, one: bool) -> usize {
        let mut to = from;
        let mut best = from;
        while let Some(next) = self.grid.beside(to, code) {
            to = next;
            if cells[to] == HOLE {
                continue;
            }
            best = to;
            if one || cells[to] != cells[from] {
                break;
            }
        }
        best
    }
}

impl Solid for MapGame {
    fn refusal(&self) -> Option<String> {
        let count = self.w * self.h;
        (count > MOST_CELLS)
            .then(|| format!("3D is for boards of up to {MOST_CELLS} cells; this one has {count}, too many to turn"))
    }

    fn show(&self, on: bool) {
        if !on {
            *self.body.borrow_mut() = None;
        } else if self.refusal().is_none() {
            self.with_body(|_| ());
        }
    }

    fn paint(&self, turn: &Turn, frame: &Frame, t: &Theme, shades: &[u32], at: f32, pixels: &mut Vec<u32>) {
        pixels.clear();
        if self.refusal().is_some() {
            return;
        }
        self.with_body(|body| {
            body.shoot(turn, frame);
            let (looks, fills) = self.looks(body, t, shades, (1.0 - at).clamp(0.0, 1.0), frame.scale as f32);
            let held = match self.press.as_ref().map_or(0, |p| p.colour) {
                0 => t.cell,
                k => shades.get(k as usize - 1).copied().unwrap_or_else(|| colour_of(k as usize - 1)),
            };
            body.shade(&looks, &Paints { theme: t, fills: fills.list, held, given: GIVEN_DOT }, pixels);
        });
    }

    fn draw_over(&self, turn: &Turn, scale: f32, t: &Theme, c: &mut Canvas) {
        if self.refusal().is_some() {
            return;
        }
        self.with_body(|body| {
            for (face, marks) in [self.pieces.as_ref(), Some(&body.marks)].into_iter().enumerate() {
                for p in marks.into_iter().flatten() {
                    let colour = self.col[p.region as usize];
                    let lettered = colour == 0 && p.name > 0;
                    if !lettered && (colour == 0 || !self.numbered(scale)) {
                        continue;
                    }
                    let Some(([x, y], size)) = body.middle_of(turn, face, p.cell as usize) else { continue };
                    let name = if lettered { map_surface::letters(p.name) } else { colour.to_string() };
                    let size = size * [0.66, 0.54, 0.42][name.len().min(3) - 1];
                    // Too small to read, or seen from the side.
                    if size * scale >= 5.0 {
                        c.text(x, y + 0.04 * size, size, if lettered { t.ink } else { GIVEN_DOT }, &name);
                    }
                }
            }
            // Where cells are tiny the cursor's frame is larger than its cell.
            let cursor = body.cursor.map(|i| (1, i)).or(self.cursor.cell().map(|i| (0, i)));
            if let Some((face, i)) = cursor.filter(|_| scale < 12.0)
                && let Some(([x, y], _)) = body.middle_of(turn, face, i)
            {
                c.ring(x, y, 7.0 / scale, 2.0 / scale, t.accent);
                c.ring(x, y, 5.5 / scale, 1.0 / scale, t.cell);
            }
        });
    }

    fn hit(&self, turn: &Turn, x: f32, y: f32, press: bool) -> Option<Spot> {
        if self.refusal().is_some() {
            return None;
        }
        self.with_body(|body| {
            let at = body.hit(turn, x, y);
            if press {
                body.cursor = None;
                if let Some((1, cell)) = at {
                    body.last = cell;
                }
            }
            at.map(|(face, cell)| self.point_for(body, face, cell))
        })
    }

    fn place(&self, turn: &Turn, x: f32, y: f32) -> (f32, f32) {
        if self.refusal().is_some() { (x, y) } else { self.with_body(|body| body.place(turn, x, y)) }
    }

    /// Arrows go by what is seen: to the right on the screen, though the board
    /// may be seen from behind. There the cursor is one of the underside.
    fn typed(&self, turn: &Turn, code: u32) -> Typed {
        if self.refusal().is_some() {
            return Typed::Key(code);
        }
        let (across, down) = (turn.yaw.cos() < 0.0, turn.pitch.cos() < 0.0);
        let letter = char::from_u32(code).map_or(' ', |ch| ch.to_ascii_lowercase());
        let arrow = match (code, letter) {
            (key::LEFT..=key::DOWN, _) => Some(code),
            (_, 'a') => Some(key::LEFT),
            (_, 'w') => Some(key::UP),
            (_, 'd') => Some(key::RIGHT),
            (_, 's') => Some(key::DOWN),
            _ => None,
        };
        let one = arrow.is_some_and(|arrow| arrow != code);
        let arrow = arrow.map(|arrow| match arrow {
            key::LEFT if across => key::RIGHT,
            key::RIGHT if across => key::LEFT,
            key::UP if down => key::DOWN,
            key::DOWN if down => key::UP,
            _ => arrow,
        });
        self.with_body(|body| {
            let clicks = [key::ENTER, key::BACKSPACE].contains(&code) || letter == 'x';
            if !turn.behind() {
                body.cursor = None;
                let step = |arrow: u32| b"awds"[(arrow - key::LEFT) as usize] as u32;
                return Typed::Key(arrow.map_or(code, |arrow| if one { step(arrow) } else { arrow }));
            }
            if arrow.is_none() && !clicks {
                return Typed::Key(code);
            }
            let Some(at) = body.cursor else {
                body.cursor = Some(body.last);
                return Typed::Seen(true);
            };
            if let Some(arrow) = arrow {
                body.last = self.go_below(&body.faces[1], at, arrow, one);
                body.cursor = Some(body.last);
                return Typed::Seen(body.last != at);
            }
            let Spot { x, y, .. } = self.point_for(body, 1, at);
            Typed::Click(x, y, if code == key::ENTER { Button::Left } else { Button::Right })
        })
    }
}

impl MapGame {
    /// The board with `left` of the last change of colour still to go.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        // On a surface with holes the cells have light and shade.
        let px = if c.shown > 0.0 { c.shown } else { v.scale };
        let relief =
            (self.pieces.is_some() && !c.plain).then(|| self.relief.get_or_init(|| Relief::new(&self.cells, w, h)));
        let few = self.c <= NUMBERED_ABOVE;
        let lit = relief.map(|r| r.lit(&self.cells, (x0..x1, y0..y1, s), px, (few, t), |r| self.fill(r, t, left)));
        // Fills: one rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let row = &self.cells[self.grid.first(0, y)..self.grid.first(w, y)];
            let shade = |x: usize| match row[x * self.grid.m] {
                HOLE => t.bg,
                r => lit.as_ref().and_then(|l| l.colour(x, y)).unwrap_or_else(|| self.fill(r, t, left)),
            };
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
            // The squares have their first half's colour so far; the other one
            // goes over it, so that nothing else shows through the cut.
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = self.grid.first(x, y);
                    if self.cells[i] == self.cells[i + 1] || !self.grid.leads((x, y), (x0, y0)) {
                        continue;
                    }
                    let colour = self.fill(self.cells[i + 1], t, left);
                    if colour != self.fill(self.cells[i], t, left) {
                        let [p, q, r] = self.grid.triangle(i + 1);
                        c.tri(p, q, r, colour);
                    }
                }
            }
        }
        if s == 1 && v.scale >= 4.0 {
            if let Some((relief, lit)) = relief.zip(lit.as_ref()) {
                lit.draw_fine(c);
                relief.draw_net(lit, v, px, c);
            }
            self.hatch_stuck(v, t, c);
            self.stripes(v, t, c);
            if self.pieces.is_some() {
                self.draw_rims(v, t, c, left, lit.as_ref());
            }
            // Borders, merged into runs. kind 1: plain, 2: two equal colours meet,
            // 3: a hole's outline.
            let kind = |a: u32, b: u32| -> u8 {
                if a == b {
                    0
                } else if a == HOLE || b == HOLE {
                    3
                } else if self.col[a as usize] != 0 && self.col[a as usize] == self.col[b as usize] {
                    2
                } else {
                    1
                }
            };
            let style = |k: u8| match k {
                2 => (0.22, t.err),
                3 => (0.07, t.grid_bold),
                _ => (0.06, t.grid_bold),
            };
            let at = |a: usize, b: usize| kind(self.cells[a], self.cells[b]);
            let side = |x: usize, y: usize, arrow: u32| self.grid.across(x, y, arrow).map_or(0, |(a, b)| at(a, b));
            let level = |x: usize, y: usize| side(x, y - 1, key::DOWN);
            let upright = |x: usize, y: usize| side(x - 1, y, key::RIGHT);
            if self.grid.m == 2 {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = self.grid.first(x, y);
                        let k = at(i, i + 1);
                        if k != 0 && self.grid.leads((x, y), (x0, y0)) {
                            let (width, colour) = style(k);
                            let [_, (ax, ay), (bx, by)] = self.grid.triangle(i);
                            let length = self.grid.length(i);
                            // At the board's edge its square end would stick out of the frame.
                            let trim = |px: f32, py: f32, to: (f32, f32)| {
                                let edge = px == 0.0 || py == 0.0 || px == w as f32 || py == h as f32;
                                let whole = match length {
                                    1 => std::f32::consts::FRAC_1_SQRT_2,
                                    k => 1.0 / 1f32.hypot(k as f32),
                                };
                                let d = if edge { width * 0.5 * whole } else { 0.0 };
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
                let row = self.grid.first(x0, y)..self.grid.first(x1, y);
                let first = self.pieces.as_ref().map(|p| p.partition_point(|p| (p.cell as usize) < row.start));
                let mut marked = self.pieces.iter().flatten().skip(first.unwrap_or(0)).peekable();
                for i in row {
                    let r = self.cells[i] as usize;
                    // On a surface with holes each piece has its marks.
                    let piece = marked.next_if(|p| p.cell == i as u32);
                    if piece.is_none() && (self.pieces.is_some() || self.rep[r] != i as u32) {
                        continue;
                    }
                    if let Some(p) = piece.filter(|p| p.name > 0 && self.col[r] == 0) {
                        let (x, _) = self.grid.square(i);
                        let name = map_surface::letters(p.name);
                        let size = [0.66, 0.54, 0.42][name.len().min(3) - 1];
                        c.text(x as f32 + 0.5, y as f32 + 0.54, size, t.ink, &name);
                    }
                    let (x, _) = self.grid.square(i);
                    let (fx, fy) = (x as f32, y as f32);
                    // In a lone triangle everything is smaller.
                    let half = self.grid.m == 2 && self.cells[i ^ 1] != self.cells[i];
                    let size = if half { HALF_NUMBER } else { 0.62 };
                    let numbered = self.c > NUMBERED_ABOVE && shown * size >= NUMBER_PIXELS * 0.62;
                    let number = if numbered { self.col[r] } else { 0 };
                    let ((mx, my), (px, py), small) = if half {
                        let corners = self.grid.triangle(i);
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
        } else if let Some(r) = self.over.filter(|_| self.press.as_ref().is_none_or(|p| p.stayed)) {
            self.outline(r, v, t, c);
        }
        self.draw_cursor(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PALETTE, Play, Saved};

    thread_local! {
        /// No region is taken to be without a colour: for the pictures of play
        /// whose hashes were taken before such regions were marked.
        pub(super) static UNMARKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn make(w: usize, h: usize, n: usize, c: usize, seed: u64) -> (Adj, Vec<u8>, Vec<bool>, usize) {
        let mut rng = Rng::new(seed);
        let grid = Lattice::new(w, h, 0, 0);
        let cells = grow(&grid, n, &mut rng);
        let start = rng.below(n) as u32;
        let (cells, sol) = colour(&grid, cells, n, c, vec![start], &mut rng);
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
        assert_eq!(n("w=10,h=10,n=500"), "w=10,h=10,n=50,c=4,s=0,surface=flat");
        assert_eq!(n("w=5,h=5"), "w=5,h=5,n=12,c=4,s=0,surface=flat");
        assert_eq!(n("w=10,h=10,n=30"), "w=10,h=10,n=30,c=4,s=0,surface=flat");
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
                    for (s, seed) in (0..40).map(|i| ([0, 1, 2, 4, 8][i / 8], i % 8)) {
                        let n = n.min(most_regions(w, h, s));
                        let params = format!("w={w},h={h},n={n},c={c},s={s}");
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
                                for o in [key::LEFT, key::RIGHT, key::UP, key::DOWN]
                                    .into_iter()
                                    .filter_map(|a| game.grid.beside(t, a))
                                {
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

    /// FNV-1a of a map's board, of pictures of it after some play, and of the
    /// save of that play, named as it was then.
    fn values(params: &str) -> [u64; 3] {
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
        let mut old = save.clone();
        if let Some(at) = save.windows(4).position(|s| s == b",m=1") {
            let length = save.windows(3).position(|s| s == b"map").unwrap() + 3;
            old.drain(at..at + 4);
            old[length] -= 4;
        }
        let sum = old[5..].iter().fold(0x811C_9DC5_u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
        old[1..5].copy_from_slice(&sum.to_le_bytes());
        assert_eq!(Saved::parse(&old).unwrap().resume(&desc).unwrap().save(), save);
        [hash(desc), hash(pictures), hash(old)]
    }

    /// Boards, pictures and saves of maps with square borders are what they
    /// were before borders could be diagonal, and those with diagonal ones what
    /// they were before there were other slopes (values taken then).
    #[test]
    fn square_and_diagonal_maps_are_what_they_were() {
        UNMARKED.set(true);
        const WERE: [(&str, [u64; 3]); 8] = [
            ("", [14987902855245725401, 11672313181926378367, 9451385184279869376]),
            ("w=20,h=15,n=30,c=4", [5287363852922757136, 342709975979765357, 4961464530580559366]),
            ("w=47,h=31,n=300,c=20", [13356721518801962588, 10632107582016509337, 11519575853479635864]),
            ("w=200,h=140,n=4000,c=6", [10085417928328310440, 8077391406413962295, 2874706343004718632]),
            ("m=2", [1708835264979662812, 5928305144079962968, 2473345753657271290]),
            ("w=20,h=15,n=30,c=3,m=2", [2572409548572963732, 9566484073504320137, 13308822385596108392]),
            ("w=47,h=31,n=300,c=20,m=2", [1560942936097816583, 16247208941312192547, 13477086128524955331]),
            ("w=200,h=140,n=4000,c=6,m=2", [4516462001412272416, 12080127115483093473, 107672787162296879]),
        ];
        for (params, were) in WERE {
            assert_eq!(values(params), were, "{params}");
        }
        assert_eq!(values("w=20,h=15,n=30,c=3,s=1"), WERE[5].1);
    }

    /// The setting's old form, m, is read in addresses and saves.
    #[test]
    fn the_old_key_of_the_slopes_is_read() {
        for (old, new) in [("m=1", "s=0"), ("m=2", "s=1"), ("m=0", "s=0"), ("m=99", "s=8"), ("", "s=0")] {
            assert_eq!(crate::normalize("map", old), crate::normalize("map", new));
        }
        let params = Params::parse(&SPEC, "w=9,h=9,m=2").unwrap();
        assert_eq!(params.encode(), "w=9,h=9,n=40,c=4,s=1,surface=flat");
        assert_eq!(params.stable(), "w=9,h=9,n=40,c=4,m=2");
        assert_eq!(params.kept(), "w=9,h=9,n=40,c=4,m=2");
        assert_eq!(Params::parse(&SPEC, "w=9,h=9,m=1").unwrap().stable(), "w=9,h=9,n=40,c=4");
    }

    /// Triangles of every slope: their edges cut up at the grid's corners.
    fn unit_edges(grid: &Lattice) -> std::collections::BTreeMap<[(i32, i32); 2], Vec<usize>> {
        let mut edges = std::collections::BTreeMap::new();
        for t in (0..grid.tiles()).filter(|&t| grid.anchor(t) == t) {
            let corners = grid.triangle(t).map(|(x, y)| (x as i32, y as i32));
            for k in 0..3 {
                let ((ax, ay), (bx, by)) = (corners[k], corners[(k + 1) % 3]);
                let pieces = if k == 1 { 1 } else { (bx - ax).abs() + (by - ay).abs() };
                let at = |i: i32| (ax + (bx - ax) * i / pieces, ay + (by - ay) * i / pieces);
                for i in 0..pieces {
                    let mut edge = [at(i), at(i + 1)];
                    edge.sort();
                    edges.entry(edge).or_insert_with(Vec::new).push(t);
                }
            }
        }
        edges
    }

    /// The slope of a border, its run and rise made positive, and whether it falls.
    fn slope([a, b]: [(i32, i32); 2]) -> (i32, i32, bool) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        (dx.abs(), dy.abs(), dx * dy > 0)
    }

    /// Regions are whole, the neighbours are those that share an edge, all by
    /// the triangles' corners alone, and the borders have all the slopes asked
    /// for and no other.
    #[test]
    fn slanting_borders_have_the_slopes_asked_for() {
        for s in 1..=MAX_SLOPE {
            let mut slopes = std::collections::BTreeSet::new();
            for seed in 0..20 {
                let c = 3 + seed % 4;
                let params = format!("w=30,h=20,n={},c={c},s={s}", 40 + 5 * seed);
                let game = parse(&crate::generate("map", &params, &seed.to_string()).unwrap()).unwrap();
                let (grid, n) = (&game.grid, game.sol.len());
                let mut parent = vec![0; grid.tiles()];
                for (t, p) in parent.iter_mut().enumerate() {
                    *p = grid.anchor(t) as u32;
                    assert_eq!(game.cells[t], game.cells[grid.anchor(t)]);
                }
                let mut near = vec![std::collections::BTreeSet::new(); n];
                for (edge, tiles) in unit_edges(grid) {
                    let outer = (0..2).any(|k| {
                        let at = |p: (i32, i32)| if k == 0 { p.0 } else { p.1 };
                        let end = [grid.w, grid.h][k] as i32;
                        at(edge[0]) == at(edge[1]) && (at(edge[0]) == 0 || at(edge[0]) == end)
                    });
                    assert_eq!(tiles.len(), 2 - outer as usize, "{params}: {edge:?}");
                    let [a, b] = tiles[..] else { continue };
                    let (p, q) = (game.cells[a], game.cells[b]);
                    if p == q {
                        let (a, b) = (find(&mut parent, a as u32), find(&mut parent, b as u32));
                        parent[a as usize] = b;
                    } else {
                        near[p as usize].insert(q);
                        near[q as usize].insert(p);
                        slopes.insert(slope(edge));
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
                if c <= 4 {
                    assert!(deducible(&game.adj, &game.sol, &game.clue, c));
                }
            }
            let mut want = std::collections::BTreeSet::from([(1, 0, false), (0, 1, false)]);
            for k in 1..=s as i32 {
                want.extend([(1, k, true), (1, k, false), (k, 1, true), (k, 1, false)]);
            }
            assert_eq!(slopes, want, "s={s}");
        }
    }

    /// What the corners of the triangles say of a point is what a click there
    /// finds and what is drawn there; the lines drawn are the regions' borders.
    #[test]
    fn slanting_borders_are_where_they_are_drawn() {
        for s in 2..=MAX_SLOPE {
            let desc = crate::generate("map", &format!("w=23,h=17,n=70,c=6,s={s}"), "drawn").unwrap();
            let mut game = parse(&desc).unwrap();
            game.apply(game.solve_move());
            let (w, h) = game.size();
            // The whole board, and a view that begins within rectangles.
            for (x0, y0, x1, y1) in [(0.0, 0.0, w, h), (7.0, 5.0, 16.0, 12.0)] {
                let mut c = Canvas::default();
                game.draw(&View { x0, y0, x1, y1, scale: 20.0 }, &Theme::LIGHT, &mut c);
                let mut rng = Rng::new(s as u64);
                let points: Vec<(f32, f32)> = (0..3000)
                    .map(|_| (rng.below(9000) as f32 / 1000.0 + 7.0, rng.below(7000) as f32 / 1000.0 + 5.0))
                    .collect();
                // Twice the area left of the way from a to b, over its length.
                let off = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
                    ((b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)) / (b.0 - a.0).hypot(b.1 - a.1)
                };
                let inside = |p, q: &[(f32, f32)]| {
                    let d = [off(p, q[0], q[1]), off(p, q[1], q[2]), off(p, q[2], q[0])];
                    let side = d[0].signum();
                    // None: too near an edge to say.
                    if d.iter().any(|d| d.abs() < 0.001) { None } else { Some(d.iter().all(|d| d.signum() == side)) }
                };
                let mut drawn = vec![0u32; points.len()];
                let mut lines = std::collections::BTreeSet::new();
                let mut i = 0;
                while i < c.cmds.len() {
                    let a = &c.cmds[i..];
                    for (k, &(x, y)) in points.iter().enumerate() {
                        if a[0] == 1.0 && x >= a[1] && x < a[1] + a[3] && y >= a[2] && y < a[2] + a[4] {
                            drawn[k] = a[5] as u32;
                        }
                        if a[0] == 6.0 {
                            match inside((x, y), &[(a[1], a[2]), (a[3], a[4]), (a[5], a[6])]) {
                                Some(true) => drawn[k] = a[7] as u32,
                                Some(false) => {}
                                None => drawn[k] = u32::MAX,
                            }
                        }
                    }
                    if a[0] == 2.0 && a[1] != a[3] && a[2] != a[4] {
                        let mut ends = [(a[1], a[2]), (a[3], a[4])].map(|(x, y)| (x.round() as i32, y.round() as i32));
                        ends.sort();
                        lines.insert(ends);
                    }
                    i += [0, 6, 7, 5, 7, 6, 8][a[0] as usize];
                }
                for (k, &(x, y)) in points.iter().enumerate() {
                    let t = game.grid.tile_at(x, y).unwrap();
                    assert_ne!(inside((x, y), &game.grid.triangle(t)), Some(false), "s={s}: ({x}, {y}) in {t}");
                    let want = game.fill(game.cells[t], &Theme::LIGHT, 0.0);
                    assert!(drawn[k] == u32::MAX || drawn[k] == want, "s={s}: the colour at ({x}, {y})");
                }
                let mut borders = std::collections::BTreeSet::new();
                for (edge, tiles) in unit_edges(&game.grid) {
                    let [(ax, ay), (bx, by)] = edge.map(|(x, y)| (x as f32, y as f32));
                    let seen = ax.min(bx) < x1 && ax.max(bx) > x0 && ay.min(by) < y1 && ay.max(by) > y0;
                    if let [a, b] = tiles[..]
                        && seen
                        && ax != bx
                        && ay != by
                        && game.cells[a] != game.cells[b]
                    {
                        borders.insert(edge);
                    }
                }
                assert!(lines == borders, "s={s}");
            }
        }
    }

    /// W, A, S and D reach every triangle and leave none without a step.
    #[test]
    fn letters_reach_every_triangle() {
        for s in 1..=MAX_SLOPE {
            for (w, h) in [(2, 2), (2, 9), (9, 2), (13, 11)] {
                for paving in 0..10 {
                    let grid = Lattice::new(w, h, s, paving);
                    for start in [0, grid.tiles() / 2, grid.tiles() - 1] {
                        let mut seen = vec![false; grid.tiles()];
                        let mut reached = HashSet::new();
                        let mut todo = vec![start];
                        while let Some(t) = todo.pop() {
                            if std::mem::replace(&mut seen[t], true) {
                                continue;
                            }
                            reached.insert(grid.anchor(t));
                            todo.extend([key::LEFT, key::RIGHT, key::UP, key::DOWN].map(|a| grid.step(t, a)));
                        }
                        let all = (0..grid.tiles()).filter(|&t| grid.anchor(t) == t).count();
                        assert_eq!(reached.len(), all, "s={s}, {w}x{h}, paving {paving}, from {start}");
                    }
                }
            }
        }
    }

    /// The outline of a region runs along its whole border, inside it.
    #[test]
    fn a_region_of_triangles_is_outlined_along_its_border() {
        let desc = crate::generate("map", "w=23,h=17,n=40,c=6,s=3", "outline").unwrap();
        let mut game = parse(&desc).unwrap();
        game.key(key::UP);
        for r in 0..game.sol.len() {
            let t = game.rep[r] as usize;
            game.cursor.go(t);
            let mut c = Canvas::default();
            let view = View { x0: 0.0, y0: 0.0, x1: 23.0, y1: 17.0, scale: 30.0 };
            game.outline(r as u32, &view, &Theme::LIGHT, &mut c);
            let mut want = 0;
            for tiles in unit_edges(&game.grid).values() {
                let own = tiles.iter().filter(|&&t| game.cells[t] as usize == r).count();
                want += (own == 1) as usize;
            }
            assert_eq!(c.cmds.len(), want * 2 * 7, "region {r}");
            for line in c.cmds.chunks(7) {
                let (x, y) = ((line[1] + line[3]) / 2.0, (line[2] + line[4]) / 2.0);
                assert_eq!(game.region_at(x, y), Some(r as u32), "region {r} at ({x}, {y})");
            }
        }
    }

    /// A left drag over several regions of any lattice: held, the one it began
    /// in is framed and the one under the pointer alone shows the colour;
    /// released, that one alone has it.
    #[test]
    fn a_drag_over_triangles_changes_only_the_last_region() {
        for s in 0..=MAX_SLOPE {
            let desc = crate::generate("map", &format!("w=23,h=17,n=60,c=6,s={s}"), "target").unwrap();
            let view = View { x0: 0.0, y0: 0.0, x1: 23.0, y1: 17.0, scale: 30.0 };
            let mut rng = Rng::new(s as u64);
            let mut drags = 0;
            while drags < 20 {
                let mut game = parse(&desc).unwrap();
                let mut point = || (rng.below(2300) as f32 / 100.0 + 0.003, rng.below(1700) as f32 / 100.0 + 0.001);
                let ((ax, ay), (bx, by)) = (point(), point());
                let way = |k: i32| (ax + (bx - ax) * k as f32 / 50.0, ay + (by - ay) * k as f32 / 50.0);
                let passed: HashSet<u32> = (0..=50).filter_map(|k| game.region_at(way(k).0, way(k).1)).collect();
                let (from, to) = (game.region_at(ax, ay).unwrap(), game.region_at(bx, by).unwrap());
                let empty = passed.iter().filter(|&&r| game.col[r as usize] == 0).count();
                if passed.len() < 4 || empty < 3 || game.col[from as usize] == 0 || game.col[to as usize] != 0 {
                    continue;
                }
                drags += 1;
                let mut want = game.col.clone();
                let fills = |g: &MapGame| -> Vec<u32> {
                    (0..want.len() as u32).map(|r| g.fill(r, &Theme::LIGHT, 0.0)).collect()
                };
                let before = fills(&game);
                game.input(&Input::Down { x: ax, y: ay, button: Button::Left });
                for k in 1..=50 {
                    game.input(&Input::Drag { x: way(k).0, y: way(k).1, button: Button::Left });
                }
                game.input(&Input::Drag { x: bx, y: by, button: Button::Left });
                assert!(game.col == want, "s={s}: a held drag changed the board");
                let held = fills(&game);
                assert!((0..want.len()).all(|r| (held[r] != before[r]) == (r == to as usize)), "s={s}");
                let (mut all, mut frame) = (Canvas::default(), Canvas::default());
                game.draw(&view, &Theme::LIGHT, &mut all);
                game.outline(from, &view, &Theme::LIGHT, &mut frame);
                assert!(!frame.cmds.is_empty() && all.cmds.windows(frame.cmds.len()).any(|c| c == frame.cmds), "s={s}");
                let Act::Move(mv) = game.input(&Input::Up { x: bx, y: by, button: Button::Left }) else {
                    panic!("s={s}: the release did nothing")
                };
                game.apply(mv);
                want[to as usize] = want[from as usize];
                assert!(game.col == want, "s={s}: from {from} to {to}");
            }
        }
    }

    /// Boards with more slopes, whose paving is made anew from its seed, stay
    /// what they are.
    #[test]
    fn slanting_maps_stay_what_they_are() {
        for (params, were) in SLANTING {
            let desc = crate::generate("map", params, "golden").unwrap();
            let cells = parse(&desc).unwrap().cells;
            assert_eq!([hash(desc), hash(cells.iter().flat_map(|c| c.to_le_bytes()))], were, "{params}");
        }
    }

    const SLANTING: [(&str, [u64; 2]); 3] = [
        ("w=30,h=20,n=60,c=4,s=2", [5998052930609309001, 15739309234846906227]),
        ("w=47,h=31,n=300,c=3,s=3", [15761534013350398055, 12557235394557554932]),
        ("w=200,h=140,n=4000,c=6,s=8", [8564725149639187315, 14245596507444309743]),
    ];

    /// Won by clicks on any part of a region and resumed, as drags are.
    #[test]
    fn a_map_of_triangles_is_won_by_clicks_and_replayed() {
        for s in [2, 5, 8] {
            let params = format!("w=12,h=9,n=20,c=4,s={s}");
            let desc = crate::generate("map", &params, "win").unwrap();
            let game = parse(&desc).unwrap();
            let mut play = Play::new("map", &params, "win", &desc).unwrap();
            for r in (0..game.sol.len()).filter(|&r| !game.clue[r]) {
                let t = game.cells.iter().rposition(|&id| id as usize == r).unwrap();
                let (x, y) = middle(&game.grid.triangle(t));
                play.set_tool(game.sol[r] as usize - 1);
                play.input(&Input::Down { x, y, button: Button::Left });
                play.input(&Input::Up { x, y, button: Button::Left });
            }
            assert!(play.game().solved());
            let save = play.save();
            let back = Saved::parse(&save).unwrap().resume(&desc).unwrap();
            assert!(back.game().solved() && back.save() == save);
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
            let corners = grid.triangle(t).map(|(x, y)| (x as i32, y as i32));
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
            let grid = Lattice::new(w, h, 1, 0);
            let edges = edges(&grid);
            assert!(edges.values().all(|tiles| tiles.len() <= 2));
            assert_eq!(edges.len(), w * (h + 1) + h * (w + 1) + w * h);
            for t in 0..grid.tiles() {
                let (corners, over) = (grid.triangle(t), grid.around(t));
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
        let grid = Lattice::new(7, 6, 1, 0);
        for t in 0..grid.tiles() {
            let corners = grid.triangle(t);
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
                        seen[game.grid.first(x, y)] = a[5] as u32;
                        seen[game.grid.first(x, y) + 1] = a[5] as u32;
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
                    let (x, y) = middle(&game.grid.triangle(t));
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
        for m in [0, 1, 2, MAX_SLOPE] {
            let desc = crate::generate("map", &format!("w=2000,h=2000,n=500000,c=8,s={m}"), "time").unwrap();
            let mut game = parse(&desc).unwrap();
            game.apply(game.solve_move());
            for scale in [0.5, 2.0, 4.0, 10.0, 30.0] {
                let mut c = Canvas::default();
                let view = View { x0: 0.0, y0: 0.0, x1: 1920.0 / scale, y1: 1080.0 / scale, scale };
                let start = std::time::Instant::now();
                for _ in 0..20 {
                    c.clear();
                    game.draw(&view, &Theme::LIGHT, &mut c);
                }
                println!("s={m}, {scale} px a cell: {:.2?} a frame, {} numbers", start.elapsed() / 20, c.cmds.len());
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

    /// `cargo test --release -p efpc-core --lib map::tests::relief_times -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn relief_times() {
        for params in
            ["w=60,h=40,n=240,c=8", "w=300,h=200,n=8000,c=8", "w=1000,h=700,n=100000,c=8", "w=375,h=282,n=9000,c=64"]
        {
            let desc = crate::generate("map", &format!("{params},surface=holes"), "time").unwrap();
            let mut game = parse(&desc).unwrap();
            game.apply(game.solve_move());
            let start = std::time::Instant::now();
            let _ = game.relief.set(Relief::new(&game.cells, game.w, game.h));
            println!("{params}: the body {:.2?}", start.elapsed());
            for (scale, shown) in [(0.5, 0.5), (2.6, 2.6), (48.0, 3.6), (12.0, 12.0), (40.0, 40.0)] {
                let times = [true, false].map(|plain| {
                    let mut c = Canvas { plain, shown, ..Canvas::default() };
                    let (x1, y1) = (1280.0 / shown, 800.0 / shown);
                    let view = View { x0: 0.0, y0: 0.0, x1, y1, scale };
                    game.draw(&view, &Theme::LIGHT, &mut c);
                    let start = std::time::Instant::now();
                    for _ in 0..20 {
                        c.clear();
                        game.draw(&view, &Theme::LIGHT, &mut c);
                    }
                    (start.elapsed() / 20, c.cmds.len())
                });
                println!("    {shown} px a cell: {:.2?} without, {:.2?} with", times[0], times[1]);
            }
        }
    }

    /// The flags and their number against what every tile and the one beside
    /// it say.
    fn assert_stuck(game: &MapGame) {
        let mut has = vec![0u64; game.col.len()];
        for i in 0..game.cells.len() {
            for j in [key::LEFT, key::RIGHT, key::UP, key::DOWN].into_iter().filter_map(|a| game.grid.beside(i, a)) {
                let (a, b) = (game.cells[i], game.cells[j]);
                if a != b && a != HOLE && b != HOLE && game.col[b as usize] > 0 {
                    has[a as usize] |= 1 << (game.col[b as usize] - 1);
                }
            }
        }
        let want: Vec<bool> =
            (0..has.len()).map(|r| game.col[r] == 0 && !game.clue[r] && has[r] == all(game.c)).collect();
        assert_eq!(game.stuck, want);
        assert_eq!(game.none_left, want.iter().filter(|&&s| s).count());
    }

    #[test]
    fn regions_with_no_colour_left_are_counted_as_on_a_recount() {
        let params = [
            "w=12,h=10,n=40,c=3",
            "w=20,h=20,n=80,c=5",
            "w=16,h=12,n=50,c=4,s=1",
            "w=20,h=16,n=40,c=4,s=3",
            "w=40,h=30,n=90,c=5,surface=holes",
            "w=40,h=30,n=90,c=7,surface=holes",
        ];
        for params in params {
            let mut seen = 0;
            for seed in 0..6 {
                let desc = crate::generate("map", params, &seed.to_string()).unwrap();
                let mut game = parse(&desc).unwrap();
                let free: Vec<u32> = (0..game.col.len() as u32).filter(|&r| !game.clue[r as usize]).collect();
                let mut rng = Rng::new(seed);
                let mut undo = Vec::new();
                for _ in 0..600 {
                    let some = |rng: &mut Rng| (free[rng.below(free.len())], rng.below(game.c + 1) as u8);
                    let mv = match rng.below(8) {
                        0 => match undo.pop() {
                            Some(mv) => {
                                game.apply(mv);
                                assert_stuck(&game);
                                continue;
                            }
                            None => continue,
                        },
                        1 => MapMove::Paint((0..5).map(|_| some(&mut rng)).collect()),
                        _ => {
                            let (r, k) = some(&mut rng);
                            MapMove::Set(r, k)
                        }
                    };
                    undo.push(game.apply(mv));
                    assert_stuck(&game);
                    seen += game.none_left;
                }
                game.apply(game.solve_move());
                assert!(game.solved() && game.none_left == 0);
            }
            assert!(seen > 0, "{params}: no region ever without a colour");
        }
    }

    /// Columns 1, 3 and the rest around region 1, three colours: the lines in
    /// the mistakes' colour are in it alone, and the mistake search finds it.
    #[test]
    fn a_region_between_all_colours_is_marked_and_found() {
        // 0 1 2
        // 0 3 2
        let mut out = Writer::new();
        for v in [3, 2, 3, 4] {
            out.var(v);
        }
        for r in [0, 1, 2, 0, 3, 2] {
            out.var(r);
            out.var(1);
        }
        for b in [1, 2, 3, 2] {
            out.u8(b);
        }
        let mut game = parse(&out.0).unwrap();
        let red =
            |game: &MapGame| picture(game).boxes().filter(|b| b.0 == Theme::LIGHT.err).map(|b| b.1).collect::<Vec<_>>();
        for (r, k) in [(0, 1), (3, 2)] {
            game.apply(MapMove::Set(r, k));
        }
        assert!(game.none_left == 0 && red(&game).is_empty());
        game.apply(MapMove::Set(2, 3));
        assert_eq!(game.none_left, 1);
        assert_eq!(game.status(), "3 of 4 regions coloured, 1 region with no colour left");
        assert!(!game.solved() && game.conflicts == 0);
        let [line] = red(&game)[..] else { panic!("one line: {:?}", red(&game)) };
        assert!(line[0] > 1.0 && line[2] < 2.0 && line[3] < 1.0, "{line:?}");
        let crate::mistakes::Look::Found(m) = crate::mistakes::next(&game, 0, None, 1) else { panic!("not found") };
        assert_eq!(m.rect, [1.0, 0.0, 2.0, 1.0]);
        // Cleared and recoloured neighbours free it.
        for k in [0, 2] {
            game.apply(MapMove::Set(2, k));
            assert!(game.none_left == 0 && crate::mistakes::still(&game, &m).is_none(), "{k}");
            game.apply(MapMove::Set(2, 3));
            assert_eq!(game.none_left, 1);
        }
    }

    #[test]
    fn on_a_surface_every_piece_of_a_stuck_region_is_marked() {
        let desc = crate::generate("map", "w=60,h=40,n=200,c=8,surface=holes", "play").unwrap();
        let mut game = parse(&desc).unwrap();
        let pieces = game.pieces.as_ref().unwrap();
        let in_pieces = |r: u32| pieces.iter().filter(|p| p.region == r).count() > 1;
        let r = (0..game.col.len() as u32)
            .find(|&r| in_pieces(r) && !game.clue[r as usize] && game.adj.of(r as usize).len() >= game.c)
            .expect("a region in pieces with enough neighbours");
        let around: Vec<u32> = game.adj.of(r as usize).to_vec();
        for (i, nb) in around.into_iter().enumerate() {
            game.apply(MapMove::Set(nb, (i % game.c) as u8 + 1));
        }
        game.apply(MapMove::Set(r, 0));
        assert!(game.stuck[r as usize]);
        assert_stuck(&game);
        let mut c = Canvas::default();
        game.hatch_stuck(&View { x0: 0.0, y0: 0.0, x1: 60.0, y1: 40.0, scale: 20.0 }, &Theme::LIGHT, &mut c);
        let lines: Vec<[f32; 4]> = c.boxes().map(|b| b.1).collect();
        for i in (0..game.cells.len()).filter(|&i| game.cells[i] == r) {
            let (x, y) = middle_of(game.w, i as u32);
            assert!(lines.iter().any(|b| b[0] < x && x < b[2] && b[1] < y && y < b[3]), "tile {i} unmarked");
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

    /// Do what an input does.
    fn act(game: &mut MapGame, input: Input) -> bool {
        match game.input(&input) {
            Act::None => false,
            Act::Redraw => true,
            Act::Move(mv) => {
                game.apply(mv);
                true
            }
        }
    }

    fn middle_of(w: usize, cell: u32) -> (f32, f32) {
        ((cell as usize % w) as f32 + 0.5, (cell as usize / w) as f32 + 0.5)
    }

    fn picture(game: &MapGame) -> Canvas {
        let mut c = Canvas::default();
        let (x1, y1) = game.size();
        game.draw(&View { x0: 0.0, y0: 0.0, x1, y1, scale: 20.0 }, &Theme::LIGHT, &mut c);
        c
    }

    /// Clicks, drags, the right button, keys and the pointer's frame take all
    /// pieces of a region for one, and holes for nothing.
    #[test]
    fn on_a_surface_all_pieces_are_one_region() {
        let desc = crate::generate("map", "w=60,h=40,n=200,c=8,surface=holes", "play").unwrap();
        let mut game = parse(&desc).unwrap();
        let w = game.w;
        let mut of: Vec<Vec<u32>> = vec![Vec::new(); game.col.len()];
        for p in game.pieces.as_ref().unwrap() {
            of[p.region as usize].push(p.cell);
        }
        let mut free = (0..of.len()).filter(|&r| of[r].len() > 1 && !game.clue[r]);
        let (one, two) = (free.next().unwrap(), free.next().unwrap());
        let at = |r: usize, last: bool| middle_of(w, if last { *of[r].last().unwrap() } else { of[r][0] });
        let down = |(x, y): (f32, f32), button| Input::Down { x, y, button };
        let up = |(x, y): (f32, f32), button| Input::Up { x, y, button };

        // Before: a letter on each piece, and a frame round all of them.
        let start = picture(&game);
        assert!(game.hover(Some(at(one, false))) && !game.hover(Some(at(one, true))));
        let framed = picture(&game);
        let edges = |r: usize| {
            let own = |i: usize| game.cells[i] == r as u32;
            let sides = |i: usize| {
                let over = [key::LEFT, key::RIGHT, key::UP, key::DOWN].map(|a| game.grid.beside(i, a));
                over.into_iter().filter(|o| !o.is_some_and(own)).count()
            };
            (0..game.cells.len()).filter(|&i| own(i)).map(sides).sum::<usize>()
        };
        assert_eq!(framed.boxes().count(), start.boxes().count() + 2 * edges(one), "two lines at each side");
        assert!(game.hover(None));
        assert_eq!(picture(&game).cmds, start.cmds);

        // A click on one piece colours all of them: each loses its letter.
        let letters = |game: &MapGame| {
            let blank = |p: &&Piece| p.name > 0 && game.col[p.region as usize] == 0;
            game.pieces.iter().flatten().filter(blank).count()
        };
        let before = letters(&game);
        act(&mut game, down(at(one, true), Button::Left));
        act(&mut game, up(at(one, true), Button::Left));
        assert_eq!((game.col[one], letters(&game)), (1, before - of[one].len()));
        assert!(picture(&game).text.len() < start.text.len());
        assert_eq!(game.region_at(at(one, false).0, at(one, false).1), Some(one as u32));

        // A drag from any piece to any piece.
        act(&mut game, down(at(one, false), Button::Left));
        let (x, y) = at(two, true);
        act(&mut game, Input::Drag { x, y, button: Button::Left });
        assert!(game.press.as_ref().unwrap().seen.contains(&(two as u32)));
        act(&mut game, up((x, y), Button::Left));
        assert_eq!(game.col[two], 1);
        act(&mut game, down(at(two, false), Button::Right));
        act(&mut game, up(at(two, false), Button::Right));
        assert_eq!((game.col[one], game.col[two]), (1, 0));

        // Nothing happens in a hole, and the cursor steps over it.
        let hole = game.cells.iter().position(|&r| r == HOLE).unwrap();
        let inside = middle_of(w, hole as u32);
        let cols = game.col.clone();
        for button in [Button::Left, Button::Right] {
            assert!(!act(&mut game, down(inside, button)) && !act(&mut game, up(inside, button)));
        }
        assert!(!game.hover(Some(inside)));
        for code in ['s', 'w'] {
            let mut from = (0..game.h).map(|y| y * game.w + hole % game.w).filter(|&i| game.cells[i] != HOLE);
            let from = if code == 's' { from.take_while(|&i| i < hole).last() } else { from.next_back() }.unwrap();
            let (x, y) = middle_of(w, from as u32);
            act(&mut game, down((x, y), Button::Middle));
            act(&mut game, Input::Key(key::DOWN));
            while game.cells[game.cursor.cell().unwrap()] != HOLE && act(&mut game, Input::Key(code as u32)) {}
            let end = game.cursor.cell().unwrap() / game.w;
            assert_eq!(end, if code == 's' { game.h - 1 } else { 0 });
        }
        assert_eq!(game.col, cols);
    }

    /// Two regions with the same colour are marked wherever they touch.
    #[test]
    fn on_a_surface_clashes_are_marked_at_every_contact() {
        let desc = crate::generate("map", "w=40,h=30,n=40,c=7,surface=holes", "clash").unwrap();
        let mut game = parse(&desc).unwrap();
        game.col.fill(0);
        game.recount();
        // The two that touch in the most places: pairs of cells.
        let mut touch = std::collections::BTreeMap::new();
        for i in 0..game.cells.len() {
            for j in [key::RIGHT, key::DOWN].into_iter().filter_map(|a| game.grid.beside(i, a)) {
                let (a, b) = (game.cells[i].min(game.cells[j]), game.cells[i].max(game.cells[j]));
                if a != b && b != HOLE {
                    *touch.entry((a, b)).or_insert(0) += 1;
                }
            }
        }
        let (&(a, b), &sides) = touch.iter().max_by_key(|t| *t.1).unwrap();
        game.recolour(a, 3);
        game.recolour(b, 3);
        assert_eq!(game.conflicts, 1);
        let marked: f32 = picture(&game)
            .boxes()
            .filter(|b| b.0 == Theme::LIGHT.err)
            // A line's box has half its width round it.
            .map(|(_, [x0, y0, x1, y1])| (x1 - x0).max(y1 - y0) - 0.22)
            .sum();
        assert!((marked - sides as f32).abs() < 0.1, "{marked} of {sides} sides marked");
    }

    /// The surface is an added setting: what it needs is shown, few colours are
    /// flat, and flat boards are named and made as before.
    #[test]
    fn the_surface_is_asked_for_and_needs_room() {
        let n = |p: &str| crate::normalize("map", p).unwrap();
        for (asked, shown) in [
            ("w=9,h=9,c=4,s=2,surface=holes", "w=9,h=9,n=20,c=4,s=2,surface=flat"),
            ("w=9,h=9,c=5,s=2,surface=holes", "w=27,h=18,n=40,c=5,s=0,surface=holes"),
            ("w=9,h=12,n=2,c=5,surface=holes", "w=18,h=27,n=5,c=5,s=0,surface=holes"),
            ("w=9,h=9,c=5,s=2,surface=round-holes", "w=23,h=15,n=40,c=5,s=0,surface=round-holes"),
            ("w=9,h=9,c=4,surface=round-holes", "w=9,h=9,n=40,c=4,s=0,surface=flat"),
            ("w=9,h=9,c=8", "w=9,h=9,n=40,c=8,s=0,surface=flat"),
        ] {
            assert_eq!(n(asked), shown);
            assert_eq!(n(shown), shown);
            let desc = crate::generate("map", asked, "x").unwrap();
            let game = parse(&desc).unwrap();
            assert_eq!(format!("w={},h={},n={}", game.w, game.h, game.col.len()), shown[..shown.find(",c").unwrap()]);
            assert_eq!(game.pieces.is_some(), shown.ends_with("holes"));
        }
        let flat = Params::parse(&SPEC, "w=20,h=20,c=8,surface=flat").unwrap();
        assert_eq!((flat.stable(), flat.kept()), ("w=20,h=20,n=40,c=8".into(), "w=20,h=20,n=40,c=8,m=1".into()));
    }

    /// Boards with their holes in rows are what they were before holes could
    /// lie anywhere (values taken then).
    #[test]
    fn boards_with_holes_in_rows_are_what_they_were() {
        const WERE: [(&str, u64); 7] = [
            ("w=27,h=18,n=40,c=5", 2143158933354671473),
            ("w=30,h=20,n=50,c=5", 1276458705905846567),
            ("w=200,h=140,n=4000,c=6", 13141609948025637034),
            ("w=40,h=30,n=90,c=7", 2382566707260115948),
            ("w=60,h=40,n=240,c=8", 11751646937480605618),
            ("w=90,h=64,n=700,c=12", 17923809433467665504),
            ("w=375,h=282,n=9000,c=64", 13277893792348990930),
        ];
        for (params, were) in WERE {
            let made = (0..6).flat_map(|seed: u8| {
                crate::generate("map", &format!("{params},surface=holes"), &seed.to_string()).unwrap()
            });
            assert_eq!(hash(made), were, "{params}");
        }
    }

    /// Boards laid out by forces are the same on every machine, and stay so.
    #[test]
    fn boards_laid_out_by_forces_stay_what_they_are() {
        const ARE: [(&str, u64); 4] = [
            ("w=23,h=15,n=40,c=5", 3917657218780506002),
            ("w=40,h=30,n=90,c=7", 783494037238798182),
            ("w=200,h=140,n=4000,c=8", 16962758891433389307),
            ("w=313,h=235,n=9000,c=64", 4068005982623883234),
        ];
        for (params, are) in ARE {
            let made = (0..6).flat_map(|seed: u8| {
                crate::generate("map", &format!("{params},surface=round-holes"), &seed.to_string()).unwrap()
            });
            assert_eq!(hash(made), are, "{params}");
        }
    }

    /// Pictures of a board on a surface after some play, near and far out, in both themes.
    fn surface_pictures(params: &str, canvas: impl Fn() -> Canvas) -> (u64, Play) {
        let desc = crate::generate("map", params, "relief").unwrap();
        let mut play = Play::new("map", params, "relief", &desc).unwrap();
        let (w, h) = play.game().size();
        let mut rng = Rng::new(2);
        let mut pictures = Vec::new();
        for k in 0..40 {
            let (x, y) = (rng.below(w as usize * 8) as f32 / 8.0, rng.below(h as usize * 8) as f32 / 8.0);
            play.set_tool(k % 3);
            play.input(&Input::Down { x, y, button: Button::Left });
            if k % 3 == 0 {
                play.input(&Input::Drag { x: w - x, y, button: Button::Left });
            }
            for scale in [0.7, 5.0, 30.0] {
                let mut c = canvas();
                let theme = if k % 2 == 0 { &Theme::LIGHT } else { &Theme::DARK };
                play.game().draw(&View { x0: 1.5, y0: 0.0, x1: w, y1: h, scale }, theme, &mut c);
                pictures.extend(c.cmds.iter().flat_map(|v| v.to_bits().to_le_bytes()));
                pictures.extend(c.text);
            }
            play.input(&Input::Up { x: w - x, y, button: Button::Left });
        }
        (hash(pictures), play)
    }

    /// Switched off, the relief leaves the drawing of a surface what it was
    /// before there was any (values taken then); and it is in no save.
    #[test]
    fn the_relief_can_be_left_out() {
        UNMARKED.set(true);
        const WERE: [(&str, u64); 2] = [
            ("w=40,h=30,n=90,c=7,surface=holes", 8736960439066611744),
            ("w=64,h=50,n=200,c=14,surface=holes", 7643503338568309916),
        ];
        for (params, were) in WERE {
            let plain = || Canvas { plain: true, ..Canvas::default() };
            let (off, one) = surface_pictures(params, plain);
            let (on, other) = surface_pictures(params, Canvas::default);
            assert_eq!(off, were, "{params}");
            assert!(on != off && one.save() == other.save());
        }
        // A flat board has none.
        let flat = "w=30,h=20,n=60,c=7";
        let plain = || Canvas { plain: true, ..Canvas::default() };
        assert_eq!(surface_pictures(flat, plain).0, surface_pictures(flat, Canvas::default).0);
    }

    /// What the relief adds to a frame is bound by the cells in view.
    #[test]
    fn a_frame_in_relief_costs_what_is_in_view() {
        let desc = crate::generate("map", "w=300,h=200,n=8000,c=8,surface=holes", "work").unwrap();
        let game = parse(&desc).unwrap();
        for (x0, y0, scale) in [(0.0, 0.0, 5.0), (100.0, 60.0, 12.0), (260.0, 170.0, 40.0)] {
            let mut sizes = [true, false].map(|plain| {
                let mut c = Canvas { plain, ..Canvas::default() };
                let view = View { x0, y0, x1: x0 + 1000.0 / scale, y1: y0 + 600.0 / scale, scale };
                game.draw(&view, &Theme::LIGHT, &mut c);
                c.cmds.len()
            });
            sizes[1] -= sizes[0];
            let cells = (1000.0 / scale).min(300.0 - x0) * (600.0 / scale).min(200.0 - y0);
            println!("{scale} px a cell: {sizes:?} numbers for {cells} cells");
            assert!(sizes[1] as f32 <= 70.0 * cells, "{sizes:?} for {cells}");
        }
    }

    /// Every piece is drawn, and a save of play on a surface resumes.
    #[test]
    fn a_map_on_a_surface_is_won_by_clicks_and_replayed() {
        let params = "w=64,h=50,n=200,c=12,surface=holes";
        let desc = crate::generate("map", params, "won").unwrap();
        let game = parse(&desc).unwrap();
        let w = game.w;
        let mut play = Play::new("map", params, "won", &desc).unwrap();
        for p in game.pieces.iter().flatten().rev() {
            let (x, y) = middle_of(w, p.cell);
            let r = p.region as usize;
            play.set_tool(game.sol[r] as usize - 1);
            // Its pieces come up again: a click on a region that has the colour would clear it.
            if !game.clue[r]
                && game.pieces.iter().flatten().filter(|o| o.region == p.region).map(|o| o.cell).max() == Some(p.cell)
            {
                play.input(&Input::Down { x, y, button: Button::Left });
                play.hover(Some((x, y)));
                play.input(&Input::Up { x, y, button: Button::Left });
            }
        }
        assert!(play.game().solved());
        let save = play.save();
        assert!(Saved::parse(&save).unwrap().resume(&desc).unwrap().game().solved());
    }

    // The surface as a solid.

    fn degrees(yaw: i32, pitch: i32) -> Turn {
        Turn { yaw: (yaw as f32).to_radians(), pitch: (pitch as f32).to_radians() }
    }

    /// A frame with a margin of two cells round the board.
    fn frame_of(game: &MapGame, scale: usize) -> Frame {
        let (margin, scale) = ((2 * scale) as f64, scale as f64);
        let side = |cells: usize| (cells as f64 * scale + 2.0 * margin) as usize;
        Frame { width: side(game.w), height: side(game.h), scale, x: margin, y: margin }
    }

    /// The point of the screen's plane at a pixel's middle.
    fn point_at(f: &Frame, x: usize, y: usize) -> (f32, f32) {
        (((x as f64 + 0.5 - f.x) / f.scale) as f32, ((y as f64 + 0.5 - f.y) / f.scale) as f32)
    }

    const SOLIDS: [&str; 5] = [
        "w=23,h=15,n=43,c=5,surface=round-holes",
        "w=27,h=18,n=60,c=5,surface=holes",
        "w=30,h=23,n=80,c=8,surface=round-holes",
        "w=40,h=30,n=90,c=7,surface=holes",
        "w=53,h=40,n=200,c=12,surface=round-holes",
    ];

    /// Every cell of both faces is seen from somewhere, a ray to a pixel meets
    /// the cell painted there, and the body stays where the flat board is.
    #[test]
    fn rays_meet_every_cell_of_the_solid_where_it_is_painted() {
        for (nth, params) in SOLIDS.iter().enumerate() {
            for seed in 0..2 {
                let desc = crate::generate("map", params, &format!("ray{seed}")).unwrap();
                let game = parse(&desc).unwrap();
                let frame = frame_of(&game, 5);
                let count = game.w * game.h;
                game.with_body(|body| {
                    assert!(body.least_piece() > -1e-4, "{params}: a piece is turned over");
                    let mut met = vec![false; 2 * count];
                    let (mut rays, mut beside) = (0, 0);
                    let turns = (0..72).map(|k| degrees(30 * (k % 12) + 7 * nth as i32, 25 * (k / 12) - 60));
                    for turn in [degrees(0, 0), degrees(180, 0), degrees(0, 180)].into_iter().chain(turns) {
                        body.shoot(&turn, &frame);
                        for y in 0..frame.height {
                            for x in 0..frame.width {
                                let Some((face, cell)) = body.shown_at(x, y) else { continue };
                                let (px, py) = point_at(&frame, x, y);
                                let inside = -0.2..game.w as f32 + 0.2;
                                assert!(inside.contains(&px) && py > -0.2 && py < game.h as f32 + 0.2, "{turn:?}");
                                let first = !met[face * count + cell];
                                if !first && (x * 31 + y * 17) % 499 != 0 {
                                    continue;
                                }
                                rays += 1;
                                if body.hit(&turn, px, py) == Some((face, cell)) {
                                    met[face * count + cell] = true;
                                } else {
                                    // On a line between cells either may win.
                                    beside += 1;
                                    let hit = body.hit(&turn, px, py);
                                    let near = (y - 1..y + 2).flat_map(|y| (x - 1..x + 2).map(move |x| (x, y)));
                                    let seen: Vec<_> = near.map(|(x, y)| body.shown_at(x, y)).collect();
                                    assert!(seen.contains(&hit), "{params} {turn:?}: {hit:?} among {seen:?}");
                                }
                            }
                        }
                        // Beside the body there is nothing to meet.
                        for (x, y) in [(0, 0), (frame.width - 1, 3), (5, frame.height - 1)] {
                            let (px, py) = point_at(&frame, x, y);
                            assert_eq!(body.hit(&turn, px, py), None);
                        }
                    }
                    assert!(beside * 50 < rays, "{params}: {beside} of {rays} rays met a cell beside the painted one");
                    for (i, met) in met.iter().enumerate() {
                        let hole = body.faces[i / count][i % count] == HOLE;
                        assert_eq!(*met, !hole, "{params} {seed}: cell {} of face {}", i % count, i / count);
                    }
                });
            }
        }
    }

    /// Clicks and drags on the solid, however it is turned, do what the same
    /// do on the flat board, and the save is one of the flat board's.
    #[test]
    fn play_on_the_solid_is_play_on_the_flat_board() {
        for (nth, params) in SOLIDS[..4].iter().enumerate() {
            let desc = crate::generate("map", params, "both").unwrap();
            let shape = parse(&desc).unwrap();
            let mut rng = Rng::from_text(&format!("solid{nth}"));
            let mut solid = Play::new("map", params, "both", &desc).unwrap();
            let mut flat = Play::new("map", params, "both", &desc).unwrap();
            solid.game().solid().unwrap().show(true);
            let look = |play: &Play| {
                let mut c = Canvas::default();
                let view = View { x0: 0.0, y0: 0.0, x1: shape.w as f32, y1: shape.h as f32, scale: 20.0 };
                play.game().draw(&view, &Theme::LIGHT, &mut c);
                (c.cmds, play.game().status())
            };
            let (mut below, mut dragged) = (0, 0);
            for step in 0..700 {
                let turn = degrees(rng.below(360) as i32, rng.below(360) as i32);
                let mut any = || (rng.below(shape.w * 8) as f32 / 8.0, rng.below(shape.h * 8) as f32 / 8.0);
                let points = [any(), any(), any()];
                // What is there, found from the body alone; then any cell on top of that region.
                let met = points.map(|(x, y)| shape.with_body(|b| b.hit(&turn, x, y).map(|(f, i)| (f, b.faces[f][i]))));
                let Some((face, first)) = met[0] else { continue };
                let mut on_top = |r: u32| {
                    let all: Vec<u32> =
                        (0..shape.cells.len() as u32).filter(|&i| shape.cells[i as usize] == r).collect();
                    middle_of(shape.w, all[rng.below(all.len())])
                };
                let tool = step % (shape.c + 1);
                solid.set_tool(tool);
                flat.set_tool(tool);
                let drags = step % 3 == 0;
                let button = if !drags && step % 7 == 0 { Button::Right } else { Button::Left };
                let (x, y) = points[0];
                solid.solid_pointer(&turn, 0, button, x, y);
                let (x, y) = on_top(first);
                flat.input(&Input::Down { x, y, button });
                let (home, mut last) = ((x, y), (x, y));
                if drags {
                    for (&(x, y), met) in points.iter().zip(met).skip(1) {
                        solid.solid_pointer(&turn, 1, button, x, y);
                        last = met.map_or((-1.0, -1.0), |(_, r)| if r == first { home } else { on_top(r) });
                        // Within the region it began in it has not moved.
                        flat.input(&Input::Drag { x: last.0, y: last.1, button });
                    }
                    dragged += 1;
                }
                let end = if drags { points[2] } else { points[0] };
                solid.solid_pointer(&turn, 2, button, end.0, end.1);
                flat.input(&Input::Up { x: last.0, y: last.1, button });
                assert!(look(&solid) == look(&flat), "{params}, step {step}: {met:?}");
                below += face;
            }
            assert!(below > 50 && dragged > 50, "{params}: {below} presses underneath, {dragged} drags");
            let saved = solid.save();
            let again = Saved::parse(&saved).unwrap().resume(&desc).unwrap();
            assert!(look(&again) == look(&solid), "{params}: the save is of another board");
        }
    }

    /// From behind the arrows move a cursor over the underside as they point on
    /// the screen, and Enter and X click there; in front they are the flat board's.
    #[test]
    fn keys_play_on_the_side_of_the_solid_that_is_in_front() {
        let desc = crate::generate("map", SOLIDS[2], "keys").unwrap();
        let mut game = parse(&desc).unwrap();
        let flat = |game: &MapGame, yaw, pitch, k| Solid::typed(game, &degrees(yaw, pitch), k);
        assert_eq!(flat(&game, 20, -30, key::LEFT), Typed::Key(key::LEFT));
        assert_eq!(flat(&game, 180, 180, key::LEFT), Typed::Key(key::RIGHT), "upside down");
        assert_eq!(flat(&game, 180, 180, 'W' as u32), Typed::Key('s' as u32));
        assert_eq!(flat(&game, 180, 0, '3' as u32), Typed::Key('3' as u32));
        for turn in [degrees(170, 10), degrees(10, 170)] {
            game.with_body(|b| b.cursor = None);
            assert_eq!(Solid::typed(&game, &turn, key::UP), Typed::Seen(true));
            let place = |game: &MapGame| {
                game.with_body(|b| {
                    let i = b.cursor.unwrap();
                    let z = turn.rows();
                    let (x, y) = ((i % b.faces[0].len().min(30)) as f32, (i / 30) as f32);
                    (z[0][0] * x + z[0][1] * y, z[1][0] * x + z[1][1] * y, b.faces[1][i])
                })
            };
            let mut coloured = 0;
            for step in 0..200 {
                let arrow = [key::LEFT, key::UP, key::RIGHT, key::DOWN][step * 7 % 11 % 4];
                let code = if step % 2 == 0 { arrow } else { b"awds"[arrow as usize - 1] as u32 };
                let (x, y, _) = place(&game);
                let moved = Solid::typed(&game, &turn, code) == Typed::Seen(true);
                let (nx, ny, r) = place(&game);
                let way = [x - nx, y - ny, nx - x, ny - y][arrow as usize - 1];
                assert_eq!(way > 0.5, moved, "{turn:?}: key {code}");
                assert_ne!(r, HOLE);
                game.tool = step % game.c;
                let before = game.col[r as usize];
                let Typed::Click(x, y, button) = Solid::typed(&game, &turn, key::ENTER) else { panic!("no click") };
                act(&mut game, Input::Down { x, y, button });
                act(&mut game, Input::Up { x, y, button });
                let wanted = match game.tool as u8 + 1 {
                    _ if game.clue[r as usize] => before,
                    k if k == before => 0,
                    k => k,
                };
                assert_eq!(game.col[r as usize], wanted);
                coloured += (wanted != before) as usize;
            }
            assert!(coloured > 20, "{coloured}");
        }
    }

    /// The marks are on both faces, and the solid leaves the flat picture as it was.
    #[test]
    fn marks_show_on_both_faces_of_the_solid() {
        let desc = crate::generate("map", SOLIDS[3], "marks").unwrap();
        let mut game = parse(&desc).unwrap();
        let frame = frame_of(&game, 12);
        let sides = [degrees(0, 0), degrees(180, 0)];
        let rgb = |c: u32| 0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | c >> 16;
        let count = |game: &MapGame, side: usize, colour: u32| {
            let mut pixels = Vec::new();
            Solid::paint(game, &sides[side], &frame, &Theme::LIGHT, &[], 1.0, &mut pixels);
            pixels.iter().filter(|p| **p == rgb(colour)).count()
        };
        let t = &Theme::LIGHT;
        let flat = picture(&game).cmds;
        for (side, turn) in sides.iter().enumerate() {
            assert_eq!((count(&game, side, t.accent), count(&game, side, t.err)), (0, 0));
            let mut c = Canvas::default();
            game.draw_over(turn, 12.0, t, &mut c);
            assert!(c.text.len() > 2, "no letters on face {side}");
        }
        assert_eq!(picture(&game).cmds, flat, "the solid changed the flat picture");
        // Two regions that touch on both faces in one colour.
        let touch = |cells: &[u32]| -> HashSet<(u32, u32)> {
            let level = (0..cells.len()).filter(|i| i % game.w + 1 < game.w).map(|i| (cells[i], cells[i + 1]));
            level.filter(|(a, b)| a != b && *a != HOLE && *b != HOLE).map(|(a, b)| (a.min(b), a.max(b))).collect()
        };
        let both =
            game.with_body(|b| touch(&b.faces[0]).intersection(&touch(&b.faces[1])).copied().collect::<Vec<_>>());
        let free = |r: u32| !game.clue[r as usize];
        let &(a, b) = both.iter().find(|(a, b)| free(*a) && free(*b)).expect("two regions touch on both faces");
        game.apply(MapMove::Paint(vec![(a, 1), (b, 1)]));
        assert!(count(&game, 0, t.err) > 5 && count(&game, 1, t.err) > 5);
        // The pointer on one face frames the region on both.
        let (x, y) = middle_of(game.w, game.rep[a as usize]);
        assert!(game.hover(Some((x, y))));
        assert!(count(&game, 0, t.accent) > 20 && count(&game, 1, t.accent) > 20);
        game.hover(None);
        game.show(false);
        assert!(game.body.borrow().is_none());
    }

    #[test]
    fn a_board_too_large_to_turn_says_so() {
        let desc = crate::generate("map", "w=500,h=401,n=20000,c=5,surface=round-holes", "large").unwrap();
        let game = parse(&desc).unwrap();
        let reason = game.refusal().expect("refused");
        assert!(reason.contains("200000") && reason.contains("200500"), "{reason}");
        assert!(game.under.is_empty());
        game.show(true);
        assert!(game.body.borrow().is_none());
        assert_eq!(game.hit(&Turn::default(), 5.0, 5.0, true), None);
        let flat = parse(&crate::generate("map", "w=10,h=10,n=20,c=5", "flat").unwrap()).unwrap();
        assert!(Rules::solid(&flat).is_none());
    }
}
