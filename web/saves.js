// Saved games in the browser, one per kind of puzzle: in IndexedDB, or in
// localStorage where there is none. A record is
//   { id, save, desc, open, at, view }
// `save` the engine's bytes, `desc` the puzzle's description if it is small
// enough to keep (it can always be generated again), `open` 1 while unsolved
// (absent once solved, so the index of that name lists the unfinished),
// `at` the time of the last move, `view` the camera.
// Storage that fails is silent: every function then answers as if empty.

const STORE = 'games';
const PREFIX = 'efpc.save.';
/** A description longer than this is not kept. */
export const KEEP_DESC = 256 * 1024;
/** A browser that does not answer in this time (ms) has no storage. */
const PATIENCE = 3000;

function asked(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = request.onblocked = () => reject(request.error);
  });
}

function open() {
  const request = indexedDB.open('efpc', 1);
  request.onupgradeneeded = () => {
    request.result.createObjectStore(STORE, { keyPath: 'id' }).createIndex('open', 'open');
  };
  const late = new Promise((_, reject) => { setTimeout(reject, PATIENCE, new Error('no answer')); });
  return Promise.race([asked(request), late]);
}

/** The database, or null: use localStorage. */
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
  unfinished() {
    return Object.keys(localStorage).filter((key) => key.startsWith(PREFIX)).map((key) => key.slice(PREFIX.length))
      .filter((id) => local.get(id).open);
  },
};

/** The saved game of this kind, or null. */
export async function getSave(id) {
  try {
    const db = await database;
    if (!db) return local.get(id);
    return await asked(db.transaction(STORE).objectStore(STORE).get(id)) ?? null;
  } catch {
    return null;
  }
}

/** Keep a game in place of the one of its kind. Resolves to whether it is kept. */
export async function putSave(record) {
  try {
    const db = await database;
    if (!db) {
      local.put(record);
      return true;
    }
    const change = db.transaction(STORE, 'readwrite');
    change.objectStore(STORE).put(record);
    // The page may be on its way out: do not wait to be told the put is done.
    change.commit?.();
    return await new Promise((resolve) => {
      change.oncomplete = () => resolve(true);
      change.onabort = () => resolve(false);
    });
  } catch {
    return false;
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
    const db = await database;
    if (!db) return local.unfinished();
    return await asked(db.transaction(STORE).objectStore(STORE).index('open').getAllKeys());
  } catch {
    return [];
  }
}
