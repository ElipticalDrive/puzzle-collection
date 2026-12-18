//! Row Shift: put the tiles in reading order by shifting whole rows and
//! columns, a tile pushed off one end coming back at the other.
//!
//! A row shift is a w-cycle and a column shift an h-cycle. If w or h is even
//! one of them is an odd permutation and every arrangement can be reached; if
//! both are odd only the even permutations can. Generation shuffles the tiles
//! and, when both sides are odd, swaps two tiles if the permutation is odd.
//! With `moves` the board is instead scrambled by that many random shifts.
//! Every shift costs O(w) or O(h); the count of misplaced tiles is adjusted
//! over the shifted line only.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer, key,
};

pub struct RowShift;

const MAX_SIDE: usize = 2000;
const MAX_MOVES: usize = 1_000_000;
const INSET: f32 = 0.05;
const MAX_TEXT: f32 = 0.55;
const MIN_TEXT_PX: f32 = 6.0;
const SLIDE_MS: u32 = 120;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 4),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 4),
    ParamSpec::int("moves", "Scramble shifts (0 = fully scrambled)", 0, MAX_MOVES as i64, 0),
];

impl Puzzle for RowShift {
    fn id(&self) -> &'static str {
        "rowshift"
    }
    fn name(&self) -> &'static str {
        "Row Shift"
    }
    fn blurb(&self) -> &'static str {
        "Shift whole rows and columns, tiles wrapping around, until the numbers are in reading order."
    }
    fn help(&self) -> &'static str {
        "Click an arrow in the margin to shift its row or column one cell that way; right-click shifts \
         the other way. You can also drag a tile along its row or column: each cell dragged is one \
         shift. Tiles in place are shaded green. With 0 scramble shifts the board is a uniformly \
         random arrangement (when both sides are odd, a random even one: the others cannot be solved); \
         otherwise it is that many random shifts away from solved. Keys: the arrows move a frame over the \
         tiles; A and D shift its row left and right, W and S its column up and down (Enter does as D, X as S)."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("3×3", "w=3,h=3,moves=0"),
            ("4×4", "w=4,h=4,moves=0"),
            ("5×5", "w=5,h=5,moves=0"),
            ("6×6", "w=6,h=6,moves=0"),
            ("8×8", "w=8,h=8,moves=0"),
            ("20×15", "w=20,h=15,moves=0"),
            ("200×150", "w=200,h=150,moves=0"),
            ("2000×1400", "w=2000,h=1400,moves=0"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, moves) = (p.usize("w"), p.usize("h"), p.usize("moves"));
        let tiles = make(w, h, moves, rng, None);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(moves as u64);
        for &t in &tiles {
            out.var(t as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let target = r.range(0, MAX_MOVES)?;
        let n = w * h;
        let mut tiles = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        for _ in 0..n {
            let t = r.range(0, n - 1)?;
            if std::mem::replace(&mut seen[t], true) {
                return Err("puzzle description is corrupt".into());
            }
            tiles.push(t as u32);
        }
        if w % 2 == 1 && h % 2 == 1 && odd(&tiles) {
            return Err("puzzle description cannot be solved".into());
        }
        let misplaced = tiles.iter().enumerate().filter(|&(i, &t)| t as usize != i).count();
        let cursor = Cursor::new(w, h).wrapping(true).corner(1.0, 1.0);
        Ok(Session::boxed(RowShiftGame { w, h, target, tiles, misplaced, moves: 0, drag: None, slid: None, cursor }))
    }
}

/// Whether the permutation is odd, by counting cycles.
fn odd(tiles: &[u32]) -> bool {
    let mut seen = vec![false; tiles.len()];
    let mut cycles = 0;
    for i in 0..tiles.len() {
        if !seen[i] {
            cycles += 1;
            let mut j = i;
            while !seen[j] {
                seen[j] = true;
                j = tiles[j] as usize;
            }
        }
    }
    (tiles.len() - cycles) % 2 == 1
}

