// The puzzle engine: a thin wrapper over the WebAssembly module's C ABI
// (crates/wasm). Used by the page to play and by the worker to generate.

import { follow } from './paint.js';

const WASM_URL = new URL('./pkg/efpc.wasm', import.meta.url);

/** The compiled module, kept for further instances. */
let compiled = null;

export async function loadEngine() {
  if (compiled) return new Engine((await WebAssembly.instantiate(compiled, {})).exports);
  let instance;
  try {
    ({ instance, module: compiled } = await WebAssembly.instantiateStreaming(fetch(WASM_URL), {}));
  } catch (err) {
    // Hosts that serve .wasm with the wrong content type refuse to stream.
    const response = await fetch(WASM_URL);
    if (!response.ok) throw new Error(`could not load the puzzle engine (HTTP ${response.status})`);
    ({ instance, module: compiled } = await WebAssembly.instantiate(await response.arrayBuffer(), {}));
  }
  return new Engine(instance.exports);
}

export class Engine {
  #x;
  #encoder = new TextEncoder();
  #decoder = new TextDecoder();

  /** How many of the engine's mixed colours `paint.js` has been told of. */
  #tints = 0;
  /** The board is shown as a solid. */
  #solid = false;

  constructor(exports) {
    this.#x = exports;
  }

  // Memory can grow (and its buffer be replaced) on any call: never keep a view.
  #view(ptr, len) {
    return new Uint8Array(this.#x.memory.buffer, ptr, len);
  }

