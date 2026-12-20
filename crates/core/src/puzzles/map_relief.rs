//! How a Map Coloring board on a surface with holes shows that it is the top
//! of a rounded body: shading, and an even net on its skin as seen from above.
//!
//! The slab is flat, and within [`Relief::band`] cells of a rim it turns down
//! like a quarter circle. With `t` = 1 at the rim and 0 where the band begins,
//! its slope there is asin(t), and the skin from the band's beginning to the
//! point is band * asin(t) long where one sees band * t. A point of the skin is
//! therefore named by where it is seen plus [`spare`], the length that is lost
//! from sight, towards the rim: there the net's lines crowd together.
//!
//! Each rim (the board's four sides, every hole) adds a pull of its own, and
//! its own slope. Where two bands meet, the pulls and slopes of both fade out
//! or cancel: there is no crease, however narrow the slab is.
//!
//! A hole's outline is a staircase. The light goes by the distance from it,
//! smoothed. The net needs a rounder shape, or its lines would cross at corners:
//! there the distance is measured from the hole's core, the cells some way
//! inside it, less that way. The most it pulls is [`ROOM`] of that way, so a
//! small hole has a narrow band.

use super::map_surface::HOLE;
use crate::draw::{COLOURS, colour, follows, tint_at, tint_count};
use crate::{Canvas, Theme, View};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

/// The band's width for a board's short side, in cells: a quarter of it, but no
/// more than 10, where boards are not so large that this would not be seen.
pub(super) fn band(short: f32) -> f32 {
    (short / 4.0).clamp(4.0, 10.0).max((short / 14.0).min(24.0))
}

/// How far apart the net's lines are on the skin with `px` pixels a cell, in
/// whole cells: 2, or 4 where the band is wide, and half as far (the lines
/// there were stay) as soon as they are [`APART`] pixels apart then.
fn step(band: f32, px: f32) -> f32 {
    let mut step = if band < 13.0 { 2.0 } else { 4.0 };
    while step > 1.0 && px * step / 2.0 >= APART {
        step /= 2.0;
    }
    step
}
const APART: f32 = 20.0;

/// Into how many parts each side of a cell is cut to be shaded, so that no stairs show.
fn parts(px: f32) -> usize {
    match px {
        ..14.0 => 1,
        ..28.0 => 2,
        _ => 4,
    }
}

/// Where the net's lines lie in the flat part: never on those between cells.
const PHASE: f32 = 0.25;
/// The most that a hole pulls the skin in, as a share of its core's depth: at 1
/// lines would meet in the hole's middle.
const ROOM: f32 = 0.75;
/// The steps from flat to the strongest light or shade.
const LEVELS: i32 = 8;
const TONES: usize = 2 * LEVELS as usize + 1;
/// The most that is mixed in for light (of white) and shade (of black), in
/// thousandths, for few colours and for many, and for a region without colour.
pub(super) const LIGHT: [u32; 3] = [180, 50, 110];
pub(super) const SHADE: [u32; 3] = [220, 50, 260];
/// The most of the dark (or on dark cells the light) that a line of the net has, in thousandths.
const LINE: u32 = 260;
/// The pixels between the net's lines below which none is drawn, and from which they are at full strength.
const SEEN: (f32, f32) = (6.0, 14.0);

/// The skin out of sight between the band's beginning and `d` from the rim.
fn spare(d: f32, band: f32) -> f32 {
    let t = (1.0 - d / band).clamp(0.0, 1.0);
    band * (t.asin() - t)
}

/// How far down the body has turned at `d` from the rim: 0 flat, 1 upright.
fn tilt(d: f32, band: f32) -> f32 {
    (1.0 - d / band).clamp(0.0, 1.0)
}

/// For each cell of a `w`×`h` grid the source nearest to it, centre to centre;
/// in time linear in the cells. There must be a source.
pub(super) fn nearest(w: usize, h: usize, source: &[bool]) -> Vec<u32> {
    const NONE: i64 = i64::MAX;
    // In each column first, then along each row: of the parabolas over the
    // columns' distances the lowest counts.
    let mut rows = vec![NONE; w * h];
    for x in 0..w {
        let mut last = NONE;
        for y in 0..h {
            if source[y * w + x] {
                last = y as i64;
            }
            rows[y * w + x] = last;
        }
        last = NONE;
        for y in (0..h).rev() {
            if source[y * w + x] {
                last = y as i64;
            }
            let up = rows[y * w + x];
            if last != NONE && (up == NONE || last - (y as i64) < y as i64 - up) {
                rows[y * w + x] = last;
            }
        }
    }
    let mut out = vec![0; w * h];
    // The columns whose parabola is lowest somewhere, and from where on.
    let mut low: Vec<(usize, i64)> = Vec::with_capacity(w);
    for y in 0..h {
        let row = &rows[y * w..(y + 1) * w];
        let rise = |x: usize| (row[x] - y as i64).pow(2) + (x * x) as i64;
        low.clear();
        for x in (0..w).filter(|&x| row[x] != NONE) {
            let mut from = 0;
            while let Some(&(other, since)) = low.last() {
                // The first place where this one is lower.
                from = (rise(x) - rise(other)).div_euclid(2 * (x - other) as i64) + 1;
                if from > since {
                    break;
                }
                low.pop();
                from = 0;
            }
            if from < w as i64 {
                low.push((x, from));
            }
        }
        let mut k = 0;
        for x in 0..w {
            while k + 1 < low.len() && low[k + 1].1 <= x as i64 {
                k += 1;
            }
            out[y * w + x] = (row[low[k].0] as usize * w + low[k].0) as u32;
        }
    }
    out
}