/// Shift row (or column) `idx` by `amt` cells to the right (down), wrapping.
/// Returns the change in the number of misplaced tiles.
fn shift(tiles: &mut [u32], w: usize, h: usize, col: bool, idx: usize, amt: i64, buf: &mut Vec<u32>) -> isize {
    let len = if col { h } else { w };
    let k = amt.rem_euclid(len as i64) as usize;
    if k == 0 {
        return 0;
    }
    let bad = |t: u32, i: usize| (t as usize != i) as isize;
    crate::work::tick(len);
    if col {
        buf.clear();
        buf.extend((0..h).map(|y| tiles[y * w + idx]));
        let before: isize = buf.iter().enumerate().map(|(y, &t)| bad(t, y * w + idx)).sum();
        buf.rotate_right(k);
        let after: isize = buf.iter().enumerate().map(|(y, &t)| bad(t, y * w + idx)).sum();
        for (y, &t) in buf.iter().enumerate() {
            tiles[y * w + idx] = t;
        }
        after - before
    } else {
        let line = &mut tiles[idx * w..(idx + 1) * w];
        let base = idx * w;
        let before: isize = line.iter().enumerate().map(|(x, &t)| bad(t, base + x)).sum();
        line.rotate_right(k);
        let after: isize = line.iter().enumerate().map(|(x, &t)| bad(t, base + x)).sum();
        after - before
    }
}

/// A board that is not solved: random (reachable) or scrambled by `moves`
/// shifts, which are appended to `log` as (column?, index, amount).
fn make(w: usize, h: usize, moves: usize, rng: &mut Rng, mut log: Option<&mut Vec<(bool, usize, i64)>>) -> Vec<u32> {
    let n = w * h;
    let mut buf = Vec::new();
    loop {
        crate::work::tick(n);
        let mut tiles: Vec<u32> = (0..n as u32).collect();
        if let Some(l) = log.as_mut() {
            l.clear();
        }
        if moves == 0 {
            rng.shuffle(&mut tiles);
            if w % 2 == 1 && h % 2 == 1 && odd(&tiles) {
                tiles.swap(0, 1);
            }
        } else {
            for _ in 0..moves {
                let col = rng.below(2) == 1;
                let idx = rng.below(if col { w } else { h });
                let amt = if rng.below(2) == 1 { 1 } else { -1 };
                shift(&mut tiles, w, h, col, idx, amt, &mut buf);
                if let Some(l) = log.as_mut() {
                    l.push((col, idx, amt));
                }
            }
        }
        if tiles.iter().enumerate().any(|(i, &t)| t as usize != i) {
            return tiles;
        }
    }
}

struct Drag {
    row: usize,
    col: usize,
    sx: f32,
    sy: f32,
    /// `Some(true)` once locked to dragging along a column.
    axis: Option<bool>,
    applied: i64,
}

struct RowShiftGame {
    w: usize,
    h: usize,
    /// Scramble target from the parameters (0: fully scrambled).
    target: usize,
    tiles: Vec<u32>,
    misplaced: usize,
    moves: i64,
    drag: Option<Drag>,
    /// The line the last move shifted, for its motion.
    slid: Option<Slid>,
    cursor: Cursor,
}

#[derive(Clone, Copy)]
struct Slid {
    col: bool,
    idx: usize,
    /// Cells right (down), never 0 and shorter than the line.
    by: i32,
}

enum RowShiftMove {
    /// Shift a line by `amt` cells right/down; `steps` is added to the move count.
    Shift { col: bool, idx: usize, amt: i64, steps: i64 },
    /// Replace the whole board (and the move count).
    All(Vec<u32>, i64),
}

impl RowShiftGame {
    fn shift_move(&self, col: bool, idx: usize, amt: i64) -> Act<RowShiftMove> {
        let _ = self;
        Act::Move(RowShiftMove::Shift { col, idx, amt, steps: amt.abs() })
    }

    /// A pointer press, on the tile `at` or in the margin.
    fn press(&mut self, at: Option<usize>, x: f32, y: f32, button: Button) -> Act<RowShiftMove> {
        let (w, h) = (self.w, self.h);
        if button == Button::Middle {
            return Act::None;
        }
        let sign = if button == Button::Left { 1 } else { -1 };
        if let Some(i) = at {
            self.drag = (button == Button::Left).then_some(Drag {
                row: i / w,
                col: i % w,
                sx: x,
                sy: y,
                axis: None,
                applied: 0,
            });
            return Act::None;
        }
        let (fx, fy) = (x - 1.0, y - 1.0);
        if fx < 0.0 || fy < 0.0 {
            // left / top margin (corners excluded)
            if (0.0..1.0).contains(&x) && fy >= 0.0 && (fy as usize) < h {
                return self.shift_move(false, fy as usize, -sign);
            }
            if (0.0..1.0).contains(&y) && fx >= 0.0 && (fx as usize) < w {
                return self.shift_move(true, fx as usize, -sign);
            }
        } else {
            if fx >= w as f32 && fx < w as f32 + 1.0 && (fy as usize) < h {
                return self.shift_move(false, fy as usize, sign);
            }
            if fy >= h as f32 && fy < h as f32 + 1.0 && (fx as usize) < w {
                return self.shift_move(true, fx as usize, sign);
            }
        }
        Act::None
    }

