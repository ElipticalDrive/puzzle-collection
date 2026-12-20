// The page: menus, routing, the camera, and input. It knows nothing about
// any particular puzzle; everything puzzle-specific comes from the engine.

import { loadEngine } from './engine.js';
import { paint, css, boardCss, shownColour, greyOf, coloursIn, setGreys, setColours } from './paint.js';
import { TileView } from './tiles.js';
import { Icons } from './icons.js';
import { HistoryList } from './history.js';
import { KEEP_DESC, aside, firstOf, getSave, keepPending, newestAt, putOver, putSave, putView, unfinished } from './saves.js';
import { initRecords } from './records.js';
import { initSync, latest, saved as sendSave, showVersions } from './sync.js';
import { initUpdate } from './update.js';
import { anchorOf, closeMore, enterFull, initScreen, leaveFull, placeMore, toggleFull } from './screen.js';

const $ = (id) => document.getElementById(id);
const canvas = $('board');
const ctx = canvas.getContext('2d', { alpha: false });

let engine = null;
/** Paints boards of tiles with small cells. */
let tileView = null;
let records = null;
let catalog = [];
/** The game on screen: { puzzle, params, seed }. */
let current = null;
/** The game last asked for; the New puzzle menu falls back on it while nothing is on screen. */
let wanted = null;

// Camera: CSS pixels per world unit, and the world point at the canvas origin.
// `fitted`: the player has not moved it since the board was fitted to the window.
const view = { scale: 32, ox: 0, oy: 0, fitScale: 32, fitted: true };
const MAX_SCALE = 200;

const store = {
  get(key) {
    try { return localStorage.getItem(key); } catch { return null; }
  },
  set(key, value) {
    try { localStorage.setItem(key, value); } catch { /* private mode: nothing is remembered */ }
  },
};

// ---------------------------------------------------------------- drawing

function isDark() {
  const forced = document.documentElement.dataset.theme;
  return forced ? forced === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches;
}

let frameQueued = false;
function requestRender() {
  if (!frameQueued) {
    frameQueued = true;
    requestAnimationFrame(() => {
      frameQueued = false;
      render();
    });
  }
}

/** The move being shown: { start, ms }, or { hold } to stand still at one t. Null at rest. */
let motion = null;
/** The engine's move count when last looked at. */
let seenEpoch = 0;

/** How far the move being shown is done, 0 to 1; asks for the next frame until it is. */
function motionNow() {
  if (!motion) return 1;
  if (motion.hold !== undefined) return motion.hold;
  const left = 1 - (performance.now() - motion.start) / motion.ms;
  if (left <= 0) {
    motion = null;
    return 1;
  }
  requestRender();
  return 1 - Math.min(1, left) ** 3;
}

/** If a move was applied since the last look, show it moving, unless that is switched off. */
function noticeMove() {
  const epoch = engine.epoch();
  if (epoch === seenEpoch) return;
  seenEpoch = epoch;
  const ms = animationsOn(current.puzzle) ? engine.animMs() : 0;
  motion = ms > 0 ? { start: performance.now(), ms } : null;
}

const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
/** The player's choices made on this page, for when the browser remembers nothing. */
const animChoice = new Map();

function animationsOn({ id }) {
  const choice = animChoice.get(id) ?? store.get(`efpc.anim.${id}`);
  return choice ? choice === 'on' : !reducedMotion.matches;
}

function setAnimations({ id }, on) {
  animChoice.set(id, on ? 'on' : 'off');
  store.set(`efpc.anim.${id}`, on ? 'on' : 'off');
  if (!on) motion = null;
  requestRender();
}

// Puzzles drop detail by the pixels per cell. With "full detail" on, a view smaller than that is
// drawn by the engine as at `scale` and painted at its real size: the true board made small.
// `budget` and `shotBudget` are the most cells (world units squared) drawn so, per frame and per
// screenshot, unless the board is one of tiles (web/tiles.js), of which any number is quick to
// paint; `scale` passes every threshold, up to the pencil marks of a 25-wide Sudoku.
const DETAIL = { scale: 48, budget: 100000, shotBudget: 1e6 };
/** `?detail=on` or `off` forces the setting without remembering it. */
let detailChoice = new URLSearchParams(location.search).get('detail') || null;
/** The view shows more cells than full detail is drawn for. */
let tooMany = false;

function fullDetail() {
  return (detailChoice ?? store.get('efpc.detail')) !== 'off';
}

function setFullDetail(on) {
  detailChoice = on ? 'on' : 'off';
  store.set('efpc.detail', detailChoice);
  requestRender();
}

/** `?relief=on` or `off` forces the setting without remembering it. */
let reliefChoice = new URLSearchParams(location.search).get('relief') || null;

/** Whether a board that is the top of a rounded body shows it, by a net and shading. A matter of the view: in no save, address or record. */
function reliefOn() {
  return (reliefChoice ?? store.get('efpc.relief')) !== 'off';
}

function setRelief(on) {
  reliefChoice = on ? 'on' : 'off';
  store.set('efpc.relief', reliefChoice);
  engine.setRelief(on);
  requestRender();
}

/** `?solid=on` or `off` forces the setting without remembering it. */
let solidChoice = new URLSearchParams(location.search).get('solid') || null;
/**
 * A board that is the top of a body, shown as that solid: whether this one is (`on`), how it is turned (radians,
 * as `Turn` in crates/core/src/solid.rs), and whether it moves (`coarse`: painted in fewer pixels until it rests).
 * Like the relief a matter of the view. The camera is the flat board's: upright both are in the same place.
 */
const solid = { on: false, yaw: 0, pitch: 0, coarse: false, timer: 0, picture: null };
/**
 * The most pixels a frame has while the solid moves, and at rest, where up to two for each of the
 * screen's, both ways, make edges smooth; and how far it turns for a CSS pixel.
 */
const SOLID = { moving: 360000, resting: 6e6, rest: 120, turn: 0.008 };

function solidWanted() {
  return (solidChoice ?? store.get('efpc.solid')) === 'on';
}

/** Show the current board as a solid, upright, or flat again. */
function showSolid(on) {
  engine.hover();
  solid.on = on && engine.solid()?.can === true;
  solid.yaw = solid.pitch = 0;
  engine.showSolid(solid.on);
  engine.turnSolid(0, 0);
  canvas.classList.toggle('solid', solid.on);
  requestRender();
}

function turnTo(yaw, pitch) {
  dropMistake();
  [solid.yaw, solid.pitch] = [yaw, pitch];
  engine.turnSolid(yaw, pitch);
  solidMoves();
  requestRender();
}

/** The pointer went so many CSS pixels: what is in front goes with it. */
function turnBy(dx, dy) {
  const side = Math.cos(solid.pitch) < 0 ? -1 : 1;
  turnTo(solid.yaw + side * dx * SOLID.turn, solid.pitch + dy * SOLID.turn);
}

/** The solid is turned, moved or zoomed: it is painted in fewer pixels until that is over. */
function solidMoves() {
  if (!solid.on) return;
  solid.coarse = true;
  clearTimeout(solid.timer);
  solid.timer = setTimeout(() => {
    solid.coarse = false;
    requestRender();
  }, SOLID.rest);
}

function paintSolid(s, dark) {
  const pixels = canvas.width * canvas.height;
  const fine = solid.coarse ? Math.min(1, Math.sqrt(SOLID.moving / pixels)) : 4 * pixels <= SOLID.resting ? 2 : 1;
  const w = Math.ceil(canvas.width * fine);
  const h = Math.ceil(canvas.height * fine);
  const shades = engine.palette().map(shownColour);
  const data = new ImageData(engine.paintSolid(-view.ox * s * fine, -view.oy * s * fine, s * fine, w, h, dark, motionNow(), shades), w, h);
  if (fine === 1) {
    ctx.putImageData(data, 0, 0);
  } else {
    solid.picture ??= document.createElement('canvas').getContext('2d', { alpha: false });
    const { canvas: picture } = solid.picture;
    if (picture.width !== w || picture.height !== h) [picture.width, picture.height] = [w, h];
    solid.picture.putImageData(data, 0, 0);
    ctx.drawImage(picture, 0, 0, w / fine, h / fine);
  }
  const { cmds, text } = engine.drawOverSolid(s, dark);
  paint(ctx, cmds, text, s, -view.ox * s, -view.oy * s);
}

/** The scale to ask the engine for, showing the world rectangle up to (x1, y1) at `s`. */
function engineScale(s, x1, y1) {
  const [w, h] = engine.size();
  // A game without edges zooms out without end: once its board is smaller than a closed one can
  // get (half the view), lines and points keep their size on screen.
  if (engine.extent() && s * Math.max(w, h) < Math.min(canvas.width, canvas.height) / 2) {
    noteTooMany(false);
    return s;
  }
  const cells = Math.max(0, Math.min(w, x1) - Math.max(0, view.ox)) * Math.max(0, Math.min(h, y1) - Math.max(0, view.oy));
  const wanted = s < DETAIL.scale && fullDetail();
  // The note can wrap the status line and so shrink the view: the margin keeps it from flickering.
  const over = wanted && cells > DETAIL.budget * (tooMany ? 0.9 : 1);
  noteTooMany(over);
  return wanted && !over ? DETAIL.scale : s;
}

function noteTooMany(over) {
  if (over === tooMany) return;
  tooMany = over;
  showGameStatus();
}

/** Whether the board is painted from pictures of its tiles at `s` device pixels a cell. */
function asTiles(s) {
  return fullDetail() && tileView.suits(s);
}

/** Draw what goes over the tiles, world (0, 0) at the device pixel (x, y) of `c`; `shown`: screen pixels a cell. */
function paintOver(c, s, x, y, dark, t = 1, shown = s) {
  const { cmds, text } = engine.drawOver(-x / s, -y / s, (c.canvas.width - x) / s, (c.canvas.height - y) / s,
    DETAIL.scale, dark, t, shown);
  paint(c, cmds, text, s, x, y);
}

function render() {
  if (!engine) return;
  const dark = isDark();
  const dpr = window.devicePixelRatio || 1;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  const s = view.scale * dpr;
  if (current && asTiles(s)) {
    noteTooMany(false);
    // On whole pixels, so that panning moves the picture and does not redraw it a little different.
    const x = Math.round(-view.ox * s);
    const y = Math.round(-view.oy * s);
    const t = motionNow();
    tileView.paint(ctx, s, x, y, dark, t);
    paintOver(ctx, s, x, y, dark, t, view.scale);
    drawMistake(s);
    saveSoon();
    return;
  }
  ctx.fillStyle = css(engine.background(dark));
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  if (!current) return;
  if (solid.on) {
    noteTooMany(false);
    paintSolid(s, dark);
    drawMistake(s);
    saveSoon();
    return;
  }
  const x1 = view.ox + canvas.width / s;
  const y1 = view.oy + canvas.height / s;
  const { cmds, text } = engine.draw(view.ox, view.oy, x1, y1, engineScale(s, x1, y1), dark, motionNow(), view.scale);
  paint(ctx, cmds, text, s, -view.ox * s, -view.oy * s);
  drawMistake(s);
  saveSoon();
}

/** What there is to show, as [x0, y0, x1, y1]: the board, or all of a game without edges. */
function shownRect() {
  const extent = engine.extent();
  if (extent) return extent;
  const [w, h] = engine.size();
  return [0, 0, w, h];
}

/** The furthest out the view zooms: half the fitted size; further where there are no edges. */
function minScale() {
  if (!engine.extent()) return view.fitScale * 0.5;
  const [x0, y0, x1, y1] = shownRect();
  const fitting = Math.min(canvas.clientWidth / (x1 - x0), canvas.clientHeight / (y1 - y0));
  return Math.min(view.fitScale, fitting) * 0.25;
}

function fit() {
  if (!current) return;
  dropMistake();
  // The bars above may just have changed height: measure the stage as it is now.
  resize();
  fitView();
  requestRender();
}

/** The button: a solid is turned back as well. */
function fitUpright() {
  if (solid.on) turnTo(0, 0);
  fit();
}

/** Point the camera at the whole board, for the canvas as it is. */
function fitView() {
  const [x0, y0, x1, y1] = shownRect();
  const cw = canvas.clientWidth;
  const ch = canvas.clientHeight;
  const margin = Math.min(24, cw * 0.04);
  const scale = Math.max(1e-4, Math.min((cw - 2 * margin) / (x1 - x0), (ch - 2 * margin) / (y1 - y0)));
  view.fitScale = scale;
  view.scale = Math.min(scale, 72);
  view.ox = (x0 + x1) / 2 - cw / (2 * view.scale);
  view.oy = (y0 + y1) / 2 - ch / (2 * view.scale);
  view.fitted = true;
}

function zoomAt(clientX, clientY, factor) {
  dropMistake();
  solidMoves();
  const rect = canvas.getBoundingClientRect();
  const px = clientX - rect.left;
  const py = clientY - rect.top;
  const wx = view.ox + px / view.scale;
  const wy = view.oy + py / view.scale;
  view.scale = Math.min(MAX_SCALE, Math.max(minScale(), view.scale * factor));
  view.ox = wx - px / view.scale;
  view.oy = wy - py / view.scale;
  view.fitted = false;
  requestRender();
}

function zoomCentre(factor) {
  const rect = canvas.getBoundingClientRect();
  zoomAt(rect.left + rect.width / 2, rect.top + rect.height / 2, factor);
}

