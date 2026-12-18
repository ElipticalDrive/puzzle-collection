//! The traits every puzzle implements, and the session wrapper that gives
//! each of them undo, redo, restart and solve.

use crate::{Canvas, ParamSpec, Params, Rng, Theme, Tiles, View};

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

impl<M> Act<M> {
    /// This, but if nothing happened and `changed` says the display did after
    /// all, a redraw.
    pub fn or_redraw(self, changed: bool) -> Act<M> {
        match self {
            Act::None if changed => Act::Redraw,
            act => act,
        }
    }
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
    /// The way from the current state to a solved one in ordinary moves, as
    /// few as can be found cheaply: each becomes an undo step of its own.
    /// `None`: there is only [`Rules::solve_move`]. It depends on nothing but
    /// the state, since saved games are replayed; a puzzle that has had it
    /// once keeps it. See [`cell_steps`] and [`pieces`].
    fn solve_steps(&self) -> Option<Vec<Self::Move>> {
        None
    }
    /// `true` before several moves are applied with nobody looking in
    /// between, `false` after them: what `apply` finds out by going over the
    /// whole board can wait until then.
    fn batch(&mut self, _on: bool) {}
    fn draw(&self, view: &View, theme: &Theme, canvas: &mut Canvas);
    /// One line for the status bar.
    fn status(&self) -> String;

    /// How long the motion of the last applied move takes, in milliseconds;
    /// 0 when there is none to show. Kinds that ever return more say so in
    /// [`Puzzle::animated`].
    fn anim_ms(&self) -> u32 {
        0
    }
    /// The board with the last applied move `t` of the way done, `t` in
    /// 0..=1. At 1 it must emit exactly what `draw` emits.
    fn draw_anim(&self, view: &View, theme: &Theme, canvas: &mut Canvas, _t: f32) {
        self.draw(view, theme, canvas)
    }

    /// For a board whose cells are tiles: the same board as `draw` shows, in
    /// a form that is quick to paint with very many cells in view. The client
    /// uses it while cells are small.
    fn tiles(&self) -> Option<&dyn Tiles> {
        None
    }

    fn tools(&self) -> Vec<Tool> {
        Vec::new()
    }
    fn tool(&self) -> usize {
        0
    }
    fn set_tool(&mut self, _tool: usize) {}

    /// The scale the board is drawn at, in pixels per unit, told before a
    /// press if it changed. An input must depend on nothing else outside the
    /// game: saved games are replayed (see [`crate::save`]).
    fn set_scale(&mut self, _scale: f32) {}
    /// For a game without edges: the rectangle (x0, y0, x1, y1) holding all
    /// there is to show, which the client fits and moves in instead of the
    /// board of [`Rules::size`]. `None`: the board has edges.
    fn extent(&self) -> Option<[f32; 4]> {
        None
    }
}

