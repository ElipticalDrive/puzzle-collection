# Elijah Furrer's Puzzle Collection

Single-player logic puzzles, generated fresh every time, at any size you ask
for: a 9×9 Sudoku or a map of a million regions. Played in the browser.

The collection is in the tradition of Simon Tatham's Portable Puzzle
Collection: one small engine, many puzzles, every one of them generated
rather than stored. It shares no code with it. What is different here:

- **Size is a parameter, not a limit.** Every puzzle's moves cost time in
  proportion to what they change, and drawing costs in proportion to the
  screen, never to the board.
- **More knobs.** Map Coloring takes 3 to 64 colours, Sudoku any box shape,
  and so on.
- **Undo forgets nothing.** A move made after an undo starts a branch; the
  undo tree (the button beside Redo) shows every branch and goes to any move.
- **Your records.** Records (key p) keeps, on your device, what you solved of
  each puzzle: how many, the largest, the hardest, your best time.
- **Room for the board.** Full screen (Shift+F) leaves only the board and the
  puzzle's own tools; a phone gets one row of controls; the page installs as
  an app.
- **The browser does the work.** The engine is Rust compiled to WebAssembly;
  generation runs in a worker thread on the player's machine. The server is
  a static host that fits in a few megabytes of memory.

## Puzzles

