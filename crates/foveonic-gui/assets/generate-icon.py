"""Derive light/dark beveled artwork and compile one native macOS icon with automatic appearances."""

import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET

SVG = "http://www.w3.org/2000/svg"
ET.register_namespace("", SVG)
ET.register_namespace("xlink", "http://www.w3.org/1999/xlink")
MINIMUM_MACOS_VERSION = "15.0"  # Match the native bundle's oldest supported runtime.


def foreground(assets, dark=False):
    """Let Composer supply the native mask and edge around the full-bleed terrazzo."""
    logo = ET.parse(assets / "logo.svg")
    root = logo.getroot()
    root.remove(root.find(f"{{{SVG}}}g[@id='tile']"))
    root.find(f"{{{SVG}}}g[@id='terrazzo']").attrib.pop("clip-path")
    for node in root.iter():
        color = node.attrib.pop("data-dark", None)
        if dark and color:
            if "stroke" in node.attrib:
                node.set("stroke", color)
            node.set("stop-color" if "stop-color" in node.attrib else "fill", color)
    name = "foreground-dark.svg" if dark else "foreground.svg"
    target = assets / "Foveonic.icon/Assets" / name
    target.parent.mkdir(parents=True, exist_ok=True)
    ET.indent(logo)
    logo.write(target, encoding="unicode")


def compile_icon(assets, output):
    """Write the native asset catalog, fallback ICNS, and compiler-owned icon metadata."""
    output.mkdir(parents=True, exist_ok=True)
    # Composer previews omit Dock margins. Use the production compiler so
    # macOS supplies the correct padding, sizes, and automatic appearances.
    subprocess.run([
        "xcrun", "actool", "--compile", str(output), "--platform", "macosx",
        "--minimum-deployment-target", MINIMUM_MACOS_VERSION, "--app-icon", "Foveonic",
        "--standalone-icon-behavior", "all",
        "--output-partial-info-plist", str(output / "partial.plist"),
        str(assets / "Foveonic.icon"),
    ], check=True)


def export_png(compiled, output, size=1024):
    """Extract the default static rendition for non-macOS window icons and review."""
    with tempfile.TemporaryDirectory(prefix="foveonic-iconset-") as work:
        iconset = Path(work) / "Foveonic.iconset"
        subprocess.run(["iconutil", "-c", "iconset", str(compiled / "Foveonic.icns"), "-o", str(iconset)], check=True)
        names = {
            16: "icon_16x16.png", 32: "icon_32x32.png", 64: "icon_32x32@2x.png",
            128: "icon_128x128.png", 256: "icon_256x256.png",
            512: "icon_512x512.png", 1024: "icon_512x512@2x.png",
        }
        shutil.copyfile(iconset / names[size], output)


def export_startup_images(assets, tool):
    """Export the Composer appearances at 2x for the 128-point loading-window icon."""
    for appearance, rendition in [("light", "Default"), ("dark", "Dark")]:
        output = assets / f"startup-{appearance}.png"
        subprocess.run([
            str(tool), str(assets / "Foveonic.icon"), "--export-image",
            "--output-file", str(output),
            "--platform", "macOS", "--rendition", rendition,
            "--width", "128", "--height", "128", "--scale", "2",
        ], check=True)
        # Composer can export Display P3. egui interprets the decoded bytes as sRGB.
        subprocess.run([
            "sips", "--matchTo", "/System/Library/ColorSync/Profiles/sRGB Profile.icc", str(output),
        ], check=True)


def generate():
    assets = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--size", type=int, choices=[16, 32, 64, 128, 256, 512, 1024], default=1024)
    parser.add_argument("--output", type=Path, default=assets / "icon.png")
    parser.add_argument("--compile-dir", type=Path, help="retain compiled resources for an app bundle")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--foregrounds", action="store_true", help="only refresh the two Composer SVGs")
    mode.add_argument("--startup-images", action="store_true", help="export startup appearances instead of the native fallback icon")
    parser.add_argument("--preview-tool", type=Path)
    args = parser.parse_args()
    foreground(assets)
    foreground(assets, dark=True)
    if args.foregrounds:
        return
    if args.startup_images:
        tool = args.preview_tool
        if tool is None:
            developer = Path(subprocess.check_output(["xcode-select", "-p"], text=True).strip())
            tool = developer.parent / "Applications/Icon Composer.app/Contents/Executables/ictool"
        export_startup_images(assets, tool)
        return
    with tempfile.TemporaryDirectory(prefix="foveonic-icon-") as work:
        compiled = (args.compile_dir or Path(work)).resolve()
        compile_icon(assets, compiled)
        export_png(compiled, args.output, args.size)


if __name__ == "__main__":
    generate()
