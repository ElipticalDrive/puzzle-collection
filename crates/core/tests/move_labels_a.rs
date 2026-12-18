//! The undo tree names the moves of the puzzles from Akari to Kurodoko.

use efpc_core::{Button, Command, Input, Play, Rng, generate};

/// Each with the number of different labels random play must at least show.
const LABELLED: &[&str] = &[
    "akari",
    "aquarium",
    "arrowpath",
    "battleships",
    "binairo",
    "boxpusher",
    "bridges",
    "calcudoku",
    "codebreaker",
    "cube",
    "dominosa",
    "fillomino",
    "fivecells",
    "flood",
    "futoshiki",
    "galaxies",
    "gems",
    "grouptable",
    "hanoi",
    "haunted",
    "heyawake",
    "hitori",
    "kakurasu",
    "kakuro",
    "killer",
    "knightstour",
    "kurodoko",
];

#[test]
fn every_move_of_random_play_has_a_short_label() {
    for &id in LABELLED {
        let desc = generate(id, "", "labels").unwrap();
        let mut play = Play::new(id, "", "labels", &desc).unwrap();
        let mut rng = Rng::new(1);
        let mut seen = 0;
        for step in 0..3000 {
            let (w, h) = play.game().size();
            let mut point = || (rng.below(1000) as f32 / 1000.0 * w, rng.below(1000) as f32 / 1000.0 * h);
            let ((x, y), (to_x, to_y)) = (point(), point());
            let button = if step % 3 == 0 { Button::Right } else { Button::Left };
            play.input(&Input::Down { x, y, button });
            // Some puzzles move by drags, some by keys.
            if step % 2 == 0 {
                play.input(&Input::Drag { x: to_x, y: to_y, button });
                play.input(&Input::Up { x: to_x, y: to_y, button });
            } else {
                play.input(&Input::Up { x, y, button });
            }
            let keys = "123456789abwsdx\r";
            play.input(&Input::Key(keys.as_bytes()[rng.below(keys.len())] as u32));
            if step % 50 == 49 {
                for row in play.game().history().iter().skip(1) {
                    let label = play.game().node_label(row.node);
                    assert!(!label.is_empty() && !label.starts_with("Move "), "{id}: {label:?}");
                    // A drag's entry adds how many moves follow the first.
                    let first = label.split(" and ").next().unwrap();
                    assert!(first.len() <= 32, "{id}: {label:?}");
                    seen += 1;
                }
                // A fresh start once the game is won, where nothing moves.
                if play.game().solved() {
                    play.command(Command::Restart);
                }
            }
        }
        assert!(seen > 20, "{id}: {seen} moves");
    }
}
