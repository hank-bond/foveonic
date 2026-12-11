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

- [x] **Inventory (read-only).** For every producer and reader of `DefectFlags`: which states it writes and reads, whether its pixel set is known before dispatch, its access pattern (own pixel, neighbours, scan), and the typical flagged-pixel count and shape (isolated, columns, regular grids) on real Merrill and Quattro originals, including monochrome and the sd bodies. Record the findings here.
- [x] **Choose.** One defect-set type with one owner, or the fewest structures the inventory justifies, each mapped to the stages it serves. Record the decision and why the others were rejected. Owner approval before implementation.
- [x] **Apply.** Migrate the stages one at a time. Each step keeps outputs byte-identical (shader changes are acceptable within expected rounding differences, owner 2026-12-10), passes the original-file and GPU tests for the stages it touches, and is reviewed independently. Retire `DefectFlags` dense maps and `EmptyDefectFlags` where nothing still needs them; the integer-layout sizing gap goes with them.
  - [x] **Remove the empty colour mask and `hlp-repair.defects`** (2026-12-11). `EmptyDefectFlags`, the mask input and `!= 0` tests of `ChromaRepair`, `RgbDespeckle` and `ChromaClusters`, the preview's reduced flags and their session retention, and `SparseRepair`'s exported defects with the density writes that only fed it are gone. `RgbDespeckle`'s count of unmasked immediate neighbours went with the mask, since it is now always eight. Final float images were byte-identical to the base on dp0, dp1, dp2, dp3, dp3 ISO 800, sd Quattro and sd Quattro H in colour, monochrome, fast and draft, and on Merrill Medium and Hazy Coast in colour and monochrome. So were `hlp-repair.rgb`, `hlp-repair.blue` (dp bodies; the sd bodies have no HLP), `chroma-repair.single`, `chroma-repair.rgb`, `chroma-despeckle.rgb` and `chroma-clusters.rgb` on every Quattro.
  - [x] **One defect set, a packed map for blue repair and `Fppd` mono** (2026-12-11). `defect_set::DefectSet` owns a catalogue's marks: sorted unique pixel indices with a nonzero two-bit state, the last mark for a pixel winning and clear marks then dropped. Dark offsets upload and binary-search it. Directional repair and `Fppd` mono expand it with one shared kernel (`ExpandDefects`, replacing directional's marking phase and `FppdMask`) into a packed map, sixteen pixels to a word with rows padded to whole words (`defect_map.wgsl`). Blue repair reads and writes the map with atomics; `Fppd` reads it plainly after expansion, masking each read to its one bit. The planner sizes `DefectFlags` at `defect_set::map_bytes`, so `luma-repair.defects` is planned at 5.2–7.1 MiB instead of 330–455 MiB.
    - Byte-identical against the previous slice: final images for the same photographs and modes as the first slice, and `luma-repair.directional`, `luma-repair.dark-offsets` and `luma-repair.blue` on every Quattro and `phase-detection.blue` on both sd bodies.
    - The review found that the packed map does not wrap a lookup past a row's end to the next row, as the flat index did. No lookup can get there: job selection keeps blue repair's windows at least one pixel inside each row, and `Fppd`'s grid border does the same for its searches. Both shaders say so. A GPU test checks that jobs sharing a map word in one batch match one job per batch.
    - GPU time on the M1 Pro, median of 6 alternating runs per build (12 for sd Quattro H), `--profile gpu`: `Fppd` mono fell from 22.3 to 15.2 ms on the sd Quattro and from 10.5 to 6.0 ms on the sd Quattro H. Directional repair (now including the expansion) went from 3.53 to 3.37 ms on the dp2, 19.66 to 19.64 ms on the sd Quattro and 6.97 to 7.52 ms (+8 %) on the sd Quattro H; general and dark-offset repair stayed within 3 %. The atomic loads in the search loop cost at most about half a millisecond.
  - [x] **`SparseRepair` flags indexed by its grid** (2026-12-11, owner approved the follow-up). Repair flags only pixels on its 16 × 4 sampling grid, so its per-pixel `u32` mask and the per-pixel float copy of it in scratch became one buffer of hot-pixel words and mask words per grid cell (1/64 of a plane each); reads off the grid return zero. Density reads the mask directly, since nothing writes it after it is filled. Byte-identical: final images as above, `hlp-repair.rgb` and `hlp-repair.blue` on the dp bodies, and a hash of the node test's outputs in RGB-only and blue modes. Scratch fell from 273.2 to 232.6 MiB on the dp2 and the node's GPU time by 4 % (32.0 → 30.7 ms). The review moved the median plane's border zeroing into the median pass, where it stays inside scratch when blue is not requested.
  - [x] **`reconstruction.mask` computed where it is read** (2026-12-11). `ByteMaskDouble` doubled the half-size highlight mask into an 82.5–113.8 MiB buffer whose only reader, residual detail, reads it once per pixel. Residual detail now does the same integer cubic doubling as it reads (`with_half_size_mask`), and the node is gone, with its wrong declared extent. `HighlightMask` outputs stay planned at the generic 16 bytes a pixel, four times their size: sizing them truly would leave `HighlightRestoration`'s first-run estimate, whose generic scratch is three times its planned outputs, below its 52-byte-a-pixel work buffer. That waits for an audited contract for the node. `reconstruction.detail` and final images byte-identical on every Quattro in all four modes. GPU time of doubling plus detail: 13.7 → 12.2 ms on the dp2, 18.8 → 16.7 ms on the sd Quattro H. The dp2's full render peak fell from 1310 to 1274 MiB.
  - **`highlight-restoration.mask` and `recovery-flags` stay dense: proposal for the owner.** They hold graded byte values (0–255), not a few states, are detected in the shader anywhere in a highlight, and are read by pooling, regional crops, `MaskImage`, `RawColorBlend` and residual detail, and retained for the session at the working grid. None of the set structures fits. Packing four values to a word would save 15–21 MiB each at full resolution but changes every reader's shader and the crop and pool layouts; a tiled map would suit clustered highlights but needs occupancy measured on highlight-heavy originals first. Neither is done.
