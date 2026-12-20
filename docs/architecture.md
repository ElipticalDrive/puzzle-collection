# Architecture

```
 browser                                               server (tiny)
┌──────────────────────────────────────────────┐      ┌──────────────┐
│ page (web/app.js)        worker (worker.js)  │      │ efpc-server  │
│  camera, input, menus     generation only    │ HTTP │ static files │
│  engine instance A        engine instance B  │◄─────│ gzip made at │
│   play, rules, drawing     generate()        │      │ build time   │
│          ▲                      │            │      └──────────────┘
│          └── description bytes ─┘            │
└──────────────────────────────────────────────┘
        efpc.wasm = crates/wasm over crates/core
```

## The split

The server never computes a puzzle. It hands out the page and one
WebAssembly module, and can be any static host; `efpc-server` exists so that
a deployment is one small binary with the right headers.

The browser runs the engine twice (and for a moment a third time, for the
icons, see below). A worker generates (which may take
seconds for a huge board, and may be cancelled by terminating the worker);
the page plays. They exchange one thing: the puzzle **description**, a
compact byte string holding the instance and its solution.

A puzzle is named by three strings: its id, its parameters
(`w=30,h=20,n=40,c=4`) and a seed. The same three always generate the same
description, on every platform, which is what makes links shareable.

## The engine (crates/core)

No dependencies, no platform code. A puzzle implements two traits
(`game.rs`):

- `Puzzle`: the kind. Metadata, parameter schema, `generate` (parameters and
  a random source to a description) and `load` (a description to a game).
- `Rules`: one loaded game. Input, moves, drawing, status. `Session` wraps
  it and supplies undo, redo, restart and solve.

Two rules make any size workable, and every puzzle is written to them:

1. **A move costs what it changes.** `Rules::apply` takes a move and returns
   the move that undoes it. Nothing is copied or rescanned per move; win
   detection is kept as counters updated incrementally. Undo history is a
   tree of inverse moves (see "Undo"), so it is as small as the moves.
2. **Drawing costs what is on screen.** `Rules::draw` receives the visible
   rectangle and the zoom, and emits commands only for that. Zoomed far out,
   it samples the board (`View::stride`) so the work is bounded by the
   screen's pixels. The page's "Full detail when zoomed out" setting (on by
   default) instead asks for the zoom of 48 pixels a cell and paints that at
   the real size, while at most 100 000 cells are in view (`web/app.js`,
   `DETAIL`). Boards of tiles need no such limit (see "Tiles").

Drawing is a flat `Vec<f32>` of commands (`draw.rs`: rectangles, lines,
discs, rings, triangles, text) that the page reads straight out of WebAssembly
memory and replays onto a 2D canvas (`web/paint.js`). Colours come from a `Theme`,
so every puzzle supports light and dark.

The player can have any of the shared colours (`PALETTE`, `colour(k)`) shown
in grey of the same luminance. That is the page's alone: it asks the engine for
their values (`efpc_palette`) and `web/paint.js` replaces them as it paints the
board, the tools and the screenshot. They are known by value, so no theme colour
may equal one. A colour a puzzle mixes from one of them is made with
`draw::tint` (or told with `draw::follows`); the page learns of it through
`efpc_tint` and shows it in the grey of its own luminance along with its colour.
The popup lists the colours of the tools and of the whole board: a board too
large to draw at once is gone through in slices while the popup is open. The
choice lasts while the same kind of puzzle is on screen.

In the same popup the player can give each listed colour one of their own, by
palette index and theme, for all puzzles (localStorage `efpc.colours`). The page
paints it in place of the engine's value. A tint of it made over the theme's
`cell` or `given` colour is made anew with the same share of the new colour
(`retint` in `web/paint.js` finds the fraction from the value); any other mixture is
shifted by the whole change. Grey wins over a chosen colour while on.

A puzzle may also draw its last move part of the way done
(`Rules::draw_anim`), from the few numbers `apply` kept about it. The page
notices a move by the session's `epoch`, runs frames for `anim_ms`
milliseconds if animations are on for that puzzle, and is idle again.

### Undo

