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
class Directory {
  entries = new Map();
  async getDirectoryHandle(name) {
    if (!this.entries.has(name)) this.entries.set(name, new Directory());
    return this.entries.get(name);
  }
  async getFileHandle(name) {
    return { createWritable: async () => {
      let text = "";
      return { write: async (value) => { text = value; }, close: async () => { this.entries.set(name, text); } };
    } };
  }
}
const storage = new Storage();
const folder = new Directory();
const out = {};

records.chooseFolder("/chosen/card", folder);
records.addRecord("/chosen/card/foveonic/a.x3f.foveonic.json", "card recipe");
storage.setItem("foveonic:/chosen/card/foveonic/a.x3f.foveonic.json", "stale page copy");
out.writableRead = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", storage);
await records.writeRecord("/chosen/card/foveonic/a.x3f.foveonic.json", "edited", storage);
records.writeRecord("/chosen/card/foveonic/ratings.json", "first", storage);
await records.writeRecord("/chosen/card/foveonic/ratings.json", "second", storage);
out.writableFile = folder.entries.get("foveonic").entries.get("a.x3f.foveonic.json");
out.writableRatings = folder.entries.get("foveonic").entries.get("ratings.json");
out.writableReread = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", storage);
out.writablePageCopy = storage.getItem("foveonic:/chosen/card/foveonic/a.x3f.foveonic.json");

records.chooseFolder("/chosen/files", null);
records.addRecord(`/chosen/files/${records.pickedPath("b.x3f.foveonic.json")}`, "picked recipe");
out.pickedRead = records.readRecord("/chosen/files/foveonic/b.x3f.foveonic.json", storage);
records.writeRecord("/chosen/files/foveonic/b.x3f.foveonic.json", "edited", storage);
out.pickedReread = records.readRecord("/chosen/files/foveonic/b.x3f.foveonic.json", storage);
out.pickedPageCopy = storage.getItem("foveonic:/chosen/files/foveonic/b.x3f.foveonic.json");

records.chooseFolder("/chosen/card", null);
out.choosingAgainForgets = records.readRecord("/chosen/card/foveonic/a.x3f.foveonic.json", new Storage());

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

    def test_settings_stay_in_page_storage(self):
        self.assertEqual(self.out["settings"], "settings")

    def test_picked_records_go_where_the_engine_looks(self):
        self.assertEqual(self.out["pickedNames"],
                         ["foveonic/b.X3F.foveonic.json", "foveonic/ratings.json", "b.X3F", "notes.json"])


if __name__ == "__main__":
    unittest.main()