/// The cells of each hole.
fn holes(cells: &[u32], w: usize, h: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    for start in 0..w * h {
        if cells[start] != HOLE || seen[start] {
            continue;
        }
        seen[start] = true;
        let mut hole = vec![start];
        let mut next = 0;
        while let Some(&i) = hole.get(next) {
            next += 1;
            let x = i % w;
            let sides = [(x > 0).then(|| i - 1), (x + 1 < w).then_some(i + 1), i.checked_sub(w), Some(i + w)];
            for j in sides.into_iter().flatten().filter(|&j| j < w * h && cells[j] == HOLE) {
                if !std::mem::replace(&mut seen[j], true) {
                    hole.push(j);
                }
            }
        }
        out.push(hole);
    }
    out
}

/// Each value's mean with those round it, in rows of `cols`.
fn smoothed(of: &[f32], cols: usize) -> Vec<f32> {
    let rows = of.len() / cols;
    let mean = |i: usize| {
        let (x, y) = (i % cols, i / cols);
        let round = (y.saturating_sub(1)..(y + 2).min(rows))
            .flat_map(|y| (x.saturating_sub(1)..(x + 2).min(cols)).map(move |x| y * cols + x));
        let (sum, count) = round.fold((0.0, 0.0), |(sum, count), j| (sum + of[j], count + 1.0));
        sum / count
    };
    (0..of.len()).map(mean).collect()
}

/// What a hole does to the board round it, by the cells it reaches.
struct Bowl {
    x: Range<usize>,
    y: Range<usize>,
    /// How far the skin seen at a cell's centre is pulled, right and down.
    pull: Vec<[f32; 2]>,
    /// The slope there, right and down, in 127ths.
    slope: Vec<[i8; 2]>,
}

impl Bowl {
    /// The hole of these cells on a `w`×`h` board.
    fn new(cells: &[usize], (w, h): (usize, usize), band: f32) -> Bowl {
        let (mut x, mut y) = (w..0, h..0);
        for i in cells {
            x = x.start.min(i % w)..x.end.max(i % w + 1);
            y = y.start.min(i / w)..y.end.max(i / w + 1);
        }
        let pad = band.ceil() as usize + 1;
        let (x, y) =
            (x.start.saturating_sub(pad)..(x.end + pad).min(w), y.start.saturating_sub(pad)..(y.end + pad).min(h));
        let cols = x.len();
        let mut hole = vec![false; cols * y.len()];
        for i in cells {
            hole[(i / w - y.start) * cols + i % w - x.start] = true;
        }
        // From each cell's centre to the nearest of some cells' centres.
        let ways = |to: &[bool]| -> Vec<[f32; 2]> {
            let way = |(from, to): (usize, u32)| {
                let to = to as usize;
                [(to % cols) as f32 - (from % cols) as f32, (to / cols) as f32 - (from / cols) as f32]
            };
            nearest(cols, y.len(), to).into_iter().enumerate().map(way).collect()
        };
        // Cells stand for what is within half a cell of their centres: beside
        // the outline, outside and inside, it is half a cell off.
        let solid: Vec<bool> = hole.iter().map(|hole| !hole).collect();
        let far = |ways: Vec<[f32; 2]>| ways.into_iter().map(|[dx, dy]| dx.hypot(dy) - 0.5);
        let deep: Vec<f32> = far(ways(&solid)).collect();
        let deepest = deep.iter().copied().fold(0.5, f32::max);

        // For the light.
        let mut off: Vec<f32> = far(ways(&hole)).zip(&deep).map(|(out, deep)| out.max(0.0) - deep.max(0.0)).collect();
        for _ in 0..2 {
            off = smoothed(&off, cols);
        }
        let reach = band.min(1.5 * deepest + 1.0);
        let rows = y.len();
        let lean = |i: usize| {
            let (x, y) = (i % cols, i / cols);
            let at = |x: usize, y: usize| off[y.min(rows - 1) * cols + x.min(cols - 1)];
            let dx = at(x.saturating_sub(1), y) - at(x + 1, y);
            let dy = at(x, y.saturating_sub(1)) - at(x, y + 1);
            // Where the ways to two sides of the hole part there is no direction.
            let part = tilt(off[i].max(0.0), reach) / dx.hypot(dy).max(0.5);
            [dx, dy].map(|d| (d * part * 127.0).round() as i8)
        };
        let slope = (0..off.len()).map(lean).collect();

        // For the net, from the core: as deep as it can be, less if cells of
        // the hole are far from what it stands for then.
        let wanted = (0.8 * deepest).min(band);
        let mut depth = (wanted - 0.5).ceil() + 0.5;
        if depth > deepest {
            depth -= 1.0;
        }
        let core = loop {
            let core: Vec<bool> = deep.iter().map(|d| *d >= depth - 0.001).collect();
            let ways = ways(&core);
            let left_out = |(way, hole): (&[f32; 2], &bool)| *hole && way[0].hypot(way[1]) > depth + 2.0;
            if depth <= 1.0 || depth <= 0.6 * deepest || !ways.iter().zip(&hole).any(left_out) {
                break ways;
            }
            depth -= 1.0;
        };
        let band = band.min(ROOM * depth / spare(0.0, 1.0));
        let drawn = |way: [f32; 2]| {
            let far = way[0].hypot(way[1]);
            let d = far - depth;
            // Inside the hole it goes down to nothing, so that the net is whole.
            let each = if d > 0.0 { spare(d, band) / far } else { spare(0.0, band) / depth };
            way.map(|d| d * each)
        };
        Bowl { x, y, pull: core.into_iter().map(drawn).collect(), slope }
    }

