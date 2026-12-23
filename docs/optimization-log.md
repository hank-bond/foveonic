---
summary: "Measured graph and shader optimizations, with the signs that another node can use them and the constraints that make them safe."
kind: how-to
---

# Optimization log

Use these patterns when reviewing a node or writing a shader. Keep each entry tied to a measured case. Record timing, memory and image comparisons in the linked study.

## Memory

### Reuse scratch across ordered passes

Look for a full-image allocation inside a loop over blur levels or axes. Identify the last read of each intermediate. Once that read has been submitted on the same queue, the next pass can overwrite the buffer if no graph output or inspector retains it. A pass that reads neighboring pixels needs a stable source for its entire dispatch. Measure held footprint separately from allocation traffic. To attribute a process peak to a node, compare the OS high-water mark at node entry and after GPU completion. [Clarity measurements](../plans/archived/graph-node-performance.md#reusing-clarity-scratch-across-six-blur-levels)

### Pack flags to the bits they use

Look for a per-pixel integer map that holds a few bits in a whole word and is uploaded on every render. Merrill's camera clipping flags held three bits in 32, 64 MB at full size. Four bits per pixel, eight pixels per word, made the map 8 MB, cut its upload from 18 to about 4 ms on an RTX 3050 and from 10 to about 2 ms on an M1 Pro, and the shaders read it no slower. Fresh full-size Merrill renders became about 18 ms faster with identical output. Expanding the camera's recorded runs on the GPU would avoid even that upload, but needs a graph node feeding every reader. Check every shader and size check that reads the map, and give tests that write flags by hand one packing helper.

### Reuse an input after its last graph read

Look for conversions that read and write one pixel at a time. A final graph consumer can take the input if the buffer has no other owner. Check both the remaining graph reads and retained cache or inspection handles. Packed Lab can then write back into the input. Keep a path for shared inputs and compare the original and updated views together. Measure allocation requests, lifetime peak and settled footprint separately. [Packed Lab measurements](../plans/archived/graph-node-performance.md#reuse-the-two-rgb-buffers-along-that-path)

### Let a large temporary retire before allocating the next image

Within a node, release scratch after its last read is queued and before allocating the output. Shadowing a Rust variable can leave its original guard alive. When a step is the last user of private scratch, pass the guard by value. Borrow it when the caller still needs it. Use a [buffer trace](./profiling.md#trace-gpu-buffer-lifetimes) to check later reads, writes and returns. Check peak memory and fresh storage on the first render and repeats. An early release can displace a spare that a later node would have reused. [Scratch lifetime measurements](../plans/archived/render-engine-research.md#scratch-lifetimes)

Measure the boundaries where a node with large scratch is followed by a full-size output. Quattro can let reconstruction finish before residual RGB allocates. Measure the latency cost and scope the wait to render sizes that benefit. Probe process footprint as well as graph ownership to distinguish a live image from GPU backing that is still in flight. [Native Quattro handoff](../plans/archived/graph-node-performance.md#retire-full-native-reconstruction-before-residual-rgb)

### Write the format the next pass needs

Look for a full-image temporary followed by a per-pixel conversion. Quattro's chroma limiter applies the existing YUV-to-RGB conversion directly to the clamped values. Keep the stable neighborhood input, intermediate Float32 rounding, and any outputs that an inspector can request. Measure storage requests separately from process peak. [Chroma limiter measurements](../plans/archived/graph-node-performance.md#convert-the-limited-chroma-directly-to-rgb)

### Give an optional output its own graph dependency

Look for a node that always writes a second image consumed by one processing mode or by the inspector. Make the secondary output a separate graph node and attach its private inputs there. Quattro Universal sharpening can then skip signed detail and its enlarged mask. Measure the first switch to a mode that needs the skipped branch. Also trace the whole render's memory peak, since changing when a buffer is released can move the peak downstream. [Quattro signed-detail measurements](../plans/archived/graph-node-performance.md#request-signed-detail-only-when-a-consumer-uses-it)

### Share a calibration input when the applied gains are all one

Check the decoded coefficients used by the shader. Quattro’s RGB and blue shading nodes can return the same read-only storage when every table entry is exactly one. Check input geometry first, keep each graph output available to inspection, and count shared storage once in the cache. Which images benefit depends on their calibration and selected white balance. [Quattro measurements](../plans/archived/graph-node-performance.md#quattro-reconstruction)

### Store only what the next pass reads

Follow the reads in the consuming shader. In Clarity the vertical blur needs one horizontal mean per neighbor. Its accumulated correction belongs to the center pixel and can stay in that pixel’s state. A single scalar plane therefore serves all six horizontal passes. Check every consumer of the old channels before narrowing the buffer. [Clarity measurements](../plans/archived/graph-node-performance.md#reusing-clarity-scratch-across-six-blur-levels)

The same rule applies to padded `vec4` buffers whose extra lanes are never read. Range reconstruction stored its edge guide and both full-resolution luminance diffusion planes in four-float slots while only reading lane zero. Packing those three buffers to scalar floats cut their VRAM and diffusion bandwidth fourfold and let every pass overwrite its full allocation safely. Where it did not work: splitting Clarity's interleaved `vec2` `(base, detail)` state into two separate scalar buffers won 19–21% on Quarter edits that fit inside the M1 Pro's 24 MiB system-level cache, but regressed Half edits by 14% because the extra buffer exceeded that cache and split vertical updates across two writes. Keep co-updated per-pixel fields interleaved when they stay hot together. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#memory-and-buffer-lifecycle)

### Protect active-photo checkpoints before evicting under memory pressure

When the working set exceeds its memory target, release spare and cached uploads first, then unprotected optional checkpoints, then cold preparation and least-recent unprotected photos. Drop protected active-photo checkpoints only as a last resort. Try this whenever switching sliders on the displayed photo under a tight cache budget triggers a full upstream re-render. Tradeoff: active photographs hold their checkpoints longer while idle photographs evict sooner. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#memory-and-buffer-lifecycle)

### Rewrite the input when the node is its only owner

Look for a node that copies its whole input and then changes a small part of it. `Gpu::own_or_copy` returns the input itself when nothing else holds it and a copy otherwise, so retained images and later readers are unaffected. Check that no pass of the node also reads the original while writing. Merrill camera repair made a 193 MB copy for sparse repairs: without it a quarter render went from 104 to 90 ms and its peak from 840 to 721 MiB. A profile lists the copies still made and why (`profile.copies`). A copy forced by a later reader can often go by reordering. One forced by a checkpoint is a choice to weigh against faster edits. [Measurements](../plans/width-and-host-performance.md#round-three-2026-11-29)

### Size the patch margin for the active filters

Look for a fixed border sized for the longest filter in any recipe. Keep the grid phase and derive the smaller border from the operations that actually run. Quattro native box contrast uses a smaller patch margin when Reference sharpening is off. Compare center and edge patches with their Whole crops, then measure first zoom, warm pans and footprint separately. [Quattro patch margin measurements](../plans/archived/graph-node-performance.md#smaller-margins-for-quattro-box-contrast)

### Choose the allocator's block size by measuring the process, not the card

wgpu suballocates buffers from blocks it reserves from the driver. Since wgpu 28 its Vulkan allocator defaults to 128–256 MiB blocks, which leave gaps that only a buffer of the right size can reuse. Across the core GPU tests on a 6 GB RTX 3050, the test process peaked at 3.7 GB against 3.0 GB on wgpu 25, and eight tests ran out of memory. Blocks growing from 32 to 256 MiB still ran out of memory. Fixed 64 MiB blocks matched wgpu 25's peak but made fresh Merrill renders 6–8% slower. wgpu's smallest blocks (8–64 MiB) peaked at 2.5 GB. Alone, they made two quarter-size Merrill edits 1.5–2 ms slower, because each edit returned freed blocks to the driver and asked for them again. With the buffer pool keeping a warm spare between edits, every edit matched wgpu 25 within 3% (0.3 ms) and renders within 4%, with the peak 0.2 GB lower. Sample the process's own memory: the card's total includes other programs, which moved between runs by more than the differences being measured. Metal was unaffected (+8% peak on an M1 Pro).

## Latency

### Count the cost of creating large GPU buffers

Creating a large buffer costs time beyond the work it holds, mostly for fresh memory pages. A quarter-scale render requested 865 MiB (Merrill) to 1809 MiB (Quattro) of fresh storage, and GPU pass time was under half of its wall time. Trace every storage request with its size and lifetime before optimizing kernels. `Gpu::storage` recycles storage released while a render job runs: a reused buffer is cleared, bound at the requested size and at most half again as large, and active spare stays within the jobs' own high-water mark. A fixed 512 MiB cap on active spare was removed on 2026-12-10: trimming memory to the target bounds spare, and spare is the first thing released ([memory ledger](../plans/archived/one-memory-ledger.md#spare-up-to-the-target-2026-12-10)). Fresh renders became 10–28% faster on an M1 Pro with peak footprint equal or lower. [Round-three measurements](../plans/width-and-host-performance.md#round-three-2026-11-29)

Between consecutive edits, keeping a bounded warm idle pool (`MAX_IDLE_UNIFIED_SPARE_BYTES`, 192 MiB, on unified memory only since 2026-12-10) eliminates repeated VM allocation and page zero-faulting across slider ticks while trimming memory frees whatever of it does not fit the target. Size the idle cap to hold one working set of interactive outputs. At 128 MiB, Half-scale Merrill exposure needed 133 MiB of working buffers, evicted smaller buffers on return, and thrashed to 0% reuse when a slightly larger 44 MiB output missed and evicted the remaining 42 MiB spares under the high-water mark. Raising the cap to 192 MiB fits both Half Merrill (133 MiB) and Half Quattro (173 MiB) and cut Half Merrill exposure by 21–25% on an M1 Pro. Drop individually oversized buffers before FIFO eviction when transitioning to idle so one native buffer does not wipe out smaller warm spares. Tradeoff: on unified memory, up to 192 MiB of resident idle GPU memory until memory pressure trims it. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#memory-and-buffer-lifecycle)

Spare is resident memory, unlike buffers that exist but have not been written. An earlier trial found that keeping spare between renders raised idle footprint by about its full size, and that is the price here: on unified memory up to 192 MiB stays resident after the last render until something trims it, and beside a discrete GPU whatever fits the target. Spare and cached uploads are counted against the memory target when memory is trimmed. Only the bytes over the target are freed, the oldest first and spare before uploads, so the app settles at or under the target and a photo retained close to the target still reuses storage. Freeing all of it whenever the total was over would have ended reuse in that ordinary state. Admission does not count them, since the next render allocates out of them. The process footprint with and without the idle pool has not been measured since it was restored, so compare footprint, not requested bytes, before changing the cap. Letting any larger buffer serve a request left cached images holding buffers several times their size, and capping spare without evicting the oldest first let sizes nobody wanted block useful ones.

### Skip clearing recycled buffers when the first pass overwrites every byte

`Gpu::storage` submits a `clear_buffer` command buffer whenever it recycles spare storage so callers see zeroed memory. `Gpu::output_storage` skips that clear when the first pass unconditionally writes every byte of `0..size` before any read. Try it on every dense full-frame compute output and scratch plane. Do not use it on sparse, masked, histogram, or partial-lane outputs without first packing unread lanes away. Always audit every early return and border path, and verify with a GPU test that pre-seeds the spare pool with non-zero bytes and checks bit-for-bit equality against a fresh run. Combined with the warm idle pool, converting 30+ full-overwrite sites cut warm interactive edits 10–30% on an M1 Pro and 10–34% on an RTX 3050. Tradeoff: none at runtime, but an unverified early-return path would leak stale pixels. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#memory-and-buffer-lifecycle)

### Batch independent repairs

Look for a loop that submits one sparse repair region at a time. Compare each region's write bounds with the samples read by its neighbors, including the donor patch halo. Group independent regions in one dispatch and keep dependent regions in their original order. Quattro went from 60 dispatches to one on a native DP2. Compare the repaired plane and the final pixels against serial repair. [Quattro cluster measurements](../plans/archived/graph-node-performance.md#batch-independent-blue-defect-clusters)

### Shorten filter support in Speed mode

A wide neighborhood can dominate native rendering even after its loads are tiled. Below capture ISO 800, Quattro Speed reduces the blue filter from 121 to 49 taps while retaining the same color weights and blend. Put the effective radius in the cache identity and keep small working grids on their existing support. Compare SDR display crops as well as float deltas. Measure high-ISO grain and process peak separately, since faster submissions can change when other buffers retire. [Speed blue-filter measurements](../plans/archived/graph-node-performance.md#shorten-the-speed-blue-filter-window)

Quattro's coarse RGB pass also caps its radius after computing the working grid. At native resolution it samples a checkerboard of offsets within that window, keeping the center and reach. Estimated ISO 400 and the long-exposure path keep their original support. Check repeating fine texture and grain in the areas of greatest difference, compare against Quality on the same grid, and verify that the Speed patch agrees with its whole-image continuation. [Sparse Speed chroma measurements](../plans/archived/graph-node-performance.md#sample-alternating-taps-in-the-speed-chroma-filter)

### Share the halo around a neighborhood filter

When a 2D multi-tap kernel reads overlapping neighborhoods (roughly 9 to 289 taps per pixel) and its cooperative tile fits comfortably in workgroup memory (`<= 9 KiB` at `@workgroup_size(16, 8)`), load the shared source tile once per workgroup and preserve the exact tap accumulation order. Measured wins with bit-exact output: Quattro's 16 × 16 bilateral tile halved shared-tile loads ([Quattro measurements](../plans/archived/graph-node-performance.md#quattro-reconstruction)), `ResampleRgb` with a `20 × 12` tile (2.8 KiB, 16 taps) cut Merrill edits 15–37% on an M1 Pro and 13–34% on an RTX 3050, `RgbPrefilterRange` with a `32 × 24` tile (9 KiB, `radius <= 8`) cut Quattro noise 10%, and `UvClassify` (`18 × 10`, 4.3 KiB) plus `RawColorChroma` (`22 × 14`, 2.4 KiB) cut Quattro noise another 11%.

Where it did not work: short 1D separable blurs and large multi-array workgroup tiles on Apple Silicon. Tiling `tone_equalizer` box filters with 34 KiB of module workgroup arrays regressed M1 Pro edits by 271–1255% because Naga zero-initializes workgroup memory at launch and large tiles crush occupancy and amplify bank conflicts. Tiling 5-tap `local_contrast` blurs (5 KiB tile) won 20% at Quarter but regressed Half clarity by 30%. Hardware L1 cache already absorbs short 1D and 5-tap stencils. Tradeoffs: stay under WebGPU's 16 KiB per-entry-point workgroup storage limit, keep `workgroupBarrier()` in strictly uniform control flow before any out-of-bounds return, guard affine increments against signed 32-bit wraparound, and test both partial workgroups and untiled fallback paths. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#shared-memory-tiling)

### Pipeline multi-job ticks and pause submissions during UI motion

Keep multi-job scheduler ticks pipelined through 1-deep `Gpu::pace_in_flight` instead of draining the whole queue whenever `admitted.len() > 1`, and settle only before a finished job delivers or retires. Pair this with `SubmissionPause` around active viewport pan, zoom, loupe, and browser scroll so interactive UI frames never contend with background compute dispatches. Tradeoff: active UI motion defers new compute submissions until the motion settles while already-submitted work finishes cleanly. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#scheduling-and-ui-smoothness)

### Bound queued GPU time, not the number of submissions

Look for a rule that limits how many submissions may wait on the GPU. One submission took anywhere from 0.025 ms to 31 ms in the drag exploration (2026-12-02), so no count keeps a heavy drag's frames on time without starving light ones, and batching one submission per tick deepened GPU-bound hitches. Viewport work now waits until its predicted queued GPU time fits 8 ms, with costs learned per kernel. On eight speckle photos on an M1 Pro, the per-photo gap between updates fell from 257 ms to about 78 ms (one host at 60 Hz, few trials, measured before a later presentation fix). The [admission rule](./specs/render-scheduling.md) states the policy. Before wgpu 30, a lock in surface acquisition throttled the GPU by accident, so removing host overhead exposed contention that only a time bound controls.

### Keep each GPU dispatch short on slow hardware

Windows resets the GPU when one unit of work runs past two seconds. On an Intel UHD 630 a full-resolution Merrill dispatch did, and zooming lost the device (live kernel event 141) in every packaged run of a 0.9.0 draft. Running the reconstruction filter 1,024 rows per dispatch fixed it (`BAND_ROWS` in `nodes/color/reconstruction.rs`). Look for single dispatches over a whole native frame and split them by rows when they approach that limit on the slowest supported GPU.

### Stop a filter at the last band that affects the result

Inspect the final mix at neutral control values. With Merrill Coarse Amount at one, its broad blur cancels and both map inputs can read the Fine boundary. Derive the loop length from the effective controls and use it for dispatch accounting too. Exercise the inspector and non-neutral fallback. Algebraic cancellation can change floating-point rounding. [Merrill Detail measurements](../plans/archived/graph-node-performance.md#skipping-the-broad-blur-at-neutral-coarse-amount)

### Build startup pipelines on every core

The app builds all of its compute pipelines before it is ready. One at a time, that took 6.7–6.9 s on Windows, where DXC compiles inside the process and no driver cache keeps the result. Built in parallel under one error scope, it took 1.0–1.1 s; Metal and warm Vulkan went from about 0.3 s to 0.05 s. wgpu 25 shares a device's error scopes between threads, which makes one scope enough; a test pins that, because later wgpu versions make scopes per thread. [Measurements](../plans/coherence-cleanup.md)

### Keep compiled shaders between launches

Pipelines that compile on every launch are cache misses. Check where each platform caches compiled shaders and whether a launch can reach that cache. With a new home per test launch, the NVIDIA Linux driver compiled every pipeline again: 1.1 s per launch on an RTX 3050, against 0.05 s with its cache kept. wgpu's DX12 backend runs DXC in the process and keeps the results only in memory. A disk cache cut a Windows launch from 3.3–3.55 s to 0.26 s on a UHD 630 host, but it needed a patch to the vendored wgpu-hal that every wgpu upgrade would carry, and the owner declined it. [Measurements](../plans/archived/shader-caches.md#measurements)

## Width

A GPU needs several times its lane count in flight: about 2,048 lanes on an M1 Pro and 10,496 on an RTX 3090. Count the threads a dispatch launches at a typical size and the serial loop each one runs. A few thousand threads, each looping thousands of times, leaves most of the GPU idle.

### Give each item a workgroup, not a thread

Look for one thread per candidate, region or line that loops over a large shared set. Score each item with a whole workgroup: lanes take fixed strides of the set, then a fixed-order tree combines them. Adaptive Tone went from one thread per tone candidate (29 or 96 threads) to 256 lanes per candidate, and warm Exposure edits fell 39–51%. A 64-lane version with an ordered lane-0 sum was exact on Metal, but filled at most a fifth of the RTX 3090. Size the workgroup for the widest target GPU. [Adaptive Tone measurements](../plans/width-and-host-performance.md#done)

### Replace running state with its closed form

A per-line loop often carries state that looks serial but is not. Check each loop variable: a value read from the input, an integer counter or a wrapping integer accumulator can be computed directly for any position. Classic fixed-point correction ran one thread per row because of a segment index and a wrapping i32 gain increment. The gain at a column is the segment's start value plus the column's offset times the increment, bit for bit. The segment boundaries were the same for every row, so one tiny pass computes them once. One thread per pixel made Classic renders 3–9% faster, with identical output. [Classic measurements](../plans/width-and-host-performance.md#done)

### Search for neighbours instead of sweeping the line

A line sweep that fills gaps between marked samples can run per pixel when gaps are short. Each unmarked pixel searches outward for its nearest anchors and applies the same arithmetic. Check how long the runs can be: Quattro's directional highlight runs are the rims of clipped areas, so searches stay short. Independent directions can share one dispatch.

### Lay out read-only tables in the order lanes read them

When adjacent lanes index a table with a large stride, upload the same values transposed. The row-banding residual pass read a column-major basis while its lanes walked along rows. Reordering on the host left the arithmetic unchanged and cut about 10 ms from native Merrill renders. Keep any host computation that depends on the original order, such as a Gram matrix sum, on the original layout. [Banding measurements](../plans/width-and-host-performance.md#done)

### Leave serial row recurrences reading device memory on Apple GPUs

Rejected trial. Classic log reconstruction runs one lane per row, so neighbouring lanes read addresses a row apart. Staging 16 columns of every row through workgroup memory made those reads adjacent but put two barriers between every 16 steps of each recurrence. Classic renders became 18–31% slower on the M1 Pro. A long serial chain is limited by its own latency, and a barrier adds to every link. Measure before assuming uncoalesced reads are the cost.

### Keep submitting each dispatch as it is recorded on Apple and discrete GPUs

Rejected trials. The engine submits one command buffer per dispatch, about 150 per quarter-resolution render, and its tick waits can exceed the GPU pass timestamps, which suggested idle time between submissions. Holding a tick's command buffers, recording a whole tick into one shared encoder, or batching up to 16 foreground passes per node into one command buffer (`BatchScope`) left output identical but regressed both backends: quarter renders slowed 2–11% and Half Merrill exposure and shadows slowed 11–19% on an M1 Pro, while Half shadows and Quarter clarity slowed 34–37% on an RTX 3050 under Vulkan. Only high-dispatch Quarter Merrill noise improved (12–18%). Deferring submission stops the GPU from starting while the host builds bind groups and uniforms for later passes, and pass timestamps on Apple GPUs undercount busy GPU time. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#rejected-and-neutral-trials)

### Keep branch-splitting and minor workgroup reshaping out of L1-bound passes

Rejected trials. On M1 Pro, hoisting uniform branches and splitting inner tap loops into three contiguous ranges in `tone_equalizer` changed WB and noise by -0.2% to +0.2%, and adding a 1-tap integer fast path in `sample.wgsl` changed display-texture edits by 0% to +4%. Metal's L1 cache already held the adjacent taps, so extra shader branches added complexity without measurable speed. Profile before specializing L1-resident loops. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#rejected-and-neutral-trials)

### Keep small read-only tables in device memory on Apple GPUs

Rejected trial. Loading a 2,048-entry weight table into workgroup memory once per group made both Merrill bilaterals 4–6% slower on the M1 Pro. Cached device reads were already fast, and the per-group load and lower occupancy cost more. Measure on the target GPU before moving a lookup table.

## Host

### Split a serial recurrence at its narrow dependency

A long serial loop may depend on earlier work through only a few values. X3F plane reconstruction prefix-sums every row, and each row starts from the first decoded pair of the previous row with the same parity, so one thread walked about 20 million samples of a Quattro top plane. Those starting pairs need one addition each per row. Find them in one short serial pass, then sum the rows in parallel. The integers are unchanged and fresh decodes became 8–13% faster. Start the parallel phase from the caller, never from inside a pool task: a worker waiting inside the pool can take a paused lower-tier job and never resume.

### Upload narrow samples and widen them on the GPU

Look for a host loop that converts samples to a wider type before upload. Upload the original codes and widen them in a small kernel that writes the destination layout. Merrill's 16-bit sensor codes were converted to Float32 on one thread, writing twice the bytes. Uploading the codes cut a quarter-resolution render from 137 to 123 ms, and halves the bytes crossing PCIe on a discrete GPU. [Upload measurements](../plans/width-and-host-performance.md#done)

### Never map an upload buffer while the display presents

wgpu zeroes any buffer it maps before handing it out, and it does so while holding the device lock that every present takes exclusively. With `MAPPABLE_PRIMARY_BUFFERS` the host wrote uploads straight into the buffer the GPU reads, which made quarter renders about 8% faster on an M1 Pro, but the 88 MB zero-fill of each Merrill sensor ran inside that lock. On a 16 GB Mac swapping under a 6 GB cache, the zero-fill waited on page-ins for seconds while speculative work prepared photos, and the window stopped drawing: the owner saw a 50 s beachball. Uploads now go through `Queue::write_buffer_with`: the host writes unzeroed staging memory outside every wgpu lock, and the GPU copies it before the next submission. An earlier trial measured this 8–13 ms slower per sensor upload on the M1 Pro and no faster on an RTX 3090, and on unified memory each upload briefly holds its bytes twice, staging and buffer, until the copy retires. That is the price of a display that keeps presenting. `sensor_uploads_leave_the_device_free_for_a_present` holds the rule.

### Size the allocator's upload block to hold the sensor

wgpu's DX12 allocator places buffers in blocks and gives anything larger than a block a heap of its own. Host-visible memory, which uploads pass through, uses 64 MiB blocks by default, so an 88 MB Merrill sensor upload created and destroyed a heap on every fresh render. A 128 MiB block made fresh Merrill renders 8–10 ms faster on an RTX 3090 (15–25% at quarter size) and 2–5% faster on a Radeon integrated GPU, for 64 MiB more held at idle. Edits, Intel integrated graphics and cameras with smaller uploads did not change. The allocator caps blocks at 256 MiB, so a larger hint only raises the host block, and 256 MiB there gained nothing more. Blocks smaller than the image buffers were 9–22 ms slower on the 3090 and held about 300 MiB less. Keep this to DX12. On Vulkan the same wgpu hint also sets the first pool for small buffers, and the default already gives large buffers their own memory, so larger blocks held 100–370 MiB more for 1–8% faster quarter renders on an RTX 3050 and an Intel UHD 630. Check each backend's allocator before reusing a memory hint, because wgpu maps one setting onto different allocators. [Block measurements](../plans/width-and-host-performance.md#host-work-before-the-first-gpu-call-2026-11-30)

### Sample a smooth curve and interpolate

An exact evaluation at every table entry can be the main cost of preparing a smooth curve, and its cost can grow with the input. Evaluate exactly at regular knots and interpolate with cubic Hermite segments. Keep the exact evaluation as a test oracle and pin the largest table difference in a named tolerance. Quattro's tone curve evaluated a de Casteljau Bézier at every quarter code; its cost grew with the square of the domain, which doubles per stop of negative exposure. Every eighth position with cubic interpolation stays within 6 codes of 65,535, and Quattro edits at −1.75 EV became 37–65% faster. Linear interpolation at the same spacing was off by 19 codes. [Curve measurements](../plans/width-and-host-performance.md#done)

### Cache immutable lookup tables on the GPU across edits

Look for immutable `Shared<T>` tables or deterministic geometric tables that stay identical across slider ticks yet call `gpu.upload` on every edit. `Gpu::upload_shared` caches GPU buffers in a bounded 12-entry LRU keyed by a `Weak` pointer to the CPU `Shared<T>` allocation, preventing address-reuse aliasing while dropping stale GPU buffers once their CPU owners leave. `Gpu::cached_upload` keys small deterministic tables by `(label, [u64; 2])` and skips both CPU table construction and GPU upload on a hit. Wiring this into `Tone` (256 KiB per edit), `CodeResponse` (768 KiB), `AdaptiveTone`, and `ResampleRgb` phase weights (16 KiB plus 4,096 `f64` trig calls) eliminated per-edit table upload traffic across Merrill and Quattro edits. Tradeoff: holds a few MiB of read-only LUT buffers until memory is trimmed, which frees them after spare, the oldest first. [Smooth-editing measurements](../plans/archived/smooth-editing-performance.md#gpu-lut-upload-caching)

### Build input-free tables once

Look for table builders that take no arguments, or only a few fixed ones, called while preparing every edit. Build them once in a static. Quattro's noise preparation ran about 30,000 `powf` calls per edit for tables that never change.

### Build what depends only on the photo once per photo

Sample the host during repeated edits and look for preparation whose inputs are only the photo's metadata. Keep it in the engine's preparation cache, which holds any prepared type by metadata identity and a key. Hold the preparation's tables as shared tables, so they are fingerprinted once and a node key clones a pointer. Quattro rebuilt highlight calibration and both cluster lists on every edit and fingerprinted the cluster tables each time a key was asked for. Building them once took a Quattro Exposure edit from 14.9 to 8.5 ms on an M1 Pro and from 16.8 to 10.3 ms on an RTX 3090. The same cache holds tables that also depend on settings, such as tone responses, and each photograph keeps its two most recently used of each type. The exposure-0 Adaptive basis is kept for the photograph. A Quattro edit then reuses that basis, and both tables when the edit changes neither exposure nor tone, which took another 0.5–1.5 ms off Quattro edits. Classic rebuilt its calibration, log-reconstruction tables, photographic response (up to three times) and Adaptive basis on every edit. Keeping them in the same store took Classic Exposure edits from 7.8–9.1 to 4.5–5.0 ms on an M1 Pro, with identical output. Quattro's column gain, phase gain, sparse phase correction, crop kernel and sampled Adaptive basis followed and took Quattro Exposure edits from 4.6–6.0 to 3.4–4.9 ms on an RTX 3050 under Linux. Merrill's calibration went in per white balance too. Its 188 KB spatial-gain grid became a shared table, so three node keys stopped copying it, and a Merrill Exposure edit went from 5.6 to 3.2 ms on the same card. On the RTX 3090 identical builds varied by up to 74% between runs, so that host could not show the change. [Host preparation measurements](../plans/width-and-host-performance.md#host-work-before-the-first-gpu-call-2026-11-30)

### Give integer keys a cheap hash

The default hasher resists crafted keys, which pixel indexes from a camera's own tables do not need. Merrill repair ordering looks up nine neighbors for every repair record. One multiplication as the hash, with the map sized up front, made fresh quarter renders 3–8 ms faster on an M1 Pro and 3 ms faster on an RTX 3090. A table over every pixel was as fast on macOS but 3 ms slower on Windows, which pays to zero 59 MB for each render.

### Mark a grid once before testing every position against a list

A loop that tests each position against every member of a list costs positions times members. Mark what the members exclude in a grid, then read the grid. Luma cluster preparation tested up to 255 bad points at each of up to 10,000 candidate centers per cluster. The candidates and their order are unchanged.

### Run independent positions in vector lanes

When a host loop evaluates the same arithmetic at many independent positions, process a fixed number of positions together in arrays, with each lane doing the same operations in the same order. The compiler vectorizes the lanes and the output stays bit-identical. Default x86-64 builds have no fused multiply-add instruction, so `mul_add` lanes may not speed up there.

### Poll with a sleep, not a timed wait, on Windows

A short timed wait (`recv_timeout`, `Condvar::wait_timeout`, `park_timeout`) on Windows rounds up to whole milliseconds and then to the system timer tick, 15.6 ms by default. `std::thread::sleep` uses a high-resolution timer. The GPU completion loop waited 100 µs on a channel between polls, which cost a whole tick per graph tick on Windows (16 ms measured against 0.5 ms for a sleep). Windows render and edit times clustered at multiples of 16 ms, and medians jumped between unrelated commits. Where a timeout only paces a poll, sleep and then check. Where a timeout is a fallback behind a notification, it is harmless. A paused pool worker polling for new pool jobs, which never notify, had the same problem: it picked up a viewport job after 16 ms instead of 1 ms. Spinning instead of sleeping between completion polls gained only 0.2–3 ms per render on the RTX 3090, so the sleep stays.

### Compile shaders without the injected loop countdown

wgpu adds a countdown to every shader loop so that none can run forever. Kernels built from long tap loops pay for it on every iteration. Compiling with `force_loop_bounding: false` made renders 2–13% faster on an M1 Pro and on an RTX 3090, with bounds checks left on. Removing bounds checks as well gained nothing more. The backend compiler then optimizes loops differently, so output changes at rounding level (up to 1e-3 of peak on DX12). A loop that could run forever becomes undefined behaviour, so every new loop must end for any buffer contents: move a counter toward a fixed limit, and clamp any bound that comes from a file.

### Do not wait where queue order already protects the result

A completion wait is needed before the host reads a result or releases memory the work uses. It is not needed before handing a texture to a drawer on the same ordered queue. Delivery waited for the whole shared queue after each display texture pass. Removing that wait, and sizing the reply channels so a tick that finishes eight photographs does not block until the next UI frame, took an 8-photo warm edit from 104 to 77 ms.

## Correctness

### Keep signed remainders out of shaders

Integer `%` of a negative value is defined in WGSL, but naga 25 translates it to a SPIR-V instruction that Vulkan leaves undefined for negative operands. An RTX 3050 returned the unsigned remainder, so mirrored edge reads in multiscale noise, row guard and directional banding fetched the wrong pixels on Linux. Their outputs moved by up to 46% of peak while Metal and DX12 were right. Fold the sign away before taking the remainder, as every mirror does now, and keep the check that fails on any signed `%` in a compiled shader. A later naga lowers signed `%` safely. Compare a new backend's output with the reference equations, not only with its own earlier builds.

### Check whether a long float sum feeds a rounding-sensitive step

Reordering a sum is usually a rounding-level change. It is not when the sum is large enough to lose precision in Float32 and its result is truncated to an integer used everywhere afterwards. Classic flare statistics add about 290,000 samples per channel and truncate the average to a Q14 offset. A tree reduction changed sd9 and sd10 output by up to 0.5% of peak in under 1% of samples. Keep the serial order there.


### Look for selection steps downstream of a rounding change

A rounding-level change upstream can become a visible one where a later step selects samples by threshold or rank. Auto Dehaze picks its haze colour from the samples whose scores fall in the highest bins. A tree sum in Merrill's highlight blue correction table changed renders by about 1e-4 of peak without Dehaze, but by up to 1% of peak over half of a hazy photograph with Auto Dehaze, because slightly different values crossed the selection thresholds. Test rounding-level changes with the automatic estimates enabled, and keep the original order where a selection step follows.

### Keep the order of floating-point operations when changing storage

When a rewrite only moves data, preserve the filter taps, accumulation order and border handling. Compare complete float outputs on each backend against its own baseline. For a separable filter, use a textured two-dimensional fixture with a partial workgroup on both axes. Flat fields and single-row sinusoids can both pass with a broken vertical pass. [Clarity comparison](../plans/archived/graph-node-performance.md#reusing-clarity-scratch-across-six-blur-levels)

### Inspect the largest local differences in Speed

A whole-image similarity percentage can hide isolated defects. Check both the area with the largest average error and a crop centered on the largest pixel difference. Bypassing Quattro's chroma protection changed a few pixels at saturated edges by over 100 SDR codes despite most of the image staying within one code. [Chroma limiter measurements](../plans/archived/graph-node-performance.md#convert-the-limited-chroma-directly-to-rgb)

### Verify the render that produced the measurement

A saved edit can name a disabled control, and a photo recipe omits transient scale, region and processing policy. Use the diagnostic request snapshot for replay. Check the delivered view and scale, and confirm the measured node actually ran. This caught a Fit memory trial that rendered native and a nonzero Clarity setting bypassed by the selected Tone method. [Resource profiling](./profiling.md#resource-overlap)
