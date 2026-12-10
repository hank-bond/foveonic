---
summary: "Measured interactive smoothness, buffer reuse, LUT caching, and neighborhood tiling experiments across Apple M1 Pro and NVIDIA RTX 3050."
status: archived
---

# Smooth editing performance measurements

This plan records the completed optimization slices on `perf/smooth-editing` above `main` (`c6f675c`), together with rejected and neutral trials, to back the concise rules in [`docs/optimization-log.md`](../../docs/optimization-log.md).

## Method and hardware

- **Apple M1 Pro (macOS, Metal, unified memory)**: 16-core GPU, 10-core CPU, measured with interleaved `profile_pipeline` and `profile_editing` runs (3 rounds each, bit-exact float comparison on fresh renders) and `scripts/profiling/smoothness.py` (`--suite all` against `c6f675c`).
- **NVIDIA RTX 3050 6 GB (Linux, Vulkan, discrete memory)**: measured with interleaved `profile_pipeline` and `profile_editing` runs (3 rounds each, bit-exact float comparison on fresh renders) from `a61a842` to `c7366c8`.
- Every kept optimization passed exact float equality (`identical: true, diff: null`) across Merrill Half, Merrill Quarter, and Quattro Quarter renders, plus targeted GPU unit tests.

## Weighted pattern summary

| Priority | Pattern | Where to try it | M1 Pro impact | RTX 3050 impact | Tradeoffs |
| --- | --- | --- | --- | --- | --- |
| 1 (Highest) | Bounded warm idle spare (`192 MiB`) + `Gpu::output_storage` | Any dense full-overwrite compute output or scratch buffer (`>= 1 MiB`) | -10% to -43% edits, 0% → 100% Half exposure reuse | -10% to -34% edits | Up to 192 MiB idle GPU memory, cleared immediately by `drop_spare()`. Every early return must write `0..size`. |
| 2 (High) | Compact 2D shared-memory tiling (`<= 9 KiB`, `16×8`) | 2D multi-tap filters (9–289 taps/pixel) | -15% to -37% Merrill (`ResampleRgb`), -21% Quattro noise (`RgbPrefilterRange`, `UvClassify`, `RawColorChroma`) | -13% to -34% Merrill, -14% Quattro noise | Stay `<= 16 KiB` workgroup storage per entry point, keep `workgroupBarrier()` in uniform control flow, guard affine `i32` increments. |
| 3 (Medium) | GPU LUT upload cache (`upload_shared`, `cached_upload`) | Immutable `Shared<T>` or geometric tables uploaded every edit | Eliminated 256–768 KiB uploads + 4,096 `f64` trig calls per edit | Eliminated host-to-VRAM staging copies per edit | Bounded 12-entry LRU (a few MiB), cleared on `drop_spare()` before draining recycler. |
| 4 (Medium) | Pack unread `vec4` lanes to scalar + early scratch drop | Multi-pass solvers storing one float in a `vec4` slot | 4× less VRAM and diffusion bandwidth in `range_reconstruction` | 4× less VRAM and diffusion bandwidth | Update every consumer and direct-dispatch test to scalar stride. |
| 5 (Workflow) | Active-photo eviction priority + multi-job pipelining + UI `SubmissionPause` | Scheduler and cache pressure under multi-photo or moving views | Eliminates active-slider cache evictions and interactive motion hitches | Same scheduling wins | Idle photos evict sooner under pressure. Motion defers new dispatches until idle. |
| Reject | Per-node command-buffer batching (`BatchScope`) | Do not use on Metal or Vulkan queues | +11% to +19% slower on Half exposure and shadows | +34% to +37% slower on shadows and clarity | Removes CPU bind-group/uniform encoding overlap with GPU execution. |
| Reject | Large workgroup tiles (`> 10 KiB`) or short 1D/5-tap tiling | Do not use on 1D box means or 5-tap separable blurs on Apple Silicon | +271% to +1255% (`tone_equalizer`), +30% Half (`local_contrast`) | Not adopted | Naga zero-initializes workgroup memory at launch. Large tiles crush occupancy and add bank conflicts. |
| Reject | Splitting co-updated `vec2` state planes or micro-branching L1 loops | Do not split interleaved hot pairs or branch-split L1-resident loops | +14% Half clarity (plane split), -0.2% to +4% (branch/sample tweaks) | Not adopted | Extra full-image buffer can exceed system-level cache. |

## End-to-end A/B results

All fresh renders verified bit-exact (`identical: true, diff: null`).

