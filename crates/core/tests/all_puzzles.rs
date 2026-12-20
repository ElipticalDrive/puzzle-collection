//! The harness every puzzle must pass, whatever its rules. A new puzzle is
//! covered the moment it is registered in `puzzles::all`.

use efpc_core::{
    Button, Canvas, Command, Input, Params, Play, Rng, Row, SOLVE_ENTRIES, Saved, Theme, View, catalog_json, find,
    generate, key, load, puzzles,
};

mod forms;

fn snapshot(game: &dyn efpc_core::Game) -> (Vec<u32>, Vec<u8>) {
    snapshot_by(game, |view, theme, canvas| game.draw(view, theme, canvas))
}

fn snapshot_by(game: &dyn efpc_core::Game, draw: impl Fn(&View, &Theme, &mut Canvas)) -> (Vec<u32>, Vec<u8>) {
    let (w, h) = game.size();
    let mut canvas = Canvas::default();
    // Whole board at a playable scale, then far zoomed out (level of detail).
    draw(&View { x0: -1.0, y0: -1.0, x1: w + 1.0, y1: h + 1.0, scale: 32.0 }, &Theme::LIGHT, &mut canvas);
    draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 0.4 }, &Theme::DARK, &mut canvas);
    assert!(!canvas.cmds.is_empty(), "nothing drawn");
    assert!(canvas.cmds.iter().all(|v| v.is_finite()), "non-finite draw command");
    (canvas.cmds.iter().map(|v| v.to_bits()).collect(), canvas.text)
}

/// The last move's animation ends in exactly what `draw` gives, and on the
/// way there it costs about as much.
fn check_motion(game: &dyn efpc_core::Game, ctx: &str) {
    let frame = |t: f32| snapshot_by(game, |view, theme, canvas| game.draw_anim(view, theme, canvas, t));
    let rest = snapshot(game);
    assert_eq!(frame(1.0), rest, "{ctx}: the animation does not end in the board at rest");
    for t in [0.0, 0.5] {
        let cmds = frame(t).0.len();
        assert!(cmds <= 2 * rest.0.len() + 2000, "{ctx}: {cmds} values at {t}, {} at rest", rest.0.len());
    }
}

/// Every (puzzle, parameter string) worth testing: defaults and presets
/// small enough to run in a test.
fn cases() -> Vec<(&'static str, String)> {
    // Untangle's other space: its presets all have the default.
    let mut out = vec![("untangle", "space=box".to_string())];
    for p in puzzles::all() {
        out.push((p.id(), String::new()));
        for (_, preset) in p.presets() {
            let params = Params::parse(p.params(), preset).expect("preset parses");
            let area = ["w", "h"]
                .iter()
                .map(|k| if p.params().iter().any(|s| s.key == *k) { params.get(k) } else { 1 })
                .product::<i64>();
            if area <= 40_000 {
                out.push((p.id(), preset.to_string()));
            }
        }
    }
    out
}

#[test]
fn catalog_lists_every_puzzle_with_sane_metadata() {
    let json = catalog_json();
    let mut ids = std::collections::HashSet::new();
    for p in puzzles::all() {
        assert!(ids.insert(p.id()), "duplicate id {}", p.id());
        assert!(p.id().chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "id {}", p.id());
        assert!(json.contains(&format!("\"id\":\"{}\"", p.id())));
        assert!(!p.name().is_empty() && !p.blurb().is_empty() && !p.help().is_empty());
        assert!(!p.presets().is_empty(), "{} has no presets", p.id());
        for (name, preset) in p.presets() {
            let parsed = Params::parse(p.params(), preset).unwrap_or_else(|e| panic!("{} preset {name}: {e}", p.id()));
            assert_eq!(&parsed.encode(), preset, "{} preset {name} is not in canonical form", p.id());
        }
    }
}

#[test]
fn generation_is_deterministic() {
    for (id, params) in cases() {
        let a = generate(id, &params, "seed-1").unwrap();
        assert_eq!(a, generate(id, &params, "seed-1").unwrap(), "{id} {params}");
        assert_ne!(a, generate(id, &params, "seed-2").unwrap(), "{id} {params}: seed ignored");
    }
}

#[test]
fn solve_undo_redo_restart() {
    for (id, params) in cases() {
        for seed in ["a", "b", "c"] {
            let ctx = format!("{id} [{params}] seed {seed}");
            let desc = generate(id, &params, seed).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            let mut game = load(id, &desc).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            let start = snapshot(&*game);
            assert!(!game.solved(), "{ctx}: starts solved");
            assert!(!game.can_undo() && !game.can_redo(), "{ctx}");
            assert!(!game.status().is_empty(), "{ctx}");

            assert!(game.solve(), "{ctx}");
            assert!(game.solved(), "{ctx}: solve did not solve");
            assert_eq!(game.anim_ms(), 0, "{ctx}: solving is a bulk move and has no motion");
            check_motion(&*game, &ctx);
            let solved = snapshot(&*game);
            assert!(!game.solve(), "{ctx}: solving twice");

            let mut entries = 0;
            while game.undo() {
                entries += 1;
            }
            assert!((1..=SOLVE_ENTRIES).contains(&entries), "{ctx}: {entries} entries");
            assert!(entries == 1 || STEPWISE.contains(&id), "{ctx}: not in STEPWISE");
            assert!(!game.solved(), "{ctx}");
            assert_eq!(snapshot(&*game), start, "{ctx}: undo of solve");
            assert!(
                entries > 1 || STEPWISE.contains(&id) || game.anim_ms() == 0,
                "{ctx}: undoing a solve has no motion"
            );
            for _ in 0..entries {
                assert!(!game.solved() && game.redo(), "{ctx}");
            }
            assert!(game.solved() && !game.can_redo(), "{ctx}");
            assert_eq!(snapshot(&*game), solved, "{ctx}: redo of solve");
            assert!(game.restart(), "{ctx}");
            assert_eq!(snapshot(&*game), start, "{ctx}: restart");
        }
    }
}

