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
 */
export function paint(ctx, f, text, s, tx, ty, thinnest = 1) {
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
      ctx.fillStyle = css(color);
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
          ctx.strokeStyle = css(color);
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
        ctx.strokeStyle = css(f[i + 5]);
        ctx.arc(f[i + 1] * s + tx, f[i + 2] * s + ty, Math.max(0.5, f[i + 3] * s), 0, 6.283185307179586);
        ctx.stroke();
        i += 6;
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
