//! Map Coloring's surface with holes as a solid: the slab of `map_surface.rs`
//! with both its faces, seen in perspective from any side.
//!
//! The body is two height fields over the board, the face and its mirror image
//! below, that meet at height 0 along every outline. With `d` the way from the
//! nearest outline, the face is at `high` * sqrt(1 - (1 - d / round)²) and flat
//! from `round` on: the profile `map_relief.rs` shades. So a hole's wall and the
//! slab's edge are not parts of their own; they are where the two faces bend
//! towards each other, and a region that goes round a rim simply goes on.
//!
//! Cells are cut in up to 3x3 pieces on boards that are small enough. Outlines
//! are staircases of cells; their corners are moved along smoothed outlines,
//! less than half a cell, and what is inside follows.
//!
//! The picture is made pixel by pixel. First the triangles in view are laid
//! down with a depth ([`Body::shoot`]): of each pixel the nearest one's cell, the
//! place in the cell and the light there are kept. Then colours, borders and
//! frames are found from those ([`Body::shade`]), so the same picture in other
//! colours needs no triangle. What a ray meets ([`Body::hit`]) is found from the
//! triangles in space, not from the picture.

use super::map_relief::{LIGHT, SHADE, band, mix, nearest};
use super::map_surface::{HOLE, Piece, pieces};
use crate::{Frame, Theme, Turn};
use std::collections::HashMap;

/// The most cells a board shown as a body has: more take too long to turn.
pub(super) const MOST_CELLS: usize = 200_000;
/// How high the face is over the middle plane, as a share of how far its edge is rounded.
const FLATNESS: f32 = 0.8;
/// The way from the middle of the body to the eye, in lengths of the board's diagonal.
const AWAY: f32 = 2.0;
/// The steps of light from the strongest shade to the strongest light.
const STEPS: usize = 64;
/// No cell: the background.
const NONE: u32 = u32::MAX;

/// What is special about a cell of a face, in bits. The first four are its
/// sides left, right, up and down where another region is, the next four those
/// where it has the same colour.
pub(super) mod is {
    pub const BORDER: u16 = 1;
    pub const CLASH: u16 = 1 << 4;
    pub const FRAMED: u16 = 1 << 8;
    pub const STUCK: u16 = 1 << 9;
    pub const HELD: u16 = 1 << 10;
    pub const GIVEN: u16 = 1 << 11;
    /// The given mark in the corner, out of a number's way.
    pub const GIVEN_ASIDE: u16 = 1 << 12;
    pub const CURSOR: u16 = 1 << 13;
}

/// How a cell of a face is painted: which of the fills, and what is special.
#[derive(Clone, Copy, Default)]
pub(super) struct Look {
    pub fill: u16,
    pub marks: u16,
}

/// The colours of a picture.
pub(super) struct Paints<'a> {
    pub theme: &'a Theme,
    /// Of each fill the colour, and its kind for the strength of the light, as in `map_relief.rs`.
    pub fills: Vec<(u32, usize)>,
    /// Of a held drag's stripes, and of the given marks.
    pub held: u32,
    pub given: u32,
}

/// A pixel: the nearest triangle's depth there (larger is nearer), its cell and
/// the place in it (right, down and the light, in 255ths, a byte each).
#[derive(Clone, Copy)]
struct Pixel {
    near: f32,
    cell: u32,
    place: u32,
}

const EMPTY: Pixel = Pixel { near: 0.0, cell: NONE, place: 0 };

/// A turned body before the eye.
struct Lens {
    rows: [[f32; 3]; 3],
    far: f32,
    /// Everything is drawn so much smaller, so that the body stays within the board's rectangle.
    fit: f32,
    middle: [f32; 2],
}

impl Lens {
    /// Where a point of the body is on the screen's plane, and how much larger things look there.
    fn see(&self, p: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = self.rows.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2]);
        let near = self.far / (self.far - z);
        [x * near * self.fit + self.middle[0], y * near * self.fit + self.middle[1], near]
    }
}

