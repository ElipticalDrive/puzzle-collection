//! [`efpc_core::Puzzle::actual`]: what a board has where its generator could not keep to what was asked.

use efpc_core::{actual, generate, normalize, puzzles};

#[test]
fn boards_that_differ_from_what_was_asked() {
    for (id, asked, seed, has) in [
        ("cube", "solid=octahedron,w=3,h=3", "0", "solid=octahedron,w=4,h=3"),
        ("slidingblocks", "w=6,h=6,style=lanes,moves=40", "0", "w=6,h=6,style=lanes,moves=30"),
        ("boxpusher", "w=30,h=20,boxes=63,depth=4", "0", "w=30,h=20,boxes=61,depth=4"),
        ("starbattle", "n=16,k=4", "1", "n=16,k=3"),
    ] {
        let asked = normalize(id, asked).unwrap();
        let desc = generate(id, &asked, seed).unwrap();
        let got = actual(id, &asked, &desc).unwrap();
        assert_eq!(got, normalize(id, has).unwrap(), "{id} {asked}");
        assert_eq!(normalize(id, &got).unwrap(), got, "{id} {got}");
    }
}

#[test]
fn every_puzzle_has_what_was_asked_on_an_ordinary_board() {
    for puzzle in puzzles::all() {
        let id = puzzle.id();
        let asked = normalize(id, puzzle.presets()[0].1).unwrap();
        let desc = generate(id, &asked, "actual").unwrap();
        assert_eq!(actual(id, &asked, &desc).unwrap(), asked, "{id}");
    }
}
