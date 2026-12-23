---
summary: "GPU row-banding correction fits the native geometric patch banks, rejects scene-correlated residuals, and subtracts bounded additive per-row sensor bias before reconstruction."
kind: reference
status: accepted
implementation: conforming
---

# Row banding correction

## Requirements

- The engine **must** estimate native additive per-row layer bias after despeckle and before reconstruction/color conversion.
- Geometric 31/73/151-pixel polynomial fits **must** follow the reference patch banks, transposed sample order, correlation rejection, stable row contributions, count floor, and WB-scaled discard limits. Native row+1 consumption and asymmetric application bounds **must** be preserved.
- Photographic fitting, residuals, statistics, and correction **must** execute on GPU. Host fitting-matrix preparation **may** use fixed geometry only.
- Original input and retained artifacts **must** remain immutable.
- Row correction **must** default on with an independent shared GUI/CLI control. Inspection **must** provide corrected layers; the engine **must** make small row diagnostics available without requiring reconstruction/color/tone execution.
- Reduced Merrill previews **must** preserve the requested row correction using the [working-grid estimation contract](./small-previews.md). Native photographs, inspection and DNG processing retain their established operation order and equations.

## Implementation and evidence

`banding.layers` retains corrected sensor layers. Engine-only `banding.rows` has four columns: applied red, green, and blue bias in sensor-code units, then contribution count. The table stores one four-float entry per working sensor row. Image row y consumes diagnostics row y+1, retaining the reference convention. A regional image fits only the rows it needs. Its full-height workspace cannot satisfy a request for the complete table. A table request requires whole input support and may skip writing the corrected image. GUI inspection continues to expose images only. CLI switches are `--row-correction` and `--no-row-correction`.

Double-precision geometric Gram solves produce the least-squares weights for the three selected full-rank bases. No image values enter those host solves. GPU fitting runs independent coefficients in parallel while each RGB recurrence retains its ordered float32 FMA. Compensated float32 patch statistics approximate double-precision sums. A workgroup distributes each patch across lanes and merges compensated partial sums in fixed order. Parallel patches feed stable metadata-derived row links, so final row accumulation keeps a fixed order and UInt16 count behavior. The residual workspace is reused by patch size to remain below a full-frame-sized GPU binding. Its private row-major layout lets adjacent GPU lanes access adjacent residuals. Row means use the corresponding index while retaining their original summation order.

[Banding tests](../../crates/foveonic/src/nodes/sensor/banding_test.rs) check recorded fitting weights for all three patch sizes and recorded row biases and counts for a seeded synthetic source. They also cover ordered contributions, application bounds, bright, dark and correlated patch rejection, regional and reduced grids, and immutable input. The [Merrill preview tests](../../crates/foveonic/src/render/recipes/merrill/preview_test.rs) compare the table requested alone and with an image after a patch against a fresh whole render.
