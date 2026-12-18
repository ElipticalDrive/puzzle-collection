// Progress on the server, for a player who signed in: the saves of saves.js,
// sent after they are kept in the browser and fetched when a puzzle is opened.
// The browser's save stays the one that counts while a request is under way or
// fails; nothing here holds up play.
//
// For each kind the browser remembers the time of the server's save that its
// own one came from (the base). From the three times follows who has moves the
// other lacks:
//   local = base     nothing new here: the server's save is taken
//   server = base    nothing new there: the local save is sent
//   neither          both were played: the later one wins, the other is kept
//                    beside it (id + OTHER) for "Restore the other version"

import { OTHER, aside, dropSave, getSave, putSave, savedIds } from './saves.js';

const $ = (id) => document.getElementById(id);
const SYNCED = 'efpc.synced';
/** How long after a move the save is sent; moves made meanwhile go with it (ms). */
const SEND_DELAY = 4000;
/** Opening a puzzle waits this long for the server, then goes on with the local save (ms). */
const PATIENCE = 2500;
const RETRY = { first: 15000, most: 300000 };
/** What a browser still sends for a page that is gone. */
const KEEPALIVE_MAX = 60000;

/** What the page offers: see `initSync`. */
let page = null;
/** The server's /api/config, and the account signed in (a short mark, not a name) or null. */
let config = null;
let account = null;
/** After a request without an answer, opening a puzzle does not wait for the server until then. */
let silentUntil = 0;
let retryDelay = RETRY.first;

// ------------------------------------------------------------------ bases

/** { owner, at: { id: base } }: the account the local saves belong to, and the bases. */
let synced = { owner: null, at: {} };

function readSynced() {
  // Read anew each time: another tab may have written it.
  try { synced = JSON.parse(localStorage.getItem(SYNCED)) ?? synced; } catch { /* this tab's own will do */ }
  return synced;
}

function writeSynced(next) {
  synced = next;
  try { localStorage.setItem(SYNCED, JSON.stringify(next)); } catch { /* known to this tab only */ }
}

const baseOf = (id) => readSynced().at[id] ?? 0;

function setBase(id, at) {
  const { owner, at: bases } = readSynced();
  if (bases[id] !== at) writeSynced({ owner, at: { ...bases, [id]: at } });
}

// --------------------------------------------------------------- requests

async function call(method, path, { headers, ...options } = {}) {
  let response;
  try {
    response = await fetch(`api/${path}`, {
      method, cache: 'no-store', signal: AbortSignal.timeout(20000), ...options, headers: { 'x-efpc': '1', ...headers },
    });
  } catch (err) {
    silentUntil = Date.now() + RETRY.first;
    throw err;
  }
  silentUntil = 0;
  if (response.status === 401 && account) {
    account = null;
    showAccount();
  }
  return response;
}

/** The server's save as a record, or null if it is of no use to this engine. */
async function recordOf(id, response) {
  const record = { id, save: new Uint8Array(await response.arrayBuffer()), at: Number(response.headers.get('x-efpc-at')) };
  if (response.headers.get('x-efpc-open') === '1') record.open = 1;
  return page.usable(record) ? record : null;
}

// --------------------------------------------------------------- settling

/** The other version (saves.js, `aside`) as the game of its kind again. */
function restored({ wasOpen, from, ...record }, id, at) {
  const back = { ...record, id, at };
  if (wasOpen) back.open = 1;
  return back;
}

/**
 * The server holds another save than the one here: decide which is the game of its kind, and return
 * it. A game being played is not taken off the screen: it then wins whatever the time.
 */
async function settle(id, theirs, playing) {
  const local = await getSave(id);
  const base = baseOf(id);
  if (local && (local.at === theirs.at || theirs.at === base)) return local;
  const both = local && local.at !== base;
  if (both && (playing || local.at > theirs.at)) {
    // Only once theirs is safe here may ours take its place there.
    if (await putSave(aside(theirs, 'server'))) {
      setBase(id, theirs.at);
      showVersions(id);
      schedule(id);
    }
    return local;
  }
  const kept = await (both ? putSave(theirs, aside(local, 'here')) : putSave(theirs));
  if (!kept) return local ?? theirs;
  jobOf(id).record = null;
  setBase(id, theirs.at);
  page.mark(id, Boolean(theirs.open));
  return theirs;
}

async function newest(id, signal) {
  const local = await getSave(id);
  const response = await call('GET', `saves/${id}${local ? `?not=${local.at}` : ''}`, { signal });
  if (response.status === 304) setBase(id, local.at);
  if (response.status !== 200) return local;
  const theirs = await recordOf(id, response);
  // Too late: the page went on with the local save.
  signal.throwIfAborted();
  return theirs ? settle(id, theirs, false) : local;
}

