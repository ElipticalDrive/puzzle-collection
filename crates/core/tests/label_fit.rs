//! No row of the undo tree passes the menu's width on any board: every form a
//! puzzle's labels take (`forms/mod.rs`), at the largest numbers its parameters
//! allow. `all_puzzles.rs` sees that random play shows no other form.

use efpc_core::history::{LABEL, fit};
use efpc_core::puzzles::all;
use efpc_core::{Button, Input, Kind, Play, Writer};

mod forms;

#[test]
fn every_form_of_label_fits_every_board() {
    let cell = [("A", "r3000c2999"), ("B", "r3000c3000"), ("C", "r2999c2999"), ("D", "r2999c3000")];
    let mut listed = Vec::new();
    for (id, forms) in forms::forms() {
        listed.push(id);
        for form in forms {
            let mut text = form.clone();
            for (name, at) in cell {
                // A name stands alone or in a pair.
                let words: Vec<String> = text
                    .split(' ')
                    .map(|w| w.split('-').map(|p| if p == name { at } else { p }).collect::<Vec<_>>().join("-"))
                    .collect();
                text = words.join(" ");
            }
            // The moves a stroke can add to its first: up to all the history holds.
            for more in [0, 1, 999, 999_999, 4_000_000] {
                let label = fit(&text, more);
                assert!(label.chars().count() <= LABEL, "{id}: {label:?}");
                assert!(!label.contains('…'), "{id}: {text:?} and {more} is cut: {label:?}");
                // Only "at" and a second cell of a pair may give way.
                let words: Vec<&str> = label.split(' ').collect();
                for word in text.split(' ').filter(|w| *w != "at" && !cell.iter().any(|(_, at)| w.contains(at))) {
                    assert!(words.contains(&word), "{id}: {text:?} and {more} loses {word:?}: {label:?}");
                }
            }
        }
    }
    let mut ids: Vec<&str> = all().iter().map(|p| p.id()).collect();
    ids.sort_unstable();
    listed.sort_unstable();
    assert_eq!(listed, ids);
    // What the cells above stand for.
    for puzzle in all() {
        for spec in puzzle.params() {
            if let (Kind::Int { max, .. }, "w" | "h") = (spec.kind, spec.key) {
                assert!(max <= 3000, "{}: {max}", puzzle.id());
            }
        }
    }
}

