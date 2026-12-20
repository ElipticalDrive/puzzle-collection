//! The puzzles. One file each; a new one adds a `pub mod` line and a line
//! in [`all`], both kept in alphabetical order of the puzzle's name.

use crate::Puzzle;

pub mod akari;
pub mod aquarium;
pub mod arrowpath;
pub mod battleships;
pub mod beamsums;
pub mod binairo;
pub mod boxpusher;
pub mod bridges;
pub mod calcudoku;
pub mod codebreaker;
pub mod cube;
pub mod dominosa;
pub mod fillomino;
pub mod fivecells;
pub mod flood;
pub mod futoshiki;
pub mod galaxies;
pub mod gems;
pub mod grouptable;
pub mod hanoi;
pub mod haunted;
pub mod heyawake;
pub mod hitori;
pub mod kakurasu;
pub mod kakuro;
pub mod killer;
pub mod knightstour;
pub mod kurodoko;
pub mod lights;
pub mod lits;
pub mod longestrun;
pub mod magnets;
pub mod map;
mod map_body;
mod map_forces;
mod map_relief;
mod map_surface;
pub mod masyu;
pub mod mines;
pub mod mosaic;
pub mod nearestcorner;
pub mod nonogram;
pub mod norinori;
pub mod numberlink;
pub mod numberpath;
pub mod nurikabe;
pub mod pegs;
pub mod pipes;
pub mod raydeduction;
pub mod ripple;
pub mod rowshift;
pub mod samegame;
pub mod shikaku;
pub mod sidelengths;
pub mod skyscrapers;
pub mod slants;
pub mod slidepipes;
pub mod sliding;
pub mod slidingblocks;
pub mod slither;
pub mod starbattle;
pub mod sudoku;
pub mod suguru;
pub mod tapa;
pub mod tents;
pub mod thermometers;
pub mod tracks;
pub mod tubesort;
pub mod twiddle;
pub mod untangle;
pub mod yajilin;

/// Every puzzle in the collection, in menu order.
// One entry per line (and `merge=union` in .gitattributes), so branches that
// each add a puzzle merge without conflicts.
#[rustfmt::skip]
pub fn all() -> &'static [&'static dyn Puzzle] {
    &[
        &akari::Akari,
        &aquarium::Aquarium,
        &arrowpath::ArrowPath,
        &battleships::Battleships,
        &beamsums::BeamSums,
        &binairo::Binairo,
        &boxpusher::BoxPusher,
        &bridges::Bridges,
        &calcudoku::Calcudoku,
        &codebreaker::CodeBreaker,
        &cube::Cube,
        &dominosa::Dominosa,
        &fillomino::Fillomino,
        &fivecells::FiveCells,
        &flood::Flood,
        &futoshiki::Futoshiki,
        &galaxies::Galaxies,
        &gems::Gems,
        &grouptable::GroupTable,
        &hanoi::Hanoi,
        &haunted::Haunted,
        &heyawake::Heyawake,
        &hitori::Hitori,
        &kakurasu::Kakurasu,
        &kakuro::Kakuro,
        &killer::Killer,
        &knightstour::KnightsTour,
        &kurodoko::Kurodoko,
        &lights::Lights,
        &lits::Lits,
        &longestrun::LongestRun,
        &magnets::Magnets,
        &map::Map,
        &masyu::Masyu,
        &mines::Mines,
        &mosaic::Mosaic,
        &nearestcorner::NearestCorner,
        &nonogram::Nonogram,
        &norinori::Norinori,
        &numberlink::Numberlink,
        &numberpath::NumberPath,
        &nurikabe::Nurikabe,
        &pegs::Pegs,
        &pipes::Pipes,
        &raydeduction::RayDeduction,
        &ripple::Ripple,
        &rowshift::RowShift,
        &samegame::SameGame,
        &shikaku::Shikaku,
        &sidelengths::SideLengths,
        &skyscrapers::Skyscrapers,
        &slants::Slants,
        &slidepipes::SlidePipes,
        &sliding::Sliding,
        &slidingblocks::SlidingBlocks,
        &slither::Slither,
        &starbattle::StarBattle,
        &sudoku::Sudoku,
        &suguru::Suguru,
        &tapa::Tapa,
        &tents::Tents,
        &thermometers::Thermometers,
        &tracks::Tracks,
        &tubesort::TubeSort,
        &twiddle::Twiddle,
        &untangle::Untangle,
        &yajilin::Yajilin,
    ]
}
