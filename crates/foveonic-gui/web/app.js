// Hosts the interface on one canvas and hands it the files the person chooses.
// `main.js` loads it once the browser has the features it needs.
import init, { controls, folder_chosen, memory_limit_bytes, observe_controls, records, register_file, version } from "./pkg/foveonic-gui.js";

const exports = await init();
const { chooseFolder, isRecord, pickedPath, storePrefix, writesFinished } = records();
// Bug reports from the published builds then name the commit.
document.title = `Foveonic ${version()}`;

// Chosen files appear to the interface under this made-up folder path.
const ROOT = "/chosen";
const PHOTO = /\.x3f$/i;
// An unreadable record must stay distinct from a missing one. Otherwise
// the engine could open older edits and replace the file it could not read.
async function choose(name, entries, { directory = null, loose = false }) {
  const folder = `${ROOT}/${name}`;
  const records = new Map();
  const photos = new Map();
  for (const [path, file] of entries) {
    const key = `${folder}/${path}`;
    if (file instanceof Error) records.set(key, file);
    else if (PHOTO.test(file.name)) photos.set(key, file);
    else if (isRecord(path)) {
      try {
        const text = await file.text();
        const target = loose ? `${folder}/${pickedPath(file.name, text)}` : key;
        records.set(target, text);
      } catch (error) {
        records.set(key, new Error(`Could not read ${path}: ${error}`));
      }
    }
  }
  chooseFolder(folder, directory, records, photos);
  for (const [path, file] of photos) register_file(path, file, file.size, file.lastModified);
  folder_chosen(folder);
}

// Cameras keep photos in subfolders such as DCIM/100SIGMA, so the whole tree
// is registered, with the recipes and ratings beside them.
async function photosWithin(directory, prefix = "") {
  const found = [];
  try {
    for await (const entry of directory.values()) {
      const path = `${prefix}${entry.name}`;
      try {
        if (entry.kind === "directory") found.push(...(await photosWithin(entry, `${path}/`)));
        else if (PHOTO.test(entry.name) || isRecord(path)) found.push([path, await entry.getFile()]);
      } catch (error) {
        if (isRecord(path)) found.push([path, new Error(`Could not read ${path}: ${error}`)]);
        else console.warn(`skipped ${path}`, error);
      }
    }
  } catch (error) {
    found.push([prefix, new Error(`Could not list ${prefix || directory.name}: ${error}`)]);
  }
  return found;
}

// The last folder opened is remembered for the next visit. Folder handles
// survive only in IndexedDB, which can store them; this keeps just one.
const REMEMBERED = { database: `${storePrefix}folders`, store: "folders", key: "last" };
function remembered(mode, change) {
  return new Promise((resolve, reject) => {
    const opening = indexedDB.open(REMEMBERED.database, 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore(REMEMBERED.store);
    opening.onerror = () => reject(opening.error);
    opening.onsuccess = () => {
      // Closing each connection keeps it from blocking a later version of the database.
      const database = opening.result;
      const transaction = database.transaction(REMEMBERED.store, mode);
      const request = change(transaction.objectStore(REMEMBERED.store));
      transaction.oncomplete = () => {
        database.close();
        resolve(request.result);
      };
      transaction.onerror = () => {
        database.close();
        reject(transaction.error);
      };
    };
  });
}
const remember = (directory) => remembered("readwrite", (store) => store.put(directory, REMEMBERED.key));
const forget = () => remembered("readwrite", (store) => store.delete(REMEMBERED.key));
const recall = () => remembered("readonly", (store) => store.get(REMEMBERED.key));

// Set once any folder opens, so a slow reopen does not replace a folder the
// person picked meanwhile.
let folderOpened = false;

// Opens a chosen folder and remembers it. Checks call this with a folder made
// in the page's private storage, since nothing can answer the picker for them.
window.foveonicOpenDirectory = async (directory) => {
  folderOpened = true;
  document.getElementById("reopen").hidden = true;
  await writesFinished(`${ROOT}/${directory.name}`);
  const writable = (await directory.queryPermission?.({ mode: "readwrite" })) === "granted";
  await choose(directory.name, await photosWithin(directory), { directory: writable ? directory : null });
  await remember(directory).catch((error) => console.warn("could not remember the folder", error));
};

// The interface calls this when its folder button is pressed.
window.foveonicPickFolder = async () => {
  if (!window.showDirectoryPicker) return document.getElementById("files").click();
  const directory = await window.showDirectoryPicker().catch(() => null);
  if (!directory) return;
  // Edits reach the folder's recipe files only if the person lets the page
  // write it. Declining, or a browser that will not ask, opens it read-only.
  await directory.requestPermission?.({ mode: "readwrite" }).catch(() => null);
  await window.foveonicOpenDirectory(directory);
};

// Reopens the remembered folder: at once when the browser still lets the page
// write it, which Chrome's "Allow on every visit" keeps, or else from a button,
// since asking again needs a click. Declining write access there opens it
// read-only; declining reading too leaves the normal empty start.
async function reopen() {
  const directory = await recall().catch(() => null);
  if (!directory) return;
  const state = await directory.queryPermission({ mode: "readwrite" });
  if (state === "granted") {
    if ((await present(directory)) && !folderOpened) await window.foveonicOpenDirectory(directory);
    return;
  }
  if (state !== "prompt" || folderOpened) return;
  const button = document.getElementById("reopen");
  button.textContent = `Reopen ${directory.name}`;
  button.hidden = false;
  button.onclick = async () => {
    button.hidden = true;
    try {
      const write = await directory.requestPermission({ mode: "readwrite" });
      if (write !== "granted" && (await directory.requestPermission({ mode: "read" })) !== "granted") return;
      if (await present(directory)) await window.foveonicOpenDirectory(directory);
    } catch (error) {
      console.warn("could not reopen the folder", error);
    }
  };
}

// A folder that has moved or been deleted fails listing with NotFoundError,
// and is forgotten. Listing needs read access, so this asks only after it.
async function present(directory) {
  try {
    await directory.keys().next();
    return true;
  } catch (error) {
    if (error.name !== "NotFoundError") throw error;
    await forget();
    return false;
  }
}

// Browsers without a folder picker, and test drivers, supply files through this input.
document.getElementById("files").addEventListener("change", (event) => choose("files", [...event.target.files].map((file) => [pickedPath(file.name), file]), { loose: true }));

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