| Case | M1 Pro (`c6f675c` → `c7366c8`) | RTX 3050 (`a61a842` → `c7366c8`) |
| --- | ---: | ---: |
| `merrill-hazy-coast` shadows (Half) | 16.2 → 9.2 ms (-43.5%) | 7.7 → 5.1 ms (-33.8%) |
| `merrill-hazy-coast` exposure (Half) | 17.2 → 9.9 ms (-42.3%) | 8.3 → 6.2 ms (-25.0%) |
| `merrill-hazy-coast` clarity (Half) | 21.3 → 13.4 ms (-36.9%) | 15.5 → 10.5 ms (-32.5%) |
| `merrill-hazy-coast` saturation (Quarter) | 9.9 → 6.6 ms (-32.8%) | 2.5 → 2.0 ms (-19.0%) |
| `merrill-hazy-coast` clarity (Quarter) | 9.7 → 7.1 ms (-26.1%) | 4.0 → 3.4 ms (-12.9%) |
| `dp2-quattro` noise (Quarter) | 49.0 → 38.5 ms (-21.4%) | 29.3 → 25.2 ms (-14.0%) |
| `merrill-hazy-coast` wb (Half) | 33.8 → 27.9 ms (-17.6%) | 19.4 → 16.7 ms (-13.9%) |
| `merrill-hazy-coast` noise (Quarter) | 18.0 → 15.2 ms (-15.6%) | 9.1 → 8.2 ms (-10.2%) |
| `dp2-quattro` exposure (Quarter) | 6.6 → 5.7 ms (-14.2%) | 3.5 → 3.0 ms (-14.1%) |
| `dp2-quattro` clarity (Quarter) | 7.7 → 7.2 ms (-7.2%) | 4.8 → 4.3 ms (-10.3%) |
| Fresh `dp2-quattro` (Quarter) | 128.0 → 118.1 ms (-7.8%) | 97.8 → 93.4 ms (-4.4%) |
| Fresh `merrill-hazy-coast` (Half) | 135.5 → 132.6 ms (-2.2%) | 142.6 → 135.3 ms (-5.1%) |
| Fresh `merrill-hazy-coast` (Quarter) | 73.7 → 73.1 ms (-0.8%) | 82.2 → 74.6 ms (-9.2%) |

## Smoothness suite comparison on M1 Pro

Recorded with `scripts/profiling/smoothness.py record --suite all` comparing `c6f675c` (`main`) against `c7366c8`. Every GUI warm edit (9/9) and headless slider case (16/16) improved.

### GUI warm edits (end-to-end and slowest worker)

| Case | End-to-end med (ms) | Worker med (ms) | Worker p95 (ms) |
| --- | ---: | ---: | ---: |
| `merrill-1p-exposure` | 37.8 → 16.6 (-56.1%) | 17.9 → 4.6 (-74.3%) | 21.2 → 5.4 |
| `merrill-1p-shadows` | 74.5 → 33.2 (-55.4%) | 51.7 → 16.0 (-69.1%) | 114.8 → 44.0 |
| `merrill-1p-clarity` | 88.5 → 33.9 (-61.7%) | 70.7 → 22.8 (-67.8%) | 83.5 → 37.4 |
| `merrill-1p-noise` | 80.7 → 33.4 (-58.6%) | 70.0 → 25.2 (-64.0%) | 79.6 → 35.7 |
| `quattro-1p-exposure` | 43.3 → 16.9 (-61.0%) | 22.7 → 6.4 (-71.8%) | 24.1 → 7.8 |
| `quattro-1p-noise` | 312.3 → 117.1 (-62.5%) | 289.5 → 101.2 (-65.0%) | 315.0 → 107.1 |
| `merrill-4p-exposure` | 53.0 → 31.9 (-39.8%) | 43.6 → 11.9 (-72.7%) | 47.5 → 14.3 |
| `mixed-4p-exposure` | 56.1 → 31.9 (-43.1%) | 47.7 → 12.2 (-74.4%) | 52.4 → 16.7 |
| `mixed-8p-exposure` | 70.2 → 49.8 (-29.1%) | 41.9 → 28.0 (-33.2%) | 57.4 → 30.1 |

### Headless slider matrix

