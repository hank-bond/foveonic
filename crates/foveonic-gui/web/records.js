// Keeps the small records the engine stores by path. Editing recipes and
// ratings beside chosen photos live in a `foveonic` subfolder. When the page
// may write the chosen folder, its files are the only copy: the page reads them
// when the folder is chosen and writes edits back. Otherwise the chosen copies
// are read until an edit, which page storage keeps under each photo's identity
// (name, size and modification time), since picked photos all share one made-up
// folder and cameras reuse names. Settings always stay in page storage.
const STORE_PREFIX = "foveonic:";
// A recipe or ratings file inside a chosen folder, by its path there.
const RECORD = /(^|\/)foveonic\/[^/]+\.json$/;
// The names of those files when they are picked one by one, without folders.
const RECORD_NAME = /\.foveonic\.json$|^ratings\.json$/i;
const RECIPE = /^(.*)\/foveonic\/(.+)\.foveonic\.json$/;
const RATINGS = /^(.*)\/foveonic\/ratings\.json$/;

const chosen = new Map();
// Each chosen photo's identity, by path.
const identities = new Map();
const writableFolders = new Map();
const writes = new Map();

export const isRecord = (path) => RECORD.test(path);
// Picked files arrive without their folders, so a record goes where the engine looks for it.
export const pickedPath = (name) => (RECORD_NAME.test(name) ? `foveonic/${name}` : name);

// Resolves once every write still under way in the folder has finished, so
// choosing it again reads what they wrote.
export const writesFinished = (folder) =>
  Promise.all([...writes].filter(([path]) => path.startsWith(`${folder}/`)).map(([, written]) => written));

// Replaces what an earlier choice of the same folder held with `records`, a
// map from path to text, and `photos`, a map from path to file, in one step.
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

// The identity of the photo a recipe belongs to, or the names and identities
// of the photos a ratings file covers.
function recipePhoto(path) {
  const [, folder, name] = path.match(RECIPE) ?? [];
  return folder === undefined ? undefined : identities.get(`${folder}/${name}`);
}
function ratedPhotos(path) {
  const [, folder] = path.match(RATINGS) ?? [];
  if (folder === undefined) return [];
  return [...identities].filter(([photo]) => photo.slice(0, photo.lastIndexOf("/")) === folder)
    .map(([photo, identity]) => [photo.slice(folder.length + 1), identity]);
}

export function readRecord(path, storage = globalThis.localStorage) {
  if (writableFolder(path)) return chosen.get(path) ?? null;
  const recipe = recipePhoto(path);
  if (recipe) return storage.getItem(`${STORE_PREFIX}recipe:${recipe}`) ?? chosen.get(path) ?? null;
  const rated = ratedPhotos(path);
  if (rated.length) return readRatings(chosen.get(path), rated, storage);
  return storage?.getItem(STORE_PREFIX + path) ?? chosen.get(path) ?? null;
}

// Each photo's kept rating replaces the chosen file's; an unrated photo keeps null.
function readRatings(chosenText, rated, storage) {
  const kept = rated.map(([name, identity]) => [name, storage.getItem(`${STORE_PREFIX}rating:${identity}`)])
    .filter(([, rating]) => rating !== null);
  if (!kept.length) return chosenText ?? null;
  let record;
  try {
    record = JSON.parse(chosenText ?? storage.getItem(`${STORE_PREFIX}ratings-record`));
  } catch {
    // The engine reports a malformed file itself.
    return chosenText;
  }
  for (const [name, rating] of kept) {
    if (JSON.parse(rating) === null) delete record.ratings[name];
    else record.ratings[name] = JSON.parse(rating);
  }
  return JSON.stringify(record);
}

function keep(path, text, storage) {
  const recipe = recipePhoto(path);
  if (recipe) return storage.setItem(`${STORE_PREFIX}recipe:${recipe}`, text);
  const rated = ratedPhotos(path);
  if (!rated.length) return storage.setItem(STORE_PREFIX + path, text);
  const record = JSON.parse(text);
  for (const [name, identity] of rated) storage.setItem(`${STORE_PREFIX}rating:${identity}`, JSON.stringify(record.ratings[name] ?? null));
  // A later choice without a ratings file starts from this one's format and version.
  storage.setItem(`${STORE_PREFIX}ratings-record`, JSON.stringify({ ...record, ratings: {} }));
}

// The engine cannot wait for the folder, so the write finishes later. Writes
// to one file run in order, and each replaces the file whole when it closes.
// If one fails, the folder is no longer written and page storage keeps the
// edit, as for a folder that could never be written.
export function writeRecord(path, text, storage = globalThis.localStorage) {
  const found = writableFolder(path);
  if (!found) return keep(path, text, storage);
  chosen.set(path, text);
  const [folder, directory] = found;
  const names = path.slice(folder.length + 1).split("/");
  const written = (writes.get(path) ?? Promise.resolve())
    .then(() => writeFile(directory, names, text))
    .catch((error) => {
      console.error(`could not write ${path}; edits in ${folder} now stay in this browser`, error);
      writableFolders.delete(folder);
      keep(path, text, storage);
    })
    .finally(() => {
      if (writes.get(path) === written) writes.delete(path);
    });
  writes.set(path, written);
  return written;
}

async function writeFile(directory, names, text) {
  for (const name of names.slice(0, -1)) directory = await directory.getDirectoryHandle(name, { create: true });
  const writer = await (await directory.getFileHandle(names.at(-1), { create: true })).createWritable();
  await writer.write(text);
  await writer.close();
}