  #out() {
    return this.#view(this.#x.efpc_out_ptr(), this.#x.efpc_out_len());
  }

  #outText() {
    return this.#decoder.decode(this.#out());
  }

  /** Call a fallible export, passing each part (string or bytes) as pointer + length. */
  #call(fn, ...parts) {
    const given = parts.map((part) => {
      const data = typeof part === 'string' ? this.#encoder.encode(part) : part;
      const ptr = this.#x.efpc_alloc(data.length);
      this.#view(ptr, data.length).set(data);
      return [ptr, data.length];
    });
    try {
      if (fn(...given.flat()) !== 0) throw new Error(this.#outText());
    } finally {
      for (const [ptr, len] of given) this.#x.efpc_free(ptr, len);
    }
  }

  catalog() {
    this.#x.efpc_catalog();
    return JSON.parse(this.#outText());
  }

  /** Canonical parameter string: defaults filled in, numbers clamped. */
  normalize(id, params) {
    this.#call(this.#x.efpc_normalize, id, params);
    return this.#outText();
  }

  /** The parameters the board `desc` really has, where `params` were asked for. */
  actual(id, params, desc) {
    this.#call(this.#x.efpc_actual, id, params, desc);
    return this.#outText();
  }

  /** A new puzzle description (a copy, safe to transfer). */
  generate(id, params, seed) {
    this.#call(this.#x.efpc_generate, id, params, seed);
    return this.#out().slice();
  }

  /** Show the puzzle generated from these three; a save will name them. */
  load(id, params, seed, desc) {
    this.#solid = false;
    this.#call(this.#x.efpc_load, id, params, seed, desc);
  }

  /** Show a puzzle's icon; returns the part of its board to draw and the scale to ask for: [x, y, width, height, scale]. */
  icon(id) {
    this.#call(this.#x.efpc_icon, id);
    return this.#outText().split(' ').map(Number);
  }

  /** The game's progress: one self-contained string of bytes (a copy). */
  save() {
    this.#x.efpc_save();
    return this.#out().slice();
  }

  /** What a save is of. Throws if it is not a whole save of this version. */
  saveInfo(save) {
    this.#call(this.#x.efpc_save_info, save);
    // `made`: what the board was generated from; `params` is what is shown.
    const [id, params, made, solved, moves, ...seed] = this.#outText().split('\n');
    return { id, params, made, seed: seed.join('\n'), solved: solved === '1', moves: Number(moves) };
  }

  /** Show a saved game as it was left; `desc` is the description of the puzzle it names. */
  resume(save, desc) {
    this.#solid = false;
    this.#call(this.#x.efpc_resume, save, desc);
  }

  /** Changes with everything the player does. */
  journalLen() { return this.#x.efpc_journal_len(); }

  size() {
    return [this.#x.efpc_width(), this.#x.efpc_height()];
  }

  /** [x0, y0, x1, y1] around all a game without edges has to show; null for a board with edges. */
  extent() {
    const at = this.#x.efpc_extent();
    return at ? Array.from(new Float32Array(this.#x.memory.buffer, at, 4)) : null;
  }

  /** [x0, y0, x1, y1] of what the keyboard cursor is on, or null while there is none to follow. */
  cursor() {
    const at = this.#x.efpc_cursor();
    return at ? Array.from(new Float32Array(this.#x.memory.buffer, at, 4)) : null;
  }

  #mistake(at) {
    const [state, window, y, x, ...rect] = new Float32Array(this.#x.memory.buffer, at, 8);
    return { state, window, y, x, rect };
  }

  /**
   * Looks for the next mistake the board marks, after the one that begins at (x, y) in `window`, in so
   * many windows. `state` 1: found, with its window, place and rectangle; 2: go on from `window`; 0: no more.
   */
  mistake({ window = 0, y = -Infinity, x = -Infinity } = {}, windows = 1) {
    return this.#mistake(this.#x.efpc_mistake(window, y, x, windows));
  }

  /** A mistake found, as it is marked now; `state` 0 if it no longer is. */
  stillMistake({ window, y, x, rect }) {
    return this.#mistake(this.#x.efpc_still_mistake(window, y, x, ...rect));
  }

  /** kind: 0 down, 1 drag, 2 up. button: 0 left, 1 right, 2 middle. True if the display changed. */
  pointer(kind, button, x, y) {
    return this.#input(kind, button, x, y) !== 0;
  }

  /** The pointer is at (x, y) with no button held, or has left the board. True if the display changed. */
  hover(x = NaN, y = NaN) {
    return (this.#solid ? this.#x.efpc_solid_input(4, 0, x, y) : this.#x.efpc_hover(x, y)) !== 0;
  }

  key(code) {
    return this.#input(3, code, 0, 0) !== 0;
  }

  #input(...what) {
    return this.#solid ? this.#x.efpc_solid_input(...what) : this.#x.efpc_input(...what);
  }

  // A board that is the top of a body can be shown as that solid (crates/core/src/solid.rs). While
  // it is, the points `pointer` and `hover` take are the screen's, in world units.

  /** Whether the board can be shown so: { can } and, if it is such a board but cannot, `why`. Null: it is none. */
  solid() {
    const state = this.#x.efpc_solid();
    return state === 0 ? null : state === 1 ? { can: true } : { can: false, why: this.#outText() };
  }

  showSolid(on) {
    this.#solid = on;
    this.#x.efpc_solid_show(on ? 1 : 0);
  }

  turnSolid(yaw, pitch) { this.#x.efpc_solid_turn(yaw, pitch); }

  solidAt(x, y) { return this.#x.efpc_solid_at(x, y) !== 0; }

  /** Where a point of the flat board is on the screen, [x, y] in world units. */
  solidPlace(x, y) {
    return Array.from(new Float32Array(this.#x.memory.buffer, this.#x.efpc_solid_place(x, y), 2));
  }

  /** Paint it as `paintTiles` does, in the shared colours given (in the order of `palette`). */
  paintSolid(x, y, scale, width, height, dark, t, shades) {
    shades.forEach((colour, k) => this.#x.efpc_solid_shade(k, colour));
    const ptr = this.#x.efpc_solid_paint(x, y, scale, width, height, dark ? 1 : 0, t);
    return new Uint8ClampedArray(this.#x.memory.buffer, ptr, width * height * 4);
  }

  /** The commands for what goes over the solid painted last, at `scale` device pixels per unit. */
  drawOverSolid(scale, dark) { return this.#commands(this.#x.efpc_solid_over(scale, dark ? 1 : 0)); }

  undo() { return this.#x.efpc_command(0) !== 0; }
  redo() { return this.#x.efpc_command(1) !== 0; }
  restart() { return this.#x.efpc_command(2) !== 0; }
  solve() { return this.#x.efpc_command(3) !== 0; }

  /** Go to a node of the undo tree. */
  goTo(node) { return this.#x.efpc_go(node) !== 0; }

  /** The undo tree as rows of four numbers: node, lane, passing lanes and flags (crates/core/src/history.rs). */
  history() {
    this.#x.efpc_history();
    return new Uint32Array(this.#out().slice().buffer);
  }

  /** What a node of the undo tree changed. */
  nodeLabel(node) {
    this.#x.efpc_node_label(node);
    return this.#outText();
  }

  /** How long the last change takes to show, in milliseconds; 0 for at once. */
  animMs() { return this.#x.efpc_anim_ms(); }
  /** Changes with every move applied, undo and redo included. */
  epoch() { return this.#x.efpc_epoch(); }

  flags() {
    const f = this.#x.efpc_flags();
    return { solved: (f & 1) !== 0, canUndo: (f & 2) !== 0, canRedo: (f & 4) !== 0 };
  }

  status() {
    this.#x.efpc_status();
    return this.#outText();
  }

  tools() {
    this.#x.efpc_tools();
    return this.#outText().split('\n').filter(Boolean).map((line) => {
      const tab = line.indexOf('\t');
      const color = Number(line.slice(0, tab));
      return { color: color < 0 ? null : color, label: line.slice(tab + 1) };
    });
  }

  tool() { return this.#x.efpc_tool(); }
  setTool(index) { this.#x.efpc_set_tool(index); }

  /** The shared colours puzzles use for "colour 1, colour 2, ...", 0xRRGGBB, in that order. */
  palette() {
    return Array.from({ length: this.#x.efpc_palette_len() }, (_, k) => this.#x.efpc_palette(k));
  }

  background(dark) { return this.#x.efpc_background(dark ? 1 : 0); }

  /** Whether `draw` shows a body's shape (a net and shading) where a board has one. */
  setRelief(on) { this.#x.efpc_relief(on ? 1 : 0); }

  /**
   * Draw the world rectangle at `scale` device pixels per unit, with the last
   * move `t` of the way done (1: the board at rest). The returned
   * views alias engine memory and are valid only until the next engine call.
   */
  draw(x0, y0, x1, y1, scale, dark, t = 1, shown = 0) {
    return this.#commands(this.#x.efpc_draw(x0, y0, x1, y1, scale, dark ? 1 : 0, t, shown));
  }

  #commands(count) {
    for (const n = this.#x.efpc_tint_count(); this.#tints < n; this.#tints++) {
      follow(this.#x.efpc_tint(this.#tints, 0), this.#x.efpc_tint(this.#tints, 1));
    }
    return {
      cmds: new Float32Array(this.#x.memory.buffer, this.#x.efpc_draw_ptr(), count),
      text: this.#view(this.#x.efpc_text_ptr(), this.#x.efpc_text_len()),
    };
  }

  // A board of tiles can be painted from pictures of them (crates/core/src/tiles.rs, web/tiles.js).

  /** How many different tiles the board is made of; 0 if it is not one of tiles. */
  tileCount() { return this.#x.efpc_tile_count(); }

  /** The commands for one tile, in the unit cell; valid as those of `draw`. */
  drawTile(tile, dark) { return this.#commands(this.#x.efpc_draw_tile(tile, dark ? 1 : 0)); }

  /** Give the pictures of all tiles, `size` pixels square, one after another (RGBA bytes). */
  setSprites(size, bytes) { this.#view(this.#x.efpc_sprites(size), bytes.length).set(bytes); }

  /** Paint the tiles from the pictures, world (0, 0) at pixel (x, y): RGBA bytes, valid until the next engine call. */
  paintTiles(x, y, scale, width, height, dark, t = 1) {
    const ptr = this.#x.efpc_paint_tiles(x, y, scale, width, height, dark ? 1 : 0, t);
    return new Uint8ClampedArray(this.#x.memory.buffer, ptr, width * height * 4);
  }

  /** As `draw`, but only what goes over the tiles. */
  drawOver(x0, y0, x1, y1, scale, dark, t = 1, shown = 0) {
    return this.#commands(this.#x.efpc_draw_over(x0, y0, x1, y1, scale, dark ? 1 : 0, t, shown));
  }
}