- [x] **Measure.** `coordinate.py compare --memory` against the base on a Mac, and the scheduler's planned against attributed memory for the migrated stages.
  - [x] **Compare** (2026-12-11), `502dd006` against the branch base `47e00862` on broken-screen-macbook-pro (M1 Pro), `--memory`: every workflow within noise. Peak memory: initial-8 1601 → 1605 MiB, warm-edit-8 1621 → 1585 MiB, cached-switch-8 1588 → 1625 MiB, cache-workflow-2 1449 → 1449 MiB, none beyond its floor. Two latency actions moved below their floors with low p: warm-edit-8's warm edit 33.1 → 41.8 ms (p 0.0001, floor 20) and cached-switch-8's initial selection 1130 → 1181 ms (p 0.005). The warm edit was real (next item); the initial selection moved 2 % in the rerun and 5 % faster after the fix.
  - [x] **Warm-edit slowdown found and fixed** (2026-12-11). A rerun with 12 trials confirmed warm-edit-8's 33.2 → 42.1 ms (p < 0.0001); the same compare of the first slice alone showed none. `profile_editing` located it on the sd bodies (3.8 → 13.8 ms per warm edit) with no change in GPU work: the recipe rebuilt the luma `Fppd` preparation for every graph, and its `DefectSet` now went through a tree. The preparation is now cached per photo, as the chroma one already was, and `DefectSet` uses a stable sort. Byte-identical. Compare `79cd18f6` against `47e00862`, 12 trials, `--memory`: warm edit 33.2 → 25.1 ms and initial selection 1144 → 1089 ms (−5 %) on warm-edit-8, cached-switch-8 initial selection 1138 → 1081 ms, peak memory within noise (1610 → 1593 and 1625 → 1591 MiB).
  - [x] **Planned against attributed memory** (2026-12-11, `FOVEONIC_GPU_MEMORY_LOG`, dp2 and sd Quattro H). The first graph's planned outputs now equal the attributed outputs for every migrated stage: blue repair 82.5 MiB (dp2) and 113.8 MiB (sd H), directional repair 87.6 and 120.9 MiB including its packed map, `Fppd` mono 113.8 MiB, and `ResidualDetail` 82.5 MiB. `highlight-restoration.mask` is still planned at 82.5 MiB for 20.6 (above). Scratch is still planned generically at three times the output until a node has run, then learned. `SparseRepair` scratch, learned after one run, is 232.6 MiB on the dp2 (273.2 before).
  - [x] **Compare the follow-ups** (2026-12-11, broken-screen-macbook-pro, `--memory`, initial-8, warm-edit-8, cached-switch-8, cache-workflow-2). `0add1ed2` (grid-indexed `SparseRepair`, with the warm-edit fix) against `47e00862`: initial selection 5 % faster on initial-8 and warm-edit-8 (1148 → 1088 and 1145 → 1087 ms), everything else within noise, peak memory within its floor. `c0282c1f` (mask doubled where read) against `0add1ed2`: every workflow within noise, peak memory within its floor. The full-resolution savings above probably do not reach these workflows' peaks, which their reduced previews and caches set.
