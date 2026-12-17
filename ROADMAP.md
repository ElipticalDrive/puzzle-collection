# Roadmap

The aim: every kind of puzzle found in Simon Tatham's collection, each with
more room to grow (any size, extra parameters), and then puzzles it never
had. Puzzles are listed under the common name of their genre.

## Done

- Flood Fill (3 to 10 colours, a move limit set by a greedy solver)
- Lights Off
- Map Coloring (3 to 12 colours)
- Pipes
- Sliding Tiles
- Sudoku (any box shape up to 8×8 boxes, two difficulties)

## Next

Grid deduction: Minesweeper (never needing a guess), Nonogram, Slitherlink,
Akari, Hitori, Kurodoko, Masyu, Shikaku, Fillomino, Futoshiki, Calcudoku,
Skyscrapers, Binairo, Tents, Train Tracks, Magnets, Dominosa, Slants,
Mosaic, Spiral Galaxies, Five Cells, Hashiwokakero, Arrow Path,
Haunted Mirrors.

Movement and arrangement: Row Shift, Rotating Blocks, Sliding Pipes,
Peg Solitaire, Same Game, Rolling Cube, Gem Collector, Planar Untangle.

Deduction games: Code Breaker, Ray Deduction.

## Engine and client

- Save and resume games in the browser.
- Offline play (service worker).
- Multi-threaded generation in the browser (the server already sends the
  cross-origin isolation headers this needs).
- Per-puzzle difficulty grading shared between generators.
- Keyboard cursor for every grid puzzle.