/// The labels with a number in them, at the largest numbers the parameters
/// allow; `max` gives a parameter's largest value.
fn largest(id: &str, max: &dyn Fn(&str) -> i64) -> Vec<String> {
    let area = || max("w") * max("h");
    let edges = || 2 * area() + max("w") + max("h");
    let strokes = |n: i64| ["lines drawn", "crosses", "edges cleared"].map(|done| format!("{n} {done}")).to_vec();
    let square = |n: i64| vec![format!("r{n}c{n} = {n}"), format!("r{n}c{n} cleared")];
    match id {
        "arrowpath" => vec![format!("{} links cut", area())],
        "binairo" => vec!["r3000c3000 colour 2".into()],
        "bridges" => vec![format!("bridge r3000c2999-r3000c3000 x{}", max("max"))],
        "calcudoku" | "futoshiki" | "skyscrapers" => square(max("n")),
        "codebreaker" => vec![
            format!("hole {} cleared", max("pegs")),
            format!("hole {} colour {}", max("pegs"), max("colours")),
            format!("guess {}", max("guesses")),
        ],
        "dominosa" => {
            // n + 1 rows of n + 2 cells.
            let (r, c) = (max("n") + 1, max("n") + 2);
            ["remove", "domino", "cross", "uncross"]
                .iter()
                .flat_map(|w| [format!("{w} r{}c{c}-r{r}c{c}", r - 1), format!("{w} r{r}c{}-r{r}c{c}", c - 1)])
                .collect()
        }
        "fillomino" => vec![format!("r3000c3000 = {}", area())],
        "flood" => vec![format!("fill colour {}", max("c"))],
        "grouptable" => {
            let n = max("n");
            let last = char::from(b'a' + n as u8 - 1);
            vec![format!("r{n}c{n} = {last}"), format!("r{n}c{n} cleared")]
        }
        "hanoi" => vec![format!("peg {0} to {0}", max("pegs"))],
        "kakuro" | "ripple" | "suguru" => vec!["r3000c3000 = 9".into()],
        "killer" | "sudoku" => {
            let n = max("bw") * max("bh");
            let mut out = square(n);
            out.push(format!("r{n}c{n} note {n}"));
            if id == "killer" {
                out.push(format!("r{n}c{n} notes"));
            }
            out
        }
        "map" => vec![
            format!("r3000c3000 colour {}", max("c")),
            format!("{} regions painted", max("n")),
            format!("{} regions cleared", max("n")),
        ],
        "masyu" | "nearestcorner" | "slither" => strokes(edges()),
        "mines" => vec![format!("{} cells opened", area())],
        // A pair has two cells at least, and a long path leaves the others theirs:
        // the highest number with one cell, and the longest path below a million.
        "numberlink" => vec![
            format!("path {}: 1 cell", area() / 2),
            format!("path 999999: {} cells", area()),
            format!("path 999999: {} erased", area()),
            format!("path {} redrawn", area() / 2),
            format!("path {} joined", area() / 2),
        ],
        "numberpath" => vec![format!("r3000c3000 = {}", area())],
        "raydeduction" => {
            let n = max("w").max(max("h"));
            ["top", "bottom", "left", "right"]
                .iter()
                .flat_map(|side| {
                    ["check: ray X", "ray X fired", "ray X taken back"].map(|f| f.replace('X', &format!("{side} {n}")))
                })
                .collect()
        }
        "rowshift" => {
            let (w, h) = (max("w"), max("h"));
            vec![
                format!("row {h} left {}", w - 1),
                format!("row {h} right {}", w - 1),
                format!("column {w} up {}", h - 1),
                format!("column {w} down {}", h - 1),
            ]
        }
        "samegame" => vec![
            format!("{} from column {}", area(), max("w")),
            format!("{} from columns {}-{}", area(), max("w") - 1, max("w")),
        ],
        "shikaku" | "sidelengths" => {
            let (w, h) = (max("w"), max("h"));
            vec![format!("{w}x{h} at r{h}c{w}"), format!("{w}x{h} at r{h}c{w} removed")]
        }
        "slidepipes" => {
            let (w, h) = (max("w"), max("h"));
            vec![
                format!("row {h} left {}", w - 1),
                format!("row {h} right {}", w - 1),
                format!("column {w} up {}", h - 1),
                format!("column {w} down {}", h - 1),
            ]
        }
        "sliding" => ["left", "right", "up", "down"]
            .iter()
            .flat_map(|way| [format!("{} tiles {way}", max("w") - 1), format!("tile {} {way}", area() - 1)])
            .collect(),
        "thermometers" => {
            vec![format!("r3000c3000 empty above {}", max("h") - 1), format!("r3000c3000 filled to {}", max("h"))]
        }
        "tracks" | "yajilin" => vec![format!("{} edges changed", edges())],
        "tubesort" => vec![format!("tube {0} to {0}", max("colours") + max("spare"))],
        "untangle" => ["left", "right", "up", "down", "up-left", "up-right", "down-left", "down-right"]
            .iter()
            .map(|way| format!("point {} {way}", max("n")))
            .collect(),
        _ => Vec::new(),
    }
}

/// The numbers of a label, in order.
fn numbers(label: &str) -> Vec<i64> {
    label.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
}

/// The numbers `forms/mod.rs` writes are no less than the parameters allow, so
/// the test above measures every form at its longest.
#[test]
fn the_listed_numbers_reach_the_parameters_limits() {
    let forms = forms::forms();
    for puzzle in all() {
        let id = puzzle.id();
        let max = |key: &str| match puzzle.params().iter().find(|s| s.key == key).map(|s| s.kind) {
            Some(Kind::Int { max, .. }) => max,
            _ => panic!("{id}: no whole number {key:?}"),
        };
        let (_, listed) = forms.iter().find(|(f, _)| *f == id).unwrap();
        let bounds = largest(id, &max);
        for bound in &bounds {
            let shape = forms::shape(bound);
            let same: Vec<&String> = listed.iter().filter(|f| forms::shape(f) == shape).collect();
            // Cells stand as A to D or as numbers; the shape takes both.
            let reached = same.iter().any(|f| {
                let (have, need) = (numbers(f), numbers(bound));
                !f.contains(|c: char| c.is_ascii_uppercase()) && have.iter().zip(&need).all(|(h, n)| h >= n)
                    || f.contains(|c: char| c.is_ascii_uppercase())
                        && have.iter().rev().zip(need.iter().rev()).all(|(h, n)| h >= n)
            });
            assert!(reached, "{id}: {bound:?} is not listed at that size: {same:?}");
        }
        // No form with a number is left without its bound.
        for form in listed.iter().filter(|f| !numbers(f).is_empty()) {
            let shape = forms::shape(form);
            assert!(bounds.iter().any(|b| forms::shape(b) == shape), "{id}: no bound for {form:?}");
        }
    }
}