Undo and redo act as in any program, but a move made after an undo drops
nothing: it starts a branch. `history.rs` keeps the shape of the tree, `Session`
the moves beside it: on the way from the start to where the game is, each
node's moves take it back; elsewhere they do it again. Redo goes to the child
last left, and `Game::go_to` undoes to the common ancestor and redoes from
there, shown at rest. A node is what undo takes back as one: a move, a
press-drag-release, or a step of a solve. A puzzle may name its moves
(`Rules::label`); else they are "Move 17".

At most 50 000 nodes and 4 million moves are kept. Above that the oldest
leaves off the current path go, a batch at a time, so a move's share of it
is small. The page's "Undo tree" panel (`web/history.js`) has a row for each
node, laid out by the engine, and makes only the rows in view.

### Tiles

Where every cell shows one of a few pictures, sending each cell's commands is
waste. Such a game also offers `Rules::tiles` (`tiles.rs`): how many different
tiles there are, how to draw each into a unit cell, which tiles a row of cells
shows, and what goes over them (the frame, a piece on the move). Pipes does;
its 64 tiles are the connections, powered or not, centre or not.

Below 48 device pixels a cell, with "Full detail" on, the page paints such a
board from pictures (*sprites*). `web/tiles.js` draws each tile once with the
ordinary painter, as many pixels wide as a cell on screen, rounded up, and
keeps the sprites per size and theme until another game is loaded. So panning
and playing draw no tile again, and zooming does only when a cell becomes a
whole pixel larger or smaller. At one and two pixels the sprites are averaged
from larger ones; at one, a tile is its mean colour.

A frame is then made in the engine (`TilePainter`), going from the pixels of
the screen to those of the sprites: a pixel is the mean of all the sprite
pixels it covers, weighted by how much of each it covers, whichever cells they
are in. There are no seams, every line weighs the same wherever it falls, and
a pixel over many cells has the mean of their colours. The weights are the same
for all pixels of a column, and of a row, so they are worked out once a frame;
the board is laid out one row of sprite pixels at a time, never as a whole. The
page puts the result on the canvas with one `putImageData` and replays the
commands for what goes over it. The cost is that of the screen's pixels plus,
far zoomed out, that of reading the cells in view; with three or more cells to a
pixel, only every second row (or fewer) is read.

The screenshot is painted the same way, in strips. The icons, larger cells and
"Full detail" off use `draw`, so a puzzle with tiles still has to draw itself.

### Progress

`Play` (`save.rs`) holds a game and a journal of what its player did: every
input, tool and command, in order. The engine is deterministic, so doing the
same again in a fresh game gives the same board, undo tree and
tool; no puzzle has code for saving. A save is the journal behind a header
that names the puzzle (id, parameters, seed) and carries a version, a
checksum, a mark of the description, whether it is solved and how many moves
were applied, so a save that is damaged, of another puzzle or no longer plays
as it did is an error. The layout is documented at the top of the file.

Pointer positions are rounded to 1/64 unit before the game sees them, so that
playing and replaying are the same; a drag step takes two bytes, a tap about
five. 100 000 pointer events are 110 to 290 KB and replay in about 10 ms.

A solve is one byte: 3 for a solve in one move, 24 for one by the puzzle's own
steps (`Rules::solve_steps`), which replaying makes again. Saves from before
there were steps hold a 3 and stay as they were.

Going to a node of the undo tree is kept as the node's number; the numbers
follow from what was done. Since undone moves were always in the journal, even
a save from before there was a tree opens with its branches.

This rests on one rule: an input may depend on nothing outside the game, not
the time, nor what was drawn. The one exception, the scale the board is drawn
at (for grab distances), is told through `Rules::set_scale` and is in the
journal too. The harness replays random play of every puzzle.

## The bridge (crates/wasm)

A plain C ABI, about fifty functions, no binding generator. Text and bytes
cross through buffers the caller allocates; results sit in an output buffer.
`web/engine.js` is the only JavaScript that touches it. The crate also
builds natively, where its tests drive a whole game through the same ABI.
After a key, `efpc_cursor` gives the rectangle of what the keyboard cursor is
on (`Rules::cursor_rect`); the client pans just enough to keep it in sight.