| Puzzle | Goal |
|---|---|
| Akari | Place lamps so that every white cell is lit, no lamp lights another, and each number counts the lamps beside it. |
| Aquarium | Fill the tanks with level water so that each row and column has the shown number of filled cells. |
| Arrow Path | Number the cells in order so that each number's successor lies somewhere along its arrow. |
| Battleships | Find the hidden fleet: ships never touch, and the numbers count the ship cells in each row and column. |
| Beam Sums | Turn every lantern to shine one way, never two at each other, so that each number is the sum of the distances to the lanterns that shine on it. |
| Binairo | Fill the grid with two colours: no three alike in a row, and every line has as many of each. |
| Box Pusher | Push every box onto a target square; boxes cannot be pulled. |
| Calcudoku | Fill the grid with 1 to n, once per row and column, so that every cage's numbers make its target. |
| Code Breaker | Find the hidden row of coloured pegs from the answers to your guesses. |
| Dominosa | Find where each domino of a full set lies: pair up neighbouring cells so every pair of numbers is used once. |
| Fillomino | Fill every cell with a number so that each connected group of equal numbers has exactly that many cells. |
| Five Cells | Divide the grid into connected regions of five cells each; a number counts the borders around its cell. |
| Flood Fill | Flood the whole board with one colour from the top-left corner, within the move limit. |
| Futoshiki | Fill the grid with 1 to n, once per row and column, so that every sign between neighbours holds. |
| Gem Collector | Slide the ball around the board and collect every gem without hitting a mine. |
| Group Table | Complete the multiplication table of a group: each letter once per row and column, and (xy)z = x(yz). |
| Hashiwokakero | Connect the numbered islands with bridges so every island has its number of bridges and all are joined. |
| Haunted Mirrors | Put a ghost, vampire or zombie in every empty cell so that each number counts the monsters seen along its line. |
| Heyawake | Shade cells so that none touch, the rest stay connected, each numbered room holds that many, and no line of unshaded cells crosses two room borders. |
| Hitori | Black out cells so no number repeats in a row or column, no blacks touch, and the whites stay connected. |
| Kakurasu | Shade cells so that every row and column adds up to its number, counting each cell by its position. |
| Kakuro | Fill the white cells with digits 1-9 so each run adds up to its clue, with no digit repeated in a run. |
| Killer Sudoku | Fill the grid like a sudoku so that every dashed cage adds up to its sum without repeating a number. |
| Knight's Tour | Move a chess knight so that it visits every square of the board exactly once. |
| Kurodoko | Blacken cells so that no two touch, the white cells stay connected, and every number sees that many white cells. |
| Lights Off | Press cells to switch off every light; each press flips the cell and its four neighbours. |
| LITS | Shade one tetromino in every region so that all shaded cells connect, no 2×2 block is shaded and equal shapes never touch. |
| Longest Run | Colour every cell purple or yellow so that each number is the length of the longer of the two straight runs of its colour through its cell. |
| Magnets | Mark each domino as a magnet (+ and −) or blank so the row and column counts match and equal poles never touch. |
| Map Coloring | Colour every region so that no two regions sharing a border have the same colour. Drag from a coloured region onto another to give it that colour. Borders can also slant, with slopes of x and 1/x up to 8. From 5 colours up the map can lie on a surface with holes, where as many regions as there are colours all touch each other; some go round its edges and are seen in several places. The holes are round and lie anywhere, each board having its own arrangement, or lie in rows. Shading and a net on its skin show the rounded surface (the Relief switch), and the 3D switch shows it as a solid that can be turned and coloured from both sides. |
| Masyu | Draw one closed loop through the cell centres that passes through every circle: turning on black circles, going straight on white ones. |
| Minesweeper | Open every safe cell of the minefield without opening a mine. |
| Mosaic | Colour cells black or white so that each number counts the black cells around it, itself included. |
| Nearest Corner | Draw one closed loop through the cell centres that passes every number. Each number is the distance to the nearest corner of the loop, looking straight up, down, left and right from it. |
| Nonogram | Fill cells so that every row and column shows the lengths of its runs of filled cells. |
| Norinori | Shade two cells in every region so that the shaded cells form separate dominoes. |
| Number Path | Fill the grid with the numbers from 1 upwards so that each number touches the next. |
| Numberlink | Join each pair of equal numbers with a path; paths never cross or share a cell. |
| Nurikabe | Shade cells so that every unshaded island holds one number equal to its size and the shaded sea is connected. |
| Peg Solitaire | Jump pegs over their neighbours into empty holes, removing the jumped pegs, until one peg is left. |
| Pipes | Rotate the pipe pieces until they all join into one network with no loose ends. With "Wrap around" on, the network continues across the edges; with "Unique solution" on (as in every preset) the board is proven to have exactly one answer. |
| Planar Untangle | Drag the points until no two lines cross. |
| Ray Deduction | Fire rays into a box and deduce where the hidden balls are from how the rays come out. |
| Ripple Effect | Fill each room with 1 to its size, keeping at least n cells between two n's in a row or column. |
| Rolling Cube | Roll the solid over the painted squares until every one of its faces is painted. |
| Rotating Blocks | Turn square blocks of tiles a quarter turn at a time until the numbers read in order. |
| Row Shift | Shift whole rows and columns, tiles wrapping around, until the numbers are in reading order. |
| Same Game | Remove groups of touching same-coloured tiles until the board is empty. |
| Shikaku | Divide the grid into rectangles so that each holds exactly one number, equal to its area. |
| Side Lengths | Divide the board into rectangles, each with at least one number in it, so that every number is the length of a side of its rectangle. |
| Skyscrapers | Place buildings of height 1 to n once in every row and column so that each number outside the grid counts the buildings seen from there. |
| Slants | Draw a diagonal in every cell so each number touches that many diagonals and no loop closes. |
| Sliding Blocks | Slide the blocks out of the way and bring the marked block to the exit. |
| Sliding Pipes | Shift rows and columns of pipe pieces until they join into one network with no loose ends. |
| Sliding Tiles | Slide the numbered tiles into reading order, with the gap in the last cell. |
| Slitherlink | Draw one closed loop along the grid lines; each number tells how many of its cell's four sides the loop uses. |
| Spiral Galaxies | Divide the grid into regions that each hold one dot and look the same when turned half a turn around it. |
| Star Battle | Place stars so that every row, column and region holds the same number and no two touch. |
| Sudoku | Fill the grid so that every row, column and box holds each digit exactly once. |
| Suguru | Fill every region of s cells with 1 to s so that equal numbers never touch, even diagonally. |
| Tapa | Shade one connected wall without a 2×2 block, so that each clue's one to four numbers are the lengths of the shaded runs around it. |
| Tents | Give every tree its own tent next to it, with no two tents touching, and match the counts on the edges. |
| Thermometers | Fill the thermometers so that every row and column holds the given number of filled cells. |
| Tower of Hanoi | Move all the discs to the last peg without ever putting a larger disc on a smaller one. |
| Train Tracks | Lay one track from A to B so that each row and column holds as many track cells as its number. |
| Tube Sort | Sort the balls until every tube is empty or full of one colour. |
| Yajilin | Shade cells that never touch and draw one loop through all the other cells; each arrow clue counts the shaded cells in its direction. |

More are on the way: see [ROADMAP.md](ROADMAP.md).

## Running it

You need Rust (edition 2024) with the `wasm32-unknown-unknown` target:

```sh
rustup target add wasm32-unknown-unknown
cargo xtask run          # builds the engine, serves http://127.0.0.1:8080
```