pub(super) struct Body {
    w: usize,
    h: usize,
    /// Both faces' regions, or [`HOLE`].
    pub faces: [Vec<u32>; 2],
    /// Whether a region has a cell underneath.
    pub below: Vec<bool>,
    /// The pieces of regions underneath; the names are those on top.
    pub marks: Vec<Piece>,
    /// The keyboard cursor on the underside, while it is there, and where it was last.
    pub cursor: Option<usize>,
    pub last: usize,
    /// Into how many pieces each side of a cell is cut.
    cut: usize,
    /// The corners of the pieces in rows: the top's place, and the way the skin faces there.
    corners: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    round: f32,
    high: f32,
    /// The picture, what it is of, and the corners as seen: pixel, depth, light.
    pixels: Vec<Pixel>,
    shown: Option<(Turn, Frame)>,
    seen: [Vec<[f32; 4]>; 2],
    /// Of each cell of both faces how wide a thin line is across it, right and down, in 255ths.
    thin: Vec<[u8; 2]>,
}

impl Body {
    /// `named`: the pieces on top, whose names the underside's get.
    pub fn new(top: &[u32], under: &[u32], (w, h): (usize, usize), regions: usize, named: &[Piece]) -> Body {
        let cut = match w * h {
            0..1500 => 3,
            1500..8000 => 2,
            _ => 1,
        };
        let (cols, rows) = (w * cut + 1, h * cut + 1);
        let solid = |x: usize, y: usize| x / cut < w && y / cut < h && top[y / cut * w + x / cut] != HOLE;
        // The pieces round a corner: before and after it.
        let round_corner = |i: usize| {
            let (x, y) = (i % cols, i / cols);
            let at = |dx: usize, dy: usize| x + dx > 0 && y + dy > 0 && solid(x + dx - 1, y + dy - 1);
            [at(0, 0), at(1, 0), at(0, 1), at(1, 1)]
        };
        let rim: Vec<bool> = (0..cols * rows)
            .map(|i| {
                let round = round_corner(i);
                round.contains(&true) && round.contains(&false)
            })
            .collect();
        let inside: Vec<bool> = (0..cols * rows).map(|i| round_corner(i) == [true; 4]).collect();

        // Each corner of an outline goes towards the middle of those beside it.
        let along = |i: usize| -> Option<[usize; 2]> {
            let [a, b, c, d] = round_corner(i);
            let beside = [(a != c, 1, false), (b != d, 1, true), (a != b, cols, false), (c != d, cols, true)];
            let mut on = beside.iter().filter(|s| s.0).map(|&(_, by, up)| if up { i + by } else { i - by });
            let both = [on.next()?, on.next()?];
            on.next().is_none().then_some(both)
        };
        let outline: Vec<(usize, [usize; 2])> =
            (0..rim.len()).filter(|&i| rim[i]).filter_map(|i| Some((i, along(i)?))).collect();
        let place = |i: usize| [(i % cols) as f32 / cut as f32, (i / cols) as f32 / cut as f32];
        let mut moved = vec![[0.0f32; 2]; cols * rows];
        for _ in 0..[2, 6, 12][cut - 1] {
            let next: Vec<[f32; 2]> = outline
                .iter()
                .map(|&(i, [a, b])| {
                    std::array::from_fn(|k| {
                        let at = |i: usize| place(i)[k] + moved[i][k];
                        (at(a) + at(b)) / 4.0 + at(i) / 2.0 - place(i)[k]
                    })
                })
                .collect();
            for (&(i, _), way) in outline.iter().zip(next) {
                let most = (0.45 / way[0].hypot(way[1]).max(1e-6)).min(1.0);
                moved[i] = way.map(|v| v * most);
            }
        }
        let insides: Vec<usize> = (0..inside.len()).filter(|&i| inside[i]).collect();
        let beside = |i: usize| [i - 1, i + 1, i - cols, i + cols];
        for _ in 0..4 * cut {
            for &i in &insides {
                moved[i] = std::array::from_fn(|k| beside(i).iter().map(|&j| moved[j][k]).sum::<f32>() / 4.0);
            }
        }
        // Where outlines are close a piece may have turned over: its corners go back by halves.
        loop {
            let turned: Vec<usize> = (0..w * h * cut * cut)
                .map(|k| (k % (w * cut), k / (w * cut)))
                .filter(|&(x, y)| solid(x, y))
                .flat_map(|(x, y)| {
                    let first = y * cols + x;
                    let ends = [first, first + 1, first + 1 + cols, first + cols];
                    let at = ends.map(|i| [0, 1].map(|k| place(i)[k] + moved[i][k]));
                    let size = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
                        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
                    };
                    let over = size(at[0], at[1], at[2]).min(size(at[0], at[2], at[3])) < -1e-5;
                    ends.into_iter().filter(move |_| over)
                })
                .collect();
            if turned.is_empty() {
                break;
            }
            for i in turned {
                moved[i] = moved[i].map(|v| if v.abs() < 1e-3 { 0.0 } else { v / 2.0 });
            }
        }

