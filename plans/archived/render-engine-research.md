---
summary: "Render benchmarks support shorter scratch lifetimes and show the tradeoffs of split buffers and checkpoint moves."
status: archived
---

# Render engine experiments

We tested ways to reduce GPU memory and latency during opening, repeated renders and edits. The review branch kept three local scratch lifetime changes, a scheduler retry fix and a browser fix. It kept the existing whole-buffer recycler with its 1.5× size limit. The alternative allocator, checkpoint moves, trace recorder, simulator and schedule search were set aside. They added complexity without a consistent benefit across the tested interactions.

## Changes kept for review

### Scratch lifetimes

Release a temporary after the last command that reads it has been submitted on the same queue. That gives the existing recycler a chance to reuse its storage before allocating an output. A spare can also displace one that would have helped a later node.

- [Merrill highlight restoration](../../crates/foveonic/src/nodes/sensor/highlight.rs) releases six buffers after building the donor table. On Metal this lowered the first ordinary Blue parking sign render peak by 52 MiB. The Hazy coast peak stayed flat. Neither recomputing donor assignments nor packing two ranks per word justified changing the shader.
- [Row banding](../../crates/foveonic/src/nodes/sensor/banding.rs) releases residuals after the last batch of means. On the RTX 3090 this saved 48 MiB of fresh requests on Blue parking sign Fast and 184 MiB on Full. Full peak rose by 2 MiB.
- [Wavelet contrast](../../crates/foveonic/src/nodes/finish/wavelet_contrast.rs) releases the first plane before allocating the copyback output. On DP2 Quattro Full, RTX 3090 first and repeat peaks fell from 1430 to 1274 MiB and 1391 to 1171 MiB. Repeat processing stayed near 88 ms.

The Vulkan comparisons alternated six pairs of fresh processes per case with two repeats, Sunlight and Standard. First images matched the original float files byte for byte. Reusing repaired blue for the residual was rejected. On DP2 Full it saved 83 MiB at first peak but added 547 MiB of fresh requests and about 10 ms on repeats.

### Failure recovery

The [scheduler](../../crates/foveonic/src/render/scheduler.rs) must retire submitted work before deciding whether to retry. A failed submission can surface after cancellation or mask an allocation refusal. An obsolete job should never restart or spend a newer job's retry. A still-wanted job keeps one retry alone, with memory recovery when allocation failed. [Fault-injection tests](../../crates/foveonic/src/render/scheduler_test.rs) cover these orderings.

The [monochrome test override](../../crates/foveonic/src/source.rs) used native path splitting even when the environment variable was absent. Skipping that call lets the browser open photos.

## Results after removing the experiments

The changes reduced GPU peaks in specific renders. We found no clear improvement in application latency or peak application memory. The existing recycler remains in use.

On an M1 Pro, Fast and Full first renders of Blue parking sign, DP2 Quattro and sd Quattro H matched main byte for byte. The table compares main (`3b355bf8`) with the retained fixes on `3f385a4f`. Each Full render used Sunlight and Standard. The graph peak counts storage held at once. Fresh requests sum the storage allocated over the render, so that number can rise even as the peak falls.

| First Full render | GPU graph peak MiB | Fresh requests MiB |
|---|---:|---:|
| Blue parking sign | 1235 → 1185 | 2660 → 2792 |
| DP2 Quattro | 1430 → 1274 | 2416 → 2416 |
| sd Quattro H | 1955 → 1955 | 3214 → 3214 |

The application comparison used six trials per build on the M1 Pro, with separate memory trials. All three workflows fell within the comparison's noise thresholds. The eight-photo edit took 4.8 ms longer in this sample.

| Workflow | Median of trial medians, ms | Peak app memory MiB |
|---|---:|---:|
| Initial selection | 155.4 → 156.1 | 837.0 → 847.5 |
| Slider drag, two photos | 150.3 → 148.9 | 981.5 → 982.1 |
| Warm edit, eight photos | 27.6 → 32.4 | 1611.4 → 1620.2 |

An earlier build with the experiments present but disabled also fell within noise on the M1 Pro and RTX 3050. On the RTX 3050 the same workflows measured 221.1 → 224.6, 161.0 → 157.5 and 33.2 → 33.3 ms respectively.

## Experiments set aside

### Buffer placement and replay

The simulator replayed recorded allocations of at least 1 MiB, releases, binding conflicts and GPU queue progress through the same Rust placement logic as the experimental renderer. It varied whole-buffer fit, aligned ranges, packing, spare limits and moves. It held request order and queue progress fixed. Timing, changes to scheduling and driver reserves were outside the model.

