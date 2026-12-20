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

use crate::draw::follows;
use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer,
};

pub struct Lights;

const MAX_SIDE: usize = 3000;
/// How long the cells of one press take to change colour.
const FADE_MS: u32 = 150;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 1, MAX_SIDE as i64, 5), ParamSpec::int("h", "Height", 1, MAX_SIDE as i64, 5)];

/// The width a board is made with: one of a single cell gets a second.
fn width(w: usize, h: usize) -> usize {
    if w * h < 2 { 2 } else { w }
}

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
         A board of a single cell is made two cells wide. Keys: the arrows move a frame, Enter presses its cell."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn animated(&self) -> bool {
        true
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5"),
            ("3×3", "w=3,h=3"),
            ("4×4", "w=4,h=4"),
            ("9×9", "w=9,h=9"),
            ("20×15", "w=20,h=15"),
            ("60×40", "w=60,h=40"),
            ("1000×700", "w=1000,h=700"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("w", width(p.usize("w"), p.usize("h")) as i64);
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let h = p.usize("h");
        let w = width(p.usize("w"), h);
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
    /// The cell of the last move, if that was a single press, for the animation.
    pressed: Option<u32>,
    cursor: Cursor,
}

/// The cells that pressing `c` flips: itself and its neighbours on the board.
fn plus(w: usize, h: usize, c: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (c % w, c / w);
    [Some(c), (x > 0).then(|| c - 1), (x + 1 < w).then(|| c + 1), (y > 0).then(|| c - w), (y + 1 < h).then(|| c + w)]
        .into_iter()
        .flatten()
}

/// The colour `t` of the way from `a` to `b`.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let part = |shift: u32| {
        let (a, b) = (((a >> shift) & 255) as f32, ((b >> shift) & 255) as f32);
        ((a + (b - a) * t).round() as u32) << shift
    };
    part(16) | part(8) | part(0)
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
        Ok(LightsGame { w, h, lit, todo, on, presses: 0, pressed: None, cursor: Cursor::new(w, h) })
    }

    fn flip(&mut self, i: usize) {
        self.on = if self.lit[i] == 0 { self.on + 1 } else { self.on - 1 };
        self.lit[i] ^= 1;
    }

    fn press(&mut self, c: usize) {
        for i in plus(self.w, self.h, c) {
            self.flip(i);
        }
        self.todo[c] ^= 1;
    }

    fn click(&self, i: usize, button: Button) -> Act<LightsMove> {
        match button {
            Button::Left | Button::Right => Act::Move(LightsMove::Press(i as u32, false)),
            Button::Middle => Act::None,
        }
    }

    fn count(&mut self, k: usize, back: bool) {
        self.presses = if back { self.presses.saturating_sub(k) } else { self.presses + k };
    }

    /// The board with the cells of the last press still `left` of their change
    /// of colour short of where they now are (0: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, left: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let shade = |lit: bool| if lit { PALETTE[3] } else { t.cell };
        let colour = |i: usize| shade(self.lit[i] != 0);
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
        // Zoomed out, where cells are only sampled, the change is at once.
        if let Some(cell) = self.pressed
            && left > 0.0
            && s == 1
        {
            for i in plus(w, h, cell as usize) {
                let lit = self.lit[i] != 0;
                c.rect(
                    (i % w) as f32,
                    (i / w) as f32,
                    1.0,
                    1.0,
                    follows(mix(shade(lit), shade(!lit), left), PALETTE[3]),
                );
            }
        }
        if s == 1 {
            c.grid(v, t, w, h, 0, 0);
        } else {
            c.frame(t, w, h);
        }
        self.cursor.draw(v, t, c);
    }
}

