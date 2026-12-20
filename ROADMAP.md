# Roadmap

The aim: every kind of puzzle found in Simon Tatham's collection, each with
more room to grow (any size, extra parameters), and then puzzles it never
had. Puzzles are listed under the common name of their genre.

## Done

- Akari
- Aquarium
- Arrow Path
- Battleships
- Binairo
- Box Pusher
- Calcudoku
- Code Breaker
- Dominosa
- Fillomino
- Five Cells
- Flood Fill (3 to 10 colours, a move limit set by a greedy solver)
- Futoshiki
- Gem Collector
- Group Table
- Hashiwokakero
- Haunted Mirrors
- Heyawake
- Hitori
- Kakurasu
- Kakuro
- Killer Sudoku
- Knight's Tour
- Kurodoko
- Lights Off
- LITS
- Magnets
- Map Coloring (3 to 64 colours, borders level and upright or with slopes x and 1/x up to 8; from 5 colours up on a surface with holes that needs them all)
- Masyu
- Minesweeper
- Mosaic
- Nonogram
- Norinori
- Number Path
- Numberlink
- Nurikabe
- Peg Solitaire
- Pipes
- Planar Untangle
- Ray Deduction
- Rolling Cube
- Rotating Blocks
- Row Shift
- Same Game
- Shikaku
- Skyscrapers
- Slants
- Sliding Blocks
- Sliding Pipes
- Sliding Tiles
- Slitherlink
- Spiral Galaxies
- Star Battle
- Sudoku (any box shape up to 8×8 boxes, two difficulties)
- Suguru
- Tapa (three levels, clues of one to four numbers)
- Tents
- Thermometers
- Tower of Hanoi
- Train Tracks
- Tube Sort
- Yajilin
- Ripple Effect
### Our own

Puzzles whose rules were made for this collection.

- Beam Sums (lanterns to turn; a number is the sum of the distances to those that shine on it)
- Longest Run (two colours; a number is the longer of the runs through its cell)
- Nearest Corner (a loop through cells; a number is the distance to the nearest corner in its row and column)
- Side Lengths (rectangles; every number is the length of a side of the one it is in)

### The client

- Records: the player's own history per puzzle (solved count, largest, hardest, best time),
  kept on the device; a board of all players waits for a server.
- Full screen, one row of controls on phones, an installable app (web manifest).
- Planar Untangle takes a press from 1 unit off a point; number icons show three cells.

## Next

The feedback steps: drag-to-copy and more colours in Map Coloring, a mobile
layout, a tile atlas for the tile puzzles. Then more puzzles.

## Engine and client

- Save and resume games in the browser.
- Offline play (service worker).
- Multi-threaded generation in the browser (the server already sends the
  cross-origin isolation headers this needs).
- Per-puzzle difficulty grading shared between generators.
- A menu grouped by kind, with search, now that the list is long.
