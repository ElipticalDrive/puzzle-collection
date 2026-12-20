# Adding a puzzle

A puzzle is one file, `crates/core/src/puzzles/<id>.rs`, plus two lines in
`crates/core/src/puzzles/mod.rs` (a `pub mod` and an entry in `all`, both in
alphabetical order of the puzzle's name). No JavaScript changes: the page
builds its menu, parameter form and toolbar from what the puzzle reports.

`crates/core/src/puzzles/map.rs` is the reference. Read it first; it shows
every part below in about 600 lines.

## What to implement

`Puzzle` (the kind) on a unit struct:

| Method | Notes |
|---|---|
| `id` | Lowercase letters and digits. Appears in URLs; never change it later. |
| `name`, `blurb`, `help` | The genre's common name; one sentence on the goal; one short paragraph on the controls. |
| `params` | A `static [ParamSpec; N]`. Use `w` and `h` for grid size; without them, give the size chip in `SIZES` in `lib.rs`. |
| `presets` | Named parameter strings in **canonical form**: every key, in spec order. Small to huge. |
| `generate` | Parameters and an `Rng` to a description (`Vec<u8>`). |
| `load` | A description to `Session::boxed(your_rules)`. |

`Rules` (one game) on your state struct: `size`, `input`, `apply`, `solved`,
`solve_move`, `draw`, `status`, and optionally `solve_steps` (solve step by
step, see rule 3), `tools` / `tool` / `set_tool`
and `anim_ms` / `draw_anim` (see "Animating a move"). If every cell shows one of
a few pictures, `tiles` makes huge views quick to paint: see `tiles.rs`, and
Pipes for an example.

## The rules every puzzle keeps

1. **Deterministic generation.** Use only the `Rng` you are given. No
   `HashMap` iteration order, no time, no threads.
2. **The description is self-contained** and carries the solution, so
   "Solve" needs no search at play time. Write it with `Writer`, read it
   with `Reader`. `load` must return `Err` for anything malformed and never
   panic or allocate without bound: check every count against the board
   size (`Reader::range`) before allocating or indexing.
3. **A move costs what it changes.** `apply(mv)` performs the move and
   returns its inverse. No full-board scans or copies in `apply` for an
   ordinary move; keep "is it solved" as counters you update. A bulk move
   (such as the one `solve_move` returns, holding a whole new state) may be
   linear, and its inverse holds the old state.
   "Solve" is undone step by step if you also give `solve_steps`: the
   ordinary moves from the current state to the solution, one for each thing
   that is wrong and none for what is right (`cell_steps` and `mark` in
   `game.rs` make them for a board of cells, `pieces` for moves that are
   lists). For a puzzle of movement, a good way if one is cheap to find (say
   in `help` that it is not proven shortest), and `None` where it would be
   too long: then `solve_move` is used. `Session` keeps at most 1000 undo
   entries per solve, with several steps in each if need be. If `apply` ends
   in a look at the whole board, put that off while `batch` is on. The steps
   may depend on the state only: a save replays them. Changing them later
   changes what old saves replay to, so get them right at once, and add the
   id to `STEPWISE` in `tests/all_puzzles.rs`.
4. **Undo is exact.** After undoing everything, `draw` must emit exactly
   what it did at the start. Selection or cursor state that is not part of a
   move is fine as long as it is not drawn differently after a full undo
   (the harness restores the tool and presses beside the board before
   comparing).
5. **Drawing costs what is on screen.** Use `view.cells(w, h)` for the
   visible range and stride. With stride 1 draw cells properly; with a
   larger stride draw one flat rectangle per sample and skip all detail
   (text, lines, marks). Skip text when `view.scale` is too small to read
   it (below about 9 pixels per cell). Merge runs of equal colour into one
   rectangle where that is easy.
6. **Colours come from the `Theme`** (and `PALETTE` for "colour 1, colour
   2, ..."), never literals, so light and dark both work. `theme.cell` is an
   empty cell, `given` a fixed one, `ink` text, `accent` the player's own
   entries, `err`/`err_bg` mistakes, `good`/`good_bg` things in place.
7. **Any size.** No fixed-size arrays sized by the board, no recursion
   whose depth grows with the board (use an explicit stack), no algorithm
   worse than about O(n log n) in the number of cells on the path every
   board takes. A stronger but slower step (pruning clues, say) is fine
   when it is skipped above a size limit: see `PRUNE_LIMIT` in `map.rs`.
8. **Generated puzzles are fair.** Where the genre promises a unique
   solution, the generator proves it (by solving with the deductions a
   player would use), or the puzzle's `help` says plainly that any valid
   answer wins.

9. **An input's effect depends on nothing outside the game.** What a press,
   drag, release or key does follows from the game's own state and the input
   alone, never from the time, from what was last drawn or from anything the
   page knows: a save replays the inputs into a fresh game and must get the
   same board. The one exception is the scale the board is drawn at, for grab
   distances, which arrives through `Rules::set_scale` and is in the journal.

## Conventions for input

- Left click or tap is the main action, right click (or press and hold on
  touch) the secondary one: clear, mark, rotate the other way.
- Dragging repeats the action across cells where that makes sense. Moves
  made in one press-drag-release are undone together, automatically.
- If a drag with the right button does more than a right click, return `true`
  from `Puzzle::right_drags`: a long press by touch then holds the right
  button until the finger lifts. A test compares the answer with play.
- The Mistake button goes to whatever is drawn in `err` or `err_bg`; marks
  that touch are one mistake. Nothing to write, except where marks apart are one
  mistake (equal digits in a row: `Rules::wrong_with`), where those colours
  mean something else (`Rules::is_mistake`), or where nothing is ever marked
  (`Puzzle::marks_mistakes` is then `false`). `tests/mistakes.rs` plays to see.
- The undo tree lists moves as "Move 17", unless `Rules::label` says in a few
  words what a move changes (see `sudoku.rs`: "r3c4 = 5").
- `Rules::hover` is told where the pointer is while no button is held. Use it
  only to frame what lies under it, for what is hard to see otherwise (the
  pieces of one region in Map Coloring): touch has no such thing, and no save.
- The middle button never reaches a puzzle (the page pans with it).
- If the player chooses among values (colours, digits), offer them as
  `tools` so they work by mouse and touch, and accept digit keys too.
- Keys arrive as Unicode code points, or the constants in `efpc_core::key`
  for arrows, Backspace and Enter. Space never arrives (the page uses it).
- Every puzzle can be played with keys alone; see "The keyboard cursor".
- Return `Act::None` for input that does nothing (a key is then not saved), `Act::Redraw` when only
  display state changed, `Act::Move` otherwise.

## The keyboard cursor

A puzzle played by clicking cells gets the shared `Cursor` (`cursor.rs`): the
arrows move a frame, Enter is the left click on its cell, X the right click.
The first key only shows it, a pointer press hides it. It is not part of any
move: `apply`, undo and `solve_move` leave it alone. Space stays the page's.

1. Field `cursor: Cursor`, made in `load` with `Cursor::new(w, h)`; add
   `.wrapping(true)` if the board's edges join, `.corner(1.0, 1.0)` if the
   grid begins there and not at (0, 0).
2. Move what a press does to a cell into `fn click(&mut self, i, button) ->
   Act<Move>`, with no change for the pointer. What only a drag needs (the
   colour being painted) stays in the `Input::Down` arm.
3. In `input`:

   ```rust
   Input::Down { x, y, button } => {
       let cell = cell_at(x, y, self.w, self.h);
       let hidden = self.cursor.pointer(cell);
       cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
   }
   Input::Key(code) => match self.cursor.key(code) {
       Keyed::Press(i, button) => self.click(i, button),
       Keyed::Moved => Act::Redraw,
       Keyed::Nothing => Act::None, // or the puzzle's own keys: digits, ...
   },
   ```

   Every other way out of the `Down` arm ends in `.or_redraw(hidden)` too.
4. Last in `draw` (in `paint`, if `draw_anim` shares it), at every stride:
   `self.cursor.draw(view, theme, canvas)`.
5. In `help`: "Keys: the arrows move a frame, Enter clicks its cell, X
   right-clicks it." Leave out X if the right click does the same as the left.
6. In `impl Rules`: `fn cursor_rect(&self) -> Option<[f32; 4]> { self.cursor.rect() }`,
   so that the view follows the cursor on a zoomed board. A puzzle whose frame
   is its own (a block, a tube, a region, a selected cell the arrows move)
   gives that frame's rectangle instead, `None` while it is not shown, and
   names itself in `OWN_CURSOR` beside the list below.
7. Tests: the id in `WITH_CURSOR` in `crates/core/tests/all_puzzles.rs`, and
   `keys_alone_win` in your file with `cursor::press_at` (see `akari.rs`).

## Animating a move

Optional, and only for moves that carry something from one place to another
or turn it. A motion is there to show what moved and where from. It is never
decoration: a digit that is typed or a cell that is shaded just appears.
`sliding.rs` and `pipes.rs` are the references.

- Return `true` from `Puzzle::animated`; the page then offers a switch.
- In `apply`, remember what the move moved: a few numbers (a cell and a
  direction), never a copy of the board. Undo and redo are `apply` too, so
  they animate without more work. A bulk move (solve and its inverse) clears
  it. `Session` shows several moves undone at once at rest.
- `Rules::anim_ms` returns the duration, 80 to 200 ms, or 0 when the last
  move has no motion (also before the first move).
- `Rules::draw_anim` draws the board with that move `t` of the way done. At
  `t = 1` it emits exactly what `draw` emits; the easiest way is one private
  `paint` that both call. `t` is already eased: use it linearly.
- The state, the status line and `solved` change at once, and the next input
  works on the new state while the old motion is still on screen. Nothing
  waits for an animation.
- With a stride above 1 there is no motion. A piece may be in view while its
  new cell is just outside it.

The harness checks the end of the motion, its cost and its duration. To see
it: `scripts/shot.py slide "sliding/w=4,h=4/a" --light --query
"press=ArrowLeft&t=0.5"` (or `press=click:X:Y`, in world units).

## Checking it

```sh
scripts/check.py fmt clippy test        # the gate; with `test FILTER`, each filter must match a test and the wasm ABI test runs too
cargo run --release -p efpc-core --example gen -- <id> "w=2000,h=2000"   # time a big one
scripts/shot.py mypuzzle "<id>/w=10,h=10/seed" --light                   # look at it
```

The harness in `crates/core/tests/all_puzzles.rs` covers a new puzzle as
soon as it is registered: determinism, solve / undo / redo / restart, 600
random inputs followed by a full undo, and corrupted descriptions. Add unit
tests in your file for what the harness cannot know: that generated puzzles
obey the genre's rules, that the solution is unique where promised, and
that `solved()` is true exactly when it should be. A handy pattern is to
play real moves through `efpc_core::load` and `Game::input` at known
coordinates.

Give it a picture for the chooser: a row in `crates/core/src/icons.rs` with
its group, the parameters of a tiny board (3 to 6 cells across), a seed, the
play that shows what the puzzle is about (usually `solve`) and, if the whole
board is too busy, the part to show. Look at it among the others with
`scripts/shot.py icons "<id>" --light --query "open=puzzles" --size
1000x1400`, also with `&icon=40`. Without a row the puzzle shows its smallest
preset, solved, in the last group.

Finally, list the puzzle in the table in `README.md` and move it to "Done"
in `ROADMAP.md`.
