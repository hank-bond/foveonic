---
summary: "Owned GPU render results separate image processing from display and export, with explicit pixel meaning and geometry."
kind: reference
status: accepted
implementation: conforming
---

# Render resources

## Requirements

- Rendering **must** provide an owned GPU-resident result separately from file export.
- Image resources **must** describe their dimensions, layout, and processing space. Source metadata and the selected rendering settings **must** remain distinguishable from current pixel meaning.
- Display and export **must** consume rendered resources without requiring CPU pixel readback for display.
- Retained results **must** remain unchanged by subsequent renders and storage recycling.
- The engine **must** permit sharing the GUI's GPU device and queue.
- Storage recycling **must** respect graph consumers and retained outputs. Recycled storage **must** read as zero like a fresh buffer, and spare storage **must not** outlive the render jobs that released it. Shared readers **must** hold tracked ownership guards. Obtaining a write guard or recycling storage **must** require exclusive ownership.
- Processing dispatches **must** declare read and write bindings explicitly. Guards **must** remain live through submission of the last corresponding read or write; ordered-queue reuse **must not** require a per-operation GPU completion fence.
- Raw processing buffer handles **must** remain encapsulated in the GPU/storage layer. Diagnostics **should** identify allocations, write generations and the stage using them.

Active-photo checkpoint caching follows [interactive rendering](./interactive-rendering.md), with multi-photo ownership and resource direction in [multi-edit](./multi-edit.md). Resource ownership and processing boundaries must permit intermediate retention without recycling retained storage. GUI toolkit, display color management, and DNG calibration decisions remain separate.

## Conformance

A result can outlive source decoding, feed GPU display preparation and TIFF export, and remain valid while another image is rendered. Graph branches preserve their inputs until all consumers have submitted their reads. Shared allocation guards prevent writes and recycling while another reader remains; bindings retain borrowed or exclusive guards through synchronous submission. Ownership regressions and shader-access audits are recorded in the [guarded storage plan](../../plans/archived/guarded-gpu-storage.md).