/** Move the view by a fifth of itself; its centre stays on a board with edges. */
function panStep(dx, dy) {
  dropMistake();
  solidMoves();
  const [w, h] = engine.size();
  const vw = canvas.clientWidth / view.scale;
  const vh = canvas.clientHeight / view.scale;
  const free = engine.extent() !== null;
  const step = (from, by, span, size) => {
    const centre = from + span / 2 + by * span / 5;
    return (free ? centre : Math.min(size, Math.max(0, centre))) - span / 2;
  };
  if (dx) view.ox = step(view.ox, dx, vw, w);
  if (dy) view.oy = step(view.oy, dy, vh, h);
  view.fitted = false;
  requestRender();
}

/** The view on its way to the keyboard cursor or a mistake: { from, to, at, scale, game, start }, or null. */
let following = null;
const FOLLOW_MS = 120;

/** The part of the canvas nothing of the page lies over, as [left, top, right, bottom] in its CSS pixels. */
function uncovered() {
  const rect = canvas.getBoundingClientRect();
  let free = [0, 0, canvas.clientWidth, canvas.clientHeight];
  for (const id of ['how-text', 'tree-menu', 'colour-menu']) {
    // The text of a closed "How to play" has a place too, though nobody sees it.
    if (!$(id).getClientRects().length || (id === 'how-text' && !$('how').open)) continue;
    const over = $(id).getBoundingClientRect();
    const [l, t, r, b] = free;
    const [ol, ot, or, ob] = [over.left - rect.left, over.top - rect.top, over.right - rect.left, over.bottom - rect.top];
    if (ol >= r || or <= l || ot >= b || ob <= t) continue;
    // The largest of what is left beside it.
    const area = ([x0, y0, x1, y1]) => Math.max(0, x1 - x0) * Math.max(0, y1 - y0);
    const best = [[l, t, ol, b], [or, t, r, b], [l, t, r, ot], [l, ob, r, b]].reduce((p, q) => (area(q) > area(p) ? q : p));
    if (area(best) > 0) free = best;
  }
  return free;
}

/**
 * Move the view, not its scale, by as little as brings [x0, y0, x1, y1] into sight with half a cell
 * around it. Beyond the board no more is asked for than a fitted view shows, so that one never moves.
 */
function followCursor([x0, y0, x1, y1]) {
  const s = view.scale;
  const [left, top, right, bottom] = uncovered();
  const [bx0, by0, bx1, by1] = shownRect();
  const margin = Math.min(48, s / 2) / s;
  const edge = Math.min(24, canvas.clientWidth * 0.04) / s;
  const slack = 0.5 / s;
  const along = (from, a, b, lo, hi, start, end) => {
    const p = Math.max(a - margin, Math.min(a, lo - edge));
    const q = Math.min(b + margin, Math.max(b, hi + edge));
    if (q - p > (end - start) / s + slack) return (a + b) / 2 - (start + end) / 2 / s;
    if (p < from + start / s - slack) return p - start / s;
    if (q > from + end / s + slack) return q - end / s;
    return from;
  };
  // Where the view is bound for, if it is still on its way.
  const [ox, oy] = following && following.game === current && following.scale === s ? following.to : [view.ox, view.oy];
  const to = [along(ox, x0, x1, bx0, bx1, left, right), along(oy, y0, y1, by0, by1, top, bottom)];
  if (Math.abs(to[0] - ox) <= slack && Math.abs(to[1] - oy) <= slack) return;
  dropMistake();
  glide(to);
}

/** Move the view, at its scale, so that the world point `to` comes to the canvas' corner. */
function glide(to) {
  const s = view.scale;
  view.fitted = false;
  if (!animationsOn(current.puzzle)) {
    following = null;
    [view.ox, view.oy] = to;
    requestRender();
    return;
  }
  const run = { from: [view.ox, view.oy], to, at: [view.ox, view.oy], scale: s, game: current, start: performance.now() };
  following = run;
  const step = () => {
    // Whatever else has moved the view since has the say.
    if (following !== run) return;
    if (current !== run.game || view.scale !== run.scale || view.ox !== run.at[0] || view.oy !== run.at[1]) {
      following = null;
      return;
    }
    const left = 1 - Math.min(1, (performance.now() - run.start) / FOLLOW_MS);
    run.at = run.to.map((end, i) => end - (end - run.from[i]) * left ** 2);
    [view.ox, view.oy] = run.at;
    requestRender();
    if (left > 0) requestAnimationFrame(step);
    else following = null;
  };
  requestAnimationFrame(step);
}

// --------------------------------------------------------------- mistakes

/** The mistake framed on the board: { window, y, x, rect, frame, game, epoch }, or null. `frame` is what the ring goes round. */
let mistake = null;
/** The last one the button went to, to go on from: { window, y, x, game }, or null. */
let lastMistake = null;
/** A large board is gone through for so many milliseconds at a time. */
const LOOK_MS = 6;
/** The search under way; one that is not the latest stops. */
let looking = null;

/** The player moves the view: the frame has done its work. */
function dropMistake() {
  if (!mistake) return;
  mistake = null;
  requestRender();
}

/** A word under the Mistake button (or under "more", where it is in there) for a moment. */
function sayMistake(text) {
  const note = $('mistake-note');
  clearTimeout(sayMistake.timer);
  note.textContent = text;
  note.hidden = !text;
  if (!text) return;
  const at = anchorOf($('mistake'));
  note.style.top = `${at.bottom + 4}px`;
  note.style.left = `${Math.max(8, Math.min(at.left, innerWidth - note.offsetWidth - 8))}px`;
  sayMistake.timer = setTimeout(() => sayMistake(''), 2000);
}

/** Go to the next mistake the board marks, from the last one on and round to the first. */
function nextMistake() {
  const game = current;
  if (!game?.puzzle.marksMistakes) return false;
  // A press while a board is still being searched asks for no more.
  if (looking?.game === game) return true;
  const run = { game };
  looking = run;
  let from = lastMistake?.game === game ? lastMistake : {};
  let wrapped = from.game === undefined;
  const slice = () => {
    if (looking !== run) return;
    if (current !== game) {
      looking = null;
      return;
    }
    const until = performance.now() + LOOK_MS;
    do {
      const found = engine.mistake(from);
      if (found.state === 1) {
        looking = null;
        sayMistake('');
        goToMistake(found);
        return;
      }
      if (found.state === 2) {
        from = { window: found.window };
      } else if (wrapped) {
        looking = null;
        dropMistake();
        lastMistake = null;
        sayMistake('No mistake marked');
        return;
      } else {
        from = {};
        wrapped = true;
      }
    } while (performance.now() < until);
    setTimeout(slice);
  };
  slice();
  return true;
}

/** Bring a mistake to the middle of what is seen of the canvas, at the scale as it is, and frame it. On a solid it is on top. */
function goToMistake(found) {
  if (solid.on) turnTo(0, 0);
  const s = view.scale;
  const [left, top, right, bottom] = uncovered();
  const [x0, y0, x1, y1] = found.rect;
  // Of one larger than the view, where it begins.
  const fits = (x1 - x0) * s < right - left && (y1 - y0) * s < bottom - top;
  const frame = fits ? found.rect : [found.x, found.y, found.x + 1, found.y + 1];
  mistake = { ...found, frame, whole: fits, game: current, epoch: engine.epoch() };
  lastMistake = mistake;
  glide([(frame[0] + frame[2]) / 2 - (left + right) / 2 / s, (frame[1] + frame[3]) / 2 - (top + bottom) / 2 / s]);
  requestRender();
}

/** After a move: the frame stays while its mistake is marked. */
function checkMistake() {
  if (!mistake) return;
  if (mistake.game !== current) {
    mistake = null;
    return;
  }
  const epoch = engine.epoch();
  if (epoch === mistake.epoch) return;
  const now = engine.stillMistake(mistake);
  mistake = now.state ? { ...mistake, ...now, frame: mistake.whole ? now.rect : mistake.frame, epoch } : null;
}

/** The frame: accent between two lines of the paper, to show on any fill, and never less than 14 pixels across. */
function drawMistake(s) {
  if (!mistake || mistake.game !== current) return;
  const dpr = window.devicePixelRatio || 1;
  const style = getComputedStyle(document.documentElement);
  const [x0, y0, x1, y1] = mistake.frame;
  const side = (a, b) => Math.max((b - a) * s + 10 * dpr, 20 * dpr);
  const [w, h] = [side(x0, x1), side(y0, y1)];
  const middle = [(x0 + x1) / 2, (y0 + y1) / 2];
  const [mx, my] = solid.on ? engine.solidPlace(...middle) : middle;
  const x = (mx - view.ox) * s - w / 2;
  const y = (my - view.oy) * s - h / 2;
  for (const [width, name] of [[8, '--panel'], [4, '--accent']]) {
    ctx.strokeStyle = style.getPropertyValue(name).trim();
    ctx.lineWidth = width * dpr;
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, 5 * dpr);
    ctx.stroke();
  }
}

/** The camera in terms that hold for another window: its centre and scale, or null for "fitted". */
function cameraNow() {
  if (view.fitted) return null;
  return {
    x: view.ox + canvas.clientWidth / (2 * view.scale),
    y: view.oy + canvas.clientHeight / (2 * view.scale),
    scale: view.scale,
  };
}

/** Fit the board, then look where `camera` did, if it says. */
function look(camera) {
  fit();
  if (!camera) return;
  view.scale = Math.min(MAX_SCALE, Math.max(minScale(), camera.scale));
  view.ox = camera.x - canvas.clientWidth / (2 * view.scale);
  view.oy = camera.y - canvas.clientHeight / (2 * view.scale);
  view.fitted = false;
}

function wholeBoardVisible() {
  const [x0, y0, x1, y1] = shownRect();
  return view.ox <= x0 && view.oy <= y0
    && view.ox + canvas.clientWidth / view.scale >= x1 && view.oy + canvas.clientHeight / view.scale >= y1;
}

function resize() {
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(canvas.clientWidth * dpr));
  const h = Math.max(1, Math.round(canvas.clientHeight * dpr));
  if (canvas.width === w && canvas.height === h) return;
  // A view the player has moved keeps its centre and scale; a fitted one is fitted again.
  const cx = view.ox + canvas.width / dpr / (2 * view.scale);
  const cy = view.oy + canvas.height / dpr / (2 * view.scale);
  canvas.width = w;
  canvas.height = h;
  // The pixel ratio may have changed with the zoom of the browser.
  if (iconsBegun) icons.make(isDark());
  view.ox = cx - canvas.clientWidth / (2 * view.scale);
  view.oy = cy - canvas.clientHeight / (2 * view.scale);
  if (current && view.fitted) {
    fitView();
  } else if (current) {
    const [x0, y0, x1, y1] = shownRect();
    view.fitScale = Math.max(1e-4, Math.min(canvas.clientWidth / (x1 - x0), canvas.clientHeight / (y1 - y0)));
  }
  render();
}

// ------------------------------------------------------------- screenshot

const SHOT = { scale: 48, side: 8192, area: 32e6, pad: 24, minWidth: 360, tile: 1024 };

/** Split `text` at spaces so that each line fits `width` in the context's font. */
function wrapText(c, text, width) {
  const lines = [''];
  for (const word of text.split(' ')) {
    const last = lines[lines.length - 1];
    const longer = last ? `${last} ${word}` : word;
    if (!last || c.measureText(longer).width <= width) lines[lines.length - 1] = longer;
    else lines.push(word);
  }
  return lines;
}

