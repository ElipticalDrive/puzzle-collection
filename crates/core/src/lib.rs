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

#[cfg(test)]
mod capped;
pub mod codec;
pub mod cursor;
pub mod draw;
pub mod game;
pub mod history;
pub mod icons;
pub mod mistakes;
pub mod params;
pub mod puzzles;
pub mod rng;
pub mod save;
pub mod solid;
pub mod tiles;
mod work;

pub use codec::{Reader, Writer};
pub use cursor::{Cursor, Keyed};
pub use draw::{Canvas, PALETTE, Theme, View};
pub use game::{Act, Button, Game, Input, Puzzle, Rules, SOLVE_ENTRIES, Session, Tool, key};
pub use history::Row;
pub use mistakes::{Look, Mistake};
pub use params::{Kind, ParamSpec, Params};
pub use rng::Rng;
pub use save::{Command, Play, Saved};
pub use solid::{Solid, Spot, Turn, Typed};
pub use tiles::{Frame, TileGrid, TilePainter, Tiles};

/// Look a puzzle kind up by its id.
pub fn find(id: &str) -> Option<&'static dyn Puzzle> {
    puzzles::all().iter().copied().find(|p| p.id() == id)
}

/// Generate a puzzle instance. `params` is a `key=value,...` string, `seed`
/// is any text; the same three inputs always give the same puzzle.
pub fn generate(id: &str, params: &str, seed: &str) -> Result<Vec<u8>, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    let params = Params::parse(puzzle.params(), params)?;
    let mut rng = Rng::from_text(&format!("{id}/{}/{seed}", params.stable()));
    puzzle.generate(&params, &mut rng)
}

/// Load a generated instance for play.
pub fn load(id: &str, desc: &[u8]) -> Result<Box<dyn Game>, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    puzzle.load(desc)
}

/// Canonical form of a parameter string: defaults filled in, values clamped,
/// also to bounds that depend on other values ([`Puzzle::adjust`]).
pub fn normalize(id: &str, params: &str) -> Result<String, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    let mut params = Params::parse(puzzle.params(), params)?;
    puzzle.adjust(&mut params);
    Ok(params.encode())
}

/// The parameters the loaded board `desc` really has ([`Puzzle::actual`]),
/// where `params` were asked for; in canonical form.
pub fn actual(id: &str, params: &str, desc: &[u8]) -> Result<String, String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    let mut params = Params::parse(puzzle.params(), params)?;
    puzzle.adjust(&mut params);
    Ok(puzzle.actual(desc, &params).encode())
}

