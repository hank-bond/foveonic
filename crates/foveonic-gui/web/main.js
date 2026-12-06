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
