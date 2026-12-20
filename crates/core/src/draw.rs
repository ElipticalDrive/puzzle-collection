//! Drawing: puzzles emit a flat command buffer for the part of the board
//! that is on screen, and the client replays it onto a canvas.
//!
//! Coordinates are in world units (one grid cell is 1×1). The buffer is a
//! `Vec<f32>` so the browser can read it straight out of WebAssembly memory
//! with no copying or parsing. Colours are `0xRRGGBB`, exact in an `f32`.
//!
//! Wire format, one command after another:
//!
//! | op | fields                              |
//! |----|-------------------------------------|
//! | 1  | rect: x y w h colour                |
//! | 2  | line: x1 y1 x2 y2 width colour      |
//! | 3  | disc: cx cy r colour                |
//! | 4  | text: x y size colour offset length |
//! | 5  | ring: cx cy r width colour          |
//! | 6  | tri: x1 y1 x2 y2 x3 y3 colour       |
//!
//! The client knows a colour of [`colour`] by its value alone (to show it in
//! grey on request), so no theme colour equals one. A colour a puzzle mixes
//! from one of them is made with [`tint`] (or told with [`follows`]), so that
//! it goes grey with it.
//!
//! Text is centred on (x, y); offset/length index the separate text buffer.

/// Shared colours for puzzles that need "colour 1, colour 2, ...".
pub const PALETTE: [u32; 12] = [
    0xE5564B, 0x4A8FE0, 0x5DB761, 0xF0C53E, 0x9D62C4, 0xF08B3A, 0x3EC1C1, 0xE884B8, 0x8E6F52, 0xA9D650, 0x5C6FDD,
    0x9AA3AD,
];

/// The most colours a puzzle asks [`colour`] for.
pub const COLOURS: usize = 64;

/// Colour `k` (from 0) of as many as a puzzle asks for: [`PALETTE`], then
/// generated ones. Their hues step by the golden angle while saturation and
/// lightness go round [`SHADES`], so colours next to each other in number
/// differ; all are light enough for dark text on them. The first 64 are
/// pairwise at least 11 apart (CIELAB, ΔE76).
pub fn colour(k: usize) -> u32 {
    if let Some(&own) = PALETTE.get(k) {
        return own;
    }
    let hue = (197_000 + (k - PALETTE.len()) as u64 * 137_508) % 360_000;
    let (saturation, mut lightness) = SHADES[(k - PALETTE.len()) % SHADES.len()];
    loop {
        let [r, g, b] = hsl(hue as u32, saturation, lightness);
        // Perceived brightness, 0..=255000: blues need lifting.
        if 299 * r + 587 * g + 114 * b >= 125_000 || lightness >= 1000 {
            return r << 16 | g << 8 | b;
        }
        lightness += 10;
    }
}

/// Saturation and lightness, in thousandths, of the generated colours.
const SHADES: [(u32, u32); 5] = [(360, 350), (1000, 420), (590, 760), (530, 640), (660, 390)];

/// Red, green and blue (0..=255) of a hue in thousandths of a degree with
/// saturation and lightness in thousandths. In integers, so that every
/// platform gets the same colour.
fn hsl(hue: u32, saturation: u32, lightness: u32) -> [u32; 3] {
    let chroma = (1000 - (2 * lightness).abs_diff(1000)) * saturation / 1000;
    let x = chroma * (60_000 - (hue % 120_000).abs_diff(60_000)) / 60_000;
    let rgb = match hue / 60_000 {
        0 => [chroma, x, 0],
        1 => [x, chroma, 0],
        2 => [0, chroma, x],
        3 => [0, x, chroma],
        4 => [x, 0, chroma],
        _ => [chroma, 0, x],
    };
    let low = lightness - chroma / 2;
    rgb.map(|v| ((v + low) * 255 + 500) / 1000)
}