    /// Between what `of` is at the centres of the cells round a point.
    fn between<T: Copy + Into<f32>>(&self, of: &[[T; 2]], x: f32, y: f32) -> [f32; 2] {
        let (cols, rows) = (self.x.len(), self.y.len());
        let fx = (x - 0.5 - self.x.start as f32).clamp(0.0, (cols - 1) as f32);
        let fy = (y - 0.5 - self.y.start as f32).clamp(0.0, (rows - 1) as f32);
        let (ix, iy) = (fx as usize, fy as usize);
        let (px, py) = (fx - ix as f32, fy - iy as f32);
        let at = |x: usize, y: usize| of[y.min(rows - 1) * cols + x.min(cols - 1)].map(Into::into);
        let (a, b, c, d) = (at(ix, iy), at(ix + 1, iy), at(ix, iy + 1), at(ix + 1, iy + 1));
        let mix = |k: usize| (a[k] * (1.0 - px) + b[k] * px) * (1.0 - py) + (c[k] * (1.0 - px) + d[k] * px) * py;
        [mix(0), mix(1)]
    }

    /// How far the skin seen at a point is pulled, right and down.
    fn pull(&self, x: f32, y: f32) -> [f32; 2] {
        self.between(&self.pull, x, y)
    }

    /// The slope at a point, right and down.
    fn slope_at(&self, x: f32, y: f32) -> [f32; 2] {
        self.between(&self.slope, x, y).map(|s| s / 127.0)
    }

    /// The slope at the centre of a cell it reaches.
    fn slope(&self, x: usize, y: usize) -> [f32; 2] {
        self.slope[(y - self.y.start) * self.x.len() + x - self.x.start].map(|s| f32::from(s) / 127.0)
    }
}

/// The cells in view in the colours they are shown in.
pub(super) struct Lit {
    x: Range<usize>,
    y: Range<usize>,
    step: usize,
    /// By sampled cell: which of `tones` it has, or [`HOLE`].
    ids: Vec<u32>,
    /// A cell's colour, and that of the net's lines on it. Those of no cell are 0.
    tones: Vec<[u32; 2]>,
    /// The parts of cells that are lighter or darker than the cell: x, y, width, and which tone.
    fine: Vec<([f32; 3], u32)>,
    parts: usize,
}

impl Lit {
    fn id(&self, x: usize, y: usize) -> u32 {
        self.ids[(y - self.y.start) / self.step * self.x.len().div_ceil(self.step) + (x - self.x.start) / self.step]
    }

    /// The colour of a cell in view that is sampled; `None` in a hole.
    pub fn colour(&self, x: usize, y: usize) -> Option<u32> {
        let id = self.id(x, y);
        (id != HOLE).then(|| self.tones[id as usize][0])
    }

    /// What the cells' colours leave out, to be laid over them.
    pub fn draw_fine(&self, c: &mut Canvas) {
        for ([x, y, width], id) in &self.fine {
            c.rect(*x, *y, *width, 1.0 / self.parts as f32, self.tones[*id as usize][0]);
        }
    }
}

/// What a tone is made of: the fill, its kind and level, and the theme with the lines' strength.
type Tone = (u32, usize, i32, u32);

pub(super) struct Relief {
    w: usize,
    h: usize,
    /// How far from a rim the body begins to turn down, in cells.
    band: f32,
    bowls: Vec<Bowl>,
    /// Tones made so far, by fill, kind, level and theme: each is noted in draw.rs, which takes time.
    made: RefCell<HashMap<Tone, [u32; 2]>>,
}

