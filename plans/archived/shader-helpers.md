---
summary: "Share the precise-arithmetic shader helpers that 37 shaders copied: one function per exact variant, then variants merged where outputs stayed identical."
status: archived
---

# Shader helpers

The shared shader helpers and their checks landed. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Owner direction, 2026-12-11: WGSL has no imports, so shaders carried their own copies of precise-arithmetic helpers in different styles, and an evaluation found the copies were not all the same. Share them through the existing composition in [`kernels.rs`](../../crates/foveonic/src/gpu/kernels.rs), without a new dependency (WESL was evaluated and deferred). First a tick pass: one shared file with one precisely named function per variant, outputs byte-identical. Then a tock pass: merge variants one operation at a time where the difference stays within rounding error. Shader changes are acceptable within expected rounding-error differences (owner, 2026-12-10).

## Steps

- [x] **Tick: one function per variant** (2026-12-11). [`precise.wgsl`](../../crates/foveonic/src/gpu/shaders/precise.wgsl) holds one function per variant. `kernel_code` prepends it to any module that calls a `precise_` function, as it already prepends the clipping layout, so a module composed from several files gets one copy and no shader lists it. 109 copies left 37 shaders, `pair_arithmetic.wgsl` went, and `highlight_common.wgsl` keeps only its own helpers. Shader and composition lines: +450 −806.
- [x] **Tock: merge variants** (2026-12-11), one operation per commit, each measured against the commit before it.
  - Pair multiply: neighborhood noise statistics left out the low parts' product; it now uses `precise_pair_multiply`. Byte-identical on the seven Quattros in monochrome and Fast monochrome (542 outputs).
  - Pair divide: chromatic ratio took the remainder from one fma; it now uses `precise_pair_divide`. Byte-identical on the same 542 outputs.
  - Divide: the guarded form (five shaders), the unguarded one (thirteen) and the reciprocal form (blue pattern, `Fppd`) are one `precise_divide`, which returns the plain quotient for zero operands, NaN and overflow. Byte-identical on 2,239 outputs: the seven Quattros in every mode below, Merrill Medium, Hazy Coast, SD9, SD14 and DP2.
  - **Kept: Classic's plain pair add and multiply.** Fixed-point correction truncates them to integer offsets. The fma pair add moved some offsets by one code and final values by up to 3.4e-3 in up to 38,428 samples (SD10 colour, seven Classic originals), so the plain forms stay; the multiply, used beside them, was not merged either.
  - **Kept: HLP calibration's value-times-pair.** Built from the fma pair forms it moved values by up to 4 ulp, which later integer stages turned into code changes of up to 19 and final changes of up to 1.1e-3 in up to 14,619 samples on the dp Quattros (none on the sd bodies).
  - Each kept variant had one caller, so after the review they moved back into `fixed_point_correction.wgsl` and `hlp_calibration.wgsl` with the reason beside them, and the shared file holds only shared forms.
