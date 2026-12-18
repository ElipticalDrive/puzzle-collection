// Saved games in the browser, one per kind of puzzle: in IndexedDB, or in
// localStorage where there is none. A record is
//   { id, save, desc, open, at, first, view }
// `save` the engine's bytes, `desc` the puzzle's description if it is small
// enough to keep (it can always be generated again), `open` 1 while unsolved
// (absent once solved, so the index of that name lists the unfinished),
// `at` the time of the last move, `first` that of the first save of the same
// game (absent if it is `at`), `over` the `at` of the save it went on from,
// `view` the camera.
//
// Another tab may play the same kind: localStorage holds, per kind, the `at` of
// the newest put (`newestAt`), so that a tab learns at once and cheaply that
// what it shows is not the newest, and `putOver` then keeps the other game.
//
// Records are also in localStorage for a while where there is IndexedDB: from a
// visit on which it did not answer in time, and from a page that went away
// before its put was done (such a put is often lost; localStorage is written at
// once). The next look at the database moves them there (`adopt`).
// Storage that fails is silent: every function then answers as if empty.

const STORE = 'games';
const PREFIX = 'efpc.save.';
/** After an id: the other version of its game, where two devices went on from one (sync.js). */
export const OTHER = '~other';
/** A description longer than this is not kept. */
export const KEEP_DESC = 256 * 1024;
/** A browser that does not answer in this time (ms) has no database; one that had it before may be slow. */
const PATIENCE = { unknown: 3000, known: 10000 };
const KNOWN = 'efpc.database';
const NEWEST = 'efpc.at.';

/** The `at` of the newest put of a kind by any tab, or null if not known. */
export function newestAt(id) {
  try { return Number(localStorage.getItem(NEWEST + id)) || null; } catch { return null; }
}

function noteNewest({ id, at }) {
  if (id.endsWith(OTHER)) return;
  try { localStorage.setItem(NEWEST + id, at); } catch { /* full: other tabs look less often */ }
}

function asked(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = request.onblocked = () => reject(request.error);
  });
}

async function open() {
  const patience = localStorage.getItem(KNOWN) ? PATIENCE.known : PATIENCE.unknown;
  const request = indexedDB.open('efpc', 1);
  request.onupgradeneeded = () => {
    request.result.createObjectStore(STORE, { keyPath: 'id' }).createIndex('open', 'open');
  };
  const late = new Promise((_, reject) => { setTimeout(reject, patience, new Error('no answer')); });
  const db = await Promise.race([asked(request), late]);
  try { localStorage.setItem(KNOWN, '1'); } catch { /* full: the database is there all the same */ }
  return db;
}

/** The database, or null: use localStorage, for the whole of this visit. */
const database = (async () => {
  try { return await open(); } catch { return null; }
})();

const local = {
  get(id) {
    const record = JSON.parse(localStorage.getItem(PREFIX + id));
    return record && { ...record, save: Uint8Array.from(atob(record.save), (c) => c.charCodeAt(0)) };
  },
  put({ desc, save, ...record }) {
    let text = '';
    for (let i = 0; i < save.length; i += 8192) text += String.fromCharCode(...save.subarray(i, i + 8192));
    localStorage.setItem(PREFIX + record.id, JSON.stringify({ ...record, save: btoa(text) }));
  },
  ids() {
    return Object.keys(localStorage).filter((key) => key.startsWith(PREFIX)).map((key) => key.slice(PREFIX.length));
  },
  unfinished() {
    return local.ids().filter((id) => local.get(id).open);
  },
};

/** The time of the first save of a record's game: the same in two records if one goes on from the other. */
export const firstOf = (record) => record.first ?? record.at;

/**
 * Move what localStorage holds of a kind to the database. Of two saves the later stays; the other is
 * kept beside it if it is another game, unfinished: the player may never have been shown it.
 */
async function adopt(db, id) {
  const ours = local.get(id);
  // Another tab, or another call of this, may have been here.
  if (!ours) return;
  const change = db.transaction(STORE, 'readwrite');
  const done = new Promise((resolve, reject) => {
    change.oncomplete = resolve;
    change.onabort = () => reject(change.error);
  });
  const games = change.objectStore(STORE);
  const request = games.get(id);
  request.onsuccess = () => {
    const theirs = request.result;
    if (theirs && (id.endsWith(OTHER) || theirs.at === ours.at)) return;
    const [later, earlier] = theirs?.at > ours.at ? [theirs, ours] : [ours, theirs];
    if (later === ours) games.put(ours);
    if (!earlier?.open) return;
    if (firstOf(earlier) !== firstOf(later)) games.put(aside(earlier, 'before'));
    // Ours did not go on from theirs: another tab's moves, which the put that was lost would have kept.
    else if (later === ours && ours.over !== undefined && ours.over !== theirs.at) games.put(aside(theirs, 'tab'));
  };
  await done;
  forgetLocal(ours);
}

