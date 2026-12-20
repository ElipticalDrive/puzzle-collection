//! Progress: a game together with a journal of what its player did, and the
//! byte string that journal is saved as.
//!
//! The engine is deterministic, so a game is its puzzle plus every input it
//! was given, in order. [`Play`] passes inputs on to the game and writes each
//! into the journal; loading a save plays the journal into a fresh game, which
//! brings back the board, the undo tree and the chosen tool for
//! every kind of puzzle alike. Cost: linear in what the player did.
//!
//! ```text
//! version u8 · checksum u32 of all that follows
//! id, params, seed (each: length var, UTF-8) · mark u32 (names the puzzle: these three and its description)
//! solved u8 · moves applied var · journal, to the end
//! ```
//!
//! Integers are little-endian, `var` is LEB128. The journal is a run of:
//!
//! ```text
//! 1xxxxxxx dy       pointer dragged by x - 64, dy steps
//! 0..=3             undo, redo, restart, solve in one move
//! 4 tool, 7 key     a tool chosen, a key the game took (var)
//! 5 key             before 7: any key, also one the game had no use for
//! 6 f32             the scale the board is drawn at, when a press finds it changed
//! 8 + b dx dy       button b pressed
//! 12 + b dx dy      dragged, when the short form cannot say it
//! 16 + b dx dy      released
//! 20 + b            released where the pointer last was
//! 24                solve step by step
//! 25 node           gone to a node of the undo tree (var)
//! ```
//!
//! `dx` and `dy` are zigzag `var`s: steps from the pointer's last position.

use crate::{Button, Game, Input, Params, Reader, Spot, Turn, Typed, Writer, find, load};

/// The first byte of a save. Raise it when the layout changes.
pub const VERSION: u8 = 1;

/// Pointer positions are kept in steps of 1/64 unit, rounded down so that a
/// point never leaves its cell. The game is given the rounded position too:
/// what is played and what is replayed are the same.
const STEPS: f32 = 64.0;
/// Positions are held within this many steps, far outside any board.
const FAR: i64 = 1 << 30;

const TOOL: u8 = 4;
const OLD_KEY: u8 = 5;
const KEY: u8 = 7;
const SCALE: u8 = 6;

/// The puzzles that took keys when [`OLD_KEY`] was written. What the others
/// ignored then must not act now that they take keys too. Never add to this.
const TOOK_OLD_KEYS: [&str; 26] = [
    "aquarium",
    "battleships",
    "boxpusher",
    "calcudoku",
    "codebreaker",
    "cube",
    "fillomino",
    "flood",
    "futoshiki",
    "gems",
    "grouptable",
    "hanoi",
    "haunted",
    "kakuro",
    "killer",
    "knightstour",
    "map",
    "numberpath",
    "raydeduction",
    "ripple",
    "skyscrapers",
    "slidepipes",
    "sliding",
    "sudoku",
    "suguru",
    "thermometers",
];

/// The puzzles whose pointer input once did something else: Map Coloring's drags
/// changed the game while held and now do so at release, Planar Untangle's
/// presses took a point from less far, Masyu's clicks drew a line and its strokes
/// could cross themselves. A journal of the new kind says so with
/// the key [`NEW_DRAGS`], written before the first press; up to there a journal
/// is replayed as the old puzzle played it, which the game is told with [`OLD_DRAGS`] (not written).
/// No page sends either: they are no characters.
const RELEASE_DRAGS: [&str; 3] = ["map", "masyu", "untangle"];
pub(crate) const NEW_DRAGS: u32 = 0x11_0000;
pub(crate) const OLD_DRAGS: u32 = 0x11_0001;
/// The same for Masyu's strokes, which since go round by the next row when the pointer
/// dips towards it: a key of its own, after [`NEW_DRAGS`], as journals with that one
/// alone were written before.
pub(crate) const NEW_BUMPS: u32 = 0x11_0002;
/// The same for Map Coloring's left drags, which since colour only the region they are
/// released on: a key of its own, after [`NEW_DRAGS`], as journals with that one alone
/// colour every region passed.
pub(crate) const NEW_TARGET: u32 = 0x11_0003;

/// A point that is off every board.
const OFF: (f32, f32) = (-1.0, -1.0);

