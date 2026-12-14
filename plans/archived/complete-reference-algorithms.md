---
summary: "Track remaining reference-algorithm follow-ups and the completed default photographic output resizer."
status: archived
---

# Complete the remaining reference algorithms

The stage inventory predates later processing work. Recheck any apparent omission against the current pipeline. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

The owner accepted the implemented photographic and interface results and closed review-only checkpoints. The open steps below remain. They do not require another photographic acceptance pass for the existing implementation.

## Scope

Complete the algorithm gaps identified in the [implemented-node audit](./ordered-repair-and-node-audit.md):

- Camera repair setup and order: JPEG records, original-signal bad-red detection and override masks, main camera records, and distinct packed `BadClustersF20` repair.
- Highlight restoration with original saturation provenance and inspectable intermediate artifacts.
- Row banding, column and pattern conditioning at the reference positions in preprocessing and reconstruction.
- The reduced high-ISO reconstruction route and the final reference high-pass application.
- Production noise-derived despeckle adjustment and automatic ColorDQ gain integration, without reintroducing the fixed WB-scale bug.
- Reference sharpening in place of the earlier Gaussian substitute, and the reference photographic kernel as the default for explicit TIFF output dimensions.

Keep photographic arithmetic on the GPU, host decoding, metadata preparation and packaging in Rust, immutable sources and retained artifacts, typed selective graph execution, and Merrill camera boundaries. GPU arithmetic is float32. Preserve attribution.

This pass excludes compressed DNG, monitor profiles, lens or monochrome additions, general caching, docking and production hardening. Existing independent camera-repair and despeckle switches and reconstruction opt-in behavior remain meaningful. Do not invent per-filter Off semantics for reference presets.

## Steps

- [ ] Inventory the reference orchestration, parameters, saturation encoding, stage activation and graph extension points; record implementation choices.
- [x] Implement GPU camera setup, bad-red detection with override masks, and ordered cluster repair.
- [x] Implement GPU highlight restoration with saturation provenance.
- [x] Implement GPU row banding correction with inspectable diagnostics.
- [x] Implement GPU column conditioning at its full-resolution reconstruction position.
- [x] Implement pattern conditioning at its full-resolution reconstruction position.
- [x] Implement the reduced high-ISO route and its restoration and projection.
- [x] Apply the final high-pass through sharpening and retire the Gaussian substitutes.
- [ ] Integrate production despeckle adjustment and automatic ColorDQ gain with shared parameter preparation and explicit controls where still required.
- [x] Make reference photographic output resizing the default for explicit TIFF dimensions.
- [ ] Check all listed stages together: independent correction controls, zero and positive Sensor gain, selective roots, signed and headroom values, borders and retained ownership.
- [ ] Render and review the six Merrill example originals and the GUI controls and intermediates.
- [ ] Run the maintained correctness tests, strict Clippy, Python tooling tests, builds, documentation checks and formatting.

## Implemented stages

Each stage has synthetic tests against recorded output fixtures, described in the [fixture index](../../crates/foveonic/tests/data/README.md), plus behavioral checks of its promises.

### Camera repair

Complete camera repair integrates original-signal bad-red detection, main override masks, main, JPEG and detected list order, and packed cluster matching. The graph retains an immutable SensorLayers dependency for detection. Camera mode selects independent BP/BC offsets; manual badness sets the pixel minimum and exact cluster class. Initial cluster masks and stable quality ordering are metadata-only host preparation; patch costs and all repairs execute on GPU.

The JPEG list participates in raw camera repair despite its name. Its records repair a dark multi-pixel defect in `sunlit-red-flower.x3f` near sensor `(868,2016)`, which the overlapping packed cluster then refines. [Camera repair tests](../../crates/foveonic/src/nodes/sensor/camera_repair_test.rs) check the block in isolation and on the full photograph.

### Highlight restoration

Original camera saturation runs and indices decode into an immutable packed per-pixel upload. GPU connectivity cleanup, multi-layer neighborhood mapping, stable row-major donor compaction and table accumulation run after camera repair and before despeckle. `highlight.layers` and metadata-only `highlight.density` are inspectable; density-only selection skips the photographic prefix. Restoration defaults on independently of camera repair and despeckle, with a shared GUI control and CLI `--highlight-restoration`/`--no-highlight-restoration`. Global Sensor gain is normalized for this operation; zero remains finite black.

### Row banding correction

The 31/73/151 patch banks, transposed polynomial fitting, scene-correlation rejection, ordered row means and counts, count floor, WB-scaled discard limits, row+1 consumption and asymmetric application bounds run on GPU after despeckle. Fixed full-rank geometric bases use a double-precision Gram solve on the host, with no photographic values. Compensated float32 statistics keep a fixed summation order. The residual workspace is reused per patch size to stay below a full-frame storage binding.

### Column conditioning

Column correction runs after base bilateral and local-mean filtering and before luminance and detail estimation. It modifies each raw processing tile, not the filtered base, through a distinct `ConditionedTiles` dependency. Color conditioning uses horizontal window 27 by default, column preset 2, 40-row blocks, divisor `block_height+1`, strict 6% eligibility and 0–32766 clamping. The last corrected column includes a zero scratch-filter column. Tile-row cuts come from the column area, not the gain or shading rectangle. Base and edge roots skip column work, and conditioned-layer inspection skips the base computation.

### Pattern conditioning

Pattern suppression consumes the luminance ratio after diffusion, extrema and ratio creation and before residual mixing. Min/max emits grouped transposed windows with a final complete-group extent. First-pass scratch keeps the transposed edge weights from base filtering through an explicit `PatternSeedTiles` dependency. Horizontal swaps run row-major and vertical swaps column-major; each pass starts deterministic xorshift128 offsets at index zero and wraps after each selected span. Lines run in parallel with ordered selected-pixel prefixes; swaps within a line stay sequential. Final blending restores original ratios outside the selected threshold only within the span margin. Span is at most 9.

Recipes omit `Pattern` at a zero camera blend or blend threshold. `detail.raw-ratio`, `detail.ratio` and `pattern.mask` are inspectable. Additional-table row selection uses effective ISO while interpolation uses clamped capture ISO, including extrapolation.

### Final sharpening

Reconstruction generates a ratio-aware mono high-pass before residual application and projects tile cores into a separate sharp plane. Final color sharpening packs it as `min(signal,8191)*4+0.5` with truncating i32→i16 wrapping, then applies nonnegative RGB brightness proportions, absolute ±1000 and relative ±35% limits and a 32767 ceiling before tone. Without reconstruction, a unity-ratio mono high-pass is generated from linear RGB. Signal inspection stays floating. The effective amount remains optional, with 0 as Off.

### Reduced reconstruction

Metadata-selected local 0.625/0.75/0.875 and global 0.375/0.5 filtering are integrated as the [reduced reconstruction specification](../../docs/specs/reduced-reconstruction.md) describes. Polyphase coefficients, starts and advances are host preparation; sampling, filtering, means, context extraction and projection run on GPU. Compact reduced input tails are zeroed rather than reading the next tile.

### Photographic output resizing

The photographic resizer is distinct from the triangular processing-buffer resampler. TIFF encoding materializes explicit output dimensions through a GPU 4×4 phase-kernel pass, then converts to the destination through the existing encoder. Host preparation keeps radial and separate-axis coefficients, fractional phases, signed 16.16 increments, rotations and derived-unit-scale direct sampling. Native-size exports bypass the pass. Signed samples and headroom survive interpolation, physical-edge taps clamp to owned storage, and singleton axes are supported. The working image, preview sampling, DNG recipe and reconstruction resampler are unchanged.
