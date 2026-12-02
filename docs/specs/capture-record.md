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
| Recorded choices | White balance, color mode and the output color space. Each holds the text the file recorded and what that is read as: for white balance and color mode, the name the family's choices list it by. Whether the photograph was taken as monochrome. Exposure compensation. The adjustments a file saves, which a family's default settings start from. |

The record grows out of `MetadataSummary` and replaces it. A camera's calibration is not part of it and stays with that family's recipe. A decoded photograph's metadata is its record and its calibration, so the record a render reads is the one the browser read.

## Rules

- **The format's reader builds the record when a file is opened,** without decoding sensor samples. An X3F reader decodes the CAMF section for this, since the photograph's window and the names of the recorded choices are kept there.
- **The family supplies what only it knows, in one call.** It is given what the reader read (properties, calibration and stored size) before the record exists, and returns the photograph's window, the names of the recorded white balance and color mode, whether the photograph is monochrome, and the saved adjustments. Orientation, the declared size, exposure compensation, the output color space and the capture details come from the file's reader.
- **A choice the file does not give stays absent, with the reason.** A file whose recorded white balance or color mode has no name among its family's choices, or whose saved adjustments are malformed, is still readable. Whatever needs that choice, such as resolving As Shot or a Quattro file's default settings, fails then with the reason the record kept.
- **A choice is shown by its listed name, or else in the file's own wording.** The app applies that one rule to every family. A Merrill photograph taken as monochrome records that as its color mode, which no color calibration lists, so it shows as the file wrote it. A choice a Quattro file saves in its header as a code has no wording of its own.
- **Each fact has one derivation.** The shown size a browser plans with is the size a render produces, because both come from the same extent.
- **Shared code and the app read the record.** They do not read a format's property keys or calibration entries for these facts. A family may still read its own calibration for processing, including its own sensitivity and exposure time.
- **The family is stated once, where the record is built.** Nothing that holds a record works the family out again from the camera's name. A photograph's settings before any edit come from its record alone, so they need no decoded calibration.
- **The decode cache keeps the record whole** in a decoded entry's header and in its selection record, recorded choices included, since naming them took the calibration. A cached photograph is opened with that record and is not asked for its window again.
- **Browsing keeps the record and drops the calibration.** A photograph with a decode cache entry takes its record from there. Any other is read from its file each time its folder is opened, by a few readers at the [Summary tier](./render-scheduling.md#priority). No cache entry is written for a photograph only to hold its record.
- **A file whose record cannot be built is unreadable.** That includes a file whose calibration section is damaged or whose window cannot be derived, which the browser showed with capture details before and which failed on opening or rendering.
- **Every readable photograph has a shown size.** A file that declares no size takes its window's. Planning treated such a file as having no known size before.
- **Reading a record is not interrupted.** Browsing waits on it, so it does not take the priority of the pass that asked for it.

## Deferred

- Calibration that shared code reaches directly, the lists of white balance and color mode choices, the identity of an opened photograph, and the rule for which files are originals. The [plan](../../plans/release-0.10.0.md#deferred-from-this-work) records where each goes.
- Slow storage. Reading a record transfers the whole CAMF section, a few megabytes for a Merrill or Quattro file, so a library on a network share would wait on the transfer. That path is to be detected and handled on its own, which may mean storing records.

## Order

1. Extent and orientation. The synthetic `X3F_ROTATION` and `X3F_IMAGE_*` properties go. Done.
2. The family is read from the record. The stand-in metadata built from properties goes. Done.
3. The family builds its part of the record in one call. It is given what the reader read (properties, calibration, stored size) and returns the window, the recorded choices and the saved adjustments. The placeholder window in the constructor goes. Done.
4. The property map leaves the record and stays with the calibration, for the family's own processing and for `foveonic inspect`. Shared code and the app then hold no map, so the compiler reports every reader that has to move to a typed field. The slice is done when the record has no property map.

Steps 3 and 4 replace an earlier order that added recorded choices and then capture details as typed fields beside the map. That left each moved fact with two homes until the end.
