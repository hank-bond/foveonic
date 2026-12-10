"""Tests where the browser page keeps recipes, ratings and settings."""

import json
import pathlib
import shutil
import subprocess
import unittest

RECORDS = pathlib.Path(__file__).resolve().parents[1] / "crates/foveonic/src/platform/browser/records.js"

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
records.chooseFolder("/chosen/card", folder, new Map([["/chosen/card/foveonic/a.x3f.foveonic.json", "card recipe"]]),
                     new Map([["/chosen/card/a.x3f", photo("a.x3f", 1, 1)]]));
storage.setItem("foveonic:/chosen/card/foveonic/a.x3f.foveonic.json", "stale page copy");
out.writableRead = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", storage);
await records.writeRecord("/chosen/card/foveonic/a.x3f.foveonic.json", "edited", storage);
records.writeRecord("/chosen/card/foveonic/ratings.json", "first", storage);
records.writeRecord("/chosen/card/foveonic/ratings.json", "second", storage);
await records.writesFinished("/chosen/card");
// Unordered writes would still be closing.
await new Promise((done) => setTimeout(done, 50));
out.writableFile = folder.entries.get("foveonic").entries.get("a.x3f.foveonic.json");
out.writableRatings = folder.entries.get("foveonic").entries.get("ratings.json");
out.writableReread = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", storage);
out.writablePageCopy = storage.getItem("foveonic:/chosen/card/foveonic/a.x3f.foveonic.json");

// Photos picked one by one share a folder, and cameras reuse names, so kept
// edits follow each photo's name, size and modification time.
const first = photo("b.x3f", 100, 1);
const second = photo("b.x3f", 200, 2);
const recipe = "/chosen/files/foveonic/b.x3f.foveonic.json";
const ratings = "/chosen/files/foveonic/ratings.json";
const rated = (stars) => JSON.stringify({ format: "foveonic-ratings", version: 1, ratings: stars === null ? {} : { "b.x3f": stars } });
records.chooseFolder("/chosen/files", null, new Map([[`/chosen/files/${records.pickedPath("b.x3f.foveonic.json")}`, "picked recipe"]]),
                     new Map([["/chosen/files/b.x3f", first]]));
out.pickedRead = records.readRecord(recipe, storage);
records.writeRecord(recipe, "first edit", storage);
records.writeRecord(ratings, rated(4), storage);
out.pickedReread = records.readRecord(recipe, storage);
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
out.choosingAgainForgets = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", new Storage());

const lost = new Directory();
lost.failing = true;
const errors = [];
console.error = (message) => errors.push(message);
records.chooseFolder("/chosen/lost", lost, new Map(), new Map([["/chosen/lost/c.x3f", photo("c.x3f", 3, 3)]]));
await records.writeRecord("/chosen/lost/foveonic/c.x3f.foveonic.json", "first edit", storage);
records.writeRecord("/chosen/lost/foveonic/c.x3f.foveonic.json", "second edit", storage);
out.failedWriteKept = storage.getItem("foveonic:recipe:c.x3f:3:3");
out.failedWriteRead = records.readRecord("/chosen/lost/foveonic/c.x3f.foveonic.json", storage);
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
out.pickedNames = ["b.X3F.foveonic.json", "ratings.json", "b.X3F", "notes.json"].map(records.pickedPath);
console.log(JSON.stringify(out));
"""


@unittest.skipUnless(shutil.which("node"), "needs Node.js")
class RecordsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        run = subprocess.run(["node", "--input-type=module", "-e", SCENARIO, RECORDS.as_uri()],
                             capture_output=True, text=True, check=True)
        cls.out = json.loads(run.stdout)

    def test_a_writable_folder_is_the_only_copy(self):
        self.assertEqual(self.out["writableRead"], "card recipe")
        self.assertEqual(self.out["writableFile"], "edited")
        self.assertEqual(self.out["writableReread"], "edited")
        self.assertEqual(self.out["writablePageCopy"], "stale page copy")

    def test_writes_to_one_file_finish_in_order(self):
        self.assertEqual(self.out["writableRatings"], "second")

    def test_a_read_only_pick_is_read_until_page_storage_keeps_an_edit(self):
        self.assertEqual(self.out["pickedRead"], "picked recipe")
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
                         ["foveonic/b.X3F.foveonic.json", "foveonic/ratings.json", "b.X3F", "notes.json"])


if __name__ == "__main__":
    unittest.main()
