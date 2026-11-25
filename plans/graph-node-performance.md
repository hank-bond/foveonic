---
summary: "MacBook measurements track manual Dehaze scratch reduction, sampled highlight donors in Speed and two exact GPU experiments."
---

# Graph node performance

Measure fresh completed processing with the [render-run benchmark](../docs/profiling.md#render-runs-from-any-revision), process footprint separately with the resource recorder, and visible delivery with the native cache workflow. The MacBook baseline is 9015979 on an Apple M1 Pro. Its headless timings are medians of seven warm samples after two warm-ups with profiling Off and the workload monitor enabled. Recipes use Sunlight and Standard. Compare processing policy and image resolution independently.

## Manual Dehaze

The [Dehaze node](../crates/foveonic/src/nodes/finish/dehaze.rs) now builds the three brightness histograms directly in manual mode. It shares sample quantization and percentile calculation with Auto. On the blue parking sign at Amount 35, full Quality fell from 591 to 193 ms and Draft Quality from 129 to 105 ms. Full Speed measured 231 ms in both runs. All four results, including Draft Speed, matched the original floating-point buffers exactly.

The two-render resource run requested 229 MiB less GPU storage per full Quality render. Physical footprint after the first render was 766 versus 521 MiB. After the second render both measured about 520 MiB. The lifetime peak rounded to 1.3 GiB for both. The benchmark's 100 ms sampler reported 1.25 versus 1.63 GiB at full Quality. The smaller allocation is reproducible. A general process peak reduction is unproven.

## Speed highlight donors

For Merrill Classic highlight restoration, bound the scene samples considered for the 256-bin donor table to 1,048,576 by increasing the sampling step by powers of two on large working grids. Keep the clipping evidence and correction at the requested resolution. The [processing quality criteria](../docs/specs/processing-quality.md) require visual review. The owner prefers Speed to look about 95–99% similar to Quality and permits larger numerical differences where they have little visible effect.

| Native full Speed, ms | Baseline | Sampled donors |
| --- | ---: | ---: |
| Blue parking sign | 177 | 168 |
| Low-light speaker and desk | 190 | 167 |
| Hazy coast | 209 | 171 |
| Sunlit metal latch | 264 | 174 |
| Sunlit red flower | 286 | 170 |

The coast, latch and flower medians moved outside their original sample ranges. The Quality floats matched exactly on all five. The combined review build reproduced the isolated experiment's pixels in all ten full-resolution cases.

Compare the visible crop in SDR sRGB after converting image primaries and applying the sRGB transfer function. Across the five native renders at least 99.986% of visible pixels matched the old Speed render exactly at eight bits per channel. The largest channel change was 182 codes in a small metal reflection. On the flower and speaker the largest change was one code. A synthetic periodic donor pattern can change blue substantially, so these five images do not establish a universal similarity bound.

In the native two-photo cache workflow, the latch and flower began fitted at divisor four, then zoomed to 200% in Speed. Across three fresh launches per build, median time to admit the first native patch fell from 764 to 467 ms and both patches from 1,504 to 808 ms. The workload keys matched with a 2 GiB memory budget, disabled disk cache and a 1440 × 1000 point window at 2×. The 100 ms process sampler observed peaks of 2,076–2,087 MiB on the baseline and 1,804–1,967 MiB on the candidate. In a separate run, both final displayed images matched fresh renders. Physical screen presentation was outside the measurement.

## Cleanup verification

The owner visually reviewed the cleaned Mac build with the test photographs and accepted the rendering results. On the sunlit metal latch, the owner could see a difference between Speed and Quality and judged both renderings equally good. The cleaned renderer matched the measured candidate on all 14 MacBook float comparisons. The ten full-resolution policy cases and four manual Dehaze cases recorded no timing change beyond their sample spread. Core tests, highlight and Dehaze GPU tests, and original-file checks passed, including Auto-to-manual freezing and cached and export paths.

On the Windows RTX 3090, seven warm samples per case gave 496 to 126 ms for full Quality manual Dehaze, 158 to 110 ms for Speed on the latch, and 172 to 110 ms for Speed on the flower. The Quality latch control measured 158 ms in both builds. All four cleaned outputs matched the pre-cleanup candidate byte for byte on that adapter. In a separate Speed latch run, peak process commit fell from 2,231 to 1,961 MiB.

On Windows Intel UHD 630, full Quality manual Dehaze fell from 2,350 to 1,667 ms and Draft Quality from 478 to 449 ms. Both outputs matched the baseline hashes. Speed fell from 1,854 to 1,498 ms on the latch and 1,798 to 1,506 ms on the flower. The full Quality latch control rose from 1,741 to 1,793 ms (3%) with identical pixels and allocation traffic. The Speed latch float buffer matched the pre-cleanup candidate exactly. In separate full Quality Dehaze runs the peak working set was about 2,105 MiB in both builds, despite 229 MiB less requested GPU storage. Three other Foveonic GUI processes remained open on this machine throughout, so treat its latency comparisons as exploratory.

## Adaptive Tone at reduced Fit resolutions

The [adaptive recipe](../crates/foveonic/src/render/recipes/linear_edits.rs) builds a second camera RGB input when Speed requests a smaller whole-photo analysis grid. Two experimental renderers used the existing post-Dehaze, pre-tone RGB instead. One reused the working RGB and its brightness guide directly with Speed's existing 256 × 256 estimator. The other used the existing GPU area mean once to produce the selected analysis dimensions, then prepared its guide. The experimental change applied only to reduced working grids. The [recipe preparation path](../crates/foveonic/src/render/recipes/mod.rs) resolves reduced regional requests to whole-photo renders.

Apple M1 Pro fresh-processing medians in milliseconds with profiling off, after two warm-ups. The leaves used its saved Natural recipe. The latch exercised Strong and the coast exercised Natural with manual Dehaze at 35. The leaves had seven timed samples per build and the other photographs had five.

| Photograph and working scale | Current Speed | Reuse RGB and guide | One area reduction | Quality |
|---|---:|---:|---:|---:|
| Glossy leaves and buds, half | 224 | 195 | 195 | 215 |
| Glossy leaves and buds, quarter | 150 | 129 | 125 | 141 |
| Sunlit metal latch, half | 252 | 207 | 210 | 250 |
| Hazy coast, quarter | 148 | 126 | 128 | 148 |

Compare final visible pixels after conversion to 8-bit SDR sRGB. The one-pass reduction kept every channel within one code of existing Speed across the four cases. On the leaves, direct reuse brought Fit within one code of Quality but changed some channels by up to seven codes from existing Speed. To estimate the Fit-to-native appearance change, area-average the active part of the current native Speed render to Fit dimensions, convert both to SDR and average the largest absolute channel difference per pixel. At half resolution this was 1.12 codes for current Speed, 1.14 for one area reduction and 2.80 for direct reuse. These comparisons cover complete buffers. Visible time to deliver the first native patch after Fit still needs a GUI measurement.

An unconditional 2× reduction changed half-resolution leaves by up to five SDR codes from current Speed. At quarter resolution the Strong latch already shared the working guide. Halving it again introduced 39 dispatches and raised the observed median from 132 to 136 ms. A node should be able to request a factor of one.

The implemented recipe uses the existing GPU area mean for the requested reduction relative to working RGB. The mean starts at the valid photo origin and counts the covered pixels in the final cells. The guide radius and structure probes use the actual working sampling divided by the reduction factor. The recipe reuses the application guide when the grids coincide. An original-file replay check verifies that the pooled analysis consumes the exact pre-tone RGB supplied to the response, including upstream white balance and Dehaze. Camera-reconstructed overviews and pooled RGB keep their distinct cache identities.

The bounded implementation measured 197 and 126 ms for half and quarter leaves, 211 ms for the half latch and 129 ms for the quarter coast under the conditions above. The largest channel change from previous Speed was two 8-bit SDR codes across the four comparisons. On the leaves the two reduced Quality controls and the native Speed control retained identical float-buffer hashes. The reduced leaves renders each requested about 71 MiB less cumulative GPU storage.

In three uncontended Speed GUI runs on the M1 Pro, initial two-photo Fit completion fell from a median 778 to 697 ms. After quarter-resolution Fit, accepting the first native patch on the leaves took 1,153 versus 1,167 ms, with overlapping ranges. The later pan test exceeded its 520 ms target in both builds (578 versus 595 ms median). An independent replay of both final candidate Fit captures matched the fresh float buffers and metadata exactly. Running the image comparison even when a later timing assertion fails would preserve both benchmark results in a single report.

On the Intel UHD 630, seven warm samples of the leaves measured 2,402 to 2,239 ms at half Speed and 996 to 835 ms at quarter Speed. Both sample ranges separated. Half Quality measured 2,526 to 2,512 ms with overlapping ranges and an identical SHA-256 digest. Three other GUI processes were present throughout.

All 696 enabled core tests and nine pooling tests passed. Nine self-contained highlight restoration checks passed. Two research comparisons required unavailable external fixtures. Original-file replay passed on two Merrill photographs, the Classic DP1 and the DP2 Quattro. The Merrill cold-patch, pan and whole-photo continuation checks passed. An additional reduced render produced the requested 853 × 1279 portrait view. Formatting, Clippy and documentation checks passed.

## Other experiments and tools

Bypassing overlap calculations inside Merrill reconstruction tiles retained exact output and moved full render time from 411 to 411 ms. Leave the existing projection in place. Computing exact highlight donor prefixes in parallel reduced one diagnostic GPU interval from 15.3 to 0.9 ms on the blue sign. None of the ten full-render medians moved outside sample spread, so keep that experiment separate.

The scheduler inventory merits a targeted CPU trace of a warm multi-photo edit. First foreground admission currently asks for a retained-memory inventory even when it admits the job unconditionally. Check its contribution to visible delivery before changing admission.

Add a display-space crop around the largest pixel change alongside raw float comparisons when evaluating Speed. Let the resource recorder select the graph output already accepted by its Rust probe, and record lifetime high water alongside the 100 ms samples. Verify adapter identity in cross-run comparisons. Windows needs separate process-memory counter support.
