---
summary: "0.10.0 gives each camera-dependent concept one home, using a first Fujifilm RAF path as the test of that shape. Full RAF editing is out of scope."
---

# Release 0.10.0

## Direction (owner, 2026-11-26)

0.10.0 continues the simplification that 0.9.0 started under the first [design principle](../docs/architecture/principles.md#keep-one-owner-and-one-path). Branches on the camera are scattered through the app. Each concept gets one home, with one place to edit and test it.

Foveonic is becoming a general raw editor. Fujifilm RAF is the first camera outside X3F and the only one targeted now. RAF is the stress test that keeps the simplification practical. The release may ship partial RAF pieces. It must ship the shape that full support will use. It does not ship user-facing end-to-end RAF editing.

Deferred beyond 0.10.0: generalizing the Universal nodes for mosaic sensors, a general denoiser, lens corrections, film simulations and other makers.

Simplification comes first (owner, 2026-11-26). Supporting several cameras will add much more complexity, so the current app must be as simple and clean as possible before that path starts, even if it takes many passes. Every item already recorded in the [coherence cleanup](./coherence-cleanup.md) stays in 0.10.0.

Each item below needs a design discussion and owner approval before implementation. This plan does not authorize implementation.

## Decided

- **Decoding uses [FlashRaw](https://github.com/ybouane/flashraw).** The owner chose it for fast decoding across the raw.pixls.us collection. It is MIT or Apache-2.0. Decoding is the only part Foveonic needs from it.
- **Foveonic takes the mosaic, not developed RGB.** FlashRaw's `RawU16` output is the stored sensor samples. Its frame description carries the color filter pattern, active area, crop, black and white levels, as-shot white balance, orientation and color matrices from its camera database.
- **Demosaic is a Foveonic graph node.** Each algorithm is a version of the demosaic stage. The first version ports FlashRaw's edge-aware filter bank from its WGSL with attribution. The app does not call FlashRaw's demosaic.
- **FlashRaw's GPU feature stays off.** It is built on wgpu 30 and Foveonic is on wgpu 25. It also runs its own banded pipeline, which would be a second path beside the graph.
- **"Reference" becomes one version label.** A stage offers versions. Some cameras have a Reference version and some have none. Reword the term's rule in the root instructions when the first stage migrates.
- **The probe targets the X-T5 and the X100V.**
- **The sidecar format may break.** Foveonic is alpha software.
- **Monochrome on a mosaic camera is not a sensor stage.** Sensor-level monochrome is Foveon layer mixing and stays a Foveon version. If another camera offers monochrome, it is a version that runs after the shared RGB boundary. No such version exists today. The shared edits after the boundary already branch on monochrome in about ten places.
- **Two color entries follow the camera's own modes.** Linear keeps the camera matrix and drops the mode's look and tone curve. Uncorrected also skips the camera matrix and gives sensor RGB. A user asked for these to finish color in their own software from TIFF, because their DNG support is uneven.

- **Pipeline, step, node and recipe (owner, 2026-11-27).** A camera family declares a pipeline: its steps in the order they run, the methods that can fill each step and the default for each. A method is the unit a user chooses and is built from one or more nodes, which are nodes in the graph, as now. Nodes may be split or merged for speed and caching without changing a recipe. A recipe is one photograph's choices against that pipeline: for each step, the chosen method and its settings. Presets and family defaults are partial recipes. Order and available choices are never saved. These names replace "stage" and "version" in the items below, and `render/recipes` holds pipelines, not recipes.
- **Absent means default.** A step the recipe does not mention takes the pipeline's default. As Shot is that rule for white balance and color mode: the recipe holds a named preset or nothing.
- **The recipe is organised by step, not by camera family.** Families share steps unevenly, so a part per family would repeat fields or need a layer above the steps. A family's declared steps decide what applies, which replaces the per-family own, clear and reject rules.
- **Three things leave one struct.** The recipe is what the photographer authored. Request parameters are how one render is done, chosen by the caller: working scale, quality, preview region, output size. Resolved values are what the recipe means for one photograph and stay private to the engine.
- **A node does one step's job (owner, 2026-11-27).** A step is the job the user controls, not a position in the graph, so each family's pipeline places it where its processing needs it. One control in the panel may drive several steps. A node that reads several steps' settings is split, unless the maker's algorithm fuses those jobs in one calculation and a split would change its output; such a node stays whole and states the steps it reads. Two read-only surveys on 2026-11-27 (code read, nothing run) found the rule holds for shared edits and fails for most Reference methods:
  - White balance presets, color mode and exposure have no node of their own in any family. The maker's processing folds them into calibration gains, one camera matrix composed in 64-bit, and the tone table. On Quattro, color mode also changes detail thresholds, the sharpening amount and local contrast. Splitting these changes rounding and breaks byte-identity, so they stay fused and each such node states the steps it reads.
  - Quattro's second phase is three passes in one node. Cutting it at those passes is free and likely byte-identical but saves almost nothing. Separating white balance from highlights costs a pass and about 65 MB, and the gain route still needs the gains.
  - Worth doing: name exposure as a shared input, since four shared nodes read it; give Merrill's monochrome stages their own parameters instead of one shared struct; check whether banding column values are in the noise nodes' cache keys. Quattro monochrome keeps the unused mode matrix in a cache key.
  - Step list corrections: prevent color clipping is shared by saturation and the color editor; the monochrome group holds mix, noise, banding and detail values for four steps; the Reference banding amount sits in the noise group; row correction acts as an option of Merrill banding; ColorDQ has its own node; Quattro has a camera local-contrast job; sensor calibration and camera color conversion are jobs with no user step.
- **Reference output need only be close (owner, 2026-11-27).** The node design came from studying the maker's processing and is not binding. Rounding and small code differences do not matter, so jobs the maker fused may be split. Each restructured pipeline is compared with its output before the change, by measured difference and by crops of the worst regions for the owner to judge; the owner sets the limits from the first measured split. Report the largest differences and high percentiles, not averages alone, which hide outliers. Changes meant to leave output alone are still proved byte-identical.
- **Attractive results, not a pixel-exact recreation (owner, 2026-11-28).** Matching the Reference is not a goal where it costs performance or organisation. Small differences in output codes are generally acceptable. Check high percentiles and the largest differences so nothing odd hides behind an average; a larger difference confined to a few pixels of fine texture has been approved before when it was not visible.
- **Merrill color conversion runs once, after the tiles are stitched (owner, 2026-11-28).** Color conversion and ColorDQ ran on the tile atlas before stitching, in separate tiled versions of each node, left over from when detail restoration ran after color. Stitching first leaves one color stage on every route. The matrix commutes with the stitch up to rounding. ColorDQ rounds to whole codes, is on by default, and will differ inside the seven-pixel seam bands, about 1.1% of a DP2 Merrill photograph; estimated at 1 to 3 8-bit codes at worst, in deep shadows, and to be measured.
- **A color mode changes only color (owner, 2026-11-28).** Quattro's Portrait mode also changes detail thresholds and blue filtering in reconstruction, local contrast gains and the sharpening amount (`quattro/stage2b.rs`, `stage3.rs`, `monochrome.rs`). That is surprising for a color mode and goes. A mode keeps its color conversion and its own tone curve, which the Linear entry already treats as the mode's look. Before offering the other Portrait effects, find out whether they amount to moving existing controls, in which case a preset is enough, or need general settings of their own (owner, 2026-11-28). One control may still change many things where a user would expect it. Portrait renders will change, so the changelog must say so.
- **Output size and TIFF color space are export settings, not part of a photograph's recipe (owner, 2026-11-28).** They move to the request parameters with the seven fields that were never saved.
- **Old sidecars are ignored and replaced (owner, 2026-11-28).** Recipes are not versioned or migrated until the app is more mature. A sidecar in an earlier shape opens with defaults and the next edit replaces it, as a malformed one does today.
- **As Shot already is the default.** A recipe that names no white balance or color mode gets As Shot, since the stored form is an empty string. Only the type remains, a preset or nothing, and it changes with the white balance entry of the step-organised recipe.
- **RGB space holds real image only (owner, 2026-11-28).** Each family hands over the photo plus whatever exposed pixels the camera keeps around it, and no masked pixels or replicated padding. Makers keep that exposed margin so that neighbourhood filters have real neighbours at the photo's edge, and shared filters use it for that. An RGB buffer therefore has one extra fact, the window that is the photo, and every cell outside the window is real context. A patch is the same thing: a requested window with real image around it. A family with no margin hands over a window that fills its buffer, as Quattro does today. Filters that reach past the buffer clamp at its edge; analysis that describes the photo reads the window only. This replaces an earlier same-day decision to crop to the photo at the handover, made before the margin's purpose was checked. On the DP2 Merrill the margin is 36 to 56 pixels deep, so the widest filters still reach the buffer edge.
- **A node states its boundary condition (owner, 2026-11-28).** When a neighbourhood read falls outside its buffer, the node invents the pixel by one shared mechanism and its own declared choice: Clamp reuses the edge pixel and Mirror reflects the image. The pixel is computed on read through one shared shader function and is never stored, so no buffer holds invented cells. Every pass of a node uses the same condition. A node declares it beside its reach. Adopting the shared function with Clamp matches what almost every shared filter does today. Leaving missing pixels out and renormalising is a possible third condition, added only if a wide filter is shown to need it. Quattro's flat-index reads that wrap into the next row stay family-side.
- **Every RGB node supports every family architecturally (owner, 2026-11-28).** A family need not offer every shared step, but nothing after the handover may depend on which family produced the image.
- **Sensor space is the family's own, with one shared container (owner, 2026-11-28).** Sensor-side nodes may be family-specific. The container that holds sensor samples is shared, and states the full stored area, the masked areas and the photo's area as typed fields, as DNG does with `ActiveArea`, `MaskedAreas` and the default crop. Family nodes may read masked pixels as measurements and are told the bounds through that metadata, not by looking up names.
- **Reduced previews crop to whole cells (owner, 2026-11-28).** A reduced grid rounds the photo's edges to its own cells. Reduced renders are previews and need not frame exactly as the native export does.
- **A method says how it lands in a DNG (owner, 2026-11-28).** Every method can apply itself to pixels. Some can also describe themselves as numbers a DNG reader applies later: matrices, tables and a tone curve. A DNG export describes where it can and bakes the rest, so the pipeline has a second boundary, where baking stops and describing starts. Not abstracted in code until a second sensor type needs it. Until then the step table records, per method, whether a DNG bakes it, describes it or does not carry it. The DNG itself stores the photo only, with no sensor areas.

## Findings

These come from reading the code on 2026-11-26.

- **The recipe seam already fits.** `build_camera` selects the family once and returns the graph, the working RGB extent and its valid bounds. Shared finishing and linear edits run after it.
- **The camera family is asked everywhere.** `ProcessingFamily` is matched in 29 files and derived again from the model string in at least six places.
- **A source is an X3F.** `Source` holds a CAMF blob and three-layer sample layouts. `Metadata` is the CAMF dictionary. Shared nodes, DNG writing, inspection, the decode cache and several GUI modules read its keys by name.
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
  - *Quattro already crops before shared edits.* Its `CodeCrop` runs ahead of them at every size, for photographs and DNG. Merrill and Classic never crop in the graph at native size: the crop is a view applied at encode, display or DNG encode, so shared edits, tone and saturation process the margin. At reduced size they frame with a fractional resample after shared edits.
  - *Most shared filters do not know where the photo is.* Only Adaptive Tone's fit, the Dehaze estimate and the mapped guide lookup are given the photo's rectangle. Local Contrast, Universal sharpening, the Color Editor, the tone guide and Tonal Ranges clamp at the buffer edge and read the margin. There is no shared edge helper; about a dozen private ones exist.
  - *Sensor areas are five names read at 37 sites.* The same working rectangle is derived four times with different clamping. `DarkShieldTop` lies below the photo on DP Merrill and above it on SD1. Classic's rectangles are relative to the kept area's origin. Quattro reads only the active area, with inclusive ends in one path and exclusive in another, by a comment's account deliberately.
  - *The display assumes a reduced overview covers exactly the photo.* It stretches the texture over the photo's rectangle and uses no per-image mapping, so a frame rounded to whole cells would sit off a native patch unless the image states the area it covers.
  - *All three families stop baking a DNG at the same point,* just before shared edits and the camera response. What is baked or described is decided in at least seven places. Two suspected faults, unreproduced: under Universal tone the DNG describes contrast with the Reference formula, and under Universal saturation a saved Reference amount other than one may also reach the look table.
  - *Outside practice.* Three nested rectangles (stored, active, default crop) are near universal; stored masked pixels are mainly Canon, DNG and Sigma. No surveyed processor passes masked pixels to RGB stages. Several keep the exposed margin as real context for wide filters. Clamping is usual for small filters; wide ones more often reflect or renormalise. FlashRaw's frame description already carries the active area, the default crop and masked areas, and has none for RAF. A look fits a linear DNG as a look table and tone curve, with limits: the table cannot change greys, readers apply the curve differently, and no openly licensed Fujifilm stills definition was found.

## Work

Order follows dependency. The probe starts early so that it shapes items 2 to 5.

- [ ] **1. One camera description per photo.** It owns the family, supported controls, defaults, preview scales, exposure range and the stage list. Other code reads it. Carries [one source for the camera family](./coherence-cleanup.md) and [one source of a photograph's defaults](./coherence-cleanup.md).
- [ ] **2. A recipe with a shared part and a camera part.** Reshaped on 2026-11-27 and 28, see Decided: request parameters leave the recipe, absent means default, and the recipe is organised by step.
  - [x] The nine request fields are one `RenderParameters` type, still carried by the recipe as a never-saved field. Output size and TIFF color space stop being saved. TIFF renders are byte-identical; DNGs differ only in the embedded recipe text, with identical image data in all eight pairs.
  - [x] `RenderParameters::for_export` states what an export changes. The GUI's comparison helpers stay: they count output size and tone tuning as part of the edits and ignore only scale, quality, region and the estimate request, so they are not simply "everything but the parameters".
  - Not lifting `RenderParameters` out of the recipe type now (owner, 2026-11-28). The engine derives modified recipe and parameter pairs together in about forty places, so a split means either several thousand mechanical lines for an owned request or hand-kept paired clones. It adds a compile-time guarantee and nothing the next camera needs. The step-organised recipe rebuilds the type anyway, so the saved recipe separates from the engine's request then.
  - Original wording: The camera's module owns its fields, validation, activation and defaults. Per-render parameters leave the saved recipe. Carries [split `Settings`](./coherence-cleanup.md). Changes the sidecar format.
- [ ] **3. Stages with versions, declared in core.** The camera description lists each stage, its versions and its default. Migrate the color stage first, which delivers Linear and Uncorrected. Then tone, saturation and sharpening. Then Merrill noise, banding, speckles and highlights.
- [ ] **4. One editing panel that walks the declared stages.** Camera-specific stage bodies remain as stage modules.
- [ ] **5. A camera-neutral capture record.** Shared code and the GUI read extent, orientation, capture details and recorded choices from it. Format calibration stays with its own recipe.
- [ ] **6. One owner for a supported original.** It answers which files are originals and provides the preview, capture properties and decoded source.
- [ ] **7. A mosaic sample layout.** One plane with a color filter pattern, beside the three-layer layouts. Covers upload, reduced working scales and the decode cache.
- [ ] **8. RAF probe, command line only.** Decode one X-Trans RAF with FlashRaw, reach the shared RGB boundary and run shared finishing. It may use FlashRaw's linear RGB output until the demosaic node exists. Record what each earlier item assumed about Foveon.
- [ ] **9. Demosaic node.** Port the edge-aware filter bank without its cleanup and smoothing steps.
- [ ] **10. Uncorrected TIFF export.** Sensor RGB needs linear encoding and no destination color space. Decide which later stages are disabled and whether white balance applies.

## Camera family (item 1)

Mapped 2026-11-26. This continues the [photo facts direction](./view-planning.md#photo-facts-and-processing-profile-owner-direction), which deferred the move until a second format.

What disagrees today:

- The family is obtained four ways: the summary's field, `Metadata::processing_family`, an inline lookup of the camera model repeated nine times in the decode cache and reader, and the cache worker's own table of families by path.
- An unknown family has four answers. Inspection outputs assume Merrill. Default sharpening falls through to the Merrill color path. The sharpening comparison returns false. The GUI shows a generic panel.
- Decode-cache policy is three named booleans, one per family.
- Shared code names Merrill for noise-calibration cache keys, compact sample encoding, and which fields the Noise and Corrections tools copy.
- `ControlCapabilities` tests the family in 27 places, and half of them forward to the Quattro recipe.

Agreed shape (owner, 2026-11-26):

- **One carrier.** The summary read once per photo holds the family. Everything else reads it from there. A photo without a summary has no family and waits. Nothing substitutes a family.
- **One owner per family.** A trait with one implementation each for Merrill, Classic and Quattro, beside that family's recipe. `ProcessingFamily` stays the saved identity. The trait is named `Family` (owner, 2026-11-26).
- **One question at a time.** Graph building, then controls and defaults, then inspection outputs, then decode and cache policy, then the GUI. Each slice keeps behavior unchanged.

Slices:

- [x] **1. One carrier.** A summary always has a family, and properties from an unsupported camera produce no summary. Every lookup asks one function for the family, which fails with one message. The browser lists a photo whose summary cannot be read without a summary, and answers a photo's family through one accessor. Unit tests, Clippy and the native workspace, browser and multi-photo suites pass on `release/0.10.0`. The case of a summary that cannot be read is covered by unit tests only.
  - Render requests still read the family from full metadata, which uses the same rule. That route goes when full metadata contains the summary, with the capture record.
  - The browser answers "has a summary" and "has the read finished" through two accessors, which two callers combine. Give it one three-way answer with [one readiness state per photo](./coherence-cleanup.md).
  - A cached selection without a camera family is now an error for idle preparation. The cache already rejects such records, so only a test fixture reached the old neutral result.
  - Multi-edit keeps each photo's family as a copy, set when its settings load. Fitting a recipe to the family and scoped recipe actions read the copy, and the editor menu reads it through multi-edit's own accessor. It goes in slice 6 with the GUI's per-photo state.
  - A photo's settings before any edit now take one route, through the default recipe, which fits them to the family. The removed direct route gave the same result on the 28 working examples and 440,000 generated capture properties in plausible ranges. It differed only for a Quattro exposure recorded beyond ±2 EV, which it kept and the Quattro graph builder then rejects. Such a file now opens at the limit.
  - Substituted families go with the question they answer, in slices 3 and 4. The cache worker's per-file table is settled in slice 5.
- [x] **2. The family trait and graph building.** A trait in `recipes/mod.rs` (named `FamilyRecipe` since slice 3) has one implementation beside each family's recipe, and one lookup selects it. The shared recipe functions ask it for the native extent, both graphs, the DNG appearance and its white balance bias space, the default sharpening amount and the white balance statistics. TIFF and DNG output in color and monochrome is byte-identical before and after for four cameras across the three families. Unit tests, Clippy and the native workspace, browser and multi-photo suites pass.
  - Auto sharpening for metadata without a supported family used to take the Merrill color route. It now fails as an unsupported camera. This substituted family went here instead of in slice 3 because the lookup removed it.
  - The white balance bias space is still written twice in each of the Classic and Quattro recipes: once for the DNG profile through the trait, and as literals in the photographic graph. Give each family one constant when its color stage is declared (item 3).
- [x] **3. Controls, defaults and ranges.** `ControlCapabilities` is gone. `Family` in `render/family.rs` is what the editor and shared rendering ask: defaults, ranges, which controls are active, and fitting or rejecting a recipe. Each family answers in its own `controls.rs`. Graph building moved to a render-private `FamilyRecipe` trait that extends it, together with the answers that need the recipe to give (output size, sharpening default, regional processing), so one lookup in `recipes/mod.rs` still selects the family. Callers use `render::family(id)` or `render::family_of(metadata)`. Output is byte-identical to before for the same 16 files. The native workspace, browser, multi-photo and editor workflow suites pass on the 32 GiB M1 Pro.
  - Merrill-only and Quattro-only adjustments are cleared and rejected by a function in the module that owns them, which the other families call.
  - The capability that every family had (`monochrome`) and its unreachable error went.
  - Regional preview availability and the Auto sharpening comparison moved from `settings.rs` to the family's recipe. Regional preview used to ask the Quattro rule of every file. That rule reads the camera identifier and size, not the model name that selects the family, so metadata naming another family with a Quattro identifier could have passed. Each family now answers only for itself.
  - No answer that reads X3F data or is a Foveon number is a default on the trait, so a camera outside X3F cannot inherit one. Defaults remain only where one answer derives from another.
  - Left for stages (item 3): `Settings::processing_settings` and the scoped recipe copy in `edits.rs` still branch on Merrill, because Merrill's Noise section owns speckles and shadow neutralizing while the other families put them under Corrections.
  - Left for slice 6: multi-edit's copy of the family and the GUI's `controls::normalize`, which takes an optional family. Multi-edit also copies each photo's settings and metadata, so its copy goes with the GUI's ownership of per-photo state. The multi-edit field checks in `multi_edit_controls.rs` name Merrill and Quattro per setting and go with it.
- [x] **4. Inspection outputs.** The inspection lists take the photo's family and ask it for its camera stages and for what each stage is compared against. Merrill's stage list moved from the shared inspection module to `merrill/inspection.rs`, beside the Classic and Quattro ones. With full metadata the lists are identical to before for 28 example photographs and 32 settings variants each.
  - No family is substituted. A photo without a family offers no outputs and no comparison. The lists used to fall back to Merrill.
  - Before full metadata arrives, Classic offers only its decoded sensor planes, as Quattro already did, and neither offers a comparison. They used to get Merrill's stage list and comparison rules.
  - The Input and Difference choices now settle only once a photo's family and metadata are known. Until then the controls are disabled and keep the chosen sides, so visiting a photo that is still loading does not switch a comparison off. A stage without an input used to clear them at once, from Merrill's rules.
  - With no photo selected the Inspect control shows the output name alone. It used to show Merrill's entry for it.
  - Left for stages (item 3): Quattro still assembles its shared outputs (dehaze, brightness, perceptual saturation, advanced color) in its own branch of `image_outputs`, and the channel meaning of every other output is one table of names in the shared module.
- [x] **5. Decode and cache policy.** The decode cache no longer names a family. Rendered output is byte-identical for the 16 proof files, and the real-file cache tests pass for all three families. The native workspace, browser, multi-photo, editor workflow and disk-cache suites pass.
  - The cache is enabled per family, and each family states its own default. Preferences save only the owner's choices, so a family added later follows its default instead of reading as switched off. The settings window lists the families from one list. Toggles saved in the old shape return to their defaults.
  - Whether a lens-cap noise calibration applies is one answer on `Family`, asked by the preview keys and the calibration condition.
  - A cache entry records whether the decoder kept 16-bit integers, and loading restores that form. The cache used to load integers only for Merrill. The format version is 4, so earlier entries rebuild, and the reader for version 2 entries went with them.
  - The worker's table of identity and family per file stays. It also holds the last verified identity for an original that is offline, so it is more than a copy of the family. One helper fills it from a stored header whatever the settings say. A ready entry whose family was later disabled now reports Disabled where the refresh used to record no family for it.
  - With a calibration selected, a preview key for a file from an unsupported camera is now an error. It used to proceed without the calibration. Without a calibration selected the family is still not looked up.
  - A stored header's family is now checked against the settings after its size and sample counts. A damaged entry for a disabled family is therefore rejected as damaged, where it used to be passed over as disabled.
  - The editor's calibration menu asks the same `Family` answer.
  - The latency comparison used to compare the saved cache settings whole, so it would have refused to compare 0.9.x with this version. Its workload key now keeps only whether the cache is on, its budget and the prefetch counts (owner, 2026-11-27). A baseline recorded with the earlier scripts carries the earlier key, so record the 0.9.3 baseline again with these scripts before comparing.
  - Left for the capture record and supported original (items 5 and 6): the supported-size check per family in `Source::validate` and the Classic branches in the metadata helpers.
- [x] **6. GUI panel, presets and preview scale.** The GUI keeps no copy of a photo's family. Places that hold full metadata still derive the family from it by the same rule, which goes with the capture record (item 5).
  - The browser gives one three-way answer for a photo's summary: pending, unreadable or read.
  - Multi-edit no longer keeps a family per photo. Edits, pasted recipes, resets and presets ask the browser's family through a lookup passed with the call.
  - Opening a folder now reloads every held photo's settings, where it used to do so only when Import review ended. The new listing reads each summary again, and without the copy a recipe pasted in that gap would have been saved unfitted. Reloading keeps the rule that loaded settings have a read summary: a known family, or none because the file is unreadable, in which case nothing is fitted. The gap itself is covered by a unit test of the reload, not by an app-level test.
  - `controls::normalize`, which did nothing without a family, went. Callers with a family ask it.
  - The editing panel shows a notice and no controls for a photo that is still being read, cannot be read, or when no photo is selected. It used to show white balance, color mode, tone and saturation controls in all three cases (owner, 2026-11-27). A photo that renders from an old cache entry while its original is offline and unreadable would get the unreadable notice. Cache format 4 rebuilt such entries, so this is not expected to occur.
  - Which recipe fields a family's photos take is one `Family` answer, with Merrill's and Quattro's own fields listed in their modules. The lists are the ones the GUI tested by name. They differ from the fields the same modules clear and reject: Neutralize shadows and Quattro's highlight amount are cleared but not listed. Settle this when each family owns its recipe part (item 2).
  - The tone section takes its exposure limits from the family. The panels used to repeat them as literals.
  - The one `match` that selects a family's panel stays as the GUI's lookup. Preview scale already asked the family since slice 3.
  - Unit tests, Clippy and the native workspace, browser, multi-photo, editor workflow and disk-cache suites pass. Rendered output is byte-identical for the 16 proof files.
- [x] **7. Whole-item review.** A review of the end state asked what a fourth family would have to touch. The compiler forced about four of fifteen places. Fixed here:
  - Each family states only the fields and adjustments it alone offers. One shared rule clears, rejects and withholds every other family's, where each family used to name the others.
  - Whether the Noise section holds the speckle, row and shadow controls is a `Family` answer. Section bypasses and the scoped recipe copy used to test for Merrill. In the scoped copy the same answer also selects how noise settings are copied, which goes with stages (item 3).
  - The shared inspection list names every family where it used to test for Quattro, so a new family must choose.
  - A test fails to compile when a family is added, and points at `ProcessingFamily::ALL`.
  - `editing_available` lost a camera-model parameter that repeated the list selecting the family.
  - Recipes and panels use the family they already are. Leftover names from `ControlCapabilities`, a forwarder, duplicate lookups, wide visibility and Quattro's repeated range literals went.
  - Left as found: the Quattro graph builder validates through `validate_photographic` alone, so it does not reject another family's adjustments as `Family::validate` does. Changing it could turn recipes that render today into errors. Decide with the recipe split (item 2).
  - Left for item 2: Quattro's own rejections include negative sharpening, which is a range and not a control only Quattro offers. Through the shared rule it applies to every other family, so a family with signed sharpening would be rejected without choosing. It is also rejected but never cleared, so such a recipe survives fitting and then fails validation, as before this slice.
  - Left for item 2: an adjustment is either every family's or one family's. A family that shares one of Merrill's controls cannot say so.
  - A preferences file naming a family this build does not know fails to parse and every preference resets. That only happens when going back to an older build.
  - Left for item 2: the width of `Family` and its three styles of predicate, and `noise_adjustable`, which only the field rule still asks.
  - Left for item 3: most shared inspection tests exercise Merrill's list through the shared entry point.
  - Left for item 6: the reader's own camera-model tests in `x3f/capture.rs` and the case-sensitive Merrill match in `source.rs`.

Model-specific constants inside a family's own modules stay where they are.

## Sensor-to-RGB boundary

Order agreed 2026-11-28. The decisions are under [Decided](#decided).

- [ ] **Sensor areas stated once.** No output change.
  - [x] Merrill. One reader states the photograph's window and the image frame. The frame is the Reference working rectangle: between the column shields, inset 6 and 8 columns, and the photograph's rows plus 32. That is slightly inside the exposed pixels the camera records. Noise, monochrome, highlights and shading read it there, where each had derived it with different clamping. Metadata with fractional, negative or overlapping shield columns is now rejected at all four, where some had silently cast it. Masked areas stay with the Merrill nodes that measure them until a second reader exists.
  - [x] Classic. Its window is the recorded photograph measured from the kept area's origin, since its stored samples start there. Its drift correction still reads the shields, and the photograph's first and last rows, for itself: it accepts missing fields and clamps, which the window does not.
  - [x] Quattro. Six sites now share one reader of the photograph's recorded corners. Each keeps its own Reference arithmetic on the far corner, so the reader returns the corners as recorded.
  - [x] Each family's reader lives with that family. `areas.rs` only reads recorded rectangles and names no family. Merrill's reader sits beside its sensor nodes in `merrill_areas.rs`, Classic's in its calibration preparation and Quattro's in its calibration. A shared description of window and frame is not added yet, because only Merrill has a frame and no shared code asks for one; the handover step adds what it needs. Recorded areas across the sample cameras: every body has column shields; DP Merrill has none above the photograph; the sd Quattro records no row shields; the sd Quattro H records a lower shield that overlaps its photograph, so a recorded shield cannot be trusted without the family's knowledge.
  - [ ] `calibration::encode` still reads the photograph's area by name for Merrill and Quattro, in a node. The handover step changes what it returns for Merrill, so it takes its window from the family then.
- [ ] **Merrill and Classic hand over the frame with its window.**
  - [x] Merrill, awaiting review and commit. A whole native render cuts its RGB to the frame where the image becomes RGB, as a `region::Prepared` whose rectangle is the frame. Patches clamp and align to the frame. Reduced renders cut to the frame's whole cells, so no halo or shield reaches RGB. Monochrome cuts where a patch is cut, so both read the same context. The DNG base stores the frame.
    - Default renders are byte-identical. Dehaze and Universal sharpening do not change. Local Contrast changes only at the edge, by up to 9 8-bit codes on under 1% of samples.
    - Tonal Ranges and Adaptive Tone change by up to 40 codes at strong settings and 21 at moderate ones, in bands 400 to 500 pixels deep along the left, right and bottom edges and not the top. Those are the sides with shield. The brightness guide repeats the buffer's edge pixel when it runs out of image and that pixel was black. Owner compared before and after crops on four photographs on 2026-11-28 and judged the new renders more correct. This is a bug fix in the changelog, not a closeness-preserving change.
    - A Speed patch at a photograph's corner had come out clipped white against 0.86 in the whole render once only the whole render was corrected, which is what showed reduced renders needed the same handover.
    - A whole native render goes through the patch's own cut, as a `region::Prepared` over the frame: reconstruction emits the frame directly, so no stored-sensor RGB is built and copied. Results a moved patch reuses are still kept for patches only. Edited and default renders are byte-identical to the first version of the handover. The DNG route had relied on the copy to place the photograph's window; the window is now set where the image becomes RGB, and the DNG check asserts it.
    - The guide's eight-pixel lattice and the Adaptive Tone fit's pooled cells now start at the frame's corner, so small differences also appear away from the edges. Patch and whole renders agree.
  - [x] Merrill color conversion runs once, after the tiles are stitched, awaiting review and commit. `StitchLayers` turns the restored tiles into one layer image; the plain `Color` and `ColorDq` nodes then run on every route, and the tiled versions and the tile-form color data type are gone. `reconstruction.layers` names the stitched layers and `reconstruction.rgb` the image after color conversion and ColorDQ. `Color` can convert a rectangle of its input, so a render with reconstruction off converts the frame straight from the stored layers and neither route copies an image.
    - Default renders of five Merrill photographs at ISO 100 and 200 differ from the previous build by at most 3.6 8-bit codes; the 99.99th percentile is at most 0.35 and no measurable share of samples moves by more than one code. On the two landscape photographs 0.3% and 0.5% of pixels change, every one inside the tile seam bands. Not measured: ISO 400 and above, where ColorDQ is strongest, because the example set has no such Merrill photograph. Reduced previews use one tile and should not change.
    - Proof hashes for Merrill change by design; the baseline is now `baseline-3.sha`. Classic and Quattro hashes are unchanged.
  - [x] Classic. Its frame is the photograph alone. The lit area ends 6 pixels beyond the photograph on DP1, SD14 and SD15 and about 1 pixel on SD9 and SD10, no field records it, and it is too thin to serve a wide filter, so nodes apply their boundary condition at the photograph's edge. The image is cut where it becomes linear RGB, before shared edits, at native size and to the photograph's cells in a reduced preview. `BuiltRecipe::cut` does it. `sensor_cells`, `WholePhoto::on_sensor` and `WorkingGrid::sensor_cells` are gone.
    - Default renders are byte-identical (proof hashes equal `baseline-3.sha`). Dehaze and Local Contrast do not change on four Classic photographs.
    - Tonal Ranges and Adaptive Tone change by up to 51 8-bit codes on DP1, SD10 and SD14 and, on SD15, 168 at its left edge. The mean change falls with distance from the edge: 4 to 7 codes at the edge, 1 to 3 at 400 pixels, under 1.3 beyond 600. More than half the samples move by over one code at strong settings, because 600 pixels from every edge is most of a 2640-pixel photograph. Universal sharpening changes only within 16 pixels of the edge, by up to 135 codes on SD15. Report: `.local/closeness/report-classic/index.html`. The owner checked the new renders in the app on 2026-11-30 and saw nothing of note.
    - The DNG base is cut to the photograph too. The review found that a Classic DNG export with a baked edit failed with a framing mismatch once only the edited route was cut; reproduced with `export-dng` on SD14 with Tonal Ranges, then fixed. `classic_dng_bakes_a_spatial_edit_into_the_photograph_alone` now exports SD14 and SD10 with an edit.
    - In a reduced preview the photograph's outermost cells can still average in masked samples when the photograph does not start on a cell boundary. The "reduced frames crop to whole cells" step covers it.
    - A native Classic render with no shared edit and no reduced grid keeps its fused Reference finish on the stored samples and shows the photograph through its view. No shared RGB node runs there.
- [ ] **One shared boundary-condition function**, adopted with Clamp everywhere first.
- [ ] **Reduced frames crop to whole cells**, and an image states the area it covers so the display can place it.
- [ ] **Reproduce the two suspected DNG faults** under Universal tone and Universal saturation, then fix.

### Deferred from this work

Nothing here is decided against. Each is written down so it is picked up.

- **Equal grid should follow the photographs' shapes (owner, 2026-11-29).** With two vertical photographs the owner expects the two sections side by side, each tall. The equal grid ignores shapes today. A general rule, not yet agreed: keep every tile the same size, and choose the rows and columns that show the photographs largest given their actual shapes, so nothing names "vertical" or a count.
- **A four-photograph multi-edit used about 3 GB against a 2 GB limit (owner, 2026-11-29).** The trim never evicts photographs that are on screen or guarded by a render, and reports the overage when they alone exceed the target. Not investigated: what each of the four holds, and whether the session-kept results from the merged Adaptive Tone work raised it.
- **Verification on 2026-11-28.** On the owner's Mac, at a commit four behind the tip: fresh test build 4 min 17 s, the full 514-test plan 15 min 36 s (13 min in the 186 original-file tests), workspace tests 1 min 46 s, all passing but the known `child_panic_before_ui_is_visible_after_restart`. The nine native GUI suites passed on 2026-11-29 at `a9f5590`, the tip of `main`, after the runner had declined three times while another worktree's app or build was running. Windows and Linux were skipped on the owner's call. Time the plan on the RTX 3090 host and the MacBook when the optimization work is not using them.
- **Measure reduced previews** against the build before the handover. Dehaze, Tonal Ranges and Adaptive Tone all read the cut image at reduced size, and only native size has been measured.
- **Measure timing and memory** of the handover on the MacBook, not the owner's machine. Later stages work on about 5% fewer pixels.
- **The route with noise reconstruction off** is not reachable from the command-line tool, so only the GPU tests check it.
- **Monochrome decides patch-ness from the settings**, where the color route is told by the technical build. Pass it the same way.
- **DNG framing is asserted for one color photograph.** Monochrome and rotated photographs are not checked.
- **Margin quality.** Whether the outermost columns and rows of Merrill's margin respond like the photograph has not been measured. Per-column means and noise on even subjects would show it.
- **The wide filters' boundary condition.** The brightness guide, Local Contrast and monochrome texture restoration reach past the frame and clamp. Judge from corrected output whether the guide should mirror or average only real pixels.
- **`calibration::encode` reads the photograph's area by name** for Merrill and Quattro, in a node, with 14 callers. It should take the window from the family.
- **Typed masked areas.** Each family's shield lookups stay with the nodes that measure them until a second reader exists, which FlashRaw's frame description would be.
- **One type for the three exclusive cases** in Merrill's technical build: a patch, the whole frame and a reduced grid.
- **`reconstruction.layers` in the inspector.** The output exists but is not listed. Listing it needs help text, a channel classification and catalogue entries.
- **A high-ISO Merrill photograph** to measure the stitch-first change where ColorDQ is strongest.
- **Node names.** A whole monochrome render's cut nodes are named `region.mono` and `region.mono-neighbors`.
- **Inspection outputs before the cut** lie on the stored sensor, and later ones on the frame. The inspector should be checked for outputs it compares across that boundary.
- **Classic's cut copies the image.** `BuiltRecipe::cut` adds an `ImageRegion` after `LinearCodeRgb`, about 56 MB at native size. `LinearCodeRgb` could convert a rectangle directly, as `Color` does for Merrill.
- **One cut for every family.** Merrill's two cut sites build the same `ImageRegion` by hand and restate the frame from precomputed values. Move them to `BuiltRecipe::cut`, and share the reduced grids' identical `frame` step, when the handover is generalized.
- **Classic reduced previews were not compared with the previous build**, only checked by the focused tests.
- **A specification for the handover.** Only this plan records that RGB receives the frame. Write it once Classic follows and the rule is shared.
- **The display and reduced frames.** The display stretches a reduced overview over the photograph's rectangle. Whole-cell reduced framing needs the image to state the area it covers.
- **The two suspected DNG faults** under Universal tone and Universal saturation, found by reading and not reproduced.
- **Where baking stops for a DNG** is decided in at least seven places. The step table should record, per method, whether a DNG bakes or describes it.
- **Release comparison against 0.9.3** once the recipe changes shape: keep scenario cases in one neutral form and have the scripts write each version's recipe. Make a fresh 0.9.3 checkout when it is needed.
- **From the merged Adaptive Tone branch:** the choice between pooling and building a whole photo is made in recipe code by three consumers; scope names steer cache identity; a node's identity is used as a mode flag; `context_rendering` names a rendering for a Merrill-only framing need, where asking for the main render's area would do. Its timings have not been rerun on the merged tree; compare again once the design settles.
- **Removed worktrees.** Uncommitted changes from 69 removed worktrees are saved as patches in the main checkout's `.local/removed-worktrees-2026-11-28/`. Delete the folder once nothing in it is wanted.

## Damaged originals (found 2026-11-26)

A user donated three SD1 Merrill files that an earlier version refused. They are in the [example release](../docs/help-examples.md) under the examples' license, credited to applemax from DPReview.

- `sd1-merrill-low.x3f` is healthy and renders in the current build. Its error came from a version before reduced sizes were supported. No maintained test covers this body's LOW size from public inputs yet.
- `damaged-sd1-merrill-out-of-sync.x3f` (SHA-256 `0b6aa1ec8f4ae163dc5bc2e80fafbe4a6eff77425a5a2a2c9cbfafe76be9a83a`) has corrupt sensor data from row 932 of one layer. Letting the decoder continue soon reaches an invalid code, so rejecting it is correct.
- `damaged-sd1-merrill-zeroed-sectors.x3f` (SHA-256 `f349cc4a78c0654c9c0ac454c4a23f231b6a46b1aae5f673f6e06c869f98edc8`) has 31 zero-filled stretches aligned to 512-byte sectors, 11.3 MB of its 40.9 MB sensor data.
- Both damaged files have intact headers and properties. Their summaries read normally and they fail only when decoded. They do not exercise the case of a photo whose summary cannot be read.
- `cargo xtask examples sync` places `damaged-` files in a `damaged/` folder inside the examples folder. A checkout with the older command downloads them beside the working photographs.

Follow-ups, none started:

- [ ] A maintained check over these files: listed, reported as damaged by name, and the rest of the folder keeps working. Add it with [no ignored tests left unsorted](./coherence-cleanup.md), which reworks how tests name their photographs.
- [ ] The command-line batch stops at the first damaged file and writes nothing for the files after it. It should skip damaged files, continue, and report them (owner, 2026-11-26).
- [ ] The user asked to rescue part of a damaged photograph. Each color layer is one compressed stream without restart points, so sensor data after the damage is lost. Both files carry a full-size embedded JPEG, intact in one and damaged near the bottom in the other. Exporting that JPEG is the realistic rescue.
- [ ] The user asked for the file name in the log where a time code appears.
- [ ] A synthetic damage routine was considered and set aside as low value (owner).

## Open decisions

- Whether Uncorrected applies white balance, and which later stages it disables.
- Whether stages before the shared RGB boundary and stages after it are declared the same way, or as two lists.

## Separate from this release

The Windows work-area fix is a 0.9.x patch from `fix/windows-work-area`, merged to `main`. Its requirement is in [interactive rendering](../docs/specs/interactive-rendering.md).