/** The whole board with a caption, on a canvas of its own: { canvas, scale }. */
function renderWholeBoard() {
  const dark = isDark();
  const [left, upper, right, lower] = shownRect();
  const w = right - left;
  const h = lower - upper;
  const style = getComputedStyle(document.documentElement);
  const colour = (name) => style.getPropertyValue(name).trim();
  const family = getComputedStyle(document.body).fontFamily;
  const settings = describe(current).map(({ label, value }) => `${label} ${value}`.trim()).join(' · ');

  const out = document.createElement('canvas');
  const c = out.getContext('2d', { alpha: false });
  const layOut = (scale) => {
    const bw = Math.ceil(w * scale);
    const bh = Math.ceil(h * scale);
    const width = Math.max(bw + 2 * SHOT.pad, SHOT.minWidth);
    const px = Math.round(Math.min(56, Math.max(15, width / 70)));
    const rows = [];
    let y = px;
    const add = (text, size, weight, ink) => {
      const font = `${weight} ${size}px ${family}`;
      c.font = font;
      for (const line of wrapText(c, text, width - 2 * SHOT.pad)) {
        rows.push({ line, font, ink, y: y + size * 0.65 });
        y += Math.round(size * 1.35);
      }
    };
    add(current.puzzle.name, Math.round(px * 1.4), 650, '--ink');
    add(settings, px, 500, '--ink');
    add(`Seed ${current.seed}`, px, 400, '--ink-soft');
    const top = y + Math.round(px * 0.8);
    return { scale, bw, width, height: top + bh + 2 * SHOT.pad, top, rows };
  };

  // As large as allowed. The caption and margins do not shrink with the board, hence the loop.
  let plan = layOut(SHOT.scale);
  for (;;) {
    const { width, height } = plan;
    const k = Math.min(1, SHOT.side / width, SHOT.side / height, Math.sqrt(SHOT.area / (width * height)));
    if (k === 1) break;
    plan = layOut(plan.scale * k * 0.9995);
  }

  const { scale, width, height, top, rows } = plan;
  out.width = width;
  out.height = height;
  c.fillStyle = css(engine.background(dark));
  c.fillRect(0, 0, width, height);
  const ox = Math.round((width - plan.bw) / 2 - left * scale);
  const oy = Math.round(top + SHOT.pad - upper * scale);

  // A huge board is drawn in tiles, which bounds the engine's command buffer. Each tile sees a
  // little more than it shows, for what reaches over from outside it.
  const small = asTiles(scale);
  const full = small || (fullDetail() && w * h <= DETAIL.shotBudget);
  const drawScale = full ? Math.max(scale, DETAIL.scale) : scale;
  const tiled = w * h > (full ? DETAIL.budget : 400000);
  const tw = tiled ? SHOT.tile : width;
  const th = tiled ? SHOT.tile : height;
  const extra = tiled ? Math.max(2, 4 / scale) : 0;
  for (let y = top; small && y < height; y += SHOT.tile) {
    tileView.paint(c, scale, ox, oy, dark, 1, y, Math.min(SHOT.tile, height - y));
  }
  if (small) paintOver(c, scale, ox, oy, dark);
  for (let y = top; !small && y < height; y += th) {
    for (let x = 0; x < width; x += tw) {
      const x1 = Math.min(width, x + tw);
      const y1 = Math.min(height, y + th);
      c.save();
      c.beginPath();
      c.rect(x, y, x1 - x, y1 - y);
      c.clip();
      const { cmds, text } = engine.draw((x - ox) / scale - extra, (y - oy) / scale - extra,
        (x1 - ox) / scale + extra, (y1 - oy) / scale + extra, drawScale, dark, 1, scale);
      paint(c, cmds, text, scale, ox, oy);
      c.restore();
    }
  }

  c.fillStyle = colour('--panel');
  c.fillRect(0, 0, width, top);
  c.fillStyle = colour('--line');
  c.fillRect(0, top - 1, width, 1);
  c.textAlign = 'left';
  c.textBaseline = 'middle';
  for (const { line, font, ink, y } of rows) {
    c.font = font;
    c.fillStyle = colour(ink);
    c.fillText(line, SHOT.pad, y);
  }
  return { canvas: out, reduced: drawScale < 8 };
}

async function saveScreenshot() {
  if (!current) return;
  const { puzzle, params, seed } = current;
  const [w, h] = engine.size();
  let picture = null;
  try {
    picture = renderWholeBoard();
    const blob = await new Promise((resolve) => picture.canvas.toBlob(resolve, 'image/png'));
    if (!blob) throw new Error('the browser could not make the picture');
    const link = document.createElement('a');
    link.href = URL.createObjectURL(blob);
    link.download = `${puzzle.id}-${params}-${seed}`.replace(/[\\/:*?"<>|\x00-\x1f]/g, '_').slice(0, 200) + '.png';
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 30000);
    if (picture.reduced) {
      showStatus(`Screenshot at reduced detail: the board is ${Math.round(w)}×${Math.round(h)}`);
    }
  } catch (err) {
    showStatus(`Could not make the screenshot: ${err.message}`, 'error');
  } finally {
    // Give the pixels back now rather than at the next collection.
    if (picture) picture.canvas.width = picture.canvas.height = 0;
  }
}

// ------------------------------------------------------------- generation

let worker = null;
let jobCounter = 0;
/** The generation in flight: { job, resolve, reject }. */
let pending = null;

class Cancelled extends Error {}

const query = new URLSearchParams(location.search);

// `?noworker` generates on the page's own thread instead: the fallback for
// browsers without module workers, and what scripts/shot.py uses.
const useWorker = !query.has('noworker');

function spawnWorker() {
  worker = null;
  if (!useWorker) return;
  try {
    worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
  } catch {
    return;
  }
  worker.onmessage = (event) => {
    const { job, desc, error } = event.data;
    if (!pending || pending.job !== job) return;
    const { resolve, reject } = pending;
    pending = null;
    if (error) {
      // The worker's engine may be broken after an error; start clean.
      worker.terminate();
      spawnWorker();
      reject(new Error(error));
    } else {
      resolve(desc);
    }
  };
  worker.onerror = (event) => {
    if (!pending) return;
    const { reject } = pending;
    pending = null;
    worker.terminate();
    spawnWorker();
    reject(new Error(event.message || 'the generator failed to start'));
  };
}

function cancelGeneration() {
  if (!pending) return;
  const { reject } = pending;
  pending = null;
  worker.terminate();
  spawnWorker();
  reject(new Cancelled());
}

function generate(id, params, seed) {
  cancelGeneration();
  if (!worker) {
    return new Promise((resolve) => resolve(engine.generate(id, params, seed)));
  }
  return new Promise((resolve, reject) => {
    pending = { job: ++jobCounter, resolve, reject };
    worker.postMessage({ job: pending.job, id, params, seed });
  });
}

function randomSeed() {
  const bytes = crypto.getRandomValues(new Uint8Array(6));
  return Array.from(bytes, (b) => (b % 36).toString(36)).join('');
}

// ------------------------------------------------------------------ games

function hashFor(game) {
  // `made`: parameters over a cap that the board was generated from, where `params` shows the capped ones.
  const made = game.made ? `/${game.made}` : '';
  return `#${game.puzzle.id}/${game.params}/${encodeURIComponent(game.seed)}${made}`;
}

function parseHash(hash = location.hash) {
  const [id, params, seed, made] = hash.replace(/^#/, '').split('/');
  const plain = (part) => {
    try { return part ? decodeURIComponent(part) : null; } catch { return part; }
  };
  return { id: id || null, params: plain(params), seed: plain(seed), made: plain(made) };
}

/** The address names the game on screen, also after a failed or cancelled attempt at another. */
function syncAddress() {
  if (current) history.replaceState(null, '', hashFor(current));
}

/** Give up the generation in flight and keep the game on screen. */
function abandon() {
  starts += 1;
  cancelGeneration();
  $('busy').hidden = true;
  syncAddress();
}

/** Counts the games asked for: one still looking for its save gives way to a later one. */
let starts = 0;

/**
 * Show a game: the saved one of its kind if that is what is asked for (no seed, or the same puzzle),
 * unless `fresh`; else a new one. Missing params fall back to the last used, or on a first visit to the
 * first preset; missing seed to a random one.
 * `made` is an address's fourth part (see `hashFor`); it counts only if it is shown as `params` are.
 * Returns null when the game is on screen, otherwise the error.
 */
async function start(id, params, seed, fresh = false, made = null) {
  const turn = ++starts;
  cancelGeneration();
  const puzzle = catalog.find((p) => p.id === id) || catalog[0];
  const asked = params ?? store.get(`efpc.params.${puzzle.id}`);
  let canonical;
  try {
    canonical = asked === null ? firstParams(puzzle) : engine.normalize(puzzle.id, asked);
  } catch {
    canonical = firstParams(puzzle);
  }
  const game = { puzzle, params: canonical, seed: seed || randomSeed() };
  try {
    if (made && seed && made !== canonical && engine.normalize(puzzle.id, made) === canonical) game.made = made;
  } catch { /* not parameters: the address's other parts stand */ }

  if (!fresh) {
    saveNow();
    const record = await latest(puzzle.id);
    if (turn !== starts) return new Cancelled();
    const info = record && infoOf(record);
    if (info && (params === null ? !seed : info.params === canonical && info.seed === seed && madeAs(info, game.made))) {
      const saved = gameOf(puzzle, info);
      const failure = await show(saved, record);
      if (!failure || failure instanceof Cancelled) return failure;
      // The save is of no use: the same puzzle from its beginning if it was named, else a new one.
    }
  }
  const failure = await show(game, null);
  if (failure && !(failure instanceof Cancelled)) {
    $('busy').hidden = true;
    syncAddress();
    showStatus(`Could not create this puzzle: ${failure.message}`, 'error');
  }
  return failure;
}

/** The game a save is of. */
function gameOf(puzzle, { params, seed, made }) {
  return { puzzle, params, seed, made: made === params ? undefined : made };
}

/** Whether a save's board is from `made`, if an address names it. A save may have added defaults to it. */
function madeAs(info, made) {
  const saved = valuesOf(info.made);
  return !made || Object.entries(valuesOf(made)).every(([key, value]) => saved[key] === value);
}

/** What a record's save is of, or null if the save is bad. */
function infoOf(record) {
  try {
    const info = engine.saveInfo(record.save);
    return info.id === record.id ? info : null;
  } catch {
    return null;
  }
}

/** Put a game on screen, resumed from `record` if there is one. Returns the error if that fails. */
async function show(game, record) {
  const { puzzle } = game;
  const turn = starts;
  wanted = game;

  const busyTimer = setTimeout(() => { $('busy').hidden = false; }, 150);
  let desc;
  try {
    // A save's board is made from its own parameters, which may be over a cap shown lower.
    desc = record?.desc ?? await generate(puzzle.id, record ? engine.saveInfo(record.save).made : game.made ?? game.params, game.seed);
    // The game on screen could be played until now.
    saveNow();
    if (record) engine.resume(record.save, desc);
    else engine.load(puzzle.id, game.made ?? game.params, game.seed, desc);
    tileView.reset();
  } catch (err) {
    if (record && err instanceof WebAssembly.RuntimeError) {
      // The save broke the engine: take a new one. The game that was on screen is saved.
      current = null;
      engine = await loadEngine();
      tileView = new TileView(engine);
      if (turn !== starts) return new Cancelled();
    }
    return err;
  } finally {
    clearTimeout(busyTimer);
  }
  $('busy').hidden = true;

  // What the board really has, where its generator did not keep to what was asked; only the chips show it.
  game.actual = engine.actual(puzzle.id, game.params, desc);
  current = game;
  current.desc = desc.length <= KEEP_DESC ? desc : undefined;
  // What is saved of this game: how long its journal was then, when that was and the first time, and the camera.
  // `mine`: the times of the saves this board comes from or wrote itself.
  current.saved = { journal: engine.journalLen(), at: record?.at ?? null, first: record ? firstOf(record) : null, view: JSON.stringify(record?.view ?? null), mine: new Set(record ? [record.at] : []) };
  motion = null;
  seenEpoch = engine.epoch();
  store.set(`efpc.params.${puzzle.id}`, game.params);
  store.set('efpc.last', hashFor(game));
  syncAddress();
  showPuzzle();
  showVersions(puzzle.id);
  look(record?.view);
  refresh();
  return null;
}

// --------------------------------------------------------------- progress

/**
 * How long after a move it is saved, then as soon as the page is idle, within as long again: a long
 * journal takes some 50 ms to write (docs/architecture.md). Moves made meanwhile go with it.
 */
const SAVE_DELAY = 1000;
const whenIdle = window.requestIdleCallback
  ? (run) => requestIdleCallback(run, { timeout: SAVE_DELAY })
  : (run) => run();
let saveTimer = 0;

/**
 * Save the game on screen if there is something new to save. A game takes the place of the saved one
 * of its kind with its first move: looking at a new puzzle or following a link loses nothing.
 * Resolves when the browser has it.
 */
function saveNow() {
  clearTimeout(saveTimer);
  saveTimer = 0;
  if (!current) return Promise.resolve();
  const { puzzle, saved, desc } = current;
  const journal = engine.journalLen();
  const camera = cameraNow();
  const seen = JSON.stringify(camera);
  if (journal !== saved.journal && (saved.at !== null || engine.epoch() !== 0)) {
    // Asked of the engine at once: the next game may be about to take its place.
    // Later than the save it goes on from, also where that came from a device whose clock is ahead.
    const at = Math.max(Date.now(), (saved.at ?? 0) + 1);
    const solved = engine.flags().solved;
    const first = saved.first ?? at;
    const record = { id: puzzle.id, save: engine.save(), at, first, over: saved.at ?? 0, view: camera };
    if (desc) record.desc = desc;
    if (!solved) record.open = 1;
    const { mine } = saved;
    const game = current;
    mine.add(at);
    current.saved = { journal, at, first, view: seen, mine };
    // Has another tab saved this kind since? A game not saved yet takes the place of another one without a
    // word, as it always did, but not of another tab's moves in the same game.
    const newest = newestAt(puzzle.id);
    const forked = (theirs) => !mine.has(theirs.at) && (saved.at !== null || isGame(infoOf(theirs), game));
    const put = newest === null || mine.has(newest) ? putSave(record).then((kept) => ({ kept })) : putOver(record, forked);
    return put.then(({ kept, forked }) => {
      if (!kept) return;
      markUnfinished(puzzle.id, !solved);
      sendSave(record, saved.at === null && !forked);
      if (forked) showVersions(puzzle.id);
    });
  }
  if (saved.at !== null && seen !== saved.view) {
    saved.view = seen;
    return putView(puzzle.id, saved.at, camera);
  }
  return Promise.resolve();
}

/** After anything changed on screen: a move, or the camera of a game that is saved. */
function saveSoon() {
  if (saveTimer || !current) return;
  const { saved } = current;
  if (engine.journalLen() !== saved.journal || (saved.at !== null && JSON.stringify(cameraNow()) !== saved.view)) {
    saveTimer = setTimeout(() => whenIdle(saveNow), SAVE_DELAY);
  }
}

/** The page is out of sight, perhaps for good. */
function saveLeaving() {
  saveNow();
  keepPending();
}

const isGame = (info, game) =>
  info?.params === game.params && info.seed === game.seed && madeAs(info, game.made ?? game.params);

/** A word in the status line, until the board is touched. */
let tabNote = null;
let taking = false;

/**
 * Looked at again: if another tab has saved this kind since, show its game instead of the old one. With
 * moves here that are not saved yet, saving them keeps both (`putOver`).
 */
async function takeNewer() {
  const game = current;
  if (taking || !game || wanted !== game || held || document.visibilityState === 'hidden') return;
  const { puzzle, saved } = game;
  const newest = newestAt(puzzle.id);
  if (newest === null || saved.mine.has(newest)) return;
  const journal = engine.journalLen();
  if (journal !== saved.journal && (saved.at !== null || engine.epoch() !== 0)) {
    saveNow();
    return;
  }
  taking = true;
  try {
    const record = await getSave(puzzle.id);
    if (current !== game || wanted !== game || engine.journalLen() !== journal) return;
    const info = record && !saved.mine.has(record.at) && infoOf(record);
    if (!info) return;
    const same = isGame(info, game);
    // A new puzzle that was asked for stays; another tab's moves in this one are shown.
    if (saved.at === null && !same) return;
    // The other tab went on to another game: this one is kept.
    if (!same && !engine.flags().solved) {
      const ours = { id: puzzle.id, save: engine.save(), at: saved.at, first: saved.first, view: cameraNow(), open: 1 };
      if (game.desc) ours.desc = game.desc;
      if (!await putSave(aside(ours, 'tab'))) return;
    }
    const next = gameOf(puzzle, info);
    if (await show(next, same ? { ...record, view: cameraNow() } : record)) return;
    markUnfinished(puzzle.id, !info.solved);
    tabNote = { game: next, journal: engine.journalLen(), text: 'Updated: this puzzle was played in another tab' };
    showGameStatus();
  } finally {
    taking = false;
  }
}

// Either may be the last the page hears before it is gone.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'hidden') saveLeaving();
  else takeNewer();
});
// Two windows side by side are both visible all along.
window.addEventListener('focus', takeNewer);
window.addEventListener('pagehide', saveLeaving);

