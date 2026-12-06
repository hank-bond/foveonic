"""Tests where the browser page keeps recipes, ratings and settings."""

import json
import pathlib
import shutil
import subprocess
import unittest

RECORDS = pathlib.Path(__file__).resolve().parents[1] / "crates/foveonic-gui/web/records.js"

# Runs records.js with page storage and a writable folder stood in by maps,
# and prints what each read returned and what reached each store.
SCENARIO = """
const records = await import(process.argv[1]);
class Storage {
  values = new Map();
  getItem(key) { return this.values.get(key) ?? null; }
  setItem(key, value) { this.values.set(key, value); }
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

records.chooseFolder("/chosen/card", folder, new Map([["/chosen/card/foveonic/a.x3f.foveonic.json", "card recipe"]]));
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

records.chooseFolder("/chosen/files", null, new Map([[`/chosen/files/${records.pickedPath("b.x3f.foveonic.json")}`, "picked recipe"]]));
out.pickedRead = records.readRecord("/chosen/files/foveonic/b.x3f.foveonic.json", storage);
records.writeRecord("/chosen/files/foveonic/b.x3f.foveonic.json", "edited", storage);
out.pickedReread = records.readRecord("/chosen/files/foveonic/b.x3f.foveonic.json", storage);
out.pickedPageCopy = storage.getItem("foveonic:/chosen/files/foveonic/b.x3f.foveonic.json");

records.chooseFolder("/chosen/card", null, new Map());
out.choosingAgainForgets = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", new Storage());

const lost = new Directory();
lost.failing = true;
const errors = [];
console.error = (message) => errors.push(message);
records.chooseFolder("/chosen/lost", lost, new Map());
await records.writeRecord("/chosen/lost/foveonic/c.x3f.foveonic.json", "first edit", storage);
records.writeRecord("/chosen/lost/foveonic/c.x3f.foveonic.json", "second edit", storage);
out.failedWriteKept = storage.getItem("foveonic:/chosen/lost/foveonic/c.x3f.foveonic.json");
out.failedWriteRead = records.readRecord("/chosen/lost/foveonic/c.x3f.foveonic.json", storage);
out.failedWriteReported = errors.length;
records.chooseFolder("/chosen/other", folder, new Map());
records.writeRecord("/chosen/other/notes.json", "not a record", storage);
out.otherFilesStayInPage = storage.getItem("foveonic:/chosen/other/notes.json");

records.writeRecord("/foveonic/settings.json", "settings", storage);
out.settings = storage.getItem("foveonic:/foveonic/settings.json");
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
        self.assertEqual(self.out["pickedReread"], "edited")
        self.assertEqual(self.out["pickedPageCopy"], "edited")

    def test_choosing_a_folder_again_forgets_its_earlier_records(self):
        self.assertIsNone(self.out["choosingAgainForgets"])

    def test_a_failed_folder_write_keeps_edits_in_page_storage(self):
        self.assertEqual(self.out["failedWriteKept"], "second edit")
        self.assertEqual(self.out["failedWriteRead"], "second edit")
        self.assertEqual(self.out["failedWriteReported"], 1)

    def test_only_recipes_and_ratings_reach_the_folder(self):
        self.assertEqual(self.out["otherFilesStayInPage"], "not a record")

    def test_settings_stay_in_page_storage(self):
        self.assertEqual(self.out["settings"], "settings")

    def test_picked_records_go_where_the_engine_looks(self):
        self.assertEqual(self.out["pickedNames"],
                         ["foveonic/b.X3F.foveonic.json", "foveonic/ratings.json", "b.X3F", "notes.json"])


if __name__ == "__main__":
    unittest.main()
