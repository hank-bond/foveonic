---
summary: "Make Foveonic a general raw editor with Fujifilm RAF as the stress test: one camera description, steps with methods, one owner for an original, and a mosaic path to the shared RGB boundary."
---

# General raw editor

**Next** — Review the handover and catalogue X3F assumptions for the command-line RAF probe. Implementation waits for the [cleanup review](./coherence-cleanup.md).

**Review goal** — One agreed RAF reaches the shared RGB adjustments. Record which source and recipe boundaries it tested and which mosaic questions remain.

## Direction (owner, 2026-11-26)

Simplification continues under the first [design principle](../docs/architecture/principles.md#keep-one-owner-and-one-path). Branches on the camera are scattered through the app. Each concept gets one home, with one place to edit and test it.

Foveonic is becoming a general raw editor. Fujifilm RAF is the first camera outside X3F and the only one targeted now. RAF is the stress test that keeps the simplification practical. Partial RAF pieces may ship, as long as they have the shape that full support will use. User-facing end-to-end RAF editing is not a goal yet.

Not planned yet: generalizing the Universal nodes for mosaic sensors, a general denoiser, lens corrections, film simulations and other makers.

Recorded picture settings drive Auto (owner, 2026-12-06): each family maps the settings its files record onto editing controls, per [recorded settings](../docs/specs/recorded-settings.md). RAF reads Fujifilm's picture settings through the same mapping. FlashRaw gives broad camera support; Foveonic adds its own Fujifilm reader for the maker note's picture settings (film simulation, dynamic range and the rest) and for family-specific features, rolled out per family as time allows (owner, 2026-12-06).

Simplification comes first (owner, 2026-11-26). Supporting several cameras will add much more complexity, so the current app must be as simple and clean as possible before that path starts, even if it takes many passes.

Each item below needs a design discussion and owner approval before implementation. This plan does not authorize implementation. The agreed decisions are in [camera pipelines](../docs/specs/camera-pipelines.md).

## Identifying and decoding a source

The [family owns decoding](../docs/specs/camera-pipelines.md#decisions). Today [opening a source](../crates/foveonic/src/source.rs) and [reading metadata alone](../crates/foveonic/src/render.rs) both call X3F directly. The [full reader](../crates/foveonic/src/x3f/mod.rs) decompresses samples before resolving the family from camera properties. Shared source validation still checks individual Sigma models and the sample layouts cover only RGB triplets and packed Quattro cells.

**Refactor scope.** Migrate the existing X3F paths together. The [CLI](../crates/foveonic/src/main.rs) and [folder browser](../crates/foveonic-gui/src/browser/folders.rs) filter candidates with `is_x3f`. The [preview reader](../crates/foveonic/src/preview.rs) parses X3F directly. Keep directory filtering cheap. Only inspect file contents when a caller asks to read a candidate.

**Tick.** Compare passing the reader’s parsed sections directly to family code with retaining a reader that answers subsequent requests. Exercise a direct open and a metadata-only read. Measure bytes read, repeated parsing, peak memory and latency. Keep the simplest design that lets families reuse a decoder and preserves selective reads.

**Checks.** Exercise Classic, Merrill and Quattro through the same interface. Include an EXIF fallback, an unknown model and a damaged file. Verify matching capture facts, preview pixels and full renders. Check that metadata and preview requests skip sensor decompression and a direct open reuses information already read during identification. Preserve file-change detection and cancellation.

Use a second reader in tests to expose assumptions about X3F properties and layouts. Confirm the boundary with the RAF probe in item 8. Adding a format should require a reader and registration, with any new family’s own code. Discovery, shared loading and existing host callers should stay unchanged.

## Work

Order follows dependency. The probe starts early so that it shapes items 2 to 5. Done so far: the [camera family](./archived/camera-family.md) (item 1's first part), the [capture record's first three steps](./archived/capture-record-slices.md) (item 5) and the [sensor-to-RGB boundary](./archived/sensor-to-rgb-boundary.md).

- [ ] **1. One camera description per photo.** Its [camera family](./archived/camera-family.md) slices are done. It owns the family, supported controls, defaults, preview scales, exposure range and the stage list. Other code reads it. The [cleanup tracks](./coherence-cleanup.md#tracks) check how callers choose the family and the photograph's defaults.
- [ ] **2. A recipe organised by step.** Its first two slices are done: the `RenderParameters` type and `RenderParameters::for_export`. The step-organised recipe remains. Reshaped on 2026-11-27 and 28, see Decided: request parameters leave the recipe, omitted steps use the default after [recipe migration](../docs/specs/camera-pipelines.md#decisions), and the recipe is organised by step.
  - [x] The nine request fields are one `RenderParameters` type, still carried by the recipe as a never-saved field. Output size and TIFF color space stop being saved. TIFF renders are byte-identical; DNGs differ only in the embedded recipe text, with identical image data in all eight pairs.
  - [x] `RenderParameters::for_export` states what an export changes. The GUI's comparison helpers stay: they count output size and tone tuning as part of the edits and ignore only scale, quality, region and the estimate request, so they are not simply "everything but the parameters".
  - Not lifting `RenderParameters` out of the recipe type now (owner, 2026-11-28). The engine derives modified recipe and parameter pairs together in about forty places, so a split means either several thousand mechanical lines for an owned request or hand-kept paired clones. It adds a compile-time guarantee and nothing the next camera needs. The step-organised recipe rebuilds the type anyway, so the saved recipe separates from the engine's request then.
  - Original wording: The camera's module owns its fields, validation, activation and defaults. Per-render parameters leave the saved recipe. Carries [split `Settings`](./coherence-cleanup.md). Changes the sidecar format.
- [ ] **3. Steps with methods, declared in core.** The camera description lists each step, its methods and its default, as data. Sensor-side builds stay hand-written in each family (2026-11-30, see [pipeline handover](../docs/specs/pipeline-handover.md#deferred)). Migrate the color step first, which delivers Linear and Uncorrected. Then tone, saturation and sharpening. Then Merrill noise, banding, speckles and highlights.
- [ ] **4. One editing panel that walks the declared steps.** Camera-specific method bodies remain as modules.
- [ ] **5. A camera-neutral capture record: step 4, the property map leaves the record.** Steps 1 to 3 are [done](./archived/capture-record-slices.md). Continues the [capture record](../docs/specs/capture-record.md) specification.
  - Left after step 3: Classic's two exposure-bias reads (`classic/white_balance.rs`, `classic/spatial_gain.rs`) prefer the embedded EXIF bias over `EXPCOMP` and accept any number, which is not what the record's exposure compensation does, so they stay the family's own. The EXIF writer still reads `WB_DESC` for the white balance tag, and `CaptureFacts` still resolves from the property map; both go with step 4. `Metadata::new` lives in the source module and calls up into the family code for `describe`. Metadata dereferences to its calibration for reading only; tests change `metadata.calibration` by name and describe the metadata again where they then read a choice or the window. `MetadataSummary::new` still has only test callers and `Metadata::synthetic` still states a family beside the model. `render::family_of` still returns a `Result` at about 80 call sites though it cannot fail. About twenty stored-size casts remain where four-value rectangles are built.
- [ ] **6. [Generalise source loading](#identifying-and-decoding-a-source).** Migrate existing callers during the refactor. Use the same entry points for the RAF probe.
- [ ] **7. A mosaic sample layout.** One plane with a color filter pattern, beside the three-layer layouts. Covers upload, reduced working scales and the disk cache.
- [ ] **8. RAF probe, command line only.** Decode one X-Trans RAF with FlashRaw, reach the shared RGB boundary and run the shared photographic adjustments. It may use FlashRaw's linear RGB output until the demosaic node exists. Record what each earlier item assumed about Foveon.
  - Moved from the handover (owner, 2026-11-30): shared edits re-enter the family through the family rather than a lookup from X3F metadata (Adaptive Tone's whole photo, the Color Editor's neutral color guide with its Foveon-only fields, the DNG bake's reference), and DNG methods move to an X3F-only trait. Done when the probe needs them, after items 5 and 6 settle how a photograph names its family.
- [ ] **9. Demosaic node.** Port the edge-aware filter bank without its cleanup and smoothing steps.
- [ ] **10. Uncorrected TIFF export.** Sensor RGB needs linear encoding and no destination color space. Decide which later stages are disabled and whether white balance applies.
- [ ] **11. Ratings in the photo's sidecar (owner, 2026-12-01).** Brought in from the [coherence cleanup](./archived/coherence-cleanup.md#carried-from-090): [Persisted stores](./archived/view-planning.md#persisted-stores-owner-direction-replaces-step-2-pieces-24) slice 3. One per-photo record holds edits and the rating, and anything else written per photograph goes through it. `ratings.json`, `foveonic::review` and the metadata loader's rating writer go, with the readers' wait for rating writes. Breaking change: existing ratings are not carried over, and the changelog says so. Its place in the order is not yet set. Item 4 of that plan's release-gate list, splitting view state out of `Settings` before the sidecar record is defined, comes first.

## Open decisions

- Whether Uncorrected applies white balance, and which later stages it disables.
- Whether steps before the shared RGB boundary and steps after it are declared the same way, or as two lists. Settled for building (2026-11-30): sensor-side builds stay hand-written in each family and everything after the handover is one shared function. Still open for the declaration of steps and methods (item 3).
- **Universal contrast placement (deferred).** Keep global Universal Contrast after the camera response during the refactor. In a separate photographic trial, compare applying the same luminance adjustment before and after the response on the same edits across camera profiles. Check the midtone pivot, highlight detail and color ratios. Include a neutral control and compare DNG reader output with TIFF. Local Contrast is a separate spatial adjustment and stays fixed in this comparison.
- Universal contrast in a DNG. With a Universal contrast of 0.3, what a DNG reader shows differs from the TIFF by mean 0.0072 and maximum 0.016 of full scale (SD9, Classic DNG residual test, 2026-11-30), against mean 0.0001 under Reference. `dng_settings` hands the contrast to the camera's own contrast curve. Universal contrast keeps each pixel's color ratios after the camera response, which a DNG profile's per-channel tone curve cannot state exactly. Awaiting the owner's choice of approach.

## Sensor-to-RGB follow-ups

Nothing here is decided against. Each is written down so it is picked up.

- **Standardise each family's CAMF reads (owner, 2026-12-01).** A survey counted about 150 Merrill, 170 Classic and 200 Quattro reads by key name inside the families, with the white balance gain composition written five times and the estimated ISO twice. Separate from the capture record.
- **Large CAMF tables may be expanded on every recipe build.** A Quattro's 377,000-value luma defect list goes through `defects::expand_records` from three call sites, and a Merrill's 431,000-value list through `repair::prepare_list`. Not read closely or timed. If it costs anything, the fix is expanding once per photo.
- **Merrill calibration reached from shared code,** at six entry points (see the capture data findings). Goes with item 8's re-entry through the family.
- **Browsing a library on slow or network storage (owner, 2026-12-01).** A summary read transfers the whole CAMF section, a few megabytes per Merrill or Quattro file, so more readers do not help when the transfer dominates. Cold and network reads are unmeasured. The owner expects fast local storage most of the time and wants the network case detected and optimised on its own later. Storing summaries is the likely answer there, and it needs an admission and eviction rule for small entries first.
- **The disk cache's admission and eviction rules are only in prose.** Eviction is in one place, admission is in four files, and a summary can come from the decode header, the selection record, the cache's memory or the browser's entry. Write the rules as one table in the spec and give the summary one stored home.
- **Equal grid should follow the photographs' shapes (owner, 2026-11-29).** With two vertical photographs the owner expects the two sections side by side, each tall. The equal grid ignores shapes today. A general rule, not yet agreed: keep every tile the same size, and choose the rows and columns that show the photographs largest given their actual shapes, so nothing names "vertical" or a count.
- **A four-photograph multi-edit used about 3 GB against a 2 GB limit (owner, 2026-11-29).** The trim never evicts photographs that are on screen or guarded by a render, and reports the overage when they alone exceed the target. Not investigated: what each of the four holds, and whether the session-kept results from the merged Adaptive Tone work raised it.
- **Measure reduced previews** against the build before the handover. Dehaze, Tonal Ranges and Adaptive Tone all read the cut image at reduced size, and only native size has been measured.
- **Measure timing and memory** of the handover on the MacBook, not the owner's machine. Later stages work on about 5% fewer pixels.
- **The route with noise reconstruction off** is not reachable from the command-line tool, so only the GPU tests check it.
- **Monochrome decides patch-ness from the settings**, where the color route is told by the technical build. Pass it the same way.
- **DNG framing is asserted for one color photograph.** Monochrome and rotated photographs are not checked.
- **Margin quality.** Whether the outermost columns and rows of Merrill's margin respond like the photograph has not been measured. Per-column means and noise on even subjects would show it.
- **The wide filters' boundary condition.** The brightness guide, Local Contrast and monochrome texture restoration reach past the frame and clamp. Judge from corrected output whether the guide should mirror or average only real pixels.
- **Typed masked areas.** Each family's shield lookups stay with the nodes that measure them until a second reader exists, which FlashRaw's frame description would be.
- **One type for the three exclusive cases** in Merrill's technical build: a patch, the whole frame and a reduced grid.
- **`reconstruction.layers` in the inspector.** The output exists but is not listed. Listing it needs help text, a channel classification and catalogue entries.
- **A high-ISO Merrill photograph** to measure the stitch-first change where ColorDQ is strongest.
- **Node names.** A whole monochrome render's cut nodes are named `region.mono` and `region.mono-neighbors`.
- **Inspection outputs before the cut** lie on the stored sensor, and later ones on the frame. The inspector should be checked for outputs it compares across that boundary.
- **Mirror for the brightness guide.** Its box means reach up to 976 working pixels and divide by a fixed width, so near an edge the one edge sample is counted many times. Mirror would weight nearby image instead and would change Tonal Ranges and Adaptive Tone near edges, so it needs before and after crops and the owner's judgment.
- **A Merrill grid's frame is optional only for tests.** Production always sets it (`with_image_frame`). Passing the frame to `Grid::new` would remove the `Option` and the color route's nested check; several tests would need a frame.
- **Merrill's reduced-preview resample clamps only its low side** (`resample.wgsl`), so taps past the right edge read the next row. Not confirmed to affect pixels. Check with the reduced-frames step.
- **Classic's cut copies the image.** `BuiltRecipe::cut` adds an `ImageRegion` after `LinearCodeRgb`, about 56 MB at native size. `LinearCodeRgb` could convert a rectangle directly, as `Color` does for Merrill.
- **Classic reduced previews were not compared with the previous build**, only checked by the focused tests.
- **The display and reduced frames.** The display stretches a reduced overview over the photograph's rectangle. Whole-cell reduced framing needs the image to state the area it covers.
- **Where baking stops for a DNG** is decided in at least seven places. The [resolved settings](../docs/specs/pipeline-handover.md#resolved-settings) give it one owner; a per-method flag is not added, since DNG export stays an X3F feature.
- **From the merged Adaptive Tone branch:** the choice between pooling and building a whole photo is made in recipe code by three consumers; scope names steer cache identity; a node's identity is used as a mode flag; `context_rendering` names a rendering for a Merrill-only framing need, where asking for the main render's area would do. Its timings have not been rerun on the merged tree; compare again once the design settles.

## Findings

These come from reading the code on 2026-11-26 unless dated otherwise.

These come from reading the code on 2026-11-26.

- **The recipe seam already fits.** `build_camera` selects the family once and returns the graph, the working RGB extent and its valid bounds. Shared linear edits run within the camera recipe before its tone response. Universal Contrast runs after the camera recipe.
- **The camera family is asked everywhere.** `ProcessingFamily` is matched in 29 files and derived again from the model string in at least six places.
- **A source is an X3F.** `Source` holds a CAMF blob and three-layer sample layouts. `Metadata` is the CAMF dictionary. Shared nodes, DNG writing, inspection, the disk cache and several GUI modules read its keys by name.
- **A saved recipe mixes three things.** `Settings` holds shared edits, Foveon-only fields and per-render parameters. Family rules live in `settings.rs`, `capabilities.rs`, `edits.rs` and the GUI's `normalize`.
- **Stage versions are seven unrelated fields.** Tone, saturation and sharpening share one enum. Merrill noise, banding and speckles each have their own. Highlights use a pair of fields. Most default to `Reference`.
- **Color mode and white balance are names in CAMF lists.** An entry that the camera does not record has nowhere to live.
- **Three family panels arrange the same shared sections.**

FlashRaw findings come from its source at `b833a3c` and were not run:

- RAF uncompressed, X-Trans lossless and lossy, and GFX Bayer lossless and lossy are listed as verified.
- Its edge-aware demosaic includes false-color cleanup and noise smoothing. Foveonic wants those as separate stages.
- Lens correction parameters, the film simulation name and the dynamic range mode were not found in its RAF notes. Confirm before planning around the gap.
- Confirm on a real RAF that the X-Trans black level arrives as a 6×6 pattern.
- **Masked pixels and padding reach shared edits (2026-11-28).** Measured on Hazy Coast at quarter and eighth size. The stored sensor is 4928 × 3264 and the photo 4704 × 3136. The margin holds exposed pixels and, on the left (about 16 pixels) and bottom (about 48 rows), shielded pixels near black. Reduced grids pad the stored sensor with a halo that repeats its edge, so the left and bottom halos repeat shield and are black from the pooling step on. This, not a position-dependent correction, is the darker halo the whole-photo plan recorded. `sensor_cells` removes the halo but keeps the shield. At native size there is no halo and wide filters still read the margin. The X3F areas (`ActiveImageArea`, `KeepImageArea`, `DarkShieldTop`, `DarkShieldBottom`, `DarkShieldColRange`) are looked up by name at about thirty sites across nodes and recipes. About 90 of 133 node shaders loop over neighbours, each with its own edge handling and no shared helper; that count is from a search, not a reading of each shader.
- **What five read-only investigations found about the sensor-to-RGB boundary (2026-11-28).** From reading code and outside sources; nothing was built or measured.
  - *Quattro already crops before shared edits.* Its `CodeCrop` runs ahead of them at every size, for photographs and DNG. Merrill and Classic never crop in the graph at native size: the crop is a view applied at encode, display or DNG encode, so shared edits, tone and saturation process the margin. At reduced size they framed with a fractional resample after shared edits (since replaced: a reduced photograph is its whole cells).
  - *Most shared filters do not know where the photo is.* Only Adaptive Tone's fit, the Dehaze estimate and the mapped guide lookup are given the photo's rectangle. Local Contrast, Universal sharpening, the Color Editor, the tone guide and Tonal Ranges clamp at the buffer edge and read the margin. There is no shared edge helper; about a dozen private ones exist.
  - *Sensor areas are five names read at 37 sites.* The same working rectangle is derived four times with different clamping. `DarkShieldTop` lies below the photo on DP Merrill and above it on SD1. Classic's rectangles are relative to the kept area's origin. Quattro reads only the active area, with inclusive ends in one path and exclusive in another, by a comment's account deliberately.
  - *The display assumes a reduced overview covers exactly the photo.* It stretches the texture over the photo's rectangle and uses no per-image mapping, so a frame rounded to whole cells would sit off a native patch unless the image states the area it covers.
  - *All three families stop baking a DNG at the same point,* just before shared edits and the camera response. What is baked or described is decided in at least seven places. Two suspected faults, unreproduced: under Universal tone the DNG describes contrast with the Reference formula, and under Universal saturation a saved Reference amount other than one may also reach the look table.
  - *Outside practice.* Three nested rectangles (stored, active, default crop) are near universal; stored masked pixels are mainly Canon, DNG and Sigma. No surveyed processor passes masked pixels to RGB stages. Several keep the exposed margin as real context for wide filters. Clamping is usual for small filters; wide ones more often reflect or renormalise. FlashRaw's frame description already carries the active area, the default crop and masked areas, and has none for RAF. A look fits a linear DNG as a look table and tone curve, with limits: the table cannot change greys, readers apply the curve differently, and no openly licensed Fujifilm stills definition was found.

- **What three read-only surveys found about capture data (2026-12-01).** From reading code and FlashRaw's source at 0.5.3; nothing was built or run.
  - *A neutral record half-exists.* `CaptureFacts` is typed and camera-neutral and feeds the readouts and EXIF writing; no processing reads it. `MetadataSummary` (family, shown size, all properties, capture facts) serves the browser, view planning and Spotlight before a decode. Underneath, the common vocabulary is X3F property names: the reader rewrites EXIF and maker-note values into PROP-style keys and adds `X3F_ROTATION` and `X3F_IMAGE_WIDTH/HEIGHT`. About 75 shared sites in the core read those strings or `width`, `height` and `rotation`.
  - *Shared RGB nodes read no metadata,* apart from Merrill's tone curve in `nodes/finish/tone.rs`. Shared readers are recipe selection, settings and defaults, export, the disk cache and the engine's preparation caches.
  - *One fact, several derivations.* Shown size: five routes in the core, six in the GUI. Orientation: the typed field, the `X3F_ROTATION` string, a second header read in `preview.rs`, the cache's copy. Photo window: three conventions on `ActiveImageArea`. Family: re-matched from `CAMMODEL` about 50 times in the core and 9 in the GUI, stored once in the summary. Recorded white balance and color mode: `WB_DESC`/`CM_DESC`, Quattro's header codes and CAMF list names; the panel shows "Daylight" where the picker lists "Sunlight". ISO, shutter and aperture: `CaptureFacts` for display, re-parsed by each family for processing, often preferring CAMF values.
  - *Merrill calibration is reached from shared code at six entry points:* `Settings::effective_color_dq_gain` and `noise_couplings` (straight into `crate::noise`, not through `Family`), and tone, highlight and repair preparation cached in the engine and session.
  - *A stand-in `Metadata` is built from properties alone* in `RecipeDefaults::from_properties` and the GUI's `processing_metadata`, so defaults before a decode can call functions that take `&Metadata`. Removed in slice 2.
  - *The `Arc<Metadata>` pointer is the photograph's identity* in the engine's preparation caches and the GUI navigator.
  - *"Is this an original" is decided in many places:* the GUI folder scan, the command-line scan, noise calibration, two examples, the macOS type declarations (Quick Look, Spotlight), the Linux MIME type and several scripts. Imports copy originals into a folder named `x3f`. A single file named on the command line is not checked. `preview.rs` is a second X3F container reader.
  - *About 30 GUI and 30 core test fixtures build `Metadata` by hand* from `CAMMODEL`, CAMF entries or lists.
  - *FlashRaw for an X-T5 or X100V RAF gives* stored size, active area and default crop (stored coordinates, before orientation, exclusive far edges), EXIF orientation, capture details, as-shot white balance multipliers, the 6×6 filter pattern and black pattern anchored at the stored origin, one D65 matrix from its database, one embedded JPEG, a signature check, and all of this without decoding pixels (the whole file must be in memory or mapped). *It does not give* film simulation, dynamic range mode, white balance preset name, raw exposure bias, lens corrections, masked areas, or the lossless/lossy flag. It returns the EXIF bytes with the maker note intact for a caller to parse. Its default zero-fills corrupt data; strict must be asked for. Still to confirm by running: the 36-value black list on these bodies, stored size for compressed against uncompressed files, and whether its threading is off without default features. CC0 samples for both bodies are on raw.pixls.us.
  - *Two suspected faults, unreproduced.* The Merrill banding labels fall back to a `"ROTATION"` property the core never writes. DNG `UniqueCameraModel` uses raw `CAMMODEL` while EXIF `Model` prefers the embedded EXIF, so they may differ on Quattro files.