/** What sync.js asks of the page. */
const forSync = {
  usable: (record) => infoOf(record) !== null,
  mark: markUnfinished,
  playing: (id) => current?.puzzle.id === id || wanted?.puzzle.id === id,
  shown() {
    const still = current && current.saved.at !== null && engine.journalLen() === current.saved.journal;
    return still ? { id: current.puzzle.id, at: current.saved.at } : null;
  },
  async leave() {
    await saveNow();
    current = null;
  },
  reopen: (id) => start(id, null, null),
};

/** The dot on the tile. */
function markUnfinished(id, on) {
  const link = $(`puzzle-${id}`);
  if (!link) return;
  link.toggleAttribute('data-unfinished', on);
  const { name, blurb } = catalog.find((p) => p.id === id);
  link.title = on ? `${blurb} (A game is in progress.)` : blurb;
  if (on) link.setAttribute('aria-label', `${name}, game in progress`);
  else link.removeAttribute('aria-label');
}

/** The canonical parameters of each preset, by index. */
function presetParams(puzzle) {
  puzzle.canonical ??= puzzle.presets.map((p) => engine.normalize(puzzle.id, p.params));
  return puzzle.canonical;
}

/**
 * What a puzzle starts with when nothing says otherwise: its first preset. The engine's defaults
 * are not that: a setting added later is off in them, so that old seeds keep their boards.
 */
function firstParams(puzzle) {
  return presetParams(puzzle)[0] ?? engine.normalize(puzzle.id, '');
}

function valuesOf(params) {
  return Object.fromEntries(params.split(',').filter(Boolean).map((kv) => kv.split('=')));
}

/**
 * The parameters in words, size first: [{ label, value, title }]. Given `actual`, the values are the board's,
 * and a title says what was asked where that differs.
 */
function describe({ puzzle, params, actual = params }) {
  const asked = valuesOf(params);
  const values = valuesOf(actual);
  // The catalogue's size text, "{bw*bh}×{bw*bh}": sums of products of keys and numbers.
  const alone = new Set();
  const size = puzzle.size.replace(/\{(.*?)\}/g, (_, expr) => {
    if (expr in values) alone.add(expr);
    return expr.split('+').reduce((sum, term) =>
      sum + term.split('*').reduce((product, f) => product * Number(values[f] ?? f), 1), 0);
  });
  const sizeAsked = [...alone].filter((key) => values[key] !== asked[key]).map((key) => asked[key]);
  const wanted = sizeAsked.length ? describe({ puzzle, params })[0].value : null;
  const out = [{ label: '', value: size, title: wanted ? `Size (asked ${wanted})` : 'Size' }];
  for (const spec of puzzle.params) {
    if (alone.has(spec.key)) continue;
    // A label may end in a note on its unit or on what 0 means: "Mines (% of cells)", "Moves (0 = automatic)".
    const [, name, note = ''] = spec.label.match(/^(.*?)\s*(?:\((.*)\))?$/);
    const percent = name.endsWith('%') || note.startsWith('%');
    const zero = note.match(/^0\s*[=:]\s*(.+)$/);
    const word = (value) => (zero && value === '0' ? zero[1] : percent ? `${value}%` : value);
    const value = word(values[spec.key]);
    const differs = values[spec.key] !== asked[spec.key];
    const title = differs ? `${spec.label}: asked ${word(asked[spec.key])}` : spec.label;
    out.push({ label: name.replace(/\s*%$/, ''), value, title });
  }
  return out;
}

function showPuzzle() {
  const { puzzle } = current;
  document.title = `${puzzle.name} · Elijah Furrer's Puzzle Collection`;
  $('name').textContent = puzzle.name;
  icons.place(puzzle.id, $('pick-icon'), 36, true);
  if (iconsBegun) icons.make(isDark());
  $('blurb').textContent = puzzle.blurb;
  $('help').textContent = puzzle.help;
  $('mistake').hidden = !puzzle.marksMistakes;
  sayMistake('');
  for (const link of tiles()) {
    if (link.dataset.id === puzzle.id) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  }
  claimed.clear();
  filterPuzzles();
  showChips();

  closeColours();
  // The choice of greys is for the kind of puzzle on screen.
  if (puzzle.id !== greysFor) {
    greysFor = puzzle.id;
    if (off.size) showGreys(new Set());
  }

  // Tools.
  const tools = engine.tools();
  const bar = $('tools');
  bar.replaceChildren();
  bar.hidden = tools.length === 0;
  tools.forEach((tool, i) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = tool.label;
    button.title = '[ previous tool, ] next tool';
    if (tool.color !== null) {
      button.dataset.color = '';
      button.dataset.rgb = tool.color;
      paintSwatch(button, tool.color);
    }
    if (tool.label.length > 2) button.classList.add('word');
    button.addEventListener('click', () => {
      engine.setTool(i);
      refresh();
    });
    bar.append(button);
  });
  fitTools();
}

/** Tools that would scroll in their usual rows are laid out as a grid of small buttons instead. */
function fitTools() {
  const bar = $('tools');
  bar.classList.remove('compact');
  bar.classList.toggle('compact', bar.scrollHeight > bar.clientHeight + 1);
}

/** The line that says what this puzzle is: parameters, preset, seed. */
/** The switch between the flat board and the solid it is the top of; the solid is always shaded. */
function showSolidChip(box, relief) {
  const { can, why } = engine.solid();
  const chip = document.createElement('button');
  chip.type = 'button';
  chip.id = 'solid';
  chip.className = 'chip switch';
  chip.textContent = '3D';
  chip.title = can ? 'See the surface as a solid. Drag with the right button (or two fingers) to turn it,'
    + ' double-click beside it to set it upright' : why;
  chip.setAttribute('role', 'switch');
  const say = () => {
    chip.setAttribute('aria-checked', String(solid.on));
    relief.disabled = solid.on;
  };
  chip.setAttribute('aria-disabled', String(!can));
  chip.addEventListener('click', () => {
    if (!can) {
      showStatus(why);
      return;
    }
    solidChoice = solid.on ? 'off' : 'on';
    store.set('efpc.solid', solidChoice);
    showSolid(!solid.on);
    say();
  });
  showSolid(solidWanted());
  say();
  box.append(chip);
}

function showChips() {
  const { puzzle, params, seed } = current;
  const box = $('chips');
  box.replaceChildren();
  const fill = (chip, { label, value, title }) => {
    chip.className = 'chip';
    chip.title = title;
    if (label) chip.append(`${label} `);
    const strong = document.createElement('b');
    strong.textContent = value;
    chip.append(strong);
    box.append(chip);
    return chip;
  };
  const parts = describe(current);
  parts.forEach((part, i) => {
    if (i === 0) fill(document.createElement('span'), part).classList.add('size');
    else fill(document.createElement('span'), part);
  });
  const preset = puzzle.presets[presetParams(puzzle).indexOf(params)];
  // A preset's name is shown only where it says something the chips before it do not.
  const words = (text) => text.toLowerCase().replace(/(\d) ?x ?(?=\d)/g, '$1×')
    .split(/[^\p{L}\p{N}×]+/u).filter(Boolean).map((word) => word.replace(/s$/, ''));
  const said = new Set(words(describe({ puzzle, params }).map((p) => `${p.label} ${p.value}`).join(' ')));
  const news = preset && words(preset.name).some((word) => !said.has(word));
  if (news) fill(document.createElement('span'), { label: 'Preset', value: preset.name, title: 'The preset with these settings' });
  const chip = document.createElement('button');
  chip.type = 'button';
  fill(chip, { label: 'Seed', value: seed, title: 'Copy a link to this exact puzzle' });
  chip.addEventListener('click', () => copyLink(chip.lastChild, seed));

  const detail = document.createElement('button');
  detail.type = 'button';
  detail.id = 'detail';
  detail.className = 'chip switch';
  detail.textContent = 'Full detail';
  detail.title = 'Full detail when zoomed out, in every puzzle (very large views are still simplified)';
  detail.setAttribute('role', 'switch');
  detail.setAttribute('aria-checked', String(fullDetail()));
  detail.addEventListener('click', () => {
    setFullDetail(!fullDetail());
    detail.setAttribute('aria-checked', String(fullDetail()));
  });
  box.append(detail);

  engine.setRelief(reliefOn());
  solid.on = false;
  canvas.classList.remove('solid');
  if (['holes', 'round-holes'].includes(valuesOf(params).surface)) {
    const relief = document.createElement('button');
    relief.type = 'button';
    relief.id = 'relief';
    relief.className = 'chip switch';
    relief.textContent = 'Relief';
    relief.title = 'Show the rounded surface by shading and a net stretched over it';
    relief.setAttribute('role', 'switch');
    relief.setAttribute('aria-checked', String(reliefOn()));
    relief.addEventListener('click', () => {
      setRelief(!reliefOn());
      relief.setAttribute('aria-checked', String(reliefOn()));
    });
    box.append(relief);
    showSolidChip(box, relief);
  }

  if (!puzzle.animated) return;
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.id = 'animations';
  toggle.className = 'chip switch';
  toggle.textContent = 'Animations';
  toggle.title = `Show pieces moving in ${puzzle.name}`;
  toggle.setAttribute('role', 'switch');
  toggle.setAttribute('aria-checked', String(animationsOn(puzzle)));
  toggle.addEventListener('click', () => {
    setAnimations(puzzle, !animationsOn(puzzle));
    toggle.setAttribute('aria-checked', String(animationsOn(puzzle)));
  });
  box.append(toggle);
}

reducedMotion.addEventListener('change', () => {
  if (current && $('animations')) $('animations').setAttribute('aria-checked', String(animationsOn(current.puzzle)));
});

function showStatus(text, kind) {
  const status = $('status');
  status.textContent = text;
  status.className = kind || '';
}

function showGameStatus() {
  if (!current) return;
  const { solved } = engine.flags();
  const note = tooMany ? 'Simplified: zoom in for full detail' : '';
  if (tabNote && (tabNote.game !== current || tabNote.journal !== engine.journalLen())) tabNote = null;
  const parts = [(solved ? 'Solved! ' : '') + engine.status(), tabNote?.text, note];
  showStatus(parts.filter(Boolean).join(' · '), solved ? 'solved' : '');
}

/** Bring every control in line with the engine after anything changed. */
function refresh() {
  if (!current) return;
  noticeMove();
  checkMistake();
  records.look(current, stroke !== null);
  const flags = engine.flags();
  $('undo').disabled = !flags.canUndo;
  $('redo').disabled = !flags.canRedo;
  $('restart').disabled = !flags.canUndo;
  $('solve').disabled = flags.solved;
  if (!$('tree-menu').hidden) showTree();
  showGameStatus();
  const tool = engine.tool();
  Array.from($('tools').children).forEach((button, i) => {
    button.setAttribute('aria-pressed', String(i === tool));
    button.tabIndex = i === tool ? 0 : -1;
  });
  requestRender();
}

// ------------------------------------------------------------------ input

function worldAt(clientX, clientY) {
  const rect = canvas.getBoundingClientRect();
  return [view.ox + (clientX - rect.left) / view.scale, view.oy + (clientY - rect.top) / view.scale];
}