/** The saved game of this kind, or null: the newer of the browser's and the server's. */
export async function latest(id) {
  await ready;
  if (account && Date.now() >= silentUntil) {
    try {
      return await newest(id, AbortSignal.timeout(PATIENCE));
    } catch { /* the local one, then */ }
  }
  return getSave(id);
}

// ---------------------------------------------------------------- sending

/** Per kind: { record: not sent yet, timer, busy: the request under way }. */
const jobs = new Map();

function jobOf(id) {
  if (!jobs.has(id)) jobs.set(id, { record: null, timer: 0, busy: null });
  return jobs.get(id);
}

function schedule(id, delay = SEND_DELAY) {
  const job = jobOf(id);
  if (!job.timer && account) job.timer = setTimeout(push, delay, id);
}

/** Send what is new of a kind. One request at a time: what comes up meanwhile goes after it. */
function push(id) {
  const job = jobOf(id);
  clearTimeout(job.timer);
  job.timer = 0;
  if (!account) return Promise.resolve();
  job.busy ??= send(id, job).catch(() => null).then((again) => {
    job.busy = null;
    if (again !== null || job.record) schedule(id, again ?? SEND_DELAY);
  });
  return job.busy;
}

/** Resolves to the ms after which to try again, if that is needed. */
async function send(id, job) {
  const record = job.record ?? await getSave(id);
  job.record = null;
  if (!record || record.at === baseOf(id)) return null;
  if (record.save.length > config.saveMax) {
    showNote('One game is too long to be kept on the server. It is kept in this browser.');
    return null;
  }
  const later = (delay) => {
    job.record ??= record;
    showNote('Some moves are not on the server yet. They will be sent again.');
    return delay;
  };
  let response;
  try {
    response = await call('PUT', `saves/${id}`, {
      body: record.save,
      keepalive: document.visibilityState === 'hidden' && record.save.length < KEEPALIVE_MAX,
      headers: { 'x-efpc-at': record.at, 'x-efpc-open': record.open ? 1 : 0, 'x-efpc-replaces': baseOf(id) },
    });
    if (response.status === 409) {
      // Nobody is playing on a page out of sight, nor can its board be changed: `lookAgain` or the
      // next visit decides.
      if (document.visibilityState === 'hidden' && page.playing(id)) return later(RETRY.most);
      const got = await call('GET', `saves/${id}`);
      if (got.status !== 200) return later(SEND_DELAY);
      const at = Number(got.headers.get('x-efpc-at'));
      const theirs = await recordOf(id, got);
      if (theirs) await settle(id, theirs, page.playing(id));
      else setBase(id, at);
      // Settled: ours may go now, if it is ours that stays. Else this browser has no room for both.
      return baseOf(id) === at ? 0 : later(RETRY.most);
    }
  } catch {
    response = null;
  }
  if (!response || response.status >= 500) {
    const delay = retryDelay;
    retryDelay = Math.min(RETRY.most, 2 * retryDelay);
    return later(delay);
  }
  if (response.status === 429) return later(60000);
  retryDelay = RETRY.first;
  if (response.ok) {
    setBase(id, record.at);
    showNote('');
  } else if (response.status !== 401) {
    // Too much of something. The next move tries again.
    showNote(`Not kept on the server: ${await response.text()}.`);
  }
  return null;
}

/** The browser has kept this record. `first`: it is a new game, in place of the one before. */
export async function saved(record, first) {
  if (first) {
    await dropSave(record.id + OTHER);
    showVersions(record.id);
  }
  if (!account) return;
  jobOf(record.id).record = record;
  // A page going out of sight may not come back.
  if (document.visibilityState === 'hidden') push(record.id);
  else schedule(record.id);
}

/** Send at once all that waits. */
function flush() {
  return Promise.all([...jobs].filter(([, job]) => job.timer || job.busy).map(([id, job]) => (job.timer ? push(id) : job.busy)));
}

// --------------------------------------------------------- the two versions

/** Show the control for the other version if this kind, the one on screen, has one. */
export async function showVersions(id) {
  const other = await getSave(id + OTHER);
  if (!page.playing(id)) return;
  $('versions').hidden = !other;
  $('versions').dataset.id = id;
  if (!other) return;
  $('versions-text').textContent = {
    server: 'This game was also played on another device. That version is kept.',
    here: 'This is the later version, from another device. The one played here is kept.',
    before: 'Another game of this puzzle was not finished in this browser. It is kept.',
    tab: 'This puzzle was also played in another tab. That version is kept.',
  }[other.from];
}

