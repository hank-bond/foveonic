---
summary: "Auto follows the picture settings a raw file records, mapped per camera family, and otherwise an estimate from the photo or the camera's default."
kind: reference
status: accepted
implementation: incomplete
---

# Recorded settings drive Auto

Raw files often record picture settings beside the sensor data: sharpness, contrast, shadow and highlight tone, color or saturation, and on other makers film simulations, dynamic range and grain. Most editors ignore them. Foveonic reads them so that settings chosen in the camera carry into the edit as closely as the processing allows (owner, 2026-12-06).

## Requirements

- A recorded setting **must** become the Auto value of the editing control it corresponds to. Each camera family owns one mapping table from recorded fields to controls. A field is mapped only where its meaning matches the control closely enough to approximate the camera's intent. Fields with no fitting control are listed as not mapped rather than forced onto a nearby control.
- Each control's Auto value **must** come from one source per photo, in this order: the file's recorded setting, then an estimate from the photo itself (such as the highlight threshold or Exposure's recorded compensation), then the camera family's fixed default.
- The control's help **must** name that source in its Auto section, for example the camera's Sharpness setting and its value, an estimate from the photo's highlights, or the camera's default.
- X3F files are read through one path whether the values were set in the camera or written later by the original desktop software. The app does not try to tell them apart.
- Manual values always win. Auto stays a mode the user chooses per control, as described in [automatic rows](./editor-workflow.md).
- Applying the file's settings is what Auto means. There is no separate setting to turn it off.
- Photos whose Auto controls change appearance because a recorded value is now honoured **must** be called out in the changelog of the release that introduces the mapping.

## First mappings

- Quattro already uses the file's recorded sharpness as its Auto sharpening.
- X3F 2.1–2.3 headers and Merrill 3.0 headers record Sharpness, contrast, shadow, highlight and color adjustments. Classic Auto sharpening becomes 1 plus the recorded Sharpness, clamped to the control's range, falling back to 1. The other fields get a mapping table per family.
- RAF support uses the same mechanism for Fujifilm's recorded picture settings.
