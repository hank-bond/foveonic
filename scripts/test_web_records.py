"""Tests where the browser page keeps recipes, ratings and settings."""

import json
import pathlib
import shutil
import subprocess
import tempfile
import unittest

CRATES = pathlib.Path(__file__).resolve().parents[1] / "crates"
RECORDS = CRATES / "foveonic/src/platform/browser/records.js"
APP = CRATES / "foveonic-gui/web/app.js"

# Runs records.js with page storage and a writable folder stood in by maps,
# and prints what each read returned and what reached each store.
SCENARIO = """
const records = await import(process.argv[1]);
class Storage {
  values = new Map();
  getItem(key) { return this.values.get(key) ?? null; }
  setItem(key, value) { this.values.set(key, value); }
  removeItem(key) { this.values.delete(key); }
}
// The first ratings write closes last, so only ordered writes leave the second.
const ratingsCloseDelays = [20, 0];
class Directory {
  entries = new Map();
  failing = false;
  async getDirectoryHandle(name) {
    if (this.failing) throw new Error("the folder went away");
    if (!this.entries.has(name)) this.entries.set(name, new Directory());
    return this.entries.get(name);
  }
  async getFileHandle(name) {
    if (this.failing) throw new Error("the folder went away");
    return { createWritable: async () => {
      let text = "";
      const delay = name === "ratings.json" ? ratingsCloseDelays.shift() : 0;
      return { write: async (value) => { text = value; },
               close: () => new Promise((done) => setTimeout(() => { this.entries.set(name, text); done(); }, delay)) };
    } };
  }
}
const storage = new Storage();
const folder = new Directory();
const out = {};

const photo = (name, size, lastModified) => ({ name, size, lastModified });
records.chooseFolder("/chosen/card", folder, new Map([["/chosen/card/foveonic/v3/a.x3f.json", "card recipe"]]),
                     new Map([["/chosen/card/a.x3f", photo("a.x3f", 1, 1)]]));
storage.setItem("foveonic:/chosen/card/foveonic/v3/a.x3f.json", "stale page copy");
out.writableRead = records.readRecord("/chosen/card/foveonic/v3/a.x3f.json", storage);
await records.writeRecord("/chosen/card/foveonic/v3/a.x3f.json", "edited", storage);
records.writeRecord("/chosen/card/foveonic/ratings.json", "first", storage);
records.writeRecord("/chosen/card/foveonic/ratings.json", "second", storage);
await records.writesFinished("/chosen/card");
// Unordered writes would still be closing.
await new Promise((done) => setTimeout(done, 50));
out.writableFile = folder.entries.get("foveonic").entries.get("v3").entries.get("a.x3f.json");
out.writableRatings = folder.entries.get("foveonic").entries.get("ratings.json");
out.writableReread = records.readRecord("/chosen/card/foveonic/v3/a.x3f.json", storage);
out.writablePageCopy = storage.getItem("foveonic:/chosen/card/foveonic/v3/a.x3f.json");

// Photos picked one by one share a folder, and cameras reuse names, so kept
// edits follow each photo's name, size and modification time.
const first = photo("b.x3f", 100, 1);
const second = photo("b.x3f", 200, 2);
const earlier = "/chosen/files/foveonic/b.x3f.foveonic.json";
const recipe = "/chosen/files/foveonic/v3/b.x3f.json";
storage.setItem("foveonic:recipe:b.x3f:100:1", "earlier edit");
const ratings = "/chosen/files/foveonic/ratings.json";
const rated = (stars) => JSON.stringify({ format: "foveonic-ratings", version: 1, ratings: stars === null ? {} : { "b.x3f": stars } });
records.chooseFolder("/chosen/files", null, new Map([[`/chosen/files/${records.pickedPath("b.x3f.json")}`, "picked recipe"]]),
                     new Map([["/chosen/files/b.x3f", first]]));
out.pickedRead = records.readRecord(recipe, storage);
out.previousPath = records.pickedPath("b.x3f.json", '{"version":2}');
const previous = "/chosen/files/" + out.previousPath;
storage.setItem("foveonic:recipe.v2:b.x3f:100:1", "previous");
records.writeRecord(recipe, "first edit", storage);
records.writeRecord(ratings, rated(4), storage);
out.pickedReread = records.readRecord(recipe, storage);
out.previous = records.readRecord(previous, storage);
out.earlier = records.readRecord(earlier, storage);
out.pickedRatings = records.readRecord(ratings, storage);
records.chooseFolder("/chosen/files", null, new Map([[recipe, "second photo's recipe"]]), new Map([["/chosen/files/b.x3f", second]]));
out.otherPhotoRecipe = records.readRecord(recipe, storage);
out.otherPhotoRatings = records.readRecord(ratings, storage);
records.writeRecord(recipe, "second edit", storage);
records.writeRecord(ratings, rated(2), storage);
records.chooseFolder("/chosen/files", null, new Map(), new Map([["/chosen/files/b.x3f", first]]));
out.samePhotoAgainRecipe = records.readRecord(recipe, storage);
out.samePhotoAgainRatings = records.readRecord(ratings, storage);
records.writeRecord(ratings, rated(null), storage);
out.unratedAgain = records.readRecord(ratings, storage);
records.chooseFolder("/chosen/files", null, new Map(), new Map([["/chosen/files/b.x3f", second]]));
out.secondPhotoAgainRecipe = records.readRecord(recipe, storage);
out.secondPhotoAgainRatings = records.readRecord(ratings, storage);

// Rating one photo keeps only that change, so the folder's file still rates the others.
const x = photo("x.x3f", 1, 1);
const y = photo("y.x3f", 1, 1);
const both = new Map([["/chosen/pair/x.x3f", x], ["/chosen/pair/y.x3f", y]]);
const pairRatings = "/chosen/pair/foveonic/ratings.json";
const ratingsOf = (stars) => JSON.stringify({ format: "foveonic-ratings", version: 1, ratings: stars });
records.chooseFolder("/chosen/pair", null, new Map([[pairRatings, ratingsOf({ "x.x3f": 3, "y.x3f": 5 })]]), both);
records.writeRecord(pairRatings, ratingsOf({ "x.x3f": 1, "y.x3f": 5 }), storage);
records.chooseFolder("/chosen/pair", null, new Map([[pairRatings, ratingsOf({ "x.x3f": 3, "y.x3f": 2 })]]), both);
out.mergedRatings = records.readRecord(pairRatings, storage);
const malformed = JSON.stringify({ format: "foveonic-ratings", version: 1 });
records.chooseFolder("/chosen/pair", null, new Map([[pairRatings, malformed]]), both);
out.malformedRatings = records.readRecord(pairRatings, storage);

records.chooseFolder("/chosen/card", null, new Map(), new Map());
out.choosingAgainForgets = records.readRecord("/chosen/card/foveonic/v3/a.x3f.json", new Storage());

const lost = new Directory();
lost.failing = true;
const errors = [];
console.error = (message) => errors.push(message);
records.chooseFolder("/chosen/lost", lost, new Map(), new Map([["/chosen/lost/c.x3f", photo("c.x3f", 3, 3)]]));
await records.writeRecord("/chosen/lost/foveonic/v3/c.x3f.json", "first edit", storage);
records.writeRecord("/chosen/lost/foveonic/v3/c.x3f.json", "second edit", storage);
out.failedWriteKept = storage.getItem("foveonic:recipe.v3:c.x3f:3:3");
out.failedWriteRead = records.readRecord("/chosen/lost/foveonic/v3/c.x3f.json", storage);
out.failedWriteReported = errors.length;
const lostRatings = new Directory();
lostRatings.failing = true;
const d = photo("d.x3f", 4, 4);
records.chooseFolder("/chosen/gone", lostRatings, new Map(), new Map([["/chosen/gone/d.x3f", d]]));
await records.writeRecord("/chosen/gone/foveonic/ratings.json", ratingsOf({ "d.x3f": 3 }), storage);
records.chooseFolder("/chosen/gone", null, new Map(), new Map([["/chosen/gone/d.x3f", d]]));
out.failedRatingsKept = records.readRecord("/chosen/gone/foveonic/ratings.json", storage);
records.chooseFolder("/chosen/other", folder, new Map(), new Map());
records.writeRecord("/chosen/other/notes.json", "not a record", storage);
out.otherFilesStayInPage = storage.getItem("foveonic:/chosen/other/notes.json");

records.writeRecord("/foveonic/settings.json", "settings", storage);
out.settings = storage.getItem("foveonic:/foveonic/settings.json");
records.forgetRecord("/foveonic/settings.json", storage);
out.forgottenSettings = records.readRecord("/foveonic/settings.json", storage);
out.pickedNames = ["b.X3F.foveonic.json", "b.X3F.json", "ratings.json", "b.X3F", "notes.json"].map(records.pickedPath);
console.log(JSON.stringify(out));
"""


