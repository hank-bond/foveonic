// Keeps the small records the engine stores by path. Editing recipes and
// ratings beside chosen photos live in a `foveonic` subfolder. When the page
// may write the chosen folder, its files are the only copy: the page reads them
// when the folder is chosen and writes edits back. Otherwise the chosen copies
// are read until an edit, which page storage keeps under each photo's identity
// (name, size and modification time), since picked photos all share one made-up
// folder and cameras reuse names. Settings always stay in page storage.
// Builds at different paths of one site, such as /try/ and /canary/, share its
// page storage, so each keeps its records under its own path. A build at the
// site's root keeps the plain prefix.
const PAGE_PATH = globalThis.location ? new URL(".", globalThis.location.href).pathname : "/";
const STORE_PREFIX = `foveonic:${PAGE_PATH.slice(1)}`;
// A recipe or ratings file inside a chosen folder, by its path there.
const RECORD = /(^|\/)foveonic\/(?:v[23]\/)?[^/]+\.json$/;
// The names of those files when they are picked one by one, without folders.
const RECORD_NAME = /\.foveonic\.json$|^ratings\.json$/i;
// A photo's recipe, by the photo's folder and name.
const EARLIER_RECIPE = /^(.*)\/foveonic\/([^/]+)\.foveonic\.json$/;
const RECIPE = /^(.*)\/foveonic\/(v[23])\/([^/]+)\.json$/;
// A folder's ratings, by the folder.
const RATINGS = /^(.*)\/foveonic\/ratings\.json$/;

const chosen = new Map();
// Each chosen photo's identity, by path.
const identities = new Map();
const writableFolders = new Map();
const writes = new Map();

export const isRecord = (path) => RECORD.test(path);
// Picked files arrive without their folders, so a record goes where the engine looks for it.
export function pickedPath(name, text) {
  if (/\.x3f\.json$/i.test(name)) {
    // A loose file has lost its version directory. Let the reader report malformed files.
    if (typeof text === "string") {
      try {
        if (JSON.parse(text)?.version === 2) return `foveonic/v2/${name}`;
      } catch {}
    }
    return `foveonic/v3/${name}`;
  }
  return RECORD_NAME.test(name) ? `foveonic/${name}` : name;
}

// Resolves once every write still under way in the folder has finished, so
// choosing it again reads what they wrote.
export const writesFinished = (folder) =>
  Promise.all([...writes].filter(([path]) => path.startsWith(`${folder}/`)).map(([, written]) => written));

// Replaces what an earlier choice of the same folder held with `records`, a
// map from path to text or read error, and `photos`, a map from path to file.
// `directory` is given when the page may write the folder.
export function chooseFolder(folder, directory, records, photos) {
  for (const map of [chosen, identities]) for (const path of map.keys()) if (path.startsWith(`${folder}/`)) map.delete(path);
  for (const [path, text] of records) chosen.set(path, text);
  for (const [path, file] of photos) identities.set(path, `${file.name}:${file.size}:${file.lastModified}`);
  if (directory) writableFolders.set(folder, directory);
  else writableFolders.delete(folder);
}

function writableFolder(path) {
  if (!isRecord(path)) return null;
  for (const [folder, directory] of writableFolders) if (path.startsWith(`${folder}/`)) return [folder, directory];
  return null;
}

// Keep the earlier key intact. An edit saves a separate version for the same photo.
function recipeKey(path) {
  const current = path.match(RECIPE);
  const [, folder, name] = path.match(EARLIER_RECIPE) ?? [];
  const source = current ? `${current[1]}/${current[3]}` : folder && `${folder}/${name}`;
  if (!source) return;
  const identity = identities.get(source);
  if (identity) return `${STORE_PREFIX}${current ? `recipe.${current[2]}` : "recipe"}:${identity}`;
}
// The names and identities of the photos a ratings file covers.
function ratedPhotos(path) {
  const [, folder] = path.match(RATINGS) ?? [];
  if (folder === undefined) return [];
  return [...identities].filter(([photo]) => photo.slice(0, photo.lastIndexOf("/")) === folder)
    .map(([photo, identity]) => [photo.slice(folder.length + 1), identity]);
}

function chosenRecord(path) {
  const text = chosen.get(path);
  if (text instanceof Error) throw text;
  if (text !== undefined) return text;
  // A partial listing cannot establish that a file is missing. Directory
  // errors are kept at the path ending in a slash.
  for (let i = path.lastIndexOf("/"); i > 0; i = path.lastIndexOf("/", i - 1)) {
    const error = chosen.get(path.slice(0, i + 1));
    if (error) throw error;
  }
  return null;
}

