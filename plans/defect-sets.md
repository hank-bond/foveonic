---
summary: "Replace the dense per-pixel defect-flag maps with sparse structures chosen from an inventory of their producers and readers, then record when future nodes should use each pattern."
---

# Defect sets

Owner direction, 2026-12-10: defect flags probably don't need a dense map. Make this a plan: inventory every producer and reader, apply the best-matching structures, then write guidance so future nodes know which pattern to use. The work builds on the split blue repair and phase-correction nodes from the [one memory ledger](./one-memory-ledger.md) work.

## Background

`DefectFlags` outputs are dense maps with one 32-bit word for every sensor pixel, almost all of them zero. `EmptyDefectFlags` creates one for an extent; the blue repair stages (`DirectionalBlueRepair`, `GeneralBlueRepair`) and the HLP and phase-correction stages write and read it. On a Quattro's full-resolution blue layer a map is about 80 MiB.

- The planner has no image layout for integer flags, so it plans these outputs at 16 bytes a pixel instead of 4, which overstates memory freed after General blue repair by about 230 MiB on a Quattro.
- Dark-offset blue repair already stopped using a full-size mask: it looks its marks up in the sorted mark list the CPU prepares, with byte-identical output and no measurable latency change on the M1 Pro (2026-12-10).
- The blue repair shader reads the map at neighbours of the pixel being repaired and writes "repaired" as it goes. Every pixel it can mark is known before dispatch: the uploaded defect marks and the prepared repair jobs.

## Candidate structures

| Structure | Lookup | Size at about 20 Mpx | Fits when |
|---|---|---|---|
| Dense 32-bit map (today) | one read | about 80 MiB | always, wastefully |
| Packed 2-bit map | one read | about 5 MiB | few states; neighbouring pixels share a word, so concurrent writes need atomics |
| Sorted pixel list with a state per entry | binary search, about 15 reads | kilobytes | the pixel set is known before dispatch |
| Tiled sparse map: a coarse occupancy grid plus dense tiles where needed | two reads | small | defects cluster |
| Pattern rule | computed | none | defects follow a regular layout, such as phase-detection grids or column lists |
| Run-length rows | row search plus run search | small | defects form long runs; poor for random neighbour lookups |

## Steps

- [ ] **Inventory (read-only).** For every producer and reader of `DefectFlags`: which states it writes and reads, whether its pixel set is known before dispatch, its access pattern (own pixel, neighbours, scan), and the typical flagged-pixel count and shape (isolated, columns, regular grids) on real Merrill and Quattro originals, including monochrome and the sd bodies. Record the findings here.
- [ ] **Choose.** One defect-set type with one owner, or the fewest structures the inventory justifies, each mapped to the stages it serves. Record the decision and why the others were rejected. Owner approval before implementation.
- [ ] **Apply.** Migrate the stages one at a time. Each step keeps outputs byte-identical (shader changes are acceptable within expected rounding differences, owner 2026-12-10), passes the original-file and GPU tests for the stages it touches, and is reviewed independently. Retire `DefectFlags` dense maps and `EmptyDefectFlags` where nothing still needs them; the integer-layout sizing gap goes with them.
- [ ] **Measure.** `coordinate.py compare --memory` against the base on a Mac, and the scheduler's planned against attributed memory for the migrated stages.
- [ ] **Guidance.** Add the patterns to the architecture guidance (when a node should use a dense map, a pixel list, a tiled map or a pattern rule, and how it declares and sizes the output), with the migrated stages as examples, so new nodes pick the right one.

## Open questions

- Do any readers scan every pixel rather than look up known ones? A scan favours a dense or packed map.
- Are the HLP and phase-correction pixel sets known before dispatch, as blue repair's are?
- Does any stage need more than the three states blue repair uses (clear, repaired, defect)?