/// A move on the largest board of three puzzles whose labels name a cell, with
/// four digits in each coordinate. The boards are written out, not generated.
#[test]
fn a_move_on_the_largest_board_is_labelled() {
    let board = |w: u64, h: u64| {
        let mut desc = Writer::new();
        desc.var(w);
        desc.var(h);
        (desc, (w * h) as usize)
    };
    let click = |id: &str, desc: Writer, x: f32, y: f32, button| {
        let mut play = Play::new(id, "", "large", &desc.0).unwrap();
        play.input(&Input::Down { x, y, button });
        play.input(&Input::Up { x, y, button });
        let game = play.game();
        let label = game.history().last().map(|row| game.node_label(row.node)).unwrap();
        assert!(label.chars().count() <= LABEL, "{id}: {label:?}");
        label
    };

    // Mines everywhere but around the start, the second cell of the second row.
    let (mut desc, n) = board(3000, 3000);
    desc.var(1);
    desc.var(1);
    let mut mines = vec![255u8; n.div_ceil(8)];
    for y in 0..3 {
        for x in 0..3 {
            let i = y * 3000 + x;
            mines[i / 8] &= !(1 << (i % 8));
        }
    }
    desc.bytes(&mines);
    assert_eq!(click("mines", desc, 2999.5, 2998.5, Button::Right), "r2999c3000 flagged");

    // No circles and no solution.
    let (mut desc, n) = board(2000, 2000);
    desc.bytes(&vec![0; 2 * n.div_ceil(8) + n.div_ceil(4)]);
    // Between the last two cells of the last row.
    assert_eq!(click("masyu", desc, 1999.0, 1999.5, Button::Right), "cross r2000c1999-r2000c2000");

    // The loop of the solution goes round the first cell; no clue shows.
    let (mut desc, n) = board(1500, 1500);
    let mut inside = vec![0u8; n.div_ceil(8)];
    inside[0] = 1;
    desc.bytes(&inside);
    desc.bytes(&vec![0; n.div_ceil(8)]);
    assert_eq!(click("slither", desc, 1499.5, 1499.05, Button::Left), "line above r1500c1500");
}

#[test]
fn a_long_label_is_shortened_as_little_as_will_do() {
    let case = |text: &str, more, short: &str| assert_eq!(fit(text, more), short);
    case("r1c1 lamp", 0, "r1c1 lamp");
    case("r1c1 marked empty", 99, "r1c1 marked empty and 99 more");
    case("bridge r10c10-r10c15 x2", 12, "bridge r10c10-r10c15 x2 +12");
    case("bridge r1000c1000-r1000c1005 x2", 12, "bridge r1000c1000-c1005 x2 +12");
    case("no wall r1000c1000-r1001c1000", 12345, "no wall r1000c1000-r1001 +12345");
    case("bridge r1000c1000-r1000c1005 x2", 999_999, "bridge r1000c1000-c1005 x2 +999k");
    case("12x12 at r1000c1000 removed", 12345, "12x12 at r1000c1000 removed +12k");
    case("2000x2000 at r3000c2999 removed", 99, "2000x2000 r3000c2999 removed +99");
    case("r3000c2999 empty above 2999", 999_999, "r3000c2999 empty above 2999");
    case("cross right of r1500c1500", 999_999, "cross right of r1500c1500 +999k");
    case("r1000c1000 to r1002c1002", 4_000_000, "r1000c1000 to r1002c1002 +4M");
    case("a move told at far too great a length", 0, "a move told far too great a len…");
}
