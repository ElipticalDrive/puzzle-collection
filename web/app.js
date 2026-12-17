// The page: menus, routing, the camera, and input. It knows nothing about
// any particular puzzle; everything puzzle-specific comes from the engine.

import { loadEngine } from './engine.js';
import { paint, css } from './paint.js';

const $ = (id) => document.getElementById(id);
const canvas = $('board');
const ctx = canvas.getContext('2d', { alpha: false });

let engine = null;
let catalog = [];
/** The game on screen: { puzzle, params, seed }. */
let current = null;
/** Canonical preset strings of the current puzzle, by index. */
let presetParams = [];

// Camera: CSS pixels per world unit, and the world point at the canvas origin.
const view = { scale: 32, ox: 0, oy: 0, fitScale: 32 };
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
    requestAnimationFrame(render);
  }
}

function render() {
  frameQueued = false;
  if (!engine) return;
  const dark = isDark();
  const dpr = window.devicePixelRatio || 1;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = css(engine.background(dark));
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  if (!current) return;
  const s = view.scale * dpr;
  const { cmds, text } = engine.draw(view.ox, view.oy, view.ox + canvas.width / s, view.oy + canvas.height / s, s, dark);
  paint(ctx, cmds, text, s, -view.ox * s, -view.oy * s);
}

function fit() {
  if (!current) return;
  const [w, h] = engine.size();
  const cw = canvas.clientWidth;
  const ch = canvas.clientHeight;
  const margin = Math.min(24, cw * 0.04);
  const scale = Math.max(1e-4, Math.min((cw - 2 * margin) / w, (ch - 2 * margin) / h));
  view.fitScale = scale;
  view.scale = Math.min(scale, 72);
  view.ox = w / 2 - cw / (2 * view.scale);
  view.oy = h / 2 - ch / (2 * view.scale);
  requestRender();
}

function zoomAt(clientX, clientY, factor) {
  const rect = canvas.getBoundingClientRect();
  const px = clientX - rect.left;
  const py = clientY - rect.top;
  const wx = view.ox + px / view.scale;
  const wy = view.oy + py / view.scale;
  view.scale = Math.min(MAX_SCALE, Math.max(view.fitScale * 0.5, view.scale * factor));
  view.ox = wx - px / view.scale;
  view.oy = wy - py / view.scale;
  requestRender();
}

function resize() {
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(canvas.clientWidth * dpr));
  const h = Math.max(1, Math.round(canvas.clientHeight * dpr));
  if (canvas.width === w && canvas.height === h) return;
  // Keep the centre of the view where it was.
  const cx = view.ox + canvas.width / dpr / (2 * view.scale);
  const cy = view.oy + canvas.height / dpr / (2 * view.scale);
  canvas.width = w;
  canvas.height = h;
  view.ox = cx - canvas.clientWidth / (2 * view.scale);
  view.oy = cy - canvas.clientHeight / (2 * view.scale);
  if (current) {
    const [bw, bh] = engine.size();
    view.fitScale = Math.max(1e-4, Math.min(canvas.clientWidth / bw, canvas.clientHeight / bh));
  }
  render();
}

// ------------------------------------------------------------- generation

let worker = null;
let jobCounter = 0;
/** The generation in flight: { job, resolve, reject }. */
let pending = null;

class Cancelled extends Error {}

// `?noworker` generates on the page's own thread instead: the fallback for
// browsers without module workers, and what scripts/shot.py uses.
const useWorker = !new URLSearchParams(location.search).has('noworker');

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
  return `#${game.puzzle.id}/${game.params}/${encodeURIComponent(game.seed)}`;
}

