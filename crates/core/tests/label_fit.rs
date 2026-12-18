//! No row of the undo tree passes the menu's width on any board: every form a
//! puzzle's labels take (`forms/mod.rs`), at the largest numbers its parameters
//! allow. `all_puzzles.rs` sees that random play shows no other form.

use efpc_core::Kind;
use efpc_core::history::{LABEL, fit};
use efpc_core::puzzles::all;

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
