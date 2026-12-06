// Makes reloads instant and the page work offline. Files in the build's
// hashed folder never change, so they come from the cache once stored. The
// page itself comes from the network when it can, so a new build is picked up
// on the next load, and from the cache when offline.
const CACHE = "foveonic";
// The build's hashed folder, as `web_build.py` names it (DIGEST_CHARACTERS long), at the start of a path in this scope.
const HASHED = /^([0-9a-f]{16})\//;
const PAGE_ENTRY = /src="\.\/([0-9a-f]{16})\/main\.js"/;

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

const scoped = (url) => (url.startsWith(self.registration.scope) ? url.slice(self.registration.scope.length) : null);

self.addEventListener("fetch", (event) => {
  if (event.request.method !== "GET") return;
  const path = scoped(event.request.url.split(/[?#]/)[0]);
  if (path === "" || path === "index.html") event.respondWith(page(event));
  else if (path !== null && HASHED.test(path)) event.respondWith(hashed(event));
});

// Storing never holds up or fails a response; it finishes in the background.
const store = (event, work) => event.waitUntil(work.catch((error) => console.warn("could not cache", error)));

async function page(event) {
  let response;
  try {
    // Past the HTTP cache too, so a new build is seen on the next load.
    response = await fetch(event.request.url, { cache: "no-cache" });
  } catch {
    response = null;
  }
  if (!response?.ok) return (await caches.match(self.registration.scope)) ?? response ?? Response.error();
  const kept = response.clone();
  store(event, (async () => {
    const cache = await caches.open(CACHE);
    await cache.put(self.registration.scope, kept.clone());
    await prune(cache, (await kept.text()).match(PAGE_ENTRY)?.[1]);
  })());
  return response;
}

async function hashed(event) {
  const stored = await caches.match(event.request);
  if (stored) return stored;
  const response = await fetch(event.request);
  if (response.ok) {
    const kept = response.clone();
    store(event, caches.open(CACHE).then((cache) => cache.put(event.request, kept)));
  }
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

// The page sends the files it loaded before this worker controlled it, and the
// page itself is kept too, so the first visit already works offline.
self.addEventListener("message", (event) => {
  const urls = (event.data?.loaded ?? []).filter((url) => HASHED.test(scoped(url) ?? "")).concat(self.registration.scope);
  store(event, caches.open(CACHE).then((cache) =>
    Promise.all(urls.map(async (url) => (await cache.match(url)) ?? cache.add(url)))));
});
