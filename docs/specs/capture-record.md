---
summary: "One typed record states a photograph's family, extent, capture details and recorded choices, so shared code and the app do not read a format's own metadata."
kind: reference
status: accepted
implementation: incomplete
---

# Capture record

Shared code and the app need a small set of facts about a photograph that are not calibration: which family processes it, where it lies on the stored samples and how it is shown, how it was captured, and what the camera was set to. Today they read these from the X3F metadata by key name, in several forms that must agree. A photograph from another format has none of those keys. This document gives the facts one typed home, [plan item 5](../../plans/release-0.10.0.md#work). The surveys behind it are in the plan's findings for 2026-12-01.

## What the record holds

| Part | Holds |
| --- | --- |
| Family | The processing family, stated once. |
| Extent | The stored size, the photograph's window on the stored samples (half-open), the photograph's size before orientation, and the orientation in clockwise degrees. The shown size follows from the last two. |
| Capture details | Make, model, serial, lens, focal length, aperture, exposure time, sensitivity, exposure bias and time, as [`CaptureFacts`](../../crates/foveonic/src/capture_facts.rs) holds them today. |
| Recorded choices | White balance and color mode, each as the name the family maps it to and a label for display that defaults to that name. Exposure compensation. The output color space. |

The record grows out of `MetadataSummary` and replaces it. A camera's calibration is not part of it and stays with that family's recipe.

## Rules

- **The format's reader builds the record when a file is opened,** without decoding sensor samples. An X3F reader decodes the CAMF section for this, since the photograph's window and the names of the recorded choices are kept there.
- **The family supplies what only it knows.** The photograph's window and the mapping of a recorded choice to a name are the family's. Orientation, the declared size and the capture details come from the file's reader.
- **Each fact has one derivation.** The shown size a browser plans with is the size a render produces, because both come from the same extent.
- **Shared code and the app read the record.** They do not read a format's property keys or calibration entries for these facts. A family may still read its own calibration for processing, including its own sensitivity and exposure time.
- **Browsing keeps the record and drops the calibration.** A photograph with a decode cache entry takes its record from there. Any other is read from its file each time its folder is opened, by a few readers at the [Summary tier](./render-scheduling.md#priority). No cache entry is written for a photograph only to hold its record.
- **A file whose record cannot be built is unreadable.** That includes a file whose calibration section is damaged or whose window cannot be derived, which the browser showed with capture details before and which failed on opening or rendering.
- **Every readable photograph has a shown size.** A file that declares no size takes its window's. Planning treated such a file as having no known size before.
- **Reading a record is not interrupted.** Browsing waits on it, so it does not take the priority of the pass that asked for it.

## Deferred

- Calibration that shared code reaches directly, the lists of white balance and color mode choices, the identity of an opened photograph, and the rule for which files are originals. The [plan](../../plans/release-0.10.0.md#deferred-from-this-work) records where each goes.
- Slow storage. Reading a record transfers the whole CAMF section, a few megabytes for a Merrill or Quattro file, so a library on a network share would wait on the transfer. That path is to be detected and handled on its own, which may mean storing records.

## Order

1. Extent and orientation. The synthetic `X3F_ROTATION` and `X3F_IMAGE_*` properties go.
2. The family is read from the record. The stand-in metadata built from properties goes.
3. Recorded choices.
4. The remaining capture details, and `foveonic inspect` prints the record.
