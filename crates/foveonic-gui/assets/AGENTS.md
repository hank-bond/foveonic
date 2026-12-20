---
summary: "Desktop assets contain italic f icon artwork and reviewed photographic-help comparisons."
---

# Desktop assets

Photographic-help manifests, PNGs, and provenance live in [`help/`](./help/AGENTS.md). The [README capture recipe](./gui-screenshot.json) and generated `gui-screenshot.webp` are maintained through the explicit [screenshot workflow](../../../docs/gui-screenshot.md). Do not regenerate that image during ordinary builds. The chromaticity mixer uses the unchanged CIE spectral-locus table in `cie1931-locus.csv`. Its source and CC BY-SA 4.0 license are retained in `cie1931-locus-LICENSE.txt`. The remaining guidance here describes application-icon artwork.

Edit [`logo.svg`](./logo.svg) for the italic f, its directional bevel and the three coloured plates. The SVG uses light colours by default. Each `data-dark` value gives the alternate fill or gradient stop colour. The inset face exposes more of the bevel at small widths in renderers that support SVG media queries. The README and website use the standalone SVG. [`logo-x.svg`](./logo-x.svg) preserves the previous artwork.

`generate-icon.py` removes the standalone tile and resolves the colours for both transparent 1024×1024 SVGs in `Foveonic.icon/Assets/`. Run `python3 crates/foveonic-gui/assets/generate-icon.py --foregrounds` to refresh just those layers. Both raster export commands below also refresh them.

The owner-created [`Foveonic.icon/icon.json`](./Foveonic.icon/icon.json) controls native backgrounds and platform rendering. It pairs a graphite f with a light background and a silver f with a charcoal background. Keep foreground glass, specular effects, translucency and group shadow disabled. Use specialization arrays alone because Composer gives plain `fill` or `image-name` fields precedence over the variants.

Xcode 26 or later's `actool` compiles the document with a macOS 15 deployment target with `--standalone-icon-behavior all`, producing `Assets.car`, `Foveonic.icns`, and compiler-owned icon plist keys. [`cargo xtask bundle`](../../xtask/AGENTS.md) compiles the checked-in Composer document and packages these resources in a local `.app` with a stable bundle identifier. Normal builds do not regenerate artwork or require Python. macOS selects supported icon appearances according to system icon settings, with the generated ICNS available on older systems; the Rust app does not set a static Dock image. Direct `cargo run -p foveonic-gui` launches are not the supported macOS icon workflow. The separate dark document and static Dock override were removed.

The native export command uses `iconutil` to extract the default ICNS rendition as `icon.png` for non-macOS windows. Its opaque tile spans 824 pixels, centered with 100-pixel margins in the 1024 canvas; these margins come from Apple's compiler. Composer's `ictool` preview fills the canvas and is unsuitable as a direct Dock image.

`startup-light.png` and `startup-dark.png` are 256-pixel images for the 128-point loading-window image. These deliberately fill the canvas because they are in-window artwork. The native bundle still owns the Dock icon and its platform margins. The startup panel selects the rendition from egui's effective system theme.

The current f PNGs were rendered with AppKit pending native export. They use the standalone SVG's radial background and outline. The startup images fill a 256-pixel square. The static window icon uses the previous compiled tile bounds. Each render averaged 4×4 samples per pixel. The native exports below will replace these backgrounds with the Composer gradients and system edges. Check both appearances on the Mac before accepting those exports.

Regenerate the startup appearances with the standalone Composer's generation-26 export tool.

```sh
python3 crates/foveonic-gui/assets/generate-icon.py --startup-images
```

Use `--preview-tool PATH_TO_ICTOOL` when Composer is installed elsewhere. Normal Rust builds embed the checked-in PNGs and do not invoke Composer.

Regenerate artwork and the static PNG from the repository root:

```sh
python3 crates/foveonic-gui/assets/generate-icon.py
python3 -m unittest discover -s crates/foveonic-gui/assets -p 'test_*.py'
```

Generation requires Xcode's macOS 26-capable `xcrun actool` and macOS `iconutil`. `--compile-dir /tmp/foveonic-icons` retains compiled resources for inspection. `--size 32 --output /tmp/icon-32.png` extracts the default small rendition with native margins; supported sizes are 16/32/64/128/256/512/1024. Native dynamic resources are build outputs, not an additional artwork source. Nothing is installed by generation.

The generator never overwrites `icon.json`. Reload the document in Icon Composer after outside edits before saving from the app. Do not edit generated foreground/raster files as a second artwork source.

[Apple's guidance](https://developer.apple.com/design/human-interface-guidelines/app-icons) specifies centered 1024×1024 square layers and system masking/effects, without a fixed foreground percentage. The [review plan](../../../plans/archived/icon-background.md) records research, owner rejection of Liquid Glass, and checks.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[help/](./help/AGENTS.md)** Manifest-driven photographic comparisons embed reviewed PNGs with labels, rendering settings, and source names.
- **[linux/](./linux/AGENTS.md)** Linux desktop integration names the app app.foveonic.Foveonic in its desktop entry and AppStream metadata.

### Source files

- **[generate-icon.py](./generate-icon.py)** Derive light/dark beveled artwork and compile one native macOS icon with automatic appearances.

<!-- INDEX:END -->