# Exercise the real folder picker handoff with the interface and browser APIs stood in.
OPEN_FOLDER = """
globalThis.window = {};
globalThis.document = { getElementById: () => ({ addEventListener() {} }) };
globalThis.requestAnimationFrame = () => {};
await import(process.argv[1]);
const { readRecord, writeRecord } = await import(process.argv[2]);
const storage = { getItem: () => null };
const folder = "/chosen/card/foveonic";
const path = folder + "/v3/a.x3f.json";
const old = folder + "/a.x3f.foveonic.json";
const file = (name, text, fail = false) => ({
  name, kind: "file", async getFile() {
    if (fail) throw new Error("cannot get the file");
    return { name, text };
  }
});
const directory = (name, ...entries) => ({ name, kind: "directory", values: () => entries });
const out = {};
for (const failure of ["text", "getFile", "listing", "partial", "none"]) {
  const v3 = directory("v3", file("a.x3f.json", async () => {
    if (failure === "text") throw new Error("cannot read the file");
    return "current";
  }, failure === "getFile"));
  if (failure === "listing") v3.values = async function* () { throw new Error("cannot list the folder"); };
  const earlier = file("a.x3f.foveonic.json", async () => "earlier");
  const sidecars = directory("foveonic", earlier, v3);
  if (failure === "partial") sidecars.values = async function* () { yield earlier; throw new Error("listing stopped"); };
  const card = directory("card", file("a.x3f"), sidecars);
  card.queryPermission = async () => "granted";
  card.getDirectoryHandle = async () => card;
  const writes = [];
  card.getFileHandle = async () => ({
    createWritable: async () => ({ write: (text) => writes.push(text), close() {} })
  });
  await window.foveonicOpenDirectory(card);
  const result = { earlier: readRecord(old, storage) };
  try { result.read = readRecord(path, storage) ?? result.earlier; }
  catch (error) { result.read = "refused"; }
  try { await writeRecord(path, "edit", storage); }
  catch (error) { result.write = "refused"; }
  out[failure] = { ...result, writes };
}
const nested = directory("card", directory("DCIM", file("b.x3f"), directory("foveonic",
  directory("v2", file("b.x3f.json", async () => '{"version":2}')),
  file("ratings.json", async () => "ratings"))));
nested.queryPermission = async () => "denied";
await window.foveonicOpenDirectory(nested);
out.nested = [readRecord("/chosen/card/DCIM/foveonic/v2/b.x3f.json", storage),
              readRecord("/chosen/card/DCIM/foveonic/ratings.json", storage)];
console.log(JSON.stringify(out));
"""


