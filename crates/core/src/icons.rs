//! The pictures puzzles are chosen by, and the groups they are shown in.
//!
//! An icon is a tiny game of the puzzle, brought to a telling state and drawn
//! like any other, so it is always the puzzle's true look. [`icon`] sets one
//! up; the client draws it (`web/icons.js`).

use crate::{Button, Command, Input, Play, Puzzle, find, generate, key, normalize};

/// The headings of the client's chooser, in order. The first puzzle of the first is what a new
/// visitor sees.
pub const GROUPS: &[&str] = &[FINDING, NUMBERS, SHADING, PATHS, DIVIDING, MOVING];
const NUMBERS: &str = "Numbers and symbols";
const SHADING: &str = "Shading";
const PATHS: &str = "Loops and paths";
const DIVIDING: &str = "Dividing";
const FINDING: &str = "Finding and placing";
const MOVING: &str = "Moving and turning";

/// How a puzzle's picture is made.
pub struct Recipe {
    pub id: &'static str,
    pub group: &'static str,
    /// Canonical parameters of a tiny board.
    pub params: &'static str,
    pub seed: &'static str,
    /// What is done to it, in words: `solve`, `undo`; `tool:2`; `click:1.5:0.5`, `right:1.5:0.5` and
    /// `drag:x:y:x:y` in world units; `left`, `up`, `right`, `down` and `enter`, the keys; any other
    /// word is typed.
    pub play: &'static str,
    /// The part shown, as x, y, width and height in world units; none: the whole board.
    pub crop: Option<[f32; 4]>,
    /// Pixels per unit it is drawn for, whatever the size it is then painted at.
    pub scale: f32,
}

/// Enough for a puzzle to leave out no detail.
const SCALE: f32 = 48.0;

const fn board(
    id: &'static str,
    group: &'static str,
    params: &'static str,
    seed: &'static str,
    play: &'static str,
) -> Recipe {
    Recipe { id, group, params, seed, play, crop: None, scale: SCALE }
}

impl Recipe {
    const fn crop(self, x: f32, y: f32, w: f32, h: f32) -> Recipe {
        Recipe { crop: Some([x, y, w, h]), ..self }
    }

    const fn scale(self, scale: f32) -> Recipe {
        Recipe { scale, ..self }
    }
}