const DOWN: u8 = 8;
const DRAG: u8 = 12;
const UP: u8 = 16;
const UP_HERE: u8 = 20;
const SOLVE: u8 = 24;
const GO: u8 = 25;
const SHORT_DRAG: u8 = 0x80;

/// A player's command that is not an input to the puzzle itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Undo,
    Redo,
    Restart,
    /// Solve in one move, as every solve was before there were steps.
    SolveAtOnce,
    /// Solve step by step if the puzzle can, else as `SolveAtOnce`.
    Solve,
}

const COMMANDS: [Command; 4] = [Command::Undo, Command::Redo, Command::Restart, Command::SolveAtOnce];
const BUTTONS: [Button; 3] = [Button::Left, Button::Right, Button::Middle];

/// FNV-1a. Guards against accidents, not against forgery.
fn hash(parts: &[&[u8]]) -> u32 {
    parts.iter().copied().flatten().fold(0x811C_9DC5, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

fn steps(x: f32) -> i64 {
    ((x * STEPS).floor() as i64).clamp(-FAR, FAR)
}

/// A game being played, and the journal of how.
pub struct Play {
    game: Box<dyn Game>,
    id: String,
    params: String,
    seed: String,
    mark: u32,
    journal: Writer,
    /// The pointer, in steps, and whether it was dragged there.
    at: (i64, i64),
    dragged: bool,
    /// The button held down.
    held: Option<Button>,
    /// The scale the board is drawn at, and the last one in the journal.
    scale: f32,
    noted_scale: f32,
    /// The inputs come from a journal, not from the player.
    replaying: bool,
    /// What a press on the board's body holds (see [`Play::solid_pointer`]).
    grip: Option<Spot>,
}

impl Play {
    /// Start the puzzle `id`/`params`/`seed`, of which `desc` is the description.
    pub fn new(id: &str, params: &str, seed: &str, desc: &[u8]) -> Result<Play, String> {
        let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
        // Not [`crate::normalize`]: a save keeps the parameters its board was
        // made from, before `Puzzle::adjust`, which the mark depends on.
        let parsed = Params::parse(puzzle.params(), params)?;
        let (params, stable) = (parsed.kept(), parsed.stable());
        let game = load(id, desc)?;
        let mark = hash(&[id.as_bytes(), b"/", stable.as_bytes(), b"/", seed.as_bytes(), b"/", desc]);
        Ok(Play {
            game,
            id: id.into(),
            params,
            seed: seed.into(),
            mark,
            journal: Writer::new(),
            at: (0, 0),
            dragged: false,
            held: None,
            scale: 0.0,
            noted_scale: 0.0,
            replaying: false,
            grip: None,
        })
    }

    /// The game, to look at. Changes go through `Play`.
    pub fn game(&self) -> &dyn Game {
        &*self.game
    }

    /// See [`crate::Rules::hover`].
    pub fn hover(&mut self, at: Option<(f32, f32)>) -> bool {
        self.game.hover(at)
    }

    /// The pointer (0 down, 1 dragged, 2 up) on the body of a board that has
    /// one, turned so, at a point of the screen's plane: played and journalled
    /// as the press on the flat board that does the same. Within the part it
    /// went down on the pointer has not moved, and beside the body it is off
    /// the board. Returns true if the display changed.
    pub fn solid_pointer(&mut self, turn: &Turn, kind: u32, button: Button, x: f32, y: f32) -> bool {
        let Some(solid) = self.game.solid() else { return false };
        let mut spot = solid.hit(turn, x, y, kind == 0);
        if kind == 0 {
            self.grip = spot;
        } else if self.grip.is_some_and(|g| spot.is_some_and(|s| s.part == g.part)) {
            spot = self.grip;
        }
        let (x, y) = spot.map_or(OFF, |s| (s.x, s.y));
        self.input(&match kind {
            0 => Input::Down { x, y, button },
            1 => Input::Drag { x, y, button },
            _ => Input::Up { x, y, button },
        })
    }

    /// [`Play::hover`] at a point of the screen's plane, on the body.
    pub fn solid_hover(&mut self, turn: &Turn, at: Option<(f32, f32)>) -> bool {
        let spot = at.zip(self.game.solid()).and_then(|((x, y), solid)| solid.hit(turn, x, y, false));
        self.game.hover(spot.map(|s| (s.x, s.y)))
    }

    /// A key, on the side of the body that is in front.
    pub fn solid_key(&mut self, turn: &Turn, code: u32) -> bool {
        let Some(solid) = self.game.solid() else { return false };
        match solid.typed(turn, code) {
            Typed::Key(code) => self.input(&Input::Key(code)),
            Typed::Seen(changed) => changed,
            Typed::Click(x, y, button) => {
                let down = self.input(&Input::Down { x, y, button });
                self.input(&Input::Up { x, y, button }) | down
            }
        }
    }

    /// Grows with everything the player does.
    pub fn journal_len(&self) -> usize {
        self.journal.0.len()
    }

    /// Write `op` and the way from the last position to `to`.
    fn note(&mut self, op: u8, button: Button, to: (i64, i64)) {
        let (dx, dy) = (to.0 - self.at.0, to.1 - self.at.1);
        self.at = to;
        self.journal.u8(op + button as u8);
        self.journal.var(zigzag(dx));
        self.journal.var(zigzag(dy));
    }

    /// From here on play as before the change [`RELEASE_DRAGS`] tells of, and leave no
    /// mark of the new kind.
    #[cfg(test)]
    pub(crate) fn as_before_release_drags(&mut self) {
        self.replaying = true;
        self.game.input(&Input::Key(OLD_DRAGS));
    }

    /// Returns true if the display changed.
    pub fn input(&mut self, input: &Input) -> bool {
        if matches!(input, Input::Down { .. }) && !self.replaying && RELEASE_DRAGS.contains(&self.id.as_str()) {
            // The game takes it once; only then is it written.
            self.input(&Input::Key(NEW_DRAGS));
            if self.id == "masyu" {
                self.input(&Input::Key(NEW_BUMPS));
            }
            if self.id == "map" {
                self.input(&Input::Key(NEW_TARGET));
            }
        }
        let exact = match *input {
            Input::Key(code) => {
                // A key the puzzle has no use for is not written down, so that
                // it may get one later without changing what was played.
                let changed = self.game.input(input);
                if changed {
                    self.journal.u8(KEY);
                    self.journal.var(code as u64);
                }
                return changed;
            }
            Input::Down { x, y, button } => {
                if self.scale.to_bits() != self.noted_scale.to_bits() {
                    self.noted_scale = self.scale;
                    self.journal.u8(SCALE);
                    self.journal.bytes(&self.scale.to_le_bytes());
                }
                self.note(DOWN, button, (steps(x), steps(y)));
                self.held = Some(button);
                self.dragged = false;
                let (x, y) = self.point();
                Input::Down { x, y, button }
            }
            Input::Drag { x, y, button } => {
                let to = (steps(x), steps(y));
                if self.dragged && to == self.at {
                    // Within a step of the last one: neither game nor journal is told.
                    return false;
                }
                let (dx, dy) = (to.0 - self.at.0, to.1 - self.at.1);
                if self.held == Some(button) && (-64..64).contains(&dx) {
                    self.at = to;
                    self.journal.u8(SHORT_DRAG | (dx + 64) as u8);
                    self.journal.var(zigzag(dy));
                } else {
                    self.note(DRAG, button, to);
                }
                self.dragged = true;
                let (x, y) = self.point();
                Input::Drag { x, y, button }
            }
            Input::Up { x, y, button } => {
                let to = (steps(x), steps(y));
                if to == self.at {
                    self.journal.u8(UP_HERE + button as u8);
                } else {
                    self.note(UP, button, to);
                }
                self.held = None;
                self.dragged = false;
                let (x, y) = self.point();
                Input::Up { x, y, button }
            }
        };
        self.game.input(&exact)
    }

    /// The pointer in world units.
    fn point(&self) -> (f32, f32) {
        (self.at.0 as f32 / STEPS, self.at.1 as f32 / STEPS)
    }

    /// Returns true if anything changed; if not, the journal is not told.
    pub fn command(&mut self, command: Command) -> bool {
        let changed = match command {
            Command::Undo => self.game.undo(),
            Command::Redo => self.game.redo(),
            Command::Restart => self.game.restart(),
            Command::SolveAtOnce => self.game.solve_at_once(),
            Command::Solve => {
                if self.game.solve_by_steps() {
                    self.journal.u8(SOLVE);
                    return true;
                }
                // Written as what it was, so that it stays so if the puzzle learns steps.
                return self.command(Command::SolveAtOnce);
            }
        };
        if changed {
            self.journal.u8(command as u8);
        }
        changed
    }

    /// Go to a node of the undo tree. The numbers of the nodes follow from what
    /// was done, so a replay has the same. Returns true if anything changed.
    pub fn go_to(&mut self, node: u32) -> bool {
        let changed = self.game.go_to(node);
        if changed {
            self.journal.u8(GO);
            self.journal.var(node as u64);
        }
        changed
    }

    pub fn set_tool(&mut self, tool: usize) {
        self.journal.u8(TOOL);
        self.journal.var(tool as u64);
        self.game.set_tool(tool);
    }

    /// The scale the board is now drawn at (see [`crate::Rules::set_scale`]).
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.game.set_scale(scale);
    }

    /// The game so far as one self-contained byte string.
    pub fn save(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(self.journal.0.len() + 64));
        w.u8(VERSION);
        w.bytes(&[0; 4]);
        for text in [&self.id, &self.params, &self.seed] {
            w.var(text.len() as u64);
            w.bytes(text.as_bytes());
        }
        w.bytes(&self.mark.to_le_bytes());
        w.u8(self.game.solved() as u8);
        w.var(self.game.epoch() as u64);
        w.bytes(&self.journal.0);
        let sum = hash(&[&w.0[5..]]);
        w.0[1..5].copy_from_slice(&sum.to_le_bytes());
        w.0
    }

    /// Do again what `journal` says was done.
    fn replay(&mut self, journal: &[u8]) -> Result<(), String> {
        if RELEASE_DRAGS.contains(&self.id.as_str()) {
            self.game.input(&Input::Key(OLD_DRAGS));
        }
        self.replaying = true;
        let done = self.run(journal);
        self.replaying = false;
        done
    }

    fn run(&mut self, journal: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(journal);
        while !r.is_empty() {
            let op = r.u8()?;
            if op >= SHORT_DRAG {
                let button = self.held.ok_or(CORRUPT)?;
                let (x, y) = self.moved((op & 0x7F) as i64 - 64, unzigzag(r.var()?))?;
                self.input(&Input::Drag { x, y, button });
                continue;
            }
            if let Some(&command) = COMMANDS.get(op as usize) {
                self.command(command);
                continue;
            }
            match op {
                SOLVE => _ = self.command(Command::Solve),
                GO => {
                    let node = r.range(0, u32::MAX as usize).map_err(|_| CORRUPT)?;
                    if !self.go_to(node as u32) {
                        return Err(CORRUPT.into());
                    }
                }
                TOOL => self.set_tool(r.range(0, u32::MAX as usize).map_err(|_| CORRUPT)?),
                KEY | OLD_KEY => {
                    let code = r.range(0, u32::MAX as usize).map_err(|_| CORRUPT)?;
                    // Map Coloring took digits then, and takes a cursor's keys now.
                    let took = TOOK_OLD_KEYS.contains(&self.id.as_str())
                        && (self.id != "map" || char::from_u32(code as u32).is_some_and(|c| c.is_ascii_digit()));
                    if op == KEY || took {
                        self.input(&Input::Key(code as u32));
                    }
                }
                SCALE => self.set_scale(f32::from_bits(u32::from_le_bytes(four(&mut r)?))),
                _ => {
                    let button = *BUTTONS.get((op % 4) as usize).ok_or(CORRUPT)?;
                    let kind = op - op % 4;
                    let (x, y) = match kind {
                        DOWN | DRAG | UP => {
                            let (dx, dy) = (unzigzag(r.var()?), unzigzag(r.var()?));
                            self.moved(dx, dy)?
                        }
                        UP_HERE => self.point(),
                        _ => return Err(CORRUPT.into()),
                    };
                    self.input(&match kind {
                        DOWN => Input::Down { x, y, button },
                        DRAG => Input::Drag { x, y, button },
                        _ => Input::Up { x, y, button },
                    });
                }
            }
        }
        Ok(())
    }

    /// The point a way off the pointer's last position.
    fn moved(&self, dx: i64, dy: i64) -> Result<(f32, f32), String> {
        let on = |from: i64, by: i64| from.checked_add(by).filter(|v| v.abs() <= FAR).ok_or(CORRUPT);
        Ok((on(self.at.0, dx)? as f32 / STEPS, on(self.at.1, dy)? as f32 / STEPS))
    }
}