/// The puzzles that solve step by step (`Rules::solve_steps`).
/// One id per line, sorted: workers add lines and the file merges by union.
#[rustfmt::skip]
const STEPWISE: &[&str] = &[
    "akari",
    "aquarium",
    "arrowpath",
    "battleships",
    "beamsums",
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
    "lights",
    "lits",
    "longestrun",
    "magnets",
    "map",
    "masyu",
    "mines",
    "mosaic",
    "nearestcorner",
    "nonogram",
    "norinori",
    "numberlink",
    "numberpath",
    "nurikabe",
    "pegs",
    "pipes",
    "raydeduction",
    "ripple",
    "rowshift",
    "samegame",
    "shikaku",
    "sidelengths",
    "skyscrapers",
    "slants",
    "slidepipes",
    "sliding",
    "slidingblocks",
    "slither",
    "starbattle",
    "sudoku",
    "suguru",
    "tapa",
    "tents",
    "thermometers",
    "tracks",
    "tubesort",
    "twiddle",
    "untangle",
    "yajilin",
];

/// How many times undo can be pressed, found out on a copy.
fn entries(play: &Play, desc: &[u8]) -> usize {
    let mut copy = Saved::parse(&play.save()).unwrap().resume(desc).unwrap();
    std::iter::from_fn(|| copy.command(Command::Undo).then_some(())).count()
}

fn click(play: &mut Play, rng: &mut Rng) {
    let (w, h) = play.game().size();
    let (x, y) = (rng.below(1000) as f32 / 1000.0 * w, rng.below(1000) as f32 / 1000.0 * h);
    let button = if rng.below(3) == 0 { Button::Right } else { Button::Left };
    play.input(&Input::Down { x, y, button });
    play.input(&Input::Up { x, y, button });
}

/// Solving goes from where the player is: what is right stays, and what is
/// wrong is put right in a step each.
#[test]
fn solving_is_a_step_for_each_thing_wrong() {
    for &id in STEPWISE {
        let desc = generate(id, "", "steps").unwrap();
        let mut play = Play::new(id, "", "steps", &desc).unwrap();
        let mut rng = Rng::new(3);
        assert!(play.command(Command::Solve) && play.game().solved(), "{id}");
        let all = entries(&play, &desc);
        assert!(all > 1, "{id}: {all} step");
        assert_eq!(play.game().epoch() as usize, all, "{id}: a step is more than a move");

        // Half the way back there is half the way to go, by the same steps.
        let solved = snapshot(play.game());
        for _ in 0..all / 2 {
            play.command(Command::Undo);
        }
        let moving = [
            "sliding",
            "hanoi",
            "flood",
            "samegame",
            "tubesort",
            "pegs",
            "rowshift",
            "slidepipes",
            "twiddle",
            "cube",
            "boxpusher",
            "slidingblocks",
            // A click does not move a point, or does nothing once the game is won.
            "untangle",
            "codebreaker",
            "raydeduction",
        ]
        .contains(&id);
        assert!(play.command(Command::Solve), "{id}");
        assert!(moving || entries(&play, &desc) == all, "{id}: {} and not {all}", entries(&play, &desc));
        assert!(moving || snapshot(play.game()) == solved, "{id}: another solution");

        // A click that spoils the solution spoils one thing, or the two a domino lies on.
        let mut spoilt = 0;
        for _ in 0..300 {
            if moving {
                break;
            }
            let before = entries(&play, &desc);
            click(&mut play, &mut rng);
            let after = entries(&play, &desc);
            if !play.game().solved() && after == before + 1 {
                assert!(play.command(Command::Solve) && play.game().solved(), "{id}");
                let steps = entries(&play, &desc) - after;
                assert!(steps == 1 || (id == "dominosa" && steps == 2), "{id}: {steps} steps for one click");
                spoilt += 1;
            }
            if spoilt == 8 {
                break;
            }
        }
        assert!(moving || spoilt > 0, "{id}: no click spoilt the solution");

        // Half played, some of it wrong.
        for seed in 0..6 {
            let ctx = format!("{id} {seed}");
            let mut play = Play::new(id, "", "steps", &desc).unwrap();
            play.command(Command::Solve);
            for _ in 0..all / 2 {
                play.command(Command::Undo);
            }
            let mut rng = Rng::new(seed);
            for _ in 0..12 {
                click(&mut play, &mut rng);
            }
            // Leaves nothing selected or lifted, which is no part of a move.
            assert!(play.command(Command::Undo) && play.command(Command::Redo), "{ctx}");
            if play.game().solved() {
                continue;
            }
            let (shown, status, before) = (snapshot(play.game()), play.game().status(), entries(&play, &desc));
            let epoch = play.game().epoch();
            assert!(play.command(Command::Solve) && play.game().solved(), "{ctx}");
            let steps = (play.game().epoch() - epoch) as usize;
            assert_eq!(entries(&play, &desc), before + steps, "{ctx}");
            assert!(moving || steps <= all / 2 + 2 * 12, "{ctx}: {steps} steps");
            assert_eq!(play.game().anim_ms(), 0, "{ctx}");

            let mut back = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
            assert_eq!(face(&back), face(&play), "{ctx}: resumed");
            for k in 0..steps {
                assert!(play.command(Command::Undo) && back.command(Command::Undo), "{ctx}");
                assert!(!play.game().solved() || k + 1 < steps, "{ctx}");
                if k % 5 == 0 {
                    assert_eq!(face(&back), face(&play), "{ctx}: {k} undone");
                }
            }
            assert_eq!((snapshot(play.game()), play.game().status()), (shown, status), "{ctx}: all undone");
            assert_eq!(face(&back), face(&play), "{ctx}: all undone");
        }
    }
}