/** The two versions change places. The one brought back counts as the latest, on every device. */
async function swapVersions() {
  const { id } = $('versions').dataset;
  $('restore').disabled = true;
  try {
    await page.leave();
    const [mine, other] = [await getSave(id), await getSave(id + OTHER)];
    if (mine && other) {
      const from = { server: 'here', here: 'server', before: 'before', tab: 'tab' }[other.from];
      const back = restored(other, id, Math.max(Date.now(), mine.at + 1, other.at + 1));
      if (await putSave(back, aside(mine, from))) await saved(back, false);
    }
    await page.reopen(id);
  } finally {
    $('restore').disabled = false;
  }
}

// ---------------------------------------------------------------- account

function showNote(text) {
  $('account-note').textContent = text;
}

function showAccount() {
  $('account').hidden = false;
  $('sign-in').hidden = Boolean(account);
  $('signed-in').hidden = !account;
}

/** Sign out; with `remove`, delete what the server has first. */
async function quit(remove) {
  const buttons = [$('sign-out'), $('forget')];
  buttons.forEach((button) => { button.disabled = true; });
  const was = account;
  try {
    if (!remove) await flush();
    // Nothing may be sent after the deletion: that would bring the account back.
    account = null;
    await Promise.all([...jobs.values()].map((job) => job.busy));
    for (const path of remove ? ['saves', 'session'] : ['session']) {
      const response = await call('DELETE', path);
      if (!response.ok && response.status !== 401) throw new Error(await response.text());
      // Who signs in next starts with what is in this browser.
      if (path === 'saves') writeSynced({ owner: null, at: {} });
    }
    for (const job of jobs.values()) clearTimeout(job.timer);
    jobs.clear();
    showNote('');
  } catch {
    account = was;
    showNote('The server did not answer. Try again.');
  }
  buttons.forEach((button) => { button.disabled = false; });
  showAccount();
}

/** Compare everything once, after arriving: send what is only here, mark what is only there. */
async function compareAll() {
  const response = await call('GET', 'saves');
  if (!response.ok) return;
  const theirs = new Map((await response.json()).map((entry) => [entry.id, entry]));
  const unsent = [];
  for (const id of await savedIds()) {
    const { at } = await getSave(id) ?? {};
    const entry = theirs.get(id);
    const news = at !== baseOf(id);
    if (entry?.at === at) setBase(id, at);
    else if (news) unsent.push(id);
    if (entry && (entry.at === at || (news && at > entry.at))) theirs.delete(id);
  }
  for (const { id, open } of theirs.values()) page.mark(id, open);
  for (const id of unsent) await push(id);
}

async function connect() {
  let response;
  try {
    response = await fetch('api/config', { cache: 'no-store', signal: AbortSignal.timeout(PATIENCE) });
  } catch {
    setTimeout(connect, RETRY.first);
    return;
  }
  // Another host of these files has no such address.
  config = response.ok ? await response.json().catch(() => null) : null;
  if (!config?.signIn) return;
  account = config.account;
  if (account) {
    const { owner } = readSynced();
    if (owner !== account) {
      // The saves here are another player's, who has them on the server: not news to this one.
      const at = {};
      if (owner) for (const id of await savedIds()) at[id] = (await getSave(id))?.at;
      writeSynced({ owner: account, at });
    }
    compareAll().catch(() => setTimeout(() => compareAll().catch(() => {}), RETRY.first));
  }
  showAccount();
}

/** Back on a page left open: go on from where another device got to. (Another tab: app.js, `takeNewer`.) */
async function lookAgain() {
  const before = page.shown();
  if (!account || !before) return;
  const { id } = before;
  const there = await call('GET', `saves/${id}?not=${before.at}`);
  const here = await getSave(id);
  const now = page.shown();
  const news = here?.at === before.at && there.status === 200 && Number(there.headers.get('x-efpc-at')) !== baseOf(id);
  if (!news || now?.id !== id || now.at !== before.at) return;
  // Off the screen first: a move on the old board would be saved over the new one.
  await page.leave();
  await page.reopen(id);
}

let connected;
/** Resolves once it is known whether someone is signed in. */
const ready = new Promise((resolve) => { connected = resolve; });

/**
 * `offers`: usable(record) whether the engine can read it; mark(id, on) the dot in the menu;
 * playing(id) whether that kind is on screen or about to be; shown() the saved game on screen,
 * without moves not yet saved, as { id, at }, or null; leave() saves the game on screen and takes
 * it off; reopen(id) shows the saved game of a kind.
 */
export function initSync(offers) {
  page = offers;
  $('restore').addEventListener('click', swapVersions);
  $('sign-out').addEventListener('click', () => quit(false));
  $('forget').addEventListener('click', () => {
    if (confirm('Delete your saved progress on the server? What is in this browser stays. You will be signed out.')) quit(true);
  });
  window.addEventListener('online', () => {
    silentUntil = 0;
    flush();
  });
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') flush();
    else lookAgain().catch(() => {});
  });
  connect().catch(() => {}).then(connected);
}