/// Other names a puzzle goes by, keyed by id and sorted: words for the client's search, never a
/// puzzle's title. A puzzle without an entry has none.
const AKA: &[(&str, &[&str])] = &[
    ("akari", &["Light Up", "Bijutsukan"]),
    ("aquarium", &["Water Tanks"]),
    ("arrowpath", &["Signpost"]),
    ("battleships", &["Bimaru", "Solitaire Battleships", "Yubotu"]),
    ("binairo", &["Takuzu", "Binary Puzzle", "Unruly", "Tic-Tac-Logic"]),
    ("boxpusher", &["Sokoban", "Warehouse Keeper"]),
    ("bridges", &["Bridges", "Hashi", "Chopsticks"]),
    ("calcudoku", &["KenKen", "Keen", "Mathdoku"]),
    ("codebreaker", &["Mastermind", "Guess", "Bulls and Cows"]),
    ("cube", &["Cube", "Cube Roll"]),
    ("dominosa", &["Domino Hunt", "Solitaire Dominoes"]),
    ("fillomino", &["Filling", "Allied Occupation"]),
    ("fivecells", &["Palisade", "FiveCells", "Faibu Seruzu"]),
    ("flood", &["Flood", "Flood It"]),
    ("futoshiki", &["Unequal", "More or Less", "Hutosiki"]),
    ("galaxies", &["Galaxies", "Tentai Show"]),
    ("gems", &["Inertia"]),
    ("grouptable", &["Group", "Cayley Table"]),
    ("hanoi", &["Towers of Hanoi", "Tower of Brahma"]),
    ("haunted", &["Undead", "Ghosts Vampires and Zombies", "Haunted Mirror Maze"]),
    ("heyawake", &["Heyawacky"]),
    ("hitori", &["Singles"]),
    ("kakurasu", &["Number Sums", "Kakurasu Sums"]),
    ("kakuro", &["Cross Sums", "Kakro"]),
    ("killer", &["Sum Number Place", "Samunamupure", "Sumdoku", "Solo Killer"]),
    ("knightstour", &["Knight Tour", "Springer Tour"]),
    ("kurodoko", &["Kuromasu", "Range"]),
    ("lights", &["Lights Out", "Flip"]),
    ("lits", &["Nuruomino"]),
    ("magnets", &["Magnetic Plates", "Jishaku"]),
    ("map", &["Map", "Four Colour Map"]),
    ("masyu", &["Pearl", "Pearls"]),
    ("mines", &["Mines"]),
    ("mosaic", &["Fill-a-Pix", "Nurie-Puzzle"]),
    ("nonogram", &["Picross", "Griddlers", "Paint by Numbers", "Hanjie", "Pattern"]),
    ("norinori", &["Nori Nori", "Domino Shading"]),
    ("numberlink", &["Arukone", "Number Link", "Flow"]),
    ("numberpath", &["Hidato", "Hidoku", "Number Snake"]),
    ("nurikabe", &["Islands in the Stream", "Cell Structure"]),
    ("pegs", &["Pegs", "Solitaire", "Hi-Q"]),
    ("pipes", &["Net", "NetWalk"]),
    ("raydeduction", &["Black Box"]),
    ("ripple", &["Hakyuu", "Hakyuu Kouka", "Seismic"]),
    ("rowshift", &["Sixteen", "Loopover"]),
    ("samegame", &["SameGame", "Chain Shot", "Bubble Breaker"]),
    ("shikaku", &["Rectangles", "Rect", "Divide by Squares"]),
    ("skyscrapers", &["Towers", "Skyscraper"]),
    ("slants", &["Gokigen Naname", "Slant"]),
    ("slidepipes", &["Netslide"]),
    ("sliding", &["Fifteen", "15 Puzzle", "Gem Puzzle"]),
    ("slidingblocks", &["Klotski", "Sliding Block Puzzle"]),
    ("slither", &["Loopy", "Loop the Loop", "Fences"]),
    ("starbattle", &["Two Not Touch"]),
    ("sudoku", &["Number Place", "Solo"]),
    ("suguru", &["Tectonic", "Number Blocks"]),
    ("tents", &["Tents and Trees"]),
    ("thermometers", &["Thermometer"]),
    ("tracks", &["Tracks"]),
    ("tubesort", &["Water Sort", "Ball Sort", "Color Sort"]),
    ("twiddle", &["Twiddle", "Rotate"]),
    ("untangle", &["Untangle", "Planarity"]),
    ("yajilin", &["Arrow Ring", "Yajirin"]),
];

fn aka(id: &str) -> &'static [&'static str] {
    AKA.iter().find(|(key, _)| *key == id).map_or(&[], |(_, names)| names)
}

/// The size chip of the puzzles that have no `w` and `h`, by id, emitted as "size" (the others
/// get `{w}×{h}`). `{…}` is filled in from the parameters: a key, or sums of products of keys and
/// numbers. A key standing alone in its braces gets no chip of its own.
const SIZES: &[(&str, &str)] = &[
    ("calcudoku", "{n}×{n}"),
    ("codebreaker", "{pegs} pegs, {colours} colours"),
    ("dominosa", "{n+2}×{n+1}"),
    ("futoshiki", "{n}×{n}"),
    ("grouptable", "{n}×{n}"),
    ("hanoi", "{discs} discs"),
    ("killer", "{bw*bh}×{bw*bh}, boxes {bw}×{bh}"),
    ("skyscrapers", "{n}×{n}"),
    ("starbattle", "{n}×{n}"),
    ("sudoku", "{bw*bh}×{bw*bh}, boxes {bw}×{bh}"),
    ("tubesort", "{colours+spare} tubes of {cap}"),
    ("untangle", "{n} points"),
];

