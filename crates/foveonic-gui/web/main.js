// Hosts the interface on one canvas and hands it the files the person chooses.
import init, { controls, folder_chosen, memory_limit_bytes, observe_controls, register_file } from "./pkg/foveonic-gui.js";
import { addFile, attach } from "./event_loop.js";

// The engine waits for the GPU and for file reads by suspending its call
// stack, which needs JSPI. Chromium browsers ship both features.
const missing = [];
if (!("Suspending" in WebAssembly)) missing.push("WebAssembly JSPI");
if (!(await navigator.gpu?.requestAdapter())) missing.push("WebGPU");
if (missing.length) {
  document.getElementById("unsupported").hidden = false;
  document.getElementById("missing").textContent = missing.join(" and ");
  throw new Error(`unsupported browser: no ${missing.join(" or ")}`);
}

// Chosen files appear to the interface under this made-up folder path.
const ROOT = "/chosen";
const PHOTO = /\.x3f$/i;
// Each entry is a file and its path inside the chosen folder.
function choose(name, entries) {
  const folder = `${ROOT}/${name}`;
  for (const [path, file] of entries) {
    if (PHOTO.test(file.name)) register_file(`${folder}/${path}`, addFile(file), file.size, file.lastModified);
  }
  folder_chosen(folder);
}

// Cameras keep photos in subfolders such as DCIM/100SIGMA, so the whole tree
// is registered. An entry the browser will not read is left out.
async function photosWithin(directory, prefix = "") {
  const found = [];
  try {
    for await (const entry of directory.values()) {
      const path = `${prefix}${entry.name}`;
      try {
        if (entry.kind === "directory") found.push(...(await photosWithin(entry, `${path}/`)));
        else if (PHOTO.test(entry.name)) found.push([path, await entry.getFile()]);
      } catch (error) {
        console.warn(`skipped ${path}`, error);
      }
    }
  } catch (error) {
    console.warn(`stopped listing ${prefix || directory.name}`, error);
  }
  return found;
}
// Checks open a folder made in the page's private storage, since nothing can answer the picker for them.
window.foveonicOpenDirectory = async (directory) => choose(directory.name, await photosWithin(directory));

// The interface calls this when its folder button is pressed.
window.foveonicPickFolder = async () => {
  if (!window.showDirectoryPicker) return document.getElementById("files").click();
  const directory = await window.showDirectoryPicker().catch(() => null);
  if (directory) await window.foveonicOpenDirectory(directory);
};
// Browsers without a folder picker, and test drivers, supply files through this input.
document.getElementById("files").addEventListener("change", (event) => choose("files", [...event.target.files].map((file) => [file.name, file])));

// The interface, the engine and every task share this thread. Gaps between
// animation frames show how long they kept the page from responding.
const LONG_GAPS_MS = [50, 100, 250];
window.foveonicFrameGaps = { reset() { this.began = performance.now(); this.longest = 0; this.over = LONG_GAPS_MS.map(() => 0); this.frames = 0; } };
window.foveonicFrameGaps.reset();
let lastFrame = performance.now();
requestAnimationFrame(function tick(now) {
  const gaps = window.foveonicFrameGaps;
  const gap = now - lastFrame;
  lastFrame = now;
  gaps.frames += 1;
  gaps.longest = Math.max(gaps.longest, gap);
  LONG_GAPS_MS.forEach((limit, at) => (gaps.over[at] += gap > limit));
  requestAnimationFrame(tick);
});

const exports = await init();
attach(exports);
// Checks read the module's heap, which grows but never shrinks, so it is its peak.
window.foveonicHeapBytes = () => exports.memory.buffer.byteLength;
window.foveonicMemoryLimit = memory_limit_bytes;
// Checks find controls by label and wait for the photo they opened to show.
window.foveonicObserve = observe_controls;
window.foveonicControls = () => JSON.parse(controls() ?? "null");
window.foveonicReady = true;
