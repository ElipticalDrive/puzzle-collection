//! The traits every puzzle implements, and the session wrapper that gives
//! each of them undo, redo, restart and solve.

use crate::{Canvas, ParamSpec, Params, Rng, Theme, View};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Input in world coordinates. `Drag` is only sent between `Down` and `Up`.
#[derive(Clone, Copy, Debug)]
pub enum Input {
    Down {
        x: f32,
        y: f32,
        button: Button,
    },
    Drag {
        x: f32,
        y: f32,
        button: Button,
    },
    Up {
        x: f32,
        y: f32,
        button: Button,
    },
    /// A Unicode character, or one of the [`key`] constants.
    Key(u32),
}

/// Key codes for keys that are not characters.
pub mod key {
    pub const LEFT: u32 = 1;
    pub const UP: u32 = 2;
    pub const RIGHT: u32 = 3;
    pub const DOWN: u32 = 4;
    pub const BACKSPACE: u32 = 8;
    pub const ENTER: u32 = 13;
}

/// What an input did.
pub enum Act<M> {
    None,
    /// Only display state changed (a cursor, a selection).
    Redraw,
    Move(M),
}

/// An entry in the client's toolbar (a colour, a digit, an eraser).
pub struct Tool {
    pub label: String,
    pub color: Option<u32>,
}

/// One loaded puzzle instance.
///
/// The contract that makes huge boards workable: `apply` must cost time
/// proportional to what the move changes, not to the board, and must return
/// the move that undoes it. `draw` must only touch what is in view.
pub trait Rules: 'static {
    type Move;

    /// Board size in world units.
    fn size(&self) -> (f32, f32);
    fn input(&mut self, input: &Input) -> Act<Self::Move>;
    /// Apply a move and return its inverse.
    fn apply(&mut self, mv: Self::Move) -> Self::Move;
    fn solved(&self) -> bool;
    /// A single move that takes the current state to a solved one.
    fn solve_move(&self) -> Self::Move;
    fn draw(&self, view: &View, theme: &Theme, canvas: &mut Canvas);
    /// One line for the status bar.
    fn status(&self) -> String;

    fn tools(&self) -> Vec<Tool> {
        Vec::new()
    }
    fn tool(&self) -> usize {
        0
    }
    fn set_tool(&mut self, _tool: usize) {}
}

/// A playable game, with the puzzle's move type erased.
pub trait Game {
    fn size(&self) -> (f32, f32);
    /// Returns true if the display changed.
    fn input(&mut self, input: &Input) -> bool;
    fn undo(&mut self) -> bool;
    fn redo(&mut self) -> bool;
    fn restart(&mut self) -> bool;
    fn solve(&mut self) -> bool;
    fn can_undo(&self) -> bool;
    fn can_redo(&self) -> bool;
    fn solved(&self) -> bool;
    fn draw(&self, view: &View, theme: &Theme, canvas: &mut Canvas);
    fn status(&self) -> String;
    fn tools(&self) -> Vec<Tool>;
    fn tool(&self) -> usize;
    fn set_tool(&mut self, tool: usize);
}

/// A kind of puzzle.
pub trait Puzzle: Sync {
    /// Short identifier used in URLs.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// One sentence: what the goal is.
    fn blurb(&self) -> &'static str;
    /// How to play: controls.
    fn help(&self) -> &'static str;
    fn params(&self) -> &'static [ParamSpec];
    /// Named parameter strings offered in the client's menu.
    fn presets(&self) -> &'static [(&'static str, &'static str)];
    /// Create an instance. The result is self-contained: it carries
    /// everything `load` needs, including the solution.
    fn generate(&self, params: &Params, rng: &mut Rng) -> Result<Vec<u8>, String>;
    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String>;
}

/// Undo history around a [`Rules`]. Moves made during one press-drag-release
/// are undone together.
pub struct Session<R: Rules> {
    rules: R,
    undo: Vec<(R::Move, bool)>,
    redo: Vec<(R::Move, bool)>,
    in_stroke: bool,
    stroke_moved: bool,
}

impl<R: Rules> Session<R> {
    pub fn new(rules: R) -> Self {
        Session { rules, undo: Vec::new(), redo: Vec::new(), in_stroke: false, stroke_moved: false }
    }

    pub fn boxed(rules: R) -> Box<dyn Game> {
        Box::new(Session::new(rules))
    }

    fn push(&mut self, mv: R::Move) {
        let inverse = self.rules.apply(mv);
        self.undo.push((inverse, self.in_stroke && self.stroke_moved));
        self.stroke_moved = true;
        self.redo.clear();
    }
}

impl<R: Rules> Game for Session<R> {
    fn size(&self) -> (f32, f32) {
        self.rules.size()
    }

    fn input(&mut self, input: &Input) -> bool {
        if let Input::Down { .. } = input {
            self.in_stroke = true;
            self.stroke_moved = false;
        }
        let act = self.rules.input(input);
        let changed = match act {
            Act::None => false,
            Act::Redraw => true,
            Act::Move(mv) => {
                self.push(mv);
                true
            }
        };
        if let Input::Up { .. } = input {
            self.in_stroke = false;
        }
        changed
    }

    fn undo(&mut self) -> bool {
        let mut any = false;
        while let Some((mv, joined)) = self.undo.pop() {
            let inverse = self.rules.apply(mv);
            self.redo.push((inverse, joined));
            any = true;
            if !joined {
                break;
            }
        }
        any
    }

    fn redo(&mut self) -> bool {
        let mut any = false;
        while let Some((mv, joined)) = self.redo.pop() {
            let inverse = self.rules.apply(mv);
            self.undo.push((inverse, joined));
            any = true;
            if !self.redo.last().is_some_and(|(_, joined)| *joined) {
                break;
            }
        }
        any
    }

    fn restart(&mut self) -> bool {
        let mut any = false;
        while self.undo() {
            any = true;
        }
        any
    }

    fn solve(&mut self) -> bool {
        if self.rules.solved() {
            return false;
        }
        self.in_stroke = false;
        self.push(self.rules.solve_move());
        true
    }

    fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn solved(&self) -> bool {
        self.rules.solved()
    }

    fn draw(&self, view: &View, theme: &Theme, canvas: &mut Canvas) {
        self.rules.draw(view, theme, canvas)
    }

    fn status(&self) -> String {
        self.rules.status()
    }

    fn tools(&self) -> Vec<Tool> {
        self.rules.tools()
    }

    fn tool(&self) -> usize {
        self.rules.tool()
    }

    fn set_tool(&mut self, tool: usize) {
        self.rules.set_tool(tool)
    }
}

/// The cell under a world coordinate, if it is on a `w`×`h` grid.
pub fn cell_at(x: f32, y: f32, w: usize, h: usize) -> Option<usize> {
    if x < 0.0 || y < 0.0 {
        return None;
    }
    let (cx, cy) = (x as usize, y as usize);
    (cx < w && cy < h).then_some(cy * w + cx)
}
