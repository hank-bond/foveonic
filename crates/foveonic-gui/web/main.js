// Checks the browser before loading anything that needs its features: the
// event loop builds its JSPI wrappers as soon as it is imported.
const missing = [];
if (!("Suspending" in WebAssembly)) missing.push("WebAssembly JSPI");
if (!(await navigator.gpu?.requestAdapter())) missing.push("WebGPU");
if (missing.length) {
  document.getElementById("unsupported").hidden = false;
  document.getElementById("missing").textContent = missing.join(" and ");
} else {
  await import("./app.js");
}

// The service worker keeps the build for instant reloads and offline use.
// Files loaded before it took control are handed to it to keep as well.
if ("serviceWorker" in navigator) {
  const registration = await navigator.serviceWorker.register(new URL("../service_worker.js", import.meta.url));
  await navigator.serviceWorker.ready;
  const loaded = performance.getEntriesByType("resource").map((entry) => entry.name).concat(import.meta.url);
  registration.active.postMessage({ loaded });
}