/// With more steps than entries each entry holds its share of them.
#[test]
fn long_ways_are_undone_in_runs() {
    for (id, params) in [
        ("nonogram", "w=80,h=60"),
        ("sudoku", "bw=8,bh=8"),
        ("mosaic", "w=70,h=50"),
        ("slither", "w=60,h=60"),
        ("pipes", "w=60,h=50"),
        ("sliding", "w=12,h=12"),
        ("hanoi", "discs=12"),
    ] {
        let desc = generate(id, params, "long").unwrap();
        let mut play = Play::new(id, params, "long", &desc).unwrap();
        let start = snapshot(play.game());
        assert!(play.command(Command::Solve) && play.game().solved(), "{id}");
        let solved = snapshot(play.game());
        let n = entries(&play, &desc);
        assert!((SOLVE_ENTRIES / 2..=SOLVE_ENTRIES).contains(&n), "{id}: {n} entries");
        // Half back, saved there and come back: the way on is the same.
        for _ in 0..n / 2 {
            play.command(Command::Undo);
        }
        let mut back = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
        assert_eq!(face(&back), face(&play), "{id}");
        assert_eq!((0..n).filter(|_| back.command(Command::Redo)).count(), n / 2, "{id}");
        assert!(back.game().solved() && snapshot(back.game()) == solved, "{id}");
        assert_eq!((0..n).filter(|_| play.command(Command::Undo)).count(), n - n / 2, "{id}");
        assert_eq!(snapshot(play.game()), start, "{id}");
    }
}

/// What solving the largest preset costs. Run with `--release -- --ignored --nocapture solving_the_largest`.
#[test]
#[ignore = "a measurement"]
fn solving_the_largest() {
    let largest = STEPWISE.iter().map(|&id| {
        let presets = find(id).unwrap().presets().iter().map(|p| p.1);
        (id, presets.max_by_key(|p| generate(id, p, "big").unwrap().len()).unwrap())
    });
    for (id, params) in largest.chain([("sliding", "w=100,h=100"), ("hanoi", "discs=20")]) {
        let mut game = load(id, &generate(id, params, "big").unwrap()).unwrap();
        let time = |f: &mut dyn FnMut()| {
            let start = std::time::Instant::now();
            f();
            start.elapsed().as_secs_f64() * 1e3
        };
        let solve = time(&mut || assert!(game.solve() && game.solved()));
        let steps = game.epoch();
        let undo = time(&mut || assert!(game.undo()));
        let restart = time(&mut || assert!(game.restart() || steps == 1));
        println!(
            "{id:>14} {steps:9} steps: solve {solve:8.1} ms, undo {undo:6.1} ms, restart {restart:8.1} ms  {params}"
        );
    }
}

/// Throw random input at each puzzle: nothing may panic, and undoing
/// everything must give back exactly the starting position.
#[test]
fn random_play_is_reversible() {
    // Animated kinds that did animate; checked at the end.
    let mut moved = std::collections::HashSet::new();
    for (id, params) in cases() {
        let ctx = format!("{id} [{params}]");
        let desc = generate(id, &params, "fuzz").unwrap();
        let mut game = load(id, &desc).unwrap();
        let (w, h) = game.size();
        let animated = find(id).unwrap().animated();
        assert_eq!((game.anim_ms(), game.epoch()), (0, 0), "{ctx}: motion before the first move");
        let tools = game.tools().len();
        let start_tool = game.tool();
        let start = snapshot(&*game);
        let mut rng = Rng::new(99);
        let point = |rng: &mut Rng| {
            // Mostly on the board, sometimes just off it.
            let x = rng.below(1200) as f32 / 1000.0 * (w + 2.0) - 1.5;
            let y = rng.below(1200) as f32 / 1000.0 * (h + 2.0) - 1.5;
            (x, y)
        };
        for step in 0..600 {
            let epoch = game.epoch();
            match rng.below(12) {
                0 => {
                    let keys = [
                        1,
                        2,
                        3,
                        4,
                        8,
                        13,
                        b' ' as u32,
                        b'0' as u32,
                        b'1' as u32,
                        b'5' as u32,
                        b'9' as u32,
                        b'a' as u32,
                    ];
                    game.input(&Input::Key(keys[rng.below(keys.len())]));
                }
                1 if tools > 0 => game.set_tool(rng.below(tools + 2)),
                2 => {
                    game.undo();
                }
                3 if step % 3 == 0 => {
                    let rows = game.history();
                    let gone = game.go_to(rows[rng.below(rows.len())].node);
                    assert!(!gone || game.anim_ms() == 0, "{ctx}: going to a node has no motion");
                }
                3 => {
                    game.redo();
                }
                _ => {
                    let button = [Button::Left, Button::Left, Button::Right, Button::Middle][rng.below(4)];
                    let (x, y) = point(&mut rng);
                    game.input(&Input::Down { x, y, button });
                    for _ in 0..rng.below(4) {
                        let (x, y) = point(&mut rng);
                        game.input(&Input::Drag { x, y, button });
                    }
                    let (x, y) = point(&mut rng);
                    game.input(&Input::Up { x, y, button });
                }
            }
            let ms = game.anim_ms();
            assert!(ms == 0 || (animated && (80..=200).contains(&ms)), "{ctx}: animated {animated}, {ms} ms");
            let fresh = ms > 0 && game.epoch() != epoch;
            if fresh {
                moved.insert(id);
            }
            if step % 97 == 0 || (fresh && step % 7 == 0) {
                check_motion(&*game, &ctx);
                let _ = game.status();
            }
        }
        // A keyboard cursor is hidden by a press beside the board: in Untangle not by the
        // middle button, and the left one moves or lifts something in Gems and Hanoi.
        for button in [Button::Middle, Button::Right] {
            game.input(&Input::Down { x: -9.0, y: -9.0, button });
            game.input(&Input::Up { x: -9.0, y: -9.0, button });
        }
        game.restart();
        assert!(!game.can_undo(), "{ctx}");
        if tools > 0 {
            game.set_tool(start_tool);
        }
        assert_eq!(snapshot(&*game), start, "{ctx}: undoing everything did not restore the start");
        assert!(!game.solved(), "{ctx}");
    }
    for p in puzzles::all() {
        assert_eq!(p.animated(), moved.contains(p.id()), "{}: animated() against what play showed", p.id());
    }
}