`efpc_mistake` finds the next mistake the board marks, for the Mistake button.
It compares nothing with the solution: it draws the board in windows of 32x32
cells (`core/src/mistakes.rs`) and keeps what is in the error colours. The
client asks for a window at a time, for 6 ms, then lets the page breathe, and
frames what it finds until the player moves the view.

## The client (web/)

Plain ES modules with no build step and no dependencies. It knows nothing
about any particular puzzle: the menus, parameter forms and toolbars are
built from the catalogue the engine reports, so a new puzzle appears without
touching JavaScript.

It keeps one saved game per kind of puzzle in the browser (`saves.js`:
IndexedDB, or localStorage where that is missing): the engine's save, the
description if it is under 256 KB (else it is generated again), the camera and
the time. A game is saved within two seconds of a move (after one, when the page
is next idle) and when the page is hidden or left. It takes the place of the saved one of its kind with its first move,
so following a link or looking at a new puzzle loses nothing. An address that
names the saved puzzle, or only its kind, resumes it; no address, the game
last on screen. Storage that fails is silent.

The journal is written whole at each save and has no cap of its own (the undo
tree's caps do not shorten it). Measured in headless Chromium on a desktop, as
`engine.save()` on the main thread plus the database put until it is committed:

| moves | save | size | `save()` + put |
|---|---|---|---|
| 1 000 | Lights Off 50×50 | 6 KB | under 1 ms |
| 100 000 | Lights Off 50×50 | 600 KB | about 1 ms |
| 4 000 000 (`MOVES`) | Lights Off 50×50 | 24 MB | 23 + 29 ms (worst of five 56 ms) |

Since the last is over 50 ms, the save after a move waits for the page to be idle.

The same kind may be open in two tabs. Each put notes its time in localStorage
(`efpc.at.ID`), so a tab knows cheaply that another has saved since. Looked at
again, a tab with nothing unsaved shows the newer save and says so. One that
has moves of its own when it saves writes them (they are on screen) and keeps
the other tab's game beside it, for "Restore the other version".

A database write begun as the page goes is often lost, so what the database has
not confirmed by then is also written to localStorage, which is done at once.
The next look at the database moves it there, as it does with games saved on a
visit on which the database did not answer in time. Of two saves of a kind the
later counts; if the other is a different, unfinished game it is kept as "the
other version".

For a player who signed in, `sync.js` sends the same bytes to the server a few
seconds after they are kept in the browser, and asks the server when a puzzle
is opened (for 2.5 s at most). The browser's save counts while a request is
under way or fails. Per kind the browser remembers the time of the server's
save that its own came from, so it can tell which side has news. If both have,
the later wins (a game being played always stays on screen) and the other is
kept beside it in the browser, for "Restore the other version". Starting
another game of the kind drops it.

`signin.html` is a page of its own, so that Google's script is loaded only for
who goes there and never runs beside the game, whose page stays cross-origin
isolated.

Puzzles are chosen from a grid of pictures (the button with the puzzle's
name, or `/`). Each is a tiny game drawn by the engine: a table
(`crates/core/src/icons.rs`) gives its parameters, seed, the play that brings
it to a telling state and the part to show, and the group the puzzle is
listed under. A third engine instance draws them (`web/icons.js`) once the
board is up, a few at a time while the page is idle, again when the theme or
the pixel ratio changes, and is then dropped.

## The server (crates/server)

axum on a single-threaded tokio runtime. Files are streamed from disk;
`cargo xtask dist` writes a `.gz` beside each file and the server sends that
when the browser accepts it. Responses carry `Cache-Control: no-cache`, so a
returning player revalidates each file with one cheap `304`.

With a Google client ID it also keeps saves (`/api/`, listed in `api.rs`):

- `google.rs` checks the ID token of Google's sign-in: RS256 under Google's
  published keys, audience, issuer, expiry. The keys are fetched over HTTPS when
  first needed, after a day, and for an unknown key id, at most once a minute.
- `session.rs` hands out the server's own cookie: account and expiry under an
  HMAC. No session is stored. The secret is `DIR/secret`.
- `storage.rs` keeps `DIR/saves/ACCOUNT/ID.save`, written to a temporary file,
  flushed and renamed. A request touches its own account's directory only; the
  size of the whole is counted at the start and kept in memory. A write names
  the save it replaces and is refused if another is there.

Disk work runs on the two file threads, so the thread that serves never waits.
Every limit is a constant in `storage.rs`, the cap over all an option.

## Generation in WebAssembly

Measured once each on 2026-12-18 with `scripts/time_wasm.py` (the page's worker
in a headless Chromium 150.0.7871.181, seed `time`, against `examples/gen` in
release with the same board and seed), on an AMD Ryzen 9 9955HX with 62 GiB
under Linux. Loading the engine is not counted.

| Puzzle | Parameters | WebAssembly | Native | Ratio |
|---|---|---|---|---|
| Longest Run | 948x948, hard (the cap) | 19.3 s | 14.9 s | 1.29 |
| Suguru | 1000x1000, k=9 | 16.6 s | 11.4 s | 1.45 |
| Arrow Path | 2000x8 | 13.5 s | 9.5 s | 1.42 |
| Side Lengths | 300x300, hard | 13.3 s | 10.0 s | 1.33 |
| Nearest Corner | 300x300, hard | 12.8 s | 8.8 s | 1.46 |
| Tapa | 600x600, normal | 10.3 s | 7.7 s | 1.34 |
| Ripple Effect | 1000x500, k=9 | 10.2 s | 7.9 s | 1.30 |
| Map Coloring | 3000x3000, 2,250,000 regions, 3 colours, s=8 | 13.1 s | 8.7 s | 1.51 |
| Longest Run | 1000x1000, normal | 6.5 s | 5.1 s | 1.27 |
| Nearest Corner | 300x300, normal | 5.9 s | 4.0 s | 1.48 |
| Nearest Corner | 300x300, easy | 5.5 s | 3.7 s | 1.49 |
| Nurikabe | 2000x2000 | 6.3 s | 5.4 s | 1.15 |
| Map Coloring | 2000x2000, 500,000 regions, 8 colours, s=2 | 4.5 s | 2.6 s | 1.76 |
| Map Coloring | the same, s=8 | 3.3 s | 2.4 s | 1.41 |
| Side Lengths | 100x100, hard | 3.3 s | 2.5 s | 1.31 |
| Tapa | 300x300, hard | 3.2 s | 2.4 s | 1.32 |
| Beam Sums | 1000x1000, hard | 3.1 s | 2.3 s | 1.35 |
| Side Lengths | 300x300, normal | 2.9 s | 2.5 s | 1.16 |
| Beam Sums | 1000x1000, normal | 2.8 s | 2.1 s | 1.32 |
| Map Coloring | the same, s=1 | 2.6 s | 1.0 s | 2.62 |
| Side Lengths | 300x300, easy | 2.7 s | 2.2 s | 1.20 |
| Nearest Corner | 100x100, hard | 2.2 s | 1.5 s | 1.44 |
| Tapa | 300x300, normal (largest preset) | 2.0 s | 1.6 s | 1.22 |
| Longest Run | 100x100, hard | 1.9 s | 1.6 s | 1.20 |
| Longest Run | 100x100, normal | 1.3 s | 1.0 s | 1.26 |
| Map Coloring | the same, s=0 | 0.93 s | 0.37 s | 2.49 |
| Beam Sums | 1000x1000, easy (largest preset) | 0.92 s | 0.66 s | 1.40 |
| Beam Sums | 100x100, normal | 0.81 s | 0.63 s | 1.28 |
| Side Lengths | 100x100, normal | 0.73 s | 0.65 s | 1.14 |
| Tapa | 100x100, hard | 0.71 s | 0.54 s | 1.31 |
| Nearest Corner | 100x100, normal | 0.58 s | 0.36 s | 1.60 |
| Nearest Corner | 100x100, easy (largest preset) | 0.56 s | 0.35 s | 1.63 |
| Longest Run | 1000x1000, easy (largest preset) | 0.66 s | 0.52 s | 1.26 |
| Beam Sums | 100x100, hard | 0.58 s | 0.44 s | 1.30 |
| Side Lengths | 100x100, easy (largest preset) | 0.54 s | 0.42 s | 1.27 |
| Tapa | 100x100, normal | 0.41 s | 0.32 s | 1.28 |
| Hashiwokakero | 2000x2000, max=4, islands=40 | 0.39 s | 0.22 s | 1.80 |
| Beam Sums | 100x100, easy | 0.37 s | 0.27 s | 1.35 |
| Longest Run | 100x100, easy | 0.32 s | 0.25 s | 1.29 |
| Tapa | 100x100, easy | 0.30 s | 0.21 s | 1.39 |
| Tapa | 300x300, easy | 0.29 s | 0.22 s | 1.33 |
| Slitherlink | 700x500 (largest preset) | 0.12 s | 0.06 s | 2.02 |
| Map Coloring | 1000x700, 8 colours, with holes (largest preset) | 0.51 s | 0.26 s | 1.98 |
| Map Coloring | the same, flat | 0.10 s | 0.05 s | 2.02 |
| Sudoku | 25x25, easy (largest preset) | 3 ms | 1 ms | 3.2 |
| Hashiwokakero | 45x45 | under 1 ms | under 1 ms | |

For limits: WebAssembly costs 15 to 45% more than native on the slow boards. No
maximum measured passes 30 s. Longest Run hard is capped at 900,000 cells (948x948
for a square), where it stays under 20 s; 1000x1000 took 21 s before the cap,
and 41 s before its solver was made faster. Its rows were measured again after
that. Side Lengths hard needs no cap: 300x300, its largest size, stays under 20 s
since its numbers are taken away with one solve of the board a batch.

Map Coloring's rows are of 2026-12-19, beside other work on the machine. Its
borders have the slopes x and 1/x up to the setting s, at most 8: a triangle is
then up to four squares large, 1/8 and 1/9 would differ by less than a degree,
and a square's cut fits a byte. With s from 2 up at most one region for every
four squares is made (`Puzzle::adjust`), else one for every two; no size is
capped. Panned frames of the 2000x2000 boards above, the whole frame in the page
(a 1280x485 canvas in headless Chromium) and the engine's share natively (for a
1920x1080 view):