const pointers = new Map();
/** A press the game is following: { id, button }. */
let stroke = null;
/** A camera drag: { id, x, y }. */
let pan = null;
/** The right button held on a solid: { id, x, y, moved }. It turns it; a click of it is the game's. */
let turning = null;
/** The hand switch: every left or one-finger drag moves the view, and no press reaches the game. */
let handOn = false;
/** Two fingers down: the gesture's starting state. */
let pinch = null;
/**
 * A press the game may not have been told of yet: one finger (a tap, a drag or a long press), or the
 * left button outside the board (a click or a pan).
 */
let held = null;
let spaceHeld = false;

function send(kind, button, clientX, clientY) {
  const [x, y] = worldAt(clientX, clientY);
  return engine.pointer(kind, button, x, y);
}

/** A point carried this near the edge of a board without edges pans the view; CSS pixels, and a second. */
const EDGE_PAN = { near: 24, speed: 400 };

/** Pan under the carried point while the pointer is near the canvas's edge or past it, until the stroke ends. */
function edgePan(carried, then, now) {
  if (stroke !== carried || current !== carried.game) return;
  const p = pointers.get(carried.id);
  const rect = canvas.getBoundingClientRect();
  const way = (at, from, to) => (at < from + EDGE_PAN.near ? -1 : at > to - EDGE_PAN.near ? 1 : 0);
  const dx = way(p.x, rect.left, rect.right);
  const dy = way(p.y, rect.top, rect.bottom);
  if (dx || dy) {
    dropMistake();
    // A frame that came late does not jump.
    const step = EDGE_PAN.speed * Math.min(50, Math.max(0, now - then)) / 1000 / view.scale;
    view.ox += dx * step;
    view.oy += dy * step;
    view.fitted = false;
    send(1, carried.button, p.x, p.y);
    requestRender();
  }
  requestAnimationFrame((next) => edgePan(carried, now, next));
}

/** Release the button where the pointer is; a finger held within its slop has not moved. */
function endStroke() {
  if (!stroke) return;
  const { x, y } = held && !held.moved ? held : pointers.get(stroke.id);
  send(2, stroke.button, x, y);
  stroke = null;
  refresh();
}

function dropHeld() {
  if (held) clearTimeout(held.timer);
  held = null;
}

/** How far past the board's edge a press is still the game's: lines on the border are aimed at from both sides. */
const EDGE_REACH = 0.25;

/** A press beside the board never reaches the game; a drag from there moves the view. */
function onBoard(clientX, clientY) {
  const [x, y] = worldAt(clientX, clientY);
  if (solid.on) return engine.solidAt(x, y);
  const [x0, y0, x1, y1] = shownRect();
  const r = EDGE_REACH;
  return x >= x0 - r && x <= x1 + r && y >= y0 - r && y <= y1 + r;
}

function startPan(id, x, y) {
  pan = { id, x, y };
  canvas.classList.add('panning');
}

function endPan() {
  pan = null;
  canvas.classList.remove('panning');
}

function setHand(on) {
  handOn = on;
  $('hand').setAttribute('aria-pressed', String(on));
  canvas.classList.toggle('hand', on);
}

function pinchState() {
  const [a, b] = Array.from(pointers.values());
  return { d: Math.hypot(a.x - b.x, a.y - b.y) || 1, mx: (a.x + b.x) / 2, my: (a.y + b.y) / 2 };
}

canvas.addEventListener('pointerdown', (e) => {
  following = null;
  if (!current) return;
  canvas.focus({ preventScroll: true });
  canvas.setPointerCapture(e.pointerId);
  pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });

  if (e.pointerType === 'touch') {
    if (pointers.size === 2) {
      endStroke();
      dropHeld();
      endPan();
      const rect = canvas.getBoundingClientRect();
      const p = pinchState();
      pinch = { ...p, scale: view.scale, wx: view.ox + (p.mx - rect.left) / view.scale, wy: view.oy + (p.my - rect.top) / view.scale };
    } else if (pointers.size === 1) {
      if (handOn) {
        startPan(e.pointerId, e.clientX, e.clientY);
        return;
      }
      const t = { id: e.pointerId, x: e.clientX, y: e.clientY, slop: 8, moved: false, fired: false, timer: 0 };
      t.timer = setTimeout(() => {
        // Press and hold: a right-click, or the right button held where it drags.
        if (!onBoard(t.x, t.y)) return;
        t.fired = true;
        if (navigator.vibrate) navigator.vibrate(12);
        send(0, 1, t.x, t.y);
        // On a solid the regions a drag passes are not the ones between on the flat board.
        if (current.puzzle.rightDrags && !solid.on) stroke = { id: t.id, button: 1 };
        else send(2, 1, t.x, t.y);
        refresh();
      }, 450);
      held = t;
    }
    return;
  }

  if (e.button === 1 || (e.button === 0 && (spaceHeld || handOn))) {
    startPan(e.pointerId, e.clientX, e.clientY);
    e.preventDefault();
    return;
  }
  if (e.button === 2 && solid.on && !handOn && !stroke && !held) {
    turning = { id: e.pointerId, x: e.clientX, y: e.clientY, moved: false };
    return;
  }
  if (stroke || held || (e.button !== 0 && e.button !== 2) || (e.button === 2 && handOn)) return;
  if (!onBoard(e.clientX, e.clientY)) {
    if (e.button !== 0) return;
    held = { id: e.pointerId, x: e.clientX, y: e.clientY, slop: 4, moved: false, fired: false, timer: 0 };
    return;
  }
  stroke = { id: e.pointerId, button: e.button === 2 ? 1 : 0 };
  if (send(0, stroke.button, e.clientX, e.clientY)) refresh();
});

canvas.addEventListener('pointermove', (e) => {
  const p = pointers.get(e.pointerId);
  if (!p) {
    if (current && e.pointerType === 'mouse' && engine.hover(...worldAt(e.clientX, e.clientY))) requestRender();
    return;
  }
  p.x = e.clientX;
  p.y = e.clientY;

  if (pinch) {
    if (pointers.size < 2) return;
    dropMistake();
    const rect = canvas.getBoundingClientRect();
    const now = pinchState();
    if (solid.on) {
      // Two fingers turn it as they go, and zoom as they part, about the place between them.
      turnBy(now.mx - pinch.mx, now.my - pinch.my);
      const [px, py] = [now.mx - rect.left, now.my - rect.top];
      const [wx, wy] = [view.ox + px / view.scale, view.oy + py / view.scale];
      view.scale = Math.min(MAX_SCALE, Math.max(minScale(), view.scale * now.d / pinch.d));
      [view.ox, view.oy] = [wx - px / view.scale, wy - py / view.scale];
      view.fitted = false;
      Object.assign(pinch, now);
      return;
    }
    view.scale = Math.min(MAX_SCALE, Math.max(minScale(), pinch.scale * now.d / pinch.d));
    view.ox = pinch.wx - (now.mx - rect.left) / view.scale;
    view.oy = pinch.wy - (now.my - rect.top) / view.scale;
    view.fitted = false;
    requestRender();
    return;
  }
  if (turning && turning.id === e.pointerId) {
    const [dx, dy] = [e.clientX - turning.x, e.clientY - turning.y];
    if (!turning.moved && Math.hypot(dx, dy) < 4) return;
    turning = { id: e.pointerId, x: e.clientX, y: e.clientY, moved: true };
    turnBy(dx, dy);
    return;
  }
  if (held && held.id === e.pointerId && !held.moved) {
    if (Math.hypot(e.clientX - held.x, e.clientY - held.y) < held.slop) return;
    clearTimeout(held.timer);
    held.moved = true;
    if (held.fired) {
      // The long press is over, or it drags with the right button.
    } else if (onBoard(held.x, held.y)) {
      // The finger travelled: this is a drag with the left button.
      stroke = { id: e.pointerId, button: 0 };
      send(0, 0, held.x, held.y);
    } else {
      startPan(e.pointerId, held.x, held.y);
      dropHeld();
    }
  }
  if (pan && pan.id === e.pointerId) {
    dropMistake();
    solidMoves();
    view.ox -= (e.clientX - pan.x) / view.scale;
    view.oy -= (e.clientY - pan.y) / view.scale;
    pan.x = e.clientX;
    pan.y = e.clientY;
    view.fitted = false;
    requestRender();
    return;
  }
  if (stroke && stroke.id === e.pointerId) {
    // Fast drags skip pixels between events; replay the points in between.
    const events = e.getCoalescedEvents ? e.getCoalescedEvents() : [];
    let changed = false;
    for (const c of events.length ? events : [e]) {
      if (send(1, stroke.button, c.clientX, c.clientY)) changed = true;
    }
    if (changed) refresh();
    // A drag that changes something is carrying a point.
    if (changed && !stroke.game && engine.extent()) {
      const carried = stroke;
      carried.game = current;
      requestAnimationFrame((now) => edgePan(carried, now, now));
    }
  }
});

function pointerEnd(e) {
  const p = pointers.get(e.pointerId);
  if (!p) return;
  if (stroke && stroke.id === e.pointerId) {
    p.x = e.clientX;
    p.y = e.clientY;
    endStroke();
    dropHeld();
  }
  if (turning && turning.id === e.pointerId) {
    const { x, y, moved } = turning;
    turning = null;
    if (!moved && e.type === 'pointerup' && onBoard(x, y)) {
      send(0, 1, x, y);
      send(2, 1, x, y);
      refresh();
    }
  }
  pointers.delete(e.pointerId);
  if (pinch) {
    if (pointers.size === 0) pinch = null;
    return;
  }
  if (pan && pan.id === e.pointerId) {
    endPan();
    return;
  }
  if (held && held.id === e.pointerId) {
    const tap = !held.moved && !held.fired && e.type === 'pointerup';
    const { x, y } = held;
    dropHeld();
    if (tap && onBoard(x, y)) {
      send(0, 0, x, y);
      send(2, 0, x, y);
      refresh();
      return;
    }
  }
}

canvas.addEventListener('pointerup', pointerEnd);
canvas.addEventListener('pointercancel', pointerEnd);
canvas.addEventListener('pointerleave', () => {
  if (current && engine.hover()) requestRender();
});
// On the solid itself two quick clicks are the game's.
canvas.addEventListener('dblclick', (e) => {
  if (solid.on && !onBoard(e.clientX, e.clientY)) turnTo(0, 0);
});
canvas.addEventListener('contextmenu', (e) => e.preventDefault());
canvas.addEventListener('auxclick', (e) => e.preventDefault());
canvas.addEventListener('mousedown', (e) => {
  // Stop the browser's middle-button autoscroll.
  if (e.button === 1) e.preventDefault();
});

canvas.addEventListener('wheel', (e) => {
  // Focus must not stay on something that is about to be hidden.
  if (closePopups() || $('how').contains(document.activeElement)) focusBoard();
  if (!current) return;
  e.preventDefault();
  const unit = e.deltaMode === 1 ? 0.05 : e.deltaMode === 2 ? 1 : 0.0015;
  zoomAt(e.clientX, e.clientY, Math.exp(-e.deltaY * unit));
}, { passive: false });

// --------------------------------------------------------------- keyboard

const KEYS = { ArrowLeft: 1, ArrowUp: 2, ArrowRight: 3, ArrowDown: 4, Backspace: 8, Delete: 8, Enter: 13 };

/**
 * Every shortcut of the page: the handler, the button titles and the table in "How to play" all
 * read this list. `run` may return false for "not now". `button` is the control it stands for.
 */
const SHORTCUTS = [
  { keys: ['n'], button: 'new', does: 'New puzzle: choose the size and difficulty', once: true, run: () => openMenu() },
  { keys: ['Shift+n'], does: 'New puzzle with the same settings', once: true, run: () => sameSettings() },
  { keys: ['u', 'Ctrl+z'], button: 'undo', does: 'Undo', run: () => command('undo') },
  { keys: ['r', 'Ctrl+y', 'Ctrl+Shift+z'], button: 'redo', does: 'Redo', run: () => command('redo') },
  { keys: ['t'], button: 'tree', does: 'Undo tree: every branch of your moves, to go back to', once: true, run: () => openTree() },
  { keys: ['+', '='], does: 'Zoom in', run: () => zoomCentre(1.25) },
  { keys: ['-'], does: 'Zoom out', run: () => zoomCentre(0.8) },
  { keys: ['0', 'f'], button: 'fit', does: 'Fit the board to the window (a solid is set upright too)', run: () => fitUpright() },
  { keys: ['Shift+f'], button: 'full', does: 'Full screen: the board alone, with undo, redo and the way out', once: true, run: () => toggleFull() },
  { keys: ['m'], button: 'mistake', does: 'Mistake: go to the next mistake the board marks, if any', once: true, run: () => nextMistake() },
  { keys: ['h'], button: 'hand', does: 'Hand: drag anywhere to move the view; taps and holds do nothing', once: true, run: () => setHand(!handOn) },
  {
    keys: ['Shift+ArrowLeft', 'Shift+ArrowUp', 'Shift+ArrowRight', 'Shift+ArrowDown'],
    does: 'Move the view (without Shift too, if the puzzle has no use for arrows)',
    run: (key) => panArrow(key),
  },
  { keys: ['p'], button: 'records-button', does: 'Records: what you have solved, and your best', once: true, run: () => records.toggle() },
  { keys: ['c'], button: 'colours', does: 'Colours: change them or show them in grey', once: true, run: () => openColours() },
  { keys: ['['], does: 'Previous tool', run: () => stepTool(-1) },
  { keys: [']'], does: 'Next tool', run: () => stepTool(1) },
  { keys: ['/'], button: 'pick', does: 'Choose another puzzle, or find one by name', once: true, run: () => openChooser() },
  { keys: ['?'], button: 'how-summary', does: 'How to play', once: true, run: () => toggleHelp() },
  { keys: ['Escape'], does: 'Close what is open and return to the board', run: () => closeAll() },
];
const shortcutFor = new Map(SHORTCUTS.flatMap((s) => s.keys.map((chord) => [chord, s])));

