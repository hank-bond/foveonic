---
summary: "Versioned application changes supply the initial notes for draft GitHub Releases."
kind: reference
---

# Changelog

## Unreleased

### New functionality

- Quattro: Noise and Detail have switches that turn off noise cleanup and Smooth/Crisp in color and monochrome.
- Merrill: Open photographs from the original SIGMA SD1. They use the same processing as the SD1 Merrill. The SD1 has no FCBlue color mode.
- Merrill: Detail has an Align layers option, off by default. It measures in each photo how far the middle and bottom sensor layers sit from the top layer and moves them back, which reduces color fringes toward the corners.
- Merrill: Detail has a Defringe option, off by default. After Align layers it matches the layers' local position and sharpness, which reduces the remaining fringes at edges.
- Command line: `--align-layers` and `--defringe` select these options, and `foveonic layer-offsets` prints the measured offsets.

### Behavior changes

- **Breaking:** Settings are saved in `settings.v2.json`. Presets and family defaults hold the values of the controls they were saved from, so one preset can hold Merrill and Quattro values and saving under an existing name adds to it. Settings from 0.11.1 and earlier are brought over on request, as before. 0.11.1 does not read the new file.
- Pasting settings, applying a preset or a default gives each photo only the controls its camera architecture offers, and says which values a photo kept because its camera does not take them. A batch export of a photo whose saved recipe holds such a value uses the camera's value, as the editor shows it, instead of failing.
- **Breaking:** Command line: `convert` replaces `batch`. It writes each photo beside its original unless `--output DIR` names a folder, and takes the inputs only: `foveonic batch out/ card/` becomes `foveonic convert card/ --output out/`.
- Command line: `--recipe` chooses where each photo's recipe starts: the camera's defaults (`camera`, the default), the app's defaults for its camera family (`defaults`), a preset saved in the app over the app's defaults, as the app applies it to a photo opened without edits (`preset:NAME`) or the photo's saved edits as the app opens them (`sidecar`). Editing options apply on top. A preset the app does not have stops the command before any photo is converted.
- A Finder preview that uses a preset applies it over the camera family's default recipe, as applying the preset in the app to a photo without edits does.
- Command line: `--tiff-color-space`, `--size` and the adaptive tone limits are listed with the output options. A white balance or color mode a photo's camera does not offer, or a value outside its range, no longer stops a batch: the photo keeps its camera's value and the command line says so. `--verbose` also lists options a photo's camera architecture does not have.

### Bug fixes

- Pasting a Quattro recipe onto a Merrill photo no longer resets the Merrill photo's noise and detail controls.

## 0.11.1

### New functionality

- Settings has an Appearance group that chooses a light or dark interface: System, the default, follows your computer's setting, and Light or Dark overrides it. The area around the photograph keeps its own black or white background.
- Linux: The AppImage carries update information, so AppImageUpdate and similar tools can update it to the latest release.

### Bug fixes

- The first launch no longer quits with "The workspace was not ready in time" when preparing graphics programs takes more than 10 seconds, as it can on integrated graphics.
- Presets and family defaults from Foveonic 0.9 and earlier, which 0.10 and 0.11 no longer read, can be brought over again, along with every setting saved by 0.10 and 0.11. When earlier settings are found and none from this version, the app asks once whether to bring them over or start fresh. Settings lists them under Earlier versions, with Bring over and Remove, until you remove them. Bringing them over adds only what your current settings lack and leaves the earlier files as they were.

### Behavior changes

- Where the system has no light or dark setting the interface is now light, not dark. Linux desktops now set it: until now every Linux desktop showed the dark interface.
- Settings are saved in `settings.v1.json`, whose name carries its format version. Earlier versions do not read it, and the settings they saved stay as they were.

## 0.11.0

### New functionality