| s | page, 4 px a cell | page, 30 px | native, 0.5 px | native, 4 px | native, 30 px |
|---|---|---|---|---|---|
| 0 | 5.2 ms | 0.7 ms | 1.4 ms | 2.0 ms | 0.02 ms |
| 1 | 10.5 ms | 1.0 ms | 1.4 ms | 2.9 ms | 0.04 ms |
| 2 | 7.8 ms | 0.7 ms | 1.4 ms | 3.4 ms | 0.03 ms |
| 8 | 8.0 ms | 0.8 ms | 1.6 ms | 3.7 ms | 0.03 ms |

From 5 colours up a map can lie on a surface with holes (`surface=holes`,
`map_surface.rs`; borders level and upright only), where as many regions as
there are colours all touch each other. A surface needs at least
⌈(c-3)(c-4)/12⌉ holes for that. Boards have so many up to 8 colours; from 9 up,
with k = ⌈(c-2)/2⌉ pairs of regions, they have k(k-1)/2. `Puzzle::adjust`
raises a board to the least size its pattern fits in; no number of colours is
capped. Measured on 2026-12-20 (seed `time`), one region for about 8 cells on
the least boards and 100,000 on the large ones:

| Colours | Holes (least there can be) | Least board | Native | 1000x700, native | 1000x700, WebAssembly |
|---|---|---|---|---|---|
| 5 | 1 (1) | 27x18 | 0.14 ms | 0.14 s | 0.32 s |
| 7 | 1 (1) | 27x24 | 0.14 ms | 0.14 s | 0.31 s |
| 8 | 2 (2) | 36x27 | 0.18 ms | 0.26 s | 0.51 s |
| 12 | 10 (6) | 63x48 | 0.42 ms | 0.22 s | 0.43 s |
| 64 | 465 (305) | 375x282 | 12 ms | 0.14 s | |