export function readRecord(path, storage = globalThis.localStorage) {
  if (writableFolder(path)) return chosenRecord(path);
  const recipe = recipeKey(path);
  if (recipe) return storage.getItem(recipe) ?? chosenRecord(path);
  const rated = ratedPhotos(path);
  if (rated.length) return readRatings(chosenRecord(path), rated, storage);
  // Settings, and a recipe or ratings file with no chosen photo to name it by.
  return storage.getItem(STORE_PREFIX + path) ?? chosenRecord(path);
}

// A ratings record, or null for anything the engine would call malformed.
function ratingsRecord(text) {
  try {
    const record = JSON.parse(text);
    return typeof record?.ratings === "object" && record.ratings !== null ? record : null;
  } catch {
    return null;
  }
}

// A photo's kept rating, or null for one kept unrated, replaces the chosen
// file's. Without a chosen file, the last kept record's format and version are used.
function readRatings(chosenText, rated, storage) {
  const kept = rated.map(([name, identity]) => [name, storage.getItem(`${STORE_PREFIX}rating:${identity}`)])
    .filter(([, rating]) => rating !== null);
  if (!kept.length) return chosenText ?? null;
  const record = ratingsRecord(chosenText ?? storage.getItem(`${STORE_PREFIX}ratings-record`));
  // The engine reports a malformed file itself.
  if (!record) return chosenText ?? null;
  for (const [name, text] of kept) {
    const rating = JSON.parse(text);
    if (rating === null) delete record.ratings[name];
    else record.ratings[name] = rating;
  }
  return JSON.stringify(record);
}

// Keeps only the ratings that changed from what was read, so rating one photo
// does not hide a rating the folder's file later gives another.
function keep(path, text, storage) {
  const recipe = recipeKey(path);
  if (recipe) return storage.setItem(recipe, text);
  const rated = ratedPhotos(path);
  const record = ratingsRecord(text);
  if (!rated.length || !record) return storage.setItem(STORE_PREFIX + path, text);
  const before = ratingsRecord(readRatings(chosenRecord(path), rated, storage))?.ratings ?? {};
  for (const [name, identity] of rated) {
    const rating = record.ratings[name] ?? null;
    if (rating !== (before[name] ?? null)) storage.setItem(`${STORE_PREFIX}rating:${identity}`, JSON.stringify(rating));
  }
  storage.setItem(`${STORE_PREFIX}ratings-record`, JSON.stringify({ ...record, ratings: {} }));
}

// The engine cannot wait for the folder, so the write finishes later. Writes
// to one file run in order, and each replaces the file whole when it closes.
// If one fails, the folder is no longer written and page storage keeps the
// edit, as for a folder that could never be written.
export function writeRecord(path, text, storage = globalThis.localStorage) {
  const found = writableFolder(path);
  if (!found) return keep(path, text, storage);
  chosenRecord(path);
  chosen.set(path, text);
  const [folder, directory] = found;
  const names = path.slice(folder.length + 1).split("/");
  const written = (writes.get(path) ?? Promise.resolve())
    .then(() => writeFile(directory, names, text))
    .catch((error) => {
      console.error(`could not write ${path}; edits in ${folder} now stay in this browser`, error);
      writableFolders.delete(folder);
      // What was read is gone with the folder, so every rating in the edit is kept.
      chosen.delete(path);
      keep(path, text, storage);
    })
    .finally(() => {
      if (writes.get(path) === written) writes.delete(path);
    });
  writes.set(path, written);
  return written;
}

// Removes a record the page keeps for the app itself, such as settings an
// earlier version saved. Records in a chosen folder are never removed.
export function forgetRecord(path, storage = globalThis.localStorage) {
  storage.removeItem(STORE_PREFIX + path);
}

async function writeFile(directory, names, text) {
  for (const name of names.slice(0, -1)) directory = await directory.getDirectoryHandle(name, { create: true });
  const writer = await (await directory.getFileHandle(names.at(-1), { create: true })).createWritable();
  await writer.write(text);
  await writer.close();
}

// The page reaches these through the module, which holds this file's one copy.
export const records = { chooseFolder, isRecord, pickedPath, storePrefix: STORE_PREFIX, writesFinished };
