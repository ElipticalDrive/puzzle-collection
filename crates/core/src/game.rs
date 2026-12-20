//! The traits every puzzle implements, and the session wrapper that gives
//! each of them undo, redo, restart and solve.

use crate::history::{Entry, NONE, ROOT, Row, Tree};
use crate::mistakes::{self, Look, Mistake};
use crate::{Canvas, ParamSpec, Params, Rng, Solid, Theme, Tiles, View};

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
    /// What a player's move changes, in a few words ("r3c4 = 5"), asked before
    /// it is applied; the undo tree shows it. `None`: it is "Move 17".
    fn label(&self, _mv: &Self::Move) -> Option<String> {
        None
    }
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

    /// For a board that is the top of a body: that body, to be seen from all
    /// sides where the player asks for it.
    fn solid(&self) -> Option<&dyn Solid> {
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
    /// The pointer is at a point of the board with no button held, or has left
    /// it: to frame what is under it. Returns whether the display changed. It
    /// must change nothing else: it is in no save.
    fn hover(&mut self, _at: Option<(f32, f32)>) -> bool {
        false
    }
    /// The rectangle (x0, y0, x1, y1) on the board of what the keyboard cursor
    /// is on, while it is shown: the client moves the view to keep it in
    /// sight. `None`: there is no cursor to follow.
    fn cursor_rect(&self) -> Option<[f32; 4]> {
        None
    }

    /// Whether what is drawn in an error colour of the [`Theme`] at the box
    /// (x0, y0, x1, y1) marks a mistake of the player's. Asked while looking
    /// for mistakes (see [`crate::mistakes`]); not so where the colour means
    /// something else.
    fn is_mistake(&self, _at: [f32; 4]) -> bool {
        true
    }
    /// The other cells (unit squares of the board) that make the mistake
    /// marked in cell (x, y) one with it, where their marks do not touch: the
    /// digits it clashes with. It must answer alike for each of them; what is
    /// too large to list is held together by naming one cell for all. None for
    /// a cell that has no such mistake, or is off the grid.
    fn wrong_with(&self, _x: usize, _y: usize) -> Vec<(usize, usize)> {
        Vec::new()
    }
}

