//! Boards of tiles: every cell shows one of a few pictures, so a frame names
//! pictures instead of sending each cell's drawing commands.
//!
//! The client draws every picture once into a square *sprite*, at a resolution
//! at or just above the screen's, and gives the sprites to a [`TilePainter`].
//! A frame then goes from the pixels of the screen to those of the sprites: a
//! pixel is the mean of the sprite pixels (*texels*) it covers, weighted by how
//! much of each it covers, whichever cells they belong to. So there is no seam
//! between cells, a line weighs the same wherever it falls, and a pixel that
//! covers many cells gets the mean of their colours.
//!
//! The board is never put together at the sprites' resolution. The mean is taken
//! along x and then along y, and since the cells stand in a grid, where a column
//! or row of pixels falls is worked out once for all: one row of texels at a time
//! is laid out from the sprites of a row of cells, averaged along x into pixels
//! and added, by weight, to the one or two rows of pixels that cover it.

use crate::{Canvas, Theme, View};

/// Where the tiles are on the board: `w`×`h` unit cells from (`x`, `y`).
#[derive(Clone, Copy)]
pub struct TileGrid {
    pub x: f32,
    pub y: f32,
    pub w: usize,
    pub h: usize,
}

/// What a game offers whose cells are tiles (see [`crate::Rules::tiles`]).
pub trait Tiles {
    fn grid(&self) -> TileGrid;
    /// How many different tiles there are, at most 65536. The tiles must not
    /// change while the game is loaded.
    fn count(&self) -> usize;
    /// Draw a tile into the cell from (0, 0) to (1, 1), background included,
    /// in full detail. What reaches over the cell is cut off, so a line on a
    /// border between cells has to be part of the tiles on both its sides.
    fn draw_tile(&self, tile: usize, theme: &Theme, canvas: &mut Canvas);
    /// The tiles of row `y` from column `x0` on, as many as `out` takes.
    /// `moving`: the last move is being shown, and what moves is left out.
    fn row(&self, y: usize, x0: usize, moving: bool, out: &mut [u16]);
    /// Draw what is not a tile, over the tiles: the frame, a cursor, and for
    /// `t` below 1 what the last move moves, `t` of the way done.
    fn draw_over(&self, view: &View, theme: &Theme, canvas: &mut Canvas, t: f32);
}

/// The pixels a frame fills, and where the board is on them.
#[derive(Clone, Copy, PartialEq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// Pixels per world unit.
    pub scale: f64,
    /// The pixel position of the world's (0, 0).
    pub x: f64,
    pub y: f64,
}

/// Paints frames from sprites. A colour is four bytes in memory, red, green,
/// blue and alpha, as a browser's `ImageData` has them.
#[derive(Default)]
pub struct TilePainter {
    size: usize,
    sprites: Vec<u32>,
    pixels: Vec<u32>,
    tiles: Vec<u16>,
    texels: Vec<u64>,
    /// A row of texels averaged into pixels, and the sum for a row of pixels.
    row: Vec<u64>,
    sum: Vec<u64>,
}

/// Four colour channels in one word with room to multiply each by 256.
const LANES: u64 = 0x00FF_00FF_00FF_00FF;
const HALF: u64 = 0x0080_0080_0080_0080;

fn spread(c: u32) -> u64 {
    let c = c as u64;
    let c = (c | c << 16) & 0x0000_FFFF_0000_FFFF;
    (c | c << 8) & LANES
}

/// The four channels of a sum whose weights add up to 256.
fn settle(sum: u64) -> u64 {
    (sum + HALF) >> 8 & LANES
}

fn pack(c: u64) -> u32 {
    let c = (c | c >> 8) & 0x0000_FFFF_0000_FFFF;
    (c | c >> 16) as u32
}

/// The least rows of cells a pixel is averaged over where it covers more.
const ROWS: f64 = 1.5;

/// For each pixel of a stretch along one axis, the texels it covers.
struct Cover {
    /// The first pixel of the stretch that touches the board.
    from: usize,
    /// The first texel of each, counted from the board's edge.
    first: Vec<i64>,
    /// `taps` weights for each, out of 256.
    weights: Vec<u64>,
    taps: usize,
}

impl Cover {
    /// `pixels` along the axis, the board from `at` on, `cells` long at
    /// `scale` pixels and `size` texels a cell.
    fn new(pixels: usize, at: f64, cells: usize, scale: f64, size: usize) -> Cover {
        let step = size as f64 / scale;
        let from = at.floor().clamp(0.0, pixels as f64) as usize;
        let to = (at + cells as f64 * scale).ceil().clamp(from as f64, pixels as f64) as usize;
        let taps = step.ceil() as usize + 1;
        let (mut first, mut weights) = (Vec::with_capacity(to - from), Vec::with_capacity((to - from) * taps));
        for p in from..to {
            let start = (p as f64 - at) * step;
            let texel = start.floor();
            first.push(texel as i64);
            let mut before = 0;
            for k in 1..=taps {
                let covered = ((texel + k as f64 - start) / step).min(1.0);
                let upto = if k == taps { 256 } else { (covered * 256.0).round() as u64 };
                weights.push(upto - before);
                before = upto;
            }
        }
        Cover { from, first, weights, taps }
    }
}

