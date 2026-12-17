//! Lights Off: press cells to switch every light off.
//!
//! Pressing a cell flips it and its orthogonal neighbours (no wrapping).
//! Generation presses a random half of the cells on an unlit board; that
//! set is a solution and is stored in the description, so Solve needs no
//! search. Any pressing that clears the board wins; the stored one is only
//! one of them.
//!
//! The game keeps the lit count and a "still to press" set (the stored
//! presses with every press of the player flipped in), both updated in
//! constant time per press. Pressing exactly the cells still to press
//! clears the board from any position.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct Lights;

const MAX_SIDE: usize = 3000;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 1, MAX_SIDE as i64, 5), ParamSpec::int("h", "Height", 1, MAX_SIDE as i64, 5)];

impl Puzzle for Lights {
    fn id(&self) -> &'static str {
        "lights"
    }
    fn name(&self) -> &'static str {
        "Lights Off"
    }
    fn blurb(&self) -> &'static str {
        "Press cells to switch off every light; each press flips the cell and its four neighbours."
    }
    fn help(&self) -> &'static str {
        "Click a cell (left or right button, or tap) to press it: it and the cells above, below, left and right \
         of it change between lit and unlit. Switch all lights off. Several pressings can win; Solve shows one. \
         A board of a single cell is made two cells wide."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("3×3", "w=3,h=3"),
            ("4×4", "w=4,h=4"),
            ("5×5", "w=5,h=5"),
            ("9×9", "w=9,h=9"),
            ("20×15", "w=20,h=15"),
            ("60×40", "w=60,h=40"),
            ("1000×700", "w=1000,h=700"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (mut w, h) = (p.usize("w"), p.usize("h"));
        if w * h < 2 {
            w = 2;
        }
        let n = w * h;
        let mut press = vec![0u8; n];
        let mut i = 0;
        while i < n {
            let mut bits = rng.next_u64();
            for _ in 0..64.min(n - i) {
                press[i] = (bits & 1) as u8;
                bits >>= 1;
                i += 1;
            }
        }
        let mut lit = lit_from(w, h, &press);
        if lit.iter().all(|&l| l == 0) {
            // Press one more cell so that something is on.
            let c = rng.below(n);
            press[c] ^= 1;
            lit = lit_from(w, h, &press);
        }
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(&lit));
        out.bytes(&pack(&press));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(LightsGame::parse(desc)?))
    }
}

/// The lights that pressing exactly `press` produces on an unlit board.
fn lit_from(w: usize, h: usize, press: &[u8]) -> Vec<u8> {
    let mut lit = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = press[i];
            if x > 0 {
                v ^= press[i - 1];
            }
            if x + 1 < w {
                v ^= press[i + 1];
            }
            if y > 0 {
                v ^= press[i - w];
            }
            if y + 1 < h {
                v ^= press[i + w];
            }
            lit[i] = v;
        }
    }
    lit
}

fn pack(v: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; v.len().div_ceil(8)];
    for (i, &b) in v.iter().enumerate() {
        out[i / 8] |= b << (i % 8);
    }
    out
}

fn unpack(bytes: &[u8], n: usize) -> Vec<u8> {
    (0..n).map(|i| (bytes[i / 8] >> (i % 8)) & 1).collect()
}

#[derive(Debug)]
pub enum LightsMove {
    /// Press one cell. `back` is set when undoing: the press is then uncounted.
    Press(u32, bool),
    /// Press many cells (Solve). `back` as above.
    PressAll(Vec<u32>, bool),
}

struct LightsGame {
    w: usize,
    h: usize,
    lit: Vec<u8>,
    /// Cells that, pressed once each, would clear the board from here.
    todo: Vec<u8>,
    on: usize,
    presses: usize,
}

impl LightsGame {
    fn parse(desc: &[u8]) -> Result<LightsGame, String> {
        let mut r = Reader::new(desc);
        let w = r.range(1, MAX_SIDE)?;
        let h = r.range(1, MAX_SIDE)?;
        if w * h < 2 {
            return Err("puzzle description is corrupt".into());
        }
        let n = w * h;
        let lit = unpack(r.take(n.div_ceil(8))?, n);
        let todo = unpack(r.take(n.div_ceil(8))?, n);
        if lit_from(w, h, &todo) != lit {
            return Err("puzzle description is corrupt".into());
        }
        let on = lit.iter().filter(|&&l| l != 0).count();
        Ok(LightsGame { w, h, lit, todo, on, presses: 0 })
    }

    fn flip(&mut self, i: usize) {
        self.on = if self.lit[i] == 0 { self.on + 1 } else { self.on - 1 };
        self.lit[i] ^= 1;
    }

    fn press(&mut self, c: usize) {
        let (w, h) = (self.w, self.h);
        let (x, y) = (c % w, c / w);
        self.flip(c);
        if x > 0 {
            self.flip(c - 1);
        }
        if x + 1 < w {
            self.flip(c + 1);
        }
        if y > 0 {
            self.flip(c - w);
        }
        if y + 1 < h {
            self.flip(c + w);
        }
        self.todo[c] ^= 1;
    }

    fn count(&mut self, k: usize, back: bool) {
        self.presses = if back { self.presses.saturating_sub(k) } else { self.presses + k };
    }
}

