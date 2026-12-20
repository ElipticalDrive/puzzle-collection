//! Sliding Tiles: slide the tiles into reading order, the gap ending last.
//!
//! A tile in the gap's row or column slides toward the gap and pushes the
//! tiles between along, so one click can move many tiles at once. Such a
//! move is the same as the single-tile moves it is made of, so the classic
//! parity rule still decides which boards can be solved, and the generator
//! only has to respect it.
//!
//! Generation is linear: shuffle the tiles with the gap at home (the last
//! cell), swap two tiles if the permutation is odd, then slide the gap to a
//! random column and a random row.

use crate::game::{cell_at, key};
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};

pub struct Sliding;

const MAX_SIDE: usize = 1000;
/// Tile height as a share of a cell, and the digits' size at most.
const INSET: f32 = 0.05;
const MAX_TEXT: f32 = 0.55;
/// Digit text smaller than this many pixels is not worth drawing.
const MIN_TEXT_PX: f32 = 6.0;
/// How long a slide takes to show, in milliseconds.
const SLIDE_MS: u32 = 120;
/// Solving goes tile by tile up to this many cells times width plus height,
/// about what the number of slides grows with.
const MAX_WAY: usize = 2_000_000;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 4), ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 4)];

impl Puzzle for Sliding {
    fn id(&self) -> &'static str {
        "sliding"
    }
    fn name(&self) -> &'static str {
        "Sliding Tiles"
    }
    fn blurb(&self) -> &'static str {
        "Slide the numbered tiles into reading order, with the gap in the last cell."
    }
    fn help(&self) -> &'static str {
        "Click a cell in the gap's row or column: every tile between it and the gap slides toward the gap, \
         as one move. The arrow keys slide the neighbouring tile in that direction into the gap. \
         Tiles in their home cell are shaded green. Solve slides the tiles home from where they are, one slide \
         to an undo step, or many to one on larger boards (beyond 100×100: all at once); the way is a plain one, not the \
         shortest."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4×4", "w=4,h=4"),
            ("3×3", "w=3,h=3"),
            ("5×5", "w=5,h=5"),
            ("8×8", "w=8,h=8"),
            ("20×15", "w=20,h=15"),
            ("100×100", "w=100,h=100"),
            ("1000×1000", "w=1000,h=1000"),
        ]
    }
    fn animated(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let n = w * h;
        loop {
            let mut tiles: Vec<u32> = (1..n as u32).collect();
            rng.shuffle(&mut tiles);
            tiles.push(0);
            if odd(&tiles) {
                tiles.swap(0, 1);
            }
            let mut gap = n - 1;
            let col = rng.below(w);
            gap = slide(&mut tiles, w, gap, (gap / w) * w + col, &mut |_, _, _| {});
            let row = rng.below(h);
            slide(&mut tiles, w, gap, row * w + gap % w, &mut |_, _, _| {});
            if tiles.iter().enumerate().any(|(i, &t)| t as usize != (i + 1) % n) {
                let mut out = Writer::new();
                out.var(w as u64);
                out.var(h as u64);
                for &t in &tiles {
                    out.var(t as u64);
                }
                return Ok(out.0);
            }
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let n = w * h;
        let mut tiles = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        let mut gap = 0;
        for i in 0..n {
            let t = r.range(0, n - 1)?;
            if std::mem::replace(&mut seen[t], true) {
                return Err("puzzle description is corrupt".into());
            }
            if t == 0 {
                gap = i;
            }
            tiles.push(t as u32);
        }
        let misplaced = tiles.iter().enumerate().filter(|&(i, &t)| t != 0 && t as usize != i + 1).count();
        Ok(Session::boxed(SlidingGame { w, h, tiles, gap, misplaced, moves: 0, slid: None }))
    }
}