/// Average `texels` along x into `out`.
fn shrink(texels: &[u64], cover: &Cover, base: i64, out: &mut [u64]) {
    fn fixed<const TAPS: usize>(texels: &[u64], cover: &Cover, base: i64, out: &mut [u64]) {
        for ((out, &first), weights) in out.iter_mut().zip(&cover.first).zip(cover.weights.as_chunks::<TAPS>().0) {
            let from = (first - base) as usize;
            let texels: &[u64; TAPS] = texels[from..from + TAPS].try_into().expect("TAPS texels");
            let mut sum = 0;
            for k in 0..TAPS {
                sum += texels[k] * weights[k];
            }
            *out = settle(sum);
        }
    }
    match cover.taps {
        2 => fixed::<2>(texels, cover, base, out),
        3 => fixed::<3>(texels, cover, base, out),
        4 => fixed::<4>(texels, cover, base, out),
        taps => {
            for ((out, &first), weights) in out.iter_mut().zip(&cover.first).zip(cover.weights.chunks_exact(taps)) {
                let from = (first - base) as usize;
                *out = settle(texels[from..from + taps].iter().zip(weights).map(|(t, w)| t * w).sum());
            }
        }
    }
}

impl TilePainter {
    /// Room for `count` sprites of `size`×`size` texels, one after another, to
    /// be filled in by the caller. They hold until the next call.
    pub fn sprites(&mut self, count: usize, size: usize) -> &mut [u32] {
        self.size = size;
        self.sprites.clear();
        self.sprites.resize(count * size * size, 0);
        &mut self.sprites
    }

