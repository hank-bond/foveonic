---
summary: "Leftovers from the interactive rendering foundation and smooth editing: Quattro and Classic regions, reduced-scale patches, decoding into staging, budget costs, measurements owed and the process-footprint check."
status: archived
---

# Interactive rendering follow-ups

This inventory predates later scheduling and memory changes. Check the cost and current behaviour before adopting any item. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Leftovers from the [interactive rendering foundation](./interactive-rendering-foundation.md), [smooth editing integration](./smooth-editing-integration.md) and [no pre-decode](./no-predecode.md). Each needs owner approval before implementation.

## Foundation

- [ ] Unified regions for Quattro's sensor stages (two-grid patch planning, while Quattro's own patch margins remain) and for Classic, which has no patches.
- [ ] Reduced-scale patches. Patches are native only.
- [ ] One recipe build per patch. A patch builds once over the whole frame, then again on its rectangle.
- [ ] Decoding straight into the GPU staging buffer. It needs `Source` to stop owning sensor planes and a Huffman decode into caller slices.
- [ ] Budget costs from GPU timestamps. On the MacBook most drag work is never charged (95% on eight speckle photos), because completions are not seen promptly.
- [ ] Running the process-footprint check. It is excluded and nothing runs it. Its markers would be `gpu originals alone macos`, which needs a group of its own in the test inventory.
- [ ] Pieces of the exploration's order not taken up: a per-job wanted cell, preparation reuse (run-ahead keyed on what it prepares, per-value camera-graph rebuilds in colour-editor drags) and the idle drawing rule.


## Smooth editing

- [ ] Measure what a viewport render costs a scroll frame: p99, p99.9 and maximum frame gap during a browser scroll with a render in flight, against an idle scroll, and export throughput during a scroll. Check whether GPU work at the Thumbnail tier could also proceed during a scroll.
- [ ] Before adding an idle timeout while a photo stays open, measure the process footprint the spare pool holds and the cost of the first render after the pool is released, against a warm render of the same edit.
- [ ] The workgroup check lists six kernels by hand. Thirteen other workgroup constants in Rust (banding, shield noise, multiscale, row guard, shadow neutralize, highlight stream) are not listed.
- [ ] Preparations in the per-photo store are told apart by photo, type and key, and many pass the default key, so two preparations of one type for one photo would share an entry. None does today. Give such a pair its own type when one appears.
- [ ] A test engine and a test cache made separately have separate priority gates. The app shares one, and the worker tests go through the app's constructor.