        // The way from the outline.
        let spot = |i: usize| [place(i)[0] + moved[i][0], place(i)[1] + moved[i][1]];
        let mut off = vec![0.0f32; cols * rows];
        for (i, to) in nearest(cols, rows, &rim).into_iter().enumerate().filter(|(i, _)| inside[*i]) {
            let (a, b) = (spot(i), spot(to as usize));
            off[i] = (a[0] - b[0]).hypot(a[1] - b[1]);
        }
        for _ in 0..2 * cut {
            for &i in &insides {
                off[i] = off[i] / 2.0 + beside(i).iter().map(|&j| off[j]).sum::<f32>() / 8.0;
            }
        }
        // Where holes are close together the rounding is as narrow as what is between them.
        let mut all: Vec<f32> = insides.iter().map(|&i| off[i]).collect();
        let half = all.len() / 2;
        let usual = if all.is_empty() { 1.0 } else { *all.select_nth_unstable_by(half, f32::total_cmp).1 };
        let round = (1.6 * usual).clamp(1.5, band(w.min(h) as f32));
        let high = FLATNESS * round;

        let middle = [w as f32 / 2.0, h as f32 / 2.0];
        let mut corners = vec![[0.0; 3]; cols * rows];
        let mut normals = vec![[0.0, 0.0, 1.0]; cols * rows];
        for i in (0..cols * rows).filter(|&i| inside[i] || rim[i]) {
            let down = (1.0 - off[i] / round).clamp(0.0, 1.0);
            let level = (1.0 - down * down).sqrt();
            let [x, y] = spot(i);
            corners[i] = [x - middle[0], y - middle[1], if inside[i] { high * level } else { 0.0 }];
            // The slope of the way from the outline; at one from inside only.
            let on = |j: Option<usize>| j.filter(|&j| j < off.len() && (inside[j] || rim[j])).map(|j| off[j]);
            let slope = |before: Option<usize>, after: Option<usize>| {
                let (a, b) = (on(before), on(after));
                let apart = (a.is_some() as u8 + b.is_some() as u8).max(1) as f32 / cut as f32;
                (b.unwrap_or(off[i]) - a.unwrap_or(off[i])) / apart
            };
            let x = i % cols;
            let mut way = [
                slope((x > 0).then(|| i - 1), (x + 1 < cols).then_some(i + 1)),
                slope(i.checked_sub(cols), Some(i + cols)),
            ];
            let length = way[0].hypot(way[1]);
            if length > 1.0 || rim[i] && length > 0.1 {
                way = way.map(|v| v / length);
            }
            let n = [-way[0] * down * FLATNESS, -way[1] * down * FLATNESS, level.max(0.02)];
            let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            normals[i] = n.map(|v| v / length);
        }

