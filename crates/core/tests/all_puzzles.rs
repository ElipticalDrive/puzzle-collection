//! The harness every puzzle must pass, whatever its rules. A new puzzle is
//! covered the moment it is registered in `puzzles::all`.

use efpc_core::{Button, Canvas, Input, Params, Rng, Theme, View, catalog_json, find, generate, load, puzzles};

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
    let mut out = Vec::new();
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

            assert!(game.undo(), "{ctx}");
            assert!(!game.solved(), "{ctx}");
            assert_eq!(snapshot(&*game), start, "{ctx}: undo of solve");
            assert_eq!(game.anim_ms(), 0, "{ctx}: undoing a solve has no motion");
            assert!(game.redo(), "{ctx}");
            assert!(game.solved(), "{ctx}");
            assert_eq!(snapshot(&*game), solved, "{ctx}: redo of solve");
            assert!(game.restart(), "{ctx}");
            assert_eq!(snapshot(&*game), start, "{ctx}: restart");
        }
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
