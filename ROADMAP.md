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
- Map Coloring (3 to 12 colours)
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
- Tents
- Thermometers
- Tower of Hanoi
- Train Tracks
- Tube Sort
- Yajilin
- Ripple Effect

## Next

The feedback steps: drag-to-copy and more colours in Map Coloring, wrapping Pipes, an undo
tree, a mobile layout, a tile atlas for the tile puzzles. Then more puzzles.

## Engine and client

- Save and resume games in the browser.
- Offline play (service worker).
- Multi-threaded generation in the browser (the server already sends the
  cross-origin isolation headers this needs).
- Per-puzzle difficulty grading shared between generators.
- Keyboard cursor for every grid puzzle.
- A menu grouped by kind, with search, now that the list is long.