impl Rules for LightsGame {
    type Move = LightsMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &LightsMove) -> Option<String> {
        let LightsMove::Press(i, _) = *mv else { return None };
        Some(format!("r{}c{} pressed", i as usize / self.w + 1, i as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<LightsMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: LightsMove) -> LightsMove {
        match mv {
            LightsMove::Press(c, back) => {
                self.press(c as usize);
                self.count(1, back);
                self.pressed = Some(c);
                LightsMove::Press(c, !back)
            }
            LightsMove::PressAll(cells, back) => {
                for &c in &cells {
                    self.press(c as usize);
                }
                self.count(cells.len(), back);
                self.pressed = None;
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

    fn solve_steps(&self) -> Option<Vec<LightsMove>> {
        let cells = (0..self.todo.len()).filter(|&i| self.todo[i] != 0);
        Some(cells.map(|i| LightsMove::Press(i as u32, false)).collect())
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
        self.paint(v, t, c, 0.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.pressed.is_some() { FADE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, 1.0 - t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "lights",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=5,h=5", 0x02be64495e8b9651), ("w=2,h=1", 0x847b8490455a3634)],
            // A text over the cap and what is shown for it.
            &[("w=1,h=1", "w=2,h=1")],
        );
    }

    fn blank(w: usize, h: usize) -> LightsGame {
        let n = w * h;
        LightsGame {
            w,
            h,
            lit: vec![0; n],
            todo: vec![0; n],
            on: 0,
            presses: 0,
            pressed: None,
            cursor: Cursor::new(w, h),
        }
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
    fn keys_alone_win() {
        let desc = generate("lights", "w=7,h=5", "keys").unwrap();
        let g = LightsGame::parse(&desc).unwrap();
        let mut game = load("lights", &desc).unwrap();
        game.input(&Input::Key(key::UP));
        let mut at = 0;
        for i in (0..g.todo.len()).filter(|&i| g.todo[i] != 0) {
            assert!(!game.solved());
            press_at(&mut *game, g.w, &mut at, i, key::ENTER);
        }
        assert!(game.solved());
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

    #[test]
    fn a_press_is_seen_halfway_and_ends_at_rest() {
        let shot = |g: &dyn Game, t: Option<f32>, scale: f32| {
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: 5.0, y1: 5.0, scale }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        let fill = |cmds: &[f32], x: f32, y: f32, colour: u32| {
            cmds.windows(6).any(|r| r == [1.0, x, y, 1.0, 1.0, colour as f32])
        };
        let click = |g: &mut dyn Game, x: f32, y: f32| g.input(&Input::Down { x, y, button: Button::Left });
        let mut g: Box<dyn Game> = Session::boxed(blank(5, 5));
        assert_eq!(g.anim_ms(), 0);
        click(&mut *g, 0.5, 0.5);
        assert_eq!((g.anim_ms(), g.epoch()), (FADE_MS, 1));
        let (on, off) = (PALETTE[3], Theme::LIGHT.cell);
        let half = shot(&*g, Some(0.5), 40.0);
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            assert!(fill(&shot(&*g, Some(0.0), 40.0), x, y, off));
            assert!(fill(&half, x, y, mix(off, on, 0.5)));
        }
        assert!(!fill(&half, 1.0, 1.0, mix(off, on, 0.5)));
        assert_ne!(shot(&*g, Some(0.0), 40.0), shot(&*g, Some(1.0), 40.0));
        assert_eq!(shot(&*g, Some(1.0), 40.0), shot(&*g, None, 40.0));
        // Zoomed out there is no motion.
        assert_eq!(shot(&*g, Some(0.5), 1.0), shot(&*g, None, 1.0));
        // Undo and redo fade the same way, from the colour they leave.
        g.undo();
        assert_eq!(g.anim_ms(), FADE_MS);
        assert!(fill(&shot(&*g, Some(0.0), 40.0), 0.0, 0.0, on));
        g.redo();
        assert_eq!(g.anim_ms(), FADE_MS);
        // A restart is shown at rest, after one press or several; so is a solve.
        for presses in [1, 3] {
            g.restart();
            for x in 0..presses {
                click(&mut *g, x as f32 + 0.5, 2.5);
                assert_eq!(g.anim_ms(), FADE_MS);
            }
            assert!(g.restart());
            assert_eq!(g.anim_ms(), 0);
            assert_eq!(shot(&*g, Some(0.5), 40.0), shot(&*g, None, 40.0));
        }
        let mut g = load("lights", &generate("lights", "w=5,h=5", "s").unwrap()).unwrap();
        assert!(g.solve());
        assert_eq!(g.anim_ms(), 0);
        // Its steps are presses, and fade when undone one by one; a restart is at rest.
        g.undo();
        assert_eq!(g.anim_ms(), FADE_MS);
        assert!(g.restart());
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn mix_runs_from_one_colour_to_the_other() {
        assert_eq!(mix(0x102030, 0x304050, 0.0), 0x102030);
        assert_eq!(mix(0x102030, 0x304050, 0.5), 0x203040);
        assert_eq!(mix(0x102030, 0x304050, 1.0), 0x304050);
    }
}