const CORRUPT: &str = "this saved game is corrupt";

fn four(r: &mut Reader) -> Result<[u8; 4], String> {
    Ok(r.take(4)?.try_into().expect("four bytes"))
}

/// A save taken apart: which puzzle it is of, and how far it got.
pub struct Saved<'a> {
    pub id: &'a str,
    pub params: &'a str,
    pub seed: &'a str,
    pub solved: bool,
    /// Moves applied, undo and redo included (wrapping).
    pub moves: u32,
    mark: u32,
    journal: &'a [u8],
}

impl<'a> Saved<'a> {
    /// Read a save. Anything but a whole save of this version is an error.
    pub fn parse(save: &'a [u8]) -> Result<Saved<'a>, String> {
        let mut r = Reader::new(save);
        if r.u8().map_err(|_| CORRUPT)? != VERSION {
            return Err("this saved game is of another version".into());
        }
        let sum = u32::from_le_bytes(four(&mut r)?);
        if sum != hash(&[&save[5..]]) {
            return Err(CORRUPT.into());
        }
        let text = |r: &mut Reader<'a>| -> Result<&'a str, String> {
            let len = r.range(0, save.len())?;
            std::str::from_utf8(r.take(len)?).map_err(|_| CORRUPT.to_string())
        };
        let (id, params, seed) = (text(&mut r)?, text(&mut r)?, text(&mut r)?);
        if find(id).is_none() {
            return Err(format!("this saved game is of an unknown puzzle '{id}'"));
        }
        let mark = u32::from_le_bytes(four(&mut r)?);
        let solved = r.range(0, 1)? == 1;
        let moves = r.range(0, u32::MAX as usize)? as u32;
        Ok(Saved { id, params, seed, solved, moves, mark, journal: r.rest() })
    }

    /// The game as it was left. `desc` is the description that
    /// [`crate::generate`] gives for this id, params and seed. If the game was
    /// saved with a button held, it is let go where the pointer was.
    pub fn resume(&self, desc: &[u8]) -> Result<Play, String> {
        let mut play = Play::new(self.id, self.params, self.seed, desc)?;
        if play.mark != self.mark {
            return Err("this saved game is of another puzzle".into());
        }
        play.replay(self.journal)?;
        // A puzzle whose rules changed since would leave the player somewhere else.
        if play.game.epoch() != self.moves || play.game.solved() != self.solved {
            return Err("this saved game no longer plays as it did".into());
        }
        if let Some(button) = play.held {
            let (x, y) = play.point();
            play.input(&Input::Up { x, y, button });
        }
        Ok(play)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, key};

    #[test]
    fn a_journal_of_drags_that_painted_at_once_replays_and_goes_on() {
        let params = "w=20,h=15,n=30,c=4";
        let desc = generate("map", params, "old").unwrap();
        let mut old = Play::new("map", params, "old", &desc).unwrap();
        // As the old puzzle played: no mark, and each step of a drag a move.
        old.as_before_release_drags();
        let button = Button::Left;
        // Colour a region, then drag from it over the board and back to it.
        let (mut x, mut y) = (0.5, 0.5);
        while old.game.epoch() == 0 {
            (x, y) = if x < 19.0 { (x + 1.0, y) } else { (0.5, y + 1.0) };
            old.input(&Input::Down { x, y, button });
            old.input(&Input::Up { x, y, button });
        }
        old.input(&Input::Down { x, y, button });
        for (tx, ty) in [(19.5, 0.5), (19.5, 14.5), (0.5, 14.5), (x, y)] {
            old.input(&Input::Drag { x: tx, y: ty, button });
        }
        old.input(&Input::Up { x, y, button });
        assert!(old.game.epoch() > 3, "the drag painted nothing");
        let saved = old.save();
        let mut back = Saved::parse(&saved).unwrap().resume(&desc).unwrap();
        assert_eq!((back.game.epoch(), back.game.status()), (old.game.epoch(), old.game.status()));
        // Played on, the new drags apply, and the whole replays.
        back.command(Command::Undo);
        let moves = back.game.epoch();
        back.input(&Input::Down { x, y, button });
        back.input(&Input::Drag { x: 19.5, y: 14.5, button });
        assert_eq!(back.game.epoch(), moves, "a held drag changed the game");
        back.input(&Input::Up { x: 19.5, y: 14.5, button });
        assert_eq!(back.game.epoch(), moves + 1);
        let again = Saved::parse(&back.save()).unwrap().resume(&desc).unwrap();
        assert_eq!(again.save(), back.save());
    }

    #[test]
    fn keys_ignored_when_they_were_pressed_stay_ignored() {
        // As written when Lights Off took no keys: a press, then arrows and Enter.
        for (id, acts) in [("lights", false), ("map", false), ("flood", true)] {
            let desc = generate(id, "", "old").unwrap();
            let mut play = Play::new(id, "", "old", &desc).unwrap();
            play.input(&Input::Down { x: 0.5, y: 0.5, button: Button::Left });
            play.input(&Input::Up { x: 0.5, y: 0.5, button: Button::Left });
            let moves = play.game().epoch();
            let codes = [key::RIGHT, key::ENTER, key::ENTER, '1' as u32, '2' as u32, '3' as u32];
            for code in codes {
                play.journal.u8(OLD_KEY);
                play.journal.var(code as u64);
            }
            let mut back = Play::new(id, "", "old", &desc).unwrap();
            back.replay(&play.journal.0).unwrap();
            assert_eq!(back.game().epoch() > moves, acts, "{id}");
            if !acts {
                assert_eq!(Saved::parse(&play.save()).unwrap().resume(&desc).unwrap().game().epoch(), moves);
            }
        }
    }

    #[test]
    fn a_solve_saved_before_there_were_steps_is_one_move() {
        for id in ["sudoku", "nonogram", "sliding", "pegs"] {
            let desc = generate(id, "", "old").unwrap();
            let start = Play::new(id, "", "old", &desc).unwrap().game().status();
            // As written then: the whole journal is the byte 3, and one move was made.
            let blank = Play::new(id, "", "old", &desc).unwrap().save();
            let mut save = blank[..blank.len() - 2].to_vec();
            save.extend([1, 1, 3]);
            let sum = hash(&[&save[5..]]);
            save[1..5].copy_from_slice(&sum.to_le_bytes());
            let mut back = Saved::parse(&save).unwrap().resume(&desc).unwrap();
            assert!(back.game().solved() && back.game().epoch() == 1, "{id}");
            assert_eq!(back.save(), save, "{id}: saved again");
            assert!(back.command(Command::Undo) && !back.game().can_undo(), "{id}");
            assert_eq!(back.game().status(), start, "{id}");
        }
    }

    /// Saves written when undo was a stack (Masyu's: when a click drew a line, and when
    /// a dip was no bump): the save in hex, then the status line, the moves applied and
    /// how many undos and redos there were. They hold drags, undos amid a drag, moves after an undo, a restart and a solve.
    #[test]
    fn saves_from_before_the_tree_play_as_they_did() {
        for line in include_str!("../tests/old_saves.txt").lines() {
            let [hex, status, moves, undos, redos] = line.split('\t').collect::<Vec<_>>()[..] else { panic!("{line}") };
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
            let save: Vec<u8> = (0..hex.len()).step_by(2).map(byte).collect();
            let saved = Saved::parse(&save).unwrap();
            let desc = generate(saved.id, saved.params, saved.seed).unwrap();
            let mut play = saved.resume(&desc).unwrap();
            assert_eq!(play.save(), save, "{}: saved again", saved.id);
            assert_eq!((play.game().status(), play.game().epoch().to_string()), (status.into(), moves.into()));
            let mut count = |command| std::iter::from_fn(|| play.command(command).then_some(())).count();
            let (redone, undone) = (count(Command::Redo), count(Command::Undo));
            assert_eq!(
                (redone.to_string(), (undone - redone).to_string()),
                (redos.into(), undos.into()),
                "{}",
                saved.id
            );
        }
    }

    #[test]
    fn a_map_save_of_drags_that_painted_all_they_passed_goes_on_with_the_new_drag() {
        let lines = include_str!("../tests/old_saves.txt").lines();
        let line = lines.map(|l| l.split('\t').next().unwrap()).rfind(|hex| hex.starts_with("01f5")).unwrap();
        let save: Vec<u8> =
            (0..line.len()).step_by(2).map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap()).collect();
        let saved = Saved::parse(&save).unwrap();
        assert_eq!((saved.id, saved.seed), ("map", "passed"));
        let desc = generate(saved.id, saved.params, saved.seed).unwrap();
        let mut play = saved.resume(&desc).unwrap();
        play.command(Command::Restart);
        let start = play.game().status();
        let count = |play: &Play| play.game().status().split(' ').next().unwrap().parse::<usize>().unwrap();
        let (before, button) = (count(&play), Button::Left);
        // From each region to the far corner of the board and back again, until
        // a drag colours something: it must be one region only.
        let points: Vec<(f32, f32)> = (0..64).map(|i| ((i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5)).collect();
        let drag = |play: &mut Play, (x, y): (f32, f32), (u, v): (f32, f32)| {
            play.input(&Input::Down { x, y, button });
            play.input(&Input::Drag { x: u, y: v, button });
            play.input(&Input::Up { x: u, y: v, button });
        };
        // A click first, so that there is a colour to copy.
        for &(x, y) in &points {
            if play.game().status() != start {
                break;
            }
            play.input(&Input::Down { x, y, button });
            play.input(&Input::Up { x, y, button });
        }
        assert_eq!(count(&play), before + 1);
        let clicked = play.game().status();
        'found: for &from in &points {
            for &to in &points {
                let moves = play.game().epoch();
                drag(&mut play, from, to);
                if count(&play) > before + 1 {
                    assert_eq!(play.game().epoch(), moves + 1);
                    break 'found;
                }
                // A click, or a drag that cleared: take it back.
                if play.game().epoch() != moves {
                    play.command(Command::Undo);
                    assert_eq!(play.game().status(), clicked);
                }
            }
        }
        // One region more, where a drag as the save's were would colour every one passed.
        assert_eq!(count(&play), before + 2);
        let again = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
        assert_eq!((again.save(), again.game().status()), (play.save(), play.game().status()));
    }

