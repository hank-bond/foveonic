// Makes reloads instant and the page work offline. Files in the build's
// hashed folder never change, so they come from the cache once stored. The
// page itself comes from the network when it can, so a new build is picked up
// on the next load, and from the cache when offline.
const CACHE = "foveonic";
// The build's hashed folder, as `web_build.py` names it, at the start of a path in this scope.
const HASHED = /^([0-9a-f]{16})\//;
const PAGE_ENTRY = /src="\.\/([0-9a-f]{16})\/main\.js"/;

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

const scoped = (url) => (url.startsWith(self.registration.scope) ? url.slice(self.registration.scope.length) : null);

self.addEventListener("fetch", (event) => {
  if (event.request.method !== "GET") return;
  const path = scoped(event.request.url.split(/[?#]/)[0]);
  if (path === "" || path === "index.html") event.respondWith(page(event.request));
  else if (path !== null && HASHED.test(path)) event.respondWith(hashed(event.request));
});

async function page(request) {
  const cache = await caches.open(CACHE);
  try {
    const response = await fetch(request);
    if (response.ok) {
      const text = await response.clone().text();
      await cache.put(self.registration.scope, response.clone());
      await prune(cache, text.match(PAGE_ENTRY)?.[1]);
    }
    return response;
  } catch (error) {
    return (await cache.match(self.registration.scope)) ?? Promise.reject(error);
  }
}

async function hashed(request) {
  const cache = await caches.open(CACHE);
  const stored = await cache.match(request);
  if (stored) return stored;
  const response = await fetch(request);
  if (response.ok) await cache.put(request, response.clone());
  return response;
}

// Removes files of builds the current page no longer loads.
async function prune(cache, folder) {
  if (!folder) return;
  for (const request of await cache.keys()) {
    const path = scoped(request.url);
    const built = path?.match(HASHED)?.[1];
    if (built && built !== folder) await cache.delete(request);
  }
}

// The page sends the files it loaded before this worker controlled it.
self.addEventListener("message", (event) => {
  const urls = event.data?.loaded ?? [];
  event.waitUntil(
    caches.open(CACHE).then((cache) =>
      Promise.all(urls.filter((url) => HASHED.test(scoped(url) ?? "")).map(async (url) => (await cache.match(url)) ?? cache.add(url))),
    ),
  );
});
