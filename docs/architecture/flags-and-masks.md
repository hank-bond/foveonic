---
summary: "Nodes that mark pixels choose a sorted set, a packed map, a grid-indexed buffer, a value computed where it is read, or a byte mask from what they know before dispatch and how they read, and declare its size to the planner."
kind: reference
read_when: "Read before adding or changing a node output or scratch buffer that marks pixels, such as defects, flags or masks."
---

# Flags and masks

Most per-pixel flags are zero almost everywhere. A dense map with one 32-bit word per pixel costs 80–115 MiB at a Quattro's full blue resolution, and the planner charged unknown layouts four times that. The [defect sets plan](../../plans/archived/defect-sets.md) replaced most such maps. This page records how to choose for a new node.

## Choose the structure

Ask three questions: is the set of marked pixels known on the CPU before dispatch, does the node write marks while it runs, and how does it read them?

| Structure | Use when | Lookup | Example |
|---|---|---|---|
| None | nothing writes the mask, or nothing reads it | — | The always-empty colour mask and `hlp-repair.defects` were deleted, not converted |
| Sorted set (`DefectSet`) | the set is known before dispatch, the node only reads it, and each pixel looks at a small neighbourhood | binary search, about 18 reads | Dark-offset blue repair; Merrill calibrated defects |
| Packed map expanded from a sorted set | the set is known before dispatch and the node writes states, or searches large windows | one read and a shift | Directional and general blue repair; `Fppd` mono |
| Grid-indexed buffer | the shader detects the set, but only on a fixed lattice | one read for lattice pixels, none elsewhere | `SparseRepair`'s 16 × 4 grid |
| Computed where read | one consumer reads a derived mask once per pixel | the derivation, inside the consumer | Residual detail doubles the highlight mask as it reads it |
| Byte mask | the shader detects values of at most 255 anywhere and several nodes read them | one read, a shift and a mask | `highlight-restoration.mask` and `recovery-flags` |

Measure the set before choosing: count, share of pixels, run lengths and tile occupancy on real originals. Defect catalogues are isolated points: 0.3–1 % of pixels, runs of at most six, and 62–92 % of 16 × 16 or 32 × 32 tiles occupied. That ruled out tiled maps and run-length rows.

## Sorted sets

`DefectSet` is the one owner of a catalogue's marks: pixel indices sorted and unique, each with a nonzero state of at most three bits: blue repair's states, or the channels a Merrill calibrated defect affects. The last mark for a pixel wins, as in the reference implementation, and clear marks are dropped. Build it once per photo through the engine's preparation cache (`Engine::prepared`), not inside graph building: recipes build a graph for every edit, and rebuilding a large set there once cost 10 ms per warm edit. A set built from settings, such as a noise calibration, takes their identity in its key.

A shader that searches the set binds the uploaded entries as `defect_entries` and looks pixels up with `defect_state` (`defect_search.wgsl`), passing their count. An empty set uploads one placeholder entry that a search with a zero count never reads.

## Packed maps

`DefectSet::expand` writes a new packed map on the GPU with the shared `ExpandDefects` kernel. It refuses states wider than the map's two bits. A map holds sixteen pixels in each 32-bit word, two bits each, and every row starts on a new word. Shaders read it through `defect_map.wgsl` (`defect_word`, `defect_shift`).

- When jobs running together can write pixels that share a word, write with `atomicAnd` to clear the bits, then `atomicOr` to set them, and read with `atomicLoad`. Bit operations commute, so results stay deterministic.
- A node that only reads after expansion may bind the map as plain `u32` and read without atomics.
- Mask each read down to the bits the node uses. A shader that adds up flags must see 0 or 1.
- Unlike a flat per-pixel index, a lookup past a row's end does not continue at the start of the next row. Keep windows inside rows, and say so in the shader where that is not obvious.

## Byte masks

A byte mask holds one value from 0 to 255 for each pixel, four pixels to a 32-bit word, and every row starts on a new word (`byte_mask.rs`). Shaders address it through `byte_mask.wgsl` (`byte_word`, `byte_shift`, `byte_value`). `DataType::HighlightMask` outputs are byte masks.

- Neighbouring pixels share a word. A shader that writes one pixel per invocation sets its byte with `atomicOr` and can skip zero values. Start with cleared storage even when reusing a buffer. [Pooling](../../crates/foveonic/src/nodes/sensor/pool.rs) uses `ctx.zeroed` for the declared output. A generated call borrows the `atomic<u32>` array as writable `u32` words. The shader owns the atomic operations. A node with one writer per word can store whole words.
- Readers unpack with `byte_value`. They never read the padding at a row's end.
- A copied region must start on a word, so its rows copy as whole words (see [ImageRegion](../../crates/foveonic/src/nodes/finish/image_region.rs)).
- A value wider than a byte needs its own layout. Keep a word per pixel only for values that need it.

## Grid-indexed buffers

When a shader can only flag a regular lattice, index its buffer by lattice cell and return zero off the lattice. Guard every write with the lattice test, including writes from clamped neighbour coordinates, and size the buffer from the same cell counts the shader uses.

## Computed where read

If a mask exists only to be read once per pixel by one node, compute it in that node instead of storing it. Keep integer arithmetic and clamping identical to the stored version, so output stays byte-identical. Mark the input's reach as global when the consumer reads a different grid.

## Plan the memory

- Declare every output's real size. Image outputs get it from their image description. [`DataType::byte_len`](../../crates/foveonic/src/graph.rs) uses `defect_set::map_bytes` for `DefectMap` and `byte_mask::bytes` for `HighlightMask`. Clipping evidence holds eight floats per output cell.
- When declaring a layout, check that the node's first-run estimate still covers its scratch. Without an audited contract it reserves three times its planned outputs, which small masks can bring below a node's work buffers. `HighlightRestoration` has an audited contract for that reason (`Prepared::allocation`), and a GPU test checks that its first estimate equals what its first run takes. After the first run the estimate is learned per operation kind from the largest run so far, so the contract matters most for the first run. A learned estimate can still fall short when a later run of the same kind requires fewer outputs than the node allocates, or runs a mode with more scratch, by those outputs or that scratch.
- An output's declared extent must match what the node writes.
- Scratch belongs to the node and is learned after its first run. Size it for the mode the node runs in, such as RGB-only or blue not requested, and keep every write inside it.
- Before closing the change, compare the planner's first estimate with the attributed run in a `FOVEONIC_GPU_MEMORY_LOG` log ([memory per step](../profiling.md#memory-per-step)).

## Check the change

Outputs and the intermediates the node touches stay byte-identical on the example originals: Quattros in colour, monochrome, fast and draft, and Merrills when they share the node. Shader changes may differ only by expected rounding, and any difference is reported. Time the node on the GPU, and run a build comparison with memory sampling for workflows that run it ([compare two builds](../testing-coverage.md#compare-two-builds)).