#[test]
fn bad_descriptions_are_errors_not_panics() {
    for p in puzzles::all() {
        let desc = generate(p.id(), "", "x").unwrap();
        assert!(load(p.id(), &[]).is_err(), "{}: empty description accepted", p.id());
        for cut in [1, desc.len() / 2, desc.len() - 1] {
            // Must not panic; most truncations are detectable.
            let _ = load(p.id(), &desc[..cut]);
        }
        let mut rng = Rng::new(5);
        for _ in 0..200 {
            let mut bad = desc.clone();
            let i = rng.below(bad.len());
            bad[i] = rng.below(256) as u8;
            if let Ok(game) = load(p.id(), &bad) {
                snapshot(&*game);
            }
        }
    }
}

/// Everything the player can see of a game, at rest.
fn face(play: &Play) -> impl PartialEq + std::fmt::Debug + use<> {
    let g = play.game();
    (snapshot(g), g.status(), g.solved(), g.can_undo(), g.can_redo(), g.tool(), g.epoch())
}

/// Random play: clicks, strokes and bursts of small drags on and around the
/// board, keys, tools, commands, and views at changing scales.
fn play_at_random(play: &mut Play, rng: &mut Rng, steps: usize) {
    let (w, h) = play.game().size();
    let tools = play.game().tools().len();
    let point = |rng: &mut Rng| {
        let mut at = |size: f32| rng.below(100_000) as f32 / 100_000.0 * (size + 2.0) - 1.0;
        (at(w), at(h))
    };
    for _ in 0..steps {
        match rng.below(24) {
            0 => {
                let keys = [1, 2, 3, 4, 8, 13, 32, 48, 49, 50, 53, 57, 97, 0x1F9E9];
                play.input(&Input::Key(keys[rng.below(keys.len())]));
            }
            1 | 2 if tools > 0 => play.set_tool(rng.below(tools + 1)),
            3 | 4 => {
                play.command(Command::Undo);
            }
            5 => {
                play.command(Command::Redo);
            }
            6 if rng.below(8) == 0 => {
                play.command([Command::Restart, Command::Solve][rng.below(2)]);
            }
            7 => {
                // Looking at the board must not matter, except as `set_scale` says.
                let scale = [0.5, 3.7, 20.0, 64.0, 150.0][rng.below(5)];
                play.set_scale(scale);
                let mut canvas = Canvas::default();
                play.game().draw(&View { x0: 0.0, y0: 0.0, x1: 5.0, y1: 5.0, scale }, &Theme::DARK, &mut canvas);
            }
            k => {
                let button = [Button::Left, Button::Left, Button::Right, Button::Middle][rng.below(4)];
                let (mut x, mut y) = point(rng);
                play.input(&Input::Down { x, y, button });
                for _ in 0..[0, 0, 3, 12][rng.below(4)] {
                    (x, y) = if k % 2 == 0 {
                        point(rng)
                    } else {
                        (x + rng.below(100) as f32 / 99.0 - 0.5, y + rng.below(100) as f32 / 99.0 - 0.5)
                    };
                    play.input(&Input::Drag { x, y, button });
                }
                play.input(&Input::Up { x, y, button });
            }
        }
    }
}