    /// The status line does not tell a bump from a straight line; the picture does.
    #[test]
    fn dips_in_a_masyu_save_from_before_bumps_stay_straight() {
        let line = include_str!("../tests/old_saves.txt").lines().last().unwrap();
        let hex = line.split('\t').next().unwrap();
        let save: Vec<u8> =
            (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        let saved = Saved::parse(&save).unwrap();
        assert_eq!((saved.id, saved.seed), ("masyu", "dips"));
        let desc = generate(saved.id, saved.params, saved.seed).unwrap();
        let picture = |play: &Play| {
            let mut c = crate::Canvas::default();
            let view = crate::View { x0: 0.0, y0: 0.0, x1: 8.0, y1: 8.0, scale: 40.0 };
            play.game().draw(&view, &crate::Theme::LIGHT, &mut c);
            c.cmds
        };
        let mut straight = Play::new(saved.id, saved.params, saved.seed, &desc).unwrap();
        let button = Button::Left;
        for [from, to] in [[(0.5, 0.5), (2.5, 0.5)], [(4.5, 6.5), (4.5, 4.5)], [(6.5, 3.5), (5.5, 3.5)]] {
            straight.input(&Input::Down { x: from.0, y: from.1, button });
            straight.input(&Input::Drag { x: to.0, y: to.1, button });
            straight.input(&Input::Up { x: to.0, y: to.1, button });
        }
        assert_eq!(picture(&saved.resume(&desc).unwrap()), picture(&straight));
    }

    #[test]
    fn only_keys_the_game_takes_are_written() {
        let desc = generate("lights", "", "a").unwrap();
        let mut play = Play::new("lights", "", "a", &desc).unwrap();
        assert!(!play.input(&Input::Key('5' as u32)));
        assert_eq!(play.journal_len(), 0);
        assert!(play.input(&Input::Key(key::RIGHT)));
        assert_eq!(play.journal_len(), 2);
    }
}