3000x3000 with 2,250,000 regions and 8 colours takes 5.3 s (8.8 s in
WebAssembly).

With `surface=round-holes` (the presets') forces lay the same patterns out
(`map_forces.rs`): each cell of the pattern and each hole is a body, bodies that
touch are joined by springs, holes push each other away, and no step may turn a
triangle of the net over, so all touches stay. What holds a region together is
drawn along the springs, every other cell goes to the nearest of those. The work
is on the bodies (54 for 5 colours, 11750 for 64), then linear in the cells. The
least boards need 2.5 cells for each of the pattern's instead of 3. `holes` is
kept as it was for the seeds and addresses made with it. Natively (2026-12-20):

| Colours | Least board | Native | 1000x700, native |
|---|---|---|---|
| 5 | 23x15 | 0.5 ms | 0.10 s |
| 7 | 23x20 | 0.5 ms | |
| 8 | 30x23 | 0.8 ms | 0.11 s (WebAssembly 0.26 s) |
| 12 | 53x40 | 2.6 ms | 0.11 s |
| 64 | 313x235 | 88 ms (WebAssembly 0.18 s) | 0.21 s |

Such a board is drawn in relief (`map_relief.rs`): light and shade, and the lines
of an even net on the rounded body's skin. What each hole does to the cells round
it is worked out once, when the board is first drawn, in time linear in the cells:
5 ms for 1000x700 natively, 0.6 ms for 300x200, 45 ms for the 465 holes of 64
colours on 375x282. A frame costs what is in view.
Panned frames in the page (1280x457 canvas) and the engine's share natively (for
1280x800 pixels), without and with the relief, 8 colours:

