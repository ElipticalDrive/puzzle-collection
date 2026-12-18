// Moving to a new version of the site without the player's doing anything.
//
// A built site names its version in the index and has a service worker
// (sw.js) holding that version whole. When the host has a newer one, the
// worker fetches it in the background and waits. The page then moves to it
// by reloading, which keeps the game: every move is saved, and a reload
// brings back the game and the view. It does so at once when the player has
// not touched the page yet, or when the page is out of sight; otherwise it
// shows the "Update" button and waits for one of the two.
//
// The source tree served as it is names no version: nothing happens there.

const CHECK_EVERY = 15 * 60 * 1000;

/** `quiet()`: nothing is in the making that a reload would lose. */
export async function initUpdate(quiet) {
  const version = document.querySelector('meta[name="efpc-version"]')?.content;
  const sw = navigator.serviceWorker;
  if (!version || !sw) return;
  const button = document.getElementById('update');
  // A first visit's page is taken over by the worker without a new version being there.
  let controlled = !!sw.controller;
  let waiting = null;
  let touched = false;
  let leaving = false;

  const apply = (force) => { if (waiting && (force || quiet())) waiting.postMessage('activate'); };
  const ready = (worker) => {
    waiting = worker;
    button.hidden = false;
    if (!touched || document.hidden) apply(false);
  };
  button.addEventListener('click', () => apply(true));
  for (const type of ['pointerdown', 'keydown']) {
    addEventListener(type, () => { touched = true; }, { capture: true, once: true });
  }

  // The new worker has taken over, here or from another tab: this page's files are of the old version.
  sw.addEventListener('controllerchange', () => {
    if (!controlled) { controlled = true; return; }
    if (leaving) return;
    leaving = true;
    const go = () => { if (quiet()) location.reload(); else setTimeout(go, 1000); };
    go();
  });

  let registration;
  try {
    registration = await sw.register('sw.js', { updateViaCache: 'none' });
  } catch {
    return;
  }
  const watch = (worker) => worker?.addEventListener('statechange', () => {
    if (worker.state === 'installed' && sw.controller) ready(worker);
  });
  if (registration.waiting && sw.controller) ready(registration.waiting);
  watch(registration.installing);
  registration.addEventListener('updatefound', () => watch(registration.installing));

  // The browser looks for a new worker when the page is opened; a page left open looks itself.
  let checked = Date.now();
  const check = () => {
    if (Date.now() - checked < CHECK_EVERY || navigator.onLine === false) return;
    checked = Date.now();
    registration.update().catch(() => {});
  };
  setInterval(check, CHECK_EVERY);
  document.addEventListener('visibilitychange', () => { if (document.hidden) apply(false); else check(); });
}