| Case | Off med (ms) | Off p95 (ms) | `<= 8.3 ms` | Reused / storage (MiB) |
| --- | ---: | ---: | ---: | ---: |
| `merrill-1p-draft-exposure` | 3.9 → 2.7 (-31.4%) | 4.2 → 2.8 | 100% | 10.6 / 10.6 |
| `merrill-1p-draft-shadows` | 6.5 → 4.0 (-38.1%) | 7.7 → 4.4 | 100% | 32.1 / 33.0 |
| `merrill-1p-draft-saturation` | 8.2 → 5.5 (-32.8%) | 8.7 → 5.9 | 100% | 32.1 / 32.1 |
| `merrill-1p-draft-clarity` | 8.7 → 5.9 (-33.0%) | 9.5 → 6.7 | 100% | 43.1 / 43.1 |
| `merrill-1p-draft-sharpen` | 7.7 → 4.2 (-45.3%) | 8.4 → 4.4 | 100% | 43.1 / 43.1 |
| `merrill-1p-draft-wb` | 6.7 → 3.5 (-48.1%) | 7.9 → 3.8 | 100% | 32.1 / 32.1 |
| `merrill-1p-draft-noise` | 9.6 → 6.2 (-36.2%) | 10.1 → 6.3 | 100% | 95.8 / 97.0 |
| `merrill-1p-draft-dehaze` | 6.5 → 3.6 (-44.5%) | 7.1 → 3.7 | 100% | 32.1 / 32.1 |
| `quattro-1p-draft-exposure` | 4.8 → 4.0 (-17.0%) | 4.9 → 4.1 | 100% | 14.0 / 14.0 |
| `quattro-1p-draft-shadows` | 5.0 → 4.0 (-20.0%) | 5.4 → 4.2 | 100% | 28.0 / 29.2 |
| `quattro-1p-draft-clarity` | 7.0 → 6.0 (-13.0%) | 7.0 → 6.5 | 100% | 40.4 / 42.1 |
| `quattro-1p-draft-noise` | 41.5 → 30.7 (-25.9%) | 41.9 → 32.0 | 0% | 354.7 / 473.9 |
| `sd14-1p-draft-exposure` | 3.3 → 2.7 (-18.8%) | 3.5 → 3.0 | 100% | 3.3 / 3.3 |
| `merrill-1p-fast-exposure` | 7.2 → 4.4 (-38.5%) | 7.6 → 4.7 | 100% | 42.2 / 42.2 |
| `merrill-4p-draft-exposure` | 17.8 → 13.4 (-24.9%) | 19.1 → 15.0 | 0% | 10.6 / 10.6 |
| `merrill-4p-draft-noise` | 41.6 → 24.1 (-42.0%) | 54.2 → 25.7 | 0% | 97.0 / 97.0 |

## Slice details

### Scheduling and UI smoothness

- **`c6f675c` (merged on `main`)**: Added `SubmissionPause` across pan, zoom, loupe, and browser scroll, debounced scope/aux updates, switched `egui-wgpu` to incremental polls, added `completion::wait` backoff, and introduced 1-deep `Gpu::pace_in_flight`.
- **`6193125`**: Protected active-photo optional checkpoints in `WorkingSet` and `memory.rs` so pressure evicts spare, unprotected optional checkpoints, cold preparation, and least-recent unprotected photos first. Removed `self.admitted.len() > 1` from `Scheduler` tick settling so concurrent multi-job ticks stay pipelined through `pace_in_flight` while settling before delivery.

### Memory and buffer lifecycle

- **`2cde638`**: Kept warm idle spare across renders (`MAX_IDLE_SPARE_BYTES = 128 MiB`), dropped individually oversized buffers before FIFO eviction, and added `Gpu::output_storage` on 30 audited full-overwrite sites to avoid `clear_buffer` submissions. On M1 Pro alone this improved all 16 headless cases by 6.2–29.5% (`merrill-1p-fast-exposure` 7.2 → 5.1 ms, `merrill-4p-draft-noise` 41.6 → 33.1 ms).
- **`ec3ee34`**: Post-Slice-6 profiling caught `merrill-hazy-coast` Half exposure allocating 133.1 MiB with 0% reuse because 133 MiB exceeded the 128 MiB idle cap and triggered cascading high-water evictions. Raising `MAX_IDLE_SPARE_BYTES` to `192 MiB` restored full reuse and cut Half Merrill exposure an additional 21.1–24.9% (12.6 → 9.9 ms).
- **`ee41f4b`**: Packed scalar-only `guide`, `lum_a`, and `lum_b` in `range_reconstruction` from `vec4` (16 bytes/pixel) to scalar (4 bytes/pixel), dropped reduced buffers before allocating luminance and output storage, and switched full-overwrite outputs in `adaptive_tone`, `reconstruction`, and `range_reconstruction` to `output_storage`.