/** Take a record out of localStorage, if it is still the one there. */
function forgetLocal({ id, at }) {
  try {
    if (local.get(id)?.at === at) localStorage.removeItem(PREFIX + id);
  } catch { /* looked at again next time */ }
}

/** The database with all that is saved in it, or null. */
async function complete() {
  const db = await database;
  if (!db) return db;
  let ids = [];
  try { ids = local.ids(); } catch { /* no localStorage, then */ }
  for (const id of ids) {
    try { await adopt(db, id); } catch { /* next time */ }
  }
  return db;
}

/** A record as the other version of its kind, which is never listed as unfinished. `from`: see sync.js. */
export const aside = ({ open, ...record }, from) => ({ ...record, id: record.id + OTHER, wasOpen: open, from });

/** The saved game of this kind, or null. */
export async function getSave(id) {
  try {
    const db = await complete();
    if (!db) return local.get(id);
    return await asked(db.transaction(STORE).objectStore(STORE).get(id)) ?? null;
  } catch {
    return null;
  }
}

/** By id, the records given to the database that it has not confirmed. */
const pending = new Map();

/** The page may be on its way out: write at once what the database may never finish. */
export function keepPending() {
  for (const record of pending.values()) {
    try {
      local.put(record);
    } catch {
      // No room. The description can be generated again.
      try { local.put({ ...record, desc: undefined }); } catch { /* the database may still do it */ }
    }
  }
}

/**
 * Keep games in place of those of their ids, all or none. Resolves to whether they are kept.
 * The puts are asked for at once: a page that is going may manage that.
 */
export function putSave(...records) {
  return write(records, (games) => records.forEach((record) => games.put(record)));
}

/**
 * Keep a game in place of the one of its kind, which may be another tab's: if `forked` says so of the
 * one there, that one is kept beside it (`aside`, from 'tab'). Resolves to { kept, forked }.
 */
export async function putOver(record, forked) {
  let other = false;
  const kept = await write([record], (games, change) => {
    const request = games.get(record.id);
    request.onsuccess = () => {
      const theirs = request.result;
      other = Boolean(theirs) && forked(theirs);
      if (other) games.put(aside(theirs, 'tab'));
      games.put(record);
      change.commit?.();
    };
    return true;
  }, () => {
    const theirs = local.get(record.id);
    other = Boolean(theirs) && forked(theirs);
    if (other) local.put(aside(theirs, 'tab'));
  });
  return { kept, forked: kept && other };
}

/**
 * One transaction of puts: `ask(games, change)` makes them (true: it commits later by itself).
 * Without a database `before` runs and the records go to localStorage.
 */
async function write(records, ask, before) {
  for (const record of records) {
    pending.set(record.id, record);
    noteNewest(record);
  }
  try {
    const db = await database;
    if (!db) {
      before?.();
      records.forEach(local.put);
      return true;
    }
    const change = db.transaction(STORE, 'readwrite');
    if (!ask(change.objectStore(STORE), change)) change.commit?.();
    const kept = await new Promise((resolve) => {
      change.oncomplete = () => resolve(true);
      change.onabort = () => resolve(false);
    });
    if (kept) records.forEach(forgetLocal);
    return kept;
  } catch {
    return false;
  } finally {
    for (const record of records) if (pending.get(record.id) === record) pending.delete(record.id);
  }
}

/** Forget the game of this id. */
export async function dropSave(id) {
  try {
    const db = await database;
    if (db) await asked(db.transaction(STORE, 'readwrite').objectStore(STORE).delete(id));
    localStorage.removeItem(PREFIX + id);
  } catch { /* then it stays */ }
}

/** The ids of the kinds that hold a game, solved or not. */
export async function savedIds() {
  try {
    const db = await complete();
    const ids = db ? await asked(db.transaction(STORE).objectStore(STORE).getAllKeys()) : local.ids();
    return ids.filter((id) => !id.endsWith(OTHER));
  } catch {
    return [];
  }
}

/** Keep only a new camera, if the game saved is still the one of time `at` (another tab may play it too). */
export async function putView(id, at, view) {
  try {
    const db = await database;
    if (!db) {
      const record = local.get(id);
      if (record?.at === at) local.put({ ...record, view });
      return;
    }
    const games = db.transaction(STORE, 'readwrite').objectStore(STORE);
    const request = games.get(id);
    request.onsuccess = () => {
      if (request.result?.at === at) games.put({ ...request.result, view });
    };
  } catch { /* the camera is not worth a word */ }
}

/** The ids of the kinds that hold an unfinished game. */
export async function unfinished() {
  try {
    const db = await complete();
    if (!db) return local.unfinished();
    return await asked(db.transaction(STORE).objectStore(STORE).index('open').getAllKeys());
  } catch {
    return [];
  }
}
