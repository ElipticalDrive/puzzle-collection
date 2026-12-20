// The player's own records: one plain JSON record per kind of puzzle, and the
// panel that shows them. In IndexedDB (a database of its own, beside the
// saves), or in localStorage where there is none. A server could take a record
// as it is:
//   { v, id, params, solved, assisted, first, last, time,
//     largest, hardest, fastest: { params: solve }, lastSolve, seen: [] }
// `params` the settings last played, `first`/`last` when, `time` ms played,
// `seen` the games counted ("params/seed"), so that each counts once. A solve is
//   { params, seed, at, ms, moves, undos, solve, cells, level }
// `ms` and `undos` null where not known (the game was begun elsewhere), `solve`
// true if Solve was used in the game: it is counted, but is no best.
//
// A solve is recorded when a game is seen to become solved by the player's own
// moves: not when it is shown solved, nor by undo, redo, the tree or Solve.
// Played time runs while the page is visible and the game unsolved; until it
// is in the record it is kept, with the undos, in localStorage (`efpc.play.ID`).

const STORE = 'puzzles';
const PREFIX = 'efpc.record.';
const NOTE = 'efpc.play.';
/** Bounds of a record: games remembered as counted, and settings with a best time. */
const SEEN = 500;
const TIMES = 40;
/** How often the time played is written down, ms. */
const EVERY = 15000;

const $ = (id) => document.getElementById(id);

function asked(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = request.onblocked = () => reject(request.error);
  });
}

/** The database, or null: use localStorage, for the whole of this visit. */
const database = (async () => {
  try {
    const request = indexedDB.open('efpc-records', 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE, { keyPath: 'id' });
    const late = new Promise((_, reject) => { setTimeout(reject, 10000, new Error('no answer')); });
    return await Promise.race([asked(request), late]);
  } catch {
    return null;
  }
})();

const blank = (id) => ({
  v: 1, id, params: '', solved: 0, assisted: 0, first: null, last: null, time: 0,
  largest: null, hardest: null, fastest: {}, lastSolve: null, seen: [],
});

const localIds = () => Object.keys(localStorage).filter((key) => key.startsWith(PREFIX));

/** Change the record of a kind, in one transaction: another tab may be writing too. */
async function update(id, change) {
  try {
    const db = await database;
    if (!db) {
      const record = JSON.parse(localStorage.getItem(PREFIX + id)) ?? blank(id);
      change(record);
      localStorage.setItem(PREFIX + id, JSON.stringify(record));
      return;
    }
    const transaction = db.transaction(STORE, 'readwrite');
    const games = transaction.objectStore(STORE);
    const request = games.get(id);
    request.onsuccess = () => {
      const record = request.result ?? blank(id);
      change(record);
      games.put(record);
      transaction.commit?.();
    };
  } catch { /* no room: the game goes on */ }
}

async function all() {
  try {
    const db = await database;
    if (!db) return localIds().map((key) => JSON.parse(localStorage.getItem(key)));
    return await asked(db.transaction(STORE).objectStore(STORE).getAll());
  } catch {
    return [];
  }
}

async function clear() {
  try {
    const db = await database;
    if (db) await asked(db.transaction(STORE, 'readwrite').objectStore(STORE).clear());
    localIds().forEach((key) => localStorage.removeItem(key));
  } catch { /* then they stay */ }
}

/** Put a solve among a record's: counted once per game. */
function count(record, key, solve) {
  if (record.seen.includes(key)) return;
  record.seen = [...record.seen, key].slice(-SEEN);
  record.solved += 1;
  record.lastSolve = solve;
  if (solve.solve) {
    record.assisted += 1;
    return;
  }
  const level = (s) => s.level ?? -1;
  const better = (a, b) => !b || (a[0] - b[0] || a[1] - b[1]) > 0;
  const bySize = (s) => s && [s.cells, level(s)];
  const byLevel = (s) => s && [level(s), s.cells];
  if (better(bySize(solve), bySize(record.largest))) record.largest = solve;
  if (solve.level !== null && better(byLevel(solve), byLevel(record.hardest))) record.hardest = solve;
  if (solve.ms === null) return;
  if (!(record.fastest[solve.params]?.ms <= solve.ms)) record.fastest[solve.params] = solve;
  const kept = Object.entries(record.fastest).sort(([, a], [, b]) => b.at - a.at).slice(0, TIMES);
  record.fastest = Object.fromEntries(kept);
}

// ------------------------------------------------------------------ measures

const valuesOf = (params) => Object.fromEntries(params.split(',').filter(Boolean).map((kv) => kv.split('=')));

/** The cells (points, discs ...) of a board: the product of the numbers in the catalogue's size text. */
function cellsOf(puzzle, params) {
  const values = valuesOf(params);
  return [...puzzle.size.matchAll(/\{(.*?)\}/g)].reduce((all, [, expr]) => all * expr.split('+').reduce((sum, term) =>
    sum + term.split('*').reduce((product, f) => product * Number(values[f] ?? f), 1), 0), 1);
}