### GPU LUT upload caching

- **`ee41f4b`**: Added a bounded 12-entry LRU `UploadCache` on `Gpu` (shared across `Gpu::executor()`, cleared in `drop_spare()` before draining the recycler). `Gpu::upload_shared` keys `Shared<T>` tables by `Weak` owner pointer to avoid ABA address aliasing. `Gpu::cached_upload` keys small deterministic tables by `(label, [u64; 2])`. Wired into `Tone` (256 KiB), `CodeResponse` (768 KiB), `AdaptiveTone`, and `ResampleRgb` phase weights (16 KiB plus 4,096 `f64` trig calls).

### Shared-memory tiling

- **`ee41f4b` (`ResampleRgb`)**: Changed `resize.wgsl` to `@workgroup_size(16, 8)` with a cooperative `20 × 12` source tile (2.8 KiB) for axis-aligned positive-increment non-direct transforms, preserving exact 4×4 `fma` order and bounding `i32` increments against overflow. Combined with LUT caching, this cut M1 Pro Half shadows 36.8% (14.2 → 9.0 ms), Half clarity 27.9% (18.8 → 13.5 ms), Half exposure 26.2% (17.1 → 12.6 ms), and Quarter saturation 30.3% (8.5 → 5.9 ms).
- **`ec3ee34` (`RgbPrefilterRange`)**: Changed `rgb_prefilter_range.wgsl` to `@workgroup_size(16, 8)` with a cooperative `32 × 24` RGB tile (9 KiB) for `radius <= 8`, cutting `dp2-quattro` Quarter noise 9.9% (47.3 → 42.6 ms).
- **`c7366c8` (`UvClassify` and `RawColorChroma`)**: Changed `uv_repair_classify.wgsl` (`18 × 10` tile, 4.3 KiB), `raw_color_blend_chroma.wgsl` (`22 × 14` tile, 2.4 KiB), and `uv_repair_convert.wgsl` to `@workgroup_size(16, 8)` with `output_storage`, cutting `dp2-quattro` Quarter noise another 10.8% (42.7 → 38.1 ms) and Quarter fresh render 4.2% (122.4 → 117.2 ms).

### Rejected and neutral trials

- **Per-node command-buffer batching (`BatchScope`, up to 16 passes/encoder)**: Tested interleaved on both M1 Pro (vs `2cde638`) and RTX 3050 (vs `2cde638`). Regressed M1 Pro Half exposure (+18.8%, 17.4 → 20.7 ms), Half shadows (+10.5%, 14.5 → 16.0 ms), Quarter clarity (+5.9%), and Quattro noise (+3.6%). Regressed RTX 3050 Half shadows (+37.1%, 6.1 → 8.4 ms), Quarter clarity (+33.7%, 3.5 → 4.7 ms), Quattro noise (+7.2%), and Half WB (+2.6%). Only Quarter Merrill noise improved (-12% to -18%). Discarded on both backends.
- **`tone_equalizer.wgsl` shared-memory box-mean tiling (34 KiB across four workgroup arrays)**: Regressed M1 Pro fresh Half render +271.3% (132.3 → 491.2 ms), Half WB +1254.9% (28.4 → 384.9 ms), and Quarter noise +593.2% (15.8 → 109.5 ms) due to Naga workgroup zero-initialization, reduced occupancy, and bank conflicts. Discarded.
- **`local_contrast.wgsl` 5-tap shared-memory tiling (5 KiB) and `vec2` plane split**: Tiled version won 20.0% at Quarter clarity (7.5 → 6.0 ms) but regressed Half clarity +30.3% (14.1 → 18.3 ms). Untiled plane split (`base`/`detail` at `32 × 4`) won 20.8% on Merrill Quarter clarity and 19.3% on Quattro Quarter clarity, but still regressed Merrill Half clarity +14.0% (14.0 → 15.9 ms) because three 14 MiB planes exceeded the M1 Pro's 24 MiB system-level cache and split vertical updates across two writes. Discarded.
- **`tone_equalizer.wgsl` branch-splitting and `sample.wgsl` 1-tap integer fast path**: Neutral on M1 Pro (`tone_equalizer` WB -0.2%, noise +0.2%, `sample.wgsl` exposure/shadows/saturation 0% to +4%) because L1 cache already absorbed adjacent taps. Discarded.
