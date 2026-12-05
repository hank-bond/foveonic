---
summary: "One owner per camera family: a summary carries the family, a Family trait answers controls, defaults, inspection and cache policy, and the GUI keeps no copy."
status: archived
---

# Camera family

Item numbers refer to the [general raw editor](../general-raw-editor.md#work) plan, which tracks the items left here.

Mapped 2026-11-26. This continues the [photo facts direction](../view-planning.md#photo-facts-and-processing-profile-owner-direction), which deferred the move until a second format.

What disagrees today:

- The family is obtained four ways: the summary's field, `Metadata::processing_family`, an inline lookup of the camera model repeated nine times in the disk cache and reader, and the cache worker's own table of families by path.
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
  - The browser answers "has a summary" and "has the read finished" through two accessors, which two callers combine. Give it one three-way answer with [one readiness state per photo](../coherence-cleanup.md).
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
- [x] **5. Decode and cache policy.** The disk cache no longer names a family. Rendered output is byte-identical for the 16 proof files, and the real-file cache tests pass for all three families. The native workspace, browser, multi-photo, editor workflow and disk-cache suites pass.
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
