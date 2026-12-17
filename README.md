# Elijah Furrer's Puzzle Collection

Single-player logic puzzles, generated fresh every time, at any size you ask
for: a 9×9 Sudoku or a map of a million regions. Played in the browser.

The collection is in the tradition of Simon Tatham's Portable Puzzle
Collection: one small engine, many puzzles, every one of them generated
rather than stored. It shares no code with it. What is different here:

- **Size is a parameter, not a limit.** Every puzzle's moves cost time in
  proportion to what they change, and drawing costs in proportion to the
  screen, never to the board.
- **More knobs.** Map Coloring takes 3 to 12 colours, Sudoku any box shape,
  and so on.
- **The browser does the work.** The engine is Rust compiled to WebAssembly;
  generation runs in a worker thread on the player's machine. The server is
  a static host that fits in a few megabytes of memory.

## Puzzles

| Puzzle | Goal |
|---|---|
| Flood Fill | Take over the board from one corner, colour by colour, within a move limit. |
| Lights Off | Press cells to flip them and their neighbours until every light is out. |
| Map Coloring | Colour every region so that neighbours differ, with 3 to 12 colours. |
| Pipes | Rotate the pieces until they form one connected network. |
| Sliding Tiles | Slide the numbered tiles into order: the fifteen puzzle at any size. |
| Sudoku | Fill the grid so each row, column and box holds every number once; any box shape up to 8×8. |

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
disk, compresses nothing at run time and keeps no state, so it is at home on
a very small virtual machine. Put it behind a TLS-terminating proxy for
public use. `/healthz` answers `ok`.

## Layout

```
crates/core     the engine: puzzles, generators, rules, drawing (no dependencies)
crates/wasm     the engine's C ABI for WebAssembly
crates/server   the static host
web/            the client: plain ES modules, no build step, no dependencies
xtask/          build tasks (cargo xtask web | run | dist)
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
