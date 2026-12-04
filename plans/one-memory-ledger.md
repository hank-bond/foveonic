---
summary: "Hold derived products in memory stores that share one ledger, so one budget and one trim order replace the fixed splits and per-cache trim rules."
---

# One memory ledger

Owner direction, 2026-12-03. To be specified and approved before implementation. This plan does not authorize implementation. It changes requirements in [render scheduling](../docs/specs/render-scheduling.md), [browser previews](../docs/specs/browser-previews.md) and the [disk cache](../docs/specs/disk-cache.md). Related plans: [GPU memory limits](./gpu-memory-limits.md) and [one reader of an original](./one-original-reader.md), which owns the disk side.

## Goal

The memory setting is one number, but today several caches divide it by fixed rules and trim by their own. A photo's stages, a browser thumbnail and a displayed image cannot be weighed against each other, so one cache can drop what is expensive to rebuild while another keeps what is cheap.

## Decisions

- **Two caches overall.** The disk cache is read-through and holds parts of originals. Memory is get-or-compute and holds derived products. Both hold immutable products keyed by what they came from.
- **Memory has several stores but one ledger, so one budget and one trim order.** Today's stores are the working set (graph stages, preparations, uploads), the browser thumbnail textures (a fixed quarter of the memory setting), up to eight larger previews, and the displayed-image cache.
- **Each store keeps its own entries on its own thread.** It reports their bytes and offers its evictable entries to the ledger, each with a recreate cost and a likelihood of use. The ledger decides, and the owning thread drops entries on its next turn. This removes the fixed splits and the per-cache trim rules.
- **The ledger counts in-flight render memory and upload staging.** Today a render's own storage and each upload's staging copy are not counted: a native edit peaked 0.5–0.7 GiB above the count at a 3 GiB target.
- The [eviction protection](../docs/specs/render-scheduling.md) rule stays: only the editing photo's restart inputs are protected, and other optional stages are releasable (owner, 2026-12-03).

## Open questions

- [ ] A cost scale that compares thumbnails with GPU stages fairly.
- [ ] Memory-pressure sensitivity. Deferred by the owner on 2026-12-03, to revisit only if swapping still hurts now that uploads no longer zero mapped buffers under the device lock ([optimization log](../docs/optimization-log.md#never-map-an-upload-buffer-while-the-display-presents)).
- [ ] Caps that remain beside the working-set target: the preparation store's eight photographs, the source preparation's 32 entries and the twelve cached uploads. The store's 64 MiB byte cap made six Quattro photographs evict each other's constant tables on every slider value (MacBook q6 drag: mean update gap 260 → 22 ms, and 72 → 18 ordered blue repair builds in a traced drag), so it was removed. The ledger should make the others unnecessary.
- [ ] The `memory.target_bytes` trace counter reports each trim's limit, not the target. Rename it with this work.