- [ ] **Guidance.** Drafted as [flags and masks](../docs/architecture/flags-and-masks.md) (2026-12-11): when a node uses a sorted set, a packed map, a grid-indexed buffer, a value computed where read or a dense map, how it expands on the GPU and how it declares its size. Awaiting owner review.

## Inventory (2026-12-10)

Read from the shaders and node modules, and measured by printing counts from the prepared CPU lists of a throwaway test (reverted) over the example originals. Only the Quattro recipe uses `DefectFlags`. Merrill has no defect-flag map: its calibrated defect repair already binary-searches a sorted record list (`calibrated_defects.wgsl`). Monochrome is a rendering setting, so the repair graph and catalogues are the same as for colour. Quattro LOW-resolution renders skip the blue repair stages.

| Stage | States written / read | Set known before dispatch | Access | Typical count and shape |
|---|---|---|---|---|
| `DirectionalBlueRepair` (`luma-repair.defects`) | Marking pass writes 2 (defect) or 0 at every catalogue mark; each job reads 2 in a 21 × 21 search window and writes 1 (repaired) at its own pixel | Yes: marks and jobs come from `BadPixelsLumaF23` | Up to 440 window lookups per job when its search runs; writes at own pixel, in ordered batches whose jobs are more than 11 px apart | Marks 0.54–1.0 % of blue pixels; defect (2) 0.32–0.80 %; jobs equal the defect pixels at base ISO |
| `GeneralBlueRepair` | Reads 1 at own pixel (skip), not-2 at the 5 neighbours above and beside it, 2 in the window; writes 1 at own pixel | Yes, same marks | Same as directional; the map is not read after this stage | 4.6k–15k jobs (0.02–0.07 %) |
| `DarkOffsetBlueRepair` | No map; reads marks | Yes | 3 × 3, binary search in sorted marks | 41k–116k jobs |
| `EmptyDefectFlags` → `ChromaRepair` Single and General, `RgbDespeckle`, `ChromaClusters`, preview `ReduceLayers` → working-grid `RgbDespeckle` | Nothing ever writes it; all readers test `!= 0` | Yes: always empty | Own pixel, 3 × 3, despeckle window, and a full scan in the reduction | Zero pixels |
| `SparseRepair` (`hlp-repair.defects`) | Bits 1, 2, 4 from hot-pixel detection, later a byte value at density events | No: detected in the shader | Full-grid write pass; reads only at the fixed grid x % 16 = 0, y % 4 = 0 (at most 1/64 of RGB pixels) | Not measured (needs a GPU run); bounded by the grid. No recipe requests the output; only the node's unit test does |
| `Fppd` mono (sd Quattro and sd Quattro H), internal Boolean mask | Writes 1 at positions; reads 0/1 | Yes: `BadPixelsLumaF23` filtered by image severity | 6 fixed neighbours, two 21 × 21 searches and a 10-sample patch per site, at 340 × 90 sites; read-only after marking | 0.31 % (sd Quattro H) and 0.73 % (sd Quattro) |

Measured shapes on dp0, dp1, dp2, dp3 (ISO 100 and 800), sd Quattro and sd Quattro H originals:

- Defects are isolated points scattered over the whole sensor. Only 3–8 % of defect pixels touch another, the longest vertical or horizontal run is 3–6 pixels, and the busiest column holds 46–87 marks out of about 3,700 rows. One sd Quattro H row holds 773 marks (12 % of the row); nothing forms full columns or rows.
- They do not cluster: 62–82 % of 16 × 16 tiles and 86–92 % of 32 × 32 tiles contain a mark.
- A 21 × 21 search window holds 1.6–4.0 defect pixels on average, and 3–20 % of windows hold none.
- Colour catalogues (`BadPixelsChromaF23`) hold 2–3.8 % of RGB pixels, but their stages read only the empty mask, never a map built from them.

