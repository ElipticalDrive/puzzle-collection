// The pictures puzzles are chosen by: each a tiny game, set up and drawn by an
// engine instance of its own (crates/core/src/icons.rs), so that the game on
// screen is never disturbed. They are made a few at a time while the page has
// nothing else to do, for one theme and pixel ratio, and kept until either
// changes; the instance is dropped when all are made.

import { loadEngine } from './engine.js';
import { paint, css } from './paint.js';

/** How long one go may take while nobody waits for the pictures, and while somebody does (ms). */
const IDLE = 6;
const BUSY = 12;

export class Icons {
  /** The canvases that show each puzzle: Map of id to [canvas]. */
  #places = new Map();
  /** The ids whose pictures are up to date with `#key`. */
  #made = new Set();
  #key = '';
  #dark = false;
  /** The one to make before all others. */
  #first = null;
  #running = false;
  #hurry = false;
  /** Milliseconds of work on the page's thread, and the longest go, since the pictures were last begun. */
  spent = { total: 0, longest: 0, slowest: '' };

  /** Show this puzzle's picture on `canvas` from now on; `size` in CSS pixels. `first`: before any other. */
  place(id, canvas, size, first = false) {
    if (first) this.#first = id;
    for (const places of this.#places.values()) places.delete(canvas);
    if (!this.#places.has(id)) this.#places.set(id, new Map());
    this.#places.get(id).set(canvas, size);
    this.#made.delete(id);
  }

  /** Make what is missing or of another theme. `hurry`: somebody is waiting. Resolves when all are made. */
  async make(dark, hurry = false) {
    const key = `${dark}/${window.devicePixelRatio || 1}`;
    if (key !== this.#key) {
      this.#key = key;
      this.#dark = dark;
      this.#made.clear();
      this.spent = { total: 0, longest: 0, slowest: '' };
    }
    this.#hurry ||= hurry;
    if (this.#running || !this.#next()) return;
    this.#running = true;
    try {
      let engine = await loadEngine();
      while (this.#next()) {
        await this.#turn();
        const start = performance.now();
        do {
          const id = this.#next();
          if (!id) break;
          const before = performance.now();
          this.#made.add(id);
          try {
            this.#draw(engine, id);
          } catch (err) {
            console.error(`icon of ${id}: ${err.message}`);
            // After a crash the instance cannot be used again.
            if (err instanceof WebAssembly.RuntimeError) engine = await loadEngine();
          }
          const took = performance.now() - before;
          this.spent.total += took;
          if (took > this.spent.longest) Object.assign(this.spent, { longest: took, slowest: id });
        } while (performance.now() - start < (this.#hurry ? BUSY : IDLE));
      }
    } catch (err) {
      console.error(`icons: ${err.message}`);
    } finally {
      this.#running = false;
      this.#hurry = false;
    }
  }

  #next() {
    if (this.#first && !this.#made.has(this.#first)) return this.#first;
    for (const id of this.#places.keys()) if (!this.#made.has(id)) return id;
    return null;
  }

  /** Wait for a moment to work in. */
  #turn() {
    return new Promise((resolve) => {
      if (this.#hurry || !window.requestIdleCallback) setTimeout(resolve, this.#hurry ? 0 : 30);
      else requestIdleCallback(resolve, { timeout: 500 });
    });
  }

  #draw(engine, id) {
    const [x, y, w, h, scale] = engine.icon(id);
    // A square of the page's own colour with the board in its middle and a little air around it.
    const side = Math.max(w, h) * 1.06;
    const x0 = x + (w - side) / 2;
    const y0 = y + (h - side) / 2;
    const background = css(engine.background(this.#dark));
    const { cmds, text } = engine.draw(x0, y0, x0 + side, y0 + side, scale, this.#dark);
    for (const [canvas, size] of this.#places.get(id)) {
      const pixels = Math.round(size * (window.devicePixelRatio || 1));
      canvas.width = canvas.height = pixels;
      const ctx = canvas.getContext('2d', { alpha: false });
      ctx.fillStyle = background;
      ctx.fillRect(0, 0, pixels, pixels);
      const s = pixels / side;
      paint(ctx, cmds, text, s, -x0 * s, -y0 * s, 1, css);
    }
  }
}
