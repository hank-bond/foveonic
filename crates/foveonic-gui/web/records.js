// Keeps the small records the engine stores by path. Editing recipes and
// ratings beside chosen photos live in a `foveonic` subfolder. When the page
// may write the chosen folder, its files are the only copy: the page reads them
// when the folder is chosen and writes edits back. Otherwise the chosen copies
// are read until an edit, which page storage keeps. Settings always stay in
// page storage.
const STORE_PREFIX = "foveonic:";
// A recipe or ratings file inside a chosen folder, by its path there.
const RECORD = /(^|\/)foveonic\/[^/]+\.json$/i;
// The names of those files when they are picked one by one, without folders.
const RECORD_NAME = /\.foveonic\.json$|^ratings\.json$/i;

const chosen = new Map();
const writableFolders = new Map();
const writes = new Map();

export const isRecord = (path) => RECORD.test(path);
// Picked files arrive without their folders, so a record goes where the engine looks for it.
export const pickedPath = (name) => (RECORD_NAME.test(name) ? `foveonic/${name}` : name);

// Forgets what an earlier choice of the same folder held. `directory` is given
// when the page may write the folder.
export function chooseFolder(folder, directory) {
  for (const path of chosen.keys()) if (path.startsWith(`${folder}/`)) chosen.delete(path);
  if (directory) writableFolders.set(folder, directory);
  else writableFolders.delete(folder);
}
export function addRecord(path, text) {
  chosen.set(path, text);
}

function writableFolder(path) {
  for (const [folder, directory] of writableFolders) if (path.startsWith(`${folder}/`)) return [folder, directory];
  return null;
}

export function readRecord(path, storage = globalThis.localStorage) {
  if (writableFolder(path)) return chosen.get(path) ?? null;
  return storage?.getItem(STORE_PREFIX + path) ?? chosen.get(path) ?? null;
}

// The engine cannot wait for the folder, so the write finishes later. Writes
// to one file run in order, and each replaces the file whole when it closes.
export function writeRecord(path, text, storage = globalThis.localStorage) {
  const found = writableFolder(path);
  if (!found) return storage.setItem(STORE_PREFIX + path, text);
  chosen.set(path, text);
  const [folder, directory] = found;
  const names = path.slice(folder.length + 1).split("/");
  const written = (writes.get(path) ?? Promise.resolve())
    .then(() => writeFile(directory, names, text))
    .catch((error) => console.error(`could not write ${path}`, error));
  writes.set(path, written);
  return written;
}

async function writeFile(directory, names, text) {
  for (const name of names.slice(0, -1)) directory = await directory.getDirectoryHandle(name, { create: true });
  const writer = await (await directory.getFileHandle(names.at(-1), { create: true })).createWritable();
  await writer.write(text);
  await writer.close();
}