/// One recipe a puzzle, sorted by id. The seeds and crops were chosen by eye; a crop of about
/// two cells, clue margin included, makes digits some 8 to 9 px high at the chooser's 40 px.
/// Puzzles that two cells would not tell apart show three, for borders, boxes and marks.
#[rustfmt::skip]
pub const RECIPES: &[Recipe] = &[
    board("akari", FINDING, "w=5,h=5,black=20,unique=off", "a", "solve").crop(0.9, 1.9, 2.2, 2.2),
    board("aquarium", SHADING, "w=4,h=4,unique=off", "f", "solve").crop(1.0, 0.1, 2.0, 2.0),
    board("arrowpath", PATHS, "w=3,h=3,ends=corners,unique=off", "a", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("battleships", FINDING, "w=5,h=5,longest=3,unique=off", "c", "solve").crop(0.0, 0.0, 5.0, 5.0),
    board("beamsums", FINDING, "w=4,h=4,diff=easy", "n", "solve").crop(0.0, 1.0, 3.0, 3.0),
    board("binairo", NUMBERS, "w=4,h=4,unique=off,diff=easy", "a", "solve"),
    board("boxpusher", MOVING, "w=6,h=6,boxes=2,depth=20", "i", "").crop(0.5, 0.5, 5.0, 5.0),
    board("bridges", PATHS, "w=5,h=5,max=2,islands=40,unique=off", "b", "solve").crop(0.0, 0.0, 3.0, 3.0),
    board("calcudoku", NUMBERS, "n=3,ops=all,diff=easy", "a", "solve").crop(0.0, 0.0, 1.8, 1.8),
    board("codebreaker", FINDING, "colours=6,pegs=4,guesses=6,dup=on,blank=off", "b", "1234 enter 2156 enter 6123 enter 4415 enter").crop(0.0, 0.0, 3.0, 3.0),
    board("cube", MOVING, "solid=cube,w=3,h=3", "j", "down left"),
    board("dominosa", DIVIDING, "n=2,diff=easy,unique=off", "h", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("fillomino", NUMBERS, "w=4,h=4,unique=off", "l", "solve").crop(0.0, 0.0, 3.0, 3.0),
    board("fivecells", DIVIDING, "w=4,h=4,k=4", "b", "solve").crop(1.0, 2.0, 2.0, 2.0),
    board("flood", MOVING, "w=5,h=5,c=4,slack=0", "a", ""),
    board("futoshiki", NUMBERS, "n=3,diff=easy,mode=inequality", "a", "solve").crop(0.0, 0.0, 1.8, 1.8),
    board("galaxies", DIVIDING, "w=4,h=4,diff=easy,unique=off", "h", "solve"),
    board("gems", MOVING, "w=5,h=5", "a", ""),
    board("grouptable", NUMBERS, "n=4,identity=shown,diff=easy", "a", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("hanoi", MOVING, "discs=5,pegs=3,start=tower", "a", "click:2:3 click:6:3").crop(0.0, 0.5, 8.0, 6.5),
    board("haunted", FINDING, "w=3,h=3,mirrors=30,diff=easy,unique=off", "a", "solve").crop(1.0, 0.1, 2.0, 2.0),
    board("heyawake", SHADING, "w=4,h=4,unique=off", "s", "click:3.5:3.5 click:1.5:2.5").crop(1.7, 1.7, 2.3, 2.3),
    board("hitori", SHADING, "w=4,h=4,unique=off", "a", "click:0.5:0.5 click:2.5:1.5 click:0.5:2.5 right:1.5:0.5 right:1.5:1.5").crop(0.0, 0.0, 3.0, 3.0),
    board("kakurasu", SHADING, "w=3,h=3,unique=off", "a", "solve").crop(2.9, 2.9, 2.0, 2.0),
    board("kakuro", NUMBERS, "w=4,h=4,diff=easy,unique=off", "a", "solve").crop(1.0, 1.0, 2.0, 2.0),
    board("killer", NUMBERS, "bw=2,bh=2,diff=easy", "a", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("knightstour", PATHS, "w=5,h=5,closed=off,holes=0,given=start", "l", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("kurodoko", SHADING, "w=4,h=4,unique=off", "b", "solve").crop(1.0, 1.0, 2.0, 2.0),
    board("lights", MOVING, "w=3,h=3", "a", ""),
    board("lits", SHADING, "w=5,h=5,unique=off", "l", "solve"),
    board("longestrun", SHADING, "w=4,h=4,diff=easy", "k", "solve").crop(0.0, 0.0, 3.0, 3.0),
    board("magnets", FINDING, "w=4,h=4,diff=easy,strip=off,unique=off", "a", "solve").crop(1.0, 0.0, 2.2, 2.2),
    board("map", DIVIDING, "w=12,h=12,n=8,c=4,s=0,surface=flat", "a", "solve"),
    board("masyu", PATHS, "w=5,h=5,d=easy,unique=off", "f", "solve"),
    board("mines", FINDING, "w=4,h=4,mines=20", "h", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("mosaic", SHADING, "w=4,h=4,diff=easy,unique=off", "a", "solve").crop(1.0, 1.0, 2.0, 2.0),
    board("nearestcorner", PATHS, "w=5,h=5,diff=easy", "d", "solve").crop(0.0, 0.0, 3.0, 3.0),
    board("nonogram", SHADING, "w=4,h=4,unique=off", "a", "solve").crop(1.95, 0.1, 2.0, 2.0),
    board("norinori", SHADING, "w=5,h=5,unique=off", "a", "solve"),
    board("numberlink", PATHS, "w=5,h=5,fill=on", "a", "solve").crop(3.0, 0.0, 2.0, 2.0),
    board("numberpath", PATHS, "w=4,h=4,mode=king,unique=off", "a", "solve").crop(0.0, 0.0, 2.0, 2.0),
    board("nurikabe", SHADING, "w=4,h=4,unique=off", "k", "solve").crop(0.9, 0.9, 2.0, 2.0),
    board("pegs", MOVING, "w=7,h=7,board=cross", "a", ""),
    board("pipes", MOVING, "w=4,h=4,wrap=off,unique=off", "a", "solve"),
    board("raydeduction", FINDING, "w=4,h=4,balls=3,range=0", "h", "click:0.5:2.5 click:2.5:0.5 click:5.5:3.5 click:3.5:5.5 solve").crop(0.0, 0.0, 3.0, 3.0),
    board("ripple", NUMBERS, "w=5,h=5,k=5", "j", "").crop(2.0, 0.0, 3.0, 3.0),
    board("rowshift", MOVING, "w=3,h=3,moves=0", "a", "").crop(0.0, 0.0, 2.0, 2.0),
    board("samegame", MOVING, "w=5,h=5,c=3,soluble=on", "a", ""),
    board("shikaku", DIVIDING, "w=4,h=4,unique=off", "a", "solve").crop(1.0, 0.0, 2.0, 2.0),
    board("sidelengths", DIVIDING, "w=4,h=4,diff=easy", "da", "solve").crop(0.0, 1.0, 3.0, 3.0),
    board("skyscrapers", NUMBERS, "n=3,diff=easy", "b", "solve").crop(1.0, 0.0, 2.0, 2.0),
    board("slants", PATHS, "w=3,h=3,diff=easy,unique=off", "l", "solve").crop(1.0, 1.0, 2.0, 2.0),
    board("slidepipes", MOVING, "w=3,h=3,wrap=off,moves=0", "f", "").crop(0.4, 0.4, 4.2, 4.2),
    board("sliding", MOVING, "w=3,h=3", "a", "").crop(1.0, 0.0, 2.0, 2.0),
    board("slidingblocks", MOVING, "w=5,h=5,style=lanes,moves=6", "a", ""),
    board("slither", PATHS, "w=4,h=4,unique=off", "c", "solve").crop(0.0, 2.0, 2.0, 2.0),
    board("starbattle", FINDING, "n=5,k=1", "a", "solve"),
    board("sudoku", NUMBERS, "bw=3,bh=3,diff=easy", "e", "solve").crop(2.0, 2.0, 2.0, 2.0),
    board("suguru", NUMBERS, "w=4,h=4,k=5", "h", "click:0.5:0.5 4 click:0.5:1.5 1 click:2.5:1.5 5 click:0.5:2.5 3 click:2.5:0.5"),
    board("tapa", SHADING, "w=4,h=4,diff=easy", "h", "solve").crop(0.35, 0.35, 2.3, 2.3),
    board("tents", FINDING, "w=4,h=4,diff=easy,unique=off", "j", "solve").crop(0.0, 1.9, 2.0, 2.0),
    board("thermometers", SHADING, "w=4,h=4,bent=off,unique=off", "a", "solve").crop(2.9, 0.1, 2.0, 2.0),
    board("tracks", PATHS, "w=4,h=4,diff=easy", "b", "solve").crop(0.85, 0.95, 4.2, 4.2),
    board("tubesort", MOVING, "colours=3,cap=4,spare=1,rule=match", "c", ""),
    board("twiddle", MOVING, "w=3,h=3,k=2,rows=off,orient=on,moves=0", "a", "").crop(0.0, 0.0, 2.0, 2.0),
    board("untangle", MOVING, "n=7,space=box", "f", "").scale(10.0),
    board("yajilin", PATHS, "w=5,h=5,unique=off", "a", "solve").crop(0.0, 3.0, 2.0, 2.0),
];

pub fn recipe(id: &str) -> Option<&'static Recipe> {
    RECIPES.iter().find(|r| r.id == id)
}

/// Which of [`GROUPS`] a puzzle is shown under; the last for one that has no recipe.
pub fn group(id: &str) -> &'static str {
    recipe(id).map_or(MOVING, |r| r.group)
}

/// The game in a puzzle's icon, the part of its board to show (x, y, width, height) and the scale
/// to draw it for. A puzzle without a recipe shows its smallest preset, solved.
pub fn icon(id: &str) -> Result<(Play, [f32; 4], f32), String> {
    let puzzle = find(id).ok_or_else(|| format!("unknown puzzle '{id}'"))?;
    match recipe(id) {
        Some(recipe) => make(recipe),
        None => make(&fallback(puzzle)),
    }
}

fn fallback(puzzle: &dyn Puzzle) -> Recipe {
    let smallest = puzzle.presets().first().map_or("", |p| p.1);
    board(puzzle.id(), MOVING, smallest, "icon", "solve")
}

fn make(recipe: &Recipe) -> Result<(Play, [f32; 4], f32), String> {
    let id = recipe.id;
    let params = normalize(id, recipe.params)?;
    let desc = generate(id, &params, recipe.seed)?;
    let mut play = Play::new(id, &params, recipe.seed, &desc)?;
    play.set_scale(recipe.scale);
    for step in recipe.play.split(' ').filter(|s| !s.is_empty()) {
        act(&mut play, step).ok_or_else(|| format!("{id}: '{step}' is not a step"))?;
    }
    let (w, h) = play.game().size();
    Ok((play, recipe.crop.unwrap_or([0.0, 0.0, w, h]), recipe.scale))
}

fn act(play: &mut Play, step: &str) -> Option<()> {
    let mut parts = step.split(':');
    let word = parts.next()?;
    let at: Vec<f32> = parts.map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let mut press = |x: f32, y: f32, to: (f32, f32), button: Button| {
        play.input(&Input::Down { x, y, button });
        if (x, y) != to {
            play.input(&Input::Drag { x: to.0, y: to.1, button });
        }
        play.input(&Input::Up { x: to.0, y: to.1, button });
    };
    match (word, at[..].as_ref()) {
        ("solve", []) => _ = play.command(Command::SolveAtOnce),
        ("undo", []) => _ = play.command(Command::Undo),
        ("tool", &[i]) => play.set_tool(i as usize),
        ("click", &[x, y]) => press(x, y, (x, y), Button::Left),
        ("right", &[x, y]) => press(x, y, (x, y), Button::Right),
        ("drag", &[x, y, x1, y1]) => press(x, y, (x1, y1), Button::Left),
        ("left", []) => _ = play.input(&Input::Key(key::LEFT)),
        ("up", []) => _ = play.input(&Input::Key(key::UP)),
        ("right", []) => _ = play.input(&Input::Key(key::RIGHT)),
        ("down", []) => _ = play.input(&Input::Key(key::DOWN)),
        ("enter", []) => _ = play.input(&Input::Key(key::ENTER)),
        (keys, []) => keys.chars().for_each(|c| _ = play.input(&Input::Key(c as u32))),
        _ => return None,
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, Theme, View, puzzles};

    /// Every recipe has a puzzle, a group and its canonical parameters.
    #[test]
    fn the_table() {
        for (i, r) in RECIPES.iter().enumerate() {
            assert!(i == 0 || RECIPES[i - 1].id < r.id, "'{}' is out of order", r.id);
            assert!(find(r.id).is_some(), "'{}' is not a puzzle", r.id);
            assert!(GROUPS.contains(&r.group), "{}: no group '{}'", r.id, r.group);
            assert_eq!(normalize(r.id, r.params).as_deref(), Ok(r.params), "{}", r.id);
        }
        for g in GROUPS {
            assert!(RECIPES.iter().any(|r| r.group == *g), "nothing in '{g}'");
        }
    }

    /// Each icon is a small board with little to draw, so it is quick to make, shows a part of its board, draws
    /// something in it in both themes, and is not the picture of another puzzle.
    #[test]
    fn every_icon_draws() {
        let mut seen: Vec<(&str, Vec<f32>)> = Vec::new();
        for p in puzzles::all() {
            let id = p.id();
            let (play, [x, y, w, h], scale) = icon(id).unwrap_or_else(|e| panic!("{id}: {e}"));
            let (bw, bh) = play.game().size();
            assert!(w > 0.0 && h > 0.0 && x >= 0.0 && y >= 0.0, "{id}: an empty part");
            assert!(x + w <= bw + 1e-3 && y + h <= bh + 1e-3, "{id}: the part is off its {bw}x{bh} board");
            let mut canvas = Canvas::default();
            for theme in [&Theme::DARK, &Theme::LIGHT] {
                canvas.clear();
                play.game().draw(&View { x0: x, y0: y, x1: x + w, y1: y + h, scale }, theme, &mut canvas);
                assert!(canvas.cmds.len() > 40, "{id}: hardly anything is drawn");
            }
            // What it costs to make grows with the board and with what is drawn:
            // both stay small.
            assert!(bw * bh <= 400.0, "{id}: an icon of a {bw}x{bh} board");
            assert!(canvas.cmds.len() <= 5000, "{id}: {} numbers to draw", canvas.cmds.len());
            if let Some((other, _)) = seen.iter().find(|(_, cmds)| *cmds == canvas.cmds) {
                panic!("{id} looks like {other}");
            }
            seen.push((id, canvas.cmds));
        }
    }

    /// No two puzzles are shown by the same setup.
    #[test]
    fn no_recipe_twice() {
        for (i, a) in RECIPES.iter().enumerate() {
            for b in &RECIPES[i + 1..] {
                let setup = |r: &Recipe| (r.id, r.params, r.seed, r.play, r.crop);
                assert!(setup(a) != setup(b), "{} and {}", a.id, b.id);
            }
        }
    }

    /// A puzzle without a recipe still has a picture.
    #[test]
    fn without_a_recipe() {
        for id in ["akari", "sliding"] {
            let (play, part, _) = make(&fallback(find(id).unwrap())).unwrap();
            assert!(play.game().solved() && part[2] > 0.0, "{id}");
        }
        assert!(icon("nonsense").is_err());
    }

    /// Every recipe's play does something, so that a changed puzzle does not go unnoticed.
    #[test]
    fn no_idle_play() {
        for r in RECIPES.iter().filter(|r| !r.play.is_empty()) {
            let (play, ..) = icon(r.id).unwrap();
            assert!(play.game().epoch() > 0, "{}: '{}' does nothing", r.id, r.play);
        }
    }
}
