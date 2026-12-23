"""Check the layered italic f, both palettes and native Composer settings."""

import importlib.util
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest import mock
import xml.etree.ElementTree as ET

ASSETS = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("generate_icon", ASSETS / "generate-icon.py")
ICON = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ICON)


class IconTests(unittest.TestCase):
    def test_startup_exports_share_the_composer_document_and_explicit_appearances(self):
        with mock.patch.object(ICON.subprocess, "run") as run:
            ICON.export_startup_images(ASSETS, Path("composer-tool"))
        self.assertEqual(run.call_count, 4)
        for call, (appearance, rendition) in zip(run.call_args_list[::2], [("light", "Default"), ("dark", "Dark")]):
            command = call.args[0]
            self.assertEqual(command[:2], ["composer-tool", str(ASSETS / "Foveonic.icon")])
            self.assertEqual(command[command.index("--rendition") + 1], rendition)
            self.assertEqual(command[command.index("--output-file") + 1], str(ASSETS / f"startup-{appearance}.png"))
            self.assertEqual(command[command.index("--scale") + 1], "2")
        for call, appearance in zip(run.call_args_list[1::2], ["light", "dark"]):
            command = call.args[0]
            self.assertEqual(command[:2], ["sips", "--matchTo"])
            self.assertTrue(command[2].endswith("sRGB Profile.icc"))
            self.assertEqual(command[-1], str(ASSETS / f"startup-{appearance}.png"))

    def test_native_document_disables_glass_without_muting_source_colors(self):
        document = json.loads((ASSETS / "Foveonic.icon/icon.json").read_text())
        group = document["groups"][0]
        self.assertFalse(group["specular"])
        self.assertFalse(group["translucency"]["enabled"])
        self.assertEqual(group["shadow"]["opacity"], 0)
        self.assertFalse(group["layers"][0]["glass"])
        colors = document["fill-specializations"][0]["value"]["linear-gradient"]
        self.assertGreater(float(colors[0].split(":")[1].split(",")[0]), float(colors[1].split(":")[1].split(",")[0]))

    def test_one_document_specializes_background_and_foreground(self):
        document = json.loads((ASSETS / "Foveonic.icon/icon.json").read_text())
        # Plain fields take precedence over specializations in Composer. Do not
        # retain them as a second path: it silently ignores the dark artwork.
        self.assertNotIn("fill", document)
        light, dark = document["fill-specializations"]
        self.assertNotIn("appearance", light)
        self.assertEqual(dark["appearance"], "dark")
        self.assertEqual(light["value"]["orientation"], dark["value"]["orientation"])
        colors = dark["value"]["linear-gradient"]
        top, bottom = [list(map(float, c.split(":")[1].split(","))) for c in colors]
        self.assertTrue(all(0 <= b < t < 0.3 for t, b in zip(top[:3], bottom[:3])))
        self.assertEqual(top[3], 1)
        self.assertEqual(bottom[3], 1)
        layer = document["groups"][0]["layers"][0]
        self.assertNotIn("image-name", layer)
        self.assertEqual(layer["image-name-specializations"], [
            {"value": "foreground.svg"},
            {"appearance": "dark", "value": "foreground-dark.svg"},
        ])
        for variant in layer["image-name-specializations"]:
            self.assertTrue((ASSETS / "Foveonic.icon/Assets" / variant["value"]).is_file())

    def test_composer_artwork_matches_the_editable_logo(self):
        with tempfile.TemporaryDirectory() as directory:
            assets = Path(directory)
            shutil.copyfile(ASSETS / "logo.svg", assets / "logo.svg")
            for dark, name in [(False, "foreground.svg"), (True, "foreground-dark.svg")]:
                ICON.foreground(assets, dark)
                path = Path("Foveonic.icon/Assets") / name
                self.assertEqual((assets / path).read_bytes(), (ASSETS / path).read_bytes())

    def test_appearances_share_the_curves_and_colored_plates(self):
        folder = ASSETS / "Foveonic.icon/Assets"
        light = ET.parse(folder / "foreground.svg")
        dark = ET.parse(folder / "foreground-dark.svg")
        for svg in [light, dark]:
            self.assertIsNone(svg.find(".//*[@id='tile']"))
            self.assertIsNone(svg.find(".//*[@data-dark]"))
            terrazzo = svg.find(".//*[@id='terrazzo']")
            self.assertNotIn("clip-path", terrazzo.attrib)
            chips = terrazzo.findall(f"{{{ICON.SVG}}}path")
            self.assertTrue(chips)
            for chip in chips:
                self.assertEqual(chip.get("fill"), chip.get("stroke"))
            face = svg.find(".//*[@id='italic-f']")
            self.assertIn("C", face.get("d"))
            self.assertIsNotNone(svg.find(".//*[@id='inset-face']"))
        self.assertEqual([p.get("d") for p in light.iter(f"{{{ICON.SVG}}}path")],
                         [p.get("d") for p in dark.iter(f"{{{ICON.SVG}}}path")])
        for layer in ["red-layer", "green-layer", "blue-layer"]:
            query = f".//*[@id='{layer}']"
            self.assertEqual(ET.tostring(light.find(query)), ET.tostring(dark.find(query)))
        self.assertEqual(light.find(".//*[@id='top-layer']").get("fill"), "#28282c")
        self.assertEqual(dark.find(".//*[@id='top-layer']").get("fill"), "#d9e2ef")
        self.assertNotEqual(ET.tostring(light.find(".//*[@id='face']")),
                            ET.tostring(dark.find(".//*[@id='face']")))


if __name__ == "__main__":
    unittest.main()