impl Relief {
    pub fn new(cells: &[u32], w: usize, h: usize) -> Relief {
        let short = w.min(h) as f32;
        let band = band(short);
        let bowls = holes(cells, w, h).iter().map(|hole| Bowl::new(hole, (w, h), band)).collect();
        Relief { w, h, band, bowls, made: RefCell::default() }
    }

    /// How much of the light a slope (right, down) gets, from upper left: -1 to 1.
    fn light(slope: [f32; 2]) -> f32 {
        ((slope[0] + slope[1]) * -std::f32::consts::FRAC_1_SQRT_2).clamp(-1.0, 1.0)
    }

    /// What the sides do to the slope at a place along an axis of this length.
    fn side(&self, at: f32, length: usize) -> f32 {
        tilt(length as f32 - at, self.band) - tilt(at, self.band)
    }

    /// A fill in light or shade, and the net's lines on it at a strength in eighths.
    fn tone(&self, fill: u32, level: i32, strength: u32, few: bool, t: &Theme) -> [u32; 2] {
        let kind = if fill == t.cell { 2 } else { !few as usize };
        let key = (fill, kind, level, t.cell ^ strength);
        if let Some(made) = self.made.borrow().get(&key) {
            return *made;
        }
        let shade = toned(fill, level, kind);
        let bright = [(16, 299), (8, 587), (0, 114)].iter().map(|(s, part)| (shade >> s & 255) * part).sum::<u32>();
        let over = if bright > 90_000 { 0x1B1C1F } else { 0xECEDEF };
        let line = mix(shade, over, LINE * strength / 8);
        let own = [shade, line].map(|made| if made == fill { made } else { apart(made) });
        // What a shared colour does (go grey, be another) its tones do too.
        if fill != t.cell {
            let of =
                (0..tint_count()).filter_map(tint_at).find(|(mixed, _)| *mixed == fill).map_or(fill, |found| found.1);
            for made in own {
                follows(made, of);
            }
        }
        let mut made = self.made.borrow_mut();
        if made.len() > 50_000 {
            made.clear();
        }
        made.insert(key, own);
        own
    }

    /// The cells `x`×`y`, every `step`-th of them, each with the colour `fill` gives its region.
    /// `few`: the board has so few colours that they bear the stronger shading.
    pub fn lit(
        &self,
        cells: &[u32],
        (x, y, step): (Range<usize>, Range<usize>, usize),
        px: f32,
        (few, t): (bool, &Theme),
        mut fill: impl FnMut(u32) -> u32,
    ) -> Lit {
        let strength = self.strength(px);
        let mut out =
            Lit { x: x.clone(), y: y.clone(), step, ids: Vec::new(), tones: Vec::new(), fine: Vec::new(), parts: 1 };
        let mut fills: Vec<u32> = Vec::new();
        let sides: Vec<f32> = x.clone().step_by(step).map(|x| self.side(x as f32 + 0.5, self.w)).collect();
        let mut slopes = vec![[0.0; 2]; sides.len()];
        for y in y.step_by(step) {
            let side = self.side(y as f32 + 0.5, self.h);
            slopes.iter_mut().zip(&sides).for_each(|(slope, across)| *slope = [*across, side]);
            for bowl in self.bowls.iter().filter(|b| b.y.contains(&y)) {
                let first = bowl.x.start.saturating_sub(x.start).div_ceil(step);
                for (k, at) in x.clone().step_by(step).enumerate().skip(first).take_while(|at| at.1 < bowl.x.end) {
                    let more = bowl.slope(at, y);
                    slopes[k] = [slopes[k][0] + more[0], slopes[k][1] + more[1]];
                }
            }
            let mut last = (HOLE, 0);
            for (slope, x) in slopes.iter().zip(x.clone().step_by(step)) {
                let region = cells[y * self.w + x];
                if region == HOLE {
                    out.ids.push(HOLE);
                    continue;
                }
                if region != last.0 {
                    let own = fill(region);
                    let nth = fills.iter().position(|f| *f == own).unwrap_or_else(|| {
                        fills.push(own);
                        out.tones.resize(fills.len() * TONES, [0; 2]);
                        fills.len() - 1
                    });
                    last = (region, nth);
                }
                let id = last.1 * TONES + Self::level(*slope);
                out.ids.push(id as u32);
            }
        }
        if step == 1 {
            self.cut(&mut out, parts(px));
        }
        // Only the tones there are get made.
        for id in out.ids.iter().copied().chain(out.fine.iter().map(|f| f.1)).filter(|id| *id != HOLE) {
            let tone = &mut out.tones[id as usize];
            // Black is nobody's tone: it is not made yet.
            if *tone == [0; 2] {
                let level = (id as usize % TONES) as i32 - LEVELS;
                *tone = self.tone(fills[id as usize / TONES], level, strength, few, t);
            }
        }
        out
    }

    /// The level of a slope's light, counted from the darkest.
    fn level(slope: [f32; 2]) -> usize {
        ((Self::light(slope) * LEVELS as f32).round() as i32 + LEVELS) as usize
    }

