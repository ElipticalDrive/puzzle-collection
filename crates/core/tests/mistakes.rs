//! What the Mistake button goes to, on real boards: all that a board marks in
//! the error colours, and nothing else.

use efpc_core::{Button, Canvas, Command, Game, Input, Look, Mistake, Play, Rng, Theme, View, find, generate, puzzles};

/// Every mistake of the board, as pressing the button goes through them.
fn all(game: &dyn Game) -> Vec<Mistake> {
    let (mut out, mut window, mut after) = (Vec::new(), 0, None);
    loop {
        match game.mistake(window, after, 2) {
            Look::Found(m) => {
                assert_eq!(game.still_mistake(&m), Some(m), "found again where it is");
                (window, after) = (m.window, Some(m.first));
                out.push(m);
            }
            Look::GoOn(k) => (window, after) = (k, None),
            Look::End => return out,
        }
    }
}

/// The whole board in full detail.
fn drawn(game: &dyn Game) -> Canvas {
    let (w, h) = game.size();
    let mut canvas = Canvas::default();
    let view = View { x0: -1.0, y0: -1.0, x1: w + 1.0, y1: h + 1.0, scale: 48.0 };
    game.draw(&view, &Theme::LIGHT, &mut canvas);
    canvas
}

fn red(game: &dyn Game) -> Vec<[f32; 4]> {
    let ours = |c: u32| c == Theme::LIGHT.err || c == Theme::LIGHT.err_bg;
    drawn(game).boxes().filter(|b| ours(b.0)).map(|b| b.1).collect()
}

fn holds(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] <= b[0] + 0.01 && a[1] <= b[1] + 0.01 && a[2] >= b[2] - 0.01 && a[3] >= b[3] - 0.01
}

fn start(id: &str, params: &str, seed: &str) -> Play {
    Play::new(id, params, seed, &generate(id, params, seed).unwrap()).unwrap()
}

fn click(play: &mut Play, x: f32, y: f32, button: Button) {
    play.input(&Input::Down { x, y, button });
    play.input(&Input::Up { x, y, button });
}

/// A move or a few of them, of any kind: clicks, drags between cells beside
/// each other, keys, tools, undo.
fn step(play: &mut Play, rng: &mut Rng) {
    let (w, h) = play.game().size();
    let tools = play.game().tools().len();
    let (x, y) = (rng.below(1000) as f32 / 1000.0 * w, rng.below(1000) as f32 / 1000.0 * h);
    let button = [Button::Left, Button::Left, Button::Left, Button::Right][rng.below(4)];
    match rng.below(12) {
        0 => {
            play.command(Command::Undo);
        }
        1 => {
            play.input(&Input::Key([13, 49, 50, 51, 120, 1, 2, 3, 4][rng.below(9)]));
        }
        2 if tools > 0 => play.set_tool(rng.below(tools)),
        3..=7 => {
            play.input(&Input::Down { x, y, button });
            let (mut x, mut y) = (x, y);
            for _ in 0..rng.below(5) + 1 {
                let (dx, dy) = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)][rng.below(4)];
                (x, y) = (x + dx, y + dy);
                play.input(&Input::Drag { x, y, button });
            }
            play.input(&Input::Up { x, y, button });
        }
        _ => click(play, x, y, button),
    }
}

/// These use red for other things too: what is found must be drawn red, but
/// not all that is red is found.
const OTHER_REDS: &[&str] = &["beamsums", "codebreaker", "gems", "mines", "slidepipes", "slidingblocks", "untangle"];