    /// A key: an arrow moves the cursor; W, A, S, D, Enter and X shift a line
    /// through its cell.
    fn key(&mut self, code: u32) -> Act<RowShiftMove> {
        let letter = match self.cursor.key(code) {
            Keyed::Press(_, Button::Right) => 's',
            Keyed::Press(..) => 'd',
            Keyed::Moved => return Act::Redraw,
            Keyed::Nothing => char::from_u32(code).map_or(' ', |c| c.to_ascii_lowercase()),
        };
        let (col, amt) = match letter {
            'w' => (true, -1),
            'a' => (false, -1),
            's' => (true, 1),
            'd' => (false, 1),
            _ => return Act::None,
        };
        // Like Enter, a letter only shows a hidden cursor.
        let Some(i) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        self.shift_move(col, if col { i % self.w } else { i / self.w }, amt)
    }

    /// The board with the line of the last move still `left` of its way short
    /// of where it now is (0: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        // The grid starts one cell in, behind the margin.
        let gv = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let (x0, y0, x1, y1, s) = gv.cells(w, h);
        let slid = self.slid.filter(|_| left > 0.0 && s == 1);
        let digits = (w * h).to_string().len() as f32;
        let size = MAX_TEXT.min(1.4 / digits);
        let text = s == 1 && v.scale * size >= MIN_TEXT_PX;
        let inset = if s == 1 && v.scale >= 6.0 { INSET } else { 0.0 };
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                if slid.is_some_and(|m| if m.col { x == m.idx } else { y == m.idx }) {
                    continue;
                }
                let i = y * w + x;
                let tile = self.tiles[i];
                let colour = if tile as usize == i { t.good_bg } else { t.given };
                let (cw, ch) = (s.min(w - x) as f32, s.min(h - y) as f32);
                c.rect(x as f32 + 1.0 + inset, y as f32 + 1.0 + inset, cw - 2.0 * inset, ch - 2.0 * inset, colour);
                if text {
                    let ink = if tile as usize == i { t.good } else { t.ink };
                    c.num(x as f32 + 1.5, y as f32 + 1.5, size, ink, tile as u64 + 1);
                }
            }
        }
        if let Some(m) = slid {
            let (len, lo, hi, across) = if m.col { (h, y0, y1, x0..x1) } else { (w, x0, x1, y0..y1) };
            if across.contains(&m.idx) && lo < hi {
                // The tile now at `j` is drawn at `j - off`; `j` beyond the
                // line's ends is the same tile coming round from the other side.
                let off = m.by as f32 * left;
                for j in (lo as f32 + off - 1.0).floor() as i64..=(hi as f32 + off).ceil() as i64 {
                    let at = j as f32 - off;
                    // The canvas cannot clip: cut the tile at the board's edge
                    // and shrink its number with what is left of it.
                    let (a, b) = ((at + inset).max(0.0), (at + 1.0 - inset).min(len as f32));
                    if b <= a {
                        continue;
                    }
                    let k = j.rem_euclid(len as i64) as usize;
                    let i = if m.col { k * w + m.idx } else { m.idx * w + k };
                    let tile = self.tiles[i];
                    let colour = if tile as usize == i { t.good_bg } else { t.given };
                    let (side, wide) = (m.idx as f32 + 1.0 + inset, 1.0 - 2.0 * inset);
                    let (rx, ry, rw, rh) =
                        if m.col { (side, a + 1.0, wide, b - a) } else { (a + 1.0, side, b - a, wide) };
                    c.rect(rx, ry, rw, rh, colour);
                    let part = ((b - a) / wide).min(1.0);
                    if text && v.scale * size * part >= MIN_TEXT_PX {
                        let ink = if tile as usize == i { t.good } else { t.ink };
                        c.num(rx + rw / 2.0, ry + rh / 2.0, size * part, ink, tile as u64 + 1);
                    }
                }
            }
        }
        if s == 1 {
            let arrow = |c: &mut Canvas, cx: f32, cy: f32, dx: f32, dy: f32| {
                let (px, py) = (-dy, dx);
                let (tx, ty) = (cx + 0.28 * dx, cy + 0.28 * dy);
                c.line(cx - 0.28 * dx, cy - 0.28 * dy, tx, ty, 0.07, t.ink_soft);
                for sg in [-1.0, 1.0] {
                    c.line(tx, ty, tx - 0.18 * dx + sg * 0.18 * px, ty - 0.18 * dy + sg * 0.18 * py, 0.07, t.ink_soft);
                }
            };
            for y in y0..y1 {
                let cy = y as f32 + 1.5;
                arrow(c, 0.5, cy, -1.0, 0.0);
                arrow(c, w as f32 + 1.5, cy, 1.0, 0.0);
            }
            for x in x0..x1 {
                let cx = x as f32 + 1.5;
                arrow(c, cx, 0.5, 0.0, -1.0);
                arrow(c, cx, h as f32 + 1.5, 0.0, 1.0);
            }
        }
        let (wf, hf) = (w as f32 + 1.0, h as f32 + 1.0);
        c.line(1.0, 1.0, wf, 1.0, 0.0, t.grid);
        c.line(1.0, hf, wf, hf, 0.0, t.grid);
        c.line(1.0, 1.0, 1.0, hf, 0.0, t.grid);
        c.line(wf, 1.0, wf, hf, 0.0, t.grid);
        self.cursor.draw(v, t, c);
    }
}

