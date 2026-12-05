---
summary: "Desktop assets contain layered-X icon artwork and reviewed photographic-help comparisons."
---

# Desktop assets

Photographic-help manifests, PNGs, and provenance live in [`help/`](./help/AGENTS.md). The [README capture recipe](./gui-screenshot.json) and generated `gui-screenshot.webp` are maintained through the explicit [screenshot workflow](../../../docs/gui-screenshot.md). Do not regenerate that image during ordinary builds. The chromaticity mixer uses the unchanged CIE spectral-locus table in `cie1931-locus.csv`. Its source and CC BY-SA 4.0 license are retained in `cie1931-locus-LICENSE.txt`. The remaining guidance here describes application-icon artwork.

`logo.svg` is the current editable revision: the original face polygon/projection, 24-unit slabs with 16-unit gaps, distinct cobalt/yellow-green/vermilion layers, and a softly lit graphite face. Its viewBox tightly bounds the projected geometry.

`generate-icon.py` derives a narrow inward bevel on the top X from that face's edges. Upper-left-facing edges are lighter; opposite edges are darker. The bevel is opaque and does not add refraction, blur, or a white outline. The dark artwork changes only the neutral top slab to softly lit silver; colored slabs and all geometry remain identical. Both generated foreground SVGs in `Foveonic.icon/Assets/` are unmasked transparent 1024×1024 canvases. The visible logo occupies 90% of the Composer canvas width as a review choice, not an Apple requirement.

The owner-created [`Foveonic.icon/icon.json`](./Foveonic.icon/icon.json) controls backgrounds and platform rendering. Its default specialization uses a near-white-to-cool-gray background and graphite X; its dark specialization uses a charcoal-to-near-black background and silver X. Foreground glass, specular effects, translucency, and group shadow are explicitly disabled for both. Use specialization arrays instead of retaining plain `fill` or `image-name` fields alongside them: Composer gives plain fields precedence and silently ignores those variants.

Xcode 26 or later's `actool` compiles the document with a macOS 15 deployment target with `--standalone-icon-behavior all`, producing `Assets.car`, `Foveonic.icns`, and compiler-owned icon plist keys. [`cargo xtask bundle`](../../xtask/AGENTS.md) compiles the checked-in Composer document and packages these resources in a local `.app` with a stable bundle identifier. Normal builds do not regenerate artwork or require Python. macOS selects supported icon appearances according to system icon settings, with the generated ICNS available on older systems; the Rust app does not set a static Dock image. Direct `cargo run -p foveonic-gui` launches are not the supported macOS icon workflow. The separate dark document and static Dock override were removed.

`iconutil` extracts the compiled default ICNS rendition as `icon.png` for non-macOS window icons and regression checks. Its opaque tile spans 824 pixels, centered with 100-pixel margins in the 1024 canvas; these margins come from Apple's compiler. Composer's `ictool` preview fills the canvas and is unsuitable as a direct Dock image. No manual mask, padding, or guessed shrink factor is added.

`startup-light.png` and `startup-dark.png` are 256-pixel Composer previews for the 128-point loading-window image. These deliberately fill the canvas because they are in-window artwork. The native bundle still owns the Dock icon and its platform margins. The startup panel selects the rendition from egui's effective system theme.

Regenerate the startup appearances explicitly with the standalone Composer's generation-26 export tool:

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

Edit `logo.svg` for projection/palette/slab changes; edit the Composer document for background/platform styling. The generator never overwrites `icon.json`. Reload the document in Icon Composer after outside edits before saving from the app. Do not edit generated foreground/raster files as a second artwork source.

[Apple's guidance](https://developer.apple.com/design/human-interface-guidelines/app-icons) specifies centered 1024×1024 square layers and system masking/effects, without a fixed foreground percentage. The [review plan](../../../plans/archived/icon-background.md) records research, owner rejection of Liquid Glass, and checks.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[help/](./help/AGENTS.md)** Manifest-driven photographic comparisons embed reviewed PNGs with labels, rendering settings, and source names.
- **[linux/](./linux/AGENTS.md)** Linux desktop integration names the app app.foveonic.Foveonic in its desktop entry and AppStream metadata.

### Source files

- **[generate-icon.py](./generate-icon.py)** Derive light/dark beveled artwork and compile one native macOS icon with automatic appearances.

<!-- INDEX:END -->