/// The page holds the right button for a finger only where `right_drags`
/// says so: exactly the kinds where a right drag differs from a right click.
#[test]
fn right_drags_is_what_play_shows() {
    let mut dragged = std::collections::HashSet::new();
    for (id, params) in cases() {
        if dragged.contains(id) {
            continue;
        }
        let desc = generate(id, &params, "right").unwrap();
        let (mut click, mut drag) = (load(id, &desc).unwrap(), load(id, &desc).unwrap());
        let (w, h) = click.size();
        let mut rng = Rng::new(7);
        for _ in 0..150 {
            let mut at = || (rng.below(1000) as f32 / 1000.0 * w, rng.below(1000) as f32 / 1000.0 * h);
            // Something to clear, or to drag.
            let ((x, y), (tx, ty)) = (at(), at());
            let button = Button::Left;
            for game in [&mut click, &mut drag] {
                game.input(&Input::Down { x, y, button });
                game.input(&Input::Drag { x: tx, y: ty, button });
                game.input(&Input::Up { x: tx, y: ty, button });
            }
            let (x, y) = at();
            // Along a row or a column, as most strokes go.
            let (tx, ty) = if rng.below(2) == 0 { (x, rng.below(1000) as f32 / 1000.0 * h) } else { (w - x, y) };
            let button = Button::Right;
            for game in [&mut click, &mut drag] {
                game.input(&Input::Down { x, y, button });
            }
            click.input(&Input::Up { x, y, button });
            for k in 1..=8 {
                let t = k as f32 / 8.0;
                drag.input(&Input::Drag { x: x + (tx - x) * t, y: y + (ty - y) * t, button });
            }
            drag.input(&Input::Up { x: tx, y: ty, button });
            if snapshot(&*click) != snapshot(&*drag) {
                dragged.insert(id);
                break;
            }
        }
    }
    let wrong: Vec<_> = puzzles::all()
        .iter()
        .map(|p| p.id())
        .filter(|id| find(id).unwrap().right_drags() != dragged.contains(id))
        .collect();
    assert!(wrong.is_empty(), "right_drags() against what play showed: {wrong:?}");
}

/// The premise of saved games: what the player did, done again, gives the
/// same game, its history included.
#[test]
fn saved_games_resume_as_they_were_left() {
    for (id, params) in cases() {
        let desc = generate(id, &params, "save").unwrap();
        for round in 0..4 {
            let ctx = format!("{id} [{params}] round {round}");
            let mut play = Play::new(id, &params, "save", &desc).unwrap();
            let mut rng = Rng::new(round);
            play_at_random(&mut play, &mut rng, [1, 30, 200, 400][round as usize]);
            let save = play.save();
            let saved = Saved::parse(&save).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            assert_eq!((saved.id, saved.seed, saved.solved), (id, "save", play.game().solved()), "{ctx}");
            let mut back = saved.resume(&desc).unwrap_or_else(|e| panic!("{ctx}: {e}"));
            assert_eq!(face(&back), face(&play), "{ctx}: resumed");
            assert_eq!(back.save(), save, "{ctx}: saved again");

            // They go on alike, and their histories are the same.
            let mut again = Rng::new(100 + round);
            play_at_random(&mut play, &mut Rng::new(50 + round), 20);
            play_at_random(&mut back, &mut Rng::new(50 + round), 20);
            assert_eq!(face(&back), face(&play), "{ctx}: played on");
            for command in [Command::Undo, Command::Redo] {
                let mut n = 0;
                while play.command(command) {
                    assert!(back.command(command), "{ctx}: {command:?} {n}");
                    if again.below(40) == 0 {
                        assert_eq!(face(&back), face(&play), "{ctx}: {command:?} {n}");
                    }
                    n += 1;
                }
                assert!(!back.command(command), "{ctx}: more to {command:?}");
                assert_eq!(face(&back), face(&play), "{ctx}: after every {command:?}");
            }
        }
    }
}

/// The puzzles with the shared keyboard cursor (`efpc_core::Cursor`).
/// One id per line, sorted: workers add lines and the file merges by union.
#[rustfmt::skip]
/// Puzzles beside [`WITH_CURSOR`] whose arrows move something of their own
/// that the view follows.
const OWN_CURSOR: &[&str] = &["grouptable", "kakuro", "numberpath", "suguru", "untangle"];

/// The rectangle the client is told to keep in sight holds what the keyboard
/// drew, and only those puzzles that show a cursor give one.
#[test]
fn the_cursor_rectangle_holds_the_cursor() {
    let theme = Theme::LIGHT;
    for &p in puzzles::all() {
        let id = p.id();
        let desc = generate(id, "", "cursor").unwrap();
        let mut play = Play::new(id, "", "cursor", &desc).unwrap();
        assert_eq!(play.game().cursor_rect(), None, "{id}: before any key");
        let drawn = |play: &mut Play| {
            let (w, h) = play.game().size();
            let mut canvas = Canvas::default();
            play.game().draw(&View { x0: -1.0, y0: -1.0, x1: w + 1.0, y1: h + 1.0, scale: 40.0 }, &theme, &mut canvas);
            marks(&canvas.cmds, &theme)
        };
        let bare = drawn(&mut play);
        if id == "suguru" {
            // Its arrows move a selection that only the pointer makes: with
            // the eraser, on a blank cell.
            play.input(&Input::Key('0' as u32));
            let (w, h) = play.game().size();
            for i in 0..(w * h) as u32 {
                let (x, y) = ((i % w as u32) as f32 + 0.5, (i / w as u32) as f32 + 0.5);
                if play.game().cursor_rect().is_none() {
                    play.input(&Input::Down { button: Button::Left, x, y });
                    play.input(&Input::Up { button: Button::Left, x, y });
                }
            }
        }
        for code in [key::RIGHT, key::RIGHT, key::DOWN, key::DOWN, key::DOWN] {
            play.input(&Input::Key(code));
            let rect = play.game().cursor_rect();
            if !WITH_CURSOR.contains(&id) && !OWN_CURSOR.contains(&id) {
                assert_eq!(rect, None, "{id}");
                continue;
            }
            let [x0, y0, x1, y1] = rect.unwrap_or_else(|| panic!("{id}: no rectangle"));
            let new: Vec<_> = drawn(&mut play).into_iter().filter(|m| !bare.contains(m)).collect();
            assert!(!new.is_empty(), "{id}: nothing drawn for the cursor");
            for m in new {
                let inside = m[0] >= x0 - 0.15 && m[1] >= y0 - 0.15 && m[2] <= x1 + 0.15 && m[3] <= y1 + 0.15;
                assert!(inside, "{id}: drawn at {m:?}, the rectangle is {:?}", [x0, y0, x1, y1]);
            }
        }
    }
}

