# Foveonic

<img src="crates/foveonic-gui/assets/logo.svg" width="200" alt="Application icon">

A photo editor for Sigma X3F files, focused on speed, flexibility, and attractive results. Edit individual photographs or process a whole batch. This is not a hand-made project.

![Foveonic editing an X3F photograph](crates/foveonic-gui/assets/gui-screenshot.webp)

## What you can do

- Work with Sigma's older SD and DP cameras, Merrill cameras and the original SD1, Quattro, and Quattro H.
- Adjust exposure, colour, highlights, noise, and detail while keeping your original files untouched. Edits save automatically alongside your photographs.
- Start with Natural or Strong adaptive tone, bring out detail with dehaze, and save crops with preset or custom aspect ratios. Straighten a horizon or rotate freehand, with automatic cropping to keep corners inside the photograph.
- Rate, search and compare photographs, save editing presets, and adjust a subject's colour by dragging directly on the image.
- Create black-and-white images by mixing the original sensor layers, rather than simply removing colour from the finished image.
- Choose Quality for complete processing or Speed for faster previews. Both adapt resolution to the displayed photograph. Zoom or use the loupe for native detail. Exports always use Quality.
- Export finished photographs or prepare them for further editing in another application.

## Finished photographs or DNG?

**TIFF, JPEG, PNG and JPEG XL** bake in your adjustments for a finished photograph. TIFF offers uncompressed, LZW and ZIP output. PNG and lossless JPEG XL can preserve the full 16-bit rendering. JPEG XL also offers lossy compression and adjustable encoding effort for smaller archives.

**DNG** leaves more flexibility for further editing in a raw editor. Some processing is still baked in, and other editors may interpret the colours and tone differently. DNG export is experimental.

## Get Foveonic

Download the Mac app from the [latest release](https://github.com/hank-bond/foveonic/releases/latest). The app targets Apple Silicon Macs running macOS 15 Sequoia or later. Interactive Sequoia compatibility awaits feedback from users running macOS 15.

The app is signed and notarized by Apple. Releases before 0.9.0 are not notarized and need **System Settings → Privacy & Security → Open Anyway** on first launch.

On Linux, from 0.10.0 onward, download the `x86_64.AppImage` (named `linux-x64.AppImage` before 0.11.0), make it executable and open it. It needs a 64-bit desktop with Vulkan graphics drivers and glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36 or newer). The `linux-x64.tar.gz` archive holds the app without the AppImage's bundled keyboard libraries, so it also needs `libxkbcommon-x11`; extract it anywhere and run `Foveonic-linux-x64/bin/foveonic-gui`.

On NixOS with flakes enabled, run `nix run github:hank-bond/foveonic` (the first run compiles Foveonic, which takes several minutes), or add the flake's package to your system to get a menu entry.

Want to try it out? Download a photograph from the [example collection](https://github.com/hank-bond/foveonic/releases/tag/example-photographs), then open the file or its folder in Foveonic.

See the [changelog](CHANGELOG.md) for what's new.

If you need help with a problem, see how to [copy and share support logs](docs/support-logs.md).

## Command line

From a source checkout with Rust and Cargo installed:

```sh
# Export a TIFF
cargo run --release -p foveonic -- render photo.x3f photo.tiff --wb Sunlight --mode Standard

# Export a DNG for further editing
cargo run --release -p foveonic -- render photo.x3f photo.dng --wb Sunlight --mode Standard

# Convert a folder of photographs to JPEG beside them, with their saved edits
cargo run --release -p foveonic -- convert card/ --format jpeg --recipe sidecar

# Convert them into another folder with a preset saved in the app
cargo run --release -p foveonic -- convert card/ --output exports/ --recipe "preset:Soft light"
```

The first two examples use daylight white balance and the Standard colour mode over the camera's defaults. `--recipe` starts each photo from its camera's defaults (`camera`, the default), the app's defaults for its camera family (`defaults`), a preset (`preset:NAME`) or its saved edits as the app opens them (`sidecar`), and the editing options change that. The output's extension chooses `render`'s format. An existing output is kept: `render` refuses it and `convert` adds `-1`, `-2` to the new name. `--conflict overwrite` replaces it instead. `--help` lists every editing control with its range.

## Build the Mac app

You'll need macOS 26+, Rust 1.88+ with Cargo, CMake, and Xcode 26+ with its command-line tools selected. See [building from scratch](docs/building.md) for setup on each platform. From the repository root:

```sh
cargo xtask bundle
```

The app is created at `target/release/Foveonic.app`. To build and launch it instead, use `cargo xtask run`.

## License

Foveonic is licensed under the [GNU Affero General Public License](LICENSE), version 3 or (at your option) any later version. Third-party components retain their own licenses and notices.
