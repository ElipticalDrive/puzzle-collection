//! The keyboard cursor: one cell of the board, moved by the arrow keys and
//! drawn as a frame, so that a puzzle can be played without a pointer. The
//! recipe for giving a puzzle one is in `docs/adding-a-puzzle.md`.
//!
//! It is what the player looks at, not part of the game: no move changes it,
//! and moving it is nothing to undo.

use crate::{Button, Canvas, Theme, View, key};

/// What a key did to a [`Cursor`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keyed {
    /// Not a key of the cursor's, or it is at the edge: look at the key yourself or return `Act::None`.
    Nothing,
    /// The cursor appeared or moved: return `Act::Redraw`.
    Moved,
    /// Do what a click with this button does to this cell.
    Press(usize, Button),
}

/// A cell of a `w`×`h` grid, numbered by rows. Hidden until a key is pressed
/// and again from the next pointer press on.
#[derive(Clone, Debug)]
pub struct Cursor {
    w: usize,
    h: usize,
    at: usize,
    shown: bool,
    wraps: bool,
    /// Where the grid's corner is on the board, in world units.
    corner: (f32, f32),
}

impl Cursor {
    pub fn new(w: usize, h: usize) -> Cursor {
        Cursor { w, h, at: 0, shown: false, wraps: false, corner: (0.0, 0.0) }
    }

    /// For a board whose opposite edges join: the cursor goes over them.
    pub fn wrapping(mut self, wraps: bool) -> Cursor {
        self.wraps = wraps;
        self
    }

    /// For a grid that does not begin at (0, 0), say beside a margin of clues.
    pub fn corner(mut self, x: f32, y: f32) -> Cursor {
        self.corner = (x, y);
        self
    }

    /// The cell it is on, while it is shown.
    pub fn cell(&self) -> Option<usize> {
        self.shown.then_some(self.at)
    }

    /// The cell it is on as x0, y0, x1, y1 on the board, while it is shown:
    /// what [`crate::Rules::cursor_rect`] answers.
    pub fn rect(&self) -> Option<[f32; 4]> {
        let i = self.cell()?;
        let (x, y) = (self.corner.0 + (i % self.w) as f32, self.corner.1 + (i / self.w) as f32);
        Some([x, y, x + 1.0, y + 1.0])
    }

    /// A key was pressed. Arrows move the cursor, Enter is the left click on
    /// its cell and X the right click. While it is hidden, each of these only
    /// shows it.
    pub fn key(&mut self, code: u32) -> Keyed {
        let button = match code {
            key::LEFT..=key::DOWN => None,
            key::ENTER => Some(Button::Left),
            _ if code == 'x' as u32 || code == 'X' as u32 => Some(Button::Right),
            _ => return Keyed::Nothing,
        };
        if !self.shown {
            self.shown = true;
            return Keyed::Moved;
        }
        if let Some(button) = button {
            return Keyed::Press(self.at, button);
        }
        let (x, y) = (self.at % self.w, self.at / self.w);
        let back = |v: usize, n: usize| if v > 0 { v - 1 } else { (n - 1) * self.wraps as usize };
        let on = |v: usize, n: usize| if v + 1 < n { v + 1 } else { v * !self.wraps as usize };
        let (x, y) = match code {
            key::LEFT => (back(x, self.w), y),
            key::RIGHT => (on(x, self.w), y),
            key::UP => (x, back(y, self.h)),
            _ => (x, on(y, self.h)),
        };
        let to = y * self.w + x;
        if std::mem::replace(&mut self.at, to) == to { Keyed::Nothing } else { Keyed::Moved }
    }

    /// Put it on a cell, for a puzzle whose arrows do not go cell by cell.
    pub(crate) fn go(&mut self, to: usize) {
        self.at = to;
    }

    /// The pointer was pressed, on `cell` if on any: the cursor hides, and the
    /// next key shows it there. Returns whether it was shown, for
    /// [`crate::Act::or_redraw`].
    pub fn pointer(&mut self, cell: Option<usize>) -> bool {
        self.at = cell.unwrap_or(self.at);
        std::mem::replace(&mut self.shown, false)
    }

    /// Draw it; call this last. Where cells are too small to see it is drawn
    /// larger than its cell (see [`frame`]).
    pub fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let Some([x, y, ..]) = self.rect() else { return };
        frame(v, t, c, (x, y), 1.0);
    }
}

/// The cursor's frame around the `side`×`side` cells at `at`: two frames,
/// accent and cell colour, so that one of them differs from whatever fills the
/// cell. Where cells are tiny ([`Canvas::tiny`]) the accent one is 2 screen
/// pixels thick and at least 14 across, centred on the cells.
pub(crate) fn frame(v: &View, t: &Theme, c: &mut Canvas, at: (f32, f32), side: f32) {
    // Each ring: how far its middle is inside the edge, and its width.
    let (size, rings) = match c.tiny(v) {
        Some(px) => (side.max(14.0 / px), [(1.0 / px, 2.0 / px), (2.5 / px, 1.0 / px)]),
        None => (side, [(0.04, 0.07), (0.105, 0.035)]),
    };
    let (x, y) = (at.0 + (side - size) / 2.0, at.1 + (side - size) / 2.0);
    if x > v.x1 || y > v.y1 || x + size < v.x0 || y + size < v.y0 {
        return;
    }
    for ((inset, width), colour) in rings.into_iter().zip([t.accent, t.cell]) {
        let (a, b) = (inset, size - inset);
        c.line(x + a - width / 2.0, y + a, x + b + width / 2.0, y + a, width, colour);
        c.line(x + a - width / 2.0, y + b, x + b + width / 2.0, y + b, width, colour);
        c.line(x + a, y + a, x + a, y + b, width, colour);
        c.line(x + b, y + a, x + b, y + b, width, colour);
    }
}