/// A play that comes to a mistake in the puzzles where random moves do not.
fn lead(id: &str, play: &mut Play) {
    let (w, h) = play.game().size();
    let cells = |w: usize, h: usize| (0..w * h).map(move |i| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5));
    match id {
        // Every ray fired, then marks in the first cells until a check says
        // that they are wrong.
        "raydeduction" => {
            for (x, y) in
                cells(w as usize, h as usize).filter(|&(x, y)| x < 1.0 || y < 1.0 || x > w - 1.0 || y > h - 1.0)
            {
                click(play, x, y, Button::Left);
            }
            for (x, y) in cells(w as usize - 2, h as usize - 2) {
                click(play, x + 1.0, y + 1.0, Button::Left);
                play.input(&Input::Key(13));
                if !red(play.game()).is_empty() {
                    break;
                }
            }
        }
        // Links between any two cells, until a path's numbers disagree.
        "arrowpath" => {
            let mut rng = Rng::new(5);
            for _ in 0..4000 {
                let mut at = || (rng.below(w as usize) as f32 + 0.5, rng.below(h as usize) as f32 + 0.5);
                let ((x, y), (tx, ty), button) = (at(), at(), Button::Left);
                play.input(&Input::Down { x, y, button });
                play.input(&Input::Up { x: tx, y: ty, button });
                if !red(play.game()).is_empty() {
                    break;
                }
            }
        }
        // A tour of all squares that does not come back to its start: on to
        // the square with the fewest ways on, until one gets through.
        "knightstour" => {
            let params = "w=6,h=6,closed=on,holes=0,given=start";
            *play = start(id, params, "lead");
            let n = texts(play.game()).into_iter().find(|t| t.2 == "N").expect("the knight");
            let first = (n.0 as i32, n.1 as i32);
            let mut rng = Rng::new(1);
            while red(play.game()).is_empty() {
                play.command(Command::Restart);
                let (mut at, mut been) = (first, vec![first]);
                let ways = |(x, y): (i32, i32), been: &[(i32, i32)]| -> Vec<(i32, i32)> {
                    let jumps = [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];
                    let to = jumps.iter().map(|&(a, b)| (x + a, y + b));
                    to.filter(|c| (0..6).contains(&c.0) && (0..6).contains(&c.1) && !been.contains(c)).collect()
                };
                loop {
                    let mut on = ways(at, &been);
                    rng.shuffle(&mut on);
                    let Some(next) = on.into_iter().min_by_key(|&c| ways(c, &been).len()) else { break };
                    at = next;
                    been.push(at);
                    click(play, at.0 as f32 + 0.5, at.1 as f32 + 0.5, Button::Left);
                }
            }
        }
        _ => {}
    }
}

/// Whatever is played, each red mark lies in a mistake that is found, each
/// mistake has one, no two are the same; a new board and a solved one have
/// none. And the catalogue says of exactly these puzzles that they mark them.
#[test]
fn every_mark_is_found_and_the_catalogue_knows_who_marks() {
    let mut never = Vec::new();
    for p in puzzles::all() {
        let id = p.id();
        let mut seen = 0;
        for round in 0..40 {
            let params = p.presets()[0].1;
            let mut play = start(id, params, &format!("mistakes {round}"));
            assert_eq!(all(play.game()), [], "{id}: a new board");
            let mut rng = Rng::new(round);
            for _ in 0..8 {
                for _ in 0..12 {
                    step(&mut play, &mut rng);
                }
                let (found, red) = (all(play.game()), red(play.game()));
                seen += found.len();
                for (i, m) in found.iter().enumerate() {
                    assert!(red.iter().any(|r| holds(&m.rect, r)), "{id}: nothing red in {m:?}");
                    assert!(found[..i].iter().all(|o| o.first != m.first), "{id}: {m:?} twice");
                }
                for r in red.iter().filter(|_| !OTHER_REDS.contains(&id)) {
                    assert!(found.iter().any(|m| holds(&m.rect, r)), "{id}: {r:?} is not in {found:?}");
                }
            }
            if round == 0 {
                play.command(Command::Solve);
                assert!(play.game().solved(), "{id}");
                assert_eq!(all(play.game()), [], "{id}: solved");
                play.command(Command::Restart);
                lead(id, &mut play);
                seen += all(play.game()).len();
            }
            if seen > 0 && round >= 3 {
                break;
            }
        }
        if p.marks_mistakes() != (seen > 0) {
            never.push((id, p.marks_mistakes(), seen));
        }
    }
    assert!(never.is_empty(), "marks_mistakes() against what play showed: {never:?}");
}

/// The numbers on the board, each with the middle of its box.
fn numbers(game: &dyn Game) -> Vec<(f32, f32, u32)> {
    texts(game).into_iter().filter_map(|(x, y, t)| Some((x, y, t.parse().ok()?))).collect()
}

/// The same of all that is written.
fn texts(game: &dyn Game) -> Vec<(f32, f32, String)> {
    let canvas = drawn(game);
    let mut out = Vec::new();
    let mut i = 0;
    while i < canvas.cmds.len() {
        let c = &canvas.cmds[i..];
        if c[0] == 4.0 {
            let text = &canvas.text[c[5] as usize..(c[5] + c[6]) as usize];
            out.push((c[1], c[2], String::from_utf8(text.to_vec()).unwrap()));
        }
        i += [6, 7, 5, 7, 6, 8][c[0] as usize - 1];
    }
    out
}

/// Make a mistake known beforehand and take it back: it is found, alone, with
/// a rectangle holding `want`, and then gone.
fn one(play: &mut Play, what: &str, want: [f32; 4]) {
    let found = all(play.game());
    assert_eq!(found.len(), 1, "{what}: {found:?}");
    assert!(holds(&found[0].rect, &want), "{what}: {found:?} does not hold {want:?}");
    let area = |r: [f32; 4]| (r[2] - r[0] + 2.0) * (r[3] - r[1] + 2.0);
    assert!(area(found[0].rect) <= 1.5 * area(want), "{what}: {found:?} is far more than {want:?}");
    while play.command(Command::Undo) {}
    assert_eq!(all(play.game()), [], "{what}: undone");
    assert_eq!(play.game().still_mistake(&found[0]), None, "{what}: undone");
}