        let mut below = vec![false; regions];
        under.iter().filter(|&&r| r != HOLE).for_each(|&r| below[r as usize] = true);
        let mut names = vec![0; regions];
        named.iter().for_each(|p| names[p.region as usize] = p.name);
        let mut marks = pieces(under, w, h, regions);
        marks.iter_mut().for_each(|p| p.name = names[p.region as usize]);
        let centre = h / 2 * w + w / 2;
        let last = marks.iter().map(|p| p.cell as usize).min_by_key(|i| i.abs_diff(centre)).unwrap_or(0);
        Body {
            w,
            h,
            faces: [top.to_vec(), under.to_vec()],
            below,
            marks,
            cursor: None,
            last,
            cut,
            corners,
            normals,
            round,
            high,
            pixels: Vec::new(),
            shown: None,
            seen: [Vec::new(), Vec::new()],
            thin: vec![[0; 2]; 2 * w * h],
        }
    }

    fn lens(&self, turn: &Turn) -> Lens {
        let (w, h) = (self.w as f32, self.h as f32);
        let middle = [w / 2.0, h / 2.0];
        let mut lens = Lens { rows: turn.rows(), far: AWAY * w.hypot(h), fit: 1.0, middle };
        // Round the bend at the four corners, from the outline to both flat faces.
        let mut most: f32 = 1.0;
        let round = self.round.min(w.min(h) / 2.0);
        for step in -4..=4 {
            let (z, out) = (step as f32 * std::f32::consts::FRAC_PI_8).sin_cos();
            let inset = round * (1.0 - out);
            for (x, y) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let at = lens.see([x * (middle[0] - inset), y * (middle[1] - inset), self.high * z]);
                most = most.max((at[0] / middle[0] - 1.0).abs()).max((at[1] / middle[1] - 1.0).abs());
            }
        }
        lens.fit = 1.0 / most;
        lens
    }

    /// The corners of a piece, round it, by its place in rows of pieces.
    fn piece(&self, x: usize, y: usize) -> [usize; 4] {
        let cols = self.w * self.cut + 1;
        let i = y * cols + x;
        [i, i + 1, i + 1 + cols, i + cols]
    }

    /// Lay the body down on the picture, if that is not of the same view already.
    pub fn shoot(&mut self, turn: &Turn, frame: &Frame) {
        let same = |(t, f): &(Turn, Frame)| {
            t == turn
                && (f.width, f.height) == (frame.width, frame.height)
                && (f.scale, f.x, f.y) == (frame.scale, frame.x, frame.y)
        };
        if self.shown.as_ref().is_some_and(same) {
            return;
        }
        self.shown = Some((*turn, *frame));
        self.pixels.clear();
        self.pixels.resize(frame.width * frame.height, EMPTY);
        let lens = self.lens(turn);
        let (scale, x, y) = (frame.scale as f32, frame.x as f32, frame.y as f32);
        for (face, up) in [1.0, -1.0].into_iter().enumerate() {
            let seen = self.corners.iter().zip(&self.normals).map(|(at, n)| {
                let [px, py, near] = lens.see([at[0], at[1], at[2] * up]);
                let n = [n[0], n[1], n[2] * up];
                let toward = |row: [f32; 3]| row[0] * n[0] + row[1] * n[1] + row[2] * n[2];
                // From the upper left, as in the relief.
                let light = -(toward(lens.rows[0]) + toward(lens.rows[1])) * std::f32::consts::FRAC_1_SQRT_2;
                [px * scale + x, py * scale + y, near, 127.5 + 127.5 * light.clamp(-1.0, 1.0)]
            });
            self.seen[face].clear();
            self.seen[face].extend(seen);
        }
        let cut = self.cut;
        let part = 255.0 / cut as f32;
        for (face, facing) in [1.0, -1.0].into_iter().enumerate() {
            for cell in 0..self.w * self.h {
                if self.faces[face][cell] == HOLE {
                    continue;
                }
                let id = face * self.w * self.h + cell;
                let mut wide = None;
                for k in 0..cut * cut {
                    let (px, py) = (k % cut, k / cut);
                    let ends = self.piece(cell % self.w * cut + px, cell / self.w * cut + py);
                    let [a, b, c, d] = ends.map(|i| self.seen[face][i]);
                    let (u, v) = (px as f32 * part, py as f32 * part);
                    let (a, b) = (Corner::new(a, u, v), Corner::new(b, u + part, v));
                    let (c, d) = (Corner::new(c, u + part, v + part), Corner::new(d, u, v + part));
                    let sizes = [[&a, &b, &c], [&a, &c, &d]].map(|[a, b, c]| area(a, b, c) * facing);
                    if sizes[0].max(sizes[1]) <= 0.0 {
                        continue;
                    }
                    if wide.is_none() {
                        // How far apart the cell's sides are, from which follows what a thin line is.
                        let size = (sizes[0] + sizes[1]).max(0.0) / 2.0 * cut as f32;
                        let long = |p: &Corner, q: &Corner| (p.x - q.x).hypot(p.y - q.y).max(1e-3);
                        let thin = |apart: f32| (LINE * 255.0 / apart.max(1e-3)) as u8;
                        wide = Some([thin(size / long(&a, &d)), thin(size / long(&a, &b))]);
                    }
                    self.lay([&a, &b, &c], sizes[0], facing, id as u32);
                    self.lay([&a, &c, &d], sizes[1], facing, id as u32);
                }
                if let Some(wide) = wide {
                    self.thin[id] = wide;
                }
            }
        }
    }

    /// One triangle, `size` twice its area as seen, less than 0 from behind.
    fn lay(&mut self, [a, b, c]: [&Corner; 3], size: f32, facing: f32, cell: u32) {
        if size <= 1e-6 {
            return;
        }
        let (_, Frame { width, height, .. }) = self.shown.expect("a view is laid down");
        let (top, bottom) = (a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y));
        let (left, right) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
        // A pixel counts by its middle; a little over an edge, so that none is left out between two triangles.
        const OVER: f32 = 0.002;
        let first = |v: f32| (v - 0.5 - OVER).ceil().max(0.0) as usize;
        let end = |v: f32, most: usize| ((v - 0.5 + OVER).floor() + 1.0).clamp(0.0, most as f32) as usize;
        let rows = first(top)..end(bottom, height);
        if rows.is_empty() || first(left) >= end(right, width) {
            return;
        }
        let size = size * facing;
        let (bx, by, cx, cy) = (b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y);
        // How a value rises to the right and down.
        let rise = |a: f32, b: f32, c: f32| {
            let (b, c) = (b - a, c - a);
            [(b * cy - c * by) / size, (c * bx - b * cx) / size]
        };
        let (near, light) = (rise(a.near, b.near, c.near), rise(a.light, b.light, c.light));
        let (u, v) = (rise(a.u, b.u, c.u), rise(a.v, b.v, c.v));
        let nearest = a.near.max(b.near).max(c.near);
        let sides = [(a, b), (b, c), (c, a)].map(|(p, q)| {
            let down = (q.y - p.y) * facing;
            (down, p, if down == 0.0 { 0.0 } else { (q.x - p.x) / (q.y - p.y) })
        });
        for row in rows {
            let y = row as f32 + 0.5;
            let (mut from, mut to) = (left, right);
            for (down, p, slope) in &sides {
                let at = p.x + slope * (y - p.y);
                if *down < 0.0 {
                    from = from.max(at);
                } else if *down > 0.0 {
                    to = to.min(at);
                }
            }
            let (from, to) = (first(from), end(to, width));
            if from >= to {
                continue;
            }
            let (dx, dy) = (from as f32 + 0.5 - a.x, y - a.y);
            let start = |at: f32, by: [f32; 2]| at + by[0] * dx + by[1] * dy;
            let (mut n, mut l) = (start(a.near, near), start(a.light, light));
            let (mut pu, mut pv) = (start(a.u, u), start(a.v, v));
            for pixel in &mut self.pixels[row * width + from..row * width + to] {
                let here = n.min(nearest);
                if here > pixel.near {
                    let place = pu as u8 as u32 | (pv as u8 as u32) << 8 | (l as u8 as u32) << 16;
                    *pixel = Pixel { near: here, cell, place };
                }
                n += near[0];
                l += light[0];
                pu += u[0];
                pv += v[0];
            }
        }
    }

    /// Colour the picture laid down last, by the looks of the top's cells and then the underside's.
    pub fn shade(&self, looks: &[Look], paints: &Paints, out: &mut Vec<u32>) {
        let t = paints.theme;
        let tones: Vec<[u32; STEPS]> = (paints.fills.iter())
            .map(|&(fill, kind)| {
                std::array::from_fn(|k| {
                    let light = 2.0 * k as f32 / (STEPS - 1) as f32 - 1.0;
                    let (over, most) = if light > 0.0 { (0xFFFFFF, LIGHT[kind]) } else { (0, SHADE[kind]) };
                    mix(fill, over, (most as f32 * light.abs()) as u32)
                })
            })
            .collect();
        let back = bytes(t.bg);
        out.clear();
        out.extend(self.pixels.iter().map(|pixel| {
            if pixel.cell == NONE {
                return back;
            }
            let look = looks[pixel.cell as usize];
            let [u, v, light, _] = pixel.place.to_le_bytes();
            let tone = tones[look.fill as usize][light as usize * STEPS / 256];
            if look.marks == 0 {
                return bytes(tone);
            }
            bytes(detail(look.marks, [u.into(), v.into()], self.thin[pixel.cell as usize], tone, paints))
        }));
        self.outline(bytes(t.grid_bold), out);
    }

    /// A line round the body, and where one part of it is before another far behind.
    fn outline(&self, line: u32, out: &mut [u32]) {
        let Some((turn, frame)) = &self.shown else { return };
        let width = frame.width;
        // How much the depth changes from one pixel to the next at such a step:
        // a part of the body's height, and more than a steep skin does.
        let step = (0.4 * self.high + 8.0 / frame.scale as f32) / self.lens(turn).far;
        for y in 0..frame.height {
            let row = &self.pixels[y * width..(y + 1) * width];
            let below = self.pixels.get((y + 1) * width..(y + 2) * width).unwrap_or(row);
            for (x, (here, under)) in row.iter().zip(below).enumerate() {
                let i = y * width + x;
                if (here.near - under.near).abs() > step {
                    out[i] = line;
                    out[i + width] = line;
                }
                if let Some(next) = row.get(x + 1)
                    && (here.near - next.near).abs() > step
                {
                    out[i] = line;
                    out[i + 1] = line;
                }
            }
        }
    }

    /// The cell a pixel of the picture laid down last shows: the face and which.
    #[cfg(test)]
    pub fn shown_at(&self, x: usize, y: usize) -> Option<(usize, usize)> {
        let (_, frame) = self.shown?;
        let cell = self.pixels[y * frame.width + x].cell;
        (cell != NONE).then(|| (cell as usize / (self.w * self.h), cell as usize % (self.w * self.h)))
    }

    /// The middle of a cell: where it is on the screen's plane, and how large a
    /// cell of the size 1 looks there, the shorter way; `None` if it is out of sight.
    pub fn middle_of(&self, turn: &Turn, face: usize, cell: usize) -> Option<([f32; 2], f32)> {
        let (lens, at, normal) = self.middle(turn, face, cell);
        let [x, y, near] = lens.see(at);
        let (_, f) = self.shown?;
        let (px, py) = (x as f64 * f.scale + f.x, y as f64 * f.scale + f.y);
        let inside = px >= 0.0 && py >= 0.0 && px < f.width as f64 && py < f.height as f64;
        let seen =
            inside && self.pixels[py as usize * f.width + px as usize].cell as usize == face * self.w * self.h + cell;
        let facing = lens.rows[2].iter().zip(normal).map(|(a, b)| a * b).sum::<f32>();
        seen.then(|| ([x, y], near * lens.fit * facing.clamp(0.0, 1.0)))
    }

    fn middle(&self, turn: &Turn, face: usize, cell: usize) -> (Lens, [f32; 3], [f32; 3]) {
        let (x, y, half) = (cell % self.w * self.cut, cell / self.w * self.cut, self.cut / 2);
        // Of the middle piece, or between the four round the middle.
        let ends = self.piece(x + half, y + half);
        let ends = if self.cut.is_multiple_of(2) { [ends[0]; 4] } else { ends };
        let up = [1.0, -1.0][face];
        let mean = |of: &[[f32; 3]]| -> [f32; 3] {
            std::array::from_fn(|k| ends.iter().map(|&i| of[i][k]).sum::<f32>() / 4.0 * if k == 2 { up } else { 1.0 })
        };
        (self.lens(turn), mean(&self.corners), mean(&self.normals))
    }

    /// Where a point over the top is on the screen's plane, on the skin or in a hole.
    pub fn place(&self, turn: &Turn, x: f32, y: f32) -> (f32, f32) {
        let cell = (y.clamp(0.0, self.h as f32 - 1.0) as usize) * self.w + x.clamp(0.0, self.w as f32 - 1.0) as usize;
        let (lens, at, _) = self.middle(turn, 0, cell);
        let [x, y, _] = lens.see([x - lens.middle[0], y - lens.middle[1], at[2]]);
        (x, y)
    }

    /// The first cell the ray from the eye through a point of the screen's plane meets: its face and which.
    pub fn hit(&self, turn: &Turn, x: f32, y: f32) -> Option<(usize, usize)> {
        let lens = self.lens(turn);
        let (x, y) = ((x - lens.middle[0]) / lens.fit, (y - lens.middle[1]) / lens.fit);
        let eye = lens.rows[2].map(|v| v * lens.far);
        let way: [f32; 3] = std::array::from_fn(|k| lens.rows[0][k] * x + lens.rows[1][k] * y - eye[k]);
        let mut first: Option<(f32, usize, usize)> = None;
        for (face, up) in [1.0, -1.0].into_iter().enumerate() {
            // The mirror image of the ray meets the top where the ray meets the underside.
            let (eye, way) = ([eye[0], eye[1], eye[2] * up], [way[0], way[1], way[2] * up]);
            for row in 0..self.h * self.cut {
                let Some(cols) = self.reach(row, eye, way) else { continue };
                for col in cols {
                    let cell = row / self.cut * self.w + col / self.cut;
                    if self.faces[face][cell] == HOLE {
                        continue;
                    }
                    let [a, b, c, d] = self.piece(col, row).map(|i| self.corners[i]);
                    for triangle in [[a, b, c], [a, c, d]] {
                        if let Some(far) = meets(eye, way, triangle)
                            && first.is_none_or(|(had, ..)| far < had)
                        {
                            first = Some((far, face, cell));
                        }
                    }
                }
            }
        }
        first.map(|(_, face, cell)| (face, cell))
    }

    /// The pieces of a row that a ray may meet: those under its way through
    /// the slice of space the row fills.
    fn reach(&self, row: usize, eye: [f32; 3], way: [f32; 3]) -> Option<std::ops::Range<usize>> {
        let cut = self.cut as f32;
        let top = row as f32 / cut - self.h as f32 / 2.0;
        // A corner is moved by less than half a cell.
        let slab = [(1, top - 0.5, top + 1.0 / cut + 0.5), (2, 0.0, self.high)];
        let (mut from, mut to) = (0.0f32, f32::MAX);
        for (k, low, high) in slab {
            if way[k].abs() < 1e-6 {
                if eye[k] < low || eye[k] > high {
                    return None;
                }
                continue;
            }
            let (a, b) = ((low - 0.001 - eye[k]) / way[k], (high + 0.001 - eye[k]) / way[k]);
            (from, to) = (from.max(a.min(b)), to.min(a.max(b)));
        }
        if from > to {
            return None;
        }
        let cols = self.w * self.cut;
        let at = |far: f32| (eye[0] + way[0] * far + self.w as f32 / 2.0).clamp(-1.0, self.w as f32 + 1.0) * cut;
        let (a, b) = (at(from), at(to));
        let first = (a.min(b) - 0.5 * cut - 1.0).max(0.0) as usize;
        Some(first..((a.max(b) + 0.5 * cut + 2.0).max(0.0) as usize).min(cols))
    }
}