@unittest.skipUnless(shutil.which("node"), "needs Node.js")
class RecordsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        run = subprocess.run(["node", "--input-type=module", "-e", SCENARIO, RECORDS.as_uri()],
                             capture_output=True, text=True, check=True)
        cls.out = json.loads(run.stdout)

    def test_unreadable_current_edits_neither_reveal_earlier_ones_nor_get_overwritten(self):
        with tempfile.TemporaryDirectory() as staging:
            page = pathlib.Path(staging)
            shutil.copy(APP, page)
            (page / "pkg").mkdir()
            (page / "pkg/foveonic-gui.js").write_text("""
                import { records as pageRecords } from %s;
                export const records = () => pageRecords;
                export default async function init() {}
                export function folder_chosen() {}
                export function register_file() {}
                export function version() {}
                export const controls = null, memory_limit_bytes = null, observe_controls = null;
            """ % json.dumps(RECORDS.as_uri()))
            run = subprocess.run(["node", "--input-type=module", "-e", OPEN_FOLDER,
                                  (page / "app.js").as_uri(), RECORDS.as_uri()],
                                 capture_output=True, text=True, check=True)
        out = json.loads(run.stdout)
        self.assertEqual(out["nested"], ['{"version":2}', "ratings"])
        for failure in ["text", "getFile", "listing", "partial"]:
            with self.subTest(failure=failure):
                self.assertEqual(out[failure], {"earlier": "earlier", "read": "refused", "write": "refused", "writes": []})
        self.assertEqual(out["none"], {"earlier": "earlier", "read": "current", "writes": ["edit"]})

    def test_a_writable_folder_is_the_only_copy(self):
        self.assertEqual(self.out["writableRead"], "card recipe")
        self.assertEqual(self.out["writableFile"], "edited")
        self.assertEqual(self.out["writableReread"], "edited")
        self.assertEqual(self.out["writablePageCopy"], "stale page copy")

    def test_writes_to_one_file_finish_in_order(self):
        self.assertEqual(self.out["writableRatings"], "second")

    def test_a_read_only_pick_is_read_until_page_storage_keeps_an_edit(self):
        self.assertEqual(self.out["pickedRead"], "picked recipe")
        self.assertEqual(self.out["previousPath"], "foveonic/v2/b.x3f.json")
        self.assertEqual(self.out["previous"], "previous")
        self.assertEqual(self.out["earlier"], "earlier edit")
        self.assertEqual(self.out["pickedReread"], "first edit")
        self.assertEqual(json.loads(self.out["pickedRatings"])["ratings"], {"b.x3f": 4})

    def test_a_photo_with_the_same_name_keeps_its_own_edits(self):
        self.assertEqual(self.out["otherPhotoRecipe"], "second photo's recipe")
        self.assertIsNone(self.out["otherPhotoRatings"])
        self.assertEqual(self.out["secondPhotoAgainRecipe"], "second edit")
        self.assertEqual(json.loads(self.out["secondPhotoAgainRatings"])["ratings"], {"b.x3f": 2})

    def test_a_kept_rating_leaves_the_folder_files_other_ratings(self):
        self.assertEqual(json.loads(self.out["mergedRatings"])["ratings"], {"x.x3f": 1, "y.x3f": 2})

    def test_a_malformed_ratings_file_reaches_the_engine_unchanged(self):
        self.assertEqual(self.out["malformedRatings"], json.dumps({"format": "foveonic-ratings", "version": 1}, separators=(",", ":")))

    def test_the_same_photo_picked_again_finds_its_edits(self):
        self.assertEqual(self.out["samePhotoAgainRecipe"], "first edit")
        self.assertEqual(json.loads(self.out["samePhotoAgainRatings"])["ratings"], {"b.x3f": 4})
        self.assertEqual(json.loads(self.out["unratedAgain"])["ratings"], {})

    def test_choosing_a_folder_again_forgets_its_earlier_records(self):
        self.assertIsNone(self.out["choosingAgainForgets"])

    def test_a_failed_folder_write_keeps_edits_in_page_storage(self):
        self.assertEqual(self.out["failedWriteKept"], "second edit")
        self.assertEqual(self.out["failedWriteRead"], "second edit")
        self.assertEqual(self.out["failedWriteReported"], 1)
        self.assertEqual(json.loads(self.out["failedRatingsKept"])["ratings"], {"d.x3f": 3})

    def test_only_recipes_and_ratings_reach_the_folder(self):
        self.assertEqual(self.out["otherFilesStayInPage"], "not a record")

    def test_settings_stay_in_page_storage(self):
        self.assertEqual(self.out["settings"], "settings")

    def test_forgotten_settings_are_gone(self):
        self.assertIsNone(self.out["forgottenSettings"])

    def test_picked_records_go_where_the_engine_looks(self):
        self.assertEqual(self.out["pickedNames"],
                         ["foveonic/b.X3F.foveonic.json", "foveonic/v3/b.X3F.json", "foveonic/ratings.json", "b.X3F", "notes.json"])


if __name__ == "__main__":
    unittest.main()