| Board, pixels a cell | Page | Native |
|---|---|---|
| 1000x700, 40 | 0.2, 0.3 ms | 0.02, 0.09 ms |
| 1000x700, 12 | 0.6, 0.9 ms | 0.14, 0.32 ms |
| 1000x700, 4 (native 3.6) | 4.9, 6.1 ms | 1.7, 3.5 ms |
| 1000x700, 1 (native 0.5) | 10.5, 12.8 ms | 0.22, 0.84 ms |
| 300x200, whole | 9.1, 11.1 ms | 1.4, 2.6 ms |
| 60x40, whole | 0.6, 0.8 ms | 0.08, 0.13 ms |

The relief is of the page, not of the game: `Canvas::plain` leaves it out,
`efpc_relief` sets that, and the page keeps the player's choice (localStorage
`efpc.relief`; `?relief=off` for one visit). So it is in no seed, save or record.

The same boards can be shown as that body (the switch 3D, `map_body.rs`): both faces,
the rounded rims and the holes' tunnels, in perspective, turned about two axes. The
core makes the picture itself, pixel by pixel with a depth, as it does for boards of
tiles; the page puts it on its canvas with one `putImageData` and replays the letters
over it as commands. That was chosen over quads painted back to front on the canvas
(up to 210,000 paths a frame, with seams between them) and over WebGL (a second
renderer that native tests cannot run). A game offers its body through
`Rules::solid` (`solid.rs`); what is clicked is found by a ray to the body's triangles.
A press there is played as the press on the flat board that does the same: at that cell,
or, where the underside has another region than the top, on that region's first cell on
top. So moves, journals and saves are the flat board's. While it is turned or zoomed the
picture has at most 360,000 pixels, at rest up to four for each of the screen's.
Boards of more than 200,000 cells refuse, and say so. The switch (`efpc.solid` in
localStorage, `?solid=on` for one visit) and the turn are the page's, in no seed,
address, save or record.

A turned frame in the page (headless Chromium, 2026-12-20), and the WebAssembly
engine's share of it:

| Board | 1280x460 canvas | 1920x900 canvas |
|---|---|---|
| 60x40, 8 colours | 3.6, 2.6 ms | 5.6, 3.0 ms |
| 375x282, 64 colours | 12.4, 11.5 ms | 15.7, 13.0 ms |
