//! Progress: a game together with a journal of what its player did, and the
//! byte string that journal is saved as.
//!
//! The engine is deterministic, so a game is its puzzle plus every input it
//! was given, in order. [`Play`] passes inputs on to the game and writes each
//! into the journal; loading a save plays the journal into a fresh game, which
//! brings back the board, the undo and redo history and the chosen tool for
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
//! 0..=3             undo, redo, restart, solve
//! 4 tool, 5 key     a tool chosen, a key (var)
//! 6 f32             the scale the board is drawn at, when a press finds it changed
//! 8 + b dx dy       button b pressed
//! 12 + b dx dy      dragged, when the short form cannot say it
//! 16 + b dx dy      released
//! 20 + b            released where the pointer last was
//! ```
//!
//! `dx` and `dy` are zigzag `var`s: steps from the pointer's last position.

use crate::{Button, Game, Input, Params, Reader, Writer, find, load, normalize};

/// The first byte of a save. Raise it when the layout changes.
pub const VERSION: u8 = 1;

/// Pointer positions are kept in steps of 1/64 unit, rounded down so that a
/// point never leaves its cell. The game is given the rounded position too:
/// what is played and what is replayed are the same.
const STEPS: f32 = 64.0;
/// Positions are held within this many steps, far outside any board.
const FAR: i64 = 1 << 30;

const TOOL: u8 = 4;
const KEY: u8 = 5;
const SCALE: u8 = 6;
const DOWN: u8 = 8;
const DRAG: u8 = 12;
const UP: u8 = 16;
const UP_HERE: u8 = 20;
const SHORT_DRAG: u8 = 0x80;

/// A player's command that is not an input to the puzzle itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Undo,
    Redo,
    Restart,
    Solve,
}

const COMMANDS: [Command; 4] = [Command::Undo, Command::Redo, Command::Restart, Command::Solve];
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
}

impl Play {
    /// Start the puzzle `id`/`params`/`seed`, of which `desc` is the description.
    pub fn new(id: &str, params: &str, seed: &str, desc: &[u8]) -> Result<Play, String> {
        let params = normalize(id, params)?;
        let game = load(id, desc)?;
        let puzzle = find(id).ok_or("unknown puzzle")?;
        let stable = Params::parse(puzzle.params(), &params)?.stable();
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
        })
    }

    /// The game, to look at. Changes go through `Play`.
    pub fn game(&self) -> &dyn Game {
        &*self.game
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

    /// Returns true if the display changed.
    pub fn input(&mut self, input: &Input) -> bool {
        let exact = match *input {
            Input::Key(code) => {
                self.journal.u8(KEY);
                self.journal.var(code as u64);
                Input::Key(code)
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
            Command::Solve => self.game.solve(),
        };
        if changed {
            self.journal.u8(command as u8);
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
                TOOL => self.set_tool(r.range(0, u32::MAX as usize).map_err(|_| CORRUPT)?),
                KEY => {
                    let code = r.range(0, u32::MAX as usize).map_err(|_| CORRUPT)?;
                    self.input(&Input::Key(code as u32));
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