/// Whether the permutation of `tiles` (the gap, 0, counted as the last
/// element) is odd, by counting cycles.
fn odd(tiles: &[u32]) -> bool {
    let n = tiles.len();
    let key = |t: u32| if t == 0 { n - 1 } else { t as usize - 1 };
    let mut seen = vec![false; n];
    let mut cycles = 0;
    for i in 0..n {
        if !seen[i] {
            cycles += 1;
            let mut j = i;
            while !seen[j] {
                seen[j] = true;
                j = key(tiles[j]);
            }
        }
    }
    (n - cycles) % 2 == 1
}

/// Slide the gap from `gap` to `to` (same row or column), calling `moved`
/// with each tile and the cells it leaves and enters. Returns `to`.
fn slide(tiles: &mut [u32], w: usize, gap: usize, to: usize, moved: &mut impl FnMut(u32, usize, usize)) -> usize {
    let step = if gap / w == to / w { 1 } else { w };
    let mut cur = gap;
    while cur != to {
        let next = if to > cur { cur + step } else { cur - step };
        let t = tiles[next];
        tiles[cur] = t;
        moved(t, next, cur);
        cur = next;
    }
    tiles[to] = 0;
    to
}

struct SlidingGame {
    w: usize,
    h: usize,
    /// Tile in each cell, 0 for the gap.
    tiles: Vec<u32>,
    gap: usize,
    /// Tiles not in their home cell.
    misplaced: usize,
    moves: u64,
    /// The gap's cells before and after the last move, for its animation.
    slid: Option<(usize, usize)>,
}

enum SlidingMove {
    /// Move the gap to a cell in its row or column; `true` counts the tiles
    /// moved as moves made, `false` takes them back.
    Gap(usize, bool),
    /// Replace the whole board (and the move count).
    All(Vec<u32>, u64),
}

impl SlidingGame {
    fn in_line(&self, i: usize) -> bool {
        i != self.gap && (i / self.w == self.gap / self.w || i % self.w == self.gap % self.w)
    }

    fn recount(&mut self) {
        self.gap = self.tiles.iter().position(|&t| t == 0).unwrap_or(0);
        self.misplaced = self.tiles.iter().enumerate().filter(|&(i, &t)| t != 0 && t as usize != i + 1).count();
    }

    /// The board with the tiles of the last move still `left` of a cell short
    /// of where they now are (0: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let mut v = *v;
        let slid = self.slid.filter(|_| left > 0.0 && v.stride() == 1).map(|(from, to)| {
            // A tile may come from or go to a cell just out of view.
            v = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 + 1.0, y1: v.y1 + 1.0, scale: v.scale };
            let ((fx, fy), (tx, ty)) = ((from % w, from / w), (to % w, to / w));
            let toward = |a: usize, b: usize| (b as f32 - a as f32).clamp(-1.0, 1.0) * left;
            (fx.min(tx)..=fx.max(tx), fy.min(ty)..=fy.max(ty), toward(fx, tx), toward(fy, ty))
        });
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(0.0, 0.0, w as f32, h as f32, t.cell);
        let digits = (w * h - 1).to_string().len() as f32;
        let size = MAX_TEXT.min(1.4 / digits);
        let text = s == 1 && v.scale * size >= MIN_TEXT_PX;
        let inset = if s == 1 && v.scale >= 6.0 { INSET } else { 0.0 };
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let i = y * w + x;
                let tile = self.tiles[i];
                if tile == 0 {
                    continue;
                }
                let colour = if tile as usize == i + 1 { t.good_bg } else { t.given };
                let (cw, ch) = (s.min(w - x) as f32, s.min(h - y) as f32);
                let (mut px, mut py) = (x as f32, y as f32);
                if let Some((xs, ys, dx, dy)) = &slid
                    && xs.contains(&x)
                    && ys.contains(&y)
                {
                    px += dx;
                    py += dy;
                }
                c.rect(px + inset, py + inset, cw - 2.0 * inset, ch - 2.0 * inset, colour);
                if text {
                    c.num(px + 0.5, py + 0.5, size, t.ink, tile as u64);
                }
            }
        }
        c.frame(t, w, h);
    }
}