thread_local! {
    /// The mixed colours made so far, each with the shared colour it follows.
    static TINTS: std::cell::RefCell<Vec<(u32, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `part` of `whole` parts of the shared colour `of`, the rest of `under`.
pub fn tint(of: u32, under: u32, part: u32, whole: u32) -> u32 {
    follows(blend(of, under, part, whole), of)
}

/// [`tint`], not noted: for pixels, which are made of the player's own colours at once.
pub fn blend(of: u32, under: u32, part: u32, whole: u32) -> u32 {
    let one = |s: u32| ((of >> s & 255) * part + (under >> s & 255) * (whole - part)) / whole;
    one(16) << 16 | one(8) << 8 | one(0)
}

/// Note that `mixed` was made from the shared colour `of`; returns `mixed`. A
/// theme colour or a shared colour follows no other.
pub fn follows(mixed: u32, of: u32) -> u32 {
    let own = |t: &Theme| {
        [
            t.bg,
            t.cell,
            t.given,
            t.grid,
            t.grid_bold,
            t.ink,
            t.ink_soft,
            t.accent,
            t.accent_bg,
            t.good,
            t.good_bg,
            t.err,
            t.err_bg,
        ]
        .contains(&mixed)
    };
    if mixed != of && !own(&Theme::LIGHT) && !own(&Theme::DARK) {
        TINTS.with_borrow_mut(|tints| {
            if !tints.contains(&(mixed, of)) && !(0..COLOURS).any(|k| colour(k) == mixed) {
                tints.push((mixed, of));
            }
        });
    }
    mixed
}

/// Mixed colour number `k` of those made so far, as (colour, the shared colour
/// it follows). The list only grows.
pub fn tint_at(k: usize) -> Option<(u32, u32)> {
    TINTS.with_borrow(|tints| tints.get(k).copied())
}

/// How many [`tint_at`] has.
pub fn tint_count() -> usize {
    TINTS.with_borrow(Vec::len)
}

pub struct Theme {
    /// Page background, outside the board.
    pub bg: u32,
    /// An empty cell.
    pub cell: u32,
    /// A cell that is part of the puzzle as given.
    pub given: u32,
    pub grid: u32,
    pub grid_bold: u32,
    pub ink: u32,
    pub ink_soft: u32,
    pub accent: u32,
    pub accent_bg: u32,
    pub good: u32,
    pub good_bg: u32,
    pub err: u32,
    pub err_bg: u32,
}

impl Theme {
    pub const LIGHT: Theme = Theme {
        bg: 0xF3F1EC,
        cell: 0xFFFFFF,
        given: 0xE9E6DF,
        grid: 0xC9C5BB,
        grid_bold: 0x3A3833,
        ink: 0x23221F,
        ink_soft: 0x8B877D,
        accent: 0x2F6FDB,
        accent_bg: 0xD6E4FB,
        good: 0x2E9E5B,
        good_bg: 0xD5F0DF,
        err: 0xD23C3C,
        err_bg: 0xF9D6D3,
    };
    pub const DARK: Theme = Theme {
        bg: 0x17181B,
        cell: 0x24262B,
        given: 0x33363D,
        grid: 0x44474F,
        grid_bold: 0xC9CBD1,
        ink: 0xECEDEF,
        ink_soft: 0x8A8E98,
        accent: 0x6FA4F5,
        accent_bg: 0x263A5C,
        good: 0x56C482,
        good_bg: 0x1F4532,
        err: 0xF06A64,
        err_bg: 0x5A2826,
    };
}

/// The visible part of the board.
#[derive(Clone, Copy)]
pub struct View {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Screen pixels per world unit.
    pub scale: f32,
}

impl View {
    /// Level of detail: 1 when cells are big enough to draw individually,
    /// otherwise how many cells to step over per sample. This bounds the work
    /// per frame by the size of the screen, never by the size of the puzzle.
    pub fn stride(&self) -> usize {
        if self.scale >= 2.0 { 1 } else { (2.0 / self.scale.max(1e-6)).ceil() as usize }
    }

    /// Visible cell range of a `w`×`h` grid as `(x0, y0, x1, y1, stride)`,
    /// with the start aligned to the stride so sampling is stable under
    /// panning.
    pub fn cells(&self, w: usize, h: usize) -> (usize, usize, usize, usize, usize) {
        let s = self.stride();
        let lo = |v: f32, max: usize| (v.floor().max(0.0) as usize).min(max) / s * s;
        let hi = |v: f32, max: usize| (v.ceil().max(0.0) as usize).min(max);
        (lo(self.x0, w), lo(self.y0, h), hi(self.x1, w), hi(self.y1, h), s)
    }
}

#[derive(Default)]
pub struct Canvas {
    /// Screen pixels per world unit as the client paints the commands, where
    /// that is not [`View::scale`] (it draws a small view as at a large one:
    /// web/app.js `DETAIL`); 0: it is.
    pub shown: f32,
    /// Leave out what shows only a body's shape (Map Coloring's net and
    /// shading on a surface with holes): the player can switch it off.
    pub plain: bool,
    pub cmds: Vec<f32>,
    pub text: Vec<u8>,
}

impl Canvas {
    /// The screen pixels per world unit while cells are too small for thin
    /// lines to be seen; `None` at normal zoom.
    pub fn tiny(&self, v: &View) -> Option<f32> {
        let px = if self.shown > 0.0 { self.shown } else { v.scale };
        (px < 12.0).then_some(px)
    }

    /// The colour of each command, and the box (x0, y0, x1, y1) around what it
    /// draws; a text's is as wide as figures are.
    pub fn boxes(&self) -> impl Iterator<Item = (u32, [f32; 4])> {
        let mut rest = &self.cmds[..];
        std::iter::from_fn(move || {
            let around = |x: f32, y: f32, rx: f32, ry: f32| [x - rx, y - ry, x + rx, y + ry];
            let (length, colour, at) = match *rest {
                [1.0, x, y, w, h, colour, ..] => (6, colour, [x, y, x + w, y + h]),
                [2.0, x1, y1, x2, y2, width, colour, ..] => {
                    let r = width / 2.0;
                    (7, colour, [x1.min(x2) - r, y1.min(y2) - r, x1.max(x2) + r, y1.max(y2) + r])
                }
                [3.0, x, y, r, colour, ..] => (5, colour, around(x, y, r, r)),
                [4.0, x, y, size, colour, _, n, ..] => (7, colour, around(x, y, 0.3 * size * n, 0.5 * size)),
                [5.0, x, y, r, width, colour, ..] => (6, colour, around(x, y, r + width / 2.0, r + width / 2.0)),
                [6.0, ax, ay, bx, by, cx, cy, colour, ..] => {
                    (8, colour, [ax.min(bx).min(cx), ay.min(by).min(cy), ax.max(bx).max(cx), ay.max(by).max(cy)])
                }
                _ => return None,
            };
            rest = &rest[length..];
            Some((colour as u32, at))
        })
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
        self.text.clear();
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        self.cmds.extend_from_slice(&[1.0, x, y, w, h, color as f32]);
    }

    /// A line `width` world units wide (never thinner than one pixel).
    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: u32) {
        self.cmds.extend_from_slice(&[2.0, x1, y1, x2, y2, width, color as f32]);
    }

    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, color: u32) {
        self.cmds.extend_from_slice(&[3.0, cx, cy, r, color as f32]);
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: u32) {
        self.cmds.extend_from_slice(&[5.0, cx, cy, r, width, color as f32]);
    }

    /// A filled triangle. Its corners snap to whole pixels as a rectangle's do,
    /// so that level and upright edges meet what is beside them exactly. A
    /// slanting edge is blended with what is under it: where two colours meet
    /// along one, fill under both with the first and lay the second over it.
    pub fn tri(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32), color: u32) {
        self.cmds.extend_from_slice(&[6.0, a.0, a.1, b.0, b.1, c.0, c.1, color as f32]);
    }

    pub fn text(&mut self, x: f32, y: f32, size: f32, color: u32, s: &str) {
        let off = self.text.len();
        self.text.extend_from_slice(s.as_bytes());
        self.cmds.extend_from_slice(&[4.0, x, y, size, color as f32, off as f32, s.len() as f32]);
    }

    /// A number, without allocating.
    pub fn num(&mut self, x: f32, y: f32, size: f32, color: u32, mut n: u64) {
        let mut buf = [0u8; 20];
        let mut i = buf.len();
        loop {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let off = self.text.len();
        self.text.extend_from_slice(&buf[i..]);
        self.cmds.extend_from_slice(&[4.0, x, y, size, color as f32, off as f32, (buf.len() - i) as f32]);
    }

    /// The heavy outer frame of a `w`×`h` board.
    pub fn frame(&mut self, t: &Theme, w: usize, h: usize) {
        let (w, h, width) = (w as f32, h as f32, 0.07);
        let e = width / 2.0;
        self.line(-e, 0.0, w + e, 0.0, width, t.grid_bold);
        self.line(-e, h, w + e, h, width, t.grid_bold);
        self.line(0.0, -e, 0.0, h + e, width, t.grid_bold);
        self.line(w, -e, w, h + e, width, t.grid_bold);
    }

    /// Thin grid lines for the visible part of a `w`×`h` grid, with every
    /// `bold_x`-th vertical and `bold_y`-th horizontal line drawn heavy
    /// (0 for none). The outer frame is always heavy.
    pub fn grid(&mut self, v: &View, t: &Theme, w: usize, h: usize, bold_x: usize, bold_y: usize) {
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let (fx0, fy0, fx1, fy1) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
        let is_bold = |i: usize, n: usize, every: usize| i == 0 || i == n || (every > 0 && i.is_multiple_of(every));
        for pass in 0..2 {
            let bold = pass == 1;
            if !bold && (s > 1 || v.scale < 5.0) {
                continue;
            }
            let (width, color) = if bold { (0.07, t.grid_bold) } else { (0.0, t.grid) };
            // Heavy lines overshoot by half their width so corners are square.
            let e = width / 2.0;
            for x in x0..=x1 {
                if is_bold(x, w, bold_x) == bold {
                    self.line(x as f32, fy0 - e, x as f32, fy1 + e, width, color);
                }
            }
            for y in y0..=y1 {
                if is_bold(y, h, bold_y) == bold {
                    self.line(fx0 - e, y as f32, fx1 + e, y as f32, width, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_theme_colour_is_a_shared_colour() {
        for t in [Theme::LIGHT, Theme::DARK] {
            let theme = [
                t.bg,
                t.cell,
                t.given,
                t.grid,
                t.grid_bold,
                t.ink,
                t.ink_soft,
                t.accent,
                t.accent_bg,
                t.good,
                t.good_bg,
                t.err,
                t.err_bg,
            ];
            for k in 0..COLOURS {
                assert!(!theme.contains(&colour(k)), "colour {k} is a theme colour");
            }
        }
    }

    /// The page walks the buffer by each command's length.
    #[test]
    fn a_triangle_is_eight_numbers() {
        let mut c = Canvas::default();
        c.tri((0.0, 1.0), (2.0, 3.0), (4.0, 5.0), 0xFFFFFF);
        c.rect(0.0, 0.0, 1.0, 1.0, 0);
        assert_eq!(c.cmds[..9], [6.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 16777215.0, 1.0]);
    }

    #[test]
    fn a_tint_is_noted_with_its_shared_colour() {
        let before = tint_count();
        let water = tint(PALETTE[1], Theme::LIGHT.cell, 1, 4);
        assert_eq!(tint(PALETTE[1], Theme::LIGHT.cell, 1, 4), water);
        assert_eq!(tint_count(), before + 1);
        assert_eq!(tint_at(before), Some((water, PALETTE[1])));
        assert_eq!(tint(PALETTE[1], Theme::LIGHT.cell, 0, 4), Theme::LIGHT.cell);
        assert_eq!(tint(PALETTE[1], Theme::LIGHT.cell, 4, 4), PALETTE[1]);
        assert_eq!(tint_count(), before + 1, "a theme or shared colour follows none");
    }

    fn linear(colour: u32) -> [f64; 3] {
        [16, 8, 0].map(|shift| {
            let v = (colour >> shift & 255) as f64 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        })
    }

    fn luminance(colour: u32) -> f64 {
        let [r, g, b] = linear(colour);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn lab(colour: u32) -> [f64; 3] {
        let [r, g, b] = linear(colour);
        let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let x = f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047);
        let y = f(luminance(colour));
        let z = f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883);
        [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
    }

    #[test]
    fn the_first_twelve_colours_are_the_palette() {
        let old = [
            0xE5564B, 0x4A8FE0, 0x5DB761, 0xF0C53E, 0x9D62C4, 0xF08B3A, 0x3EC1C1, 0xE884B8, 0x8E6F52, 0xA9D650,
            0x5C6FDD, 0x9AA3AD,
        ];
        assert_eq!(std::array::from_fn(colour), old);
    }

    #[test]
    fn sixty_four_colours_are_apart_and_take_dark_text() {
        let labs: Vec<[f64; 3]> = (0..64).map(|k| lab(colour(k))).collect();
        let mut closest = f64::MAX;
        for i in 0..64 {
            for j in 0..i {
                let d: f64 = (0..3).map(|a| (labs[i][a] - labs[j][a]).powi(2)).sum();
                closest = closest.min(d.sqrt());
            }
        }
        println!("closest two of 64 colours: {closest:.2}");
        assert!(closest >= 11.0, "{closest}");
        for k in 12..64 {
            let contrast = (luminance(colour(k)) + 0.05) / (luminance(0x1B1C1F) + 0.05);
            assert!(contrast >= 4.0, "colour {k}: {contrast}");
        }
    }
}
