// Boards of tiles: each different tile is drawn once into a small picture (a
// sprite), and the engine paints every frame from those, pixel by pixel
// (crates/core/src/tiles.rs). This file makes the sprites.

import { paint } from './paint.js';

/** From this many device pixels a cell on, the board is drawn as any other. */
const LARGEST = 48;
/**
 * Sprites of one and two pixels are not drawn at their size, where a line a pixel wide would fill
 * them, but at `LARGEST` with the thinnest lines this wide, and averaged: the lines fade out.
 */
const THINNEST = [0, 2, 8];

export class TileView {
  #engine;
  /** Sprites of the current game by theme and size. */
  #sprites = new Map();
  /** Which of them the engine has. */
  #given = '';
  #ctx = null;

  constructor(engine) {
    this.#engine = engine;
  }

  /** Another game is loaded: its tiles are others. */
  reset() {
    this.#sprites.clear();
    this.#given = '';
  }

  /** Whether the board is to be painted here at `scale` device pixels a cell. */
  suits(scale) {
    return scale < LARGEST && this.#engine.tileCount() > 0;
  }

  /**
   * Paint the background and the tiles on the rows of `ctx`'s canvas from `top` on, `height` of
   * them; world (0, 0) is at device pixel (x, y), and the last move `t` of the way done.
   */
  paint(ctx, scale, x, y, dark, t = 1, top = 0, height = ctx.canvas.height) {
    // As many pixels as the screen has, or just more: one size for each whole number of them.
    const size = Math.max(1, Math.ceil(scale - 1e-6));
    const key = `${dark}/${size}`;
    if (key !== this.#given) {
      if (!this.#sprites.has(key)) this.#sprites.set(key, this.#make(size, dark));
      this.#engine.setSprites(size, this.#sprites.get(key));
      this.#given = key;
    }
    const { width } = ctx.canvas;
    const pixels = this.#engine.paintTiles(x, y - top, scale, width, height, dark, t);
    ctx.putImageData(new ImageData(pixels, width, height), 0, top);
  }

  #make(size, dark) {
    const thinnest = THINNEST[size] ?? 1;
    const side = size < THINNEST.length ? LARGEST : size;
    if (!this.#ctx) {
      const canvas = document.createElement('canvas');
      canvas.width = canvas.height = LARGEST;
      this.#ctx = canvas.getContext('2d', { alpha: false, willReadFrequently: true });
    }
    const count = this.#engine.tileCount();
    const bytes = size * size * 4;
    const all = new Uint8Array(count * bytes);
    for (let tile = 0; tile < count; tile++) {
      const { cmds, text } = this.#engine.drawTile(tile, dark);
      paint(this.#ctx, cmds, text, side, 0, 0, thinnest);
      const { data } = this.#ctx.getImageData(0, 0, side, side);
      all.set(side === size ? data : average(data, side, size), tile * bytes);
    }
    return all;
  }
}

/** The picture `data`, `side` pixels square, made `size` pixels square, which divides it. */
function average(data, side, size) {
  const block = side / size;
  const sums = new Float64Array(size * size * 4);
  for (let y = 0; y < side; y++) {
    for (let x = 0; x < side; x++) {
      const to = (Math.floor(y / block) * size + Math.floor(x / block)) * 4;
      const from = (y * side + x) * 4;
      for (let k = 0; k < 4; k++) sums[to + k] += data[from + k];
    }
  }
  return sums.map((sum) => Math.round(sum / (block * block)));
}