/// Finds a way home: row by row from the top, the last two rows column by
/// column from the left. Tiles in place stay there.
struct Way {
    w: usize,
    h: usize,
    tiles: Vec<u32>,
    /// The cell of every tile.
    at: Vec<usize>,
    gap: usize,
    /// Cells that are done.
    done: Vec<bool>,
    /// The gap's way: where it turns, and where it is now.
    turns: Vec<usize>,
    /// For the search: the round that last saw a cell, and from where.
    seen: Vec<(u32, usize)>,
    round: u32,
}

impl Way {
    fn new(g: &SlidingGame) -> Way {
        let n = g.tiles.len();
        let mut at = vec![0; n];
        for (i, &t) in g.tiles.iter().enumerate() {
            at[t as usize] = i;
        }
        Way {
            w: g.w,
            h: g.h,
            tiles: g.tiles.clone(),
            at,
            gap: g.gap,
            done: vec![false; n],
            turns: vec![g.gap],
            seen: vec![(0, 0); n],
            round: 0,
        }
    }

    fn beside(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let (w, n, x) = (self.w, self.tiles.len(), i % self.w);
        let all = [(i >= w, i.wrapping_sub(w)), (x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (i + w < n, i + w)];
        all.into_iter().filter(|(on, _)| *on).map(|(_, j)| j)
    }

    fn far(&self, a: usize, b: usize) -> usize {
        (a % self.w).abs_diff(b % self.w) + (a / self.w).abs_diff(b / self.w)
    }

    /// Move the gap to the cell `to` beside it.
    fn slip(&mut self, to: usize) {
        let t = self.tiles[to];
        self.tiles.swap(self.gap, to);
        self.at[t as usize] = self.gap;
        // Straight on is one slide.
        if let [.., a, b] = self.turns[..]
            && (a < b) == (b < to)
            && ((a / self.w == to / self.w && b / self.w == to / self.w)
                || (a % self.w == to % self.w && b % self.w == to % self.w))
        {
            self.turns.pop();
        }
        self.turns.push(to);
        self.gap = to;
    }

    /// Move the gap to the nearest cell that is an `end`, leaving alone what
    /// is done and the tiles `keep`.
    fn go(&mut self, keep: &[u32], end: impl Fn(usize) -> bool) {
        self.round += 1;
        let mut queue = vec![self.gap];
        self.seen[self.gap] = (self.round, self.gap);
        let mut next = 0;
        while let Some(&i) = queue.get(next) {
            next += 1;
            if end(i) {
                let mut way = vec![i];
                while way[way.len() - 1] != self.gap {
                    way.push(self.seen[way[way.len() - 1]].1);
                }
                way.iter().rev().skip(1).for_each(|&j| self.slip(j));
                return;
            }
            for j in self.beside(i) {
                if self.seen[j].0 != self.round && !self.done[j] && !keep.contains(&self.tiles[j]) {
                    self.seen[j] = (self.round, i);
                    queue.push(j);
                }
            }
        }
    }

    /// Bring `tile` nearer its home until it is in one of `cells`.
    fn bring(&mut self, tile: u32, cells: &[usize]) {
        let home = tile as usize - 1;
        while !cells.contains(&self.at[tile as usize]) {
            let from = self.at[tile as usize];
            let (w, left) = (self.w, self.far(from, home));
            let far = move |i: usize| (i % w).abs_diff(home % w) + (i / w).abs_diff(home / w);
            let near: Vec<usize> = self.beside(from).filter(|&j| far(j) < left).collect();
            self.go(&[tile], |i| near.contains(&i));
            self.slip(from);
        }
    }

    /// Bring the tiles `keep` home within the few `cells`, by trying every way.
    fn settle(&mut self, cells: &[usize], keep: &[u32]) {
        self.go(keep, |i| cells.contains(&i));
        // Tiles that do not matter are all alike.
        let start: Vec<u32> = cells
            .iter()
            .map(|&i| self.tiles[i])
            .map(|t| if t == 0 || keep.contains(&t) { t } else { u32::MAX })
            .collect();
        let home = |b: &[u32]| keep.iter().all(|&t| cells.iter().zip(b).any(|(&i, &u)| u == t && i + 1 == t as usize));
        let mut found = vec![(start, 0)];
        let mut k = 0;
        while k < found.len() && !home(&found[k].0) {
            let board = found[k].0.clone();
            let gap = board.iter().position(|&t| t == 0).unwrap_or(0);
            for to in self.beside(cells[gap]).filter_map(|j| cells.iter().position(|&c| c == j)) {
                let mut moved = board.clone();
                moved.swap(gap, to);
                if found.iter().all(|(b, _)| *b != moved) {
                    found.push((moved, k));
                }
            }
            k += 1;
        }
        let mut way = Vec::new();
        while k > 0 && k < found.len() {
            way.extend(found[k].0.iter().position(|&t| t == 0).map(|g| cells[g]));
            k = found[k].1;
        }
        way.iter().rev().for_each(|&j| self.slip(j));
    }

    /// Bring home the tiles of the cells `a` and `b`, the last of their line;
    /// `cells` is the corner of 2x3 they are in.
    fn pair(&mut self, a: usize, b: usize, cells: &[usize]) {
        let (ta, tb) = (a as u32 + 1, b as u32 + 1);
        if self.tiles[a] != ta || self.tiles[b] != tb {
            self.bring(ta, &[a]);
            self.done[a] = true;
            self.bring(tb, cells);
            self.done[a] = false;
            self.settle(cells, &[ta, tb]);
        }
        (self.done[a], self.done[b]) = (true, true);
    }

    /// The cells the gap goes to, slide by slide.
    fn find(mut self) -> Vec<usize> {
        let (w, h) = (self.w, self.h);
        for y in 0..h - 2 {
            for x in 0..w - 2 {
                let i = y * w + x;
                self.bring(i as u32 + 1, &[i]);
                self.done[i] = true;
            }
            let a = y * w + w - 2;
            self.pair(a, a + 1, &[a, a + 1, a + w, a + w + 1, a + 2 * w, a + 2 * w + 1]);
        }
        for x in 0..w - 2 {
            let a = (h - 2) * w + x;
            self.pair(a, a + w, &[a, a + 1, a + 2, a + w, a + w + 1, a + w + 2]);
        }
        let a = (h - 2) * w + w - 2;
        self.settle(&[a, a + 1, a + w, a + w + 1], &[a as u32 + 1, a as u32 + 2, (a + w) as u32 + 1]);
        self.turns.remove(0);
        self.turns
    }
}

impl Rules for SlidingGame {
    type Move = SlidingMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn input(&mut self, input: &Input) -> Act<SlidingMove> {
        match *input {
            Input::Down { x, y, button: Button::Left } => match cell_at(x, y, self.w, self.h) {
                Some(i) if self.in_line(i) => Act::Move(SlidingMove::Gap(i, true)),
                _ => Act::None,
            },
            Input::Key(k) => {
                let (gx, gy) = (self.gap % self.w, self.gap / self.w);
                // The tile on the far side of the gap slides in the key's direction.
                let to = match k {
                    key::LEFT if gx + 1 < self.w => self.gap + 1,
                    key::RIGHT if gx > 0 => self.gap - 1,
                    key::UP if gy + 1 < self.h => self.gap + self.w,
                    key::DOWN if gy > 0 => self.gap - self.w,
                    _ => return Act::None,
                };
                Act::Move(SlidingMove::Gap(to, true))
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &SlidingMove) -> Option<String> {
        let SlidingMove::Gap(to, _) = *mv else { return None };
        let (x, gx) = (to % self.w, self.gap % self.w);
        let (y, gy) = (to / self.w, self.gap / self.w);
        // The tiles move against the gap.
        let (way, count) = match y == gy {
            true if x > gx => ("left", x - gx),
            true => ("right", gx - x),
            false if y > gy => ("up", y - gy),
            false => ("down", gy - y),
        };
        Some(match count {
            1 => format!("tile {} {way}", self.tiles.get(to)?),
            _ => format!("{count} tiles {way}"),
        })
    }

    fn apply(&mut self, mv: SlidingMove) -> SlidingMove {
        match mv {
            SlidingMove::Gap(to, forward) => {
                let from = self.gap;
                let (mut count, mut delta) = (0u64, 0isize);
                slide(&mut self.tiles, self.w, from, to, &mut |t, a, b| {
                    count += 1;
                    delta += (t as usize != b + 1) as isize - (t as usize != a + 1) as isize;
                });
                self.misplaced = (self.misplaced as isize + delta) as usize;
                self.gap = to;
                self.slid = Some((from, to));
                self.moves = if forward { self.moves + count } else { self.moves - count };
                SlidingMove::Gap(from, !forward)
            }
            SlidingMove::All(tiles, moves) => {
                let old = std::mem::replace(&mut self.tiles, tiles);
                let old_moves = std::mem::replace(&mut self.moves, moves);
                self.recount();
                self.slid = None;
                SlidingMove::All(old, old_moves)
            }
        }
    }

    fn solved(&self) -> bool {
        self.misplaced == 0
    }

    fn solve_move(&self) -> SlidingMove {
        let n = self.tiles.len();
        SlidingMove::All((1..n as u32).chain([0]).collect(), self.moves)
    }

    fn solve_steps(&self) -> Option<Vec<SlidingMove>> {
        if self.tiles.len() * (self.w + self.h) > MAX_WAY {
            return None;
        }
        Some(Way::new(self).find().into_iter().map(|to| SlidingMove::Gap(to, true)).collect())
    }

    fn status(&self) -> String {
        let total = self.tiles.len() - 1;
        let moves = self.moves;
        format!(
            "{} of {} tiles in place, {} move{}",
            total - self.misplaced,
            total,
            moves,
            if moves == 1 { "" } else { "s" }
        )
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

    fn describe(w: usize, h: usize, tiles: &[u32]) -> Vec<u8> {
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        for &t in tiles {
            out.var(t as u64);
        }
        out.0
    }

    fn click(g: &mut dyn Game, x: usize, y: usize) {
        g.input(&Input::Down { x: x as f32 + 0.5, y: y as f32 + 0.5, button: Button::Left });
    }

    fn game(w: usize, h: usize, tiles: &[u32]) -> SlidingGame {
        let mut g = SlidingGame { w, h, tiles: tiles.to_vec(), gap: 0, misplaced: 0, moves: 0, slid: None };
        g.recount();
        g
    }

    /// The classic rule, written out on its own: inversions of the whole board
    /// (the gap counted as the largest tile) plus the gap's taxicab distance
    /// from its home cell must be even.
    fn solvable(w: usize, h: usize, tiles: &[u32]) -> bool {
        let seq: Vec<u32> = tiles.iter().map(|&t| if t == 0 { u32::MAX } else { t }).collect();
        let mut inv = 0;
        for i in 0..seq.len() {
            for j in i + 1..seq.len() {
                inv += (seq[i] > seq[j]) as usize;
            }
        }
        let gap = tiles.iter().position(|&t| t == 0).unwrap();
        (inv + (w - 1 - gap % w) + (h - 1 - gap / w)).is_multiple_of(2)
    }

    #[test]
    fn generated_boards_are_permutations_and_solvable() {
        for (w, h) in [(2, 2), (2, 3), (3, 3), (4, 4), (5, 3), (7, 6)] {
            for seed in 0..40 {
                let desc = crate::generate("sliding", &format!("w={w},h={h}"), &seed.to_string()).unwrap();
                let mut r = Reader::new(&desc);
                assert_eq!((r.range(2, 1000).unwrap(), r.range(2, 1000).unwrap()), (w, h));
                let tiles: Vec<u32> = (0..w * h).map(|_| r.range(0, w * h - 1).unwrap() as u32).collect();
                let mut sorted = tiles.clone();
                sorted.sort();
                assert!(sorted.iter().enumerate().all(|(i, &t)| t as usize == i));
                assert!(solvable(w, h, &tiles), "{w}x{h} seed {seed}: {tiles:?}");
                assert!(!crate::load("sliding", &desc).unwrap().solved(), "{w}x{h} seed {seed} starts solved");
            }
        }
    }

    #[test]
    fn click_two_cells_from_the_gap_moves_both_tiles() {
        let desc = describe(3, 3, &[1, 2, 3, 4, 5, 6, 0, 7, 8]);
        let mut g = crate::load("sliding", &desc).unwrap();
        assert!(!g.solved());
        click(&mut *g, 2, 2);
        assert!(g.solved());
        assert_eq!(g.status(), "8 of 8 tiles in place, 2 moves");
        g.undo();
        assert!(!g.solved());
        assert_eq!(g.status(), "6 of 8 tiles in place, 0 moves");
    }

    #[test]
    fn click_off_the_gap_lines_does_nothing() {
        let desc = describe(3, 3, &[1, 2, 3, 4, 5, 6, 0, 7, 8]);
        let mut g = crate::load("sliding", &desc).unwrap();
        click(&mut *g, 1, 1);
        click(&mut *g, 0, 2);
        assert!(!g.can_undo());
    }

    #[test]
    fn arrow_keys_slide_the_neighbouring_tile() {
        let mut g = game(3, 3, &[1, 2, 3, 4, 0, 5, 6, 7, 8]);
        let Act::Move(mv) = g.input(&Input::Key(key::LEFT)) else { panic!() };
        g.apply(mv);
        assert_eq!(g.tiles, [1, 2, 3, 4, 5, 0, 6, 7, 8]);
        let Act::Move(mv) = g.input(&Input::Key(key::UP)) else { panic!() };
        g.apply(mv);
        assert_eq!(g.tiles, [1, 2, 3, 4, 5, 8, 6, 7, 0]);
        assert!(matches!(g.input(&Input::Key(key::UP)), Act::None));
        assert!(matches!(g.input(&Input::Key(key::LEFT)), Act::None));
        let Act::Move(mv) = g.input(&Input::Key(key::RIGHT)) else { panic!() };
        g.apply(mv);
        assert_eq!(g.tiles, [1, 2, 3, 4, 5, 8, 6, 0, 7]);
        let Act::Move(mv) = g.input(&Input::Key(key::DOWN)) else { panic!() };
        g.apply(mv);
        assert_eq!(g.tiles, [1, 2, 3, 4, 0, 8, 6, 5, 7]);
    }

    #[test]
    fn one_arrow_from_solved_solves() {
        let desc = describe(3, 3, &[1, 2, 3, 4, 5, 6, 7, 0, 8]);
        let mut g = crate::load("sliding", &desc).unwrap();
        g.input(&Input::Key(key::LEFT));
        assert!(g.solved());
    }

    #[test]
    fn undo_of_a_long_slide_restores_everything() {
        let start = [1, 2, 3, 4, 5, 0, 6, 7, 8, 9, 10, 11];
        let mut g = game(6, 2, &start);
        let inv = g.apply(SlidingMove::Gap(0, true));
        assert_eq!((g.moves, g.gap), (5, 0));
        assert_eq!(g.tiles, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        g.apply(inv);
        assert_eq!(g.tiles, start);
        assert_eq!((g.moves, g.gap, g.misplaced), (0, 5, 6));
        let mut g = game(4, 3, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0]);
        let inv = g.apply(SlidingMove::Gap(3, true));
        assert_eq!(g.moves, 2);
        g.apply(inv);
        assert_eq!((g.moves, g.misplaced, g.gap), (0, 0, 11));
    }

    #[test]
    fn a_slide_is_seen_halfway_and_ends_at_rest() {
        let start = [1, 2, 3, 4, 5, 6, 0, 7, 8];
        let shot = |g: &dyn Game, t: Option<f32>, scale: f32, x0: f32| {
            let (v, mut c) = (View { x0, y0: 0.0, x1: 3.0, y1: 3.0, scale }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        let left_edge = |cmds: &[f32], x: f32| {
            cmds.windows(3).any(|r| r[0] == 1.0 && (r[1] - x - INSET).abs() < 1e-4 && (r[2] - 2.0 - INSET).abs() < 1e-4)
        };
        let mut g = crate::load("sliding", &describe(3, 3, &start)).unwrap();
        assert_eq!(g.anim_ms(), 0);
        click(&mut *g, 2, 2);
        assert_eq!((g.anim_ms(), g.epoch()), (SLIDE_MS, 1));
        let half = shot(&*g, Some(0.5), 40.0, 0.0);
        // Both tiles are half a cell from where they end, cells 0 and 1.
        assert!(left_edge(&half, 0.5) && left_edge(&half, 1.5) && !left_edge(&half, 0.0));
        assert_ne!(half, shot(&*g, None, 40.0, 0.0));
        assert_eq!(shot(&*g, Some(1.0), 40.0, 0.0), shot(&*g, None, 40.0, 0.0));
        // Seen from the last column, the tile that has left it is still drawn.
        assert!(left_edge(&shot(&*g, Some(0.5), 40.0, 2.0), 1.5));
        // Zoomed out there is no motion.
        assert_eq!(shot(&*g, Some(0.5), 1.0, 0.0), shot(&*g, None, 1.0, 0.0));
        // Undo slides them back: they start where they were.
        g.undo();
        assert_eq!((g.anim_ms(), g.epoch()), (SLIDE_MS, 2));
        let back = shot(&*g, Some(0.25), 40.0, 0.0);
        assert!(left_edge(&back, 0.25) && left_edge(&back, 1.25));
        // Several moves taken back at once, and a solve, are shown at rest.
        click(&mut *g, 2, 2);
        click(&mut *g, 0, 2);
        g.restart();
        assert_eq!((g.anim_ms(), g.epoch()), (0, 6));
        assert_eq!(shot(&*g, Some(0.5), 40.0, 0.0), shot(&*g, None, 40.0, 0.0));
        g.solve();
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn the_way_home_is_one_of_slides() {
        for (w, h) in [(2, 2), (2, 3), (3, 2), (2, 9), (9, 2), (3, 3), (4, 4), (7, 5), (20, 15)] {
            for seed in 0..60 {
                let desc = crate::generate("sliding", &format!("w={w},h={h}"), &seed.to_string()).unwrap();
                let mut r = Reader::new(&desc[2..]);
                let tiles: Vec<u32> = (0..w * h).map(|_| r.range(0, w * h - 1).unwrap() as u32).collect();
                let mut g = game(w, h, &tiles);
                let steps = g.solve_steps().unwrap();
                assert!(steps.len() < 8 * w * h * (w + h), "{w}x{h} seed {seed}: {} slides", steps.len());
                for mv in steps {
                    assert!(matches!(mv, SlidingMove::Gap(to, true) if g.in_line(to)), "{w}x{h} seed {seed}");
                    g.apply(mv);
                }
                assert!(g.solved(), "{w}x{h} seed {seed}");
            }
        }
        // Too large a board is solved at once.
        let n = 150 * 150;
        let mut tiles: Vec<u32> = (1..n as u32).chain([0]).collect();
        tiles.swap(n - 2, n - 1);
        assert!(game(150, 150, &tiles).solve_steps().is_none());
    }

    #[test]
    fn solve_move_solves_and_bad_descriptions_fail() {
        let mut g = crate::load("sliding", &crate::generate("sliding", "w=5,h=4", "s").unwrap()).unwrap();
        assert!(g.solve() && g.solved());
        assert!(crate::load("sliding", &describe(2, 2, &[1, 1, 2, 0])).is_err());
        assert!(crate::load("sliding", &describe(2, 2, &[1, 2, 4, 0])).is_err());
        assert!(crate::load("sliding", &describe(2, 2, &[1, 2, 3])).is_err());
    }
}