- On the M1 Pro creating 128 MiB took 0.037 ms and the first clear took 5.629 ms. On the RTX 3050 the corresponding times were 1.683 and 1.158 ms. A warm subrange offered little clear-time advantage over a warm whole buffer.
- Across 36 recorded renders, accounting for evicted storage still in flight and completed work still charged cut median absolute peak error from 296.50 to 0.53 MiB on Metal and from 235.31 to 0.75 MiB on Vulkan. This checked the recorded policy. Alternative policies can change completion order.
- For whole-buffer fits from exact to unrestricted, fresh allocation volume ranked 36 of 36 measured timing pairs correctly on the RTX 3090 and 35 of 36 on the RTX 3050. A fitted allocation cost model gave the same rankings.
- A replay of the first DP2 white-balance edit on Metal, after opening and four exposure changes, found 17 large requests. Packing reduced creations from 12 to 8 and fresh storage by about 455 MiB while modeled peak rose 16 MiB. Replay could see future binding conflicts.

### Device trials

On RTX 3090 DP2 Fast, one fresh render and two repeats took 276.4 ms with ordinary reuse, 232.8 ms with unrestricted whole buffers and 231.6 ms with splitting. Peak was 783, 946 and 822 MiB respectively. Larger fits explained most of the speedup. Splitting recovered 124 MiB compared with unrestricted whole buffers.

A later live prototype used only information available at each node. It excluded input backings and previous allocations by that node, aligned offsets to device limits and joined gaps only within one backing. Different offsets alone could still cause conflicting shader bindings. The table gives median summed processing times over three trials. Edits alternated four exposure, four white-balance and four hue changes per photo, one completed job at a time. The two-photo run alternated Blue parking sign and DP2.

| Device and workload | Main ms | Split and larger fits ms | With checkpoint moves ms |
|---|---:|---:|---:|
| RTX 3090 Merrill Full, open and two repeats | 412 | 358 | — |
| RTX 3090 DP2 edits | 376 | 349 | 345 |
| RTX 3090 two photos | 883 | 682 | 691 |
| RTX 3050 sd H Fast, open and two repeats | 918 | 766 | — |
| RTX 3050 DP2 edits | 1215 | 1174 | 1170 |
| RTX 3050 two photos | 2372 | 2046 | 2116 |

Unrestricted reuse raised sd H Full peak by 19% on both cards. A 4× limit kept all eleven RTX 3090 sequences within 5% peak growth. Ten got faster, but DP2 chroma slowed from 699 to 734 ms. On the RTX 3050, Merrill Full still grew 8.8% at 4×. A separate continuous-drag experiment with approximate binding conflicts improved Merrill Detail settlement from 82.9 to 64.0 ms on the RTX 3050, while DP2 Chroma worsened from 241 to 320 ms with high variation. The worker timings excluded presentation.

Moving a small, exclusively held checkpoint could release a much larger backing. In the RTX 3050 pair, copying 912 MiB took 14.1 ms and lowered peak by another 233 MiB, yet the full sequence took 70 ms longer than splitting alone. Subsequent reuse mattered. Across 286 ordinary completed renders the cache accounted for all checkpoint readers. Shared mutable locations added no benefit there. Separate verification of the live prototype matched 390 retained output hashes and checked 53 copies byte for byte. Concurrent rendering remained unproven.

### Other results

| Question | Finding |
|---|---|
| Stagger concurrent photos? | Delaying a second DP2 by seven rounds saved 60 MiB but increased group time from 995 to 1040 ms. Wide execution stayed in place. |
| Precompute traversal or storage slots? | Preparing reads, consumers and stage counts took under a microsecond in the measured requests. Static slots and a global fit change did not consistently improve peak and traffic together. |
| Keep sensor data packed to first use? | Fusing extraction removed one dispatch, but DP2 repeat peaks rose 82 and 103 MiB on Vulkan. |
| Retain a fixed checkpoint subset? | On DP2, keeping sensor data and finishing input reduced 809 MiB to 417 MiB. Exposure stayed near 18 ms but white balance rose from 226 to 348 ms. |
| Hand unfinished work to the next edit? | None of 480 scripted shared slider updates qualified. Switching controls sometimes triggered reuse. Existing checkpoints covered ordinary drags. |
| Expand monochrome patches? | A narrow guide border saved roughly 61 MiB in separate work. On Blue parking sign, a fixed expansion reduced small-pan medians but increased p95 from 13.88 to 30.71 ms. |
| Can retries rescue low-memory exports? | At a 2304 MiB injected limit, waiting for in-flight work rescued one export. At 2048 MiB a failed request had no spare or pending bytes left to release. Dropping the working photo helped one recipe and forced costly recomputation in another. |

The low-memory tests used injected allocation ceilings. They did not establish that every workflow fits a 4 GiB device. No new memory policy, runtime calibration or automatic search was adopted.