    /// Shade cells in `parts`×`parts` where those differ from the whole.
    fn cut(&self, lit: &mut Lit, parts: usize) {
        lit.parts = parts;
        if parts == 1 {
            return;
        }
        let place = |cell: usize, part: usize| cell as f32 + (part as f32 + 0.5) / parts as f32;
        let sides: Vec<f32> =
            lit.x.clone().flat_map(|x| (0..parts).map(move |p| place(x, p))).map(|x| self.side(x, self.w)).collect();
        for y in lit.y.clone() {
            let near: Vec<&Bowl> = self.bowls.iter().filter(|b| b.y.contains(&y)).collect();
            for py in 0..parts {
                let down = place(y, py);
                let side = self.side(down, self.h);
                for x in lit.x.clone() {
                    let whole = lit.id(x, y);
                    let over = near.iter().filter(|b| b.x.contains(&x));
                    let first = (x - lit.x.start) * parts;
                    let level = side != 0.0 || sides[first] != 0.0 || sides[first + parts - 1] != 0.0;
                    if whole == HOLE || !level && over.clone().next().is_none() {
                        continue;
                    }
                    for px in 0..parts {
                        let mut slope = [sides[first + px], side];
                        for bowl in over.clone() {
                            let more = bowl.slope_at(place(x, px), down);
                            slope = [slope[0] + more[0], slope[1] + more[1]];
                        }
                        let id = whole - whole % TONES as u32 + Self::level(slope) as u32;
                        if id == whole {
                            continue;
                        }
                        let size = 1.0 / parts as f32;
                        let at = [x as f32 + px as f32 * size, y as f32 + py as f32 * size, size];
                        match lit.fine.last_mut() {
                            Some((had, same)) if *same == id && had[1] == at[1] && had[0] + had[2] == at[0] => {
                                had[2] += size;
                            }
                            _ => lit.fine.push((at, id)),
                        }
                    }
                }
            }
        }
    }

    /// The strength of the net's lines in eighths, with `px` pixels a cell.
    fn strength(&self, px: f32) -> u32 {
        let part = (px * step(self.band, px) - SEEN.0) / (SEEN.1 - SEEN.0);
        if part < 0.0 { 0 } else { 2 + (part.min(1.0) * 6.0) as u32 }
    }

    /// How far the board's two sides at the ends of an axis of this length pull, at `at`.
    fn ends(&self, at: f32, length: f32) -> f32 {
        spare(length - at, self.band) - spare(at, self.band)
    }

    /// Where `named` rises through `level`, between `from` and `to`; `None` if it does not.
    fn rise(level: f32, (mut from, mut to): (f32, f32), named: impl Fn(f32) -> f32) -> Option<f32> {
        let (mut low, mut high) = (named(from) - level, named(to) - level);
        if low > 0.0 || high < 0.0 {
            return None;
        }
        // By the chord, and when one end stays, with half its weight.
        let mut stayed = 0;
        for _ in 0..24 {
            let at = if high > low { from - low * (to - from) / (high - low) } else { from };
            let off = named(at) - level;
            if off.abs() < 0.004 || to - from < 0.001 {
                return Some(at);
            }
            if off < 0.0 {
                (from, low) = (at, off);
                high *= if stayed < 0 { 0.5 } else { 1.0 };
                stayed = -1;
            } else {
                (to, high) = (at, off);
                low *= if stayed > 0 { 0.5 } else { 1.0 };
                stayed = 1;
            }
        }
        Some((from + to) / 2.0)
    }

    /// Where the net's line named `level` crosses the lines between rows (for
    /// `axis` 0, lines that run down; for 1, between columns): told `rows` in order.
    fn line(&self, axis: usize, level: f32, rows: Range<usize>, mut tell: impl FnMut(usize, Option<f32>)) {
        let length = [self.w, self.h][axis] as f32;
        let plain = |at: f32| at + self.ends(at, length);
        let rest = Self::rise(level, (0.0, length), plain);
        let about = rest.unwrap_or(level.clamp(0.0, length));
        let most = 2.0 * spare(0.0, self.band);
        let reach = |b: &Bowl| [(b.x.clone(), b.y.clone()), (b.y.clone(), b.x.clone())][axis].clone();
        let near: Vec<(&Bowl, Range<usize>)> = (self.bowls.iter().map(|b| (b, reach(b))))
            .filter(|(_, (along, _))| along.start as f32 <= about + most && about - most <= along.end as f32)
            .map(|(b, (_, over))| (b, over))
            .collect();
        for row in rows {
            let pull = |at: f32| -> f32 {
                let (x, y) = if axis == 0 { (at, row as f32) } else { (row as f32, at) };
                (near.iter().filter(|(_, over)| over.start <= row && row <= over.end))
                    .map(|(b, _)| b.pull(x, y)[axis])
                    .sum()
            };
            let at = if pull(about) == 0.0 {
                rest
            } else {
                let room = ((about - most).max(0.0), (about + most).min(length));
                Self::rise(level, room, |at| plain(at) + pull(at))
            };
            tell(row, at);
        }
    }