/// A playable game, with the puzzle's move type erased.
pub trait Game {
    fn size(&self) -> (f32, f32);
    /// See [`Rules::extent`].
    fn extent(&self) -> Option<[f32; 4]>;
    /// Returns true if the display changed.
    fn input(&mut self, input: &Input) -> bool;
    fn undo(&mut self) -> bool;
    fn redo(&mut self) -> bool;
    fn restart(&mut self) -> bool;
    /// To a solution, step by step where the puzzle knows how, else at once.
    fn solve(&mut self) -> bool {
        self.solve_by_steps() || self.solve_at_once()
    }
    /// Solve by [`Rules::solve_steps`], each step (above [`SOLVE_ENTRIES`] of
    /// them: each run of them) to be undone on its own. False if there are none.
    fn solve_by_steps(&mut self) -> bool;
    /// Solve by [`Rules::solve_move`]. False if already solved.
    fn solve_at_once(&mut self) -> bool;
    fn can_undo(&self) -> bool;
    fn can_redo(&self) -> bool;
    fn solved(&self) -> bool;
    fn draw(&self, view: &View, theme: &Theme, canvas: &mut Canvas);
    fn status(&self) -> String;
    /// How long the last change takes to show, in milliseconds; 0 for at once.
    fn anim_ms(&self) -> u32;
    /// Draw with the last change `t` of the way done (1: as `draw`).
    fn draw_anim(&self, view: &View, theme: &Theme, canvas: &mut Canvas, t: f32);
    /// See [`Rules::tiles`].
    fn tiles(&self) -> Option<&dyn Tiles>;
    /// Counts applied moves (wrapping): if it differs, the board changed.
    fn epoch(&self) -> u32;
    fn tools(&self) -> Vec<Tool>;
    fn tool(&self) -> usize;
    fn set_tool(&mut self, tool: usize);
    /// See [`Rules::set_scale`].
    fn set_scale(&mut self, scale: f32);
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
    /// Bring a value that depends on other parameters within its bound, so
    /// that [`crate::normalize`] shows what the player gets. Doing it twice
    /// must change nothing more. [`Puzzle::generate`] is seeded and called
    /// with the parameters as they were before this, and keeps the bound itself.
    fn adjust(&self, _params: &mut Params) {}
    /// Named parameter strings offered in the client's menu.
    fn presets(&self) -> &'static [(&'static str, &'static str)];
    /// Whether moves of this kind are animated (see [`Rules::anim_ms`]).
    fn animated(&self) -> bool {
        false
    }
    /// Create an instance. The result is self-contained: it carries
    /// everything `load` needs, including the solution.
    fn generate(&self, params: &Params, rng: &mut Rng) -> Result<Vec<u8>, String>;
    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String>;
}

/// The most undo entries one solve adds: with more steps than this, each
/// entry holds several. Never change it: the history of saved games is made
/// again when they are loaded.
pub const SOLVE_ENTRIES: usize = 1000;

/// [`Rules::solve_steps`] for a board of cells: a move for each cell whose
/// state is not the one wanted, `want(cell, state)`, in reading order.
pub fn cell_steps<T: Copy + PartialEq, M>(
    now: &[T],
    want: impl Fn(usize, T) -> T,
    set: impl Fn(usize, T) -> M,
) -> Option<Vec<M>> {
    let wrong = now.iter().enumerate().map(|(i, &s)| (i, s, want(i, s))).filter(|(_, s, to)| s != to);
    Some(wrong.map(|(i, _, to)| set(i, to)).collect())
}

/// What [`cell_steps`] wants of a cell that is `on` in the solution or not,
/// where notes of the player's are no mistakes: `off` only in place of `on`.
pub fn mark<T: PartialEq>(in_solution: bool, now: T, on: T, off: T) -> T {
    if in_solution {
        on
    } else if now == on {
        off
    } else {
        now
    }
}

/// [`Rules::solve_steps`] for a puzzle whose moves are lists of changes: each
/// change a move, or an even share of them when there are very many.
pub fn pieces<T: Clone>(changes: Vec<T>) -> Vec<Vec<T>> {
    let share = changes.len().div_ceil(SOLVE_ENTRIES).max(1);
    changes.chunks(share).map(<[T]>::to_vec).collect()
}

/// Undo history around a [`Rules`]. Moves made during one press-drag-release
/// are undone together.
pub struct Session<R: Rules> {
    rules: R,
    undo: Vec<(R::Move, bool)>,
    redo: Vec<(R::Move, bool)>,
    in_stroke: bool,
    stroke_moved: bool,
    /// Moves applied so far, wrapping.
    epoch: u32,
    /// The last change is shown at rest: it took several moves at once, or
    /// was a restart or a solve.
    at_rest: bool,
}

impl<R: Rules> Session<R> {
    pub fn new(rules: R) -> Self {
        Session {
            rules,
            undo: Vec::new(),
            redo: Vec::new(),
            in_stroke: false,
            stroke_moved: false,
            epoch: 0,
            at_rest: false,
        }
    }

    pub fn boxed(rules: R) -> Box<dyn Game> {
        Box::new(Session::new(rules))
    }

