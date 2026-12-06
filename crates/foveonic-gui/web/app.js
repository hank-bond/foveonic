// Hosts the interface on one canvas and hands it the files the person chooses.
// `main.js` loads it once the browser has the features it needs.
import init, { controls, folder_chosen, memory_limit_bytes, observe_controls, records, register_file } from "./pkg/foveonic-gui.js";

const exports = await init();
const { chooseFolder, isRecord, pickedPath, writesFinished } = records();

// Chosen files appear to the interface under this made-up folder path.
const ROOT = "/chosen";
const PHOTO = /\.x3f$/i;
// Each entry is a file and its path inside the chosen folder. `directory` is
// given when the page may write the folder.
async function choose(name, entries, directory = null) {
  const folder = `${ROOT}/${name}`;
  const texts = new Map();
  const photos = new Map();
  for (const [path, file] of entries) {
    if (PHOTO.test(file.name)) photos.set(`${folder}/${path}`, file);
    else if (isRecord(path)) {
      try {
        texts.set(`${folder}/${path}`, await file.text());
      } catch (error) {
        console.warn(`skipped ${path}`, error);
      }
    }
  }
  chooseFolder(folder, directory, texts, photos);
  for (const [path, file] of photos) register_file(path, file, file.size, file.lastModified);
  folder_chosen(folder);
}

// Cameras keep photos in subfolders such as DCIM/100SIGMA, so the whole tree
// is registered, with the recipes and ratings beside them. An entry the
// browser will not read is left out.
async function photosWithin(directory, prefix = "") {
  const found = [];
  try {
    for await (const entry of directory.values()) {
      const path = `${prefix}${entry.name}`;
      try {
        if (entry.kind === "directory") found.push(...(await photosWithin(entry, `${path}/`)));
        else if (PHOTO.test(entry.name) || isRecord(path)) found.push([path, await entry.getFile()]);
      } catch (error) {
        console.warn(`skipped ${path}`, error);
      }
    }
  } catch (error) {
    console.warn(`stopped listing ${prefix || directory.name}`, error);
  }
  return found;
}
// The last folder opened is remembered for the next visit. Folder handles
// survive only in IndexedDB, which can store them; this keeps just one.
const REMEMBERED = { database: "foveonic", store: "folders", key: "last" };
function remembered(mode, change) {
  return new Promise((resolve, reject) => {
    const opening = indexedDB.open(REMEMBERED.database, 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore(REMEMBERED.store);
    opening.onerror = () => reject(opening.error);
    opening.onsuccess = () => {
      const request = change(opening.result.transaction(REMEMBERED.store, mode).objectStore(REMEMBERED.store));
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    };
  });
}
const remember = (directory) => remembered("readwrite", (store) => store.put(directory, REMEMBERED.key));
const forget = () => remembered("readwrite", (store) => store.delete(REMEMBERED.key));
const recall = () => remembered("readonly", (store) => store.get(REMEMBERED.key));

// Opens a chosen folder and remembers it. Checks call this with a folder made
// in the page's private storage, since nothing can answer the picker for them.
window.foveonicOpenDirectory = async (directory) => {
  document.getElementById("reopen").hidden = true;
  await writesFinished(`${ROOT}/${directory.name}`);
  const writable = (await directory.queryPermission?.({ mode: "readwrite" })) === "granted";
  await choose(directory.name, await photosWithin(directory), writable ? directory : null);
  await remember(directory).catch((error) => console.warn("could not remember the folder", error));
};

// Edits reach the folder's recipe files only if the person lets the page
// write it. Declining, or a browser that will not ask, opens it read-only.
// Asking needs the click that chose the folder.
async function openAsking(directory) {
  await directory.requestPermission?.({ mode: "readwrite" }).catch(() => null);
  await window.foveonicOpenDirectory(directory);
}

// The interface calls this when its folder button is pressed.
window.foveonicPickFolder = async () => {
  if (!window.showDirectoryPicker) return document.getElementById("files").click();
  const directory = await window.showDirectoryPicker().catch(() => null);
  if (directory) await openAsking(directory);
};

// Reopens the remembered folder: at once when the browser still lets the page
// write it, which Chrome's "Allow on every visit" keeps, or else from a button,
// since asking again needs a click. A folder that has gone is forgotten.
async function reopen() {
  const directory = await recall().catch(() => null);
  if (!directory) return;
  try {
    // Listing fails with NotFoundError once the folder has moved or been deleted.
    await directory.keys().next();
  } catch {
    return forget().catch(() => null);
  }
  if ((await directory.queryPermission({ mode: "readwrite" })) === "granted") return window.foveonicOpenDirectory(directory);
  const button = document.getElementById("reopen");
  button.textContent = `Reopen ${directory.name}`;
  button.hidden = false;
  button.onclick = () => {
    button.hidden = true;
    openAsking(directory);
  };
}
// Browsers without a folder picker, and test drivers, supply files through this input.
document.getElementById("files").addEventListener("change", (event) => choose("files", [...event.target.files].map((file) => [pickedPath(file.name), file])));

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

// Checks read the module's heap, which grows but never shrinks, so it is its peak.
window.foveonicHeapBytes = () => exports.memory.buffer.byteLength;
window.foveonicMemoryLimit = memory_limit_bytes;
// Checks find controls by label and wait for the photo they opened to show.
window.foveonicObserve = observe_controls;
window.foveonicControls = () => JSON.parse(controls() ?? "null");
window.foveonicReady = true;
if (window.showDirectoryPicker) reopen().catch((error) => console.warn("could not reopen the folder", error));