#[test]
fn known_mistakes_are_found() {
    // Sudoku: a given's digit again at the other end of its row.
    let mut play = start("sudoku", "", "known");
    let given = numbers(play.game());
    let empty = |x: f32, y: f32| !given.iter().any(|g| (g.0 - x).abs() < 0.3 && (g.1 - y).abs() < 0.3);
    let mut made = 0;
    for &(x, y, d) in &given {
        let there = (0..9).map(|k| k as f32 + 0.5).filter(|&k| (k - x).abs() > 3.5 && empty(k, y));
        // Nowhere that the digit also clashes in the column or the box.
        let far = there.filter(|&k| {
            let near = |g: &(f32, f32, u32)| {
                g.2 == d
                    && ((g.0 - k).abs() < 0.3
                        || g.0 as usize / 3 == k as usize / 3 && g.1 as usize / 3 == y as usize / 3)
            };
            !given.iter().any(near)
        });
        for k in far.take(1) {
            play.set_tool(d as usize - 1);
            click(&mut play, k, y, Button::Left);
            one(&mut play, "Sudoku", [k.min(x) - 0.5, y - 0.5, k.max(x) + 0.5, y + 0.5]);
            made += 1;
        }
    }
    assert!(made > 3, "Sudoku: {made}");

    // Slitherlink: a line too many round a number.
    let mut play = start("slither", "", "known");
    for (x, y, n) in numbers(play.game()).into_iter().filter(|g| g.2 < 4) {
        for (dx, dy) in [(0.5, 0.0), (0.0, 0.5), (-0.5, 0.0), (0.0, -0.5)].into_iter().take(n as usize + 1) {
            click(&mut play, x + dx, y + dy, Button::Left);
        }
        let found = all(play.game());
        assert!(found.iter().any(|m| holds(&m.rect, &[x - 0.1, y - 0.1, x + 0.1, y + 0.1])), "Slitherlink: {found:?}");
        while play.command(Command::Undo) {}
        assert_eq!(all(play.game()), [], "Slitherlink: undone");
    }

    // Masyu without circles in the way: two small loops are two mistakes, each whole.
    let mut play = start("masyu", "w=20,h=20", "known");
    let circle = |x: f32, y: f32| {
        let at = move |b: &(u32, [f32; 4])| {
            b.1[2] - b.1[0] < 0.9
                && ((b.1[0] + b.1[2]) / 2.0 - x).abs() < 0.1
                && ((b.1[1] + b.1[3]) / 2.0 - y).abs() < 0.1
        };
        move |c: &Canvas| c.boxes().any(|b| at(&b))
    };
    let board = drawn(play.game());
    let clear = |x: f32, y: f32| (-1..3).all(|b| (-1..3).all(|a| !circle(x + a as f32, y + b as f32)(&board)));
    let spots = (1..17).flat_map(|y| (1..17).map(move |x| (x as f32 + 0.5, y as f32 + 0.5)));
    let (x, y) = spots.into_iter().find(|&(x, y)| clear(x, y)).expect("a place without circles");
    let button = Button::Left;
    play.input(&Input::Down { x, y, button });
    for (a, b) in [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)] {
        play.input(&Input::Drag { x: x + a, y: y + b, button });
    }
    play.input(&Input::Up { x, y, button });
    one(&mut play, "Masyu", [x, y, x + 1.0, y + 1.0]);

    // Akari: a second lamp in sight of the first, at the other end of a run of white cells.
    let mut play = start("akari", "w=14,h=14", "known");
    let walls: Vec<[f32; 4]> = drawn(play.game()).boxes().filter(|b| b.0 == Theme::LIGHT.ink).map(|b| b.1).collect();
    let wall = |x: f32, y: f32| walls.iter().any(|w| w[0] < x && x < w[2] && w[1] < y && y < w[3]);
    let mut made = 0;
    for y in (0..14).map(|y| y as f32 + 0.5) {
        for x in (0..10).map(|x| x as f32 + 0.5) {
            if (0..5).any(|k| wall(x + k as f32, y)) {
                continue;
            }
            click(&mut play, x, y, button);
            click(&mut play, x + 4.0, y, button);
            // A number with too many lamps would be another.
            if all(play.game()).len() == 1 {
                one(&mut play, "Akari", [x - 0.3, y - 0.3, x + 4.3, y + 0.3]);
                made += 1;
            } else {
                while play.command(Command::Undo) {}
            }
        }
    }
    assert!(made > 0, "Akari: no two lamps");

    // Map Coloring: two regions beside each other in one colour.
    let mut play = start("map", "", "known");
    let mut made = 0;
    let (w, h) = play.game().size();
    for i in 0..(w * h) as usize - 1 {
        let (x, y) = ((i % w as usize) as f32 + 0.25, (i / w as usize) as f32 + 0.5);
        click(&mut play, x, y, button);
        click(&mut play, (x + 1.0).min(w - 0.5), y, button);
        if let [m] = all(play.game())[..] {
            let marks = red(play.game());
            let around =
                marks.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
            assert!(holds(&m.rect, &around.expect("a red border")), "Map Coloring: {m:?}");
            made += 1;
        }
        while play.command(Command::Undo) {}
    }
    assert!(made > 0, "Map Coloring: no border");

    // Train Tracks, a board of tiles: three pieces of track meet in a cell.
    let mut play = start("tracks", "", "known");
    assert!(play.game().tiles().is_some());
    let mut rng = Rng::new(3);
    let mut made = 0;
    for _ in 0..400 {
        step(&mut play, &mut rng);
        let cells = red(play.game()).into_iter().filter(|r| r[2] - r[0] < 0.2 && r[3] - r[1] > 0.4);
        let cells: Vec<_> = cells.collect();
        let found = all(play.game());
        assert!(cells.iter().all(|r| found.iter().any(|m| holds(&m.rect, r))), "Train Tracks: {found:?}");
        made += cells.len();
    }
    assert!(made > 0, "Train Tracks: no junction");
    assert!(find("tracks").unwrap().marks_mistakes());
}