/** Kinds of key the game on screen has taken: they stay the game's even when one does nothing. */
const claimed = new Set();

function keyKind(code) {
  if (code <= 4) return 'arrows';
  return code >= 48 && code <= 57 ? 'digits' : String.fromCodePoint(code).toLowerCase();
}

/** `Ctrl+Shift+z`, `n`, `?`. Shift is named only where the character does not already say it. */
function chordOf(e, ctrl) {
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  const shift = e.shiftKey && (key.length > 1 || key !== key.toUpperCase());
  return (ctrl ? 'Ctrl+' : '') + (shift ? 'Shift+' : '') + key;
}

const KEY_NAMES = { ArrowLeft: '←', ArrowUp: '↑', ArrowRight: '→', ArrowDown: '↓', Escape: 'Esc' };
function chordName(chord) {
  const cut = chord.length > 1 ? chord.lastIndexOf('+') + 1 : 0;
  const key = chord.slice(cut);
  return chord.slice(0, cut) + (KEY_NAMES[key] ?? key.toUpperCase());
}

function labelShortcuts() {
  const rows = $('keys').tBodies[0];
  for (const { keys, button, does } of SHORTCUTS) {
    const names = keys.map(chordName);
    if (button) $(button).title = `${does} (${names.join(', ')})`;
    const row = rows.insertRow();
    const cell = row.insertCell();
    names.forEach((name, i) => {
      const kbd = document.createElement('kbd');
      kbd.textContent = name;
      cell.append(i ? ' ' : '', kbd);
    });
    row.insertCell().textContent = does;
  }
}

function focusBoard() {
  canvas.focus({ preventScroll: true });
}

function command(name) {
  records.command(name, engine[name]());
  refresh();
}

function panArrow(key) {
  panStep({ ArrowLeft: -1, ArrowRight: 1 }[key] ?? 0, { ArrowUp: -1, ArrowDown: 1 }[key] ?? 0);
}

function stepTool(by) {
  const buttons = $('tools').children;
  if (!buttons.length) return false;
  const next = (engine.tool() + by + buttons.length) % buttons.length;
  engine.setTool(next);
  refresh();
  buttons[next].scrollIntoView({ block: 'nearest' });
  if ($('tools').contains(document.activeElement)) buttons[next].focus();
  return true;
}

function toggleHelp(open = !$('how').open) {
  $('how').open = open;
  if (open) $('how-text').focus();
  else focusBoard();
}

/**
 * A gesture on the board closes what is open over the page. True if a press doing so is then not
 * also the board's: after the menu or the chooser, which are modal; not after "How to play", a panel
 * to read beside the board while playing.
 */
function closePopups() {
  const modal = closeMore()
    || !$('records').hidden || !$('new-menu').hidden || !$('chooser').hidden || !$('colour-menu').hidden || !$('tree-menu').hidden;
  closeColours();
  closeTree();
  closeChooser();
  closeMenu();
  records?.close();
  $('how').open = false;
  return modal;
}

function closeAll() {
  const busy = pending && current;
  if (busy) abandon();
  const help = $('how').open;
  // With nothing else to close, Escape leaves full screen.
  if (!closePopups() && !busy && !help) leaveFull();
  focusBoard();
}

window.addEventListener('keydown', (e) => {
  if (e.isComposing) return;
  const target = e.target instanceof Element ? e.target : null;
  // AltGr types characters ([ ] / on many layouts) and can arrive as Ctrl+Alt.
  const altGr = e.getModifierState('AltGraph');
  const ctrl = (e.ctrlKey || e.metaKey) && !altGr;
  const alt = e.altKey && !altGr;

  if (!ctrl && !alt) {
    if (!$('new-menu').hidden) {
      menuKey(e, target);
      return;
    }
    if (target && target.closest('#chooser') && chooserKey(e)) {
      e.preventDefault();
      return;
    }
  }
  if (target && target.closest('input:not([type=color]), select, textarea')) return;
  // In a panel to read or scroll, the arrows and Space are the browser's and the game gets nothing.
  const reading = target && target.closest('#chooser, #how-text, #colour-menu, #tree-menu, #records');
  if (reading && (e.code === 'Space' || e.key.startsWith('Arrow'))) return;
  const onControl = target && target.closest('button, a, summary, input');

  if (e.code === 'Space') {
    if (onControl) return;
    spaceHeld = true;
    e.preventDefault();
    return;
  }
  if (alt || !engine) return;
  const arrow = e.key.startsWith('Arrow');
  // The open help scrolls with the arrow keys.
  if (arrow && target && target.closest('#how')) return;

  // The game first. Shift+arrows and the Ctrl forms are always the page's.
  if (current && !reading && !ctrl && !(arrow && e.shiftKey) && !(onControl && e.key === 'Enter')) {
    const code = KEYS[e.key] ?? (Array.from(e.key).length === 1 ? e.key.codePointAt(0) : null);
    if (code !== null) {
      const kind = keyKind(code);
      const before = String(engine.cursor());
      if (engine.key(code)) {
        claimed.add(kind);
        e.preventDefault();
        refresh();
        const at = engine.cursor();
        if (at && !solid.on && String(at) !== before) followCursor(at);
        return;
      }
      if (claimed.has(kind) && !engine.flags().solved) {
        e.preventDefault();
        return;
      }
    }
  }

  let chord = chordOf(e, ctrl);
  if (arrow && !ctrl && !e.shiftKey) {
    if (!current || wholeBoardVisible()) return;
    chord = `Shift+${e.key}`;
  }
  const shortcut = shortcutFor.get(chord);
  if (!shortcut || (!current && !['n', '/', '?', 'Escape'].includes(chord))) return;
  if (e.repeat && shortcut.once) {
    e.preventDefault();
    return;
  }
  if (shortcut.run(e.key) !== false) e.preventDefault();
});

window.addEventListener('keyup', (e) => {
  if (e.code === 'Space') spaceHeld = false;
});
window.addEventListener('blur', () => { spaceHeld = false; });

// -------------------------------------------------------- new puzzle menu

/** What "Same settings" means: the game on screen, or the one asked for if none ever appeared. */
const basis = () => current ?? wanted;

function generateFromMenu(params, seed) {
  const { puzzle } = basis();
  closeMenu();
  focusBoard();
  return start(puzzle.id, params, seed, true);
}

function sameSettings() {
  if (!basis()) return false;
  generateFromMenu(basis().params);
  return true;
}

function placeMenu() {
  const menu = $('new-menu');
  if (menu.hidden) return;
  const button = anchorOf($('new'));
  menu.style.top = `${button.bottom + 4}px`;
  menu.style.maxHeight = `${Math.max(120, innerHeight - button.bottom - 12)}px`;
  menu.style.left = `${Math.max(8, Math.min(button.left, innerWidth - menu.offsetWidth - 8))}px`;
}

function openMenu() {
  if (!basis()) return false;
  closeColours();
  closeTree();
  closeChooser();
  showChoices();
  return true;
}

/** Unhide the popover with one of its two faces, the list or the custom form. */
function showFace(id) {
  $('choices').hidden = id !== 'choices';
  $('custom').hidden = id !== 'custom';
  $('new-menu').hidden = false;
  $('new').setAttribute('aria-expanded', 'true');
  placeMenu();
}

function showChoices(focusLast = false) {
  const { puzzle, params } = basis();
  const list = $('choices');
  list.replaceChildren();
  const add = (text, role, act) => {
    const item = document.createElement('button');
    item.type = 'button';
    item.setAttribute('role', role);
    item.tabIndex = -1;
    item.textContent = text;
    item.addEventListener('click', act);
    list.append(item);
    return item;
  };
  add('Same settings', 'menuitem', sameSettings).title = `New puzzle with the same settings (${chordName('Shift+n')})`;
  list.append(document.createElement('hr'));
  presetParams(puzzle).forEach((preset, i) => {
    add(puzzle.presets[i].name, 'menuitemradio', () => generateFromMenu(preset))
      .setAttribute('aria-checked', String(preset === params));
  });
  list.append(document.createElement('hr'));
  add('Custom…', 'menuitem', showCustom);
  showFace('choices');
  (focusLast ? list.lastChild : list.firstChild).focus();
}

function showCustom() {
  const { puzzle, params } = basis();
  const values = valuesOf(params);
  const fields = $('fields');
  fields.replaceChildren();
  for (const spec of puzzle.params) {
    const label = document.createElement('label');
    label.textContent = spec.label;
    let input;
    if (spec.type === 'choice') {
      input = document.createElement('select');
      for (const choice of spec.choices) input.append(new Option(choice, choice));
    } else {
      input = document.createElement('input');
      input.type = 'number';
      input.min = spec.min;
      input.max = spec.max;
      input.step = 1;
      const range = document.createElement('small');
      range.textContent = `${spec.min}–${spec.max}`;
      label.append(range);
    }
    input.name = spec.key;
    input.value = values[spec.key] ?? spec.default;
    label.append(input);
    fields.append(label);
  }
  $('seed').value = '';
  $('custom-error').textContent = '';
  showFace('custom');
  focusField();
}

function focusField() {
  const first = $('custom').querySelector('input, select');
  first.focus();
  if (first.select) first.select();
}

function closeMenu() {
  $('new-menu').hidden = true;
  $('new').setAttribute('aria-expanded', 'false');
}

/** Any key while the popover is open; none of them reaches the game. */
function menuKey(e, target) {
  if (e.key === 'Escape') {
    e.preventDefault();
    closeMenu();
    $('new').focus();
    return;
  }
  if ($('choices').hidden) return;
  const items = Array.from($('choices').querySelectorAll('button'));
  const at = items.indexOf(target);
  let next = null;
  if (e.key === 'ArrowDown') next = (at + 1) % items.length;
  else if (e.key === 'ArrowUp') next = (at <= 0 ? items.length : at) - 1;
  else if (e.key === 'Home') next = 0;
  else if (e.key === 'End') next = items.length - 1;
  else if (e.key === 'Tab') {
    // On from the button, as if the menu had not been there.
    closeMenu();
    $('new').focus();
    return;
  } else if (e.key.length === 1 && e.key !== ' ') {
    e.preventDefault();
    if (e.repeat) return;
    const starts = (item) => item.textContent.toLowerCase().startsWith(e.key.toLowerCase());
    const after = items.findIndex((item, i) => i > at && starts(item));
    next = after >= 0 ? after : items.findIndex(starts);
  }
  if (next === null || next < 0) return;
  e.preventDefault();
  items[next].focus();
}

$('new').addEventListener('click', () => {
  if ($('new-menu').hidden) openMenu();
  else closeMenu();
});
$('custom-back').addEventListener('click', () => showChoices(true));
$('custom').addEventListener('submit', async (e) => {
  e.preventDefault();
  const parts = Array.from($('fields').querySelectorAll('input, select'), (input) => `${input.name}=${input.value}`);
  const { puzzle } = basis();
  let failure;
  try {
    const params = engine.normalize(puzzle.id, parts.join(','));
    failure = await generateFromMenu(params, $('seed').value.trim() || null);
  } catch (err) {
    failure = err;
  }
  if (!failure || failure instanceof Cancelled) return;
  // Back to the form as it was left, with the engine's reason.
  $('custom-error').textContent = failure.message;
  showFace('custom');
  focusField();
});

// ------------------------------------------------------------------ colours

/** The colours shown in grey, 0xRRGGBB, and the puzzle they were chosen on. Never kept. */
let off = new Set();
let greysFor = null;

function showGreys(colours) {
  off = colours;
  setGreys(off);
  repaintColours();
}

/** The player's own colours, by theme: palette index to '#rrggbb'. Kept for all puzzles. */
const OWN_KEY = 'efpc.colours';
const own = readOwn();