/// Half as wide as a line is at least, in pixels of the picture.
const LINE: f32 = 0.7;

/// A corner of a triangle on the picture.
struct Corner {
    x: f32,
    y: f32,
    near: f32,
    light: f32,
    u: f32,
    v: f32,
}

impl Corner {
    fn new([x, y, near, light]: [f32; 4], u: f32, v: f32) -> Corner {
        Corner { x, y, near, light, u, v }
    }
}

/// Twice the area of a triangle, positive clockwise on the screen.
fn area(a: &Corner, b: &Corner, c: &Corner) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// How far along a ray it meets a triangle from its front, from where the
/// corners go round clockwise.
fn meets(eye: [f32; 3], way: [f32; 3], [a, b, c]: [[f32; 3]; 3]) -> Option<f32> {
    let less = |p: [f32; 3], q: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| p[k] - q[k]) };
    let cross =
        |p: [f32; 3], q: [f32; 3]| [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
    let dot = |p: [f32; 3], q: [f32; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let (ab, ac, to) = (less(b, a), less(c, a), less(eye, a));
    let across = cross(way, ac);
    let size = dot(ab, across);
    if size.abs() < 1e-9 || dot(cross(ab, ac), way) >= 0.0 {
        return None;
    }
    let u = dot(to, across) / size;
    let along = cross(to, ab);
    let v = dot(way, along) / size;
    let far = dot(ac, along) / size;
    (u >= -1e-5 && v >= -1e-5 && u + v <= 1.00001 && far > 0.0).then_some(far)
}

/// A colour as four bytes red, green, blue and alpha.
fn bytes(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | c >> 16
}

/// A pixel of a cell with something special, at (`u`, `v`) in 255ths of it, where its fill is `tone`.
fn detail(marks: u16, [u, v]: [i32; 2], thin: [u8; 2], tone: u32, paints: &Paints) -> u32 {
    let t = paints.theme;
    let ways = [u, 255 - u, v, 255 - v];
    let thin = thin.map(i32::from);
    // Whether one of the sides `first` and on is nearer than a share of the cell, or so many thin lines.
    let near = |first: u16, share: i32, lines: i32| {
        (0..4).any(|k| marks & first << k != 0 && ways[k] < share.max(thin[k / 2] * lines / 2).min(100))
    };
    if marks & is::CURSOR != 0 {
        let wide = |by: i32, share: i32| ways.iter().enumerate().any(|(k, w)| *w < share.max(thin[k / 2] * by / 2));
        if wide(4, 22) {
            return t.accent;
        }
        if wide(6, 36) {
            return t.cell;
        }
    }
    if marks & is::FRAMED != 0 {
        if near(is::BORDER, 41, 6) {
            return t.accent;
        }
        if near(is::BORDER, 70, 10) {
            return t.cell;
        }
    }
    if near(is::CLASH, 28, 4) {
        return t.err;
    }
    // In small cells borders would leave nothing of the fill: they get fainter instead.
    const MOST: i32 = 51;
    if (0..4).any(|k| marks & is::BORDER << k != 0 && ways[k] < thin[k / 2].clamp(8, MOST)) {
        let part = (MOST * 1000 / thin[0].max(thin[1]).max(1)).min(1000);
        return mix(tone, t.grid_bold, part as u32);
    }
    let within = |x: i32, y: i32, radius: i32| (u - x).pow(2) + (v - y).pow(2) < radius * radius;
    if marks & is::GIVEN != 0 && within(128, 128, 38) || marks & is::GIVEN_ASIDE != 0 && within(41, 41, 26) {
        return paints.given;
    }
    let within = 36 < u && u < 219;
    if marks & is::HELD != 0 && within && (u + v - 255).abs() < 36 {
        return paints.held;
    }
    if marks & is::STUCK != 0 && within && (u - v).abs() < 22 {
        return t.err;
    }
    tone
}

/// Numbers given to colours in the order they come.
#[derive(Default)]
pub(super) struct Fills {
    pub list: Vec<(u32, usize)>,
    nth: HashMap<u32, u16>,
}

impl Fills {
    pub fn number(&mut self, fill: u32, kind: usize) -> u16 {
        *self.nth.entry(fill).or_insert_with(|| {
            self.list.push((fill, kind));
            self.list.len() as u16 - 1
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Body {
        /// Twice the area of every triangle of the top, as seen from straight above.
        pub fn least_piece(&self) -> f32 {
            let cut = self.cut;
            let mut least = f32::MAX;
            for k in 0..self.w * self.h * cut * cut {
                let (x, y) = (k % (self.w * cut), k / (self.w * cut));
                if self.faces[0][y / cut * self.w + x / cut] != HOLE {
                    let [a, b, c, d] = self.piece(x, y).map(|i| self.corners[i]);
                    let size = |p: [f32; 3], q: [f32; 3], r: [f32; 3]| {
                        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
                    };
                    least = least.min(size(a, b, c)).min(size(a, c, d));
                }
            }
            least
        }
    }
}