    /// The names of the lines `step` apart that may cross `view` along an axis.
    fn levels(&self, view: &Range<usize>, step: f32) -> impl Iterator<Item = f32> + use<> {
        let most = 2.0 * spare(0.0, self.band);
        let nth = |at: f32| (at - PHASE) / step;
        let all = nth(view.start as f32 - most).ceil() as i32..=nth(view.end as f32 + most).floor() as i32;
        all.map(move |k| PHASE + k as f32 * step)
    }

    /// The net, over the cells of `lit` (each of them, not a sample), in thin lines.
    pub fn draw_net(&self, lit: &Lit, v: &View, px: f32, c: &mut Canvas) {
        if lit.step != 1 || self.strength(px) == 0 {
            return;
        }
        let width = if v.scale >= 60.0 { 0.025 } else { 0.0 };
        // Lines of one colour together: the page strokes them as one.
        let mut of: Vec<Vec<[f32; 4]>> = vec![Vec::new(); lit.tones.len()];
        for axis in 0..2 {
            let (along, over) = if axis == 0 { (&lit.x, &lit.y) } else { (&lit.y, &lit.x) };
            let tone = |at: f32, row: usize| {
                let at = at as usize;
                let inside = along.contains(&at) && over.contains(&row);
                let id = if !inside {
                    HOLE
                } else if axis == 0 {
                    lit.id(at, row)
                } else {
                    lit.id(row, at)
                };
                (id != HOLE).then_some(id as usize)
            };
            for level in self.levels(along, step(self.band, px)) {
                let mut add = |id: Option<usize>, [a, r, b, s]: [f32; 4]| {
                    if let Some(id) = id {
                        of[id].push(if axis == 0 { [a, r, b, s] } else { [r, a, s, b] });
                    }
                };
                // The straight part so far: its place, first row and tone.
                let mut run: Option<(f32, usize, Option<usize>)> = None;
                let mut before = None;
                self.line(axis, level, over.start..over.end + 1, |row, at| {
                    if let (Some(a), Some(b)) = (before, at) {
                        let (a, b): (f32, f32) = (a, b);
                        let cell = row - 1;
                        let id = tone(a, cell);
                        if run.is_some_and(|(place, _, had)| a != b || place != a || had != id) {
                            let (place, first, had) = run.take().expect("there is one");
                            add(had, [place, first as f32, place, cell as f32]);
                        }
                        if a == b {
                            run = run.or(Some((a, cell, id)));
                        } else {
                            // In pieces of one cell each.
                            let (way, r) = ((b - a).signum(), cell as f32);
                            let mut from = a;
                            while from != b {
                                let edge = if way > 0.0 { from.floor() + 1.0 } else { from.ceil() - 1.0 };
                                let to = if (b - edge) * way > 0.0 { edge } else { b };
                                let down = |at: f32| r + (at - a) / (b - a);
                                add(tone((from + to) / 2.0, cell), [from, down(from), to, down(to)]);
                                from = to;
                            }
                        }
                    } else if let Some((place, first, had)) = run.take() {
                        add(had, [place, first as f32, place, row as f32 - 1.0]);
                    }
                    before = at;
                });
                if let Some((place, first, had)) = run {
                    add(had, [place, first as f32, place, over.end as f32]);
                }
            }
        }
        for (lines, tone) in of.iter().zip(&lit.tones) {
            for [x1, y1, x2, y2] in lines {
                c.line(*x1, *y1, *x2, *y2, width, tone[1]);
            }
        }
    }
}

/// `part` thousandths of `over`, the rest of `under`.
pub(super) fn mix(under: u32, over: u32, part: u32) -> u32 {
    let one = |s: u32| ((under >> s & 255) * (1000 - part) + (over >> s & 255) * part + 500) / 1000;
    one(16) << 16 | one(8) << 8 | one(0)
}

/// A fill at a level of light, -[`LEVELS`] to [`LEVELS`].
fn toned(fill: u32, level: i32, kind: usize) -> u32 {
    let (over, most) = if level > 0 { (0xFFFFFF, LIGHT[kind]) } else { (0x000000, SHADE[kind]) };
    mix(fill, over, most * level.unsigned_abs() / LEVELS as u32)
}

