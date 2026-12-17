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
- Akari
- Arrow Path
- Binairo
- Calcudoku
- Code Breaker
- Dominosa
- Fillomino
- Futoshiki
- Gem Collector
- Hashiwokakero
- Haunted Mirrors
- Hitori
- Kakuro
- Kurodoko
- Magnets
- Minesweeper
- Mosaic
- Nonogram
- Peg Solitaire
- Planar Untangle
- Ray Deduction
- Rolling Cube
- Rotating Blocks
- Row Shift
- Same Game
- Shikaku
- Skyscrapers
- Slants
- Sliding Pipes
- Slitherlink
- Spiral Galaxies
- Tents
- Train Tracks
- Battleships
- Five Cells
- Heyawake
- Kakurasu
- LITS
- Masyu
- Norinori
- Number Path
- Nurikabe
- Star Battle
- Thermometers
- Yajilin

## Next

From Simon Tatham's genres, the last two: Masyu and Five Cells.

Beyond his collection: Nurikabe, Heyawake, Number Path, Star Battle, Yajilin,
LITS, Norinori, Battleships, Thermometers, Kakurasu, Suguru, Numberlink,
Killer Sudoku, Aquarium, Ripple Effect, Box Pusher, Sliding Blocks,
Tower of Hanoi, Knight's Tour, Tube Sort, Group Table.

## Engine and client

- Save and resume games in the browser.
- Offline play (service worker).
- Multi-threaded generation in the browser (the server already sends the
  cross-origin isolation headers this needs).
- Per-puzzle difficulty grading shared between generators.
- Keyboard cursor for every grid puzzle.
- A menu grouped by kind, with search, now that the list is long.