function readOwn() {
  const out = { light: new Map(), dark: new Map() };
  try {
    const stored = JSON.parse(store.get(OWN_KEY));
    for (const theme of Object.keys(out)) {
      for (const [k, value] of Object.entries(stored?.[theme] ?? {})) {
        if (/^\d+$/.test(k) && /^#[0-9a-f]{6}$/.test(value)) out[theme].set(Number(k), value);
      }
    }
  } catch { /* not ours: the palette as it is */ }
  return out;
}

const ownNow = () => own[isDark() ? 'dark' : 'light'];

/** Give palette colour `k` the colour `value` in this theme; none: its own again. */
function chooseColour(k, value) {
  if (value) ownNow().set(k, value);
  else ownNow().delete(k);
  store.set(OWN_KEY, JSON.stringify({ light: Object.fromEntries(own.light), dark: Object.fromEntries(own.dark) }));
  applyColours();
}

/** Paint by the choices for the theme on screen. */
function applyColours() {
  if (!engine) return;
  const palette = engine.palette();
  setColours(Array.from(ownNow(), ([k, value]) => [palette[k], parseInt(value.slice(1), 16)]));
  repaintColours();
}

/** Show anew all that has palette colours on it. */
function repaintColours() {
  tileView.reset();
  for (const button of $('tools').querySelectorAll('[data-rgb]')) {
    paintSwatch(button, Number(button.dataset.rgb));
  }
  for (const swatch of $('swatches').children) showSwatch(swatch);
  requestRender();
}

/** A button in the colour `rgb` as the board shows it, its label readable on it. */
function paintSwatch(button, rgb) {
  button.style.background = boardCss(rgb);
  button.style.color = (greyOf(shownColour(rgb)) & 255) < 110 ? '#fff' : '#16171a';
}

function showSwatch(swatch) {
  const rgb = Number(swatch.dataset.rgb);
  const [show, input, reset] = swatch.children;
  const value = ownNow().get(Number(swatch.dataset.k));
  show.setAttribute('aria-pressed', String(!off.has(rgb)));
  paintSwatch(show, rgb);
  input.value = value ?? css(rgb);
  reset.disabled = !value;
}

function newSwatch(k, rgb) {
  const swatch = document.createElement('div');
  swatch.dataset.k = k;
  swatch.dataset.rgb = rgb;
  const show = document.createElement('button');
  show.type = 'button';
  show.className = 'show';
  show.textContent = k + 1;
  show.title = `Colour ${k + 1}: shown, or grey`;
  show.dataset.rgb = rgb;
  show.addEventListener('click', () => {
    const next = new Set(off);
    if (!next.delete(rgb)) next.add(rgb);
    greyFound = false;
    showGreys(next);
  });
  const input = document.createElement('input');
  input.type = 'color';
  input.title = input.ariaLabel = `Change colour ${k + 1}`;
  input.addEventListener('input', () => chooseColour(k, input.value));
  const reset = document.createElement('button');
  reset.type = 'button';
  reset.textContent = '↺';
  reset.title = reset.ariaLabel = `Reset colour ${k + 1}`;
  reset.addEventListener('click', () => {
    chooseColour(k, null);
    input.focus();
  });
  swatch.append(show, input, reset);
  showSwatch(swatch);
  return swatch;
}

// A board too large to draw whole in one frame is gone through in squares of `side` cells, for
// `ms` milliseconds at a time; the popup lists colours as they turn up.
const SCAN = { side: 64, ms: 6 };
/** Counts the scans; one that is not the latest stops. */
let scan = 0;
/** Whether a colour the running scan has yet to find starts grey: what All, None and Invert asked. */
let greyFound = false;

/** List the shared colours in `used` that the popup does not have yet, in the palette's order. */
function listColours(used, scanning) {
  const list = $('swatches');
  const late = [];
  for (const [k, rgb] of engine.palette().entries()) {
    if (!used.has(rgb) || list.querySelector(`[data-rgb="${rgb}"]`)) continue;
    if (greyFound && !off.has(rgb)) late.push(rgb);
    list.insertBefore(newSwatch(k, rgb), Array.from(list.children).find((other) => Number(other.dataset.k) > k) ?? null);
  }
  const none = list.children.length === 0;
  $('colour-note').textContent = !none
    ? 'A colour switched off is shown in grey. The square beside it changes the colour.'
    : scanning ? 'Looking through the board…' : 'This puzzle shows none of the colours that can be switched.';
  // While the board is gone through, All and its like also speak for colours still to come.
  $('colour-all').hidden = none && !scanning;
  list.toggleAttribute('data-scanning', scanning);
  if (late.length) showGreys(new Set([...off, ...late]));
  placeColours();
}

/**
 * List the palette's colours this puzzle uses: those of its tools, those on the whole board as it
 * is now, and those already grey. A small board is drawn once, every cell of it; a large one is
 * first sampled as the fitted view shows it, then gone through in slices.
 */
function findColours() {
  const id = ++scan;
  greyFound = false;
  const used = new Set(off);
  for (const { color } of engine.tools()) if (color !== null) used.add(color);
  const [x0, y0, x1, y1] = shownRect();
  const all = (x1 - x0) * (y1 - y0) <= DETAIL.budget;
  const draw = (left, top, right, bottom, scale) => {
    coloursIn(engine.draw(left, top, right, bottom, scale, isDark(), 1, scale).cmds, used);
  };
  draw(x0, y0, x1, y1, all ? DETAIL.scale : view.fitScale * (window.devicePixelRatio || 1));
  listColours(used, !all);
  if (all) {
    requestRender();
    return;
  }
  let x = x0;
  let y = y0;
  const slice = () => {
    if (id !== scan) return;
    const until = performance.now() + SCAN.ms;
    do {
      draw(x, y, Math.min(x + SCAN.side, x1), Math.min(y + SCAN.side, y1), DETAIL.scale);
      x += SCAN.side;
      if (x >= x1) {
        x = x0;
        y += SCAN.side;
      }
    } while (y < y1 && performance.now() < until);
    // The engine picks points by the scale it last drew at: give it the screen's again.
    const s = view.scale * (window.devicePixelRatio || 1);
    engine.draw(0, 0, 0, 0, engineScale(s, view.ox + canvas.width / s, view.oy + canvas.height / s), isDark());
    listColours(used, y < y1);
    if (y < y1) setTimeout(slice);
  };
  setTimeout(slice);
}

function placeColours() {
  const menu = $('colour-menu');
  if (menu.hidden) return;
  const button = anchorOf($('colours'));
  menu.style.top = `${button.bottom + 4}px`;
  menu.style.maxHeight = `${Math.max(120, innerHeight - button.bottom - 12)}px`;
  menu.style.left = `${Math.max(8, Math.min(button.left, innerWidth - menu.offsetWidth - 8))}px`;
}

function openColours() {
  if (!current) return false;
  closeMenu();
  closeTree();
  closeChooser();
  $('how').open = false;
  $('swatches').replaceChildren();
  $('colour-menu').hidden = false;
  $('colours').setAttribute('aria-expanded', 'true');
  findColours();
  showGreys(off);
  ($('swatches').querySelector('.show') ?? $('colour-menu')).focus();
  return true;
}

function closeColours() {
  scan++;
  $('colour-menu').hidden = true;
  $('colours').setAttribute('aria-expanded', 'false');
}

$('colours').addEventListener('click', () => {
  if ($('colour-menu').hidden) openColours();
  else closeColours();
});
$('colour-all').addEventListener('click', (e) => {
  const how = e.target.dataset.set;
  if (!how) return;
  if (how === 'reset') {
    ownNow().clear();
    chooseColour(0, null);
    return;
  }
  greyFound = how === 'none' || (how === 'invert' && !greyFound);
  const listed = Array.from($('swatches').children, (swatch) => Number(swatch.dataset.rgb));
  showGreys(new Set(listed.filter((rgb) => how === 'none' || (how === 'invert' && !off.has(rgb)))));
});
$('colour-menu').addEventListener('focusout', (e) => {
  if (e.relatedTarget && !e.relatedTarget.closest('#colour-menu, #colours')) closeColours();
});

// ---------------------------------------------------------------- undo tree

const historyList = new HistoryList($('tree-list'), $('tree-note'), (node) => {
  records.command('go', engine.goTo(node));
  refresh();
});
/** The game and its epoch when the open list was last read. */
let listed = null;
/** Where a press, or the focus, leaves the undo tree open: what changes it is to be seen in it. */
const WITH_TREE = '#tree-menu, #tree, #undo, #redo, #restart, #solve';

/** Bring the open list up to date. */
function showTree() {
  const epoch = engine.epoch();
  if (listed?.game === current && listed.epoch === epoch) return;
  const anew = listed?.game !== current;
  listed = { game: current, epoch };
  historyList.update(engine, anew);
}

function placeTree() {
  const menu = $('tree-menu');
  if (menu.hidden) return;
  const button = anchorOf($('tree'));
  menu.style.top = `${button.bottom + 4}px`;
  menu.style.maxHeight = `${Math.max(120, innerHeight - button.bottom - 12)}px`;
  menu.style.left = `${Math.max(8, Math.min(button.left, innerWidth - menu.offsetWidth - 8))}px`;
}

function openTree() {
  if (!current) return false;
  closeMenu();
  closeColours();
  closeChooser();
  $('how').open = false;
  $('tree-menu').hidden = false;
  $('tree').setAttribute('aria-expanded', 'true');
  placeTree();
  listed = null;
  showTree();
  $('tree-list').focus();
  return true;
}

function closeTree() {
  $('tree-menu').hidden = true;
  $('tree').setAttribute('aria-expanded', 'false');
}

$('tree').addEventListener('click', () => {
  if ($('tree-menu').hidden) openTree();
  else closeTree();
});
$('tree-menu').addEventListener('focusout', (e) => {
  if (e.relatedTarget && !e.relatedTarget.closest(WITH_TREE)) closeTree();
});

// ------------------------------------------------------------------ gestures

const PANELS = '#chooser, #puzzles, #more-menu, #bar, #tools, #new-menu, #colour-menu, #tree-menu, #how-text, #records, #foot';
const FOCUSABLE = 'button:not(:disabled), a[href], input, select, textarea, summary, [tabindex]';

const focusOn = (element) => element?.focus({ preventScroll: true });

// A press on the board closes pop-ups; a press in a panel moves the focus into it.
document.addEventListener('pointerdown', (e) => {
  if (e.target === canvas) {
    if (closePopups()) {
      focusBoard();
      e.stopPropagation();
      e.preventDefault();
    }
    return;
  }
  // Leaving a popover closes it.
  if (!e.target.closest('#new-menu, #new')) closeMenu();
  if (!e.target.closest('#more-menu, #more')) closeMore();
  if (!e.target.closest('#chooser, #pick')) closeChooser();
  if (!e.target.closest('#colour-menu, #colours')) closeColours();
  if (!e.target.closest(WITH_TREE)) closeTree();
  if (!e.target.closest('#records, #records-button')) records?.close();
  const panel = e.target.closest(PANELS);
  if (!panel) return;
  let item = e.target.closest('label')?.control ?? e.target.closest(FOCUSABLE);
  // A finger may be starting to scroll: the panel takes the focus, and a tap then gives it to the
  // item (the browser does that), so a swipe over a field does not raise the keyboard.
  if (e.pointerType === 'touch' && item !== document.activeElement) item = panel;
  focusOn(item);
}, true);
// The wheel over a panel is a gesture in it too.
document.addEventListener('wheel', (e) => {
  const panel = !e.ctrlKey && e.target.closest(PANELS);
  if (panel && !panel.contains(document.activeElement)) focusOn(panel);
}, { passive: true });
$('new-menu').addEventListener('focusout', (e) => {
  if (e.relatedTarget && !e.relatedTarget.closest('#new-menu, #new')) closeMenu();
});
$('chooser').addEventListener('focusout', (e) => {
  if (e.relatedTarget && !e.relatedTarget.closest('#chooser, #pick')) closeChooser();
});
window.addEventListener('resize', () => {
  fitTools();
  placeMore();
  placeMenu();
  placeChooser();
  placeColours();
  placeTree();
});

// ---------------------------------------------------------------- chooser

const icons = new Icons();
/** The pictures wait until the first board is up, or until they are to be seen. */
let iconsBegun = false;

/** The tile the arrow keys are on while the filter field has the focus. */
let active = null;

const tiles = () => Array.from($('puzzles').querySelectorAll('a'));
const shownTiles = () => tiles().filter((link) => !link.hidden);

function buildChooser() {
  const size = Number(query.get('icon')) || 64;
  $('puzzles').style.setProperty('--icon', `${size}px`);
  let group = null;
  let row = null;
  for (const puzzle of catalog) {
    if (puzzle.group !== group) {
      group = puzzle.group;
      const section = document.createElement('section');
      const heading = document.createElement('h2');
      heading.textContent = group;
      row = document.createElement('div');
      row.className = 'tiles';
      section.append(heading, row);
      $('puzzles').append(section);
    }
    const link = document.createElement('a');
    link.href = `#${puzzle.id}`;
    link.dataset.id = puzzle.id;
    link.id = `puzzle-${puzzle.id}`;
    link.title = puzzle.blurb;
    const picture = document.createElement('canvas');
    picture.setAttribute('aria-hidden', 'true');
    picture.width = picture.height = 1;
    const name = document.createElement('span');
    name.textContent = puzzle.name;
    link.append(picture, name);
    row.append(link);
    icons.place(puzzle.id, picture, size);
  }
}

function beginIcons(hurry) {
  iconsBegun = true;
  return icons.make(isDark(), hurry);
}

function setActive(link) {
  if (active) active.classList.remove('active');
  active = link ?? null;
  if (active) {
    active.classList.add('active');
    active.scrollIntoView({ block: 'nearest' });
    $('filter').setAttribute('aria-activedescendant', active.id);
  } else {
    $('filter').removeAttribute('aria-activedescendant');
  }
}

/**
 * Show the puzzles whose name, or one of whose other names, has every word typed; the other name
 * is shown when the puzzle's own did not match. One tile at a time is a Tab stop.
 */
function filterPuzzles() {
  const words = $('filter').value.toLowerCase().split(/\s+/).filter(Boolean);
  const matches = (name) => words.every((word) => name.toLowerCase().includes(word));
  for (const link of tiles()) {
    const { name, aka } = catalog.find((puzzle) => puzzle.id === link.dataset.id);
    const other = matches(name) ? undefined : aka.find(matches);
    link.hidden = !matches(name) && other === undefined;
    link.querySelector('small')?.remove();
    if (other !== undefined) {
      const small = document.createElement('small');
      small.textContent = other;
      link.append(small);
    }
  }
  for (const section of $('puzzles').children) section.hidden = !section.querySelector('a:not([hidden])');
  if (words.length) $('puzzles').scrollTop = 0;
  const links = shownTiles();
  $('no-match').hidden = links.length > 0;
  const here = links.find((link) => link.hasAttribute('aria-current'));
  for (const link of links) link.tabIndex = link === (here ?? links[0]) ? 0 : -1;
  if (document.activeElement === $('filter')) setActive(words.length ? links[0] : here ?? links[0]);
}

/** On wide screens, under its button. */
function placeChooser() {
  const { style, hidden } = $('chooser');
  if (hidden) return;
  if (matchMedia('(max-width: 760px)').matches) {
    style.top = style.left = style.maxHeight = '';
    return;
  }
  const button = anchorOf($('pick'));
  style.top = `${button.bottom + 4}px`;
  style.left = `${button.left}px`;
  style.maxHeight = `${Math.max(240, innerHeight - button.bottom - 16)}px`;
}

/** `typing`: the search field takes the focus, which on a touch screen raises the keyboard. */
function openChooser(typing = true) {
  closeColours();
  closeTree();
  closeMenu();
  $('how').open = false;
  $('chooser').hidden = false;
  $('pick').setAttribute('aria-expanded', 'true');
  placeChooser();
  beginIcons(true);
  if (typing) {
    $('filter').focus();
    $('filter').select();
  } else {
    $('chooser').focus();
  }
  $('puzzles').querySelector('[aria-current]')?.scrollIntoView({ block: 'center' });
}

function closeChooser() {
  if ($('chooser').hidden) return;
  $('chooser').hidden = true;
  $('pick').setAttribute('aria-expanded', 'false');
  if ($('filter').value) {
    $('filter').value = '';
    filterPuzzles();
  }
  setActive(null);
}

/** Back to the board; a puzzle being generated goes on (Escape gives it up too). */
function leaveChooser() {
  closeChooser();
  focusBoard();
}

/** The tile an arrow key leads to from `from`: the next one, or the nearest of the row above or below. */
function neighbour(links, from, key) {
  const at = links.indexOf(from);
  if (at < 0) return links[0];
  if (key === 'ArrowLeft') return links[Math.max(0, at - 1)];
  if (key === 'ArrowRight') return links[Math.min(links.length - 1, at + 1)];
  const here = from.getBoundingClientRect();
  const down = key === 'ArrowDown';
  let best = null;
  for (const link of links) {
    const box = link.getBoundingClientRect();
    const rows = down ? box.top - here.top : here.top - box.top;
    if (rows < 1) continue;
    const distance = [rows, Math.abs(box.left - here.left)];
    if (!best || distance[0] < best.distance[0] - 1
      || (distance[0] < best.distance[0] + 1 && distance[1] < best.distance[1])) best = { link, distance };
  }
  return best?.link ?? from;
}

/** A key in the chooser. Returns true if it was used. */
function chooserKey(e) {
  if (e.key === 'Escape') {
    closeAll();
    return true;
  }
  // The list itself has the focus after being scrolled: the arrows go on scrolling it.
  if (e.target === $('puzzles')) return false;
  const tile = e.target.closest('#puzzles a');
  const inFilter = e.target === $('filter');
  if (inFilter && e.key === 'Enter') {
    if (active) active.click();
    return true;
  }
  // With Shift they select text.
  if (!e.key.startsWith('Arrow') || e.shiftKey || !(inFilter || tile || e.target === $('chooser'))) return false;
  const links = shownTiles();
  if (!links.length) return true;
  if (inFilter) {
    setActive(neighbour(links, active, e.key));
  } else {
    const here = links.find((link) => link.hasAttribute('aria-current')) ?? links[0];
    (tile ? neighbour(links, tile, e.key) : here).focus();
  }
  return true;
}

$('filter').addEventListener('input', filterPuzzles);
$('filter').addEventListener('focus', filterPuzzles);
$('filter').addEventListener('blur', () => setActive(null));

$('pick').addEventListener('click', () => {
  if ($('chooser').hidden) openChooser(!matchMedia('(pointer: coarse)').matches);
  else leaveChooser();
});
$('chooser-close').addEventListener('click', leaveChooser);

$('puzzles').addEventListener('click', (e) => {
  const link = e.target.closest('a');
  if (!link || e.ctrlKey || e.metaKey || e.shiftKey) return;
  // The puzzle already on screen stays as it is.
  if (current && link.dataset.id === current.puzzle.id) {
    e.preventDefault();
    abandon();
  }
  closeChooser();
  focusBoard();
});

// --------------------------------------------------------------- controls

$('undo').addEventListener('click', () => command('undo'));
$('redo').addEventListener('click', () => command('redo'));
$('restart').addEventListener('click', () => command('restart'));
$('solve').addEventListener('click', () => command('solve'));
$('fit').addEventListener('click', fitUpright);
$('hand').addEventListener('click', (e) => {
  setHand(!handOn);
  // A click or a tap goes on with the game; from the keyboard (no click count) the focus stays.
  if (e.detail) focusBoard();
});
$('mistake').addEventListener('click', (e) => {
  nextMistake();
  if (e.detail) focusBoard();
});
$('cancel').addEventListener('click', abandon);
$('screenshot').addEventListener('click', saveScreenshot);

/** Copy the address of the game on screen; `where` says so for a moment, then reads `label` again. */
async function copyLink(where, label) {
  try {
    await navigator.clipboard.writeText(location.origin + location.pathname + hashFor(current));
    where.textContent = 'Copied';
  } catch {
    where.textContent = 'Copy failed';
  }
  setTimeout(() => { where.textContent = label; }, 1500);
}
$('share').addEventListener('click', () => current && copyLink($('share'), 'Copy link'));

$('theme').addEventListener('click', () => {
  const next = isDark() ? 'light' : 'dark';
  document.documentElement.dataset.theme = next;
  store.set('efpc.theme', next);
  themeChanged();
});
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', themeChanged);

function themeChanged() {
  applyColours();
  requestRender();
  if (iconsBegun) icons.make(isDark(), !$('chooser').hidden);
}

window.addEventListener('hashchange', () => {
  const { id, params, seed, made } = parseHash();
  if (current && location.hash === hashFor(current)) return;
  closeMenu();
  start(id, params, seed, false, made);
});

$('records-button').addEventListener('click', () => records.toggle());

labelShortcuts();

// ------------------------------------------------------------------- boot

/**
 * `?press=ArrowLeft,5,click:1.5:0.5` plays these: key names or characters, and clicks at world
 * coordinates, and `undo`, `redo`, `restart` and `solve`. With `t`, the last move then stands still that far done, whatever the switch says.
 */
function pressAll(presses, t) {
  for (const press of presses) {
    const [, x, y] = press.match(/^click:([^:]+):([^:]+)$/) ?? [];
    if (x !== undefined) {
      engine.pointer(0, 0, Number(x), Number(y));
      engine.pointer(2, 0, Number(x), Number(y));
    } else if (['undo', 'redo', 'restart', 'solve'].includes(press)) {
      records.command(press, engine[press]());
    } else if (press) {
      engine.key(KEYS[press] ?? press.codePointAt(0));
    }
    refresh();
  }
  if (t !== null) motion = engine.animMs() > 0 ? { hold: Math.min(1, Math.max(0, Number(t) || 0)) } : null;
}

/**
 * `?gesture=%23board,wheel:%23puzzles,key:u` makes these, after `open`: a left press on the first
 * element a selector finds, a wheel turn over it, or a key to whatever has the focus. The status
 * line then says where the focus is.
 */
function gestures(list) {
  for (const gesture of list) {
    const [, kind, what] = gesture.match(/^(?:(wheel|key):)?(.*)$/);
    const options = { bubbles: true, cancelable: true };
    if (kind === 'key') {
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { ...options, key: what }));
      continue;
    }
    const target = document.querySelector(what);
    const box = target.getBoundingClientRect();
    const at = { ...options, clientX: box.x + box.width / 2, clientY: box.y + box.height / 2 };
    if (kind === 'wheel') {
      target.dispatchEvent(new WheelEvent('wheel', { ...at, deltaY: 1 }));
    } else {
      const press = { ...at, pointerId: 1, pointerType: 'mouse', button: 0 };
      target.dispatchEvent(new PointerEvent('pointerdown', press));
      target.dispatchEvent(new PointerEvent('pointerup', press));
      if (target !== canvas) target.click();
    }
  }
  const held = document.activeElement;
  showStatus(`focus: ${held === document.body ? 'none' : held.id || held.textContent}`);
}