impl Rules for LightsGame {
    type Move = LightsMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn input(&mut self, input: &Input) -> Act<LightsMove> {
        match *input {
            Input::Down { x, y, button: Button::Left | Button::Right } => match cell_at(x, y, self.w, self.h) {
                Some(c) => Act::Move(LightsMove::Press(c as u32, false)),
                None => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: LightsMove) -> LightsMove {
        match mv {
            LightsMove::Press(c, back) => {
                self.press(c as usize);
                self.count(1, back);
                LightsMove::Press(c, !back)
            }
            LightsMove::PressAll(cells, back) => {
                for &c in &cells {
                    self.press(c as usize);
                }
                self.count(cells.len(), back);
                LightsMove::PressAll(cells, !back)
            }
        }
    }

    fn solved(&self) -> bool {
        self.on == 0
    }

    fn solve_move(&self) -> LightsMove {
        let cells = (0..self.todo.len()).filter(|&i| self.todo[i] != 0).map(|i| i as u32).collect();
        LightsMove::PressAll(cells, false)
    }

    fn status(&self) -> String {
        format!(
            "{} light{} on, {} press{}",
            self.on,
            if self.on == 1 { "" } else { "s" },
            self.presses,
            if self.presses == 1 { "" } else { "es" }
        )
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let colour = |i: usize| if self.lit[i] != 0 { PALETTE[3] } else { t.cell };
        for y in (y0..y1).step_by(s) {
            let row = y * w;
            let mut x = x0;
            while x < x1 {
                let k = colour(row + x);
                let start = x;
                x += s;
                while x < x1 && colour(row + x) == k {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, k);
            }
        }
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
        } else {
            c.frame(t, w, h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    fn blank(w: usize, h: usize) -> LightsGame {
        let n = w * h;
        LightsGame { w, h, lit: vec![0; n], todo: vec![0; n], on: 0, presses: 0 }
    }

    fn lit_cells(g: &LightsGame) -> Vec<usize> {
        (0..g.lit.len()).filter(|&i| g.lit[i] != 0).collect()
    }

    #[test]
    fn press_flips_a_plus_or_a_corner_triple() {
        let mut g = blank(5, 5);
        g.apply(LightsMove::Press(12, false));
        assert_eq!(lit_cells(&g), vec![7, 11, 12, 13, 17]);
        assert_eq!(g.on, 5);
        let mut g = blank(5, 5);
        g.apply(LightsMove::Press(0, false));
        assert_eq!(lit_cells(&g), vec![0, 1, 5]);
        let mut g = blank(5, 5);
        g.apply(LightsMove::Press(24, false));
        assert_eq!(lit_cells(&g), vec![19, 23, 24]);
    }

    #[test]
    fn press_counts_and_undo_uncounts() {
        let mut g = blank(3, 3);
        let inv = g.apply(LightsMove::Press(4, false));
        assert_eq!(g.presses, 1);
        g.apply(inv);
        assert_eq!((g.presses, g.on), (0, 0));
    }

    #[test]
    fn generated_boards_start_lit_and_stored_presses_solve_through_input() {
        for (params, seed) in [("w=1,h=1", "a"), ("w=2,h=1", "b"), ("w=5,h=5", "c"), ("w=9,h=4", "d"), ("w=1,h=7", "e")]
        {
            let desc = generate("lights", params, seed).unwrap();
            let g = LightsGame::parse(&desc).unwrap();
            assert!(g.on > 0, "{params} starts solved");
            let mut game = load("lights", &desc).unwrap();
            assert!(!game.solved());
            for (i, &p) in g.todo.iter().enumerate() {
                if p != 0 {
                    let (x, y) = ((i % g.w) as f32 + 0.5, (i / g.w) as f32 + 0.5);
                    game.input(&Input::Down { x, y, button: Button::Left });
                    game.input(&Input::Up { x, y, button: Button::Left });
                }
            }
            assert!(game.solved(), "{params}");
        }
    }

    #[test]
    fn solve_works_after_random_presses() {
        let desc = generate("lights", "w=12,h=9", "x").unwrap();
        let mut game = load("lights", &desc).unwrap();
        let mut rng = Rng::new(5);
        for _ in 0..40 {
            let (x, y) = (rng.below(12) as f32 + 0.5, rng.below(9) as f32 + 0.5);
            let b = if rng.below(2) == 0 { Button::Left } else { Button::Right };
            game.input(&Input::Down { x, y, button: b });
            game.input(&Input::Drag { x: x + 1.0, y, button: b });
            game.input(&Input::Up { x, y, button: b });
        }
        assert!(game.solve());
        assert!(game.solved());
        assert!(game.undo());
        assert!(!game.solved() || game.status().starts_with("0 lights"));
    }

    #[test]
    fn dragging_does_nothing() {
        let desc = generate("lights", "w=4,h=4", "x").unwrap();
        let mut game = load("lights", &desc).unwrap();
        assert!(!game.input(&Input::Drag { x: 1.5, y: 1.5, button: Button::Left }));
        assert!(!game.input(&Input::Up { x: 1.5, y: 1.5, button: Button::Left }));
    }
}
