//! No row of the undo tree passes the menu's width on any board: every form a
//! puzzle's labels take, at the largest numbers its parameters allow.

use efpc_core::Kind;
use efpc_core::history::{LABEL, fit};
use efpc_core::puzzles::all;

/// The longest forms by puzzle. No side is above 3000, so A, its neighbour B
/// in the row, C in the column and D across have four digits each way.
const FORMS: &str = "
akari: A cleared
aquarium: fill to A | drain to A | dry from A | unmark A
arrowpath: A to D | A to B | cut A-D | 4500000 links cut
battleships: A cleared
binairo: A colour 2 | A cleared
boxpusher: walk to A | push right
bridges: no bridge A-B | no bridge A-C | bridge A-B x4 | bridge A-C x4
calcudoku: r30c30 cleared
codebreaker: hole 20 cleared | hole 20 colour 12 | guess 100
cube: roll to A
dominosa: remove r200c201-r201c201 | domino r200c201-r200c202 | uncross r200c201-r200c202
fillomino: A = 9000000 | A cleared
fivecells: A-B cleared | A-C cleared
flood: fill colour 10
futoshiki: r50c50 cleared
galaxies: no wall A-B | no wall A-C
gems: roll down-right
grouptable: r26c26 cleared
hanoi: peg 10 to 10
haunted: A vampire
heyawake: A cleared
hitori: A circled
kakurasu: A marked clear
kakuro: A cleared
killer: r64c64 cleared | r64c64 note 64
knightstour: knight to A | step back
kurodoko: A cleared
lights: A pressed
lits: A cleared
magnets: A cleared
map: A colour 64 | 4500000 regions painted | 4500000 regions cleared
masyu: cross A-B | clear A-C | 9999 edges cleared
mines: A unflagged | 9000000 cells opened
mosaic: A cleared
nonogram: A marked empty
norinori: A cleared
numberlink: path 666666: 9999 erased | path 666666 redrawn | path 666666 joined
numberpath: A = 4000000
nurikabe: A cleared
pegs: A jumps right
pipes: A turned right
raydeduction: check: ray bottom 1000 | ray bottom 1000 taken back | marks checked: wrong | A locked
ripple: A = 9
rowshift: column 2000 down 1999
samegame: 1000000 from columns 999-1000
shikaku: 2000x2000 at A removed
skyscrapers: r30c30 cleared
slants: A cleared
slidepipes: column 1000 down 999
sliding: 999 tiles right | tile 999999 right
slidingblocks: A to D | A to B
slither: cross right of A | cross left of A | 9999 edges cleared
starbattle: A cleared
sudoku: r64c64 cleared | r64c64 note 64
suguru: A cleared
tents: A cleared
thermometers: A marks cleared | A empty above 2999 | A filled to 3000
tracks: clear A-C | cross A-B | A has track | 9999999 edges changed
tubesort: tube 9999 to 9999
twiddle: A turned right
untangle: point 200000 down-right
yajilin: cross A-C | A cleared | 9999999 edges changed
";

#[test]
fn every_form_of_label_fits_every_board() {
    let cell = [("A", "r3000c2999"), ("B", "r3000c3000"), ("C", "r2999c2999"), ("D", "r2999c3000")];
    let mut listed = Vec::new();
    for line in FORMS.trim().lines() {
        let (id, forms) = line.split_once(": ").unwrap();
        listed.push(id);
        for form in forms.split(" | ") {
            let mut text = form.to_string();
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
    case("bridge r1000c1000-r1000c1005 x2", 999_999, "bridge r1000c1000 x2 +999999");
    case("cross right of r1500c1500", 999_999, "cross right r1500c1500 +999999");
    case("r1000c1000 to r1002c1002", 4_000_000, "r1000c1000 to r1002c1002 +4M");
    case("a move told at far too great a length", 0, "a move told far too great a len…");
}