Sizes today: a dense blue map is 82.5 MiB on a dp Quattro (5888 × 3672), 84.8 MiB on an sd Quattro and 113.8 MiB on an sd Quattro H, and the planner plans it at four times that (330–455 MiB). The empty colour mask is 20.6–28.4 MiB and is planned at 82.5–113.8 MiB; its reduced copy is retained for the session. The sd `Fppd` mask is a further 84.8–113.8 MiB transient, and `SparseRepair`'s internal mask 20.6–28.4 MiB.

### Answers to the open questions

- **Scans.** Only readers of the always-empty colour mask scan every pixel (`RgbDespeckle` and the preview reduction). `SparseRepair` writes every pixel but reads only its grid. No reader of a non-empty set scans.
- **HLP and phase correction.** Phase correction's set is known on the CPU before dispatch. HLP (`SparseRepair`) detects its set in the shader, but only on a fixed grid, and nothing downstream reads its output.
- **States.** No catalogue-driven stage needs more than clear, repaired and defect. `Fppd` needs one. `SparseRepair` uses three bits internally.

## Decision (owner approved, 2026-12-10)

One owner: a `DefectSet` built once on the CPU from a catalogue, holding the sorted, deduplicated pixel indices with a 2-bit state each (the sorted marks blue repair already prepares). A node uses it in one of two ways:

1. **Search the sorted list** when the node only reads, and only a small neighbourhood. Dark offsets already do this, as does Merrill's calibrated defect repair. Cost: about 18 reads per lookup, kilobytes to 1.4 MiB.
2. **Expand it on the GPU into a packed 2-bit map** (16 pixels to a 32-bit word, row-padded) when the node writes states or searches windows: directional and general blue repair, and `Fppd` mono. Lookup costs one read plus a shift, as today. Writes use `atomicOr` and `atomicAnd`, because two jobs in one batch can share a word: same row, 12–15 pixels apart. The map is 5.2 MiB (dp), 5.3 MiB (sd) or 7.1 MiB (sd H), saving 77–107 MiB per blue repair chain and the same again for the sd `Fppd` mask. A `DefectFlags` output declares its own byte length, ceil(width / 16) × height × 4, so the planner stops falling back to 16 bytes a pixel. The planned size of `luma-repair.defects` drops from 330–455 MiB to 5–7 MiB.

Remove, rather than convert:

- **The empty colour mask.** Remove `EmptyDefectFlags`, the mask input of `ChromaRepair`, `RgbDespeckle` and `ChromaClusters`, and the preview's reduced flags, with their `!= 0` tests. This saves 20.6–28.4 MiB, its planned 82–114 MiB, and the session-retained reduced copy. It is the first slice: simplest, and output is identical by construction.
- **`hlp-repair.defects`.** No recipe requests it. Drop the output and the density-phase writes that only feed it. Keep `SparseRepair`'s internal mask dense for now: it is detected per image, written by a full-grid pass, and the shader's many reference-matched phases make a grid-indexed layout (a pattern rule, 1/64 of the size) a separate, riskier follow-up.

Rejected: a tiled sparse map, because 62–92 % of tiles are occupied; run-length rows, because runs are at most 6 pixels; pattern rules for catalogue sets, because their points do not follow the phase-detection grid, which `Fppd` already handles through its grid parameters; and the sorted list for blue repair and `Fppd`, because their 21 × 21 searches would make about 440 binary searches per job, about 18 reads per lookup instead of one, on the hottest loop.

Risks to byte-identical output:

- Duplicate catalogue coordinates. Today the last record's mark value wins, and the set must keep that. None of the seven Quattro originals has duplicates in the valid range, so a unit test must cover it.
- Packed writes in one batch are commutative bit operations, and batches stay ordered across dispatches, so results are deterministic. `atomicLoad` reads in the search loop may cost more than plain loads on some backends; time blue repair and `Fppd` on the M1 Pro, and check Windows and the browser for correctness.
- `Fppd` sums its mask reads, so its lookup must return 0 or 1.
- Removing the colour mask and the HLP output changes bind layouts, cache keys and session retention, but not pixels.

The owner approved this decision on 2026-12-10, with `Fppd` mono's internal mask in scope and dark-offset blue repair staying on the sorted list, where a map would add 5 MiB it does not need.

## Other dense buffers seen

- `SparseRepair`'s internal mask and its scratch copy: grid-indexed (above).
- `reconstruction.mask`: computed where read (above).
- `highlight-restoration.mask` and `recovery-flags`: still dense (proposal above).
- `ChromaClusters`' and `cluster_repair.wgsl`'s per-cluster patch masks are already sized per cluster, so they are not candidates.
