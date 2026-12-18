//! Rotating Blocks: turn k×k blocks of numbered tiles a quarter turn at a
//! time until the tiles read in order.
//!
//! The board is scrambled by random turns from the solved arrangement, so it
//! is always solvable. Each turn costs O(k²), including the count of tiles
//! in place, which is what `solved` reads. Nothing is promised about the
//! length of the shortest solution; any sequence of turns that ends with the
//! tiles in order wins (with `rows`, any order within each row; with
//! `orient`, every tile also upright).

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
         Keys: the arrows move a frame around a block, Enter turns it as a left click does, X as a right click."
    }
    fn animated(&self) -> bool {
        true
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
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

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let k = p.usize("k").min(w).min(h);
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
    /// drawn here: the shared cursor's two rings at the block's size.
    fn draw_cursor(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let Some(i) = self.cursor.cell() else { return };
        let (across, k) = (self.w - self.k + 1, self.k as f32);
        let side = (9.0 / v.scale).max(k);
        let x = (i % across) as f32 + (k - side) / 2.0;
        let y = (i / across) as f32 + (k - side) / 2.0;
        if x > v.x1 || y > v.y1 || x + side < v.x0 || y + side < v.y0 {
            return;
        }
        // The lines are as thick as around one cell, unless drawn larger.
        let unit = side / k;
        for (inset, width, colour) in [(0.04, 0.07, t.accent), (0.105, 0.035, t.cell)] {
            let (a, b, width) = (inset * unit, side - inset * unit, width * unit);
            c.line(x + a - width / 2.0, y + a, x + b + width / 2.0, y + a, width, colour);
            c.line(x + a - width / 2.0, y + b, x + b + width / 2.0, y + b, width, colour);
            c.line(x + a, y + a, x + a, y + b, width, colour);
            c.line(x + b, y + a, x + b, y + b, width, colour);
        }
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
}