    /// Paint the tiles on `frame`, all around them in `background` (0xRRGGBB).
    /// `moving` as in [`Tiles::row`]. Without sprites for every tile nothing
    /// but background is painted. The sprites should have at least as many
    /// texels a cell as the frame has pixels.
    pub fn paint(&mut self, board: &dyn Tiles, moving: bool, background: u32, frame: &Frame) -> &[u32] {
        let [_, r, g, b] = background.to_be_bytes();
        let back = u32::from_le_bytes([r, g, b, 255]);
        self.pixels.clear();
        self.pixels.resize(frame.width * frame.height, back);
        let (grid, n, scale) = (board.grid(), self.size, frame.scale);
        let area = n * n;
        if area == 0 || self.sprites.len() < board.count() * area {
            return &self.pixels;
        }
        let across = Cover::new(frame.width, frame.x + grid.x as f64 * scale, grid.w, scale, n);
        // With three cells or more to a pixel, some rows stand for those next to them. Which, depends
        // on the board only, so panning does not change it.
        let skip = if n == 1 { ((ROWS * scale).recip() as usize).max(1) } else { 1 };
        let rows = grid.h.div_ceil(skip);
        let down = Cover::new(frame.height, frame.y + grid.y as f64 * scale, rows, scale * skip as f64, n);
        let width = across.first.len();
        let Some((&left, &right)) = across.first.first().zip(across.first.last()) else { return &self.pixels };

        // The cells a row of texels is laid out for, some of them perhaps off the board.
        let size = n as i64;
        let cells = left.div_euclid(size)..(right + across.taps as i64 - 1).div_euclid(size) + 1;
        let base = cells.start * size;
        let on = cells.start.max(0)..cells.end.min(grid.w as i64);
        self.texels.clear();
        self.texels.resize((cells.end - cells.start) as usize * n, spread(back));
        self.tiles.clear();
        self.tiles.resize((on.end - on.start).max(0) as usize, 0);
        let inner = (on.start * size - base) as usize..(on.end * size - base) as usize;
        self.row.clear();
        self.row.resize(width, 0);

        let (mut tiles_of, mut row_of) = (i64::MIN, i64::MIN);
        for (i, (&first, weights)) in down.first.iter().zip(down.weights.chunks_exact(down.taps)).enumerate() {
            self.sum.clear();
            self.sum.resize(width, HALF);
            for (texel, &weight) in (first..).zip(weights) {
                if weight == 0 {
                    continue;
                }
                // Two rows of pixels that share a row of texels follow each other.
                if texel != row_of {
                    row_of = texel;
                    let y = texel.div_euclid(size);
                    if y < 0 || y >= rows as i64 {
                        self.row.fill(spread(back));
                    } else {
                        if y != tiles_of {
                            tiles_of = y;
                            board.row(y as usize * skip, on.start as usize, moving, &mut self.tiles);
                        }
                        let line = texel.rem_euclid(size) as usize * n;
                        for (cell, &tile) in self.texels[inner.clone()].chunks_exact_mut(n).zip(&self.tiles) {
                            let from = tile as usize * area + line;
                            for (texel, &colour) in cell.iter_mut().zip(&self.sprites[from..from + n]) {
                                *texel = spread(colour);
                            }
                        }
                        shrink(&self.texels, &across, base, &mut self.row);
                    }
                }
                for (sum, &colour) in self.sum.iter_mut().zip(&self.row) {
                    *sum += colour * weight;
                }
            }
            let at = (down.from + i) * frame.width + across.from;
            for (pixel, &sum) in self.pixels[at..at + width].iter_mut().zip(&self.sum) {
                *pixel = pack(sum >> 8 & LANES);
            }
        }
        &self.pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;

    /// Tiles in no order, on a board that does not begin at (0, 0).
    struct Patches(TileGrid);

    fn tile_at(x: usize, y: usize) -> usize {
        (x * 7 + y * 13 + x * y) % 5
    }

    impl Tiles for Patches {
        fn grid(&self) -> TileGrid {
            self.0
        }
        fn count(&self) -> usize {
            5
        }
        fn draw_tile(&self, _: usize, _: &Theme, _: &mut Canvas) {}
        fn row(&self, y: usize, x0: usize, _: bool, out: &mut [u16]) {
            assert!(y < self.0.h && x0 + out.len() <= self.0.w);
            for (k, out) in out.iter_mut().enumerate() {
                *out = tile_at(x0 + k, y) as u16;
            }
        }
        fn draw_over(&self, _: &View, _: &Theme, _: &mut Canvas, _: f32) {}
    }

    const BACK: u32 = 0x10_80_F0;

    /// The mean over a pixel worked out from the definition.
    fn expected(sprites: &[u32], n: usize, grid: TileGrid, f: &Frame, px: usize, py: usize) -> [f64; 4] {
        let step = n as f64 / f.scale;
        let begin = |p: usize, at: f64, corner: f32| (p as f64 - at - corner as f64 * f.scale) * step;
        let (u, v) = (begin(px, f.x, grid.x), begin(py, f.y, grid.y));
        let share = |t: f64, from: f64| ((t + 1.0).min(from + step) - t.max(from)).max(0.0) / step;
        let mut mean = [0.0; 4];
        for ty in v.floor() as i64..(v + step).ceil() as i64 {
            for tx in u.floor() as i64..(u + step).ceil() as i64 {
                let (w, h) = ((grid.w * n) as i64, (grid.h * n) as i64);
                let colour = if tx < 0 || ty < 0 || tx >= w || ty >= h {
                    [0x10, 0x80, 0xF0, 255]
                } else {
                    let (tx, ty) = (tx as usize, ty as usize);
                    sprites[tile_at(tx / n, ty / n) * n * n + ty % n * n + tx % n].to_le_bytes()
                };
                for (mean, c) in mean.iter_mut().zip(colour) {
                    *mean += c as f64 * share(tx as f64, u) * share(ty as f64, v);
                }
            }
        }
        mean
    }

    #[test]
    fn a_pixel_is_the_mean_of_what_it_covers() {
        let mut rng = Rng::new(5);
        let mut painter = TilePainter::default();
        let grid = TileGrid { x: 1.0, y: 0.5, w: 9, h: 7 };
        // From several cells a pixel to several pixels a cell, the board in and partly out of the frame.
        for (scale, n) in [(0.35, 1), (0.4, 1), (1.0, 1), (1.7, 2), (4.9, 5), (5.0, 5), (6.3, 7), (12.4, 13)] {
            for (x, y) in [(3.0, 2.0), (3.37, 1.81), (-0.5 * scale, -2.25 * scale), (-3.3 * scale, 4.0), (900.0, 0.0)] {
                for texel in painter.sprites(5, n) {
                    *texel = rng.below(1 << 24) as u32 | 0xFF00_0000;
                }
                let sprites = painter.sprites.clone();
                let f = Frame { width: 41, height: 37, scale, x, y };
                let pixels = painter.paint(&Patches(grid), false, BACK, &f);
                assert_eq!(pixels.len(), 41 * 37);
                for (i, pixel) in pixels.iter().enumerate() {
                    let want = expected(&sprites, n, grid, &f, i % 41, i / 41);
                    for (got, want) in pixel.to_le_bytes().into_iter().zip(want) {
                        assert!(
                            (got as f64 - want).abs() < 4.0,
                            "scale {scale} at {x},{y}, pixel {i}: {got} for {want}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn one_colour_stays_itself_and_missing_sprites_are_background() {
        let mut painter = TilePainter::default();
        let grid = TileGrid { x: 0.0, y: 0.0, w: 50, h: 50 };
        let colour = u32::from_le_bytes([0x10, 0x80, 0xF0, 255]);
        let f = Frame { width: 30, height: 30, scale: 2.7, x: 4.3, y: -9.1 };
        assert!(painter.paint(&Patches(grid), false, BACK, &f).iter().all(|&p| p == colour));
        for (scale, n) in [(0.07, 1), (0.31, 1), (2.7, 3), (11.6, 12)] {
            painter.sprites(5, n).fill(colour);
            let f = Frame { scale, ..f };
            assert!(painter.paint(&Patches(grid), false, BACK, &f).iter().all(|&p| p == colour), "scale {scale}");
        }
    }
}