/// For tests: go to cell `to` of a board `w` wide with the arrow keys alone
/// and press `press` there. The cursor must be shown, on cell `from`.
#[cfg(test)]
pub(crate) fn press_at(game: &mut dyn crate::Game, w: usize, from: &mut usize, to: usize, press: u32) {
    let steps = |a: usize, b: usize, less: u32, more: u32| (a.abs_diff(b), if b < a { less } else { more });
    let across = steps(*from % w, to % w, key::LEFT, key::RIGHT);
    let down = steps(*from / w, to / w, key::UP, key::DOWN);
    for (n, code) in [across, down, (1, press)] {
        for _ in 0..n {
            assert!(game.input(&crate::Input::Key(code)), "key {code} on the way from {from} to {to} did nothing");
        }
    }
    *from = to;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_shows_moves_and_stops_at_the_edges() {
        let mut c = Cursor::new(3, 2);
        assert_eq!((c.cell(), c.key('5' as u32)), (None, Keyed::Nothing));
        // The first key only shows it, whichever it is.
        assert_eq!((c.key(key::ENTER), c.cell()), (Keyed::Moved, Some(0)));
        for (code, did, cell) in [
            (key::LEFT, Keyed::Nothing, 0),
            (key::UP, Keyed::Nothing, 0),
            (key::RIGHT, Keyed::Moved, 1),
            (key::RIGHT, Keyed::Moved, 2),
            (key::RIGHT, Keyed::Nothing, 2),
            (key::DOWN, Keyed::Moved, 5),
            (key::DOWN, Keyed::Nothing, 5),
            (key::ENTER, Keyed::Press(5, Button::Left), 5),
            ('x' as u32, Keyed::Press(5, Button::Right), 5),
            ('X' as u32, Keyed::Press(5, Button::Right), 5),
            (key::LEFT, Keyed::Moved, 4),
            (key::UP, Keyed::Moved, 1),
        ] {
            assert_eq!((c.key(code), c.cell()), (did, Some(cell)), "key {code}");
        }
    }

    #[test]
    fn a_pointer_press_hides_it_and_places_it() {
        let mut c = Cursor::new(3, 2);
        assert!(!c.pointer(Some(4)));
        c.key(key::LEFT);
        assert_eq!(c.cell(), Some(4));
        assert!(c.pointer(None));
        assert_eq!(c.cell(), None);
        c.key(key::UP);
        assert_eq!(c.cell(), Some(4));
    }

    #[test]
    fn it_wraps_where_the_board_does() {
        let mut c = Cursor::new(3, 2).wrapping(true);
        c.key(key::UP);
        for (code, cell) in [(key::LEFT, 2), (key::UP, 5), (key::RIGHT, 3), (key::DOWN, 0)] {
            assert_eq!((c.key(code), c.cell()), (Keyed::Moved, Some(cell)), "key {code}");
        }
        let mut c = Cursor::new(1, 1).wrapping(true);
        c.key(key::UP);
        assert_eq!(c.key(key::RIGHT), Keyed::Nothing);
    }

    #[test]
    fn it_is_drawn_in_view_only_and_never_too_small() {
        let mut c = Cursor::new(100, 100).corner(1.0, 2.0);
        let lines = |c: &Cursor, x0: f32, scale: f32| {
            let mut canvas = Canvas::default();
            c.draw(&View { x0, y0: 0.0, x1: x0 + 50.0, y1: 50.0, scale }, &Theme::LIGHT, &mut canvas);
            canvas.cmds
        };
        assert!(lines(&c, 0.0, 30.0).is_empty());
        c.key(key::UP);
        let near = lines(&c, 0.0, 30.0);
        // The top line: it starts half its width left of the frame, to close the corner.
        assert!((near[1] - 1.005).abs() < 1e-4 && near[2] == 2.04, "{near:?}");
        assert!(lines(&c, 20.0, 30.0).is_empty());
        // Tiny cells: the accent frame is 2 pixels thick and 14 across.
        let far = lines(&c, 0.0, 4.0);
        assert!((far[5] - 0.5).abs() < 1e-4 && (far[3] - far[1] - 3.5).abs() < 1e-4, "{far:?}");
        // The same where the client draws a small view as at a large scale.
        let mut canvas = Canvas { shown: 4.0, ..Canvas::default() };
        c.draw(&View { x0: 0.0, y0: 0.0, x1: 50.0, y1: 50.0, scale: 48.0 }, &Theme::LIGHT, &mut canvas);
        assert_eq!(canvas.cmds, far);
        // At normal zoom what is shown changes nothing.
        canvas.clear();
        canvas.shown = 30.0;
        c.draw(&View { x0: 0.0, y0: 0.0, x1: 50.0, y1: 50.0, scale: 48.0 }, &Theme::LIGHT, &mut canvas);
        assert_eq!(canvas.cmds, near);
    }
}