    fn apply(&mut self, mv: R::Move) -> R::Move {
        self.epoch = self.epoch.wrapping_add(1);
        self.at_rest = false;
        self.rules.apply(mv)
    }

    /// Note whether the change that began at epoch `before` took several moves.
    fn changed_since(&mut self, before: u32) -> bool {
        let moves = self.epoch.wrapping_sub(before);
        self.at_rest = if moves == 0 { self.at_rest } else { moves > 1 };
        moves > 0
    }

    fn push(&mut self, mv: R::Move) {
        let inverse = self.apply(mv);
        self.undo.push((inverse, self.in_stroke && self.stroke_moved));
        self.stroke_moved = true;
        self.redo.clear();
    }
}

impl<R: Rules> Game for Session<R> {
    fn size(&self) -> (f32, f32) {
        self.rules.size()
    }

    fn extent(&self) -> Option<[f32; 4]> {
        self.rules.extent()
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
        let before = self.epoch;
        let several = self.undo.last().is_some_and(|(_, joined)| *joined);
        if several {
            self.rules.batch(true);
        }
        while let Some((mv, joined)) = self.undo.pop() {
            let inverse = self.apply(mv);
            self.redo.push((inverse, joined));
            if !joined {
                break;
            }
        }
        if several {
            self.rules.batch(false);
        }
        self.changed_since(before)
    }

    fn redo(&mut self) -> bool {
        let before = self.epoch;
        let several = self.redo.len() > 1 && self.redo[self.redo.len() - 2].1;
        if several {
            self.rules.batch(true);
        }
        while let Some((mv, joined)) = self.redo.pop() {
            let inverse = self.apply(mv);
            self.undo.push((inverse, joined));
            if !self.redo.last().is_some_and(|(_, joined)| *joined) {
                break;
            }
        }
        if several {
            self.rules.batch(false);
        }
        self.changed_since(before)
    }

    fn restart(&mut self) -> bool {
        let before = self.epoch;
        self.rules.batch(true);
        while let Some((mv, joined)) = self.undo.pop() {
            let inverse = self.apply(mv);
            self.redo.push((inverse, joined));
        }
        self.rules.batch(false);
        // Even a single move taken back this way has no motion.
        let changed = self.changed_since(before);
        self.at_rest |= changed;
        changed
    }

    fn solve_by_steps(&mut self) -> bool {
        if self.rules.solved() {
            return false;
        }
        let Some(steps) = self.rules.solve_steps().filter(|steps| !steps.is_empty()) else { return false };
        let share = steps.len().div_ceil(SOLVE_ENTRIES);
        self.in_stroke = false;
        self.stroke_moved = true;
        self.redo.clear();
        self.undo.reserve(steps.len());
        self.rules.batch(true);
        for (i, mv) in steps.into_iter().enumerate() {
            let inverse = self.apply(mv);
            self.undo.push((inverse, i % share != 0));
        }
        self.rules.batch(false);
        self.at_rest = true;
        debug_assert!(self.rules.solved(), "the steps do not solve");
        true
    }

    fn solve_at_once(&mut self) -> bool {
        if self.rules.solved() {
            return false;
        }
        self.in_stroke = false;
        self.push(self.rules.solve_move());
        self.at_rest = true;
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

    fn anim_ms(&self) -> u32 {
        if self.at_rest { 0 } else { self.rules.anim_ms() }
    }

    fn draw_anim(&self, view: &View, theme: &Theme, canvas: &mut Canvas, t: f32) {
        if self.at_rest {
            self.rules.draw(view, theme, canvas)
        } else {
            self.rules.draw_anim(view, theme, canvas, t.clamp(0.0, 1.0))
        }
    }

    fn tiles(&self) -> Option<&dyn Tiles> {
        self.rules.tiles()
    }

    fn epoch(&self) -> u32 {
        self.epoch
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

    fn set_scale(&mut self, scale: f32) {
        self.rules.set_scale(scale)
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
