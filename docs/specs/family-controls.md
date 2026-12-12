---
summary: "Family-authored editing panels share widgets and use processing-owned capabilities and defaults."
kind: reference
status: accepted
implementation: conforming
---

# Family editing controls

## Requirements

The GUI must select an editing panel for the loaded processing family. Each family may choose its controls, grouping and labels. Shared widgets and controls should be reused where their meanings agree. Within a family, camera metadata may constrain available choices or enable individual controls. Unsupported families do not need placeholder panels.

The processing crate must own supported control constraints and effective defaults. Its [control table](../../crates/foveonic/src/render/controls.rs) lists every editing control once: its id, the recipe field's JSON pointer, which never changes once saved; the families that offer it, with the values each takes; what messages call it; and its command-line flags. Panels name controls by these ids, and a test fails when a panel edits a field the table lacks. Processing request validation checks offered controls' values against the table and requires controls a family does not offer to keep its camera's defaults wherever the camera's settings hold a value for them. Noise controls that a camera's settings leave out, as Classic's off does, are checked by the family's own rendering. Processing must retain no dependency on GUI widgets. Explicit invalid processing requests must fail rather than silently change user intent.

Every source of settings other than the panels gives a photo control entries, ids with values, through one apply: a pasted recipe, a preset, a family default, a reset, a saved recipe as it loads and the command line's flags. A photo takes each entry its family offers, and keeps its own value for an entry its family does not offer, an option its camera does not offer, or a value its family does not take. Apply returns each skipped entry with which of these reasons applies, and each caller decides whom to tell.

Classic must show its Color/Monochrome selection, white balance, color mode, tone, reconstruction toggle, sharpening, highlight toggle, despeckle and camera-record repair controls. In monochrome, disable WB and chromatic highlight correction while preserving their color-mode preferences. Keep color-mode selection available and omit saturation. Omit Merrill monochrome mixing/noise controls, color noise/detail sliders, noise overrides, highlight method/threshold selection and intrinsic row correction. Merrill must preserve its existing color and monochrome editing behavior. Camera-provided preset order must remain intact.

Panel rendering must preserve settings unless the user edits a control. Use lightweight capture properties to select the family panel before rendering completes. Until the family is identified, show a notice and no controls, and retain saved settings without applying another family's defaults. The notice says whether the photo is still being read, cannot be read, or none is selected. Full processing metadata supplies camera preset catalogues when available. Capture-only and full-metadata panels must use the same processing-owned numeric defaults, including reset values. Metadata arrival must not change an untouched slider value. Family panels must remain ordinary GUI composition functions. A generic widget schema or plugin framework is not required.

## Conformance

Check Classic, Merrill and Quattro panels through real egui layout and interaction tests, including switching camera metadata, reconstruction on/off and effective sharpening defaults. Check the processing contract independently of egui: every recipe field belongs to a control, each family's ranges are what its validation accepts, and apply skips each kind of entry for its reason. Preserve existing Merrill interaction tests and run workspace checks.

The [Quattro organization pass](../../plans/archived/quattro-organization.md) checks the same ownership boundaries across all three families and records the remaining intentional control differences.