function parseHash() {
  const [id, params, seed] = location.hash.replace(/^#/, '').split('/');
  return { id: id || null, params: params ? decodeURIComponent(params) : null, seed: seed ? decodeURIComponent(seed) : null };
}

/** Generate and show a game. Missing params fall back to the last used, missing seed to a random one. */
async function start(id, params, seed) {
  const puzzle = catalog.find((p) => p.id === id) || catalog[0];
  let canonical;
  try {
    canonical = engine.normalize(puzzle.id, params ?? store.get(`efpc.params.${puzzle.id}`) ?? '');
  } catch {
    canonical = engine.normalize(puzzle.id, '');
  }
  const game = { puzzle, params: canonical, seed: seed || randomSeed() };

  const busyTimer = setTimeout(() => { $('busy').hidden = false; }, 150);
  let desc;
  try {
    desc = await generate(puzzle.id, game.params, game.seed);
    engine.load(puzzle.id, desc);
  } catch (err) {
    if (err instanceof Cancelled) return;
    clearTimeout(busyTimer);
    $('busy').hidden = true;
    showStatus(`Could not create this puzzle: ${err.message}`, 'error');
    return;
  } finally {
    clearTimeout(busyTimer);
  }
  $('busy').hidden = true;

  current = game;
  store.set(`efpc.params.${puzzle.id}`, game.params);
  store.set('efpc.last', puzzle.id);
  history.replaceState(null, '', hashFor(game));
  showPuzzle();
  fit();
  refresh();
}

function showPuzzle() {
  const { puzzle, params } = current;
  document.title = `${puzzle.name} · Elijah Furrer's Puzzle Collection`;
  $('title').textContent = puzzle.name;
  $('blurb').textContent = puzzle.blurb;
  $('help').textContent = puzzle.help;
  for (const link of $('puzzles').children) {
    if (link.dataset.id === puzzle.id) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  }

  // Presets.
  const select = $('preset');
  select.replaceChildren();
  presetParams = puzzle.presets.map((p) => engine.normalize(puzzle.id, p.params));
  puzzle.presets.forEach((preset, i) => {
    select.append(new Option(preset.name, String(i)));
  });
  select.append(new Option('Custom…', 'custom'));
  const match = presetParams.indexOf(params);
  select.value = match >= 0 ? String(match) : 'custom';

  // Custom form.
  const values = Object.fromEntries(params.split(',').map((kv) => kv.split('=')));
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
      input.required = true;
    }
    input.name = spec.key;
    input.value = values[spec.key] ?? spec.default;
    label.append(input);
    fields.append(label);
  }
  $('seed').value = '';
  $('custom').hidden = true;
  $('custom-error').textContent = '';

  // Tools.
  const tools = engine.tools();
  const bar = $('tools');
  bar.replaceChildren();
  bar.hidden = tools.length === 0;
  tools.forEach((tool, i) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = tool.label;
    if (tool.color !== null) {
      button.dataset.color = '';
      button.style.background = css(tool.color);
    }
    button.addEventListener('click', () => {
      engine.setTool(i);
      refresh();
    });
    bar.append(button);
  });
}

function showStatus(text, kind) {
  const status = $('status');
  status.textContent = text;
  status.className = kind || '';
}