/// This colour, or one next to it if it means something: a mistake
/// (mistakes.rs finds those by their colour), or a shared colour.
fn apart(mut c: u32) -> u32 {
    let taken = |c: u32| {
        [&Theme::LIGHT, &Theme::DARK].iter().any(|t| c == t.err || c == t.err_bg)
            || (0..COLOURS).any(|k| colour(k) == c)
    };
    while taken(c) {
        c ^= if c & 1 == 0 { 1 } else { 3 };
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;

    /// The cells of a generated board's top, as `load` reads them, by its description's header.
    fn board(w: usize, h: usize, c: usize, surface: &str, seed: usize) -> (Vec<u32>, usize, usize) {
        let params = format!("w={w},h={h},n={},c={c},surface={surface}", w * h / 8);
        let desc = crate::generate("map", &params, &seed.to_string()).unwrap();
        let mut r = crate::Reader::new(&desc);
        let head: [usize; 6] = std::array::from_fn(|_| r.var().unwrap() as usize);
        let (w, h, n) = (head[2], head[3], head[5]);
        let mut cells = Vec::new();
        while cells.len() < w * h {
            let (id, run) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
            cells.resize(cells.len() + run, if id == n { HOLE } else { id as u32 });
        }
        (cells, w, h)
    }

    /// Boards of many kinds: the least and larger ones, upright and lying.
    fn boards() -> impl Iterator<Item = (Vec<u32>, usize, usize)> {
        let sizes = [(27, 18, 5), (30, 20, 6), (40, 30, 7), (30, 44, 7), (60, 40, 8), (70, 90, 10), (90, 64, 12)];
        sizes
            .into_iter()
            .flat_map(|(w, h, c)| (0..24).map(move |seed| board(w, h, c, ["holes", "round-holes"][seed % 2], seed / 2)))
    }

    #[test]
    fn the_nearest_source_is_found() {
        let mut rng = Rng::new(3);
        for _ in 0..300 {
            let (w, h) = (1 + rng.below(14), 1 + rng.below(14));
            let one_in = 1 + rng.below(30);
            let mut source: Vec<bool> = (0..w * h).map(|_| rng.below(one_in) == 0).collect();
            source[rng.below(w * h)] = true;
            let far = |a: usize, b: usize| (a % w).abs_diff(b % w).pow(2) + (a / w).abs_diff(b / w).pow(2);
            for (i, to) in nearest(w, h, &source).into_iter().enumerate() {
                let least = (0..w * h).filter(|&j| source[j]).map(|j| far(i, j)).min().unwrap();
                assert!(source[to as usize]);
                assert_eq!(far(i, to as usize), least, "{w}x{h}, cell {i}");
            }
        }
    }

    /// The slope beside a hole goes by the distance to its nearest point, found by
    /// trying all, but for the smoothing: it is near the one that gives, and leads down to the hole.
    #[test]
    fn the_light_goes_by_the_distance_from_the_rim() {
        let (mut sum, mut away, mut count) = (0.0, 0, 0);
        for (cells, w, h) in boards() {
            let relief = Relief::new(&cells, w, h);
            for (bowl, hole) in relief.bowls.iter().zip(holes(&cells, w, h)) {
                let deepest = (hole.iter())
                    .map(|&i| {
                        let solid = (0..w * h).filter(|&j| cells[j] != HOLE);
                        let far = |j: usize| (i % w).abs_diff(j % w).pow(2) + (i / w).abs_diff(j / w).pow(2);
                        solid.map(far).min().unwrap()
                    })
                    .max()
                    .unwrap();
                let reach = relief.band.min(1.5 * ((deepest as f32).sqrt() - 0.5) + 1.0);
                for i in (0..w * h).filter(|i| bowl.x.contains(&(i % w)) && bowl.y.contains(&(i / w))) {
                    let way = |j: usize| [(j % w) as f32 - (i % w) as f32, (j / w) as f32 - (i / w) as f32];
                    let off = |j: usize| way(j).map(|d| (d.abs() - 0.5).max(0.0));
                    let far = |j: usize| off(j)[0].hypot(off(j)[1]);
                    let to = hole.iter().copied().min_by(|&a, &b| far(a).total_cmp(&far(b))).unwrap();
                    if cells[i] == HOLE || far(to) >= reach - 1.0 {
                        continue;
                    }
                    let [dx, dy] = bowl.slope(i % w, i / w);
                    sum += (dx.hypot(dy) - tilt(far(to), reach)).abs();
                    away += (dx * way(to)[0] + dy * way(to)[1] < 0.0) as usize;
                    count += 1;
                }
            }
        }
        println!("{count} cells: the slope {:.3} off on average, {away} lead away", sum / count as f32);
        assert!(count > 10_000 && sum / (count as f32) < 0.12 && away * 50 < count);
    }

    /// The skin's names rise all the way along every row and column, so a line
    /// of the net crosses each once and no two lines meet.
    #[test]
    fn lines_of_the_net_never_cross() {
        let mut least = f32::MAX;
        for (cells, w, h) in boards() {
            let relief = Relief::new(&cells, w, h);
            for axis in 0..2 {
                let (length, rows) = if axis == 0 { (w, h) } else { (h, w) };
                for row in 0..=2 * rows {
                    let over = row as f32 / 2.0;
                    let named = |at: f32| {
                        let (x, y) = if axis == 0 { (at, over) } else { (over, at) };
                        let pulls = relief.bowls.iter().map(|b| b.pull(x, y)[axis]);
                        at + relief.ends(at, length as f32) + pulls.sum::<f32>()
                    };
                    let mut last = named(0.0);
                    for k in 1..=4 * length {
                        let next = named(k as f32 / 4.0);
                        least = least.min((next - last) * 4.0);
                        assert!(next > last, "{w}x{h}, axis {axis}, row {over}, at {}", k as f32 / 4.0);
                        last = next;
                    }
                }
                // As drawn: in order, in every row that each of them crosses.
                let mut before = vec![f32::NEG_INFINITY; rows + 1];
                for level in relief.levels(&(0..length), 1.0) {
                    relief.line(axis, level, 0..rows + 1, |row, at| {
                        if let Some(at) = at {
                            assert!(at > before[row], "{w}x{h}, axis {axis}, row {row}: {at} after {}", before[row]);
                            before[row] = at;
                        }
                    });
                }
            }
        }
        println!("the skin is at most {:.1} times as wide as seen", 1.0 / least);
    }

    /// From the flat middle to the board's edge, and to a hole's side, each
    /// space between lines is at most as wide as the one before, and the last
    /// is little more than half the first at most.
    #[test]
    fn lines_crowd_together_toward_every_rim() {
        let cells: Vec<u32> = (0..6400)
            .map(|i| if (36..45).contains(&(i % 80)) && (36..45).contains(&(i / 80)) { HOLE } else { 0 })
            .collect();
        let relief = Relief::new(&cells, 80, 80);
        for axis in 0..2 {
            for (row, rim, from) in [(15, 0.0, 22.0), (15, 80.0, 58.0), (40, 36.0, 22.0), (40, 45.0, 58.0)] {
                let mut places = Vec::new();
                for level in relief.levels(&(0..80), 1.0) {
                    relief.line(axis, level, row..row + 1, |_, at| places.extend(at));
                }
                places.retain(|at| (rim - from) * (at - from) >= 0.0 && (at - from).abs() <= f32::abs(rim - from));
                places.sort_by(|a, b| (a - from).abs().total_cmp(&(b - from).abs()));
                let spaces: Vec<f32> = places.windows(2).map(|p| (p[1] - p[0]).abs()).collect();
                assert!(spaces.windows(2).all(|s| s[1] <= s[0] + 0.02), "toward {rim}: {spaces:?}");
                assert!(spaces[0] > 0.99 && *spaces.last().unwrap() < 0.6, "toward {rim}: {spaces:?}");
            }
        }
    }

    fn lab(colour: u32) -> [f64; 3] {
        let [r, g, b] = [16, 8, 0].map(|shift| {
            let v = (colour >> shift & 255) as f64 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let x = f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047);
        let y = f(0.2126 * r + 0.7152 * g + 0.0722 * b);
        let z = f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883);
        [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
    }

    /// Two colours stay apart (CIELAB, ΔE76) in the same light, and even one
    /// in the strongest light from another in the deepest shade.
    #[test]
    fn colours_stay_apart_in_light_and_shade() {
        for (c, alike, across) in [(5, 32.0, 32.0), (8, 27.0, 25.5), (12, 18.5, 13.9), (64, 10.1, 6.5)] {
            let kind = (c > 12) as usize;
            let tones: Vec<Vec<[f64; 3]>> =
                (0..c).map(|k| (-LEVELS..=LEVELS).map(|l| lab(toned(colour(k), l, kind))).collect()).collect();
            let far = |a: &[f64; 3], b: &[f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
            let (mut flat, mut same, mut any) = (f64::MAX, f64::MAX, f64::MAX);
            for a in 0..c {
                for b in 0..a {
                    flat = flat.min(far(&tones[a][LEVELS as usize], &tones[b][LEVELS as usize]));
                    for (k, p) in tones[a].iter().enumerate() {
                        same = same.min(far(p, &tones[b][k]));
                        any = tones[b].iter().map(|q| far(p, q)).fold(any, f64::min);
                    }
                }
            }
            println!("{c} colours: nearest two {flat:.1} flat, {same:.1} in the same light, {any:.1} in any");
            assert!(same >= alike && any >= across, "{c} colours: {same:.1}, {any:.1}");
        }
    }

    /// No tone, of a cell or a line, is a colour that marks mistakes.
    #[test]
    fn no_tone_marks_a_mistake() {
        let relief = Relief::new(&[0; 400], 20, 20);
        for t in [&Theme::LIGHT, &Theme::DARK] {
            let fills = (0..COLOURS).map(colour).chain([t.cell]);
            for fill in fills {
                for (level, strength) in (-LEVELS..=LEVELS).flat_map(|l| [(l, 0), (l, 2), (l, 5), (l, 8)]) {
                    for few in [false, true] {
                        let [shade, line] = relief.tone(fill, level, strength, few, t);
                        for mark in [Theme::LIGHT.err, Theme::LIGHT.err_bg, Theme::DARK.err, Theme::DARK.err_bg] {
                            assert!(shade != mark && line != mark);
                        }
                        assert!(level != 0 || shade == fill, "the flat part is as it was");
                    }
                }
            }
        }
        assert!(![Theme::LIGHT.err, Theme::DARK.err_bg].contains(&apart(Theme::LIGHT.err)));
    }
}