/// The boxes of the rectangles and lines in the colours a cursor is shown in.
fn marks(cmds: &[f32], theme: &Theme) -> Vec<[f32; 4]> {
    let ours = |c: f32| c as u32 == theme.accent || c as u32 == theme.accent_bg;
    let (mut i, mut found) = (0, Vec::new());
    while i < cmds.len() {
        let c = &cmds[i..];
        let length = match c[0] as u32 {
            1 => {
                if ours(c[5]) {
                    found.push([c[1], c[2], c[1] + c[3], c[2] + c[4]]);
                }
                6
            }
            2 => {
                if ours(c[6]) {
                    found.push([c[1].min(c[3]), c[2].min(c[4]), c[1].max(c[3]), c[2].max(c[4])]);
                }
                7
            }
            3 => 5,
            4 => 7,
            5 => {
                if ours(c[5]) {
                    found.push([c[1] - c[3], c[2] - c[3], c[1] + c[3], c[2] + c[3]]);
                }
                6
            }
            _ => 8,
        };
        i += length;
    }
    found
}

const WITH_CURSOR: &[&str] = &[
    "akari",
    "arrowpath",
    "beamsums",
    "binairo",
    "bridges",
    "dominosa",
    "fivecells",
    "galaxies",
    "heyawake",
    "hitori",
    "kakurasu",
    "kurodoko",
    "lights",
    "lits",
    "longestrun",
    "magnets",
    "map",
    "masyu",
    "mines",
    "mosaic",
    "nearestcorner",
    "nonogram",
    "norinori",
    "numberlink",
    "nurikabe",
    "pegs",
    "pipes",
    "rowshift",
    "samegame",
    "shikaku",
    "sidelengths",
    "slants",
    "slidingblocks",
    "slither",
    "starbattle",
    "tapa",
    "tents",
    "tracks",
    "tubesort",
    "twiddle",
    "yajilin",
];

/// The cursor is something to look at: it shows on a key, hides on a press,
/// is nothing to undo, and a game played with it is saved like any other.
#[test]
fn the_keyboard_cursor_is_not_part_of_the_game() {
    for &id in WITH_CURSOR {
        let desc = generate(id, "", "cursor").unwrap();
        let mut play = Play::new(id, "", "cursor", &desc).unwrap();
        let start = snapshot(play.game());
        assert!(play.input(&Input::Key(key::RIGHT)), "{id}");
        let shown = snapshot(play.game());
        assert_ne!(shown, start, "{id}: no cursor");
        assert!(play.input(&Input::Key(key::RIGHT)), "{id}");
        assert_ne!(snapshot(play.game()), shown, "{id}: the cursor did not move");
        assert!(!play.game().can_undo() && play.game().epoch() == 0, "{id}: moving the cursor is a move");

        // Over the whole board, with both keys on every cell.
        let (w, h) = play.game().size();
        for step in 0..(w * h) as usize {
            for code in [key::ENTER, 'x' as u32] {
                play.input(&Input::Key(code));
            }
            let along = if (step / w as usize).is_multiple_of(2) { key::RIGHT } else { key::LEFT };
            play.input(&Input::Key(if step % w as usize == w as usize - 1 { key::DOWN } else { along }));
        }
        // A rectangle takes two presses of Enter with no X between.
        if !play.game().can_undo() {
            play.input(&Input::Key(key::ENTER));
            play.input(&Input::Key(key::ENTER));
        }
        assert!(play.game().can_undo(), "{id}: keys play nothing");
        let back = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
        assert_eq!(face(&back), face(&play), "{id}: resumed");
        assert_eq!(back.save(), play.save(), "{id}: saved again");

        // Undoing leaves the cursor where it is; a press beside the board hides it.
        while play.command(Command::Undo) {}
        assert_ne!(snapshot(play.game()), start, "{id}: undo hid the cursor");
        assert!(play.input(&Input::Down { x: -3.0, y: -3.0, button: Button::Left }), "{id}: nothing to redraw");
        assert_eq!(snapshot(play.game()), start, "{id}: the press did not hide the cursor");
    }
}

/// A save made in the middle of a stroke comes back with the button let go.
#[test]
fn a_save_made_with_a_button_held_is_released() {
    for p in puzzles::all() {
        let desc = generate(p.id(), "", "held").unwrap();
        let mut play = Play::new(p.id(), "", "held", &desc).unwrap();
        let (w, h) = play.game().size();
        let button = Button::Left;
        play.input(&Input::Down { x: w * 0.4, y: h * 0.45, button });
        play.input(&Input::Drag { x: w * 0.6, y: h * 0.45, button });
        let back = Saved::parse(&play.save()).unwrap().resume(&desc).unwrap();
        play.input(&Input::Up { x: w * 0.6, y: h * 0.45, button });
        assert_eq!(face(&back), face(&play), "{}", p.id());
    }
}

