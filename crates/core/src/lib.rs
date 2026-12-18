//! The engine of Elijah Furrer's Puzzle Collection.
//!
//! This crate has no dependencies and no platform code. It is compiled to
//! WebAssembly for the browser (see `efpc-wasm`) and natively for tests and
//! tools. Everything a puzzle needs lives behind two traits:
//!
//! * [`Puzzle`] describes a *kind* of puzzle: its parameters, how to generate
//!   an instance and how to load one.
//! * [`Rules`] is one loaded instance: input, moves, drawing. Wrapping it in a
//!   [`Session`] adds undo, redo, restart and solve for free.
//!
//! To add a puzzle: write one file in `puzzles/`, and add it to
//! [`puzzles::all`]. No JavaScript changes are needed; the web client builds
//! its menus from [`catalog_json`] and draws whatever the puzzle emits.

pub mod codec;
pub mod draw;
pub mod game;
pub mod params;
pub mod puzzles;
pub mod rng;
pub mod save;

pub use codec::{Reader, Writer};
pub use draw::{Canvas, PALETTE, Theme, View};
pub use game::{Act, Button, Game, Input, Puzzle, Rules, Session, Tool, key};
pub use params::{Kind, ParamSpec, Params};
pub use rng::Rng;
pub use save::{Command, Play, Saved};

/// Look a puzzle kind up by its id.
pub fn find(id: &str) -> Option<&'static dyn Puzzle> {
    puzzles::all().iter().copied().find(|p| p.id() == id)
}

/// Generate a puzzle instance. `params` is a `key=value,...` string, `seed`
/// is any text; the same three inputs always give the same puzzle.
pub fn generate(id: &str, params: &str, seed: &str) -> Result<Vec<u8>, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    let params = Params::parse(puzzle.params(), params)?;
    let mut rng = Rng::from_text(&format!("{id}/{}/{seed}", params.encode()));
    puzzle.generate(&params, &mut rng)
}

/// Load a generated instance for play.
pub fn load(id: &str, desc: &[u8]) -> Result<Box<dyn Game>, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    puzzle.load(desc)
}

/// Canonical form of a parameter string: defaults filled in, values clamped.
pub fn normalize(id: &str, params: &str) -> Result<String, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    Ok(Params::parse(puzzle.params(), params)?.encode())
}

fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Everything the client needs to build its menus, as JSON.
pub fn catalog_json() -> String {
    let mut o = String::from("[");
    for (i, p) in puzzles::all().iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str("{\"id\":");
        json_str(&mut o, p.id());
        o.push_str(",\"name\":");
        json_str(&mut o, p.name());
        o.push_str(",\"blurb\":");
        json_str(&mut o, p.blurb());
        o.push_str(",\"help\":");
        json_str(&mut o, p.help());
        o.push_str(",\"params\":[");
        for (j, s) in p.params().iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            o.push_str("{\"key\":");
            json_str(&mut o, s.key);
            o.push_str(",\"label\":");
            json_str(&mut o, s.label);
            match s.kind {
                Kind::Int { min, max } => {
                    o.push_str(&format!(",\"type\":\"int\",\"min\":{min},\"max\":{max},\"default\":{}", s.default));
                }
                Kind::Choice(names) => {
                    o.push_str(",\"type\":\"choice\",\"choices\":[");
                    for (k, n) in names.iter().enumerate() {
                        if k > 0 {
                            o.push(',');
                        }
                        json_str(&mut o, n);
                    }
                    o.push_str("],\"default\":");
                    json_str(&mut o, names[s.default as usize]);
                }
            }
            o.push('}');
        }
        o.push_str("],\"presets\":[");
        for (j, (name, value)) in p.presets().iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            o.push_str("{\"name\":");
            json_str(&mut o, name);
            o.push_str(",\"params\":");
            json_str(&mut o, value);
            o.push('}');
        }
        o.push_str(&format!("],\"animated\":{}}}", p.animated()));
    }
    o.push(']');
    o
}