const difficulty = (puzzle) => puzzle.params.find((spec) => spec.type === 'choice' && spec.label === 'Difficulty');

/** The index of the difficulty, or null for a puzzle without levels. */
function levelOf(puzzle, params) {
  const spec = difficulty(puzzle);
  return spec ? spec.choices.indexOf(valuesOf(params)[spec.key] ?? spec.default) : null;
}

function duration(ms) {
  const s = Math.round(ms / 1000);
  const two = (n) => String(n).padStart(2, '0');
  return s < 3600 ? `${Math.floor(s / 60)}:${two(s % 60)}` : `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`;
}

// -------------------------------------------------------------------- client

/**
 * `engine()` the engine of the moment, `describe(game)` the page's words for a game's settings,
 * `playing()` the id of the puzzle on screen, `closed()` gives the board the focus again.
 */
export function initRecords({ catalog, engine, describe, playing, closed }) {
  /** The game on screen as far as records go. */
  let session = null;

  const keyOf = ({ params, seed }) => `${params}/${seed}`;

  /** A game's key, or its parameters alone, as they are written now: a setting may have been renamed since. */
  function renewed(id, key) {
    const [, params, seed] = key.match(/^([^/]*)(.*)$/s);
    try { return engine().normalize(id, params) + seed; } catch { return key; }
  }

  /** {@link renewed} for all a record is looked up by; of two best times that become one the shorter stays. */
  function renew(record) {
    record.seen = record.seen.map((key) => renewed(record.id, key));
    const fastest = {};
    for (const [key, solve] of Object.entries(record.fastest)) {
      const params = renewed(record.id, key);
      if (!(fastest[params]?.ms <= solve.ms)) fastest[params] = solve;
    }
    record.fastest = fastest;
    return record;
  }

  function begin(game) {
    let note = null;
    try { note = JSON.parse(localStorage.getItem(NOTE + game.puzzle.id)); } catch { /* none */ }
    if (note?.key) note.key = renewed(game.puzzle.id, note.key);
    if (note?.key !== keyOf(game)) {
      // A game with moves but no note was begun elsewhere: its time is not known.
      note = { key: keyOf(game), ms: 0, flushed: 0, undos: 0, solve: false, known: game.saved.at === null };
    }
    return { game, note, since: null, solved: null, epoch: engine().epoch(), played: false, skip: false };
  }

  /** Stop the clock, and start it again if the game is being played. */
  function clock() {
    if (!session) return;
    const now = performance.now();
    if (session.since !== null) session.note.ms += now - session.since;
    session.since = !session.solved && document.visibilityState !== 'hidden' ? now : null;
  }

  /** Write down the time played; a game with no move yet leaves no trace. */
  function flush(force = false) {
    if (!session) return;
    clock();
    const { game, note } = session;
    if (!session.played) return;
    const delta = Math.round(note.ms - note.flushed);
    const due = force || delta >= 1000;
    if (due) note.flushed += delta;
    try { localStorage.setItem(NOTE + game.puzzle.id, JSON.stringify(note)); } catch { /* full */ }
    if (!due) return;
    const now = Date.now();
    update(game.puzzle.id, (record) => {
      record.time += delta;
      record.first ??= now;
      record.last = now;
      record.params = game.params;
    });
  }

  function solved() {
    const { game, note } = session;
    const { puzzle, params, seed } = game;
    let moves = null;
    try { moves = engine().saveInfo(engine().save()).moves; } catch { /* not known, then */ }
    clock();
    const solve = {
      params, seed, at: Date.now(), ms: note.known ? Math.round(note.ms) : null, moves,
      undos: note.known ? note.undos : null, solve: note.solve,
      cells: cellsOf(puzzle, params), level: levelOf(puzzle, params),
    };
    session.played = true;
    flush(true);
    update(puzzle.id, (record) => count(renew(record), keyOf(game), solve));
  }

  /** After anything changed on screen. `held`: a drag is under way, and the game not yet as it will be. */
  function look(game, held) {
    if (session?.game !== game) {
      flush();
      session = begin(game);
    }
    if (held) return;
    const now = engine().flags().solved;
    const first = !session.played && engine().epoch() !== session.epoch;
    if (first) session.played = true;
    const before = session.solved;
    session.solved = now;
    if (now && before === false && !session.skip) solved();
    else if (first) flush(true);
    else if (now !== before) flush();
    session.skip = false;
  }

  /** Before the look at what undo, redo, restart, solve or a step in the tree did: it is no solve. */
  function command(name, changed) {
    if (!session || !changed) return;
    session.skip = true;
    if (name === 'undo') session.note.undos += 1;
    if (name === 'solve') session.note.solve = true;
  }

  document.addEventListener('visibilitychange', () => flush());
  window.addEventListener('pagehide', () => flush());
  setInterval(flush, EVERY);

  // ---------------------------------------------------------------- panel

  const panel = $('records');
  const list = $('records-list');
  const opener = $('records-button');

  function element(tag, text, parent, className) {
    const made = document.createElement(tag);
    if (text !== undefined) made.textContent = text;
    if (className) made.className = className;
    parent?.append(made);
    return made;
  }

  /** The size in words, without a Sudoku's boxes: a narrow column. */
  const sizeOf = (puzzle, params) => describe({ puzzle, params })[0].value.replace(/, boxes .*/, '');

  /** Settings in few words: the size, and the level. */
  function settings(puzzle, params) {
    const size = sizeOf(puzzle, params);
    const spec = difficulty(puzzle);
    return spec ? `${size}, ${spec.choices[levelOf(puzzle, params)] ?? spec.default}` : size;
  }

  function row(puzzle, record) {
    const link = element('a', undefined, list);
    link.href = `#${puzzle.id}`;
    link.dataset.id = puzzle.id;
    element('strong', puzzle.name, link);
    const cell = (label, value, note) => {
      const box = element('span', undefined, link);
      element('small', label, box, 'label');
      element('span', value, box);
      if (note) element('small', note, box);
    };
    const size = (solve) => solve && sizeOf(puzzle, solve.params);
    cell('Solved', String(record.solved), record.assisted && `${record.assisted} with Solve`);
    cell('Largest', size(record.largest) ?? '—');
    const spec = difficulty(puzzle);
    if (!spec) cell('Hardest', '—', 'no difficulty levels');
    else if (record.hardest) cell('Hardest', spec.choices[record.hardest.level], size(record.hardest));
    else cell('Hardest', '—');
    let params = record.params;
    try { params = localStorage.getItem(`efpc.params.${puzzle.id}`) || params; } catch { /* as recorded */ }
    const best = renew(record).fastest[renewed(puzzle.id, params)];
    cell('Best time', best ? duration(best.ms) : '—', settings(puzzle, params));
    cell('Last played', record.last ? new Date(record.last).toLocaleDateString() : '—');
  }

  async function render() {
    const records = await all();
    const rows = records.map((record) => [catalog.find((p) => p.id === record.id), record])
      .filter(([puzzle]) => puzzle)
      .sort(([, a], [, b]) => b.last - a.last);
    const solvedIn = rows.reduce((sum, [, r]) => sum + r.solved, 0);
    const time = rows.reduce((sum, [, r]) => sum + r.time, 0);
    $('records-totals').textContent = rows.length
      ? `${solvedIn} puzzle${solvedIn === 1 ? '' : 's'} solved · ${rows.length} of ${catalog.length} kinds tried · ${duration(time)} played`
      : '';
    $('records-empty').hidden = rows.length > 0;
    $('records-head').hidden = rows.length === 0;
    $('records-clear').hidden = rows.length === 0;
    $('records-clear').parentElement.hidden = rows.length === 0;
    $('records-sure').hidden = true;
    list.replaceChildren();
    for (const [puzzle, record] of rows) row(puzzle, record);
  }

  async function open() {
    flush(true);
    panel.hidden = false;
    opener.setAttribute('aria-expanded', 'true');
    panel.focus();
    await render();
    if (!panel.hidden && panel.contains(document.activeElement)) list.firstElementChild?.focus();
  }

  function close() {
    panel.hidden = true;
    opener.setAttribute('aria-expanded', 'false');
  }

  const leave = () => {
    close();
    closed();
  };

  $('records-close').addEventListener('click', leave);
  $('records-clear').addEventListener('click', () => {
    $('records-clear').hidden = true;
    $('records-sure').hidden = false;
    $('records-keep').focus();
  });
  $('records-keep').addEventListener('click', () => {
    $('records-sure').hidden = true;
    $('records-clear').hidden = false;
    $('records-clear').focus();
  });
  $('records-yes').addEventListener('click', async () => {
    // Time already played is not to come back with the next write.
    if (session) {
      clock();
      session.note.flushed = session.note.ms;
      session.played = false;
      session.epoch = engine().epoch();
    }
    await clear();
    await render();
    $('records-close').focus();
  });
  list.addEventListener('click', (e) => {
    const link = e.target.closest('a');
    if (!link || e.ctrlKey || e.metaKey || e.shiftKey) return;
    // The puzzle on screen stays as it is.
    if (link.dataset.id === playing()) e.preventDefault();
    leave();
  });
  panel.addEventListener('keydown', (e) => {
    const by = { ArrowUp: -1, ArrowDown: 1 }[e.key];
    const at = [...list.children].indexOf(document.activeElement);
    if (!by || at < 0) return;
    e.preventDefault();
    list.children[at + by]?.focus();
  });
  panel.addEventListener('focusout', (e) => {
    if (e.relatedTarget && !e.relatedTarget.closest('#records, #records-button')) close();
  });

  return { look, command, open, close, toggle: () => (panel.hidden ? open() : leave()) };
}
