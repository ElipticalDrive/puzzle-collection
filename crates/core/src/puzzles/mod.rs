//! The puzzles. One file each; a new one adds a `pub mod` line and a line
//! in [`all`], both kept in alphabetical order of the puzzle's name.

use crate::Puzzle;

pub mod flood;
pub mod lights;
pub mod map;
pub mod sliding;
pub mod sudoku;
pub mod pipes;

/// Every puzzle in the collection, in menu order.
// One entry per line (and `merge=union` in .gitattributes), so branches that
// each add a puzzle merge without conflicts.
#[rustfmt::skip]
pub fn all() -> &'static [&'static dyn Puzzle] {
    &[
        &flood::Flood,
        &lights::Lights,
        &map::Map,
        &sliding::Sliding,
        &sudoku::Sudoku,
        &pipes::Pipes,
    ]
}