/**
 * `?frames=60` times that many frames of the view, each panned a little further (a solid is turned too), and puts the mean
 * milliseconds in the status line and the console: the engine's part, and the rest up to the
 * finished pixels (one is read back). Needs a real clock: `scripts/shot.py --time`.
 */
function timeFrames(count) {
  let inEngine = 0;
  const parts = ['draw', 'paintTiles', 'drawOver', 'paintSolid', 'drawOverSolid'];
  for (const name of parts) {
    const real = engine[name];
    if (!real) continue;
    engine[name] = (...args) => {
      const from = performance.now();
      const result = real.apply(engine, args);
      inEngine += performance.now() - from;
      return result;
    };
  }
  const frame = () => {
    const from = performance.now();
    render();
    ctx.getImageData(0, 0, 1, 1);
    return performance.now() - from;
  };
  const first = frame();
  inEngine = 0;
  const all = [];
  for (let i = 0; i < count; i++) {
    view.ox += (i % 20 < 10 ? 1.3 : -1.3) / view.scale;
    view.oy += (i % 14 < 7 ? 0.7 : -0.7) / view.scale;
    if (solid.on) turnBy(5, 2);
    all.push(frame());
  }
  for (const name of parts) delete engine[name];
  const mean = all.reduce((a, b) => a + b, 0) / count;
  const e = inEngine / count;
  const line = `frames: ${mean.toFixed(1)} ms (engine ${e.toFixed(1)}, painting ${(mean - e).toFixed(1)}), longest `
    + `${Math.max(...all).toFixed(1)}, first ${first.toFixed(1)}; ${canvas.width}x${canvas.height} pixels, `
    + `${(view.scale * (window.devicePixelRatio || 1)).toFixed(2)} a cell`;
  showStatus(line);
  console.log(line);
}

async function boot() {
  try {
    engine = await loadEngine();
    tileView = new TileView(engine);
    catalog = engine.catalog();
    applyColours();
  } catch (err) {
    const fatal = $('fatal');
    fatal.textContent = `The puzzle engine could not be loaded: ${err.message}`;
    fatal.hidden = false;
    return;
  }
  spawnWorker();

  buildChooser();
  records = initRecords({ catalog, describe, engine: () => engine, playing: () => current?.puzzle.id, closed: focusBoard });

  new ResizeObserver(resize).observe(canvas);
  resize();

  initScreen(focusBoard);
  initSync(forSync);
  initUpdate(() => !pending);
  const marks = unfinished().then((ids) => ids.forEach((id) => markUnfinished(id, true)));
  // Without an address: the game last on screen.
  const { id, params, seed, made } = location.hash.length > 1 ? parseHash() : parseHash(store.get('efpc.last') ?? '');
  await start(id, params, seed, false, made);
  const pictures = beginIcons(false);

  // For looking at the page without a hand on it (scripts/shot.py --query).
  if (query.has('press') && current) pressAll(query.get('press').split(','), query.get('t'));
  if (query.has('reload')) {
    // Leave and come back as a visitor without an address: what is seen then was saved.
    await saveNow();
    for (const key of ['press', 't', 'reload']) query.delete(key);
    location.replace(`${location.pathname}?${query}`);
    return;
  }
  await marks;
  if (query.has('turn') && solid.on) turnTo(...query.get('turn').split(':').map((degrees) => Number(degrees) * Math.PI / 180));
  if (query.has('zoom') && current) {
    zoomCentre(Number(query.get('zoom')) / view.scale);
    render();
  }
  if (query.has('frames') && current) {
    await pictures;
    timeFrames(Number(query.get('frames')) || 60);
  }
  if (query.get('shot') === 'full' && current) {
    const { canvas: picture } = renderWholeBoard();
    document.body.className = 'shot';
    document.body.prepend(picture);
  } else if (query.get('open') === 'new') {
    openMenu();
  } else if (query.get('open') === 'custom') {
    openMenu();
    showCustom();
  } else if (query.get('open') === 'help') {
    toggleHelp(true);
  } else if (query.get('open') === 'tree') {
    openTree();
  } else if (query.get('open') === 'records') {
    records.open();
  } else if (query.get('open') === 'puzzles') {
    openChooser();
  } else if (query.get('open') === 'full') {
    enterFull();
  }
  if (query.has('gesture')) gestures(query.get('gesture').split(','));
  if (query.has('find')) {
    $('filter').value = query.get('find');
    filterPuzzles();
  }
  if (query.has('time')) {
    await pictures;
    const { total, longest, slowest } = icons.spent;
    showStatus(`icons: ${total.toFixed(0)} ms in all, at most ${longest.toFixed(0)} ms at once (${slowest})`);
  }
}

boot();
