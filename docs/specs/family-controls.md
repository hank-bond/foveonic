---
summary: "Family-authored editing panels share widgets and use processing-owned capabilities and defaults."
kind: reference
status: accepted
implementation: incomplete
---

# Family editing controls

## Requirements

Each pipeline declares its photographic controls as typed inputs. The GUI, CLI and automation must be able to discover the controls without knowing which nodes the pipeline uses. Pipeline code reads the values and uses ordinary Rust functions to choose nodes, connect them and calculate their parameters. One control may supply several parameters across nodes, and one parameter may depend on several controls. Nodes receive the resulting parameters. Hosts need no separate mapping from controls to nodes.

Processing must determine which inputs an automatic value needs and whether a result is current for the photograph and recipe. Every host must be able to request the value without knowing those dependencies. Processing must make metadata-derived recommendations available once the photograph’s metadata and recipe are ready. The editor must show each recommendation as soon as it is available. Values derived from pixels become available when the corresponding graph output arrives. For example, selecting Auto for Dehaze can proceed immediately. When leaving Auto, copy the current color for that photo or use the [manual default](./dehaze.md#behavior) if the estimate is unavailable. Never present the fallback as a measurement.

The GUI must compose the editor from the [controls offered across the selection](./multi-edit.md#editing-behavior). Each family may choose its controls, grouping and labels. Shared widgets and controls should be reused where their meanings agree. Within a family, camera metadata may constrain available choices or enable individual controls. Unsupported families do not need placeholder panels.

Merrill Color and Monochrome expose the same Detail controls. Both offer a Detail switch, Fine and Coarse amounts and a Size for each band. A mixed selection presents each control once. Each pipeline interprets those controls for its own signal.

Each Merrill recipe stores one Fine Detail amount shared by Color and Monochrome. Editing it in either mode changes the value both pipelines read. Switching modes, saving and reopening preserve that value. Each participating photograph keeps its own amount. With Detail enabled and sizes matched, the same change from neutral should produce a comparable change in fine texture in both modes. The [mode-specific settings](./monochrome-rendering.md) remain independent.

The processing crate must own supported control constraints and effective defaults. Its [control table](../../crates/foveonic/src/render/controls.rs) records stable saved field IDs as JSON pointers, the families and values each field supports, labels and command-line flags. Processing owns the mapping from photographic controls to pipeline parameters for all hosts. A test fails when a panel edits a field the table lacks. Processing request validation checks offered controls' values against the table and requires controls a family does not offer to keep its camera's defaults wherever the camera's settings hold a value for them. Noise controls that a camera's settings leave out, as Classic's off does, are checked by the family's own rendering. Processing must retain no dependency on GUI widgets. Explicit invalid processing requests must fail rather than silently change user intent.

All photographic edits must reach one shared operation that assigns absolute typed values to one photograph. This includes panel gestures, paste, presets, defaults, resets, saved recipes, command-line flags and scripts. An absolute assignment can select a symbolic value such as Auto. Hosts calculate per-photo assignments for relative gestures. The GUI submits those assignments without modifying the photograph's settings directly. Crop and rotation use the shared operation even when a camera summary is unavailable. Turning the photograph changes its rotation and crop together.

Keep the choice of value independent of whether an effect runs. An automatic control takes Auto or a manual value, as described in the [design record](../architecture/design.md). A group's enable switch changes only whether its effects apply. Bypassing and re-enabling it must preserve all amounts, symbolic choices and individual switches within the group. While enabled, a step may still do nothing when its effective settings are an identity. Bypass must preserve mandatory camera processing.

Processing must expose each control's valid range or discrete choices to callers. A host may clamp a gesture using those limits. The shared operation must reject an invalid assignment without silently changing its value. When applying a partial recipe, accept supported entries and preserve the photograph's own values for unsupported controls, unavailable camera options and invalid values. Callers must be able to tell which entries applied and why the others did not.

Classic must show its Color/Monochrome selection, white balance, color mode, tone, reconstruction toggle, sharpening, highlight toggle, despeckle and camera-record repair controls. In monochrome, disable WB and chromatic highlight correction while preserving their color-mode preferences. Keep color-mode selection available and omit saturation. Omit Merrill monochrome mixing/noise controls, color noise/detail sliders, noise overrides, highlight method/threshold selection and intrinsic row correction. Apart from sharing the Fine Detail amount, Merrill must preserve its existing color and monochrome editing behavior. Camera-provided preset order must remain intact.

Panel rendering must preserve settings unless the user edits a control. Use lightweight capture properties to identify each family before rendering completes. While a photograph's family is unknown, show a notice, withhold its family-dependent controls and retain its saved settings. Keep camera-independent geometry available for loaded recipes and allow other photographs to offer their own controls. The notice says whether the photo is still being read, cannot be read, or none is selected. Full processing metadata supplies camera preset catalogues when available. Capture-only and full-metadata panels must use the same processing-owned numeric defaults, including reset values. Metadata arrival must not change an untouched slider value. Family panels must remain ordinary GUI composition functions. A generic widget schema or plugin framework is not required.

## Conformance

Check Classic, Merrill and Quattro panels through real egui layout and interaction tests, including switching camera metadata, reconstruction on/off and effective sharpening defaults. Check the processing contract independently of egui: every recipe field belongs to a control, each family's ranges are what its validation accepts, and apply skips each kind of entry for its reason. Preserve existing Merrill interaction tests and run workspace checks.

The [Quattro organization pass](../../plans/archived/quattro-organization.md) checks the same ownership boundaries across all three families and records the remaining intentional control differences.
