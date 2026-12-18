// Replays the engine's draw commands onto a 2D canvas.
// The command format is documented in crates/core/src/draw.rs.

const cssCache = new Map();
function css(color) {
  let s = cssCache.get(color);
  if (s === undefined) {
    s = '#' + (color | 0).toString(16).padStart(6, '0');
    cssCache.set(color, s);
  }
  return s;
}

// Colours the player switched to grey: 0xRRGGBB to the grey of the same luminance. Only what is
// painted as the board goes through this (`boardCss`); the icons do not.
let greys = new Set();
/** Colours the engine mixed from a shared colour, to that colour: they go grey with it. */
const mixed = new Map();
// The player's own colours: the engine's value of a shared colour to the one chosen for it.
let chosen = new Map();
const boardCache = new Map();
/** What the engine mixes shared colours over: the theme's `cell` and `given`, light and dark. */
const UNDER = [0xffffff, 0xe9e6df, 0x24262b, 0x33363d];

/** A colour as the board shows it. */
export function boardCss(color) {
  let s = boardCache.get(color);
  if (s === undefined) {
    s = css(shownColour(color));
    boardCache.set(color, s);
  }
  return s;
}

/** The value `boardCss` paints: grey, else by the player's colour, else as it is. */
export function shownColour(color) {
  const of = sharedOf(color);
  if (greys.has(of)) return greyOf(color);
  const to = chosen.get(of);
  if (to === undefined) return color;
  return color === of ? to : retint(color, of, to);
}

/**
 * `mixed` came from `of`; what the same mixing makes of `to`. The engine mixes `k` of `n` parts of
 * a colour over a theme colour, rounding down: that is found again and applied to `to`. Any other
 * mixture changes by the whole change in colour.
 */
function retint(mixed, of, to) {
  const rgb = (c) => [c >> 16 & 255, c >> 8 & 255, c & 255];
  const pack = (channels) => channels.reduce((out, v) => out << 8 | Math.max(0, Math.min(255, v)), 0);
  const m = rgb(mixed), o = rgb(of), t = rgb(to);
  const mix = (top, under, k, n) => top.map((v, i) => Math.floor((v * k + under[i] * (n - k)) / n));
  for (const under of UNDER) {
    const u = rgb(under);
    const d = o.map((v, i) => v - u[i]);
    const part = d.reduce((sum, v, i) => sum + v * (m[i] - u[i]), 0) / d.reduce((sum, v) => sum + v * v, 0);
    if (!(part > 0 && part < 1.01)) continue;
    // The smallest `n` that gives `mixed` exactly; `k` is next to `part * n`.
    for (let n = 1; n <= 256; n++) {
      for (const k of [Math.floor(part * n), Math.ceil(part * n)]) {
        if (k > 0 && k <= n && pack(mix(o, u, k, n)) === mixed) return pack(mix(t, u, k, n));
      }
    }
  }
  return pack(m.map((v, i) => v + t[i] - o[i]));
}

/** Paint these shared colours (engine value to chosen one). Sprites made before must be made again. */
export function setColours(map) {
  chosen = new Map(map);
  boardCache.clear();
}