/// Milliseconds one window takes on large boards: run with --release --ignored --nocapture.
#[test]
#[ignore]
fn window_times() {
    let boards = [
        ("map", "w=2000,h=2000,n=500000,c=4,s=1"),
        ("akari", "w=2000,h=2000"),
        ("mines", "w=2000,h=2000,mines=600000"),
        ("slither", "w=1000,h=1000"),
        ("masyu", "w=2000,h=2000"),
        ("sudoku", "bw=8,bh=8"),
        ("tracks", "w=500,h=500"),
        ("binairo", "w=2000,h=2000"),
        ("ripple", "w=700,h=700"),
        ("starbattle", "n=200"),
        ("dominosa", "n=200"),
    ];
    for (id, params) in boards {
        let desc = match generate(id, params, "time") {
            Ok(desc) => desc,
            Err(e) => {
                println!("{id} [{params}]: {e}");
                continue;
            }
        };
        let mut play = Play::new(id, params, "time", &desc).unwrap();
        for marked in [false, true] {
            if marked {
                let mut rng = Rng::new(1);
                // Around one place, so that a window has many marks.
                for _ in 0..6000 {
                    let mut at = |side: f32| rng.below(1000) as f32 / 1000.0 * side.min(32.0);
                    let (w, h) = play.game().size();
                    let (x, y) = (at(w), at(h));
                    click(&mut play, x, y, Button::Left);
                }
            }
            let (mut window, mut after, mut longest, mut looks, mut found) = (0, None, 0.0f64, 0, 0);
            let began = std::time::Instant::now();
            loop {
                let from = std::time::Instant::now();
                let look = play.game().mistake(window, after, 1);
                longest = longest.max(from.elapsed().as_secs_f64() * 1e3);
                looks += 1;
                match look {
                    Look::Found(m) => {
                        found += 1;
                        (window, after) = (m.window, Some(m.first));
                    }
                    Look::GoOn(k) => (window, after) = (k, None),
                    Look::End => break,
                }
            }
            let all = began.elapsed().as_secs_f64() * 1e3;
            println!(
                "{id} [{params}] played {marked}: {found} found, {looks} looks, longest {longest:.2} ms, all {all:.0} ms"
            );
        }
    }
}

/// On a surface with holes, where cells by the rims are in light and shade: a
/// clash made there is found where it is, and a shaded board has no other red.
#[test]
fn a_clash_in_the_shade_is_found() {
    let params = "w=40,h=30,n=90,c=7,surface=holes";
    let mut play = start("map", params, "shade");
    assert!(red(play.game()).is_empty() && all(play.game()).is_empty());
    // Red on every region one can reach along the lower edge, the darkest part.
    play.set_tool(0);
    for x in 0..40 {
        let before = play.game().status();
        click(&mut play, x as f32 + 0.5, 29.5, Button::Left);
        // A second click on a region clears it: not that.
        if play.game().status() < before {
            play.command(Command::Undo);
        }
    }
    let (marks, found) = (red(play.game()), all(play.game()));
    assert!(marks.iter().any(|m| m[3] > 28.0), "no clash at the lower edge");
    assert!(marks.iter().all(|m| found.iter().any(|f| holds(&f.rect, m))), "a mark that is not found");
    assert!(found.iter().all(|f| marks.iter().any(|m| holds(&f.rect, m))), "a mistake without a mark");
    play.command(Command::Solve);
    assert!(red(play.game()).is_empty() && all(play.game()).is_empty());
}