- Try Foveonic in a web browser at [foveonic.app/try](https://foveonic.app/try/), without installing it. It follows the latest published release, and [foveonic.app/canary](https://foveonic.app/canary/) follows the development version. It needs WebGPU and JavaScript Promise Integration, which current desktop Chrome and Edge have. When the browser may write to the folder you choose, edits and ratings are saved there, and the page can reopen that folder next time. Exports arrive as downloads. JPEG XL export, the disk cache and import copies are not available there.
- Windows and Linux: Photographs show in your monitor's colors ([#5](https://github.com/hank-bond/foveonic/issues/5)). Until now both showed sRGB colors unconverted, so they looked too saturated on wide-gamut screens.
  - Windows: The app converts to each monitor's color profile, as assigned in Windows color management. With Advanced Color on, through Auto Color Management or HDR, Windows converts instead, and under HDR photographs sit at your SDR content brightness.
  - Linux: On X11 the app converts to the profile the desktop sets for the first screen. On Wayland, KDE Plasma 6.3.2 and later convert colors to the screen's profile themselves, so the app leaves conversion to them, and colors outside sRGB now reach that conversion instead of being clipped first, where the graphics driver supports it. Desktops that do not, such as GNOME, show the notice below.
  - A new Display profile setting chooses an ICC profile file to convert to when the system does not convert colors itself.
  - Where the app cannot tell which profile your screen has, as on a Wayland desktop that does not convert colors itself, such as GNOME, the Settings button is tinted and Settings explains how to choose a profile. Got it, or choosing a profile, dismisses the notice for good. A screen without an assigned profile shows sRGB, as in other color-managed apps, and Settings says so.
- Settings has a Help group that chooses when help popovers appear: on hover, as before, or only while holding ⌘ (Ctrl on Windows and Linux).

### Behavior changes

- Reference methods are now called Camera, because they follow each camera family's own processing. Saved edits and presets are unaffected.
- Automatic values live in their slider rows. The A button beside Exposure, Sharpen, ColorDQ gain and the highlight correction Threshold is gone. In Auto the value box reads auto and the handle is blue. A blue mark on the track shows the automatic value whenever it is known. ⌘-click (Ctrl-click on Windows and Linux) the value box or the slider to turn Auto on or off, or type `auto` to turn it on. Dragging or typing a number sets a manual value.
- Cache memory has an Automatic checkbox, on by default. With a separate graphics card it keeps 4 GB of system memory and uses the card's memory less a margin. On shared memory, as on Apple silicon, it uses 2 GB in all, as before. A 2 GB setting saved by earlier versions, the old default, loads as Automatic. With a separate graphics card, a value you set is the system-memory target and can lower the card's limit.
- GPU work starts only when it fits in the graphics memory free at that moment, as the card reports it, so other programs using the card are less likely to run the app out of graphics memory.
- The preview starts in Speed when settings are new. A saved Quality choice is kept.
- **Breaking:** Linux: The AppImage is now named `Foveonic-0.11.0-x86_64.AppImage`, the form the AppImage catalog expects. Scripts that download it by its 0.10.0 name need the new one.

### Bug fixes

- Linux: The AppImage starts on desktops without the X11 keyboard library `libxkbcommon-x11`, which it now includes. The tar.gz archive still needs it installed.
- The navigator no longer goes blank while a newly opened photo refines. Across inspection outputs, channel views and crops it keeps showing the photo's last rendered image until the new one is ready.
- Merrill: The navigator keeps the photograph's shape at the Medium RAW size instead of squashing it.
- The navigator's zoom row is centered and its buttons no longer shift as the zoom percentage changes.
- After leaving Crop or rotating a photograph so that it shows larger, the view now renders the finer image it needs instead of staying on a coarser one.
- Dehaze Auto can be turned off while the view renders in Speed.
- macOS and Linux: Recipes, ratings, import history, imported copies and exports get ordinary file permissions, so other users of a shared folder can read them. A replaced file keeps its own permissions.

## 0.10.0

### New features

- Linux: Packaged builds, as an AppImage and a tar.gz, alongside macOS and Windows.
- macOS: Choose how Finder's space-bar preview renders. Settings has a Finder previews group with the size (reduced or full), the processing (Speed or Quality) and, for each camera family, the recipe: camera defaults, your family default or one of your whole-editor presets. Changes apply to the next preview.

### Performance improvements

Measured against 0.9.3 on an Apple Silicon Mac (M1 Pro, 120 Hz display). Times are medians of two passes of 5 runs each, averaged, and count whole 120 Hz frames (8.3 ms); drags are pooled over 6 launches.

| | 0.9.3 | 0.10.0 | |
|---|---|---|---|
| Open eight photographs together | 1500 ms | 1020 ms | 1.5× faster |
| Open one photograph | 238 ms | 147 ms | 1.6× faster |
| Edit eight photographs at once | 92 ms | 33 ms | 2.8× faster |
| Edit while short of memory | 150 ms | 79 ms | 1.9× faster |
| Rapid edits replacing each other | 184 ms | 95 ms | 1.9× faster |
| Drag Exposure on six Quattro photographs, time between updates | 89 ms | 23 ms | 3.9× faster |
| Drag Exposure on eight Classic photographs | 67 ms | 27 ms | 2.5× faster |
| Drag a noise control on four Merrill photographs | 172 ms | 56 ms | 3.1× faster |
| Drag a noise control on eight Merrill photographs | 217 ms | 128 ms | 1.7× faster |
| Peak memory, eight photographs | 2.1 GB | 1.3 GB | 36% less |
| Peak memory, eight photographs with the disk cache warm | 3.2 GB | 2.0 GB | 36% less |

The window kept drawing at the display's 120 Hz throughout every drag on both versions. Opening a single photograph in Speed peaks about 240 MB higher than in 0.9.3.

- Sliders update the photo sooner while you drag, most of all when editing several photographs at once. The app now uses wgpu 30, each photograph waits only for its own GPU work, and GPU work for the photos on screen is admitted against a small time budget so the window keeps drawing smoothly.
- Zoomed Merrill photographs at every RAW size, and zoomed Quattro photographs, show the visible part first and then the whole image. The visible part now matches the same part of the whole image exactly, rotated photographs included.

### Bug fixes

- The app no longer stops responding for up to about a minute, with a spinning cursor on macOS, when the computer is short of memory. Loading a photograph onto the GPU no longer holds up drawing the window.
- macOS: When the graphics driver abandons GPU work, the render runs once more, and fails with an error if that fails too. The app used to show and cache an image the GPU never finished.
- A render that runs out of GPU memory runs once more on its own instead of crashing the app.
- sd Quattro: Photographs taken with manual or adapted lenses open instead of being reported as damaged ("nonfinite camera matrix"). The camera records no aperture for such lenses, so processing uses the stand-in aperture the camera itself records (f/8).
- The window's toolbar no longer jumps to two rows and back while the window is resized.
- Linux: The app no longer crashes or hangs when quitting with NVIDIA drivers. Threads that still held GPU resources could outlive the app's exit.
- Merrill: Tonal Ranges and Adaptive Tone no longer misjudge brightness near the left, right and bottom edges of a photograph. Their brightness guide read the sensor's masked border as black image, which shifted tones in a band several hundred pixels deep along those edges. Photographs edited with either control change there. Local Contrast changes slightly at the very edge. Photographs at default settings are unchanged.
- Classic: Tonal Ranges and Adaptive Tone no longer misjudge brightness near the edges of a photograph, for the same reason. These photographs are small, so the change reaches up to about 600 pixels in from every edge. Universal sharpening no longer reads the masked border at the outermost pixels. Photographs at default settings are unchanged.
- DNG export with Universal saturation no longer applies a saved Reference saturation amount on top of it. A photograph whose Reference amount had been moved away from 1 before switching to Universal exported more or less saturated than it looked.

### Behavior changes

- Universal saturation, Color Editor and advanced color saturation change very slightly for colors near the edge of the color gamut, by at most about 1 in 65,000 on well under one percent of samples. The gamut boundary is now found to full precision, so colors already on the edge are no longer pulled slightly inward.
- Photographs are decoded from their files only when shown or exported. Nothing decodes or prepares nearby photos ahead of time any more, and the disk cache no longer stores decoded sensor data, which lowers memory use while browsing and editing. Opening a photo takes a little longer, about 40 ms for a Merrill. The cache still reads nearby photos' capture details and previews ahead, now without reading whole files, and covers every camera family. The cache status dots beside filenames and the per-camera cache switches are gone.
- Merrill: Color photographs change very slightly along the seams between processing tiles, by at most a few 8-bit codes on a small fraction of one percent of pixels. Color conversion and ColorDQ now run once on the whole image instead of on each tile before the tiles are joined.

### Breaking changes

- Application settings start from their defaults once after updating. They now live in their own `settings.json` and are saved when you change them, so preferences, presets and camera-family defaults saved by earlier versions are not carried over. We are sorry for the lost setup. The earlier values are not deleted; they stay, unused, in the application folder's `app.ron`.
- The disk cache settings start from their defaults once, and the cache built by earlier versions is deleted when the app first starts. Its stored previews and capture details are read again as you browse.

## 0.9.3

Open photographs faster by decoding them on every processor core, and render and pan Quattro photographs with less waiting.

### Performance improvements

- Open original photographs faster. Each compressed sensor layer, and the camera calibration, is split into pieces decoded on all processor cores, and each piece decodes four parts at once on its core. Classic SD9, SD10 and SD14 photographs decode four rows at once. Opening times on an Apple Silicon Mac, compared with 0.9.2:

  | Photograph | 0.9.2 | 0.9.3 | |
  |---|---|---|---|
  | Merrill, HI | 130 ms | 37 ms | 3.5× faster |
  | DP3 Merrill, MED | 69 ms | 24 ms | 2.9× faster |
  | DP3 Merrill, LOW | 40 ms | 16 ms | 2.5× faster |
  | DP0 Quattro | 275 ms | 57 ms | 4.9× faster |
  | DP2 Quattro | 244 ms | 48 ms | 5.1× faster |
  | sd Quattro H | 316 ms | 56 ms | 5.7× faster |

  This matters most where nothing is decoded ahead of time, such as opening a photograph from Finder or Preview. The trade-off is memory: decoding every layer at once holds more while a photograph opens, so peak memory is up to about 100 MB higher than in 0.9.2, and after browsing several photographs memory can stay about that much higher.
- Quattro: Pan around a zoomed photograph faster when Reference sharpening is off, by preparing a smaller margin around each region.
- Quattro: Render with less memory and work by reusing intermediate buffers, applying the reconstruction residual in place and converting limited chroma straight to camera RGB. Full-size renders are up to 28% faster, for example 881 → 634 ms for a DP0 Quattro in Speed.
- Quattro: In Speed, shorten two filters below their ISO limits and sample half the taps of the coarse color filter at native size.
- Use less memory for Clarity: its six blur levels share one buffer instead of allocating two for each level.
- Merrill: In Speed, sample highlight restoration's donor colors on a grid of at most about a million points.
- Repair Quattro's sparse blue defects in one pass instead of one per cluster.
- Measure Dehaze's brightness with direct histograms when its color is set manually.

### Behavior changes

- Classic: Open photographs with noise reduction on, as Merrill photographs already do, including in Finder previews and from the command line. Photographs with a saved recipe keep their setting. Noise reduction makes a full-size Classic render about 65 ms slower on an M1 Pro.
- Speed may look very slightly different from Quality in Quattro photographs below ISO 400 or 800, and in Merrill photographs with clipped highlights. Quality is unchanged.

### Bug fixes

- Quattro: Render sd Quattro photographs that failed with "blue mismatch first scan row would read an uninitialized reference counter" ([#3](https://github.com/hank-bond/foveonic/issues/3)). A blue repair run may now start on the first row it scans.
- macOS: Show the app's own Dock icon, including its dark version when the Dark icon style is selected, instead of a fixed light image.
- Windows: Keep the window clear of the taskbar wherever it sits, and shrink a remembered window that no longer fits the screen. On a screen too small for the minimum window size, the minimum gives way so the whole window stays reachable.

### Sources for the faster decoding

- **[Parallelising Huffman decoding](https://dougallj.wordpress.com/2022/07/30/parallelising-huffman-decoding-and-x86-disassembly-by-synchronising-non-self-synchronising-prefix-codes/)** (Dougall Johnson, 2022). The method we use to find safe places to split a compressed stream so its pieces can decode at the same time. We use it for both the sensor data and the camera calibration.
- **[Parallel Huffman Decoding with Applications to JPEG Files](https://www.openu.ac.il/home/wiseman/computer2003.pdf)** (Klein and Wiseman, 2003). The research behind it: why this kind of stream falls back into step soon after an arbitrary split.
- **[Huff0](https://github.com/Cyan4973/FiniteStateEntropy)** (Yann Collet), the Huffman decoder in zstd, and Klaus Post's [Go port](https://pkg.go.dev/github.com/klauspost/compress/huff0). It decodes four independent streams interleaved on one core so their lookups overlap. We decode four verified lanes of each piece the same way.
- **[Prefix Sums and Their Applications](https://www.cs.cmu.edu/~guyb/papers/Ble93.pdf)** (Guy Blelloch, 1993). How the camera-calibration pieces fit back together: each piece decodes as if it started from zero, then is shifted by the running total of the pieces before it.
- **[FlashRAW 0.5.0](https://github.com/ybouane/flashraw/tree/v0.5.0).** Its [bit reader](https://github.com/ybouane/flashraw/blob/v0.5.0/crates/flashraw-core/src/bits.rs) shaped ours, and its [parallel entropy decoder](https://github.com/ybouane/flashraw/blob/v0.5.0/crates/flashraw-codecs/src/par_entropy.rs) showed the same idea working in other raw formats.

## 0.9.2

Preview X3F photographs in Finder with the space bar, and render the same camera defaults from the command line as in the app.

### Performance improvements

- Merrill: Edit Fine detail without recomputing the broad blur when Coarse detail is unchanged.
- Quattro: Compute the detail mask only when sharpening needs it, so Universal and disabled sharpening skip it.
- Quattro: Reuse intermediate image buffers and speed up shading and blue filtering. On an Apple M1 Pro, native Quality rendering completed 5.3% faster on the DP3 Quattro and 1.9% faster on the DP2 Quattro. Rendered images are unchanged.
- Use less memory for command-line renders and Quick Look previews: GPU pipelines are built only when a photograph needs them, and Quattro processing reuses its intermediate buffers. On an Apple M1 Pro, peak memory when rendering a full-size photograph in Quality:

  | Photograph | 0.9.1 | 0.9.2 |
  | --- | --- | --- |
  | SD9 | 0.41 GiB | 0.32 GiB |
  | SD14 | 0.55 GiB | 0.47 GiB |
  | DP3 Merrill | 0.75 GiB | 0.68 GiB |
  | DP2 Quattro | 1.84 GiB | 1.62 GiB |
  | sd Quattro H | 2.50 GiB | 2.22 GiB |

### New functionality

- Preview an X3F photograph in Finder and Quick Look with the space bar. The preview renders the camera's default recipe at a size that fills the screen, or shows the camera's embedded image if rendering fails.
- Show X3F thumbnails in Finder from the camera's embedded image, upright and framed like the photograph.
- Show X3F capture details in Finder's gallery panel, Get Info and Spotlight search: camera, lens, focal length, aperture, shutter speed, ISO, exposure compensation, exposure program, metering, size and date taken. Finder treats X3F files as camera raw images while Foveonic is installed, so it also offers Convert Image for them, which macOS cannot perform for X3F and which produces an empty file.

### Behavior changes

- Exported files describe the lens from its recorded focal length and aperture (for example "30mm F2.8", or "24-70mm" for a zoom) instead of recording a numeric lens ID. The exported lens specification now covers ranges recorded largest-first, records a zoom's widest aperture only for the end it was shot at, and no longer records the narrowest aperture as the widest at the long end. A bracketed frame records its own exposure bias rather than the dial setting.
- The information panel and the browser's columns and sorting use the camera's own EXIF where the file carries it, as exports do, so Quattro files show details that were missing.
- The command line starts each photograph from its camera defaults, as the app does. Merrill photographs render with noise reduction on, and a Merrill photograph taken in Monochrome renders in monochrome unless `--rendering color` is given.
- Open Merrill photographs edited in 0.3.0 or 0.4.0 with Noise and Detail switched off using the camera default, noise reduction on. Photographs switched off in later versions stay off.
- `--wb` and `--mode` are optional. Without them, the command line uses the white balance and color mode recorded in the photograph, called As Shot in the app.

## 0.9.1

Treat every photograph in a group alike: update them together, and crop or rotate any of them.

### Performance improvements

- Update every photograph of a group in step while a slider is dragged. One photograph no longer takes most of the updates while the others wait for the drag to end.
- Keep one version of each processing stage in memory instead of one for every slider value visited, and release cached data to render a group together.

Measured on an Apple M1 Pro with the published 0.9.0 app and 0.9.1: six Merrill photographs, a 3,000 ms white-balance drag and a 768 MiB cache. Each figure is the median of seven drags.

| Updates shown during the drag | 0.9.0 | 0.9.1 |
| --- | --- | --- |
| Photograph 1 | 51 | 16 |
| Photograph 2 | 17 | 13 |
| Photograph 3 | 3 | 15 |
| Photograph 4 | 3 | 14 |
| Photograph 5 | 2 | 14 |
| Photograph 6 | 2 | 14 |

### New functionality

- Arrange several photographs as an equal grid with a switch beside the viewport's background switch.

### Behavior changes

- Show Crop and Rotate on every displayed photograph, selected or not. A drag edits the photograph it starts on. The tool bar's crop ratio, orientation switch and reset, and Reset rotation, apply to every selected photograph.
- Size each row or column of photographs separately so that the smallest photograph is as large as it can be, and keep the browser's order unless another shows it clearly larger.
- Hold the arrangement of photographs still while Crop or Rotate is in use.

### Bug fixes

- Stop thumbnails and photographs from blanking for a frame when they update.
- Mark no crop ratio in the Crop menu when the selected photographs' ratios differ.

## 0.9.0

Open and edit groups of photographs much faster, with every editing tool working across the group.

### Performance improvements

- Open a group of photographs in less than half the time, and edit a group without multi-second pauses.
- Render photographs together when cache memory allows, each at the size it is shown, while preserving useful cached inputs.
- Reuse fitted-image output for browser previews and refresh previews behind active editing.
- Prioritize visible images, navigator and scopes, then browser thumbnails. Make full-image completion while idle optional.
- Preserve useful native detail while a new zoomed area renders, and keep each photograph's image on screen while it renders again.
- Merrill: Skip a noise reduction step when the camera's settings make it a no-op.

Measured on an Apple M1 Pro with the published 0.8.4 and 0.9.0 apps.

| Time | 0.8.4 | 0.9.0 | Change |
| --- | --- | --- | --- |
| Open eight photographs | 8,379 ms | 2,923 ms | −65% |
|   ├ Merrill | 4,606 ms | 2,300 ms | −50% |
|   ├ Quattro | 12,395 ms | 4,302 ms | −65% |
|   └ Classic | 2,394 ms | 2,428 ms | +1% |
| Rapid edits across eight photographs settle | 3,032 ms | 250 ms | −92% |
| Edit eight photographs while memory is tight | 2,836 ms | 184 ms | −94% |
| Slowest 5% of edits across eight photographs | 2,979 ms | 130 ms | −96% |
| Typical edit across eight photographs | 135 ms | 123 ms | −9% |
| Remove a photograph while it renders | 423 ms | 33 ms | −92% |
| Edit one photograph | 37 ms | 39 ms | +5% |
| Open one photograph | 587 ms | 575 ms | −2% |

| Peak memory | 0.8.4 | 0.9.0 | Change |
| --- | --- | --- | --- |
| Open eight photographs | 3.7 GB | 2.0 GB | −47% |
|   ├ Merrill | 3.3 GB | 1.5 GB | −53% |
|   ├ Quattro | 3.8 GB | 2.5 GB | −34% |
|   └ Classic | 1.4 GB | 1.1 GB | −24% |
| Edit eight photographs | 4.0 GB | 2.0 GB | −51% |
|   ├ Merrill | 3.4 GB | 1.4 GB | −58% |
|   ├ Quattro | 3.8 GB | 2.5 GB | −34% |
|   └ Classic | 1.5 GB | 1.1 GB | −25% |
| Rapid edits across eight photographs | 3.7 GB | 2.1 GB | −44% |
| Open one photograph | 1.2 GB | 1.0 GB | −15% |
| Edit one photograph | 1.2 GB | 1.0 GB | −11% |

Each row uses eight photographs from a mix of cameras: two Merrill, two Quattro, one Quattro H and three from the SD9, SD10 and SD14. Where the cameras differ by more than ten percentage points, indented rows repeat the measurement with eight photographs from one camera family alone. Classic covers the SD9 to SD15 and the first DP cameras. The single photograph is a Merrill. Merrill noise reduction is on, as it is by default. 0.9.0 also sharpens Merrill photographs by default, which 0.8.4 did not.

### New functionality

- Apply Before/After to every actively edited photograph, using its own Camera or Defaults settings.
- Use Shift-drag, Shift-scroll or pinch, and Shift-double-click to move and zoom the editing group together.
- Edit one photograph or several with the same slider. It shows the group's values as a range and moves every photograph by the same amount.
- Nudge a focused value with Up and Down by the digits it shows, and with Option for the last digit.
- Apply Reset, presets, saturation clipping, automatic exposure compensation and quarter turns to every edited photograph. Reset returns each photograph to its own camera values, and a preset reaches the photographs of its camera family.
- Use the white balance, dehaze and color pickers with several photographs. Click any edited photograph to apply the result to all of them.
- Apply inspection views and comparison to every photograph in the viewport.
- Show one progress bar for a group update, with a mark for each photograph, and keep the last render time until new work starts.
- Open the macOS download without the **Open Anyway** step. The app is now notarized by Apple.

### Behavior changes

- **Breaking:** Merrill: Follow the original sharpening by default. Photographs set to automatic sharpening, including ones already edited, render sharper than before.
- **Breaking:** Open a photograph with defaults and a warning when its saved recipe is damaged or was written by a newer version. The next edit replaces that recipe. Earlier versions left it untouched.
- **Breaking:** Remove the `--wb` and `--mode` launch options.
- Keep automatic values editable. Editing an automatic value makes it manual, and turning Auto off keeps the value shown.
- Reset the white balance adjustment on every edited photograph when choosing a white balance, and keep each photograph's own exposure when turning Auto off.
- Disable navigator and scopes during multi-edit without moving the editing controls. Copy settings, Save preset and Set as default need one edited photograph.
- Simplify editing outlines and resize image tiles continuously with either side panel.

### Bug fixes

- Keep group zoom anchored within each photograph's displayed view and group panning at the same on-screen distance across different aspect ratios.
- Merrill: Zoom into and render photographs with noise reduction on Windows integrated graphics, where the app could previously stop or freeze.
- Restore browser thumbnails after reloading a folder.
- Keep Shift-arrow selection in the browser extending from where it left off.

## 0.8.4

Improve capture metadata and exported-file compatibility across supported cameras.

### Changes

- Store exposure and lens values in compact EXIF form for better compatibility with photo viewers and websites.
- Preserve descriptive lens names, metering modes and ISO values from standard camera metadata.
- Write the required format and color declarations for each export type.
- Fix TIFF directory and metadata alignment, normalize padded image identifiers and omit malformed comments.
- Preserve Unicode comment byte order when exporting.

## 0.8.3

Faster Classic highlight recovery.

### Changes

- Reduce redundant work in Classic highlight recovery while preserving the rendered result.

## 0.8.2

Fix Windows startup and processed-photo exports, and make support reports easier to share.

### Changes

- Fix an Access denied error when publishing completed exports on Windows.
- Fix a startup stack overflow introduced in 0.8.1 on Windows.
- Keep local support logs across launches, with per-run and full-history copying from Log.
- Refresh decoded and preview cache recency correctly on Windows.
- Keep color-range renaming from scheduling image processing, including multi-photo edits.
- Keep rapid clicks on different photos from accidentally triggering double-click zoom.
- Use the desktop GPU configuration consistently in Windows command-line tools and tests.
- Preserve small color corrections in ColorField recovery.
- Keep HDR adjustments accurate near full strength.
- Keep highlight grouping and signed scope counts stable at boundary values.
- Preserve highlight evidence at very coarse processing grids.
- Preserve sensor calibration rounding across graphics drivers.

## 0.8.1

Preserve capture metadata in processed photographs.

### Changes

- Carry available camera, lens, exposure, capture date, authorship and location metadata from X3F files into DNG, TIFF, JPEG, PNG and JPEG XL exports. Exported dimensions and orientation match the processed image.
- Reduce memory use when loading Merrill photographs, preparing previews and exporting images.
- Bound browser loading memory and recover from GPU preview upload failures with a usable error state.
- Show a responsive startup window with progress while graphics processing is prepared.
- Reduce stack usage when retaining photographs for multi-editing.

## 0.8.0

White balance picking, rotation, streamlined previews and an initial Windows build.

### Changes

- Add an initial Windows x64 build using DirectX 12. The Windows app uses an sRGB display fallback; monitor-profile-aware wide-gamut presentation remains available on macOS.
- Replace the previous preview choices with Quality and Speed. Both choose image resolution automatically as you zoom, while Quality retains denser scene estimates and Speed can use faster approximations. Photographic and DNG exports always use Quality.
- Edit several selected photographs together using relative sliders, explicit numeric values and mixed-value dropdowns. Crop, rotation and picking remain focused on the active photograph.
- Add a native-detail loupe and refine viewport rendering so zoomed regions can show detail while the overview remains visible. Pointer mode combines photograph selection and panning, and comparison layouts fit the photographs' aspect ratios.
- Improve editing responsiveness through reduced-resolution sensor processing, retained intermediate work and asynchronous render coordination. Optimize Adaptive Tone and automatic Dehaze estimation for the selected processing policy.
- Add optional performance capture for investigating processing and presentation delays.
- Pick a neutral area directly in the photograph to set Custom white balance. The eyedropper sits beside White Balance Mode and works across supported camera families, with independent Warmth and Tint adjustments and saved settings for previews and exports.
- Add Straighten, Rotate Freehand and relative 90-degree Rotate Left/Right tools. Use R for the selected rotation tool and Shift+R to cycle tools. Straighten accepts either a dragged line or two clicks and aligns the line to the nearest horizontal or vertical axis.
- Crop and rotation share one editing view, with automatic interior framing to avoid black corners. Saved rotation, crops and output dimensions stay consistent across previews, photographic exports and editable DNGs.
- Refine the photograph toolbar with distinct rotation icons, compact split buttons and menus aligned to their buttons. Show recent tool messages beside Log, and clear that status when Log is opened.
- Support Merrill MED and LOW RAW files, including SD1 Merrill LOW. Preserve the photograph's aspect ratio when stored sensor samples have different horizontal and vertical spacing, including crop, rotation and export geometry. Rows + Columns noise cleanup remains unavailable for LOW Merrill files.
- Add reduced RAW processing for Classic SLR MED/LOW and Quattro LOW through their existing camera recipes. These paths have reference-derived and synthetic rendering/export checks. Independent reduced Classic and Quattro originals remain unverified.
- Report damaged or incomplete X3F files by name with advice to copy or download the original again. Keep unsupported formats and file-access errors distinct, and retain technical causes for diagnosis.

## 0.7.2

Smoother Smart preview editing and faster repeated Merrill edits.

### Changes

- Smart preview retains completed viewport detail while scrubbing and reuses rendering work across viewport and whole-photograph refinement, reducing flicker and repeated work.
- Reuse bounded Merrill repair preparation across edits for faster repeated rendering.
- Developer profiling can attribute rendering work to individual processing nodes.
- Foveonic is now licensed under AGPL-3.0.

## 0.7.1

Light-appearance and processing fixes, a choice of photograph background, and smoother browsing and editing.

### Changes

- Fix light appearance across shared buttons, menus, slider tracks and section headers. Switching system appearance retains consistent layout and numeric formatting.
- Process now requires picked photos or changed hidden decisions in Import mode. Checking and then unchecking a photo no longer leaves an empty batch enabled. Successfully saved decisions stop being pending, and disabled Process states explain what is needed on hover.
- Add a sun/moon group at the right end of the viewport control row for black or white photograph backgrounds. Remember the choice independently of system appearance, without changing photo settings or rerendering. Narrow viewport controls scroll beside the fixed group.
- Open folders in the background and reuse browser ordering and layout so large folders keep the interface more responsive.
- Zoomed Smart edits show Full-resolution viewport detail over the previous image before completing the whole photograph. Edits that require whole-photo processing go directly to Full.
- Reduce Merrill Reference speckle-processing stalls at low thresholds while preserving the existing rendered result.
- Parallelize automatic Dehaze color analysis while retaining its existing result.

## 0.7.0

Adaptive starting renders, dehaze, saved crops and more export formats, with improved colour controls and a quieter workspace.

### Changes

- Adaptive tone offers Natural and Strong starting renders on Classic, Merrill and Quattro. Regional analysis brings shadow detail into view and compresses bright detail, responding to Exposure without changing the artistic tone sliders. Shared profile limits remain available for tuning.
- Dehaze adds automatic or picked shadow colour and a shared dark-signal protector across camera families. Zero Amount bypasses the operation, and automatic colour estimation runs only when selected.
- Exposure's A button compensates for recorded dial, bracket or combined exposure compensation. Manual edits release A, clicking A again returns to zero, and camera defaults retain the automatic choice rather than one photograph's measured value.
- Advanced Color Range offers a centred colour wheel, named custom ranges, direct photograph picking and dragging, and one selected-range preview at a time. Basic and Advanced share consistent controls and clipping protection.
- Prevent saturation clipping is enabled by default and shared by Reference, Universal and Color Range saturation. Turning it off retains the preference for boosting muted colours while allowing stronger colourfulness and possible hue shifts. Saturation sliders use a symmetric displayed range with a stronger positive response.
- Crop photographs with corner and edge handles, a dragging grid, original or custom aspect ratios, and an orientation switch. Saved crops apply to previews and every export format. C selects Crop, H or Enter returns to Hand, and a double-click in Crop resets to the full photograph.
- Export JPEG, RGB8/RGB16 PNG and lossless or lossy JPEG XL alongside TIFF and DNG. JPEG XL offers adjustable quality and encoding effort, including its slow archival setting. Colour-managed exports preserve the selected destination space, including wide-gamut JPEG XL in ordinary image viewers. TIFF adds LZW and ZIP compression.
- Full, Fast and Smart previews share denoised rendering where reduced previews are supported. Smart refines visible detail before the full photograph, and Draft is removed.
- Merrill Compact speckle repair replaces all three layers with shared donor pixels. Its threshold slider now starts at 0.2. Neutralize and its three range controls share one visible group.
- Improve Color Field recovery at clipped highlight boundaries and correct sd Quattro sparse sites before reduced previews.
- Shared control sizes, responsive rows, compact menus and a centred photograph toolbar improve editing consistency. Local Contrast is labelled Clarity. Processing one selected photograph now enables Process when its recipe and destination are ready.
- Progress and latency move below the browser. A session Log retains file operations and errors. New errors highlight Log in red until it is opened, and successful rendering no longer clears their history.

### Alpha settings

Retired experimental settings and migration readers have been removed. Older editing sidecars or presets containing those fields may need to be reset.

## 0.6.0

### Changes

- Merrill Noise offers joint multiscale sensor-layer filtering, with Rows and Rows + Columns choices. Both reduce broad color blotches. Rows + Columns also applies broader shield-based correction and can change shadow tint. Reference remains the default.
- Independent Directional banding targets narrow lines and wider stripes in both directions, with Fine and Coarse strength and size controls. It works with either noise method in Color and Monochrome. Reference banding and its row-correction switch now live together in Noise.
- Train a User noise profile from lens-cap captures in the Noise section menu. Profiles learn noise and banding weights plus camera-specific hot-pixel locations, applied only to a matching camera serial. Provided weights remain available and cover untrained ISOs.
- Compact speckle cleanup offers threshold and 3, 5 or 7 pixel size choices for bright points and small clusters. Highlight protection uses original sensor values so white balance does not hide unclipped speckles from detection. Isolated near-clipped spikes in dark surroundings can also be repaired while supported highlights remain protected.
- Neutralize shadows selectively reduces green and magenta casts in dark, nearly gray regions. Strength starts at zero, with shadow, color and hue selectivity controls.
- Merrill Detail offers stronger Fine and Coarse amounts up to three. Improve weak-color protection during texture restoration and fix block artifacts from unmapped border weights.
- Faster Merrill row estimation, band-strength edits, shadow-neutrality edits and joint filtering through shared measurements, guarded buffer reuse and bounded active-photo caching. Bounded processing submissions reduce temporary GPU resource overlap during export.
- Merrill captures recorded as Monochrome open in Monochrome automatically. Switching to Color restores ordinary color processing. The layer mixer now uses a CIE chromaticity guide with a fixed dashed selection triangle.
- Browse photographs in grid, list or large views with star ratings, metadata sorting and search. Compare highlighted photographs while retaining one active editing session. Filename tooltips show capture details, and context menus offer copy-path and Finder actions.
- Save and apply editing-section presets and camera-family defaults. White balance adds warmth and tint adjustments, with transient Before comparisons independent of saved edits.
- Tone, Saturation and Color Range are separate editing sections with independent bypasses, resets, presets and processing choices. Universal Saturation offers gamut-aware Amount and Contrast plus overlapping Shadows, Midtones and Highlights adjustments. Reference saturation remains available independently of the Tone method.
- Edit subject colors directly in the photograph with the Color Range eyedropper or D. Drag horizontally for Hue and vertically for Lightness, together in one gesture. Option/Alt + vertical adjusts Saturation. Configure the axes and sensitivity from the adjacent settings button or by right-clicking the photograph. Escape exits and Space pans.
- Performance settings group thumbnail memory, decoded disk-cache size, background workers and look behind/ahead. Thumbnail retention uses a configurable memory budget, defaulting to 256 MiB, instead of a fixed image count.
- Unavailable destinations appear red. Workspace status and errors fit on one toolbar line with full details on hover. Destination availability is checked in the background.

## 0.5.0

### Changes

- Color Editor offers eight color ranges plus All Colors, with Hue, Saturation and Lightness controls. Monochrome shares the Lightness response while retaining its sensor-layer mixture. Existing six-color sensitivity edits migrate automatically.
- Shared photographic controls across Classic, Merrill and Quattro, including Quattro H: spatial HDR ranges, Local Contrast and selectable Universal sharpening. Reference methods remain available and retain their defaults.
- Merrill Monochrome now offers independent Fine and Coarse detail with size controls. Fix flat, patchy recovered highlights in its noise filtering while preserving bright texture.
- DNG can bake active Color Editor, HDR, Local Contrast and Universal sharpening while retaining camera tone presentation in its profile. Chromatic edits use the selected pre-tone rendition. Keep the X3F and sidecar to revise baked edits.
- Processing settings can include or omit each editing section, remembered independently for Browse/Import and DNG/TIFF. Submitted batches retain their frozen settings, and copied sidecars retain the full authored recipe.
- Editing sections can be reordered with compact drag handles. Color Editor has an independent checkbox below Tone and Color by default. Disabled controls retain their values, and section order is saved separately from photo edits.
- Correct linear inspection brightness and scopes across camera code scales, improve interactive checkpoint reuse, and keep numeric readouts within three significant digits.
- Group decoded-cache storage, previews and scheduling into one source module, preserving cache behavior and compatibility.

## 0.4.2

Usability improvements to make importing a better experience.

### Changes

- Browser thumbnails load visible photographs first, then prepare the rest of the folder without requiring scrolling. Larger previews no longer hold up the thumbnail queue.
- Selected-photo loading and rendering take priority over thumbnails, processing batches and speculative caching. Scrolling promotes newly visible thumbnails, and switching folders discards stale preview work.
- Copy the viewed photograph's settings with Command/Ctrl+Shift+C and paste with Command/Ctrl+Shift+V to all highlighted photographs, or the viewed photograph when none are highlighted. Browse saves edits asynchronously, while Import keeps them in memory until processing. Text and numeric fields retain their normal keyboard behavior.
- Fix a late preview-cache miss that could leave an evicted browser thumbnail blank.

## 0.4.1

### Changes

- Merrill Noise and Detail now have independent controls. Fine and Coarse detail each have an amount and size, with neutral defaults tuned for a gentler portrait rendering. Chroma and Luma cleanup no longer add the earlier detail contrast effect.
- Faster Merrill noise filtering and detail edits, with unnecessary filtering skipped for neutral or disabled controls. The same reconstruction serves Full, Fast, Smart viewport refinement, TIFF and DNG processing.
- One Detail change inspection view shows the combined Fine/Coarse brightness adjustment. Merrill Auto sharpening now starts at zero, with manual sharpening kept separate.
- Noise, Detail, Tone and Color, and Refinement can be bypassed while retaining their settings. Disabled controls stay visible. Compact label columns, brighter slider tracks, and grouped detail controls give sliders more room.
- Existing Merrill recipes retain their cleanup settings and use neutral detail defaults when the new texture controls are absent. Quattro retains its own reconstruction controls.
- Hold Option/Alt while navigating the browser with arrow keys to retain the zoom and viewport position across photographs. Shift+arrow extends the highlighted selection.
- Browse processing handles all highlighted photographs with frozen edits. Processing settings offer Overwrite or Rename on conflicts, defaulting to Overwrite for rendered files, copied originals and their sidecars.
- DNG exports preserve available capture details, including date, camera, lens, exposure, aperture and ISO.
- Background cache decoding cancels obsolete queued work when the selection moves. Interactive work and submitted processing take priority over cache maintenance, and batches avoid filling the decode cache unnecessarily.
- Support X3F 3.1 headers consistently across RAW decoding, metadata and preview reads.

Apple Silicon downloads target macOS 15 or later. They are Developer ID signed and unnotarized. First launch may require **Open Anyway** in macOS Privacy & Security settings. Interactive display behavior on macOS 15 and across multiple monitors still needs user testing.

## 0.4.0

### Changes

- Merrill Smart now renders the zoomed viewport at Full quality before refining the whole photograph. The completed Full image stays ready for panning, with shared sensor corrections and noise context reused between stages.
- Faster Merrill processing at tile boundaries and better reuse of earlier processing when editing Smart previews.
- Standalone Fast keeps Noise and Detail enabled when requested, processing at quarter resolution. Smart starts with a lighter Draft recipe that skips optional Noise and Detail before Full refinement.
- Color-managed display on macOS uses the monitor's selected profile across the viewport, navigator and browser previews, preserving colors beyond sRGB on capable displays.
- Application settings offer Monitor, sRGB, Adobe RGB and ProPhoto RGB (ROMM) viewing limits. Switching the display gamut redraws immediately without reprocessing the RAW or changing exports.
- Embedded previews honor camera color-space metadata and valid embedded ICC profiles across supported camera architectures. Rendered previews retain their gamut in the temporary cache, regardless of the selected viewing limit.
- A ready decoded-photo cache now includes metadata and embedded preview inputs, avoiding additional source-file reads when opening a cached photograph. This reduces waiting on SD cards and other slow sources.

Apple Silicon downloads target macOS 15 or later. They are Developer ID signed and unnotarized. First launch may require **Open Anyway** in macOS Privacy & Security settings. Interactive display behavior on macOS 15 and across multiple monitors still needs user testing.

## 0.3.0

### Changes

- Apple Silicon builds now target macOS 15 Sequoia or later, with compatible icon resources. Sequoia runtime testing is still pending user feedback.
- Browse and Import open folders recursively, with photographs grouped by subfolder.
- Import mode keeps source cards and folders free of editing writes. Pick photographs, hide rejects, and remember imported or hidden files at the destination for the next review.
- One Process action uses saved settings for DNG, TIFF and TIFF color space. Import can copy originals directly or process them and keep originals and edits in an `x3f` subfolder.
- Background batches freeze the submitted edits and yield to interactive browsing and rendering.
- Decoded-photo caching follows a configurable neighborhood around the selected photograph, defaulting to three behind and seven ahead. A configurable pool decodes sensor layers in photo order, with lower priority than interactive work.
- Fast and Smart previews now support Merrill color photographs. Fast uses filtered half-width, half-height previews, and Smart refines the whole image to Full above 100% zoom for detail and panning.
- Merrill Fast skips row correction and Noise and Detail while preserving the saved controls for Full. New Merrill photographs start with Noise and Detail enabled, and existing saved choices remain unchanged.
- Faster Merrill GPU row correction, clearer cache readiness, and consistent browser picking and hiding shortcuts across the workspace.

Apple Silicon downloads target macOS 15 or later. They are Developer ID signed and unnotarized. First launch may require **Open Anyway** in macOS Privacy & Security settings.

## 0.2.0

### Changes

- Classic camera support with color and monochrome rendering, TIFF export, and experimental editable DNG export.
- Quattro and Quattro H color and dedicated monochrome rendering, TIFF export, and experimental editable DNG export.
- Fast and progressive Smart previews for Quattro and Quattro H, clearer rendering progress, and a configurable decoded-photo disk cache.
- Local and Global Color Field highlight recovery for Merrill, with deterministic GPU processing and a shared Highlights control.
- Embedded X3F thumbnails, faster Classic Auto white balance, and faster Quattro repair preparation.
- Developer ID signing for Apple Silicon downloads on macOS 26 or later. Downloads are not notarized and may require **Open Anyway** in macOS Privacy & Security settings on first launch.

## 0.1.1

### Changes

- Grouped Open and TIFF export controls, with TIFF color-space selection beside Export TIFF.
- More consistent spacing, centered file-count and zoom controls, and compact dropdowns with clear disclosure arrows.
- TIFF export in sRGB, Adobe RGB, or ProPhoto RGB with matching embedded profiles. The camera's stored space remains the default.
- Camera-derived Auto sharpening alongside manual amounts and Off. Existing settings retain their previous behavior.
- Higher-quality TIFF resizing using the reference implementation's photographic filter instead of bilinear sampling.

## 0.1.0

### Changes

- GPU processing for Merrill X3F photographs through a desktop editor and batch CLI.
- Color and monochrome rendering, including a sensor-layer monochrome mixer.
- Noise and detail controls, sharpening, highlight restoration, bad-pixel repair, speckle removal, and banding correction.
- Automatic editing sidecars, folder browsing, navigator, scopes, and pipeline inspection with input/output and difference views.
- TIFF export and experimental linear DNG export.
- Embedded photographic help and downloadable example photographs.
- Native macOS light/dark icons, Cargo-based app packaging, and unsigned Apple Silicon release builds for macOS 26 or later.