- [x] **Whole-branch tock** (2026-12-11), after an independent review of the branch as a whole; one change per commit.
  - One rule, `with_detected_helpers`, prepends the clipping layout and precise arithmetic by what a module calls; the colour field's modules use it too instead of the clipping rule alone. Composition by concatenation and kernel groups stays: those snippets have few, fixed users, and moving them onto detection would need prefixed names for no fewer lines.
  - `precise_pair_dot` replaces a three-row pair projection (y, x, z order) written out in nine shaders; wavelet contrast's inverse scale is `precise_pair_scale`. `precise_product` is now `precise_two_product`, apart from `precise_multiply`. The divide's overflow limit is a named constant. Kept variants have their original names back, with a shorter reason.
  - `precise_pair_divide` now corrects its remainder quotient with `precise_divide`, as raw colour's local copy did, which it replaces. Of 2,611 outputs only Quattro monochrome intermediates changed (shading, raw colour, sector colour, noise: up to 4 samples by 1 ulp; reconstruction residual: up to 27 samples by up to 4 ulp, 2.4e-7); no final output changed.
  - Purple fringe multiplies pairs with `precise_pair_multiply`. It drops two low-part error terms, so it is byte-identical by measurement (dp1 Quattro's purple fringe output in six modes), not by construction.
  - **Kept local:** purple fringe's pair divide takes a pair divisor, a different operation; its `rounded` and chromatic ratio's `narrow` are one-line names for `fma(1, a.x, a.y)`, which about 25 sites write inline, so a shared name would save no lines. `transform`, a 3×3 row transform, has five copies with the same arithmetic (four finish shaders and dehaze); sharing three lines would need a third detection rule or a composed file two of them do not otherwise include.

Variants: 16 after the tick. The shared file now holds 10: `precise_add`, `precise_subtract`, `precise_multiply`, `precise_two_product`, `precise_pair_add`, `precise_pair_scale`, `precise_pair_dot`, `precise_pair_multiply`, `precise_divide` and `precise_pair_divide`; two single-caller variants stay in their shaders. Production lines changed by the branch: +377 −777 (the whole-branch tock +89 −104).

## Inventory

Grouped by operations, not text. `plus` and f32 `add` were `fma(1, a, b)` (8 copies); `minus` `fma(-1, b, a)` (3); `times`, `mul` and f32 `product` `fma(a, b, 0)` (8). The pair `product` (22) was one variant in three spellings. Pair `add`, `add_pair` and blue pattern's `wide_add` (22) were the same fma steps in five spellings; Classic's fixed-point `add` used plain operators and summed the low parts in another order. Pair-by-value `multiply`, `multiply_pair` and `wide_mul` (19) were one variant. Pair-by-pair multiplies: chromatic ratio's, neighborhood statistics' without the low product, and Classic's plain one. HLP's `multiply_pair` (value by pair, rounded to f32, plain operators) was its own. Divides: guarded (5), unguarded (13), reciprocal (2), and two pair divides. `color_field_solver.wgsl`'s `product` is a different operation and stays.

Not shared: see the whole-branch tock above for purple fringe's pair divide, the pair-to-f32 names and `transform`; also the Kahan `compensated_add` variants and per-shader pixel loaders, which read each shader's own bindings.

## How it was checked

A throwaway ignored test (not committed) rendered every inspection output and table the selected recipe offers, four outputs per render, and printed a SHA-256 of each read-back buffer; a compare mode read a stored base buffer and reported changed values, largest absolute and relative difference and largest ulp distance. Originals: dp0, dp1, dp2, dp3, dp3 ISO 800, sd Quattro and sd Quattro H, Merrill Medium, Hazy Coast, SD9, SD10, SD14, SD15, DP1, DP1s and DP2; modes colour, monochrome, Fast, Fast monochrome, Draft, local contrast 0.5 and a native regional preview where available. The tick was byte-identical on all 2,611 hashes.

## Checks

On the final branch, rebased on main `8de377a6`:

- Byte-identical to main on all 2,611 outputs above, on this Mac.
- Naga parse and dispatch-size tests, `every_kernel_pipeline_builds`, the ignored GPU tests under `nodes::`, `gpu::pipeline_tests` and `render::recipes::quattro` (`QUATTRO_X3F` the dp2; 260 passed, and 5 stopped at an input this run did not supply: a Tiger, a Merrill and an interchangeable Quattro original), workspace unit tests, native and browser Clippy and fmt pass.
- An independent review found no wrong grouping or binding. Its findings applied: single-caller kept variants moved back into their shaders, two stale comments corrected. It asked for a speed check on the guarded divide, which 15 shaders now use.
- `coordinate.py compare --memory` against main on the M1 Pro MacBook, default workflows: everything within noise (warm edit 16.7 → 16.6 ms, initial selection 158.5 → 152.1 ms and 1071.6 → 1079.1 ms, cached switch 33.3 → 33.3 ms, peak memory 844.6 → 844.2 and 1593.3 → 1587.6 MiB).
- GPU time, `profile_pipeline --profile gpu` on the M1 Pro: dp2 colour 316.4 → 319.3 ms, dp2 monochrome 280.1 → 282.4 ms and dp3 ISO 800 colour 386.7 → 391.7 ms (medians of 6 in two alternating rounds). The sd Quattro H's blue-pattern pass, which moved from the reciprocal divide to the guarded one, looked slower in sequential rounds while the host drifted from 64 to over 100 ms for both builds; 8 interleaved runs per build gave 96.7 → 90.4 ms for that pass and 501 → 489 ms in total, so no regression is measurable.

After the whole-branch tock (`a83dcd90`, on main `8de377a6`):

- Against main on the same 2,611 outputs: identical except the Quattro monochrome intermediates listed for the pair divide; the last commit is byte-identical to the one before it.
- Naga parse tests, `every_kernel_pipeline_builds` and the ignored GPU tests under `nodes::`, `gpu::pipeline_tests`, `gpu::kernels` and `render::recipes`, with Merrill, Tiger, Classic and Quattro originals supplied: 596 pass. Three needed other originals than the first run gave: the interchangeable-Quattro test passes with the sd Quattro and the Classic calibration test with any Classic but SD9 (which lacks `ColorDQCamRGB`). The Classic small-preview test, which reads every Classic in the fixture folder, fails on DP2 (dpreview) at its root-detail grid assertion on main too; it passes on the other six Classics.
- Workspace unit tests, native and browser Clippy, fmt and the docs index pass. An independent review of the tock commits found no wrong operand order; its findings (one missed `precise_pair_dot` site, a prefixed constant name, two comments) are applied.
- `coordinate.py compare --memory` against main on the M1 Pro MacBook at `28bd4887`, default workflows: within noise (warm edit 16.7 → 16.7 ms, initial selection 158.5 → 158.5 and 1071.6 → 1078.4 ms, cached switch 33.3 → 33.2 ms, peak memory 844.6 → 848.9 and 1593.3 → 1608.3 MiB).