A link such as `http://127.0.0.1:8080/#map/w=30,h=20,n=40,c=4/demo` names one
exact puzzle: kind, parameters and seed. "Copy link" in the page gives you
the one you are playing.

## Deploying

```sh
cargo xtask dist         # ./dist: the server binary and the site, gzipped ahead of time
```

Copy `dist/` to the machine and run `./efpc-server --listen 0.0.0.0:8080`
inside it (or see [deploy/efpc.service](deploy/efpc.service) for systemd).
The server is one thread plus at most two for file reads, streams files from
disk, compresses nothing at run time and keeps no state unless told to (next
section), so it is at home on a very small virtual machine. Put it behind a TLS-terminating proxy for
public use. `/healthz` answers `ok`.

The site served this way updates itself and opens without a network, as on a
static host (below). To put a new build in place, stop the server while copying,
so that no browser fetches half of each.

### On a static host

The site needs no server of ours: any static host will do, and progress is then
kept in each browser only.

```sh
cargo xtask pages        # ./target/pages: the site and a _headers file
```

This repository's own site is on GitHub Pages: every push to `main` builds
that directory and deploys it (`.github/workflows/pages.yml`), to
<https://elipticaldrive.github.io/puzzle-collection/>. On Cloudflare Pages:
"Workers & Pages", "Create", "Pages", "Upload assets", and drop the directory
there. `_headers` gives the headers `efpc-server` sends; a host that ignores
it (GitHub Pages) still serves a working site.

A site built this way updates itself. It carries a version name and a service
worker that keeps that version whole in the browser, so nobody plays a mix of
two deployments and the site opens without a network. A new deployment is
fetched in the background; the page moves to it by itself when it has not been
touched yet or is out of sight, and otherwise shows an "Update" button. The
game on screen is kept either way. `scripts/update_test.py` shows all of this
in a headless Chromium.

### Progress on the server

Progress is kept in the browser. With a Google client ID the server also keeps
it for players who sign in, so that they can go on with a game on another
device; without one there is no sign-in. Nothing of the Google account is
stored but a hash of its number.

```sh
./efpc-server --google-client-id ID --data /var/lib/efpc   # or EFPC_GOOGLE_CLIENT_ID, EFPC_DATA
```

The client ID is free and takes a site address with https:

1. At <https://console.cloud.google.com/> make a project (or choose one), then
   open "Google Auth Platform" and press "Get started".
2. Give an app name and a support address, choose the audience "External", give
   a contact address, and create.
3. Under "Audience" press "Publish app". Only the basic sign-in is used, which
   needs no review by Google.
4. Under "Clients" press "Create client", choose "Web application", and add the
   site's address under "Authorized JavaScript origins" (`https://example.org`:
   no path, no slash at the end; to try it at home also `http://localhost` and
   `http://localhost:8080`). Leave "Authorized redirect URIs" empty.
5. Copy the client ID (`123-abc.apps.googleusercontent.com`). The client
   secret is not used.

The machine must reach `www.googleapis.com` over https, for Google's public
keys. An account may keep 4 MB, a save 256 KB, and all accounts together
`--data-cap` bytes (1 GB unless told otherwise). To back up, copy the data
directory; deleting the file `secret` in it signs everyone out. To try it
without Google: `cargo xtask run --test-login`, on this machine only.

## Layout

```
crates/core     the engine: puzzles, generators, rules, drawing (no dependencies)
crates/wasm     the engine's C ABI for WebAssembly
crates/server   the host of the site, and of players' saves if asked
web/            the client: plain ES modules, no build step, no dependencies
xtask/          build tasks (cargo xtask web | run | dist | pages)
scripts/        check.py (the gate: fmt, clippy, tests, wasm build), shot.py (screenshots)
docs/           how the pieces fit, how to add a puzzle
```

How it fits together: [docs/architecture.md](docs/architecture.md).
Adding a puzzle is one Rust file and no JavaScript:
[docs/adding-a-puzzle.md](docs/adding-a-puzzle.md).

## Checking a change

```sh
scripts/check.py all     # fmt, clippy (warnings are errors), tests, wasm build
```

Every puzzle is held to the same harness (`crates/core/tests/all_puzzles.rs`):
generation is deterministic, the solution solves, undo restores exactly,
random input never panics, corrupt descriptions are errors.

## License

MIT. See [LICENSE](LICENSE).
