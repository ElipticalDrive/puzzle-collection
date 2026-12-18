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

The browser runs the engine twice. A worker generates (which may take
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
   list of inverse moves, so it is as small as the moves.
2. **Drawing costs what is on screen.** `Rules::draw` receives the visible
   rectangle and the zoom, and emits commands only for that. Zoomed far out,
   it samples the board (`View::stride`) so the work is bounded by the
   screen's pixels.

Drawing is a flat `Vec<f32>` of commands (`draw.rs`: rectangles, lines,
discs, rings, text) that the page reads straight out of WebAssembly memory
and replays onto a 2D canvas (`web/paint.js`). Colours come from a `Theme`,
so every puzzle supports light and dark.

A puzzle may also draw its last move part of the way done
(`Rules::draw_anim`), from the few numbers `apply` kept about it. The page
notices a move by the session's `epoch`, runs frames for `anim_ms`
milliseconds if animations are on for that puzzle, and is idle again.

## The bridge (crates/wasm)

A plain C ABI, about twenty functions, no binding generator. Text and bytes
cross through buffers the caller allocates; results sit in an output buffer.
`web/engine.js` is the only JavaScript that touches it. The crate also
builds natively, where its tests drive a whole game through the same ABI.

## The client (web/)

Plain ES modules with no build step and no dependencies. It knows nothing
about any particular puzzle: the menus, parameter forms and toolbars are
built from the catalogue the engine reports, so a new puzzle appears without
touching JavaScript.

## The server (crates/server)

axum on a single-threaded tokio runtime. Files are streamed from disk;
`cargo xtask dist` writes a `.gz` beside each file and the server sends that
when the browser accepts it. Responses carry `Cache-Control: no-cache`, so a
returning player revalidates each file with one cheap `304`.