impl Rules for RowShiftGame {
    type Move = RowShiftMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0, self.h as f32 + 2.0)
    }

    fn input(&mut self, input: &Input) -> Act<RowShiftMove> {
        let (w, h) = (self.w, self.h);
        match *input {
            Input::Down { x, y, button } => {
                let at = cell_at(x - 1.0, y - 1.0, w, h);
                let hidden = self.cursor.pointer(at);
                self.press(at, x, y, button).or_redraw(hidden)
            }
            Input::Drag { x, y, button: Button::Left } => {
                let Some(d) = self.drag.as_mut() else { return Act::None };
                let (dx, dy) = (x - d.sx, y - d.sy);
                let axis = match d.axis {
                    Some(a) => a,
                    None if dx.abs().max(dy.abs()) >= 0.5 => {
                        let a = dy.abs() > dx.abs();
                        d.axis = Some(a);
                        a
                    }
                    None => return Act::None,
                };
                let target = (if axis { dy } else { dx }).round() as i64;
                let delta = target - d.applied;
                if delta == 0 {
                    return Act::None;
                }
                d.applied = target;
                let idx = if axis { d.col } else { d.row };
                self.shift_move(axis, idx, delta)
            }
            Input::Up { .. } => {
                self.drag = None;
                Act::None
            }
            Input::Key(code) => self.key(code),
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: RowShiftMove) -> RowShiftMove {
        match mv {
            RowShiftMove::Shift { col, idx, amt, steps } => {
                let mut buf = Vec::new();
                let d = shift(&mut self.tiles, self.w, self.h, col, idx, amt, &mut buf);
                self.misplaced = (self.misplaced as isize + d) as usize;
                self.moves += steps;
                let by = (amt % if col { self.h } else { self.w } as i64) as i32;
                self.slid = (by != 0).then_some(Slid { col, idx, by });
                RowShiftMove::Shift { col, idx, amt: -amt, steps: -steps }
            }
            RowShiftMove::All(tiles, moves) => {
                let old = std::mem::replace(&mut self.tiles, tiles);
                let old_moves = std::mem::replace(&mut self.moves, moves);
                self.misplaced = self.tiles.iter().enumerate().filter(|&(i, &t)| t as usize != i).count();
                self.slid = None;
                RowShiftMove::All(old, old_moves)
            }
        }
    }

    fn solved(&self) -> bool {
        self.misplaced == 0
    }

    fn solve_move(&self) -> RowShiftMove {
        RowShiftMove::All((0..self.tiles.len() as u32).collect(), self.moves)
    }

    fn status(&self) -> String {
        let n = self.tiles.len();
        let m = self.moves;
        let mut s =
            format!("{} of {} tiles in place, {} move{}", n - self.misplaced, n, m, if m == 1 { "" } else { "s" });
        if self.target > 0 {
            s.push_str(&format!(" (scrambled by {} shifts)", self.target));
        }
        s.push('.');
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 0.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.slid.is_some() { SLIDE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use std::collections::{HashMap, HashSet, VecDeque};

    type Shifts = Vec<(bool, usize, i64)>;

    /// Where each place's tile comes from after `moves` on a 4×4 board.
    fn effect(moves: &[(bool, usize, i64)]) -> Vec<u32> {
        let (mut tiles, mut buf): (Vec<u32>, _) = ((0..16).collect(), Vec::new());
        for &(col, idx, amt) in moves {
            shift(&mut tiles, 4, 4, col, idx, amt, &mut buf);
        }
        tiles
    }

    /// Every cycle of three tiles, as shifts: the commutators of a row and a
    /// column shift, and what shifting before and undoing after makes of them.
    fn three_cycles() -> HashMap<Vec<u32>, Shifts> {
        let moves: Shifts = (0..16).map(|k| (k & 1 == 1, k / 4, if k & 2 == 0 { 1 } else { -1 })).collect();
        let back = |(col, idx, amt): (bool, usize, i64)| (col, idx, -amt);
        let (mut found, mut queue) = (HashMap::new(), VecDeque::new());
        for &a in moves.iter().filter(|m| !m.0) {
            for &b in moves.iter().filter(|m| m.0) {
                queue.push_back(vec![a, b, back(a), back(b)]);
            }
        }
        while let Some(seq) = queue.pop_front() {
            let key = effect(&seq);
            if found.contains_key(&key) {
                continue;
            }
            for &m in &moves {
                queue.push_back([vec![m], seq.clone(), vec![back(m)]].concat());
            }
            found.insert(key, seq);
        }
        found
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("rowshift", "", "keys").unwrap();
        let (w, h, mut tiles) = read(&desc);
        assert_eq!((w, h), (4, 4));
        let mut game = crate::load("rowshift", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        let mut play = |tiles: &mut Vec<u32>, moves: &[(bool, usize, i64)]| {
            for &(col, idx, amt) in moves {
                shift(tiles, 4, 4, col, idx, amt, &mut Vec::new());
                let code = match (col, amt) {
                    (false, 1) => key::ENTER,
                    (true, 1) => 'x' as u32,
                    (false, _) => 'a' as u32,
                    (true, _) => 'w' as u32,
                };
                press_at(&mut *game, 4, &mut at, if col { idx } else { 4 * idx }, code);
            }
        };
        // Three-cycles keep the parity: one row shift makes it even.
        if odd(&tiles) {
            play(&mut tiles, &[(false, 0, 1)]);
        }
        let cycles = three_cycles();
        for i in 0..15 {
            if tiles[i] == i as u32 {
                continue;
            }
            let j = tiles.iter().position(|&t| t == i as u32).unwrap();
            let fits = |e: &Vec<u32>| e[i] == j as u32 && (0..i).all(|k| e[k] == k as u32);
            let (_, moves) = cycles.iter().find(|(e, _)| fits(e)).unwrap();
            play(&mut tiles, moves);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn letters_shift_the_line_through_the_cursor() {
        let solved: Vec<u32> = (0..12).collect();
        let mut g = crate::load("rowshift", &describe(4, 3, 0, &solved)).unwrap();
        // The first letter only shows the cursor.
        assert!(g.input(&Input::Key('d' as u32)) && !g.can_undo());
        for (there, again) in [('d', 'a'), ('s', 'w'), ('A', 'D'), ('W', 'S')] {
            assert!(g.input(&Input::Key(there as u32)) && !g.solved());
            assert!(g.input(&Input::Key(again as u32)) && g.solved());
        }
        assert!(!g.input(&Input::Key('q' as u32)));
    }

    fn describe(w: usize, h: usize, moves: usize, tiles: &[u32]) -> Vec<u8> {
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(moves as u64);
        for &t in tiles {
            out.var(t as u64);
        }
        out.0
    }

    fn read(desc: &[u8]) -> (usize, usize, Vec<u32>) {
        let mut r = Reader::new(desc);
        let (w, h) = (r.range(2, MAX_SIDE).unwrap(), r.range(2, MAX_SIDE).unwrap());
        r.range(0, MAX_MOVES).unwrap();
        (w, h, (0..w * h).map(|_| r.range(0, w * h - 1).unwrap() as u32).collect())
    }

    fn click(g: &mut dyn Game, x: f32, y: f32, button: Button) {
        g.input(&Input::Down { x, y, button });
        g.input(&Input::Up { x, y, button });
    }

    /// Shift a line by one cell through the margin arrows (left click on
    /// the leading arrow goes backwards, right click forwards).
    fn arrow(g: &mut dyn Game, col: bool, idx: usize, amt: i64) {
        let (x, y) = if col { (idx as f32 + 1.5, 0.5) } else { (0.5, idx as f32 + 1.5) };
        click(g, x, y, if amt < 0 { Button::Left } else { Button::Right });
    }

    #[test]
    fn shifting_a_line_its_length_restores_it() {
        let start: Vec<u32> = vec![3, 1, 4, 0, 5, 2, 9, 8, 7, 6, 10, 11];
        let mut tiles = start.clone();
        let mut buf = Vec::new();
        for _ in 0..4 {
            shift(&mut tiles, 4, 3, false, 1, 1, &mut buf);
        }
        assert_eq!(tiles, start);
        for _ in 0..3 {
            shift(&mut tiles, 4, 3, true, 2, -1, &mut buf);
        }
        assert_eq!(tiles, start);
    }

    #[test]
    fn misplaced_count_follows_the_shifts() {
        let mut g = crate::load("rowshift", &crate::generate("rowshift", "w=5,h=4", "m").unwrap()).unwrap();
        for k in 0..40 {
            arrow(&mut *g, k % 3 == 0, k % 4, if k % 5 < 2 { -1 } else { 1 });
        }
        while g.undo() {}
        let (w, h, tiles) = read(&crate::generate("rowshift", "w=5,h=4", "m").unwrap());
        let want = tiles.iter().enumerate().filter(|&(i, &t)| t as usize != i).count();
        assert_eq!(g.status(), format!("{} of {} tiles in place, 0 moves.", w * h - want, w * h));
    }

    fn perms(w: usize, h: usize) -> HashSet<Vec<u8>> {
        let start: Vec<u8> = (0..(w * h) as u8).collect();
        let mut seen = HashSet::from([start.clone()]);
        let mut queue = vec![start];
        let mut buf = Vec::new();
        while let Some(p) = queue.pop() {
            for col in [false, true] {
                for idx in 0..if col { w } else { h } {
                    let mut q: Vec<u32> = p.iter().map(|&t| t as u32).collect();
                    shift(&mut q, w, h, col, idx, 1, &mut buf);
                    let q: Vec<u8> = q.iter().map(|&t| t as u8).collect();
                    if seen.insert(q.clone()) {
                        queue.push(q);
                    }
                }
            }
        }
        seen
    }

    #[test]
    fn generated_boards_are_reachable_by_bfs() {
        for (w, h, size) in [(2, 2, 24), (2, 3, 720), (3, 3, 181_440)] {
            let reach = perms(w, h);
            assert_eq!(reach.len(), size, "{w}x{h} reachable set");
            for seed in 0..60 {
                let desc = crate::generate("rowshift", &format!("w={w},h={h}"), &seed.to_string()).unwrap();
                let (_, _, tiles) = read(&desc);
                let key: Vec<u8> = tiles.iter().map(|&t| t as u8).collect();
                assert!(reach.contains(&key), "{w}x{h} seed {seed}: {tiles:?}");
                assert!(!crate::load("rowshift", &desc).unwrap().solved());
            }
        }
    }

    #[test]
    fn unsolvable_and_corrupt_descriptions_fail() {
        // 3x3 with two tiles swapped: an odd permutation.
        assert!(crate::load("rowshift", &describe(3, 3, 0, &[1, 0, 2, 3, 4, 5, 6, 7, 8])).is_err());
        assert!(crate::load("rowshift", &describe(2, 2, 0, &[1, 0, 2, 3])).is_ok());
        assert!(crate::load("rowshift", &describe(2, 2, 0, &[1, 1, 2, 3])).is_err());
        assert!(crate::load("rowshift", &describe(2, 2, 0, &[1, 0, 2])).is_err());
    }

    #[test]
    fn inverse_of_a_scramble_solves_through_input() {
        for (w, h, moves) in [(4, 3, 30), (3, 3, 17), (5, 2, 1), (6, 6, 200)] {
            let mut log = Vec::new();
            let tiles = make(w, h, moves, &mut Rng::new(7), Some(&mut log));
            assert_eq!(log.len(), moves);
            let mut g = crate::load("rowshift", &describe(w, h, moves, &tiles)).unwrap();
            assert!(!g.solved());
            assert!(g.status().ends_with(&format!("(scrambled by {moves} shifts).")), "{}", g.status());
            for &(col, idx, amt) in log.iter().rev() {
                arrow(&mut *g, col, idx, -amt);
            }
            assert!(g.solved(), "{w}x{h}");
            assert!(g.status().starts_with(&format!("{} of {} tiles in place, {} move", w * h, w * h, moves)));
        }
    }

    #[test]
    fn margin_arrows_and_drags() {
        let solved: Vec<u32> = (0..12).collect();
        let mut g = crate::load("rowshift", &describe(4, 3, 0, &solved)).unwrap();
        // Right margin, left click: row 1 shifts right.
        click(&mut *g, 5.5, 2.5, Button::Left);
        assert_eq!(g.status(), "8 of 12 tiles in place, 1 move.");
        // Bottom arrow of column 0, right click: shifts up.
        click(&mut *g, 1.5, 4.5, Button::Right);
        assert_eq!(g.status(), "6 of 12 tiles in place, 2 moves.");
        g.undo();
        g.undo();
        assert!(g.solved() && !g.can_undo() || g.solved());
        // A corner does nothing.
        click(&mut *g, 0.5, 0.5, Button::Left);
        assert!(!g.can_undo() || g.solved());
        // Drag tile at column 0, row 2 three cells right, then one back: one undo.
        g.input(&Input::Down { x: 1.5, y: 3.5, button: Button::Left });
        g.input(&Input::Drag { x: 2.6, y: 3.5, button: Button::Left });
        g.input(&Input::Drag { x: 4.5, y: 3.6, button: Button::Left });
        assert_eq!(g.status(), "8 of 12 tiles in place, 3 moves.");
        g.input(&Input::Up { x: 4.5, y: 3.6, button: Button::Left });
        assert!(g.undo());
        assert!(g.solved());
        assert!(!g.undo());
        // Vertical drag: column 3 down by one.
        g.input(&Input::Down { x: 4.5, y: 1.5, button: Button::Left });
        g.input(&Input::Drag { x: 4.5, y: 2.5, button: Button::Left });
        g.input(&Input::Up { x: 4.5, y: 2.5, button: Button::Left });
        assert!(!g.solved());
        g.undo();
        assert!(g.solved());
    }

    #[test]
    fn solve_move_solves() {
        let mut g = crate::load("rowshift", &crate::generate("rowshift", "w=5,h=3", "s").unwrap()).unwrap();
        assert!(g.solve() && g.solved());
        assert!(g.undo() && !g.solved());
    }

    #[test]
    fn a_shift_is_animated_and_a_solve_is_not() {
        let mut g = crate::load("rowshift", &crate::generate("rowshift", "w=4,h=3", "m").unwrap()).unwrap();
        let view = View { x0: 0.0, y0: 0.0, x1: 6.0, y1: 5.0, scale: 40.0 };
        let theme = Theme::LIGHT;
        let frame = |g: &dyn Game, t: Option<f32>| {
            let mut c = Canvas::default();
            match t {
                Some(t) => g.draw_anim(&view, &theme, &mut c, t),
                None => g.draw(&view, &theme, &mut c),
            }
            (c.cmds, c.text)
        };
        let check = |g: &dyn Game| {
            assert!(g.anim_ms() > 0);
            assert!(frame(g, Some(0.5)) != frame(g, None));
            assert!(frame(g, Some(1.0)) == frame(g, None));
        };
        assert_eq!(g.anim_ms(), 0);
        for col in [false, true] {
            arrow(&mut *g, col, 1, 1);
            check(&*g);
        }
        assert!(g.undo());
        check(&*g);
        assert!(g.solve());
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn big_board_times() {
        let (mut g, done) = crate::work::counted(|| {
            let desc = crate::generate("rowshift", "w=2000,h=1400", "big").unwrap();
            crate::load("rowshift", &desc).unwrap()
        });
        crate::work::within(done, 2, 2000 * 1400);
        for k in 0..2000 {
            // A move looks at one line, not at the board.
            let ((), done) = crate::work::counted(|| arrow(&mut *g, k % 2 == 0, k % 1400, 1));
            crate::work::within(done, 1, 2000);
        }
    }
}
