// The service worker of a built site (`cargo xtask pages` and `dist` fill in
// the two constants below; the page registers it only when its index names a
// version).
//
// It keeps one whole version of the site and answers the page from it alone,
// so that a visitor never has a mix of files from two deployments, and the
// site works without a network. A new deployment is fetched whole in the
// background and waits; the page says when to move to it (web/update.js).

const VERSION = 'dev';
const FILES = [];

const SCOPE = self.registration.scope;
const PREFIX = `${SCOPE}#`;
const CACHE = PREFIX + VERSION;
const KNOWN = new Set(FILES);

self.addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    // The version in the address makes it a file no cache on the way has an older copy of.
    await Promise.all(FILES.map(async (file) => {
      const response = await fetch(`${SCOPE}${file}?v=${VERSION}`, { cache: 'no-store' });
      if (!response.ok) throw new Error(`${file}: ${response.status}`);
      await cache.put(SCOPE + file, response);
    }));
  })());
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    for (const name of await caches.keys()) {
      if (name.startsWith(PREFIX) && name !== CACHE) await caches.delete(name);
    }
    await self.clients.claim();
  })());
});

self.addEventListener('message', (event) => {
  if (event.data === 'activate') self.skipWaiting();
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET' || !request.url.startsWith(SCOPE)) return;
  const file = new URL(request.url).pathname.slice(new URL(SCOPE).pathname.length) || 'index.html';
  // Anything else (the server's api/, healthz and sign-in page) is the network's.
  if (!KNOWN.has(file)) return;
  event.respondWith((async () => {
    const cache = await caches.open(CACHE);
    return (await cache.match(SCOPE + file)) ?? fetch(request);
  })());
});