/** Bring every control in line with the engine after anything changed. */
function refresh() {
  if (!current) return;
  const flags = engine.flags();
  $('undo').disabled = !flags.canUndo;
  $('redo').disabled = !flags.canRedo;
  $('restart').disabled = !flags.canUndo;
  $('solve').disabled = flags.solved;
  showStatus((flags.solved ? 'Solved! ' : '') + engine.status(), flags.solved ? 'solved' : '');
  const tool = engine.tool();
  Array.from($('tools').children).forEach((button, i) => {
    button.setAttribute('aria-pressed', String(i === tool));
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
/** Two fingers down: the gesture's starting state. */
let pinch = null;
/** One finger down, not yet known to be a tap, a drag or a long press. */
let touch = null;
let spaceHeld = false;

function send(kind, button, clientX, clientY) {
  const [x, y] = worldAt(clientX, clientY);
  return engine.pointer(kind, button, x, y);
}

function endStroke(clientX, clientY) {
  if (!stroke) return;
  send(2, stroke.button, clientX, clientY);
  stroke = null;
  refresh();
}

function dropTouch() {
  if (touch) clearTimeout(touch.timer);
  touch = null;
}

function pinchState() {
  const [a, b] = Array.from(pointers.values());
  return { d: Math.hypot(a.x - b.x, a.y - b.y) || 1, mx: (a.x + b.x) / 2, my: (a.y + b.y) / 2 };
}

canvas.addEventListener('pointerdown', (e) => {
  if (!current) return;
  canvas.focus({ preventScroll: true });
  canvas.setPointerCapture(e.pointerId);
  pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });

  if (e.pointerType === 'touch') {
    if (pointers.size === 2) {
      dropTouch();
      endStroke(e.clientX, e.clientY);
      const rect = canvas.getBoundingClientRect();
      const p = pinchState();
      pinch = { ...p, scale: view.scale, wx: view.ox + (p.mx - rect.left) / view.scale, wy: view.oy + (p.my - rect.top) / view.scale };
    } else if (pointers.size === 1) {
      const t = { id: e.pointerId, x: e.clientX, y: e.clientY, moved: false, fired: false, timer: 0 };
      t.timer = setTimeout(() => {
        // Press and hold: a right-click.
        t.fired = true;
        if (navigator.vibrate) navigator.vibrate(12);
        send(0, 1, t.x, t.y);
        send(2, 1, t.x, t.y);
        refresh();
      }, 450);
      touch = t;
    }
    return;
  }

  if (e.button === 1 || (e.button === 0 && spaceHeld)) {
    pan = { id: e.pointerId, x: e.clientX, y: e.clientY };
    canvas.classList.add('panning');
    e.preventDefault();
    return;
  }
  if (stroke || (e.button !== 0 && e.button !== 2)) return;
  stroke = { id: e.pointerId, button: e.button === 2 ? 1 : 0 };
  if (send(0, stroke.button, e.clientX, e.clientY)) refresh();
});

canvas.addEventListener('pointermove', (e) => {
  const p = pointers.get(e.pointerId);
  if (!p) return;
  p.x = e.clientX;
  p.y = e.clientY;

  if (pinch) {
    if (pointers.size < 2) return;
    const rect = canvas.getBoundingClientRect();
    const now = pinchState();
    view.scale = Math.min(MAX_SCALE, Math.max(view.fitScale * 0.5, pinch.scale * now.d / pinch.d));
    view.ox = pinch.wx - (now.mx - rect.left) / view.scale;
    view.oy = pinch.wy - (now.my - rect.top) / view.scale;
    requestRender();
    return;
  }
  if (pan && pan.id === e.pointerId) {
    view.ox -= (e.clientX - pan.x) / view.scale;
    view.oy -= (e.clientY - pan.y) / view.scale;
    pan.x = e.clientX;
    pan.y = e.clientY;
    requestRender();
    return;
  }
  if (touch && touch.id === e.pointerId && !touch.moved && !touch.fired) {
    if (Math.hypot(e.clientX - touch.x, e.clientY - touch.y) < 8) return;
    // The finger travelled: this is a drag with the left button.
    clearTimeout(touch.timer);
    touch.moved = true;
    stroke = { id: e.pointerId, button: 0 };
    send(0, 0, touch.x, touch.y);
  }
  if (stroke && stroke.id === e.pointerId) {
    // Fast drags skip pixels between events; replay the points in between.
    const events = e.getCoalescedEvents ? e.getCoalescedEvents() : [];
    let changed = false;
    for (const c of events.length ? events : [e]) {
      if (send(1, stroke.button, c.clientX, c.clientY)) changed = true;
    }
    if (changed) refresh();
  }
});

function pointerEnd(e) {
  if (!pointers.delete(e.pointerId)) return;
  if (pinch) {
    if (pointers.size === 0) pinch = null;
    return;
  }
  if (pan && pan.id === e.pointerId) {
    pan = null;
    canvas.classList.remove('panning');
    return;
  }
  if (touch && touch.id === e.pointerId) {
    const tap = !touch.moved && !touch.fired && e.type === 'pointerup';
    const { x, y } = touch;
    dropTouch();
    if (tap) {
      send(0, 0, x, y);
      send(2, 0, x, y);
      refresh();
      return;
    }
  }
  if (stroke && stroke.id === e.pointerId) endStroke(e.clientX, e.clientY);
}

canvas.addEventListener('pointerup', pointerEnd);
canvas.addEventListener('pointercancel', pointerEnd);
canvas.addEventListener('contextmenu', (e) => e.preventDefault());
canvas.addEventListener('auxclick', (e) => e.preventDefault());
canvas.addEventListener('mousedown', (e) => {
  // Stop the browser's middle-button autoscroll.
  if (e.button === 1) e.preventDefault();
});

canvas.addEventListener('wheel', (e) => {
  if (!current) return;
  e.preventDefault();
  const unit = e.deltaMode === 1 ? 0.05 : e.deltaMode === 2 ? 1 : 0.0015;
  zoomAt(e.clientX, e.clientY, Math.exp(-e.deltaY * unit));
}, { passive: false });

const KEYS = { ArrowLeft: 1, ArrowUp: 2, ArrowRight: 3, ArrowDown: 4, Backspace: 8, Delete: 8, Enter: 13 };

window.addEventListener('keydown', (e) => {
  const target = e.target instanceof Element ? e.target : null;
  if (target && target.closest('input, select, textarea')) return;
  const onControl = target && target.closest('button, a, summary');

  if (e.code === 'Space') {
    if (onControl) return;
    spaceHeld = true;
    e.preventDefault();
    return;
  }
  if (!current) return;
  if (e.ctrlKey || e.metaKey) {
    const k = e.key.toLowerCase();
    if (k === 'z' || k === 'y') {
      e.preventDefault();
      if (k === 'y' || e.shiftKey) engine.redo();
      else engine.undo();
      refresh();
    }
    return;
  }
  if (e.altKey || (onControl && e.key === 'Enter')) return;
  const code = KEYS[e.key] ?? (Array.from(e.key).length === 1 ? e.key.codePointAt(0) : null);
  if (code === null) return;
  if (engine.key(code)) {
    e.preventDefault();
    refresh();
  } else if (code <= 4 && target === canvas) {
    e.preventDefault();
  }
});

window.addEventListener('keyup', (e) => {
  if (e.code === 'Space') spaceHeld = false;
});
window.addEventListener('blur', () => { spaceHeld = false; });

// --------------------------------------------------------------- controls

$('new').addEventListener('click', () => current && start(current.puzzle.id, current.params));
$('undo').addEventListener('click', () => { engine.undo(); refresh(); });
$('redo').addEventListener('click', () => { engine.redo(); refresh(); });
$('restart').addEventListener('click', () => { engine.restart(); refresh(); });
$('solve').addEventListener('click', () => { engine.solve(); refresh(); });
$('fit').addEventListener('click', fit);
$('cancel').addEventListener('click', () => {
  cancelGeneration();
  $('busy').hidden = true;
});

$('share').addEventListener('click', async () => {
  const button = $('share');
  try {
    await navigator.clipboard.writeText(location.href);
    button.textContent = 'Copied';
  } catch {
    button.textContent = 'Copy failed';
  }
  setTimeout(() => { button.textContent = 'Copy link'; }, 1500);
});

$('preset').addEventListener('change', () => {
  const value = $('preset').value;
  if (value === 'custom') {
    $('custom').hidden = false;
    const first = $('fields').querySelector('input, select');
    if (first) first.focus();
  } else {
    $('custom').hidden = true;
    start(current.puzzle.id, presetParams[Number(value)]);
  }
});

$('custom').addEventListener('submit', (e) => {
  e.preventDefault();
  const parts = Array.from($('fields').querySelectorAll('input, select'), (input) => `${input.name}=${input.value}`);
  try {
    const params = engine.normalize(current.puzzle.id, parts.join(','));
    start(current.puzzle.id, params, $('seed').value.trim() || null);
  } catch (err) {
    $('custom-error').textContent = err.message;
  }
});

$('custom-cancel').addEventListener('click', () => {
  $('custom').hidden = true;
  const match = presetParams.indexOf(current.params);
  $('preset').value = match >= 0 ? String(match) : 'custom';
});

$('theme').addEventListener('click', () => {
  const next = isDark() ? 'light' : 'dark';
  document.documentElement.dataset.theme = next;
  store.set('efpc.theme', next);
  requestRender();
});
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', requestRender);

$('menu').addEventListener('click', () => document.body.classList.toggle('drawer'));
$('puzzles').addEventListener('click', () => document.body.classList.remove('drawer'));
$('stage').addEventListener('pointerdown', () => document.body.classList.remove('drawer'));

window.addEventListener('hashchange', () => {
  const { id, params, seed } = parseHash();
  if (current && location.hash === hashFor(current)) return;
  start(id, params, seed);
});

// ------------------------------------------------------------------- boot

async function boot() {
  try {
    engine = await loadEngine();
    catalog = engine.catalog();
  } catch (err) {
    const fatal = $('fatal');
    fatal.textContent = `The puzzle engine could not be loaded: ${err.message}`;
    fatal.hidden = false;
    return;
  }
  spawnWorker();

  const nav = $('puzzles');
  for (const puzzle of catalog) {
    const link = document.createElement('a');
    link.href = `#${puzzle.id}`;
    link.dataset.id = puzzle.id;
    link.textContent = puzzle.name;
    link.title = puzzle.blurb;
    nav.append(link);
  }

  new ResizeObserver(resize).observe(canvas);
  resize();

  const { id, params, seed } = parseHash();
  await start(id || store.get('efpc.last'), params, seed);
}

boot();