/// Journals that are whole by their checksum but nonsense: errors or games, never a panic.
#[test]
fn nonsense_journals_do_not_panic() {
    let sum = |save: &mut [u8]| {
        let h = save[5..].iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
        save[1..5].copy_from_slice(&h.to_le_bytes());
    };
    for p in puzzles::all() {
        let desc = generate(p.id(), "", "bad").unwrap();
        let mut play = Play::new(p.id(), "", "bad", &desc).unwrap();
        let empty = play.save().len();
        let mut rng = Rng::new(8);
        play_at_random(&mut play, &mut rng, 40);
        let save = play.save();
        for _ in 0..100 {
            let mut bad = save.clone();
            let at = empty + rng.below(bad.len() - empty);
            bad[at] = rng.below(256) as u8;
            sum(&mut bad);
            let _ = Saved::parse(&bad).and_then(|s| s.resume(&desc).map(|_| ()));
        }
        // Another puzzle's id in an otherwise good save.
        let other = if p.id() == "map" { "pegs" } else { "map" };
        let mut foreign = vec![save[0], 0, 0, 0, 0, other.len() as u8];
        foreign.extend_from_slice(other.as_bytes());
        foreign.extend_from_slice(&save[6 + p.id().len()..]);
        sum(&mut foreign);
        assert!(Saved::parse(&foreign).and_then(|s| s.resume(&desc).map(|_| ())).is_err(), "{}", p.id());
    }
}