fn size_text(id: &str) -> &'static str {
    SIZES.iter().find(|(key, _)| *key == id).map_or("{w}×{h}", |(_, text)| text)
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

/// Everything the client needs to build its menus, as JSON: the puzzles in the order they are
/// shown, by group and then by name.
pub fn catalog_json() -> String {
    let mut shown = puzzles::all().to_vec();
    shown.sort_by_cached_key(|p| {
        let group = icons::group(p.id());
        (icons::GROUPS.iter().position(|g| *g == group), p.name().to_lowercase())
    });
    let mut o = String::from("[");
    for (i, p) in shown.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str("{\"id\":");
        json_str(&mut o, p.id());
        o.push_str(",\"name\":");
        json_str(&mut o, p.name());
        o.push_str(",\"group\":");
        json_str(&mut o, icons::group(p.id()));
        o.push_str(",\"aka\":[");
        for (j, n) in aka(p.id()).iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            json_str(&mut o, n);
        }
        o.push_str("],\"size\":");
        json_str(&mut o, size_text(p.id()));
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
        o.push_str(&format!(
            "],\"animated\":{},\"rightDrags\":{},\"marksMistakes\":{}}}",
            p.animated(),
            p.right_drags(),
            p.marks_mistakes()
        ));
    }
    o.push(']');
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read one JSON value off the front of `s`; `None` if it is not well formed.
    fn value(s: &str) -> Option<&str> {
        let s = s.trim_start();
        match s.chars().next()? {
            '"' => {
                let mut chars = s[1..].char_indices();
                while let Some((i, c)) = chars.next() {
                    match c {
                        '"' => return Some(&s[i + 2..]),
                        '\\' => _ = chars.next()?,
                        _ => {}
                    }
                }
                None
            }
            open @ ('[' | '{') => {
                let close = if open == '[' { ']' } else { '}' };
                let mut rest = s[1..].trim_start();
                if let Some(after) = rest.strip_prefix(close) {
                    return Some(after);
                }
                loop {
                    if open == '{' {
                        rest = value(rest)?.trim_start().strip_prefix(':')?;
                    }
                    rest = value(rest)?.trim_start();
                    match rest.strip_prefix(',') {
                        Some(next) => rest = next,
                        None => return rest.strip_prefix(close),
                    }
                }
            }
            _ => {
                let end = s.find([',', ']', '}']).unwrap_or(s.len());
                let word = &s[..end];
                (word == "true" || word == "false" || word.parse::<f64>().is_ok()).then(|| &s[end..])
            }
        }
    }

    #[test]
    fn size_texts() {
        for (id, _) in SIZES {
            assert!(find(id).is_some(), "'{id}' is not a puzzle");
        }
        for p in puzzles::all() {
            let id = p.id();
            let mut parts = size_text(id).split('{');
            parts.next();
            let mut filled = 0;
            for part in parts {
                let (expr, _) = part.split_once('}').unwrap_or_else(|| panic!("{id}: unclosed brace"));
                for factor in expr.split(['+', '*']) {
                    let number = factor.parse::<i64>().is_ok();
                    let int = p.params().iter().any(|s| s.key == factor && matches!(s.kind, Kind::Int { .. }));
                    assert!(number || int, "{id}: '{factor}' is not a number parameter");
                }
                filled += 1;
            }
            assert!(filled > 0, "{id}: a size without a parameter");
        }
    }

    #[test]
    fn other_names() {
        for (i, (id, names)) in AKA.iter().enumerate() {
            let puzzle = find(id).unwrap_or_else(|| panic!("'{id}' is not a puzzle"));
            assert!(i == 0 || AKA[i - 1].0 < *id, "'{id}' is out of order");
            for name in *names {
                assert!(!name.trim().is_empty(), "{id}: empty name");
                assert!(name.to_lowercase() != puzzle.name().to_lowercase(), "{id}: '{name}' is its own name");
            }
        }
        let json = catalog_json();
        assert_eq!(value(&json), Some(""), "the catalogue is not JSON");
        let with_names = json.matches("\"aka\":[\"").count();
        assert!(with_names >= 40, "{with_names} puzzles have other names");
    }
}