/** The grey of the same relative luminance, so that contrast with anything is what it was. */
export function greyOf(color) {
  const linear = (v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  const [r, g, b] = [16, 8, 0].map((shift) => linear(((color >> shift) & 255) / 255));
  const y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  const v = Math.round(255 * (y <= 0.0031308 ? 12.92 * y : 1.055 * y ** (1 / 2.4) - 0.055));
  return v * 0x010101;
}

/** The engine mixed `color` from the shared colour `of`. */
export function follow(color, of) {
  mixed.set(color, of);
  boardCache.delete(color);
}

/** The shared colour a colour was mixed from; else itself. */
export function sharedOf(color) {
  return mixed.get(color) ?? color;
}

/** Show these colours, their mixtures, and no others, in grey. Sprites made before must be made again. */
export function setGreys(colours) {
  greys = new Set(colours);
  boardCache.clear();
}

// Fields of each command, and where among them its colour is.
const LENGTH = [0, 6, 7, 5, 7, 6, 8];
const COLOUR = [0, 5, 6, 4, 4, 5, 7];

/** Add the colour of every command in `f`, or the shared colour it was mixed from, to `into`. */
export function coloursIn(f, into) {
  for (let i = 0; i < f.length && LENGTH[f[i]]; i += LENGTH[f[i]]) into.add(sharedOf(f[i + COLOUR[f[i]]]));
}

const decoder = new TextDecoder();
const FONT = 'system-ui, -apple-system, "Segoe UI", Roboto, sans-serif';

/**
 * @param {CanvasRenderingContext2D} ctx  identity transform, device pixels
 * @param {Float32Array} f   commands
 * @param {Uint8Array} text  text buffer
 * @param {number} s         device pixels per world unit
 * @param {number} tx        device x of world x = 0
 * @param {number} ty        device y of world y = 0
 * @param {number} thinnest  the least a line is wide, device pixels
 * @param {(color: number) => string} ink  how a colour is shown; `css` for as it is
 */
export function paint(ctx, f, text, s, tx, ty, thinnest = 1, ink = boardCss) {
  const n = f.length;
  let i = 0;
  let fill = -1;
  let fontPx = -1;
  // Consecutive lines of one style are stroked as a single path.
  let open = false;
  let pathWidth = -1;
  let pathColor = -1;

  const flush = () => {
    if (open) {
      ctx.stroke();
      open = false;
    }
  };
  const setFill = (color) => {
    if (color !== fill) {
      ctx.fillStyle = ink(color);
      fill = color;
    }
  };

  ctx.lineCap = 'butt';
  ctx.lineJoin = 'round';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';

  while (i < n) {
    switch (f[i]) {
      case 1: { // rect: x y w h colour. Edges snap to pixels so neighbours meet exactly.
        flush();
        setFill(f[i + 5]);
        const xa = Math.round(f[i + 1] * s + tx);
        const ya = Math.round(f[i + 2] * s + ty);
        const xb = Math.round((f[i + 1] + f[i + 3]) * s + tx);
        const yb = Math.round((f[i + 2] + f[i + 4]) * s + ty);
        ctx.fillRect(xa, ya, xb - xa, yb - ya);
        i += 6;
        break;
      }
      case 2: { // line: x1 y1 x2 y2 width colour
        const width = Math.max(thinnest, Math.round(f[i + 5] * s));
        const color = f[i + 6];
        if (!open || width !== pathWidth || color !== pathColor) {
          flush();
          ctx.beginPath();
          ctx.lineWidth = width;
          ctx.strokeStyle = ink(color);
          pathWidth = width;
          pathColor = color;
          open = true;
        }
        let xa = f[i + 1] * s + tx;
        let ya = f[i + 2] * s + ty;
        let xb = f[i + 3] * s + tx;
        let yb = f[i + 4] * s + ty;
        // Keep horizontal and vertical lines crisp.
        const half = (width & 1) / 2;
        if (f[i + 1] === f[i + 3]) {
          xa = xb = Math.round(xa) + half;
        } else if (f[i + 2] === f[i + 4]) {
          ya = yb = Math.round(ya) + half;
        }
        ctx.moveTo(xa, ya);
        ctx.lineTo(xb, yb);
        i += 7;
        break;
      }
      case 3: { // disc: cx cy r colour
        flush();
        setFill(f[i + 4]);
        ctx.beginPath();
        ctx.arc(f[i + 1] * s + tx, f[i + 2] * s + ty, Math.max(0.5, f[i + 3] * s), 0, 6.283185307179586);
        ctx.fill();
        i += 5;
        break;
      }
      case 4: { // text: x y size colour offset length
        flush();
        setFill(f[i + 4]);
        const px = Math.max(1, Math.round(f[i + 3] * s));
        if (px !== fontPx) {
          ctx.font = `600 ${px}px ${FONT}`;
          fontPx = px;
        }
        const off = f[i + 5];
        const str = decoder.decode(text.subarray(off, off + f[i + 6]));
        ctx.fillText(str, f[i + 1] * s + tx, f[i + 2] * s + ty + px * 0.06);
        i += 7;
        break;
      }
      case 5: { // ring: cx cy r width colour
        flush();
        ctx.beginPath();
        ctx.lineWidth = Math.max(thinnest, f[i + 4] * s);
        ctx.strokeStyle = ink(f[i + 5]);
        ctx.arc(f[i + 1] * s + tx, f[i + 2] * s + ty, Math.max(0.5, f[i + 3] * s), 0, 6.283185307179586);
        ctx.stroke();
        i += 6;
        break;
      }
      case 6: { // tri: x1 y1 x2 y2 x3 y3 colour. Corners snap to pixels as a rect's do.
        flush();
        setFill(f[i + 7]);
        ctx.beginPath();
        ctx.moveTo(Math.round(f[i + 1] * s + tx), Math.round(f[i + 2] * s + ty));
        ctx.lineTo(Math.round(f[i + 3] * s + tx), Math.round(f[i + 4] * s + ty));
        ctx.lineTo(Math.round(f[i + 5] * s + tx), Math.round(f[i + 6] * s + ty));
        ctx.fill();
        i += 8;
        break;
      }
      default:
        flush();
        throw new Error(`unknown draw command ${f[i]} at ${i}`);
    }
  }
  flush();
}

export { css };
