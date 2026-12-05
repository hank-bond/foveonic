// Spike page: hosts the desktop interface on one canvas and hands it the chosen files.
import init, { folder_chosen, register_file } from "./pkg/foveonic-gui.js";
import { addFile, attach } from "./event_loop.js";

if (!("gpu" in navigator) || !("Suspending" in WebAssembly)) {
  document.body.textContent = "This spike needs WebGPU and WebAssembly JSPI (current desktop Chrome or Edge).";
  throw new Error("unsupported browser");
}

// Chosen files appear to the interface under this made-up folder path.
const ROOT = "/chosen";
function choose(name, files) {
  const folder = `${ROOT}/${name}`;
  for (const file of files) {
    if (/\.x3f$/i.test(file.name)) register_file(`${folder}/${file.name}`, addFile(file), file.size, file.lastModified);
  }
  folder_chosen(folder);
}

// The interface calls this when its folder button is pressed.
window.foveonicPickFolder = async () => {
  if (!window.showDirectoryPicker) return document.getElementById("files").click();
  const directory = await window.showDirectoryPicker().catch(() => null);
  if (!directory) return;
  const files = [];
  for await (const entry of directory.values()) {
    if (entry.kind === "file") files.push(await entry.getFile());
  }
  choose(directory.name, files);
};
// Browsers without a folder picker, and test drivers, supply files through this input.
document.getElementById("files").addEventListener("change", (event) => choose("files", [...event.target.files]));

// The interface, the engine and every task share this thread. Gaps between
// animation frames show how long they kept the page from responding.
const LONG_GAPS_MS = [50, 100, 250];
window.foveonicFrameGaps = { reset() { this.longest = 0; this.over = LONG_GAPS_MS.map(() => 0); this.frames = 0; } };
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

attach(await init());
window.foveonicReady = true;