/// What a long game costs. Run with `--release -- --ignored --nocapture long_journals`.
#[test]
#[ignore = "a measurement"]
fn long_journals() {
    const EVENTS: usize = 100_000;
    let mut rows = Vec::new();
    for p in puzzles::all() {
        let desc = generate(p.id(), "", "long").unwrap();
        // Taps only, then strokes of 40 moves of up to 0.3 units, about 10 pixels.
        for (kind, drags) in [("taps", 0), ("strokes", 40)] {
            let mut play = Play::new(p.id(), "", "long", &desc).unwrap();
            let (w, h) = play.game().size();
            let mut rng = Rng::new(4);
            let button = Button::Left;
            for _ in 0..EVENTS / (drags + 2) {
                let (mut x, mut y) = (rng.below(1000) as f32 / 1000.0 * w, rng.below(1000) as f32 / 1000.0 * h);
                play.input(&Input::Down { x, y, button });
                let (dx, dy) = (rng.below(60) as f32 / 100.0 - 0.3, rng.below(60) as f32 / 100.0 - 0.3);
                for _ in 0..drags {
                    (x, y) = ((x + dx).clamp(0.0, w), (y + dy).clamp(0.0, h));
                    play.input(&Input::Drag { x, y, button });
                }
                play.input(&Input::Up { x, y, button });
            }
            let save = play.save();
            let start = std::time::Instant::now();
            Saved::parse(&save).unwrap().resume(&desc).unwrap();
            rows.push((start.elapsed().as_secs_f64() * 1e3, save.len(), p.id(), kind));
        }
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (ms, bytes, id, kind) in rows {
        println!("{id:>14} {kind:>7} {ms:9.1} ms {bytes:8} bytes");
    }
}

/// The first preset is the board a new player meets (`firstParams` in web/app.js).
#[test]
fn every_first_preset_is_a_fair_first_board() {
    for p in puzzles::all() {
        let id = p.id();
        let (name, preset) = p.presets()[0];
        let params = Params::parse(p.params(), preset).expect("preset parses");
        let get = |key: &str| params.get(key);
        let has = |key: &str| p.params().iter().any(|s| s.key == key);
        // Cells, or what stands for them where a board is not `w` by `h`.
        let cells = match id {
            // A full scramble of nine blocks takes many turns, and 4x4 is far longer.
            "twiddle" => 16,
            "codebreaker" => get("colours").pow(get("pegs") as u32),
            "dominosa" => (get("n") + 1) * (get("n") + 2),
            "hanoi" => 1 << get("discs"),
            "tubesort" => get("colours") * get("cap"),
            // Six points are untangled in a few drags.
            "untangle" => get("n") + 6,
            _ if has("w") => get("w") * get("h"),
            _ if has("bw") => (get("bw") * get("bh")).pow(2),
            _ => get("n").pow(2),
        };
        assert!(cells >= 16, "{id}: the first preset {name} is too small ({cells})");
        let start = std::time::Instant::now();
        generate(id, preset, "first").unwrap_or_else(|e| panic!("{id} {name}: {e}"));
        let took = start.elapsed();
        assert!(took.as_secs_f64() < 1.0, "{id}: the first preset {name} took {took:?}");
    }
}

/// The undo tree says what a move changed, in a form that `forms/mod.rs` lists
/// (and `label_fit.rs` so measures at its longest), and every form listed is
/// made: by random play, or else by the moves of `directed`.
#[test]
fn moves_have_names() {
    let forms = forms::forms();
    let mut made = std::collections::HashSet::new();
    for (id, params) in cases() {
        let (_, listed) = forms.iter().find(|(f, _)| *f == id).unwrap_or_else(|| panic!("{id}: no forms"));
        let listed: Vec<String> = listed.iter().map(|f| forms::shape(f)).collect();
        let desc = generate(id, &params, "names").unwrap();
        let mut play = Play::new(id, &params, "names", &desc).unwrap();
        let (mut rng, mut named) = (Rng::new(7), 0);
        if id == "pegs" {
            // A jump takes two clicks that random play seldom finds.
            jump_about(&mut play);
        }
        for _ in 0..40 {
            play_at_random(&mut play, &mut rng, 25);
            let game = play.game();
            for row in game.history() {
                let label = game.node_label(row.node);
                assert!(!label.is_empty() && !label.starts_with("Move "), "{id} {params}: {label:?}");
                assert!(label.chars().count() <= 32, "{id} {params}: {label:?}");
                if label != "Start" && !label.starts_with("Solve") {
                    let shape = forms::shape(&label);
                    assert!(listed.contains(&shape), "{id} {params}: {label:?} is not in forms/mod.rs");
                    made.insert((id, shape));
                    named += 1;
                }
            }
        }
        assert!(named > 0, "{id} {params}: no move was played");
    }
    for (id, label) in directed() {
        made.insert((id, forms::shape(&label)));
    }
    let never: Vec<String> = forms
        .iter()
        .flat_map(|(id, listed)| listed.iter().map(move |form| (*id, form)))
        .filter(|(id, form)| !made.contains(&(*id, forms::shape(form))))
        .map(|(id, form)| format!("{id}: {form}"))
        .collect();
    assert!(never.is_empty(), "listed in forms/mod.rs and made by no test: {never:#?}");
}

/// The labels of moves that random play does not come by, each played for.
fn directed() -> Vec<(&'static str, String)> {
    let start = |id: &str, params: &str| {
        let desc = generate(id, params, "directed").unwrap();
        Play::new(id, params, "directed", &desc).unwrap()
    };
    let last = |play: &Play| {
        let game = play.game();
        let here = game.history().into_iter().find(|row| row.flags & Row::HEAD != 0).unwrap();
        game.node_label(here.node)
    };
    let (button, mut out) = (Button::Left, Vec::new());

    // Three lines along the top. A press on the first takes it away and the
    // drag on from there the rest; undone while the button is still held, the
    // drag is a move of its own.
    let mut play = start("slither", "");
    let stroke = |play: &mut Play, undo: bool| {
        play.input(&Input::Down { x: 0.5, y: 0.0, button });
        if undo {
            play.command(Command::Undo);
        }
        // From one corner of the grid to another, the second two along.
        for x in [1.0, 3.0] {
            play.input(&Input::Drag { x, y: 0.0, button });
        }
        play.input(&Input::Up { x: 3.0, y: 0.0, button });
    };
    stroke(&mut play, false);
    stroke(&mut play, true);
    assert_eq!(last(&play), "2 edges cleared");
    out.push(("slither", last(&play)));

    // Every ray fired, so that a check has none left to show what is wrong;
    // then balls in the first cells, more each time, until the check says so.
    let mut play = start("raydeduction", "");
    let click = |play: &mut Play, x: f32, y: f32| {
        play.input(&Input::Down { x, y, button });
        play.input(&Input::Up { x, y, button });
    };
    let (w, h) = play.game().size();
    let (w, h) = (w as usize - 2, h as usize - 2);
    for i in 0..w {
        click(&mut play, i as f32 + 1.5, 0.5);
        click(&mut play, i as f32 + 1.5, h as f32 + 1.5);
    }
    for i in 0..h {
        click(&mut play, 0.5, i as f32 + 1.5);
        click(&mut play, w as f32 + 1.5, i as f32 + 1.5);
    }
    for i in 0..w * h {
        click(&mut play, (i % w) as f32 + 1.5, (i / w) as f32 + 1.5);
        play.input(&Input::Key(key::ENTER));
        if last(&play) == "marks checked: wrong" {
            out.push(("raydeduction", last(&play)));
            break;
        }
    }

    // A way crossed off a lantern by a drag with the right button, and allowed
    // again by another.
    let mut play = start("beamsums", "");
    let (button, (w, h)) = (Button::Right, play.game().size());
    for i in 0..w as usize * h as usize {
        let (x, y) = ((i % w as usize) as f32 + 0.5, (i / w as usize) as f32 + 0.5);
        for (to_x, to_y) in [(x - 1.0, y), (x + 1.0, y), (x, y - 1.0), (x, y + 1.0)] {
            for _ in 0..2 {
                play.input(&Input::Down { x, y, button });
                play.input(&Input::Drag { x: to_x, y: to_y, button });
                play.input(&Input::Up { x: to_x, y: to_y, button });
            }
            if last(&play).contains("maybe") {
                out.push(("beamsums", last(&play)));
            }
        }
    }

    // A Map Coloring drag painted every region it passed; saves from then still do.
    let line = include_str!("old_saves.txt").lines().find(|line| line.starts_with("01f5")).unwrap();
    let hex = line.split('\t').next().unwrap();
    let save: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    let saved = Saved::parse(&save).unwrap();
    let play = saved.resume(&generate(saved.id, saved.params, saved.seed).unwrap()).unwrap();
    out.push(("map", last(&play)));
    out
}

/// Click every cell followed by every cell two along a row or column from it.
fn jump_about(play: &mut Play) {
    let (w, h) = play.game().size();
    for y in 0..h as usize {
        for x in 0..w as usize {
            for (dx, dy) in [(2.0, 0.0), (-2.0, 0.0), (0.0, 2.0), (0.0, -2.0)] {
                for (x, y) in [(x as f32 + 0.5, y as f32 + 0.5), (x as f32 + 0.5 + dx, y as f32 + 0.5 + dy)] {
                    let button = Button::Left;
                    play.input(&Input::Down { x, y, button });
                    play.input(&Input::Up { x, y, button });
                }
            }
        }
    }
}