/// A playable game, with the puzzle's move type erased.
pub trait Game {
    fn size(&self) -> (f32, f32);
    /// See [`Rules::extent`].
    fn extent(&self) -> Option<[f32; 4]>;
    /// See [`Rules::hover`].
    fn hover(&mut self, at: Option<(f32, f32)>) -> bool;
    /// See [`Rules::cursor_rect`].
    fn cursor_rect(&self) -> Option<[f32; 4]>;
    /// The next mistake the board marks, after the one that begins `after` in
    /// a window, looking through at most `windows` (see [`crate::mistakes`]).
    fn mistake(&self, window: usize, after: Option<(f32, f32)>, windows: usize) -> Look;
    /// The mistake as it is marked now; `None` if it no longer is.
    fn still_mistake(&self, was: &Mistake) -> Option<Mistake>;
    /// Returns true if the display changed.
    fn input(&mut self, input: &Input) -> bool;
    fn undo(&mut self) -> bool;
    /// Along the branch last left, if there are several.
    fn redo(&mut self) -> bool;
    /// To the start; everything can be redone.
    fn restart(&mut self) -> bool;
    /// To a node of the undo tree. False if it is the current one, or none.
    fn go_to(&mut self, node: u32) -> bool;
    /// The undo tree, as it is drawn.
    fn history(&self) -> Vec<Row>;
    /// What a node of the undo tree changed; empty if there is no such node.
    fn node_label(&self, node: u32) -> String;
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
    /// See [`Rules::solid`].
    fn solid(&self) -> Option<&dyn Solid>;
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
    /// The parameters as the board in `desc` really has them, where its
    /// generator could not keep to `params` (which are [`Puzzle::adjust`]ed).
    /// Only shown: addresses, seeds and saves keep what was asked.
    fn actual(&self, _desc: &[u8], params: &Params) -> Params {
        params.clone()
    }
    /// Named parameter strings offered in the client's menu.
    fn presets(&self) -> &'static [(&'static str, &'static str)];
    /// Whether moves of this kind are animated (see [`Rules::anim_ms`]).
    fn animated(&self) -> bool {
        false
    }
    /// Whether a drag with the right button, or its release elsewhere, does
    /// more than a right click. Then a long press by touch holds the right
    /// button until the finger lifts; otherwise it is a right click at once.
    fn right_drags(&self) -> bool {
        false
    }
    /// Whether the board marks mistakes, so that there is something to find
    /// for the client's Mistake button.
    fn marks_mistakes(&self) -> bool {
        true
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

/// Undo history around a [`Rules`]: a tree, since a move made after an undo
/// begins a branch beside what was undone. Moves made during one
/// press-drag-release are undone together.
pub struct Session<R: Rules> {
    rules: R,
    tree: Tree,
    /// By node: the moves that take it back, the last first to be applied; or,
    /// if it is not on the way to where the game is, those that do it again.
    moves: Vec<Vec<R::Move>>,
    in_stroke: bool,
    stroke_moved: bool,
    /// Moves applied so far, wrapping.
    epoch: u32,
    /// The last change is shown at rest: it took several moves at once, or
    /// was a restart, a solve or a step to a chosen node.
    at_rest: bool,
}

impl<R: Rules> Session<R> {
    pub fn new(rules: R) -> Self {
        Session {
            rules,
            tree: Tree::default(),
            moves: vec![Vec::new()],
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

    /// Make a player's move. It belongs to the node of its stroke, unless that
    /// has been undone since.
    fn push(&mut self, mv: R::Move) {
        let joined = self.in_stroke && self.stroke_moved;
        let head = self.tree.head();
        if joined && head != ROOT && self.tree.next(head) == NONE {
            let inverse = self.apply(mv);
            self.moves[head as usize].push(inverse);
            self.tree.grow();
        } else {
            let label = self.rules.label(&mv).map(String::into_boxed_str);
            let inverse = self.apply(mv);
            self.add(Entry::Move(label), joined, vec![inverse]);
        }
        self.stroke_moved = true;
        self.trim();
    }

    /// A node for what has just been done, with what takes it back.
    fn add(&mut self, entry: Entry, joined: bool, inverses: Vec<R::Move>) {
        let n = self.tree.add(entry, joined, inverses.len()) as usize;
        if n == self.moves.len() {
            self.moves.push(inverses);
        } else {
            self.moves[n] = inverses;
        }
    }

    fn trim(&mut self) {
        for n in self.tree.trim() {
            self.moves[n as usize] = Vec::new();
        }
    }

    /// Do a node's moves, and keep what takes them back.
    fn turn(&mut self, n: u32) {
        let mut moves = std::mem::take(&mut self.moves[n as usize]);
        let mut back = Vec::with_capacity(moves.len());
        while let Some(mv) = moves.pop() {
            back.push(self.apply(mv));
        }
        self.moves[n as usize] = back;
    }

    fn step_up(&mut self) {
        self.turn(self.tree.head());
        self.tree.up();
    }

    fn step_down(&mut self, n: u32) {
        self.turn(n);
        self.tree.down(n);
    }

    /// To a node that there is, at rest. False if the game is there.
    fn travel(&mut self, to: u32) -> bool {
        let before = self.epoch;
        let (up, down) = self.tree.way(to);
        self.rules.batch(true);
        for _ in 0..up {
            self.step_up();
        }
        for n in down.into_iter().rev() {
            self.step_down(n);
        }
        self.rules.batch(false);
        // Even a single move done this way has no motion.
        let changed = self.changed_since(before);
        self.at_rest |= changed;
        changed
    }
}

impl<R: Rules> Game for Session<R> {
    fn size(&self) -> (f32, f32) {
        self.rules.size()
    }

    fn extent(&self) -> Option<[f32; 4]> {
        self.rules.extent()
    }

    fn hover(&mut self, at: Option<(f32, f32)>) -> bool {
        self.rules.hover(at)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.rules.cursor_rect()
    }

    fn mistake(&self, window: usize, after: Option<(f32, f32)>, windows: usize) -> Look {
        mistakes::next(&self.rules, window, after, windows)
    }

    fn still_mistake(&self, was: &Mistake) -> Option<Mistake> {
        mistakes::still(&self.rules, was)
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
        let head = self.tree.head();
        let several = self.moves[head as usize].len() > 1 || self.tree.joined(head);
        if several {
            self.rules.batch(true);
        }
        while self.tree.head() != ROOT {
            let joined = self.tree.joined(self.tree.head());
            self.step_up();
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
        let mut next = self.tree.next(self.tree.head());
        if next == NONE {
            return false;
        }
        let goes_on = |tree: &Tree, n: u32| n != NONE && tree.joined(n);
        let several = self.moves[next as usize].len() > 1 || goes_on(&self.tree, self.tree.next(next));
        if several {
            self.rules.batch(true);
        }
        loop {
            self.step_down(next);
            next = self.tree.next(next);
            if !goes_on(&self.tree, next) {
                break;
            }
        }
        if several {
            self.rules.batch(false);
        }
        self.changed_since(before)
    }

    fn restart(&mut self) -> bool {
        self.travel(ROOT)
    }

    fn go_to(&mut self, node: u32) -> bool {
        let changed = self.tree.has(node) && self.travel(node);
        // What a drag still under way does next is not part of the node.
        self.stroke_moved &= !changed;
        changed
    }

    fn history(&self) -> Vec<Row> {
        self.tree.rows()
    }

    fn node_label(&self, node: u32) -> String {
        if self.tree.has(node) { self.tree.label(node) } else { String::new() }
    }

    fn solve_by_steps(&mut self) -> bool {
        if self.rules.solved() {
            return false;
        }
        let Some(steps) = self.rules.solve_steps().filter(|steps| !steps.is_empty()) else { return false };
        let share = steps.len().div_ceil(SOLVE_ENTRIES);
        let entries = steps.len().div_ceil(share) as u32;
        self.in_stroke = false;
        self.stroke_moved = true;
        self.rules.batch(true);
        let mut steps = steps.into_iter();
        for i in 1..=entries {
            let inverses = steps.by_ref().take(share).map(|mv| self.apply(mv)).collect();
            self.add(Entry::Solve(i, entries), false, inverses);
        }
        self.rules.batch(false);
        self.trim();
        self.at_rest = true;
        debug_assert!(self.rules.solved(), "the steps do not solve");
        true
    }

    fn solve_at_once(&mut self) -> bool {
        if self.rules.solved() {
            return false;
        }
        self.in_stroke = false;
        self.stroke_moved = true;
        let inverse = self.apply(self.rules.solve_move());
        self.add(Entry::Solve(1, 1), false, vec![inverse]);
        self.trim();
        self.at_rest = true;
        true
    }

    fn can_undo(&self) -> bool {
        self.tree.head() != ROOT
    }

    fn can_redo(&self) -> bool {
        self.tree.next(self.tree.head()) != NONE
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

    fn solid(&self) -> Option<&dyn Solid> {
        self.rules.solid()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Play, Saved, generate};

    /// A sum that keys are added to; 1000 solves it, in steps of 1. Moving the
    /// pointer adds too.
    struct Sum(u32);

    impl Rules for Sum {
        type Move = u32;

        fn size(&self) -> (f32, f32) {
            (1.0, 1.0)
        }
        fn input(&mut self, input: &Input) -> Act<u32> {
            match *input {
                Input::Key(k) => Act::Move(k),
                Input::Drag { x, .. } => Act::Move(x as u32),
                _ => Act::None,
            }
        }
        fn apply(&mut self, mv: u32) -> u32 {
            self.0 = self.0.wrapping_add(mv);
            mv.wrapping_neg()
        }
        fn solved(&self) -> bool {
            self.0 == 1000
        }
        fn solve_move(&self) -> u32 {
            1000u32.wrapping_sub(self.0)
        }
        fn solve_steps(&self) -> Option<Vec<u32>> {
            (self.0 < 1000).then(|| vec![1; 1000 - self.0 as usize])
        }
        fn draw(&self, _: &View, _: &Theme, _: &mut Canvas) {}
        fn status(&self) -> String {
            self.0.to_string()
        }
    }

    fn sum() -> Session<Sum> {
        Session::new(Sum(0))
    }

    fn add(game: &mut dyn Game, k: u32) -> u32 {
        game.input(&Input::Key(k));
        head(game)
    }

    fn head(game: &dyn Game) -> u32 {
        game.history().iter().find(|r| r.flags & Row::HEAD != 0).unwrap().node
    }

    fn nodes(game: &dyn Game) -> Vec<u32> {
        let mut nodes: Vec<u32> = game.history().iter().map(|r| r.node).collect();
        nodes.sort_unstable();
        nodes
    }

    #[test]
    fn a_move_after_an_undo_begins_a_branch() {
        let mut g = sum();
        let one = add(&mut g, 1);
        let three = add(&mut g, 2);
        assert!(g.undo() && g.status() == "1");
        let five = add(&mut g, 4);
        assert!(g.status() == "5" && !g.can_redo());
        assert_eq!(nodes(&g).len(), 4);
        assert!(g.go_to(three) && g.status() == "3" && g.anim_ms() == 0);
        assert!(!g.go_to(three) && !g.go_to(99), "nowhere to go");
        assert!(g.go_to(five) && g.status() == "5");
        assert!(g.go_to(one) && g.status() == "1");
        assert!(g.go_to(ROOT) && g.status() == "0" && !g.can_undo());
        assert_eq!(
            (g.node_label(ROOT), g.node_label(five), g.node_label(99)),
            ("Start".into(), "Move 2".into(), "".into())
        );
    }

    #[test]
    fn redo_follows_the_branch_last_left() {
        let mut g = sum();
        let one = add(&mut g, 1);
        let mut ends = Vec::new();
        for k in [10, 20, 30] {
            g.go_to(one);
            add(&mut g, k);
            ends.push(add(&mut g, 100));
        }
        for (end, sum) in [(0, "111"), (2, "131"), (1, "121"), (0, "111")] {
            assert!(g.go_to(ends[end]));
            assert!(g.undo() && g.undo() && g.status() == "1");
            assert!(g.redo() && g.redo() && g.status() == sum && !g.can_redo());
            assert!(g.restart() && g.redo() && g.redo() && g.redo() && g.status() == sum);
            // Left from its middle, by the start: the same branch, to its end.
            assert!(g.undo() && g.go_to(ROOT) && g.redo() && g.redo() && g.redo() && g.status() == sum);
        }
    }

    #[test]
    fn a_drag_is_one_node_and_a_solve_names_its_steps() {
        let (x, y, button) = (3.0, 0.0, Button::Left);
        let mut g = sum();
        g.input(&Input::Down { x, y, button });
        for _ in 0..5 {
            g.input(&Input::Drag { x, y, button });
        }
        assert!(nodes(&g).len() == 2 && g.status() == "15");
        // Gone elsewhere amid the drag: what it does then is a node of its own.
        assert!(g.go_to(ROOT) && g.input(&Input::Drag { x, y, button }) && g.status() == "3");
        g.input(&Input::Up { x, y, button });
        assert!(nodes(&g).len() == 3 && g.undo() && g.status() == "0");
        add(&mut g, 998);
        assert!(g.solve());
        assert_eq!(g.node_label(head(&g)), "Solve, 2 of 2");
        assert!(g.undo() && g.status() == "999");
        assert_eq!(g.node_label(head(&g)), "Solve, 1 of 2");
    }

    /// Undo as it was before there was a tree.
    #[derive(Default)]
    struct Stacks {
        sum: u32,
        undo: Vec<(u32, bool)>,
        redo: Vec<(u32, bool)>,
        epoch: u32,
    }

    impl Stacks {
        fn push(&mut self, mv: u32, joined: bool) {
            self.sum = self.sum.wrapping_add(mv);
            self.epoch += 1;
            self.undo.push((mv, joined));
            self.redo.clear();
        }
        fn undo(&mut self) {
            while let Some((mv, joined)) = self.undo.pop() {
                self.sum = self.sum.wrapping_sub(mv);
                self.epoch += 1;
                self.redo.push((mv, joined));
                if !joined {
                    break;
                }
            }
        }
        fn redo(&mut self) {
            while let Some((mv, joined)) = self.redo.pop() {
                self.sum = self.sum.wrapping_add(mv);
                self.epoch += 1;
                self.undo.push((mv, joined));
                if !self.redo.last().is_some_and(|r| r.1) {
                    break;
                }
            }
        }
    }

    /// Whoever never goes to a node finds undo and redo as they were, also when
    /// they are pressed amid a drag, and also when the tree is cut short.
    #[test]
    fn undo_and_redo_are_what_they_were_without_a_tree() {
        for (seed, cap) in (0..60).map(|seed| (seed, if seed % 2 == 0 { 1 << 20 } else { 12 })) {
            let (mut g, mut old, mut rng) = (sum(), Stacks::default(), Rng::new(seed));
            g.tree = Tree::new(cap, cap);
            let (mut down, mut moved) = (false, false);
            for _ in 0..1500 {
                let (x, y, button) = (rng.below(9) as f32, 0.0, Button::Left);
                match rng.below(12) {
                    0 | 1 => {
                        g.undo();
                        old.undo();
                    }
                    2 | 3 => {
                        g.redo();
                        old.redo();
                    }
                    4 if rng.below(4) == 0 => {
                        g.restart();
                        while !old.undo.is_empty() {
                            old.undo();
                        }
                    }
                    5 => {
                        g.input(&Input::Down { x, y, button });
                        (down, moved) = (true, false);
                    }
                    6 => {
                        g.input(&Input::Up { x, y, button });
                        down = false;
                    }
                    7..=9 => {
                        g.input(&Input::Drag { x, y, button });
                        old.push(x as u32, down && moved);
                        moved = true;
                    }
                    _ => {
                        g.input(&Input::Key(7));
                        old.push(7, down && moved);
                        moved = true;
                    }
                }
                let now = (g.status(), g.epoch(), g.can_undo(), g.can_redo());
                assert_eq!(now, (old.sum.to_string(), old.epoch, !old.undo.is_empty(), !old.redo.is_empty()));
            }
        }
    }

    #[test]
    fn the_cap_drops_the_oldest_leaves_and_never_the_path() {
        let mut g = sum();
        g.tree = Tree::new(16, 1 << 20);
        let trunk: Vec<u32> = (0..3).map(|_| add(&mut g, 1)).collect();
        // Branches of two nodes at the end of the trunk: 3, 5, ..., 15 after the start.
        let mut branches = Vec::new();
        for k in 0..6 {
            g.go_to(trunk[2]);
            branches.push([add(&mut g, 10 + k), add(&mut g, 100)]);
        }
        assert_eq!(nodes(&g).len(), 16);
        // One too many: down to 14, so the oldest branch and the leaf of the next go.
        g.go_to(trunk[0]);
        let new = add(&mut g, 7);
        let left = nodes(&g);
        assert_eq!(left.len(), 14);
        assert!(trunk.iter().chain(&branches[2]).chain([&branches[1][0], &new, &ROOT]).all(|n| left.contains(n)));
        assert!(!g.go_to(99));
        assert!(g.go_to(branches[1][0]) && g.status() == "14" && !g.can_redo());

        // A line longer than the cap stays whole, and all else goes.
        for _ in 0..100 {
            add(&mut g, 1);
        }
        assert!(nodes(&g).len() == 105 && g.status() == "114");
        assert!(g.restart() && g.status() == "0");
        assert_eq!((std::iter::from_fn(|| g.redo().then_some(())).count(), g.status()), (104, "114".into()));

        // The moves in the nodes count too: here each branch holds many.
        let mut g = sum();
        g.tree = Tree::new(1000, 1600);
        for _ in 0..5 {
            assert!(g.solve_by_steps() && g.restart());
        }
        assert!((1001..=1601).contains(&nodes(&g).len()), "{} nodes", nodes(&g).len());
        assert!(g.redo() && g.status() == "1");
    }

    /// The rows are the tree: lanes lead back to the parents.
    #[test]
    fn rows_show_the_tree() {
        let mut g = sum();
        let a = add(&mut g, 1);
        let b = add(&mut g, 1);
        let c = add(&mut g, 1);
        g.go_to(a);
        let d = add(&mut g, 2);
        g.go_to(a);
        let e = add(&mut g, 3);
        let row = |node, lane, passing, flags| Row { node, lane, passing, flags };
        let (head, path, forked, parent) = (Row::HEAD, Row::PATH, Row::FORKED, Row::PARENT);
        let want = [
            row(ROOT, 0, 0, path | parent),
            row(a, 0, 0, path | parent),
            row(d, 1, 1, forked),
            row(e, 1, 0, forked | path | head),
            row(b, 0, 0, parent),
            row(c, 0, 0, 0),
        ];
        assert_eq!(g.history(), want);

        // Large and ragged: every node once, few lanes, and one line on the path in each row.
        let mut rng = Rng::new(1);
        for _ in 0..20_000 {
            let to = rng.below(g.moves.len()) as u32;
            if rng.below(3) == 0 {
                g.go_to(to);
            }
            add(&mut g, 1);
        }
        let rows = g.history();
        assert_eq!(nodes(&g), (0..20_006).collect::<Vec<u32>>());
        assert!(rows.iter().all(|r| r.lane < 15 && r.passing >> r.lane == 0));
        let mut above: Vec<u32> = Vec::new();
        for r in &rows {
            let from = if r.flags & Row::FORKED != 0 { r.lane.wrapping_sub(1) } else { r.lane };
            let parent = above.get(from as usize).copied().unwrap_or(NONE);
            assert_eq!(parent, g.tree.parent(r.node));
            above.truncate(r.lane as usize);
            above.push(r.node);
        }
        let end = rows.iter().position(|r| r.flags & Row::HEAD != 0).unwrap();
        for (i, r) in rows.iter().enumerate() {
            let lines = r.passing.count_ones() + (r.flags & Row::PATH != 0) as u32;
            assert_eq!(lines, (i <= end) as u32, "row {i} of {end}");
        }
    }

    fn look(game: &dyn Game) -> (Vec<u32>, Vec<u8>, String, bool) {
        let (w, h) = game.size();
        let mut canvas = Canvas::default();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 40.0 }, &Theme::LIGHT, &mut canvas);
        (canvas.cmds.iter().map(|c| c.to_bits()).collect(), canvas.text, game.status(), game.solved())
    }

    /// Every node of a tree grown at random is the position that playing its
    /// moves straight gives, and the same in the game resumed from its save.
    #[test]
    fn every_node_is_the_position_that_was_there() {
        for (id, params) in [("sudoku", ""), ("sliding", "w=4,h=4"), ("pipes", "w=6,h=5"), ("map", "w=10,h=8,n=12")] {
            let desc = generate(id, params, "tree").unwrap();
            let start = || Play::new(id, params, "tree", &desc).unwrap();
            let mut play = start();
            let (w, h) = play.game().size();
            let click = |play: &mut Play, x, y| {
                let button = Button::Left;
                // The last click, on whatever branch, can have picked up another.
                play.set_tool(2);
                play.input(&Input::Down { x, y, button });
                play.input(&Input::Up { x, y, button });
            };
            let mut rng = Rng::new(8);
            // By node: the clicks from the start to it.
            let mut clicks = std::collections::BTreeMap::from([(ROOT, Vec::new())]);
            for _ in 0..400 {
                let known: Vec<u32> = clicks.keys().copied().collect();
                match rng.below(5) {
                    0 => _ = play.command(Command::Undo),
                    1 => _ = play.go_to(known[rng.below(known.len())]),
                    _ => {
                        let mut way = clicks[&head(play.game())].clone();
                        way.push((rng.below(1000) as f32 / 1000.0 * w, rng.below(1000) as f32 / 1000.0 * h));
                        let &(x, y) = way.last().unwrap();
                        click(&mut play, x, y);
                        clicks.entry(head(play.game())).or_insert(way);
                    }
                }
            }
            assert!(clicks.len() > 40, "{id}: {} nodes", clicks.len());
            assert!(play.game().history().iter().any(|r| r.lane > 1), "{id}: no branches");
            let mut back = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
            assert_eq!(back.save(), play.save(), "{id}");
            assert_eq!(back.game().history(), play.game().history(), "{id}");
            assert!(look(back.game()) == look(play.game()), "{id}: resumed");
            for (&node, way) in &clicks {
                let mut straight = start();
                for &(x, y) in way {
                    click(&mut straight, x, y);
                }
                straight.set_tool(2);
                let here = look(straight.game());
                for play in [&mut play, &mut back] {
                    play.go_to(node);
                    play.set_tool(2);
                    assert!(look(play.game()) == here, "{id}: another position at node {node}");
                }
                assert_eq!(back.game().node_label(node), play.game().node_label(node), "{id}");
            }
        }
    }

    #[test]
    fn a_puzzle_can_say_what_a_move_changes() {
        let desc = generate("lights", "w=5,h=5", "label").unwrap();
        let mut play = Play::new("lights", "w=5,h=5", "label", &desc).unwrap();
        play.input(&Input::Down { x: 3.5, y: 1.5, button: Button::Left });
        assert_eq!(play.game().node_label(head(play.game())), "r2c4 pressed");
    }

    /// What the tree costs. Run with `--release -- --ignored --nocapture a_long_history`.
    #[test]
    #[ignore = "a measurement"]
    fn a_long_history() {
        let mut g = sum();
        let mut rng = Rng::new(1);
        let mut longest = 0.0f64;
        let n = 300_000;
        let start = std::time::Instant::now();
        for _ in 0..n {
            let from = std::time::Instant::now();
            if rng.below(4) == 0 {
                for _ in 0..rng.below(6) {
                    g.undo();
                }
            }
            g.input(&Input::Key(1));
            longest = longest.max(from.elapsed().as_secs_f64() * 1e3);
        }
        let mean = start.elapsed().as_secs_f64() * 1e9 / n as f64;
        let start = std::time::Instant::now();
        let rows = g.history().len();
        let layout = start.elapsed().as_secs_f64() * 1e3;
        println!("{n} moves, {mean:.0} ns each, at most {longest:.1} ms; {rows} rows in {layout:.1} ms");
    }
}
