---
summary: "Test typed graph ports, spatial reads, output ownership and shader dispatches on real render nodes."
---

# Self-contained nodes

**Next** — Preserve [static checkpoint preferences](#static-checkpoint-preferences) through migration. Track the [loss of edit inputs across comparisons](#editing-after-a-comparison) separately. The [first migration](#first-migration-implementation) landed in `637197b1`. The [Merrill reconstruction migration](#merrill-reconstruction-implementation) landed in `f0405a03`. The [Column and Ratio implementation](#column-and-ratio-implementation) landed in `6232dffb`. The [eight-node implementation](#parallel-migration-implementation) and [scratch ownership cleanup](#cleanup-after-the-parallel-migration) landed in `c4040642`. The [seven-node implementation](#seven-node-implementation) landed in `f9201c85`. The [grid cleanup](#grid-cleanup) and [Quattro contrast and inspection trials](#quattro-contrast-and-inspection-trials) landed in `a75a300e`. The [six Quattro operations](#quattro-contrast-and-inspection-implementation) landed in `4e8ba7b0`. The [Classic and Merrill grid cleanup](#classic-and-merrill-grid-cleanup) landed in `e529a039`. The [Quattro noise, raw color and reconstruction implementation](#quattro-noise-raw-color-and-reconstruction-implementation) landed in `009bcdb5`. The [Quattro cleanup](#quattro-phase-connections-and-channel-noise-cleanup) landed in `c0122627`. [Quattro residual RGB and detail](#quattro-residual-rgb-and-detail) landed in `90780ed9`. [ImageRegion](#regional-image-copies) landed in `d7b6df88`. [The last four estimated output lengths](#exact-lengths-for-the-remaining-outputs) landed in `6ad2de51`. [CodeCrop](#codecrop-and-dispatch-grids) landed in `ab530618`. [Pooling over logical cells](#pooling-over-logical-cells) landed in `5a1965a3`. [Quattro code response](#quattro-code-response) landed in `8467f4b9`. [Brightness and contrast](#brightness-and-contrast) landed in `1e38d663`. [Delivery sizing](#delivery-sizing) landed in `81154cca`. [Local Contrast and Universal sharpening](#spatial-filter-implementation) landed in `6a49eeb0`. [Shared input binding](#input-binding-implementation) landed in `5ff52d74`. The [nine-operation migration](#nine-operation-migration) landed in `01ca4a18` and [automatic profiling](#automatic-profiling) in `b70d9740`. [Classic reconstruction, Quattro repairs and Merrill detail](#classic-reconstruction-quattro-repairs-and-merrill-detail) landed in `bebf33f3`. After [fixed-point color, blue repair and linear edits](#fixed-point-color-blue-repair-and-linear-edits), the [remaining operation migration](#remaining-operation-migration) covers the last 35 variants in the review candidate. The [conformance tock](#node-conformance-implementation) brings the shared mechanisms to the remaining ordinary calls. Review the cross-node findings before changing policy. Defer the [NoiseBase minimum](#admission-after-splitting-the-stitches). Keep [checkpoint policy](#inspection-checkpoints) separate from [memory admission](#merrill-admission-trials). Revisit [how hosts select the photograph](#selecting-the-photograph-after-node-migration) after node migration.

**Progress** — The [three-node D2.4 pilot](#production-pilot) landed in `c18a9eed`. [D2.5 publication](#d25-publication) landed in `3a94930a`. The [typed dispatch pilot](#typed-dispatch-pilot) landed in `76ecc403`. The [three-node implementation](#three-node-implementation) landed in `8ef3abb7`. The [RawColorBlend implementation](#rawcolorblend-implementation) landed in `acd3f59a`. The [Banding implementation](#banding-implementation) landed in `ae68a267`. [Black table sizing](#black-table-sizing) and [cached inputs](#cached-inputs-and-admission) landed in `973868db`. [Exact output layouts](#exact-output-layouts), [typed output IDs](#typed-output-ids), the [Merrill identity pilot](#merrill-identity-pilot) and [peer ports](#peer-ports) landed in `ff3d4292`, `aa00eda4`, `f1c2cbe8` and `0f0e0921` respectively. The [empty repair implementation](#prepared-empty-repairs) landed in `e4c2eb33` and [active writes](#active-writes) in `89b8058a`. Defer estimator selection until after the node migration. See [readiness for parallel migration](#readiness-for-parallel-migration). Revisit [mixed requests](#mixed-output-requests) after node migration unless they block a migration. The [D2.3 helpers](#d23-implementation) landed in `5474f849`. The [Linux render-worker workload](#allocation-coverage) remains open.

**Review goal** — Check whether the same interface makes both simple and multi-pass nodes easier to author while preserving pixels, patch boundaries, partial cache hits and profiling.

Implements [render nodes](../docs/specs/render-nodes.md). Related: the [memory redesign](./render-memory.md), which sizes work from declarations, and the [general raw editor](./general-raw-editor.md) item 3, steps with methods. This plan does not authorize implementation.

The [port pilot](./refactor.md#node-ports-and-grid-inheritance) covers declarations and geometry. The [operation match](../crates/foveonic/src/graph/ports.rs) forwards declarations to registered implementations of [PreparedNode](../crates/foveonic/src/graph/contract.rs).

## First migration tranche

**Tick on `934e2031`.** Use the [migration loop](./refactor.md#migration-loop) on seven operations in four isolated trials. Preserve image bytes, region geometry, named outputs, actual work and reuse across edits. Check inferred buffer sizes against allocations. Record intentional differences separately. Compare the combined result before deciding which shared changes to adopt.

| Operations | Question |
| --- | --- |
| ExtractBlue and PhaseGain | What does an ordinary migration still require outside the node? Can both reuse existing declarations and generated calls? |
| SignedPhotographic and LinearSignedResponse | How can one preparation serve different input contracts? |
| PoolSignal and ReduceLayers | Which distinctions matter when a dispatch grid, logical view and allocated output differ? |
| NoiseBase | Can selective work, projected output keys and packed tile sizes stay local to one node? |

**What changed in the trials.** All four trials changed the same three matches for ports, support rules and execution. Three also touched the operation and contract files. These edits were mechanical. The actual design choices were in the nodes and their callers.

- **Blue extraction and phase gain.** Both manual and generated calls worked. ChannelNoise was calling the entire ExtractBlue implementation to run one dispatch, uploading dimensions it already had. Share the dispatch and let each caller supply its own destination and uniform. Generating only one of those calls left a raw second call to maintain. PhaseGain has one caller and a table of records. Reuse the shader field and offset checks for its two vectors and verify array stride. A plain table binding is enough for that call.
- **Classic response.** Two wrappers around the same preparation preserved an unnecessary dependency on sharpening. Projecting the split key fixed invalidation but still built a second lookup table. Moving detail to the fused input let the linear path take the shared response directly. Migrate SignedLinearDetail with the two planned operations to keep one implementation of the shader call. Changing sharpening from 0.5 to 1.5 retained 1,573,404 CPU bytes across both edits, down from 3,146,552. The three designs matched GPU output and scratch charges on 432 response executions in 241 graphs. A validated SD9 amount of 131072 exposed a difference in fixed-point conversion. Preserve saturation for fused response and checked conversion for standalone detail.
- **Pooling.** Use one prepared pool with a sample kind validated at connection. Supplying a second independent static kind allowed a blue buffer to come back under a typed RGB handle. Keep the logical dispatch grid separate from padded storage. A 9 × 7 unit pool reused the same allocation without a dispatch. With default scaling it still published scale 2. Removing it from the recipe published scale 1, while constructing the operation directly then issued a dispatch. Explicit native scale, padding to 17 × 15 and a 6 × 4 window required 0, 1 and 1 dispatches respectively. Preserve view and scale even when forwarding storage.
- **Merrill reconstruction.** The initial trial kept all four outputs on NoiseBase, with selective work and separate keys for projected and packed results. The [inspection trials](#merrill-inspection-branches) revisit which node owns each output. Texture also produces filtered tiles and must report the same stored grid. At native, three-quarter and half filter scales, standalone results matched joint results and partial hits kept their existing buffers. Delaying native allocation to remove a local helper needed another RGB plane and 34 extra lines. On the 80 × 72 fixture the requested allocation grew by 69,120 bytes. This fixture is below the recycler threshold.

**Registration.** Marking existing variants once removed seven repeated match arms per ordinary node and its manual conversion. The initial 14 marked variants included a projected key and a pair sharing one preparation. A further trial used 15 with standalone detail. Allow a key to depend on the requested output. Reuse parameter visits for keys and retained owners where those coincide. Keep the exceptions local. Pooling still has two operation names for one prepared type. The implementation below revisits this after testing a mismatched input. This trial did not move execution into a different crate or replace all window handling.

**Independent review and follow-up.** The review found a missing storage alias on unit pools in the baseline, the changed SD9 overflow behavior, two owners for blue dispatch, incomplete preparation accounting in the unregistered trial and changed NoiseBase admission. The combined follow-up uses the shared blue dispatch, the original conversion rules and the node's own pooling predicate for both planning and execution. It keeps the existing profiling labels. Using a 9 × 7 RGB input, both PoolSignal and ReduceLayers previously budgeted 756 output bytes and 2,268 temporary bytes cold. After learning from quarter-scale Quattro and Merrill photographs, both still budgeted 756 plus 1 byte for that no-op.

**Comparison protocol.** Compare release builds on Metal against `934e2031` with the same original files, Sunlight, Standard, default reconstruction and family normalization. Replay the 26 [view and region requests](#working-scale-and-view-mapping) and 15 [scale and edit requests](#node-registration-trials). Add a session at quarter scale, native and quarter scale again. On `blue-parking-sign.x3f` request noise edges, noise layers, pattern mask, edges with layers and final. On `dp2-quattro.x3f` request phase gain, blue codes and final. On `dp1.x3f` request final. This adds 24 successful requests. The three blue-code requests were unavailable on every build for this Quattro input. ExtractBlue still ran in the other replays. Separately render Quattro monochrome at the same scales with noise 2 and a 0.2, 0.3, 0.5 mix.

**Matched results.** The combined, registered, revised and final trials matched all 65 successful requests for bytes and geometry, with the same node execution and cache decisions. The final trial also matched all three monochrome renders. ChannelNoise uploaded 192 uniform bytes instead of 208 on each run. The other recorded changes were 11 fewer submissions across the detailed Classic traces. Each signed-response dispatch overwrites all RGB components, so it can skip clearing recycled storage. Both unit pools now reserve zero fresh bytes cold and after learning. A PhaseGain preparation charged 272 bytes, its key 448 and both together 496. The shared map and axes account for the 224 bytes counted once.

**Hold the tile changes for a focused follow-up.** Exact output sizes exposed a bad assumption in admission. The generic cold estimate uses output bytes to predict temporary storage. On an 80 × 72 native seed request with cached inputs, the old graph reserved 405,504 bytes including headroom. Correcting the output size reduced the reservation to 101,376 against an observed 270,808 bytes of additional GPU memory. A fresh input can hide the error. For a different path, learning from global half-scale tiles and then requesting layers changed the forecast from 185,306 to 74,716 against 137,068 observed. These measurements use wall profiling. GPU timestamp profiling changes how much work is in flight. The trials reproduced an underestimate. They did not demonstrate an out-of-memory failure.

**Existing Merrill estimates.** Replayed the unchanged NoiseBase on Metal with `blue-parking-sign.x3f`, Sunlight, Standard, default reconstruction and wall profiling. At native resolution the filter ran at 0.75 on 16 tiles. Held the node inputs in the graph cache, dropped spare storage and cleared learned rates before each measurement. Compare the graph estimate including headroom with the increase in tracked GPU bytes above opening usage. These isolated graph requests exclude delivery and other jobs.

| Request | Cold estimate | Estimate after learning from tiles and seed together | Estimate after the same request | Measured additional peak |
| --- | ---: | ---: | ---: | ---: |
| Edges | 258 MiB | 623 MiB | 830 MiB | 754 MiB |
| Layers | 773 MiB | 705 MiB | 1,099 MiB | 999 MiB |

The learned columns are forecasts after a single observation, compared with separate measured runs. Starting from the original without cached inputs, the cold graph estimate covered both cases (1,215 MiB for peaks of 940 and 1,185 MiB respectively). The projected outputs already have their actual dimensions. Correcting packed tile sizes alone cannot fix the projected-only cold estimates. The edge pass still holds raw, filtered and intermediate RGB buffers. The scheduler also revisits the remaining cost as earlier nodes finish. Test the admission decision separately before drawing conclusions about concurrent work or retries.

See the [Merrill admission trials](#merrill-admission-trials) for the follow-up on these estimates.

**Deferred optimization.** Reusing the raw tile buffer for cross medians after its last read reduced the native seed request’s peak from 270,808 to 218,072 bytes. All 296 readbacks matched. This is local to the filter and can wait until after migration. The peak still exceeded the reservation, and the global path bypasses this work. When revisiting it, repeat the cached-input comparison at native and reduced scales and check tile-only performance on large images.

**Checks and limits.** The final trial passed 843 regular processor tests, 59 focused checks including ignored Metal originals, both sharpening checks and the extra preparation, alias and monochrome probes. The focused sets overlap. The regular run excluded the seven trial harness tests. Texture had no new cold misses in the tested configurations. Changing its requested outputs gave mixed learned results, including a worse existing underestimate when switching from layers to change on padded tiles.

**Short timing screen.** Alternate the baseline and final trial over six rounds. The median CodeGain query from the registration trials took 156.8 and 153.0 ns respectively. On `sunlit-red-flower.x3f` at quarter scale with default reconstruction, a first Dehaze render at 5 took 185.6 and 190.3 ms. The next 13 edits through 18 took 28.2 and 28.4 ms total. These times cover render calls without readback. The 15-request session across three families including readbacks took 5.79 and 5.71 seconds on the baseline and 5.47 and 5.58 on the trial in alternating pairs. Check the small first-render difference again during tock.

### First migration implementation

The tock covers ExtractBlue, PhaseGain, SignedPhotographic, LinearSignedResponse, SignedLinearDetail, PoolSignal and ReduceLayers. NoiseBase and Texture stayed unchanged. Sixteen variants now use [one registration](../crates/foveonic/src/graph/operation.rs). Their shared matches still include the unmigrated variants. PhaseGain reuses the shader record checks for resize axes. Generated calls expose the same workgroup dimensions to validation and dispatch.

Independent review caught an invalid combination at the pool boundary. A blue grid accepted a triplet layer declaration until execution. A check in the graph builder caught the error but required the graph to know the pool algorithm. The [layer constructor](../crates/foveonic/src/nodes/sensor/pool.rs) now checks both together. The corrected and layer types keep distinct keys and profiling names while sharing the ports and algorithm. Both register normally. Tests cover the invalid pair, coverage versus flag reduction in the half-scale Tiger recipe, explicit working scales on forwarded storage, and signed detail saturation versus checked conversion.

**Explicit pooling scale.** The implicit doubling observed in tick only occurred in a synthetic graph. Every production recipe supplied the scale. Two constructor trials on a 9 × 7 input preserved the 64-byte preparation across five pairs of divisors and scales. An optional override let a caller omit the photographic scale on a component pooled by 2 and report 2 instead of 4. Requiring the scale caught the omission at compile time. Both full and windowed grids now require it. The executor reads the declared value for pooling and highlight evidence. All 17 focused checks passed, including the 2-to-4 case on Metal and a HIGH Quattro original. Independent review clarified that scale describes the photograph’s working grid. Formatting, workspace Clippy, documentation checks and all 62 macOS change gate jobs passed.

The synthetic LOW Quattro fixture reproduced a standalone `blue-channel.codes` request that built through `noise.rgb`. The recipe now checks for completion as soon as it connects ExtractBlue. The [mixed request investigation](#mixed-output-requests) remains separate.

**Checks on the integrated implementation.** Compare the uncommitted snapshot `2fa4cfd1` against `934e2031` with the [tranche protocol](#first-migration-tranche). All 65 successful requests and the three monochrome requests matched the original bytes and views. The same three high-resolution blue-code requests remained unavailable. The detailed comparisons found only the expected eleven avoided clear submissions on Classic and one fewer 16-byte uniform per ChannelNoise run. Both pool operations reserved zero fresh bytes on the retained unit case, cold and learned. Two focused release runs passed 60 and 23 checks including Metal originals. The independently reviewed fixes passed the focused debug checks too.

Workspace Clippy with warnings denied, formatting, documentation indexes and diff checks passed. The macOS coordinator ran `change-gate` on the snapshot. All 62 jobs passed, including 353 processor GPU tests, original-file checks, browser and native GUI workflows. Release packaging, other platforms and the complete ignored-test inventory were outside this change gate.

**Application comparison.** On the M1 Pro, `coordinate.py compare --memory --trials 6` against main at `9c8c8e90` rated all five workflows within noise. The baseline came from the coordinator cache. Initial selection was 1.0–4.0% slower across `latency-initial-1`, `latency-warm-edit-quality-1`, `latency-cache-workflow-2`, `latency-warm-edit-8` and `latency-memory-pressure-8`. The largest increase was 36.5 ms on eight photos. Warm edits there measured 33.3 ms on both builds. Peak memory differences ranged from −1.8% to +0.1%.

**Fresh baseline.** Repeat the eight-photo edit with `--fresh-base`, six trials and separate memory runs. The initial selection difference did not repeat. Main and the refactor took 1,138.8 and 1,138.0 ms respectively, warm edits took 33.3 and 33.2 ms, and peak memory was 1,780.6 and 1,776.7 MiB. All three comparisons were within noise.

**Owner check.** Open a Classic file at Fit, change sharpening, zoom to native and return to Fit. Check for a stale image after another sharpening edit. On a Quattro file, compare a half-scale preview with the full image and inspect the highlight mask. Use a LOW capture to inspect blue codes.

## Merrill inspection branches

**Direction.** A [visualization subgraph](../docs/specs/render-nodes.md#inspection-and-dispatch-capture) can be an ordinary branch of the family recipe. The host selects named outputs. The graph walks back from those outputs and stops at reusable inputs. Keep general [dispatch capture](#dispatch-observation) deferred. A named inspection needs no capture.

**Tick on `637197b1`.** Use the exact layouts from the [admission trials](#merrill-admission-trials) in every build. Compare the current embedded stitches against declaring both branches when the recipe reaches NoiseBase, adding each only on explicit demand, and declaring only the layer stitch separately. The latter keeps edge projection inside NoiseBase. Keep early recipe exits, shaders, checkpoint policy and the estimator unchanged. These are disposable prototypes.

**Pruning.** On Metal, use `blue-parking-sign.x3f`, Sunlight, Standard, default reconstruction, native and quarter scale. Request the photograph, layers and edges separately, both inspections, the photograph with layers, all three and both inspections with `reconstruction.layers`. Each variant matched the 26 delivered images including names and framing, the 14 ordered GPU stage traces and the 20 isolated output hashes. The maintained selective inspection check passed. At native, adding both branches grew the camera graph from 21 to 23 nodes. Photograph-only renders still issued 117 dispatches at native and 93 at quarter scale. Both kept the same storage requests, peak tracked allocation and preparation stages. Only the usual photographic stitch ran. Cheap graph construction still happens. This does not establish release latency or justify eagerly preparing later metadata.

**Mixed requests.** Independent review prompted testing `finish.base` with layers, with edges and with both in either order at quarter scale. Both static designs matched the embedded results. Conditional insertion lost an advertised result in all four cases. [Camera target translation](../crates/foveonic/src/render/recipes/mod.rs) passes only `final` to the family for these calls. Declaring the branches once removes any need to repeat the request logic here. Keep [mixed requests](#mixed-output-requests) open for other nodes.

**Session effects.** Each cell counts dispatches on the last request in a fresh native session. Keep normal cache policy. The photograph uses the filtered tiles. Only the inspector consumes a separate edge atlas.

| Sequence | Embedded | Both static | Layer stitch only |
| --- | ---: | ---: | ---: |
| Photograph → layers | 59 | 1 | 1 |
| Layers → layers | 24 | 1 | 1 |
| Layers → layers → edges | 20 | 55 | 55 |
| Edges → edges | 20 | 1 | 20 |
| Edges → edges → photograph | 53 | 88 | 53 |

The [initial checkpoint](../crates/foveonic/src/interactive.rs) for inspection follows the requested producer’s inputs. Starting on layers moved the checkpoint from banding to filtered tiles, increasing retained memory by 49 MiB. Starting on edges with both branches split kept the 78 MiB edge atlas through the next three photographs. The cache recorded its version alongside the producer’s required siblings. Retained bytes after the first photograph in that sequence rose from 840 to 919 MiB. Splitting only layers avoided the extra edge retention. All 26 matching session images agreed. Four native photograph patches matched fresh renders. A small move reused NoiseBase, a distant move and return ran it again. Inspection requests clear the preview rectangle, so this checks photographic patches only.

**Admission.** Repeat the isolated six-output matrix below. Both static branches cut changed-output shortfalls from 18 to 9 of 60, worst 245 MiB. Splitting only layers gave 11, worst 202 MiB. Both missed four cold forecasts out of 12. Each still underestimated two native forecasts when replaying the same output set. Joint outputs can teach a low scratch rate even after separating projection. Keep the memory decision open.

**Output types.** In the first scalar prototype a direct `noise.edge-tiles` request returned the packed atlas with camera framing, alone and alongside the photograph. A separate non-image scalar tile type prevented that. The [artifact collector](../crates/foveonic/src/render/artifacts.rs) still read back 4,702,208 bytes before rejecting the request at quarter scale, like the existing 14,106,624-byte readback for `noise.tiles`. Do not enumerate every internal graph port as an inspection image. Keep the existing host list. If exposing more packed outputs, test rejection before execution and avoid duplicating the host list.

**Host checks.** Compare the [headless output and GUI image lists](../crates/foveonic/src/inspection.rs) through `render_artifacts` and `render_native_photo`. Request layers, edges and the photograph at both scales, with the original noise settings and the [whole-image context fixture](../crates/foveonic/src/render/recipes/merrill/preview_test.rs). Both static designs, including the typed edge variant, matched the embedded design and each other on bytes, description and view in all 12 cases. These were library calls. No GUI window or CLI parser was exercised.

**Checks after review.** Existing tests expected estimated tile lengths or looked up a projected result on NoiseBase. In disposable copies, check exact tile bytes, the stitch input and extent, the actual producer’s cache key and independent port demand. Check that packed scalar tiles in the two-branch design have no image description. The seven focused checks passed for both static designs. Before landing, repeat the session traces and compare release timing and memory. The trials did not run the full change gate.

**Decision for tock.** Declare both `noise.layers` and `noise.edges` as static stitch branches when the Merrill recipe reaches NoiseBase. Preserve early exits. Use typed packed inputs and the existing stitch kernel. Derive channels and allocation from the typed declaration. Update geometry, key and length tests against the actual producers. Keep the same inspection choices across hosts. No new graph composition mechanism is needed.

### Merrill reconstruction implementation

**Tock on `637197b1`.** [NoiseBase](../crates/foveonic/src/nodes/color/reconstruction.rs) publishes filtered tiles, edge weights and the pattern seed on the packed grid. Texture declares the same grid for its reconstructed layers. The [recipe](../crates/foveonic/src/render/recipes/merrill/reconstruction.rs) connects both inspection stitches before checking whether to stop. The photographic stitch uses the same implementation. Moving within the same tile window changes the stitch key and leaves the tile keys alone. Both input types determine the projected image type, channel count and dispatch. The scheduler uses the projected output declaration for the stitch allocation.

**Filtering.** Native processing writes directly into the declared buffers. Reduced processing uses temporary planes and restores only requested outputs. The bilateral pass still needs RGB to produce edges. The edge-only request skips the later directional means. Shaders, checkpoint preferences and the estimator are unchanged.

**Checks that caught mistakes.** A test graph located the pattern seed three slots after filtered tiles. Changing the number of outputs broke five cache tests. Wiring that fixture with port handles removed the assumption. An unsupported `noise.tiles` request dispatched 87 kernels and read back 235 MiB at native resolution before rejection. The [artifact planner](../crates/foveonic/src/render/artifacts.rs) now checks for an image layout or a supported table before execution. A maintained Metal check requires zero dispatches and zero readback for all three packed requests.

**Independent review.** Added a maintained public request for `finish.base`, edges and layers together. Compare order, descriptions, views and bytes with the individual requests. Gave the edge stitch its own profiling label and selected the global extraction kernel and output binding together from the tile type.

**Metal comparison.** Repeat the [inspection trials](#merrill-inspection-branches) against the embedded implementation with exact sizes. All 26 delivered images, 20 internal buffer hashes, 14 ordered GPU stage traces, 26 session images and four patch results matched. All 12 direct and session comparisons agreed, including the whole-image context fixture. Four mixed requests matched. With filtered or edge tiles already cached, the corresponding image required just one stitch. The ordinary photograph kept 117 dispatches at native and 93 at quarter scale. A disposable 80 × 72 fixture exercised all six filter scales with one packed result cached before requesting all three. All 18 partial hits shared the existing storage, published only the missing outputs and matched fresh readbacks.

**Admission.** Across four runs of the six-request matrix, four of 12 cold estimates missed, by up to 410 MiB. Changing outputs missed 11, 9, 9 and 9 times out of 60. The two additional misses were 3 MiB each on the quarter-scale joint request. The worst underestimate was 245 MiB in all three runs. Two native estimates still fell short after seeing the same request. Exact output lengths and separate stitches help. They cannot describe the temporary RGB planes on an edge or seed request. The older [minimum trial](#merrill-admission-trials) includes embedded projections and its fit numbers do not transfer to this graph.

**Verification.** The first local unit run found the stale seed connection and four numerical tests without a Metal adapter in the sandbox. With the fixture fixed and Metal available all 845 library tests passed. After review all 14 focused Metal checks passed, including the mixed request. Native workspace Clippy, formatting and the documentation index passed. All 62 macOS change-gate jobs passed on snapshot `46e9214b`. Other platforms and the complete release matrix remain untested here.

**Application comparison.** Six trials plus separate memory runs on the same Mac against main at `9c8c8e90`. The five workflows from the [first migration](#first-migration-implementation) were within the harness thresholds on `8ad0ecc5`. Warm edits of eight photographs took 33.3 ms on main and 33.2 ms here. The cached baselines showed a 20.4 ms increase for initial selection in the two-image cache workflow and 7.2 ms more in the memory pressure step. Repeating those workflows with fresh baseline measurements on `97eb9809` gave 343.6 versus 340.5 ms and 8.9 versus 8.5 ms respectively. The differences did not repeat. All three snapshots used identical crate sources. These workflows do not cover the [inspection transitions](#inspection-checkpoints).

**Owner check.** Open a Merrill photograph with reconstruction enabled. Inspect layers twice, switch to edge weights, then return to the photograph. Repeat starting on edges. Check the crop and orientation in both views, then zoom and pan across a seam.

### Inspection checkpoints

Treat the [session effects](#merrill-inspection-branches) as checkpoint policy questions. Keep the [static preferences](#static-checkpoint-preferences) during migration. Before landing, compare the same inspection sequences for actual latency, memory and dispatches. Revisit general retention after migration. Keep this separate from estimating how much memory a render needs to run.

**Diagnostic trial.** Keep both static branches and the typed edge atlas. On the same Metal fixture, use a fresh `NativePhoto` for each sequence at native and quarter scale. Change two decisions independently in disposable builds. First, start an inspection session at the producer feeding the stitch, so its inputs become checkpoints. Second, let a completed render keep previously cached versions only for the dependency closure of its requested outputs, computed before cutting at cache hits. Keep sensor protection. Try each change alone and together. These probes isolate causes. Neither rule is proposed for production.

| Native sequence step | Current policy | Start one node earlier | Keep required versions | Both |
| --- | ---: | ---: | ---: | ---: |
| Second edge inspection, dispatches | 1 | 20 | 1 | 20 |
| First photograph after those inspections, dispatches | 88 | 53 | 88 | 53 |
| Cached allocation capacity after that photograph, MiB | 919 | 840 | 840 | 840 |
| Return to edges after three photographs, dispatches | 1 | 20 | 20 | 20 |

The first checkpoint determines whether returning to the photograph reruns Despeckle and Banding. The graph keeps all ports on surviving nodes. The [cache commit](../crates/foveonic/src/interactive.rs) counts every planned version, including unused siblings. Restricting that set alone released the 78 MiB edge atlas without saving any work on the first photograph. The atlas helped on return to edges. Discarding all unused siblings also raised the last layer inspection in layers → layers → edges → layers from 1 to 59 dispatches.

All four runs matched on the 46 session image hashes and four patch hashes. The [session driver](../crates/foveonic/src/render.rs) used one non-edit image history. Check the [GUI’s edit and view histories](../crates/foveonic-gui/src/rendering/coordinator.rs) separately under pressure. These counts measure GPU work and retained allocation capacity, not latency or peak memory.

**Release session timings.** Compare the migration with `637197b1` on the same Mac using the inspection fixture above. Use a fresh session per sequence and wait for submitted GPU work before recording each duration. Alternate builds in ABBA order. Exclude the first iteration per build invocation and scale. Each cell reports the median of six requests. These are local render calls and exclude presentation. The timing build preceded the profiling label and global extraction cleanup. This photograph uses local filtering.

| Native request | Before, ms | Migrated, ms | Before dispatches | Migrated dispatches |
| --- | ---: | ---: | ---: | ---: |
| Photograph first | 593 | 587 | 117 | 117 |
| Layers after that photograph | 331 | 5 | 59 | 1 |
| Repeat layers after starting on layers | 236 | 7 | 24 | 1 |
| Edges after those layers | 176 | 265 | 20 | 55 |
| Repeat edges after starting on edges | 182 | 8 | 20 | 1 |
| Photograph after those edges | 345 | 441 | 53 | 88 |

Returning to the photograph from edges increased median checkpoint capacity from 840 to 919 MiB and tracked peak from 1,370 to 1,448 MiB. Going from photograph to layers reduced the peak from 2,094 to 1,084 MiB. At quarter scale the return from edges rose from 16 to 27 ms, and layers after the photograph fell from 21 to 2 ms. The cost depends on the request sequence. Preserve these cases for the checkpoint follow-up.

## Merrill admission trials

**Deferred.** NoiseBase continues to use the shared learning rule. Today [learning replaces the starting estimate](../docs/specs/render-nodes.md#memory). The [follow-up](#admission-after-splitting-the-stitches) tests the migrated graph. Keep general estimator selection and buffer reuse separate.

### Before splitting the stitches

The following trials used disposable copies of `637197b1`.

**Comparison.** On Metal, change both producers of filtered tiles to declare the packed grid at 12 bytes per pixel and the seed at 4. Keep the existing execution code. With the earlier [Merrill setup](#first-migration-tranche), request tiles, layers, edges, seed, all four and tiles with seed. At native and quarter scale on `blue-parking-sign.x3f`, hold inputs in cache and clear spare storage and learning between observations. Replay each single observation against each other request on the same grid. Count forecasts below the matched increase in tracked GPU memory, including the existing 10% graph headroom in each forecast. These are isolated graphs with no display allocation.

| Estimate | Cold misses out of 12 | Changed output misses out of 60 | Largest changed output shortfall |
| --- | ---: | ---: | ---: |
| Existing declarations and estimator | 4 | 22 | 578 MiB |
| Exact sizes alone | 6 | 18 | 526 MiB |
| Local starting estimate, then standard learning | 0 | 18 | 526 MiB |
| Separate observations by whether RGB filtering is needed | 0 | 9 | 526 MiB |
| Local peak as a minimum after learning | 0 | 0 | 0 MiB |

**What explained the difference.** Returning tiles and projecting layers both need RGB filtering. Splitting the learning history on that decision still lets a joint request teach a small scratch rate for a later single output. The minimum preserves the learned output capacity and adds only enough temporary bytes to cover the larger of the estimated working peak and the learned peak. The output size carried forward to later nodes stays independent.

For local filtering, count the reduced input, bilateral and horizontal RGB planes, edges, optional weights, lookup table and its upload staging. Include the native input and resampled planes when reducing. The whole-image context path instead extracts reduced tiles and resamples them. Count the requested outputs from the port declarations. Subtract the filtered RGB plane from temporary storage when it is returned. This gave the same total as calculating projection and seed sizes again in every tested request. When the learned output capacity is larger than the logical size, subtract that capacity from the local peak before comparing temporary estimates.

**Stress checks.** Independent review prompted checking the 1 MiB recycling threshold. On square inputs of 288, 304, 512 and 528 pixels per side, try all 15 output combinations at filter scales of 3/8 through 8/8. Omitting projection during resampling missed 29 of 360 cases. Counting it covered both recorded runs after graph headroom. The 24 partial hits kept their cached buffer and matched joint readbacks. Across the original and exact layouts, all 268 matched buffer hashes agreed, including Texture. The same eight full photograph hashes agreed across builds on `blue-parking-sign.x3f` and `dp3-merrill-low.x3f`, native and quarter scale, with and without cached NoiseBase inputs.

**Cost.** Native edges needed 754 MiB. The revised reservation was 894 MiB, up from 258 MiB. Layers needed 999 MiB and reserved 1,292 MiB, up from 773 MiB. The largest excess after switching outputs was 657 MiB. Replay the scheduler’s budget check with 512, 768, 896, 1,024, 1,152, 1,280 and 1,536 MiB available for the graph. Over 294 comparisons the existing estimate fit when the measured peak exceeded the budget 18 times and rejected a peak that fit 57 times. The revised minimum changed these counts to 0 and 84. With the same 10% headroom applied to measured peaks they were 37 and 34 versus 0 and 42. These counts describe simulated budget fit. They do not measure job deferrals, evictions or retries.

**Mixed scales.** Run all six filter scales in both directions on 288 and 528 pixel squares. Keep learning and spare buffers between the seven requests per scale. The exact-only forecasts fell below the measured increase in GPU allocations four times in 168 requests. The minimum covered those four. Spare reuse affects the increase. Comparing against the same cases with spare cleared gave five misses and zero respectively.

**Paired edits.** Run the scheduler on Metal with a simulated device budget, exact layouts in both builds and two working photos from `blue-parking-sign.x3f`. Prime each with a native final render at chroma 1, drop spare buffers, then request chroma 2 on both. With learning cleared, the final renders reached the same maximum concurrency with and without the minimum. At 1,400 and 2,304 MiB of room each ran alone. At 3,072 and 4,096 MiB both ran together. At 2,700 MiB both estimates led to the same three start attempts for two completed final renders. For edges and layers at both 2,700 and 3,072 MiB the minimum changed peak concurrency from two jobs to one. With the earlier learning retained, both policies ran two final edits together and each pair of inspection requests one at a time at that limit. All 36 pairs completed. The trials exercised scheduling, with no forced allocation failure or latency comparison.

**Limits and next check.** Uncached padded half-scale requests still showed a 26,560-byte gap on some runs. The learned forecast for a complete native LOW graph with cached input was 321 MiB against a 332 MiB peak on every build. The quarter-scale graph on the other file sometimes reached 72 MiB against 63 MiB. Its forecast was unchanged. Texture has a separate existing change-only underestimate. If adopted, report when the local minimum determines the estimate, share the lookup size with the algorithm, check arithmetic and replace the legacy tile layout tests. Recheck paired edits, output changes, allocation failures and recovery on a discrete GPU before generalising.

### Admission after splitting the stitches

**Tick on the migrated graph.** Repeat the [six requests](#before-splitting-the-stitches) on Metal in disposable copies of snapshot `46e9214b`. Keep the exact output sizes, existing checkpoint preferences and graph headroom. Stitches now carry their own costs. Compare each prediction with the peak increase in tracked GPU bytes above the opening level, with the inputs cached and spare storage cleared. After each isolated run use its one observation to forecast all six requests at the same scale. Compare each forecast with the measured run for its target. Counts below are low forecasts.

| Rule | Cold, 12 | Same request, 12 | Changed outputs, 60 |
| --- | ---: | ---: | ---: |
| Migrated graph today | 4 | 2 | 9 |
| Local starting estimate only | 0 | 2 | 9 |
| Local estimate as a minimum after learning | 0 | 0 | 0 |
| Always count both directional weight planes | 0 | 0 | 0 |
| Only count the filter before restoring local outputs | 12 | 2 | 9 |

**What to count.** For local filtering count three RGB buffers, edge weights, the lookup table and upload staging. Include two more scalar planes when RGB needs the directional means. At native scale the filter already holds the RGB and edge outputs. Add the seed if requested. At reduced scale include the native input and the declared output bytes. When extracting from whole-image context, count the declared outputs and reduced planes being restored. Use the port handles to identify demand. Keep output capacity unchanged. Raise temporary bytes only enough to cover the local peak when learning predicts less. This applies only to NoiseBase.

**Tradeoff.** Native edge inspection used 754 MiB, with cold forecasts of 345 MiB today and 830 MiB with the minimum. The largest underestimate on switching fell from 245 MiB to zero. In the [budget replay](#before-splitting-the-stitches) the current and proposed rules respectively admitted 9 and 0 of 294 cases where tracked peak exceeded available bytes. They rejected 39 and 60 where it fit. When giving the measurements the same 10% headroom as the graph, those counts were 27 and 0, then 15 and 18. Counting both directional planes unconditionally rejected ten more fits. These budgets are a sensitivity check, not a workload distribution.

**Independent review.** Reversing scale order alone missed a dependency on output order. At square widths 80, 288, 304, 512 and 528, test all six filter scales and seven nonempty combinations of the three packed outputs. Clear learning and spare storage before each render. Replay its observation against all seven requests. Today's rule missed 64 of 210 cold forecasts and 200 of 1,470 learned forecasts. Applying the minimum only to local filtering still missed 87 learned forecasts. At half scale, a seed-only observation taught very little about restoring the other two planes. Including whole-image extraction covered every case with graph headroom. Without headroom the proposed estimate still fell short by up to 2,016 bytes on these squares and 78,880 bytes on the photograph. It omits small working grids, uniforms and resampling uploads. With learning and spare storage kept between scales in both directions, the minimum covered all 168 requests. The current rule missed five.

**Coverage.** A repeat of the photograph matrix found 11 changed-output misses instead of nine for the current and starting-only rules, including two quarter-scale differences of 3 MiB. Both runs matched the prior 20 buffer hashes and eight whole photograph hashes. Scheduling forecasts for the whole camera graphs on both files were unchanged, including existing misses with cached inputs. Direct camera construction silently exercised the same full grid for three patch requests. Repeating through recipe preparation and regional planning verified one, two and six tiles. With and without cached inputs those six graph forecasts stayed unchanged.

**Paired jobs.** Two working photos share the same Merrill source. Independent review flagged that some chroma and luminance edits reused the filtered tiles. A pair of cached layer requests only ran two stitches. Start with fresh working photos instead and verify each job executes NoiseBase. Use the scheduler's simulated memory reports on Metal. Select separate GPU budgets near the difference in the two forecasts. Compare maximum simultaneous jobs and growth in tracked GPU bytes over each pair.

| Fresh pair | Room, MiB | Jobs today | Jobs with minimum | Peak today, MiB | Peak with minimum, MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Edges | 3,072 | 2 | 1 | 1,495 | 1,387 |
| Layers | 3,400 | 2 | 1 | 1,842 | 1,788 |
| Final photograph | 4,700 | 2 | 2 | 2,405 | 2,405 |

Both inspection pairs fit in the available GPU space today. With the minimum they took 18 scheduler ticks instead of nine, with identical dispatch counts. The photographic pair used 21 ticks either way. At simulated shared limits with 2,700 and 4,096 MiB free, both rules gave the same concurrency on all six fresh pairs. After priming with chroma 1, clearing learning and asking for chroma 2, the edge pair with 2,700 MiB free lost concurrency under both memory models. Tracked growth fell from 1,126 to 940 MiB. All pairs completed. These trials do not measure latency, system memory or a physical discrete GPU. Injected allocation failures exercised generic recovery on edge jobs. They did not force a shortage specifically inside NoiseBase.

**Why the two checks disagree.** Repeat the fresh pairs with the GPU memory log and measure across each NoiseBase run. For one edge job, estimated scratch grew from 235 to 676 MiB, matching the observed 676 MiB. The output occupied 78 MiB. The planner credited released inputs toward later outputs and still counted 552 MiB allocated at this step, including reusable storage. With the current rule, earlier operations set the whole graph peak. The minimum moved it to NoiseBase. After headroom and a separate 225 MiB delivery reservation, one job's forecast rose from 1,440 to 1,576 MiB. Two jobs then exceeded the 3,072 MiB budget on paper. In the concurrent run, tracked allocations rose from 943 to 1,495 MiB during the first filter. The second began at 1,362 MiB and reached 1,441 MiB. The scheduler sums future peaks across jobs. Actual peaks need not coincide. The host in this probe did not allocate display textures. For the photograph, Sharpen set the forecast in both builds. Four ImageAlias entries per graph had no separate allocation observation.

**Decision.** Keep the existing learning rule through migration. The output-aware minimum was the most accurate candidate in the isolated checks. The paired jobs showed extra serialization and no avoided allocation failure. Revisit the minimum if a constrained-device trace ties an admission failure or retry to NoiseBase. Check which operation set the graph peak, which storage was live and reusable at the time and how much delivery actually allocated. If adopted, keep the calculation beside the node, share the table length, check arithmetic, expose when the minimum determines the forecast and update the [memory contract](../docs/specs/render-nodes.md#memory). No production policy changed in this tick.

## Column and Ratio trials

**Tick on `f0405a03`.** Keep the [Merrill inspection behaviour](#merrill-inspection-branches) and the [checkpoint rule](#inspection-checkpoints). Test whether Column and Ratio can own their ports, execution and exact storage. Column packs or corrects calibrated layers. Ratio reads conditioned and filtered tiles. Each can also show an image stitched from the tiles. Directional banding is another producer of conditioned tiles. Monochrome consumes its projected layers even for a photograph.

**Trials.** First correct the packed dimensions with the existing execution code. Then compare four disposable migrations. Split both projections off as static stitches, extend the same Column stitch to Directional and monochrome, keep only Ratio’s image on its node, or keep both images on their respective nodes. The last two trials retained the shared Directional stitch. No checkpoint, learning or shader changes.

**Trace comparison.** On Metal use `blue-parking-sign.x3f`, Sunlight, Standard, default reconstruction, native and quarter scale. Request the photograph, Column and raw Ratio individually, both inspections, the photograph with Column, both with the photograph and both with reconstructed layers. Repeat the first four requests with banding disabled and with Directional. In each migration 46 images and views, 20 internal hashes, 30 ordered GPU stage traces and four native patch comparisons matched. The photograph used 117 dispatches at native and 93 at quarter scale. In separate checks with luminance set to zero, only requests including raw Ratio ran it. Packed requests for Column and both ratio buffers failed before GPU dispatch or readback.

**Sessions.** Use a fresh native session per sequence. These are median milliseconds for the last request across three debug runs, waiting for GPU completion. Each build ran separately. Use dispatch counts to interpret the large changes. Repeat timing in release for the synthesis.

| Native sequence | Current | Both stitches | Column stitch only | Both on node | Dispatches current → both stitches → both on node |
| --- | ---: | ---: | ---: | ---: | --- |
| Photograph → Column | 258 | 8 | 8 | 250 | 54 → 1 → 54 |
| Column → Column → Ratio | 270 | 382 | 390 | 298 | 47 → 64 → 47 |
| Ratio → Ratio | 16 | 10 | 21 | 16 | 6 → 1 → 6 |
| Ratio → Ratio → photograph | 83 | 472 | 91 | 86 | 12 → 83 → 12 |
| Photograph → Ratio | 26 | 10 | 25 | 25 | 6 → 1 → 6 |

The [initial checkpoint](../crates/foveonic/src/interactive.rs) normally keeps the inputs of the requested producer for an inspection. Starting on a Ratio stitch kept 78 MiB of ratio tiles in place of 470 MiB of filtered and conditioned tiles. Returning to the photograph reran Despeckle, Banding, NoiseBase and Column. Starting on a Column stitch also raised the peak on switching to Ratio from 1,370 to 1,605 MiB. At quarter scale those two transitions rose from 12 to 69 and 22 to 64 dispatches. With only the relevant packed buffer held, separate stitches each took one dispatch. Embedded projection repeated the upstream work, 83 and 111 native dispatches respectively.

**Independent review.** Keeping both images on their producers preserved all 26 comparable session traces including checkpoints. In 96 standalone timed requests, dispatches, cached capacity and opening bytes matched. Peak increases were at most 304 bytes. An earlier run included a preceding conformance test which inflated the opening peak. A separate lifetime mistake kept Ratio’s temporary plane through projection. Ending the five-pass scope before projection restored the repeated Ratio peak from 928 to 811 MiB. Keep a check on the actual work and allocation lifetimes alongside image comparisons.

**Layouts.** Use recipe preparation and regional planning to exercise the real crop. The native packed grid is 16 tiles of 1,360 × 944. Each conditioned pixel uses 12 bytes, each ratio pixel four. The 64 × 64 crop at (200, 200) selects one tile, including through Directional’s window operation. Quarter scale uses 1,312 × 896. All producers of each kind must agree, including Pattern. With the calibrated and filtered inputs cached, the six packed and projected requests at each scale had no cold misses. With both images on their nodes the worst underestimate after changing outputs fell from 298 to 263 MiB, while misses rose from 29 to 36 of 60. Repeating the same output missed six of 12 times in both builds, by up to 109 MiB. Defer changes to learning.

**Directional memory.** The offset tables still inherit their input grid for a 16-byte-per-pixel estimate. Giving their input its packed grid raised the native photograph forecast from 2,920 to 3,133 MiB. In another disposable check, give each table its exact grid from the axis and block count, or one 12-byte record when inactive. The photograph forecast fell to 1,767 MiB. With only the input cached and both Coarse strengths set to 0.5, all four declared table sizes matched their buffers. The cold planner allowed 25–28 MiB per measurement. Actual peaks were 241–248 MiB because the neighbourhood pass still uses a full plane. Keep the previous working grid for the legacy table estimate in this tranche. Address exact offset sizes alongside that workspace when migrating Directional. Use one grid for allocation, dispatch and checking.

**Other checks.** The shared-stitch build passed 845 library tests. The offset trial passed 13 focused checks including image and packed keys, projection, compact storage, monochrome and Directional. Its 12 additional direct images and views matched the starting build. At native and quarter scale, compare Column → Column → Ratio → photograph in colour and Column → photograph in monochrome with Directional enabled. All 12 session images, dispatch counts, submissions and cached capacities matched. The projection change there offered no measured gain. The probes ran on one Mac. Release comparisons, the full change gate and other platforms remain outside this tick.

**Decision.** Keep the two named outputs on each producer until [checkpoint policy](#inspection-checkpoints) can be evaluated independently. Share the projection helper, pack into the declared destination even with correction off, and release private temporaries before projection. Preserve typed connections where the producer is migrated. Check the rectangle component of the image key separately from the packed key. Leave the Directional projection in place. Keep testing shared photo and DNG correction settings as well as projected geometry.

The probes used existing manual dispatches. The [binding generator](../crates/foveonic/bindings.rs) checks vector fields. The [shared noise uniform](../crates/foveonic/src/nodes/color/noise_common.wgsl) includes an array of three vectors and calls the Rust `filter` field `filtering`. Column also dispatches partial bands and a separate block grid. Test generated calls where the grid fits, starting with Ratio. Keep any changes to the generator justified by an actual call.

### Column and Ratio implementation

[Column and Ratio](../crates/foveonic/src/nodes/color/reconstruction.rs) each own a packed output and a projected image. The recipe connects typed ports. A shared helper allocates and stitches only requested images. The projected key includes the requested rectangle. Changing only that rectangle can reuse the same packed tiles. Keep the [initial checkpoint](#inspection-checkpoints) and Directional projection unchanged.

Column packs into the declared destination with correction disabled. Its manual calls still cover partial bands and a separate block grid. Ratio uses five generated calls. The [binding generator](../crates/foveonic/bindings.rs) now checks fixed arrays of tightly packed vectors against Rust fields, including element type, length and shader stride. No shader changed.

**Trace and review.** The first integrated check matched pixels but recorded the Ratio stitch before the five passes producing its input. End the local trace before projection. The [inspection test](../crates/foveonic/src/render/render_test.rs) checks their order. Independent review also caught a trace allocation surviving its last use, a compact fixture using the output grid as the input and a packed-output rejection that could pass because Pattern was absent. The test now requests Pattern and checks the rejection reason and zero GPU work.

**Replay against `f0405a03`.** Repeat the [trials](#column-and-ratio-trials) on Metal. All 46 images and views, 20 internal hashes, 30 ordered stage sequences, 26 session records, four patches and four cache reuse cases matched. Two profiled peaks fell by 304 bytes. The 12 direct Directional results and 12 session records matched when run in the same isolation as the starting build. Running the session after other GPU tests in the same process gave one extra submission once, with identical dispatches and pixels.

**Admission.** All producers use the packed dimensions for conditioned and ratio planes. Directional offset tables keep the previous working-grid estimate pending the workspace check above. The cold native photograph forecast fell from 1,840 to 1,698 MiB and from 2,920 to 2,834 MiB with Directional. With inputs cached, all 12 cold requests fit. Learned estimates reproduced the trial results, including 36 underestimates in 60 switches. Keep prediction separate from declaring correct storage.

**Release sessions.** Compare the starting and migrated builds in alternating order, three repetitions per run and two runs per build. Wait for GPU completion after each request. Dispatch counts, cached bytes and opening bytes matched across all 192 requests per build. Peak memory varied between repetitions. The highest observed peak was 1,773.5 MiB native in both builds and 407.6 → 407.5 MiB at quarter scale. These are medians in milliseconds for the last native request.

| Sequence | `f0405a03` | Migrated | Dispatches in both |
| --- | ---: | ---: | ---: |
| Photograph | 494.1 | 498.5 | 117 |
| Photograph → Column | 163.6 | 165.6 | 54 |
| Column → Column → Ratio | 234.6 | 233.1 | 47 |
| Ratio → Ratio | 14.8 | 14.9 | 6 |
| Ratio → Ratio → photograph | 76.5 | 75.5 | 12 |
| Photograph → Ratio | 21.0 | 22.2 | 6 |

**Checks.** All 845 non-ignored library tests, 14 focused Metal tests and 62 macOS change-gate jobs passed. Formatting, workspace Clippy and documentation checks passed. Six trials per build against cached `main` (`9c8c8e90`) placed latency and peak memory within the harness’s noise thresholds for initial selection, single-photo quality edits, two-photo cache use, eight-photo edits and eight-photo memory pressure. This slice did not run the full release inventory or test Windows or Linux.

**Owner check.** Open the Merrill parking sign, compare Column and raw Ratio to the photograph, then repeat at a tile boundary with correction disabled and with Directional enabled. Check alignment and the return to the photograph.

## Parallel migration trials

**Tick on `6232dffb`.** Give each group a separate copy of the same revision. Test whether independent migrations can use the existing node contracts without repeated changes to shared code. Integrate shared changes once. Preserve named outputs, bytes, geometry, profiling order, checkpoint reuse and cold and warm rendering. Distinguish required work from allocations, clears and diagnostic work that no consumer needs.

| Group | Operations | Cases |
| --- | --- | --- |
| Sensor | ColumnGain, BlueRefresh, BlueDespeckle | Triplets and phase cells, the doubled blue plane, both repair stages and missing edge context |
| Color | CellGain, ChannelNoise, Pattern | Pixel and cell gain keys, the unchanged calibrated input, blended and unblended Merrill ratios |
| Sharpening | ColorSharpen, ProportionalSharpen | Color and monochrome, signed detail, reused storage and wrapped edges |

**Combined replay.** On Metal render `dp2-quattro.x3f` in color and monochrome, `sd-quattro.x3f`, `sd-quattro-h.x3f`, `blue-parking-sign.x3f` and `rocks-and-tree-shadows.x3f`. Use Sunlight and Standard, default Merrill reconstruction and Quattro sharpening at 0.5. For monochrome set noise to 2 and mix to [0.2, 0.3, 0.5]. In one session per case, request the photograph at quarter scale and native, interleave inspections alone and together, then pan two overlapping native regions and visit a corner. Return to quarter scale and vary Quattro sharpening through 0.5, 1.5, 0 and 0.5. Compare image hashes and views, published grids, work, memory and retained storage. Request `sharpen.rgb` with the photograph. Quattro runs ColorSharpen internally but does not offer `color-sharpen.rgb` in its inspection list. No available original runs ColumnGain. Check both layouts synthetically.

### Parallel migration implementation

**Integration.** All eight operations now register through `#[node]`, bringing the total from 21 to 29. The central matches for execution, keys, support rules and ports lost their corresponding arms. Three isolated groups touched the same graph and recipe files. The integration owner merged registration and invocation once, shared the sensor cell type between ColumnGain and extraction, and connected ChannelNoise to the sensor group's blue filter. The two sensor despeckle stages were already scheduled independently with separate output names. The split trial gave them separate learning identities without changing the work. Keep both calls on one implementation. NeighborRange remains a helper. No supported caller relied on Reject. The [edge test](../crates/foveonic/src/nodes/sensor/blue_despeckle_test.rs) observes a pair preserved with missing context and repaired with sufficient context. Removing the status word saves four uploaded bytes and one allocation per call.

**Grids.** A buffer length cannot distinguish 5 × 1 from 1 × 5. BlueRefresh already checked both dimensions of its doubled blue plane in the executor. ProportionalSharpen accepted transposed detail. Both now use the extent of the typed input. Independent review identified the same mistake for Pattern's seed, reproduced on Metal. Check equal-area mismatches with [the grid fixture](../crates/foveonic/src/graph/contract.rs). Verify edge behavior before changing support rules. ColorSharpen still uses a whole input. Its rightmost pixel can read the beginning of the next row and the row beyond that, so its one-pixel halo alone cannot justify a compact input. Revisit before enabling windows there.

**Tables and dispatch.** Color and monochrome now share proportional sharpening interpolation. All 952 tested tables matched bitwise. A 16,384-float table and two keys retained 65,952 bytes compared with 196,960 including the original preparation. Its internal fingerprint changed. Independent constructions produced equal keys. Changing a table value, shape or dark protection changed the key. CellGain tests require the established key as well. Appending a shared payload through the same path as a slice keeps that key without copying the table. Check retained payloads once across the preparation and keys.

ColumnGain, BlueRefresh and both sharpening nodes use generated calls. Both sharpening kernels overwrote every channel in dirty recycled storage, including edges. BlueDespeckle uses the same checked unary call for the graph and the internal monochrome helper. Keep manual calls with layout checks for CellGain's knot intervals, Pattern's line, prefix and tile grids, and ChannelNoise's shared extraction uniform and intermediate buffers. The Pattern mask alone avoids permutation. On the quarter-scale parking sign, mask, ratio and joint inspection used 3, 7 and 9 dispatches respectively.

**Forwarding.** ChannelNoise could return an unchanged input by adding ImageAlias, adding a shared read method or using the existing rewrite pair and `ctx.forward`. The pair kept the graph and names intact and needed no new sharing API. Requesting only the source avoids seven dispatches. Check [both partial hits](../crates/foveonic/src/render/execute.rs) and both request orders. The suspected forced-copy diagnostic did not reproduce. Review also found that shadowing kept the blue and RGB intermediates live. Ending the blue scope and replacing the RGB value as each filter completes let the recycler reuse storage before the end of the node.

**CellGain identity.** Two native DP2 Auto → Sunlight → Auto trials requested blue shading, both blue images and the photograph at each setting. Pruning the unit-gain operation preserved the results but changed checkpoint reuse. Returning to Auto ran 19 operations instead of 15. It skipped CellGain but repeated two chroma repairs, RGB despeckle, chroma clusters and highlight restoration. Keep the input alias on the node. Compute the identity once when preparing the immutable grid. Include this sequence when revisiting identity resolution.

**Combined checks.** All 115 image hashes and views, 189 grid records and cache capacities matched over 99 requests. One ordered stage trace changed, the source-only monochrome inspection. The 22 changed operation records were the 14 BlueDespeckle and eight ChannelNoise runs. Publication, cached siblings and live bytes after retirement matched. In the native DP2 monochrome sequence the filtered, source-only and joint requests peaked 129, 273 and 108 MiB lower. Individual later requests varied by up to 38 MiB more. In four alternating release runs per build at quarter scale, the 40 median latencies ranged from 25.1 ms faster to 5.7 ms slower. The largest median peak increase was 6.9 MiB. These observations do not establish a general speedup.

**After migration.** Keep the prediction rule unchanged. In the 17 × 13 pooled partial-hit test, source-only demand reserved 2,652 output and 7,956 temporary bytes despite no additional storage. Audit single and joint requests for shared outputs together. A forwarded output can accompany real scratch work. Check against Texture before assigning zero cost. Record spare capacity separately from logical bytes. The sharpening trials also reproduced underestimates after changing scale with recycled RGB storage. Defer redundant clears of private scratch buffers until profiling justifies them.

**Verification.** Independent review completed. All 63 focused checks and 62 macOS change-gate jobs passed. Formatting, workspace Clippy and documentation checks passed. The gate and performance comparison used the same tracked tree. Six trials per build against `main` (`9c8c8e90`), with cached baseline measurements for four workflows, put latency and peak memory within the harness’s noise thresholds for initial selection, single-photo quality edits, two-photo cache use, eight-photo edits and eight-photo memory pressure. The full release inventory, Windows and Linux were outside this slice.

**Owner check.** On a DP2 Quattro, compare the monochrome source and filtered image, then switch back to the photograph. Pan at native scale and change sharpening. For Merrill compare the Pattern mask and ratio with the photograph on both example files.

### Cleanup after the parallel migration

**Question.** Can an agent find unnecessary overlap between private buffers without a new lint or a lifetime model? Three Clippy shadow lints flagged 143 sites under nodes. Marking the guard for `significant_drop_tightening` in a trial flagged 20 and missed both Merrill downsampling cases.

**Blind review.** Give two independent reviewers the [buffer events](../docs/profiling.md#trace-gpu-buffer-lifetimes) without source. Five cases covered joint Merrill outputs at three scales, Quattro ChannelNoise returning both outputs and a forwarded input. Both reviewers found the two native Merrill buffers held past resampling and the extracted Quattro blue plane held through channel replacement. Both recognized that the filter reuses another allocation for prefix writes. The suggested earlier release of global layers would cross a graph input boundary. Those layers can also be retained for patches. The global shader bypasses the radius read. Leave the small block means and lookup table lifetimes for later optimization.

**Implementation.** Shorter scopes and consuming helpers both preserved 11 output hashes, 73 dispatches with bindings and two copies. Pass the scratch guard by value to [resampling](../crates/foveonic/src/nodes/finish/resample.rs) and [neighbor-range repair](../crates/foveonic/src/nodes/sensor/blue_despeckle.rs). Both production callers of the resampler finish with the native tiles at that step. The immutability test keeps a second guard to read the original. The extracted blue guard now drops before allocating the repaired channels. That removes an 8,128,512-byte overlap. The peak comes later. Keep the trace opt-in in library tests, with no automated verdict.

**Measurements.** Compare the eight-node working tree with the cleanup on Metal. Count simultaneous logical allocations by capacity, including inputs once. These are host lifetimes, separate from device retirement and process peaks. For quarter-size `blue-parking-sign.x3f` use the test ISO noise rows from the [preview tests](../crates/foveonic/src/render/recipes/merrill/preview_test.rs) at 0.5 and 0.75. Three renders at each setting matched all six final hashes, 555 dispatches with bindings, six copies, submissions, requested and recycled bytes. Peak live capacity fell from 41,853,800 to 30,012,484 bytes in NoiseContext at 0.5 and from 59,459,184 to 45,352,560 in NoiseBase at 0.75.

**Reuse caveat.** In an isolated 1024 × 1024 single-tile trial, three runs at each of 0.5, 0.75 and 1 matched all 27 hashes and 117 dispatches. With spare cleared before each scale, the third 0.5 render reused 29 MiB instead of 47 MiB and submitted four fewer clears. The 0.75 and full-scale runs kept their reuse. Early release can change what fits below the recycler’s high-water mark. Compare repeated requests as well as live guards.

**Coverage gap.** Source review found that the first five traces always requested the output that needs prefix writes. The [edge-only test](../crates/foveonic/src/render/render_test.rs) reproduced a 138,654,720-byte overlap after the last bilateral read. Include both sides of a [conditional last use](../docs/architecture/node-memory.md#before-marking-a-node-migrated). The test trace showed it without any new event.

**Deferred cross medians.** Releasing raw tiles before allocating cross medians let the recycler serve that request with an extra clear. Moving raw tiles directly to cross medians only for edge requests, or always moving them and allocating prefix storage only for local means, avoided the allocation and clear. All three trials matched the native edge hash and the ordered NoiseBase kernels across ten runs. Native edge-only peak live capacity including inputs fell from 657,378,908 to 580,237,468 bytes. Keep this separate from the consuming helpers. Revisit after migration with cached input and large tile-only checks as planned.

**Verification.** Independent source review completed. The integrated replay matched the 11 small and six photographic hashes and the dispatch, binding and copy sequences. Six focused Metal checks passed with tracing enabled. The startup and disabled modes produced four and zero trace events respectively on the same resampling test. The comparison baseline is the eight-node implementation. An older attempt at `6232dffb` stopped at the prior blue-despeckle binding assertion and supplied no Quattro comparison.

All 62 macOS change-gate jobs passed. The gate and comparison snapshots had the same tree. Six trials per build against `main` (`9c8c8e90`, three workflow baselines cached) put initial selection, single-photo quality edits, two-photo cache use, eight-photo edits and eight-photo memory pressure within noise for latency and peak memory. Formatting, workspace Clippy, indexes and diff checks passed. Full release, Windows and Linux validation were outside this slice.

**Landed in `c4040642`.** For a manual check switch between the Merrill edges and photograph, and between the Quattro monochrome source and filtered image. Use targeted traces during cleanup. Keep [stateful property testing](./backlog.md) separate.

## Seven-node trials

**Tick on `c4040642`.** Can the existing contracts cover seven more operations and simplify earlier migrations? Four isolated groups exercised the same graph, including inspection, cached siblings and identity operations. The combined proposals cover 36 registered operations, up from 29. The baseline has 29.

**Quattro shading and blue mismatch.** SpatialColorGain, CellGain and PoolSignal each needed the same choice between forwarding an unchanged input and computing a new output. Sharing just that pair of ports removed three local enums and their accessors. The node still decides when to forward. Keep typed sensor IDs between highlight restoration, shading and blue extraction. Convert old IDs at the legacy boundary. BlueMismatch still needs the copy that preserves samples outside its correction runs.

SpatialColorGain already forwarded the buffer for an identity gain. The planner charged for a new image and temporary buffers. On DP2 Quattro, requesting just `shading.rgb` with `noise.rgb` cached gave an additional estimate of 272.2 MiB initially and 68.2 MiB after learning active shading. Declaring the alias made both estimates zero. Active shading stayed at 68.2 MiB after learning. These are planning differences. The GPU already reused the input. Recorded balance → Sunlight → recorded balance matched all 21 image hashes across the filtered and source images before and after shading, shaded and corrected blue, and the photograph.

**ColorDQ and saturation.** Keep camera interpretation in the family. One immutable lookup supplies the ColorDQ key, upload and retained bytes. Saturation needs the matrix and effective protection flag. Changing the initial dimensions changed the old key even though execution replaced those dimensions. Build the uniform with the actual grid at execution. Omitting neutral saturation in recipe construction preserves inspection. Registering it and pruning later exposed `saturation.rgb` because names resolve first.

**Shadow guide and application.** One 128-byte uniform serves both analysis and the horizontal pass. The vertical pass needs a different axis. Two ways to represent the 16-byte guide worked. A four-component shader struct removed indexing code but required separate shader bindings for the guide and RGB. Independent review flagged 21 changed image hashes. Across 191,852,928 final Merrill channel values the largest difference was 0.00001797 on native `rocks-and-tree-shadows.x3f`. Two differences exceeded one 16-bit step. Prefer the original shader with a consuming `Scratch<[T; N]>::flatten` that exposes its scalar elements without copying. It adds a small shared method and preserves the shader arithmetic.

**Merrill NoiseContext.** Both trials published only missing outputs. The straightforward version always ran nine dispatches. In four of nine partial-cache runs only edges were missing. Stopping after the edge map took five dispatches and removed 2,144,352 requested bytes per run at quarter scale, including two uniform uploads. The edge map still needs the bilateral image. Keep that dependency local. Ordinary renders requesting both outputs still take nine dispatches. Preserve the executor’s existing view mapping during this migration.

Independent review identified a gap in NoiseBase. With an 80 × 72 source and half-scale context, both outputs had the expected lengths (17,280 and 5,760 bytes). Substituting a 36 × 40 grid for either 40 × 36 input still ran. Checking both grids against the expected context in the consumer rejected both substitutions and accepted the original pair. No existing recipe produced the invalid connection. Keep the grid test and both partial-hit orders, including a check that edge-only work skips the mean passes. Track whether tile settings overwritten during whole-frame preparation cause avoidable misses. No user edit has demonstrated one.

**Replay.** On M1 Pro Metal, use Sunlight and Standard with `blue-parking-sign.x3f` at its own reduction and the half-scale noise settings from the [Merrill preview tests](../crates/foveonic/src/render/recipes/merrill/preview_test.rs), `rocks-and-tree-shadows.x3f`, DP2 Quattro, sd Quattro and sd Quattro H. In each session request quarter-scale saturation 0.8 → 1 → 0.8. On Merrill enable reconstruction, ColorDQ at gain 1 and shadow neutralization at strength 0.8. Inspect ColorDQ and shadow neutralization together, edit tolerance to 0.4 and switch strength off and back on. Finish each session with native and two overlapping regions, [100, 100, 400, 380] and [152, 196, 452, 476].

**Combined result.** With the original shadow shader, all 51 images across 48 requests matched byte for byte. All views, 1,888 output records and 1,494 execution decisions matched. Photographic dispatches, copies and storage requests matched. The 21 guide runs each used one fewer uniform allocation. Submission counts were unchanged or lower. The separate partial-hit replay verified the shorter edge path.

A short debug screen alternated the baseline, trial, trial and baseline with tracing off. Wait for the GPU after each quarter-scale render without reading back pixels. Alternate saturation 0.75 and 1.15 and cycle shadow tolerance through 0.4, 0.6 and 0.8 on Merrill. Per build, the median of 12 first renders went from 481.5 to 483.8 ms and the median of 60 subsequent renders from 6.903 to 6.906 ms. No material regression stood out. Use release builds for the comparison with main during tock.

**Checks and next action.** Independent review covered both combined designs. The proposed version passed all 855 regular library tests and 28 focused checks including Metal, original files and the grid probe. Four GPU tests in an earlier sandboxed run lacked an adapter and passed with Metal access. The high-resolution Merrill patch sweep passed on the shader alternative. Stopped its broad support-region debug sweep after choosing the original shader. Include both sweeps, the change gate and matched memory and latency checks on the production implementation. The owner approved the combined direction.

### Seven-node implementation

**Tock after `faf1226b`.** The 36 registered operations now include SpatialColorGain, BlueMismatch, ColorDq, Saturation, ShadowNeutralGuide, ShadowNeutralize and NoiseContext. Keep the shadow shader unchanged. Use the generated bindings for the two shadow nodes, spatial gain, ColorDQ and saturation. BlueMismatch keeps the original copy and column scan. NoiseContext shares the existing filter with NoiseBase and has two independently requested outputs.

**Cleanup.** CellGain, PoolSignal and ReduceLayers share the same `Unary` ports with SpatialColorGain. Their own preparations decide when to forward. Always check the planner’s [alias declaration](../docs/architecture/node-memory.md#before-marking-a-node-migrated) alongside the execution path. The cached shading regression runs a writing case before a pass-through. The [grid check](../crates/foveonic/src/graph/contract.rs) compares dimensions and logical bytes against the type’s declared layout. It replaces local byte arithmetic in the shadow, cell gain and pooling paths. See the [follow-up on earlier nodes](#grid-cleanup).

**Keys.** Two legal tile partitions on an 80 × 72 test sensor produced different context keys before execution overwrote the partition. Preparing the single whole-sensor tile before key construction made the keys equal. A filter coefficient change still invalidates them. No ordinary edit was shown to cause that miss. ColorDQ and spatial gain retain their direct table payloads. The ordinary parameter visitor nests each shared key, changing the established key structure. Keep the equivalence and shared-ownership tests with these two exceptions.

**Checks.** Independent review led to a portable ColorDQ test that counts dispatches without requiring GPU timestamp support. All 44 focused release tests passed on Metal, including the high-resolution patch, continuation and support-region sweeps. The [trial replay](#seven-node-trials) matched all 51 images, 1,888 output records, 1,494 execution decisions, 2,354 dispatch labels and 75 copy sizes against `c4040642`. All 3,629 requested allocation sizes matched the selected trial. The 21 fewer allocations than baseline were the shared guide uniforms. The real-photo partial-hit replay matched dispatches and allocation sizes across all nine runs. The separate DP2 balance replay matched all 21 images and the cached-input estimates from the trial. One learned whole-graph peak differed by 35 bytes out of 1.45 GB. The affected identity node still requested zero additional bytes.

**Gate and comparison.** All 62 macOS change-gate jobs passed. The gate and timing runs used the same code snapshot. Formatting, workspace Clippy and documentation checks passed. On the M1 Pro, six trials per build against `main` (`9c8c8e90`, all five baselines cached) put initial selection, single-photo quality edits, two-photo cache use, eight-photo edits and eight-photo memory pressure within the harness’s noise thresholds for latency and peak memory. Initial selection for one photo rose from 265.8 to 277.6 ms. Eight-photo warm edits measured 33.3 and 33.2 ms, with peaks of 1,780.6 and 1,788.7 MiB. These comparisons cover the branch as a whole.

**Owner check.** On DP2 Quattro, switch from recorded white balance to Sunlight and back while inspecting shading. On a Merrill photo, drag shadow color tolerance, toggle the correction, return saturation to neutral and pan at native resolution. Check for stale patches and an unexpected saturation inspection entry at neutral.

### Grid cleanup

ExtractBlue, PhaseGain, BlueRefresh, ColorSharpen and ProportionalSharpen now use the declared layouts to check logical bytes and dimensions. Each node still checks its own parameter geometry. BlueRefresh expects twice the RGB width and height on the blue input.

On Metal, BlueRefresh accepted a 1 × 2 RGB grid in place of 2 × 1. ProportionalSharpen accepted 1 × 5 in place of 5 × 1. The node tests supplied those grids directly. No existing recipe was shown to produce them. Both regressions now pass. Independent review suggested also supplying the correct dimensions with an oversized input. The BlueRefresh test uses its eight blue samples in place of six RGB samples for this case.

**Evidence.** All 17 focused checks passed on Metal. Against `f9201c85`, the [four-camera replay](#quattro-contrast-and-inspection-trials) matched all 53 images, output records, execution decisions, GPU dispatches, storage requests, copies and submissions. The macOS gate passed 36 jobs on the first run. A concurrent prototype build postponed 24 smoke checks and two scenarios exited without a verified result. All 26 passed in isolation on the same snapshot. Finish trial builds before the coordinator starts GUI checks. To check the valid path in the app, switch a Quattro photo between a reduced preview and native size, then pan and change sharpening.

**Release comparison.** On the same snapshot against `main` (`9c8c8e90`), all five workflows were within the harness’s noise thresholds for latency and peak memory on M1 Pro Metal. The comparison used six trials per build and four cached baselines. Eight-photo warm edits measured 33.3 and 33.2 ms. Under memory pressure they measured 74.9 ms for both builds, with peaks of 1,761.1 and 1,779.2 MiB.

## Quattro contrast and inspection trials

**Tick after the grid cleanup.** Six operations would bring registration from 36 to 42. Test the same graph on DP2 Quattro, DP3 Quattro ISO 800, sd Quattro and sd Quattro H. The higher ISO exercises box contrast. The other three exercise the Lab round trip and wavelet contrast.

**SectorColor.** One trial stored the extent in the node, then changed it for reduced previews. Another took the extent from the input and kept only the immutable matrix table in the parameters. The second trial let native and already shaded previews use the same recipe after shading. Removing the camera extent lookup also removed a file validation check. The existing unsupported-version test failed. Separate that check in Quattro calibration and keep it in sector preparation. Check the graph’s actual sector dimensions and bytes across reductions. Let execution validate the inherited grid and supply the uniform. A sector table change must still invalidate the key.

**CodeChannelMap and MaskImage.** Two ways to bind the map’s coefficient pairs worked. A record around each pair needed a shader change. Extending the generator’s existing vector layout check to storage arrays preserved the shader and rejected a padded three-component vector with a 16-byte stride where Rust expected 12. Prefer the stride check. Building the nine pairs directly and storing the 88-byte map inline kept the operation enum at 400 bytes. Keep the mask conversion as a separately requested node. Connect it to the restoration flags and check the logical size of the packed mask before producing a floating image.

**PackedLab and WaveletContrast.** A rewrite may change the meaning of three floats in place. Separate Rust input and output types worked but required two enums, a publication implementation and repeated direction matches. One local kind with RGB and Lab values lets the graph check both directions and the filter between them. Use the destination to choose the conversion. A rewrite can declare different input and output values of that same kind. Keep the checks for equal dimensions and logical bytes. Rewriting still needs the last read or a copy. Keep the manual wavelet dispatches for changing grids and multiple uniforms.

**Admission.** Both private Lab outputs contain three floats per pixel. On a 103 × 75 image with 128 × 128 wavelet padding, cold planning charged 123,600 bytes per Lab output. Even after learning, the first conversion retained that estimate. The exact declaration gave 92,700 bytes for all three outputs both cold and learned. Learned scratch was 112, 131,300 and 112 bytes respectively. With a cached RGB input, requesting RGB alone copied 92,700 bytes. Keeping both intermediates added a second copy. The final-only rerun released each intermediate once. Starting from cached filtered Lab required only the inverse conversion and one copy. Its input stayed retained. Keep this graph test with the migration. A direct allocation calculation cannot exercise cache ownership.

**BoxContrast.** The first trial started a separate profiling group for each pair of dispatches. One four-dispatch group removed the extra shared method. All 69 timestamp labels stayed in order on a quarter-scale ISO 800 render. Timestamp readbacks fell from 49 to 48. The two passes can share a horizontal scratch plane. The first pass writes local RGB scratch and the second writes the published output. Store the two parameter records inline.

**Support at the right edge.** Independent review found a read outside the old halo. With a 64 × 64 input of 1000, passes (7, 1) and (3, 0), and ISO gain 1, changing only (0, 33) to 65000 changed (57, 32) from 1000 to 980 before and after migration. The [horizontal shader](../crates/foveonic/src/nodes/finish/box_contrast_horizontal.wgsl) deliberately reads the first sample of the following row at the last valid center. Keep this arithmetic. Declare full rows with the sum of the radii plus one. A second-pass wrap reaches column zero, which the earlier box leaves unchanged. The extra row is sufficient for both passes.

A second Metal test isolated the last required row. Set (57, 32) to 1096 and use passes (7, 0.2) and (3, 0.1) with ISO gain 8. Raising (0, 43) from 1000 to 65000 moved the output from 1116 to 1117. Raising (0, 44) instead left it at 1116. Keep both cases. This rule describes the node’s supplied grid. Quattro still cuts the regional grid separately. For the unrotated DP3 ISO 800 original, color and monochrome patches at the upper left, middle right and lower right matched the full render byte for byte. Color with sharpening disabled also matched on the 32-pixel margin. No visible crop error was established.

**Replay.** Use Sunlight and Standard in each native session. At quarter scale request the photograph twice, then local contrast and the photograph together. Repeat the two request shapes in monochrome, changing the default mix to [0.2, 0.3, 0.5] on the joint request. Return to color and request sector color on sd Quattro, the recovery mask on sd Quattro H and the photograph elsewhere. Render at native size, then regions [100, 100, 400, 380] in color and monochrome and [152, 196, 452, 476] in color. End with the quarter-scale photograph, also requesting the recovery mask on sd Quattro H.

**Evidence.** The initial combined version, the single profiling group and the full-row variant each matched all 53 image hashes over 44 requests, 1,924 output records and 1,553 execution decisions. The last replay ran without the preliminary allocation probe. After aligning the initial resource number, all 2,556 dispatches and bindings, 120 copies, 4,901 allocation sizes and 804 publications matched. BoxContrast released its first RGB scratch and last uniform in the opposite order. The same buffers were released. The 49 fewer clears on reused storage accounted for 49 fewer submissions. Keep the original whole-grid writes.

**Review.** The combined review led to the cached Lab probe, inherited sector grid check, inline box parameters, one profiling group and the edge test. The reviewer checked the revised rule across all 49 pairs of radii on five grids. A sandboxed run had four unavailable GPU tests which passed with Metal access. The full-row trial passed 862 regular library checks with the disposable probes excluded by name. The single profiling group passed 30 focused checks including DP2 and sd Quattro H regional monochrome, mask inspection and DNG. Repeat them on the integrated implementation with full-row support.

**Timing screen.** In debug builds on M1 Pro Metal, render each of the four photographs at quarter scale and alternate between color and monochrome five times. Wait for GPU completion after each request with profiling and readback disabled. Run the three builds in order, then in reverse.

| Build | Median first render, 8 samples | Median switch, 40 samples |
| --- | ---: | ---: |
| `f9201c85` | 456.4 ms | 64.1 ms |
| Grid cleanup | 457.4 ms | 62.1 ms |
| Six-node trial with full-row support | 447.7 ms | 58.3 ms |

No material regression stood out. The short run and wide spread in mode switches leave the size of any improvement uncertain.

### Quattro contrast and inspection implementation

**Tock on `a75a300e`.** The six operations bring registration from 36 to 42. SectorColor inherits its grid and takes prepared matrices from Quattro. CodeChannelMap binds its nine coefficient pairs directly. The binding generator uses the same vector size calculation for array elements and record fields and checks the shader stride. MaskImage checks the packed byte grid before converting it to floats for inspection.

PackedLab declares both ends of its [rewrite](../docs/architecture/node-memory.md#before-marking-a-node-migrated). Both variants hold three floats per pixel. WaveletContrast keeps the changing dispatch grids local. One lifting step handles both directions and axes. The recipe prepares BoxContrast once at the requested extent. It reuses one horizontal plane across both passes and records four dispatches together. The horizontal read at the right edge still wraps. Its support includes the full width and one extra row.

**Regression checks.** All 41 focused release checks passed on Metal. The 103 × 75 Lab graph reserves 92,700 bytes per output both cold and learned. Keeping both intermediates requested adds one copy. With filtered Lab cached, only the inverse runs. The 64 × 64 box test changes column zero in row 43 and then row 44. Only the first change affects the tested pixel. The separate regional test compares upper left, middle right and lower right crops to the whole image in color, color without sharpening and monochrome.

**Independent review.** Repeating the cold check in one process reproduced a test failure. A shared executor inherited learned costs. The test now creates a fresh engine and passed twice in the same process. The DP3 ISO 800 file has no pinned identity and is portrait. Keep it for optional replay only. The maintained regional check uses the tracked DP2, sets orientation to zero and CaptureISO to 800 in memory, and verifies that BoxContrast ran. The DP2 sector test requires the named output on native and reduced grids. All three revised checks passed.

**Replay against the starting commit and the full-row trial.** The [four-camera sequence](#quattro-contrast-and-inspection-trials) matched 53 image hashes and views across 44 requests, 1,924 output records, 1,553 execution decisions, 2,556 dispatches and bindings, 120 copies, 4,901 allocation sizes and 804 publications. The same buffers were released, with different release order inside the wavelet and box passes. The quarter-scale ISO 800 profile kept all 69 timing labels in order with 48 timestamp readbacks.

Full writes on reused storage avoided 23 clears in SectorColor, 22 in CodeChannelMap, 21 in WaveletContrast and five in BoxContrast. GPU submissions fell from 3,160 to 3,089. The trial already avoided 49 of those clears. Storage, reuse and copy bytes stayed equal.

**Change gate and comparison.** All 62 macOS jobs passed on the first run, including the GPU checks, native smoke tests and scenarios. Workspace Clippy, formatting and documentation checks passed. The rest of the release inventory and other platforms were outside this slice.

The M1 Pro comparison used six trials per build and cached `main` results (`9c8c8e90`) for all five workflows. Initial selection, single-photo Quality edits, two-photo cache use, eight-photo edits and memory pressure were within the harness thresholds for latency and peak memory. Eight-photo edits measured 33.3 ms on main and 33.2 ms here. Under pressure both measured 74.9 ms, with peaks of 1,761.1 and 1,740.1 MiB. Initial single-photo selection measured 12.4 to 14.2 ms slower in the two workflows, below the 20 ms threshold. Track this at the end of migration.

**Owner check.** On a Quattro file, switch between color and monochrome, compare the local contrast output with the photograph and pan to the right edge at native resolution. On sd Quattro H, request the recovery mask separately and with the photograph.

### Classic and Merrill grid cleanup

**Question.** Do earlier rewrites preserve their inputs when shared, and can earlier recipes prepare each grid once? Start from the six Quattro operations. Keep both [ownership checks](../docs/architecture/node-memory.md#before-marking-a-node-migrated) and early inspection. Leave extra clears on reused storage for a separate optimization.

**Merrill repair.** The engine already checks the byte length of the calibrated buffer before granting a rewrite. The original is a separate read. Repair records also depend on the sensor width because their pixel indices are linear. The 64 × 64 complete-camera fixture accepted a 128 × 32 original, two 128 × 32 inputs for 64 × 64 records, and an original with an extra RGB pixel. These were direct node calls. No shipping recipe was seen to supply those grids.

One trial fixed the output to the record dimensions and checked the original against the calibrated grid. The graph would reject a mismatched rewrite, but direct execution still accepted two identically wrong grids. Keeping the output inherited and checking the two inputs against the record grid rejected all three cases. The node uses the existing grid check before taking writable storage. No engine or cache rule changed.

**Classic gain.** One trial constructed the gain from the prepared color transform before adding it to the graph. This forced later work ahead of the point where inspecting color codes can stop. The other trial used the resolved color extent when the recipe actually reached the gain. Keep that order. The route already decides whether to restore gain, so the numerical preparation no longer rechecks the camera flag or patches the native extent for a preview. On the SD9, native 2304 × 1531 became 584 × 400 at quarter scale and 1152 × 776 at half scale, including context. The existing dimension check alone also accepted a 2 × 3 read on a 3 × 2 invocation. Check the bound RGB input against its declared grid.

**Reproduction.** For each of `sd9.x3f` and `glossy-leaves-and-buds.x3f`, open one native session with Sunlight, Standard and reconstruction off. Start at native scale with a joint request. At quarter scale request the photograph twice, then the joint request. End with the photograph at half and native scale. The SD9 joint request is `color.gained-codes` and `final`. For Merrill request `calibration.layers` and `repair.layers`.

**Results.** Both trials and the combined implementation matched the previous six-node build on all 12 requests. All 16 image hashes and views, 172 output records, 154 execution decisions, 241 dispatches and bindings, 291 allocations, 263 submissions and seven copies matched. The native request for both Merrill layers still required a 193,019,904-byte copy to preserve the calibration result. Independent review found no issues. All 31 focused checks passed on Metal, including the original-file inspection, reduced previews, retained-input tests and photographic and DNG brightness checks.

**DNG and change gate.** With the same originals and settings, compare the native DNG base once with reconstruction off and once with the default reconstruction controls enabled. All four base images matched byte for byte, along with 53 node decisions, 329 dispatches and seven copies. This checks the engine output before file encoding. All 62 macOS gate jobs passed on the first run. Native Clippy passed. The remaining release inventory and other platforms were outside this slice.

**Performance.** All five M1 Pro workflows stayed within the harness thresholds for latency and peak memory across six trials per build, using cached `main` results at `9c8c8e90`. Eight-photo warm edits measured 33.3 ms on main and 33.2 ms with the cleanup. Under pressure they measured 74.9 and 75.0 ms, with peaks of 1,761.1 and 1,765.9 MiB. Single-photo initial selection measured 4.2 ms slower on the initial workflow and 13.1 ms slower on the Quality edit workflow. Keep the latter on the end-of-migration watch list.

**Owner check.** On an SD9 photo with reconstruction off, inspect the gained color codes at reduced and native size. On Merrill compare calibrated and repaired layers, then switch back to the photograph.

**Proposed next trials.** Follow the Quattro signal from TwoScaleNoise into RawColorBlend and BlueGuidedReconstruct. Compare what actually has to run when only one output is requested or cached. TwoScaleNoise produces its second output during filtering. ChannelNoise can forward its input. Verify that difference before trying to share code. Keep the native reconstruction wait in place while testing its callers.

## Quattro noise, raw color and reconstruction trials

**Tick on the production code in `e529a039`.** Compare four disposable implementations on Metal. All three operations move their ports, spatial rules and execution into the node. Keep the native reconstruction wait, graph edges, checkpoint policy and learning rule fixed. The choice is how the node obtains storage and how much work to skip when only one result is missing.

| Trial | What changed | What it cost |
| --- | --- | --- |
| Wrap existing calls | The caller supplied a finished GPU buffer. A new method checked its byte length and assigned the output slot. | Preserved work, including unnecessary dispatches. Any same-sized buffer could acquire a port type after the fact. |
| Allocate by port and skip work | Use declared output slots, split same-grid reconstruction into joint and single-output calls, skip filtering where possible. | The noise filter dropped storage it had previously overwritten. At quarter size on DP2, a joint request allocated another 24,385,536 bytes. Raw color added a clear on recycled storage. |
| Return spare storage | Return the last repair plane for the source output. Alternate raw color between one scratch plane and the output. | Recovered the lost plane but kept a second way to obtain an output. |
| Alternate inside each filter | Reuse the two existing conversion planes at both noise scales. Allocate both graph outputs by port. Keep the two-plane raw color path. | No new engine API. The shared conversion needs a caller-supplied destination. |

**Noise.** `noise.source-after` is the result of applying and reversing the first white balance gain. It differed from the input on all five test grids. ChannelNoise can forward its input. TwoScaleNoise cannot. During filtering, convert to YUV in A and classify into B. Convert B back into A, blend into B, range-filter into A and undo gain into B. The guide and mask live through their last reads. Keep the choice of conversion kernel inside the UV helper. The ordinary coarse pass has no consumer for a second copy of the source with gain undone. The adaptive pass uses it. This accounts for the change from 22 to 21 dispatches on DP2 and the unchanged 27 on DP3 at ISO 800.

**Raw color.** Use the recipe’s resolved grid at construction. Neutralization writes scratch, response writes the output, YUV conversion reuses scratch and chroma limiting overwrites the output. At quarter size on DP2 the four passes requested 48,771,072 bytes instead of 97,542,144. Submissions went from six to five. A separate masked entry point let the generated calls drop the dummy RGB binding for a missing packed mask. Both entries share the arithmetic. Keep one implementation of the chroma call for the node and its tests.

**Reconstruction.** The same-grid RGB pass only packs the color input. The residual needs blue processing. Separate entry points made RGB alone one dispatch instead of two at quarter size on DP2. Doubled RGB still needs the signed guide and repaired blue. It can skip the residual filter, but the shared restore kernel still writes both destinations. The existing pipeline declares four inputs even when a particular dispatch reads fewer. In the 44-request replay all 38 reconstruction executions needed both outputs. Of 19 noise executions, 18 needed both and one needed filtered RGB. The selective paths mainly benefit inspection and partial hits.

**Learning after inspection.** From a fresh engine on DP2, hold the inputs, request only the noise source, then both outputs twice. Repeat for reconstruction starting with RGB. Compare predicted output plus temporary bytes with the node's peak. The cost excludes the inputs already held.

| First joint request | Existing forecast / peak (MiB) | Alternating trial forecast / peak (MiB) |
| --- | ---: | ---: |
| Native noise | 412.4 / 350.6 | 185.6 / 314.5 |
| Quarter noise | 143.5 / 126.0 | 69.8 / 118.3 |
| Quarter reconstruction | 46.6 / 38.9 | 31.0 / 38.9 |

The source alone fell to two gain calls. That run taught the engine a small scratch cost for the whole node. The second native joint forecast caught up. There is a separate existing scale issue. After same-grid reconstruction, doubled reconstruction at divisor two was forecast at 159.0 MiB and used 279.2 MiB in the baseline. The alternating trial forecast 135.8 MiB and used 248.2 MiB. These are node measurements. No scheduler failure was demonstrated.

**Reproduction.** With Sunlight, Standard and default reconstruction controls, hold each node's actual parent results. At quarter scale use DP2 Quattro, SD Quattro H and DP3 Quattro ISO 800. Also run DP2 at divisors two and eight with Speed. For each pair request both, second, first, both with first cached, both in reverse order with second cached and both again. Check storage identity on hits. Request raw color once per grid. Treat the unpinned DP3 as exploratory. Run the cold-order probe separately.

For the session replay use the same originals plus SD Quattro. Open one session per photo, normalize Sunlight and Standard with reconstruction controls unset. At quarter scale request the photograph twice, then with local contrast, then monochrome, then monochrome with a 0.2/0.3/0.5 mix and local contrast. Return to color and inspect the recovery mask on SD Quattro H, sector color on SD Quattro and the photograph otherwise. Request native, then [100, 100, 400, 380] in color and monochrome, then [152, 196, 452, 476] in color. Finish at quarter scale with the photograph and, on SD Quattro H, its recovery mask.

**Real edits.** In a separate DP2 quarter-scale session inspect the noise source at chroma/luminance 2/2 and 1/2, then noise RGB. Inspect reconstruction RGB at 1/2 and 1/1, then residual and the photograph at 1/1. Finish at 2/2. The eight images and three nodes' execution and publication decisions matched in the baseline and alternating trial. Each pair of inspections reran its producer and gave identical bytes across the control change. A narrower key alone cannot ensure reuse without retention. Defer that optimization. The GPU profile included the separate RGB and residual entries on DP2 and masked neutralization on SD Quattro H.

**Results.** All four trials matched 105 buffers and views across 65 cases, including cached storage identity and publication. They also matched the 53 replay images, 1,553 execution decisions, 1,924 output records apart from write generations, and 120 copy sizes. The generations changed where noise and raw color reused storage differently. The direct wrapper also matched dispatch bindings and allocations. In the alternating trial, replay dispatches went from 2,556 to 2,542 and submissions from 3,089 to 3,002. Storage requests summed over all renders went from 50.21 GB to 47.29 GB. This sum includes repeated use of the same storage.

Independent review identified the discarded repair plane and redundant clear, then checked the alternating writes. All 32 focused checks passed on Metal, including poisoned recycled buffers, the synthetic LOW grid, mask handling, Tiger regions and original-file previews. On the optional DP3 input one repeated reconstruction peak rose by 4,064,256 bytes. The recycler supplied 12,192,768 bytes for 8,128,512 requested by the scalar filter. Some adaptive noise runs had up to three more submissions for recycled clears. Defer changes to those clears until a separate full-write and poisoned-storage check.

**Timing screen.** Run the five debug builds in forward then reverse order on one Metal host. Use Sunlight, Standard, default reconstruction controls and quarter scale. Per photo and process, discard the first pair, then time five pairs of a color render in a new session and a switch to monochrome. Wait for submitted work without readback. All builds ran the same operations. Medians in milliseconds over ten pairs per photo follow.

| Version | DP2 color | DP2 monochrome | SD H color | SD H monochrome |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 210.1 | 99.2 | 210.0 | 88.5 |
| Wrap existing calls | 206.1 | 101.9 | 210.9 | 89.2 |
| Allocate by port and skip work | 212.8 | 98.6 | 206.6 | 85.1 |
| Return spare storage | 189.9 | 95.3 | 218.6 | 89.0 |
| Alternate inside each filter | 211.3 | 103.0 | 212.0 | 86.7 |

Watch DP2 monochrome in the integrated release comparison. The screen does not establish a speedup. The disposable trials did not run the release change gate or other platforms.

**Agreed tock.** Keep allocation by declared port and alternate the two working planes in each filter. Drop the generic buffer adoption method. Use the working grid when preparing raw color and the generated masked and unmasked calls. Preserve the pre-existing blue reconstruction grid choices and wait. Use shared immutable tables and account for all retained preparation, including the blue filter and spatial weights that the trials left out. Preserve keys across changes to unrelated code.

Keep publishing only requested, missing results. Defer the source-only noise shortcut and the separate single-output reconstruction kernels. They change what the existing learner sees and had no benefit in the ordinary replay. Omit the unused coarse gain reversal. Test both request orders, the real edit sequence and the ordinary replay again on the synthesis. Revisit cheap runs when evaluating estimation after migration. Compare with main before closing the implementation.

### Quattro noise, raw color and reconstruction implementation

**Decision.** Migrate TwoScaleNoise, RawColorBlend and BlueGuidedReconstruct on the existing node contract. The noise prefilter alternates its two conversion planes. Raw color alternates scratch and the declared output. Keep both noise and reconstruction writes on partial requests. Only missing, required outputs reach the graph. The ordinary coarse pass skips its unused inverse gain. Keep the native wait and current admission rule.

**Ownership.** The recipe prepares raw color on its working grid. Sensor RGB connections keep their type through shading, color correction and reconstruction. Only the older region extraction needs to recover those types. A separate generated call handles the packed mask without binding RGB as a dummy mask. The UV helper owns the conversion kernel choice. No new graph or engine API was needed.

The keys share immutable tables with preparation. These keys previously appended each table's bytes directly. The ordinary shared field visitor would nest the table key, changing its identity. Preserve the original parts with `with_shared` and check equality against the previous byte layout. Account for each shared owner once, including either blue filter. Adaptive noise still has a 57,376-byte brightness table and a copy at the start of its combined lookup. Defer changing that layout and the output-specific keys until there is a measured benefit.

**Independent review and focused checks.** Review caught unnecessary conversions to integer IDs, a missing equal-byte mask check and a recycler test that could seed only the first plane. Keep both poisoned planes alive together before returning them to the pool and verify both are reused. The first run passed 48 of 49 checks. The 51 × 27 chroma fixture had no outlier after conversion from RGB, so the test never exercised the clamp. Give it a known outlier and keep the exact comparison. After the fixes the same 50 focused checks passed on both Metal and Linux with the RTX 3090, including partial hits in either order and rejection of the transposed mask. Independent review verified the follow-up. Formatting, native Clippy and the documentation index passed.

**Replay against `2d875190`.** The integrated code repeated the [trials](#quattro-noise-raw-color-and-reconstruction-trials). All 105 single and joint output buffers, 65 publication decisions, 53 session images and eight edited images matched. The 44 session requests preserved 1,553 node decisions, 1,924 output records apart from write generations, and all 120 device copy sizes. The generation changes were confined to raw color and the noise source. Dispatches fell from 2,556 to 2,542, submissions from 3,089 to 3,002 and the cumulative `storage_bytes` counter from 50.21 GB to 47.29 GB across all 44 requests. The counter includes repeated use of the same storage. On the exploratory DP3 sample, five reconstruction runs used 4,064,256 extra bytes at peak. A recycled scalar buffer had that much excess capacity. Some adaptive runs still submitted extra clears.

**Memory.** After inspecting only the noise source, the next native DP2 joint request predicted 376.4 MiB and used 314.5 MiB. The baseline used 350.6 MiB. Deferring the inspection shortcut avoided its 185.6 MiB forecast. The cold source request still predicted 247.4 MiB for a 314.5 MiB peak. Doubled reconstruction after same-grid renders also exceeded its estimate. That reconstruction forecast was 159.0 MiB in both builds. The measured peak fell from 279.2 to 248.2 MiB. Keep those sequences in the post-migration estimation work.

**Release comparisons.** All 62 macOS change gate jobs passed. Compare the integrated code (`81f0a1bb`) with main (`9c8c8e90`) using six trials per workflow. The Mac and the Linux RTX 3090 ran initial selection, one-photo Quality edits, the two-photo cache workflow and eight-photo edits with and without memory pressure. The Linux RTX 3050 ran the two eight-photo workflows. The coordinator classified all comparisons as within noise. Mac comparisons used the coordinator's validated cached baselines. Linux measured both builds in the same run.

| Device | Eight-photo warm edit (ms) | Under pressure (ms) |
| --- | ---: | ---: |
| Mac, Metal | 33.29 → 33.21 | 74.93 → 74.95 |
| RTX 3090, 24 GB | 24.95 → 24.95 | 41.82 → 41.69 |
| RTX 3050, 6 GB | 33.26 → 33.24 | 66.82 → 66.65 |

Only macOS measured whole-process peak. The changes in workflow order were −42.2, −26.2, −4.2, +4.9 and +20.3 MiB. The last was a 1.2% increase under pressure. Initial single-photo selection moved from 265.8 to 277.4 ms. These comparisons include earlier work on the branch. The release inventory and Windows checks remain separate.

**Quattro release timing.** Repeat the [timing screen](#quattro-noise-raw-color-and-reconstruction-trials) against `2d875190` with optimized Metal test binaries. Discard the first attempt. Reusing a Cargo target with an older source archive put the candidate's three-binding neutralization shader into the older four-binding caller. The baseline failed GPU validation. Rebuild the build script from each archive and verify the masked entry is present only in the candidate binary. Use separate target directories for future shader comparisons across archives.

The first three processes per build suggested a 23 ms increase switching to monochrome on SD Quattro H. A second run with eight processes still showed a 13 ms difference across individual samples. Process medians ranged from 55 to 86 ms across both builds in the second run. To separate startup and sustained work, alternate the build order in pairs for six processes per build. Discard two pairs per photo and time ten color and monochrome pairs per process, then collect four separate GPU profiles. The executed operations agreed. Medians of process medians in milliseconds follow.

| Photo | Color | Switch to monochrome |
| --- | ---: | ---: |
| DP2 Quattro | 210.84 → 199.28 | 67.18 → 68.87 |
| SD Quattro H | 187.93 → 176.57 | 56.33 → 57.56 |

The large switch difference did not persist. Both switches still took slightly longer. They run ChannelNoise in place of TwoScaleNoise. On SD H the median RawColorBlend node time went from 8.12 to 9.72 ms. Timing includes waits on preceding GPU work. Keep the switch in future checks without attributing the difference to a particular dispatch.

**Owner check.** Inspect the Quattro noise source and filtered RGB in both orders, switch between reconstruction RGB and residual, then compare a reduced photograph and a native region. On SD Quattro H, include the recovery mask.

### Quattro phase connections and channel noise cleanup

**Tick on `009bcdb5`.** Keep raw inspection available without preparing calibration. Preserve both camera layouts and the regional and DNG routes. ChannelNoise has to return the unmodified input for `noise.source-after` and may filter into `noise.rgb`. A request for the source alone must skip all filtering, including when filtered RGB is already cached.

**Connections.** Directly binding the extraction IDs failed to compile. The same producer supplies raw and calibrated results. Its Rust kinds are `Rgb` and `Blue` in both modes. PhaseGain and BlueRefresh require `CorrectedSensorBlue` and `Sensor`. The graph already knows which variant the producer declared. It rejects an incompatible connection before execution even when the recipe uses an index.

Three working trials used the existing typed cell connection through optional column gain. One kept numeric connections across extraction and reused just the replacement plane in ChannelNoise. Two alternated both planes. In one of those, a helper on the producer took the graph and returned the checked pair. Its only caller was the recipe. The other checked the pair with `graph.output_id` in the fixed-lens branch. Keep the check there and use `bind` for subsequent connections. The interchangeable-lens path goes directly into the older correction operation. Keep its indices. Choose the raw extraction layout together with the source operation. This keeps inspection ahead of all calibration work.

**ChannelNoise.** Each filter reads neighbouring pixels. Replacement writes scratch, chromatic ratio reads scratch and writes the declared RGB output, decorrelation writes back to scratch and the range filter writes RGB. Each pass finishes submitting its reads before a later one overwrites that storage. Passing destinations into both helpers gives the node one place to decide lifetimes. Reusing only the replacement plane kept a separate ratio allocation and needed an explicit drop before requesting RGB. The chromatic ratio tests start the destination with NaNs and check all samples, including the pass-through cases.

| Quarter-scale DP2 joint request | Requested storage (bytes) | Dispatches | Submissions |
| --- | ---: | ---: | ---: |
| Before | 170,698,752 | 7 | 10 |
| Reuse replacement only | 146,313,216 | 7 | 9 |
| Alternate scratch and output | 121,927,680 | 7 | 9 |

**Reproduction.** Repeat the [Quattro trials](#quattro-noise-raw-color-and-reconstruction-trials) on the same five grids. Set Monochrome and noise 2 for the port checks. Hold the parent, request both results, source, RGB, both with RGB cached, both in reverse order with source cached, then both fresh. Compare against the parent and check storage sharing, sizes, views, hashes and publication. Repeat the 44-request session sequence unchanged. The two-process Metal timing screen used the same two photos and settings as the earlier trials with four measured pairs per process after one discarded pair. Run the debug builds in both orders. Median switch times were 102.6 → 100.7 ms on DP2 and 93.5 → 93.3 ms on SD H for the recipe check with alternating buffers. No timing gain established.

**Checks.** All three working trials and the integrated code matched 50 port images across 30 cases and all 53 session images. The replay preserved 1,553 node decisions, 1,924 output observations except write generations, 2,542 dispatches with the same binding roles and 120 copy sizes. The 12 ChannelNoise runs wrote the output twice, once for the ratio and once for the range result. Two shading outputs shared that buffer and reflected the same generation change. This accounts for all 14 changed write generations. Alternating buffers took cumulative session storage requests from 47.29 to 46.30 GB, allocations from 4,775 to 4,751 and submissions from 3,002 to 2,991. The source shared the parent's storage. Source-only work had zero dispatches, storage requests and device copies. The integrated build initially caught a local name shadowing the recipe input. After renaming it, the same 31 focused tests passed on Metal and Linux, including LOW, Tiger, native regions, the raw catalogue and both DNG modes. Independent review found no blocking issues.

**Peak and prediction.** No port case increased the maximum simultaneous live allocation capacity in the host trace. Charges can outlive those allocations until GPU work retires. On DP2 Speed at divisor two with the source cached, live capacity peaked at 105,736,492 bytes in every build. The baseline charged 105,802,344 bytes, then 113,922,688 on repeat. The integrated peak of 122,051,264 includes exactly enough additional bytes for two blue planes, their uniforms and the ratio tables and parameters. That fits a later retirement. The forecast of 113,922,688 missed by 8,128,576 bytes. Conversely, the RGB-only peak on that grid fell from 130,179,696 to 113,922,688 bytes. Keep both cases for the estimator pass. Leave the scheduler, recycler and waits unchanged.

**Integrated validation.** The 62 change gate jobs for `98877593` passed in 745 seconds. Linux ran the Python suites, slow core tests and GUI GPU tests with originals. macOS ran the other 59 jobs. The previous all-Mac gate took 960 seconds, including 194 seconds on those three jobs. The other jobs took a combined 21 seconds less in this run. Formatting, native Clippy and the documentation index passed.

Six trials per workflow against main (`9c8c8e90`) showed no regression by the harness thresholds. The Mac ran initial selection, one-photo Quality edits, the two-photo cache workflow and both eight-photo workflows. Mac eight-photo warm edits measured 33.3 → 32.0 ms and 74.9 → 75.0 ms under memory pressure. Peak memory changed by −6.1 and −23.0 MiB respectively. The largest increase was 20.5 MiB for Quality. The Linux RTX 3050 ran the two eight-photo workflows at 33.3 → 33.3 and 66.8 → 66.7 ms. Only macOS sampled process peaks. The coordinator used validated cached baselines except for the Mac pressure comparison. Windows and the full release inventory were outside this cleanup.

**Owner check.** On a DP Quattro, inspect raw and calibrated RGB and blue, then switch to monochrome and inspect the noise source and filtered image in either order. Compare a native region with the full image.

### Quattro residual RGB and detail

**Trial on `c0122627`.** The two operations read the same reconstruction and gain. Detail also reads a packed mask and a one-pixel neighbourhood. RGB can run without either mask or detail. Preserve the two cache keys. Only adaptive gain and dimensions affect the RGB calculation. Detail depends on dimensions, scale, threshold, mode, mask strength and mask sampling. Keep the native reconstruction wait with the executor and out of the keys.

**Reproduction.** Use the [five Quattro grids and session replay](#quattro-noise-raw-color-and-reconstruction-trials). For each grid, request detail and RGB, RGB alone, then RGB with its original reconstruction. Hold the two reconstruction outputs and the highlight mask in cache. Request detail, RGB, then RGB with detail and the reconstruction. Compare the results with fresh renders and read back the original again. Trace device copies and the profile's forced copies separately.

| Approach | Additional bytes copied by residual RGB | Forced copies reported by residual RGB |
| --- | ---: | ---: |
| Original pair of kernels | 0 | 0 |
| Copy shared inputs and always run in place | 552,462,336 | 0 |
| Typed pair with allocation comparison | 0 | 15 |
| Typed pair with copy reporting at the GPU call | 0 | 0 |

The copy trial called the copy helper inside the old node. The executor did not know the input was eligible for a rewrite. With typed ports the executor knew the input, but inferred a copy from an allocation change. On DP2 at quarter scale, copying and clearing a separate output each took one submission before the dispatch. Only the copy moved 24,385,536 bytes. All three paths produced identical images.

**Implementation.** [Residual RGB](../crates/foveonic/src/nodes/color/residual_finish.rs) declares a rewrite. When the engine cannot transfer exclusive storage, `rewrite_or_output` supplies read-only source and fresh destination bindings. Both kernels write every sample. Detail also covers its entire output, including zeros on the border. Neither separate output needs a clear. The GPU context records an actual copy during ownership acquisition. The executor still identifies why the original had to survive. Keep [the distinction](../docs/specs/render-nodes.md#reading-passing-through-and-rewriting) when migrating other rewrites.

**Checks.** On Metal all 50 images from 30 port requests and all 53 images from 44 session requests matched byte for byte. The replay preserved 1,553 execution decisions, 1,924 output observations apart from write generations, 2,542 dispatches and binding roles, 120 device copy sizes and all four forced-copy records. The allocation sizes matched as a multiset. Skipping 34 detail clears brought submissions from 2,991 to 2,957. The 38 RGB runs in the session used the in-place kernel. The separate port requests exposed the shared path.

A synthetic 12 × 8 mask passed the previous byte check for an 8 × 12 image. The migrated node checks both axes and packed length. Tests cover transposed grids, odd mask row widths and doubled masks. With sharpening disabled on DP2, tracing the executor's wait call showed a native wait with zero or one reconstruction input cached, none with both cached and none in any of the three quarter-scale cases. No wait was added.

Independent review led to separate checks for each key field, the single-output naming convention and a graph test for the false copy report. On Metal 33 focused checks passed and 11 checks passed after review, including the new graph test. The short debug timing screen repeated the preceding cleanup's paired runs. DP2 medians changed from 209.5 to 211.4 ms for color and 100.1 to 103.2 ms for the monochrome switch. SD Quattro H changed from 225.0 to 209.3 and 94.7 to 87.0 ms respectively. No consistent direction.

**Integrated validation.** All 62 gate jobs on `d0059554` passed in 745 seconds. Linux ran the same three jobs as the previous cleanup and all 34 focused checks. macOS ran the remaining 59 gate jobs. Formatting, native Clippy and the documentation index passed. Windows and the full release inventory were outside this tranche.

Six trials per workflow against main (`9c8c8e90`) found no regression by the harness thresholds. The five Mac workflows used validated cached baselines. Eight-photo edits measured 33.3 → 33.2 ms and 74.9 → 75.0 ms under pressure. Peak changes ranged from −43.0 to +9.0 MiB. On the Linux 3050, warm edits measured 33.3 → 33.2 ms. Under pressure the cached comparison showed 66.8 → 74.7 ms. Remeasuring both builds gave 74.7 → 74.9 ms. Only macOS measured process peaks.

**Cleanup pass.** LumaClusters, CameraRepair and the older chroma repairs edit selected locations. They need the original samples at untouched locations. PackedLab writes every code but its kernel reads the destination. A separate-source variant could avoid a copy when inspecting the input. Defer that optimization until retained-input traces show a material cost. Check both conversion directions against the current round trip and measure copied bytes.

**Owner check.** On a DP Quattro request `reconstruction.rgb` and `residual.rgb` together and separately, then compare `reconstruction.detail` at reduced and native resolutions.

### Regional image copies

**Trials.** Both versions moved ImageRegion to typed ports. One asked recipes to specify component counts or mask packing and checked them against the input. The other derived the copy layout from the connected data type. Both rejected a 12 × 8 source supplied to an 8 × 12 crop with an equally sized buffer. The old code accepted it. A 4 × 4 rectangle fit either orientation, so bounds alone could not catch the wrong row stride.

**Implementation.** [Region](../crates/foveonic/src/nodes/finish/image_region.rs) derives the row layout from the port. The existing image description covers RGB and scalar floats. A packed highlight mask must still start on a word boundary, including after rebasing. [One recipe helper](../crates/foveonic/src/render/recipes/mod.rs) connects the five Quattro signals, Merrill monochrome crops, shared framing and the linear color guide. Adaptive tone and tonal ranges use the same copy routine internally. The graph always requests the authored rectangle, so the old test-only path for smaller subrectangles could go.

**Evidence.** Both trials and the integrated change matched the [44-request Quattro replay](#quattro-noise-raw-color-and-reconstruction-implementation). All 53 images, descriptions and views matched. The traces agreed on 1,553 execution decisions, 1,924 output observations excluding write generations, 2,542 dispatches and bindings, 120 copy sizes, four forced copies, 2,957 submissions and the distribution of allocation sizes.

The same 33 focused checks passed on Metal and Linux with the RTX 3090. Metal buffer traces covered framing, Merrill monochrome with and without neighbor pixels and all five Quattro crops. The color editor comparison used matching grids and skipped the guide crop. An isolated probe at quarter scale on `blue-parking-sign.x3f` cut the main view to [2, 3, 1196, 795] and confirmed `color-editor.guide-window` ran. The resulting 1,194 × 792 guide matched the corresponding rows of the 1,200 × 800 render byte for byte.

Independent review prompted direct offset tests for RGB and scalar samples with distinct bit patterns, plus updates to [mask packing](../docs/architecture/flags-and-masks.md) and [pipeline handover](../docs/specs/pipeline-handover.md). Tests also cover an odd-width packed mask, rebasing and rejection of a transposed source.

**Integrated validation.** All 62 jobs passed on `2e8f8ce0` with the same placement as the residual tranche. The first run postponed 28 smoke checks during a concurrent build. All 28 passed when run again on the idle host. Formatting, native Clippy and the documentation index passed. Windows and the full release inventory were outside this tranche.

Six trials per workflow against main (`9c8c8e90`) found no regression by the harness thresholds. Four Mac workflows reused validated baselines. The memory pressure workflow measured both builds. Eight-photo edits measured 33.3 → 33.2 ms and 74.9 → 75.0 ms under pressure. Peak differences ranged from −40.8 to +16.3 MiB. On the Linux 3050 a fresh two-photo comparison measured 309.8 → 321.6 ms for foreground zoom, within the 20 ms noise threshold. Only macOS measured process peaks.

**Owner check.** Compare an off-center Quattro region with the same area of a full render. Repeat for a rotated Merrill monochrome image with noise reduction off and on.

**Follow-up.** [CodeCrop](#codecrop-and-dispatch-grids) samples a rotated grid with fixed-point interpolation. ImageRegion only copies stored samples.

### Shared input grid validation

**Open follow-up.** The [earlier migration](#parallel-migration-implementation) found swapped axes in detail and seed inputs. The residual mask and an ImageRegion source also accepted a transposed grid with the same byte count. These are synthetic failures. There is no evidence of a bad photograph from the supported recipes.

**Reproduction.** In an isolated test build, swap the width and height of the second input in `run_for_test_with_grids` while leaving its bytes and the first input untouched. On Metal, `noise_base_and_luminance_conditioning_keep_sampled_output` accepted a 72 × 80 Ratio base in place of 80 × 72. `gpu_signed_response_matches_scalar_with_adjusted_tone_saturation_and_detail` accepted 1 × 13 detail in place of 13 × 1. Both pixel comparisons passed. Keep explicit rejection tests for the input contract.

[The invocation](../crates/foveonic/src/graph/contract.rs) supplies a grid with each read. Checking it against the expected grid is optional. [The executor](../crates/foveonic/src/render/execute.rs) already compares planned input and output dimensions before transferring ownership for a rewrite. A node that operates at any resolution can [inherit the first input grid](../crates/foveonic-engine/src/lib.rs). A node prepared for a specific grid needs an independent expectation or swapping all inputs together can pass. Validate against the materialized grid after rebasing. Keep the [existing checks](../docs/architecture/node-memory.md) during migration.

**Real grids.** An isolated Metal build traced live typed inputs just before ownership transfer. Across regional Quattro panning, Classic small previews, adaptive HDR panning and Merrill monochrome regions, 2,665 observations covered 45 operation and slot pairs. All observed logical lengths matched their declared layouts. Three slots used a different grid from the first input in 90 observations. BlueRefresh and BlueGuidedReconstruct read doubled blue planes. ResidualDetail read a half-size mask. A shared rule that requires every input to match the first would reject these photographs. This sample covers 34 operations.

**Isolated trials.** Keep the same bytes, swap only the second grid as above and count the calls to `Run::dispatch` inside each operation before rejection. Both unchanged positive tests passed in all three trials.

| Check location | Ratio passes before rejection | SignedPhotographic passes before rejection |
| --- | ---: | ---: |
| At each read where the kernel needs it | 4 | 0 |
| Move checked reads to the start of execution | 0 | 0 |
| Check declared grids while binding the ports | 0 | 0 |

The fifth Ratio kernel is the first to use the base. Moving the reads worked, but the author must remember to do it for every input. Checking while binding also rejected both swaps together with the original invocation extent held fixed. In a graph that inherits from the first input, the inherited grid could change too. Only a prepared expectation can rule that out when the algorithm requires one. The binding experiment used the test helper. It did not exercise graph ownership transfer.

**Coverage gap from review.** The trace missed the optional Quattro preview clipping input. [Its exact declaration](#exact-lengths-for-the-remaining-outputs) now allows shared length checks. Include this path in the trial.

**Next trial.** Evaluate the existing `Geometry::Inherited` and `Geometry::Fixed` choices at binding before taking rewrite ownership. Use the declared data type for logical length. Compare with moving checked reads up front. Include a grid-independent node, an 8 × 12 source presented as 12 × 8, doubled blue, a half-size mask, packed rows, forwarded and rewritten inputs, a rebased crop and a retained source. Test wrong logical lengths. Swap each input alone and both together in a real graph. Check that mistakes fail before dispatch, legitimate mixed resolutions work and old manual checks can go. Keep capacity separate from logical size.

### Exact lengths for the remaining outputs

**Decision.** Retire the 16-byte-per-pixel fallback and the separate estimated length. The [storage match](../crates/foveonic/src/graph.rs) must handle every type. [Planning and allocation](../crates/foveonic/src/render/execute.rs) share the same declaration. Keep the [learning rule](../docs/specs/render-nodes.md#memory) unchanged. Buffer capacity, scratch and admission are still predictions.

| Output | Logical storage |
| --- | --- |
| HighlightEvidence | Eight floats per pooled cell, including padding |
| BrightnessGuide | One float per 2 × 2 block, rounding each axis up. Keep the image grid for regional planning |
| DehazeAnalysis | 32 bytes for the whole result |
| BandEstimates | Three floats per measured offset. The grid spans positions along the axis and blocks over the working tiles. An inactive pass returns one triple |

**Trials.** Seven Metal checks exercised the four layouts. The exact-length trial passed the pixel checks. Seeding scratch at three times the new output size fell short by 175 MiB on a guide and 218 MiB on an active band measurement. Applying the same factor to an RGB input instead overpredicted inactive band scratch by up to 705 MiB in a replay of the logged sizes. Keep the existing first-run allocation hook. Each operation describes the work buffers for its actual mode. No new learning parameters.

**Results.** The same seven checks passed with the local estimates. The first band and clipping scratch predictions matched the traced allocations. Each first guide used 39.53 MiB more than requested. Two requests for 61,440,000 bytes reused buffers with 82,165,760 bytes of capacity each. The graph forecasts covered both guide runs. Keep logical length independent of recycler capacity.

**Review.** Use one grid and byte formula for band measurements and correction. A synthetic reduced Quattro restoration accepted a transposed RGB plane with unchanged length. Check the grids of RGB, clipping evidence and unfiltered RGB through the typed read. A regression test swaps each input separately.

**Metal checks.** The same seven tests on `d7b6df88` and the final code matched 3,080 node starts, 3,307 returns, 12,615 kernel dispatches and binding roles, 18,404 allocation requests and 416 copy lengths in order per test. Ignore allocation IDs and compare logical sizes independently of capacity. Use the directional banding cache switch, whole-frame dehaze analysis, adaptive HDR cold pan, regional Quattro panning, first small Quattro edits, extreme highlight evidence and dehaze patch checks.

In separate builds, read every completed guide and clipping buffer before return. The odd-edge guide, adaptive HDR cold pan, first small Quattro edits, extreme evidence and large-cell evidence tests produced 40 guides and 15 evidence buffers. All 743,900,992 bytes matched. These reads were excluded from timing.

**Transitions to revisit.** On a fresh engine open `blue-parking-sign.x3f` at native resolution with MultiscaleRows, directional banding enabled and all strengths zero. Set the fine column strength to one, then the coarse row strength to one. On another fresh engine set automatic dehaze to 35, switch from Speed to Quality, then set the amount to 25. Compare `FOVEONIC_GPU_MEMORY_LOG` runs with estimates by graph and node. All six image hashes matched `d7b6df88` in the trial. Both versions predicted 389 bytes of scratch for the first active band measurement that needed 246,514,016 bytes. Both predicted 14,621,312 bytes for Quality dehaze that needed about 414 million bytes. These are shared learning histories. No request failed.

The inactive band's old declaration reserved 257,359,872 bytes for a 12-byte result. Removing that overstatement lowered the first graph forecast from 2,918 to 1,838 MiB. The measured peak was 1,985 MiB, including 978 MiB of spare buffers. Delivery is budgeted separately. The first active edit forecast fell from 1,942 to 869 MiB against 684 MiB of additional peak usage. These direct renders measure prediction error. Test actual deferrals and retries separately before changing learning.

**Integrated checks.** All 62 change-gate jobs passed on `64775730`, 59 on macOS and three on Linux. The same 48 focused tests passed on Metal and the Linux RTX 3090. Four unit tests initially failed to initialize Metal in the sandbox. They passed with GPU access, as did the workspace run. Native Clippy passed. Windows and the full release inventory were outside this tranche.

**Performance.** Six trials against main `9c8c8e90` stayed within noise. On macOS, initial selection, one Quality edit, the two-photo cache workflow, eight-photo edits and eight-photo memory pressure had peak memory changes of −42.6, −29.5, −7.5, +9.0 and −10.5 MiB respectively. The harness reused main measurements for all except eight-photo edits. Eight-photo edits took 33.2 → 33.0 ms and 74.9 → 74.9 ms under pressure. On the Linux RTX 3050 the same edits took 33.2 → 33.2 ms and 70.6 → 66.7 ms under pressure. Memory was measured on macOS only.

**Owner check.** Open a Merrill photograph with all directional strengths at zero and enable the fine column control. Pan a Quattro preview with highlight recovery enabled and compare the highlights against the same area of the whole render.

### CodeCrop and dispatch grids

**Trials.** Hold the shader, workgroup, profiling and Q16 sampling map fixed. Test a 29 × 12 source cropped to 25 × 9 and rotated to 9 × 25. Launching over the inherited input with 8 × 8 workgroups covered just 16 rows. The first missing pixel at (0, 16) read as zero instead of (280, 3, 5). An interpolated region also disagreed with its whole render. Both tests passed before migration, with a manual output-sized dispatch and with the generated call over the same output.

**Decision.** [CodeCrop](../crates/foveonic/src/nodes/finish/code_crop.rs) declares a fixed output and dispatches over that same extent. The [generated call](../crates/foveonic/bindings.rs) keeps the binding numbers, access modes and workgroup size in WGSL. The manual alternative repeated four slots and both workgroup dimensions. The ordinary call forwards the inherited grid to the same method. The shader and the invocation's input dimensions stay unchanged.

The input must match both the planned grid and the prepared source, including its logical length. The Quattro recipe still supplies the entire aligned source for a regional crop, preserving its original sampling positions. It connects the crop between sharpening and the optional monochrome channel map by typed handles. Keep the executor's baked view and rotation handling until the view contract moves.

**Identity and review.** The derived key matches the old mapping and shared interpolation table key. The graph can now account for this preparation. The [negative accounting test](../crates/foveonic/src/graph/tests.rs) uses BluePattern while its owner remains unsupported. The [crop tests](../crates/foveonic/src/nodes/finish/code_crop_test.rs) exercise shared accounting, direct quarter turns, regional interpolation, individually transposed planned and actual grids and a short source. Independent review added a known constant channel to the whole versus region comparison so matching blank images fail.

**Metal evidence.** Compare `6ad2de51`, both working trials and the integrated code with `FOVEONIC_GPU_TEST_TRACE=buffers` on `regional_quattro_processing_matches_full_crops_after_fast_overview_and_panning` and `first_small_edits_restart_from_corrected_pools_without_native_gpu_retention`. For each test the same events occurred in order. Together these covered 1,443 node runs including 64 crops, 1,921 input lengths, 9,775 allocation requests, 5,722 dispatches with binding roles, 285 copy sizes and 1,670 returned names. Ignore resource IDs and capacities. The output allocation now carries the port name `crop.rgb`.

On the matched sequence, `FOVEONIC_GPU_MEMORY_LOG` recorded 23 direct crops with 52 scratch bytes and 41 interpolating crops with 16,432 scratch bytes. Both trials matched the starting estimates and measured crop storage. The integrated run also exercised TIFF export, edits, quality changes and fresh renders before the matched sequence. Earlier requests changed learned estimates. The crop allocations still matched.

**Replay.** On the Linux RTX 3090, compare `6ad2de51` and `41886b7f` with the [44-request sequence](#quattro-contrast-and-inspection-trials) on the pinned DP2, DP0, SD and SD H Quattro originals in that order. Substitute DP0 for DP3 and add `crop.rgb` to both requests for local contrast and the photograph on each camera. All 61 image hashes, descriptions and views matched, including eight direct crop results. CodeCrop ran 34 times and reused eight cached outputs on each build. The same 1,597 execution decisions, 1,968 output records excluding write generations and four forced copies occurred in order.

**Focused checks.** Fourteen checks passed on Metal. Nine crop and accounting checks passed again after the review assertion. On the Linux 3090 the same 14 checks plus regional monochrome, color DNG and monochrome DNG passed. Reproduce with `cargo test -p foveonic --lib -- --include-ignored --test-threads=1` and the filters `code_crop::tests`, `cached_unsupported_prepared`, `graph_parameters_share_retained_identity`, `complete_color_photograph_and_tiff`, `photographic_edits_preserve_reconstruction_and_cached_defaults`, `original_fast_previews_match_fresh_renders_through_quality_and_edit_changes`, the two Metal trace tests above, `render::quattro_dng_tests::` and `quattro_monochrome_regional_matches_full`. Use the [originals fixture set](../docs/testing-coverage.md#ignored-rust-test-inventory).

**Integrated checks.** All 62 change-gate jobs passed on `41886b7f` with 59 on macOS and three on Linux. These included native crop and rotation, monochrome capture, the slider matrix and browser checks. Formatting and native Clippy passed. Windows and the full release inventory were outside this tranche.

Six trials per workflow with `coordinate.py compare` against main `9c8c8e90` stayed within noise. The Mac used cached baselines with `--memory` for initial selection, one Quality edit, the two-photo cache workflow, eight-photo edits and eight-photo memory pressure. Peak memory differences ranged from −27.1 to +17.9 MiB. Eight-photo edits measured 33.2 → 33.2 ms and 74.9 → 75.0 ms under pressure. On the Linux 3050 the same edits with `--fresh-base` measured 33.3 → 33.2 ms and 74.9 → 70.7 ms under pressure.

**Owner check.** On a Quattro original compare `crop.rgb` with the photograph's orientation, then pan a corner at native scale. Repeat in monochrome and return to Fit.

### Pooling over logical cells

**Decision.** [PoolSignal and ReduceLayers](../crates/foveonic/src/nodes/sensor/pool.rs) use the same generated call pattern as CodeCrop. The port describes the padded output. The kernel runs once per logical cell and the edge cells fill the halo. A 1024 × 512 input at divisor two gave 512 × 256 cells, 64 × 32 workgroups and a 1024 × 1024 destination. The generated calls and the old unary helper launched the same work. No shader changed.

[The generator](../crates/foveonic/bindings.rs) uses the underlying scalar for atomic storage elements. The active bindings still determine access and the generator checks stride. Packed masks require cleared words for atomic OR. The [pool tests](../crates/foveonic/src/nodes/sensor/pool_test.rs) filled a 1 MiB mask, confirmed reuse and read every byte of the zero flags that followed. Omitting the clear failed. Launching over the destination failed the invocation check with 1,048,576 instead of 131,072. Both shaders return immediately for excess cells, so pixel comparisons alone can miss this work.

**Profiling.** With GPU timing on, the first generated version reserved a query pair even when the input passed through unchanged. Dispatch and submission counts missed this. Delaying the [local trace](../crates/foveonic/src/graph/contract.rs) until its first generated dispatch preserved the old behaviour. The forwarding test failed on the first version and passed after the change. Active signal and mask calls each kept one timing label, one resolve and a 16-byte readback.

**Metal evidence.** Compare `ab530618`, both generated trials and the integrated code with `FOVEONIC_GPU_TEST_TRACE=buffers` and `FOVEONIC_GPU_MEMORY_LOG`. Temporarily log workgroup counts on dispatch and query creation when timing is enabled. Match events within each common test by kernel, binding access, workgroup count and logical bytes, ignoring resource addresses. All 14,207 dispatches matched, including 253 numerical and 79 packed pooling calls. All 158 pooling observations (140 ReduceLayers and 18 PoolSignal) matched with 64 scratch bytes each. The 152 corresponding estimates available also matched.

**Review.** Independent review found two gaps in the maintained tests. Feed coverage and flags the same bytes 1, 2 and 4. Their maximum is 4 and their union is 7. Check the active timing labels as well as the absence of timestamp storage when forwarding. All 41 focused Metal checks passed and all three affected tests passed again after review.

Reproduce with `cargo test -p foveonic --lib -- --include-ignored --test-threads=1` and these filters. The trace comparison uses the first two lines, excluding the separate profiling check.

```text
sensor::pool::tests pooling_tracks_identity_window pooling_cannot_treat_mask_padding inspection_inherits_the_pooled_mask half_scale_graph_pools_packed
pooled_ramps_keep_native row_correction_follows_sensor_pooling classic_small_preview_originals tiger_half_scale_pools first_small_edits_restart_from_corrected
reconstruction_inspection_is_selective_and_retains_signed_detail manual_capture_resolves_on_normal_poll executor_clones_share_one_bounded_capture spatial_color_gain::tests nodes::finish::code_crop::tests parameters_readback_and_timing_report_full_memory
```

**Linux replay.** The same 41 checks passed in release mode on the RTX 3090. Compare `ab530618` and the reviewed snapshot `2af28657` with the [CodeCrop replay](#codecrop-and-dispatch-grids). All 44 requests matched in order, including 61 image hashes and views, 1,597 execution decisions, 1,968 output records and four forced copies. GPU activity matched per request, including 2,741 dispatches and 3,201 submissions in total.

**Integrated checks.** All 62 change-gate jobs passed on `2af28657`, 59 on macOS and three on Linux. Native Clippy and formatting passed. Windows and the full release inventory were outside this tranche.

Six trials per workflow with `coordinate.py compare` against main `9c8c8e90` found no regression. On the Mac with `--memory`, initial selection used 46 MiB less peak memory. The Quality edit, two-photo cache workflow, eight-photo edit and memory pressure stayed within noise. The cache and eight-photo edit comparisons used cached baselines. The RTX 3050 repeated the eight-photo workflows against a fresh build of main. The pressure step took 2.8 ms longer on the Mac and 1.8 ms longer on the 3050. Track this step across tranches. Eight-photo edit times changed by at most 0.1 ms on either machine, including under pressure. The comparison with main includes earlier migrations.

**Cleanup pass.** SpatialColorGain also forwards inputs and uses local timing. Ratio can finish a group before a separate inspection pass. Both use the same execution context. [WaveletContrast](../crates/foveonic/src/nodes/finish/wavelet_contrast.rs) changes grids but also binds a second uniform. Leave that separate. Retain the numerical pool clear for now. To evaluate removing it later, verify every padded cell on reused storage and measure submissions and latency.

**Owner check.** Compare Fast and Quality fit previews of a Quattro photograph with clipped highlights. Inspect recovery flags, pan at native scale, return to Fit and compare with a fresh render.

### Quattro code response

**Trials.** Compare three versions with `5a1965a3` on the [complete code table](../crates/foveonic/src/nodes/finish/code_response.rs), `photographic_edits_preserve_reconstruction_and_cached_defaults` and `the_colour_editor_renders_a_portrait_quattro`. All three passed. The two photographs matched on 431 dispatches, including seven CodeResponse and two LinearCodeResponse calls.

- Two structs sharing a dispatch helper repeated the node contract and retained storage accounting.
- Storing the input kind on a shared node stored the color space twice for linear inputs and required checking the input type to select a label and key.
- Selecting the input kind at compile time kept one color space and one lookup. The local `Codes` trait specifies the port kind, stage label and established key for each input. The graph registers both types through the existing derive.

**Decision.** The [recipe](../crates/foveonic/src/render/recipes/quattro.rs) connects the unsigned input by typed ID and the linear input from the shared edit recipe’s final index. Graph validation checks the color space. Both publish `tone.rgb` at the inherited dimensions. Keep separate operation identities for checkpoints, diagnostics and cache versions. The direct key includes the color space after the tables. The linear key contains only the tables. The [cache](../crates/foveonic/src/interactive.rs) also checks the full output type on both routes.

**Review.** Share the recipe’s authored response preparation after the DNG branch. The [graph test](../crates/foveonic/src/graph/tests.rs) uses Adobe RGB to expose a hard-coded sRGB type or key and counts the 768 KiB table and its owner once across both operations. The node tests cover every integral code, clamping and truncation after linear edits, a transposed grid and short storage. A single input supplies the inherited grid. The transposition test holds the invocation grid fixed and cannot detect a consistent change to both grids. Keep [shared input grid validation](#shared-input-grid-validation) separate.

**Metal evidence.** Run `cargo test -p foveonic --lib -- --include-ignored --test-threads=1` with the following filters and both `FOVEONIC_GPU_TEST_TRACE=buffers` and `FOVEONIC_GPU_MEMORY_LOG`. The first two lines cover the baseline comparison. Match the six photographic tests by name and compare allocation lengths, dispatch order and access, copy sizes and returned ports. Match estimates and runs by graph and node.

```text
code_response::tests sampled_unsigned_appearance_preserves_response_matrix_order linear_code_base_requires_an_explicit_unsigned_code_input complete_color_photograph_and_tiff photographic_edits_preserve_reconstruction_and_cached_defaults
original_fast_previews_match_fresh_renders_through_quality_and_edit_changes regional_quattro_processing_matches_full_crops_after_fast_overview_and_panning the_colour_editor_renders_a_portrait_quattro quattro_monochrome_regional_matches_full
code_responses_share_the_table response_keys_separate_every_input warm_edits_reuse_photo_preparation_and_one_adaptive_basis render::quattro_dng_tests:: graph_parameters_share_retained_identity
```

All 13,539 dispatches matched, including 127 direct and 10 linear lookups. The allocation label changed from `linear photographic response` to the port name `tone.rgb`. With GPU timing enabled the uniform now drops after submission and before resolving timestamps. The same resolve and readback follow. No shader or wait changed.

All 18 focused checks passed on Metal and on the Linux RTX 3090 after review. The broader Metal run added three linear lookups to the 137 matched observations. Adding DNG tests also moved release of a cached 768 KiB table into the earlier DNG run. Trace the allocation back to the previous test before interpreting a release in a shared executor. In the same test order its release matched.

**Inspection replay.** Compare `5a1965a3` and `64087444` on the RTX 3090 with the [CodeCrop replay](#codecrop-and-dispatch-grids). Keep one session per camera. For each original, inspect `tone.rgb` alone after the first color render and in the first monochrome render. On the two combined inspections request `crop.rgb`, `tone.rgb` and `final` with Universal tone, brightness 0.25 and contrast 0.4. Check the [neutral duplicate](#selecting-the-photograph-after-node-migration) before the first render.

Run once with camera tone on the native pans, then with the same Universal adjustments during all three native regions. Assigning brightness alone leaves the camera method active, which clears brightness for rendering. The first sequence ran 34 direct and eight linear responses. The second ran 22 direct and 20 linear responses. Across 88 renders, all 122 returned image hashes and views, 3,446 execution decisions, 4,188 output records, eight forced copies and per-request GPU activity matched.

**Memory.** All 137 estimates and measured runs matched. Each used 16 bytes of scratch. The generic first estimate exceeded measured peak by up to 706,074,608 bytes. Learned estimates ranged from 7,346,218 bytes short to 24,092,589 bytes over, mostly from differences in recycled capacity. Keep these examples for the [estimator review](#predicting-peak-and-returned-storage) after migration.

**Integrated checks.** On `64087444`, 61 of 62 jobs passed on the first run. The macOS background `smoke-scopes` window stopped progressing between waveform and resize on a Merrill photograph. We stopped it after the step deadline. Two isolated retries and a control on `5a1965a3` stalled at the same point. The standard Linux job passed on both builds. The reviewed macOS build also passed the same acceptance scenario in the foreground. The cause of the background stall remains open. Native Clippy, formatting and documentation checks passed. Windows and the full release inventory were outside this tranche.

Six trials per workflow with `coordinate.py compare` against main `9c8c8e90` stayed within noise. The Mac used cached baselines for initial selection, one Quality edit, the two-photo cache workflow and eight-photo edits. The pressure comparison measured both builds again. Peak memory differences across the five workflows ranged from −27.0 to +1.6 MiB. The Mac pressure step took 2.2 ms longer while edits under pressure took 8.0 ms less. On the RTX 3050 with fresh baselines the pressure step took 2.4 ms less. Eight-photo edits changed by −0.3 ms normally and +0.2 ms under pressure. Keep tracking the small Mac pressure-step change.

**Cleanup pass.** [Tone](../crates/foveonic/src/nodes/finish/tone.rs) also uses `ctx.table` for a shared upload. [Signed response](../crates/foveonic/src/nodes/finish/signed_response.rs) passes a slice to `ctx.upload_table` and uploads it each time. Defer changing retention until a comparison measures upload bytes, peak memory and repeated edits. Its fused and split operations read different numbers of inputs, so keep the two port sets.

**Next.** [LinearBrightness and PhotographicTone](../crates/foveonic/src/nodes/finish/photographic/tone.rs) share a parameter layout but have separate kernels on opposite sides of the response. Check their parameter keys and storage windows. Keep the current order of brightness and contrast.

**Owner check.** Inspect `tone.rgb` in a Quattro photograph. Change brightness, switch between monochrome and color, undo the adjustment, and compare the returned photograph with a fresh render.

### Brightness and contrast

**Trials.** Start at `8467f4b9`. Run the photographic node tests, companion branch and evicted checkpoint tests, and `original_output_sections_bypass_edits_without_changing_authored_settings`. All three versions passed 12 tests. The original-file case matched across the trials on 2,704 dispatches including 12 brightness passes. The numerical tests exercised both curves.

- Separate implementations shared a port builder and uniform preparation. They repeated the calls to validate inputs, allocate outputs and bind each kernel.
- A trait on Linear and Mapped selected the shader by RGB kind. It repeated the generated binding signature and made the sample type decide the operation.
- A [local macro](../crates/foveonic/src/nodes/finish/photographic/tone.rs) pairs each typed curve with its existing output name and kernel. Keep one copy of the pointwise port and execution code. The second node needs no extra graph or engine mechanism.

**Cache regression.** Both nodes keyed a prepared width and height they replaced at dispatch. Preparing 7 × 3, 3 × 7 and 70 × 30 produced three keys and identical pixels for a fixed 7 × 3 invocation on Metal. The [recipe test](../crates/foveonic/src/render/recipes/finishing_test.rs) failed for both keys with the old preparation on the native and quarter grids of `blue-parking-sign.x3f`.

Build the uniform at dispatch. Keep the effective amount and luminance weights in the parameter key. Brightness includes exposure and the linear white normalization in those weights. Contrast follows the camera response. Both parameter keys now stay equal across grids. Each edit changes only the expected parameter key. The [complete version](../crates/foveonic/src/interactive.rs) also depends on the input versions, data type and view. Keep the same inspection names, session retention and neutral bypasses.

**Review.** Independent review found that monotonicity alone allowed unchanged pixels. Check four contrast settings at gray 1/16 against the cubic. Exercise brightness together with contrast in the existing overview and native pan test. The three regions matched the full image exactly on Metal. The [node test](../crates/foveonic/src/nodes/finish/photographic_test.rs) runs one preparation at 9 × 3 and 3 × 9, checks the returned length and rejects a mismatched grid or short input. This checks the node against a fixed invocation grid. Keep [validation of the grid itself](#shared-input-grid-validation) separate.

**Trace.** Use the Metal procedure in [Quattro code response](#quattro-code-response) with the first two lines against `8467f4b9` before enabling brightness in the spatial test. The last two lines extend the reviewed checks.

```text
photographic::tests:: companion_branches_share_inputs_but_keep_distinct_edit_identities gpu_shared_finishing_original_color_mono_cache_and_dng gpu_shared_spatial_finishing_matches_full_and_regional_views
gpu_rotated_regions_match_sampled_whole_view original_spatial_edits_bake_same_gain_into_dng_and_keep_appearance_separate photographic_edits_preserve_reconstruction_and_cached_defaults
curve_parameters_follow_edits cached_edit_boundary_does_not_refill_evicted_upstream_checkpoints original_output_sections_bypass_edits_without_changing_authored_settings exposure_edits_reuse_both_smart_grids_and_match_fresh
gpu_tone_method_ignores_inactive_edits_in_the_rendered_result per_output_scale_and_reduced_roi_hint_match_whole_grid structural_identity_ignores_scope_and_keeps_exact_ancestry structural_hash_collision_still_checks_exact_parameters_and_output_roles
```

Across five photographic tests all 38,404 events matched after removing allocation IDs, including 8,394 dispatches and 66 copies. All 18 brightness and 17 contrast runs matched their earlier measurements and estimates. Each used 48 bytes of scratch. The first generic estimates exceeded measured peaks by 490,782,672 and 552,959,952 bytes respectively. Learned differences ranged from 62,177,280 bytes short to 62,180,703 bytes over. Recycled output capacity accounted for up to 62,177,280 bytes of difference in either direction. Keep estimator changes separate.

**Replay.** Compare `8467f4b9` with `cdc1a0f6` on the RTX 3090. Use the [Quattro code response sequence](#quattro-code-response) with Universal tone during the native pans and add `linear.brightness` to both combined inspections. Repeat on `blue-parking-sign.x3f` and `sd15.x3f` with camera defaults, requesting `linear.brightness`, `finish.base` and `final` together and using `final` for the camera-specific inspections. For each camera follow with quarter-scale brightness 0.25 and contrast 0.4, change contrast to 0.2, restore it at native scale, return to quarter scale, halve brightness and restore it.

Across 102 requests, all 135 image hashes and views, 3,596 execution decisions, 4,316 output records, eight forced copies and per-request GPU activity matched. Each contrast-only edit reused `finish.base` and skipped brightness. The SD15 also reused a matching native checkpoint after switching scales. In total brightness ran 59 times and contrast ran 66 times.

**Integrated checks.** All 24 focused checks passed on Metal and the Linux RTX 3090. Native Clippy passed. Six trials against fresh main `9c8c8e90` on the RTX 3050 stayed within noise. Eight-photo edits took about 33 ms normally and 75 ms under pressure on both builds.

All 62 change-gate jobs passed on `cdc1a0f6`. The Mac ran 58. The RTX 3090 ran the Python suites, GUI originals, slow checks and `smoke-scopes`. The Mac also passed `smoke-scopes` in the foreground. The [background stall](#quattro-code-response) remains open. Windows and the full release inventory were outside this tranche.

On the Mac, six trials per workflow with `coordinate.py compare --memory` against the same main stayed within noise. Initial selection, a Quality edit and eight-photo memory pressure used cached baselines. The two-photo slider and cache workflows and eight-photo edits measured both builds again. The slider drag took 151.2 ms on main and 149.7 ms on this branch. Eight-photo warm edits took 33.3 and 33.2 ms. Peak differences ranged from −42.4 to +1.6 MiB.

**Cleanup pass.** [Camera saturation](../crates/foveonic/src/nodes/finish/reference_saturation.rs) and [code response](../crates/foveonic/src/nodes/finish/code_response.rs) already build their dispatch dimensions from the invocation. [SpatialColorGain](../crates/foveonic/src/nodes/color/spatial_color_gain.rs) changes dimensions during preparation and validates them at execution. Keep its real grid dependency. When migrating Color Editor, Advanced Color and Perceptual Grade, check the same initial dimension writes against the key and any consumers before removing them.

**Next.** [Local Contrast](../crates/foveonic/src/nodes/finish/photographic/local_contrast.rs) and [Universal sharpening](../crates/foveonic/src/nodes/finish/photographic/sharpen.rs) also overwrite width and height. Both have genuine scale-dependent support. Separate the overwritten fields from filter stride, radius and axis. Compare edge pixels and trace the last read of each temporary.

**Owner check.** Select Universal tone, change brightness, zoom, pan, adjust contrast and return to Fit. Undo the edits and compare with a fresh render.

### Scale on RGB grids

**Question.** Would giving each grid a scale simplify preparation of spatial filters? Trials used disposable builds of `1e38d663` on Metal. No production change.

**Finding.** The [sensor grid](../crates/foveonic/src/render/scale.rs) already carries the working divisor. [Quattro](../crates/foveonic/src/render/recipes/quattro.rs) can also resize before the shared RGB edits. For a 678 × 452 output at quarter working scale, DP2 Quattro ran the filters at one eighth. Merrill ran them at one quarter and resized later. The divisor for the next guide reduction depends on the working scales. Filter radii depend on the RGB sampling. The native coordinate map places the samples.

| Trial | Result |
| --- | --- |
| Derive sampling from the coordinate map | On a native DP2 pan, 1 became 1.0001984. Rounding up increased sharpening support from 7 to 8 pixels. Storage grew from 602 × 506 to 606 × 508. Ten image hashes changed, including four changes in geometry. |
| Inherit working scale in the graph and use its reciprocal for filters | Twelve resized Quattro images changed. On the 678 × 452 case guide radius rose from 48 to 96 and Local Contrast support from 20 to 34. |
| Carry working scale and camera sampling in the recipe | Matched the baseline. [`WholePhoto::pooled`](../crates/foveonic/src/render/recipes/linear_edits.rs) could take a target scale and compute the reduction once for four callers across Adaptive Tone, Tonal Ranges and Dehaze. |
| Propagate both values on graph outputs | Also matched. Duplicated the executor’s inheritance rules and increased the size of each graph output from 144 to 160 bytes in this build. |

**Node interface.** A further recipe trial grouped RGB extent, valid bounds and sampling. Adaptive Tone could take one grid each for the main image, application guide and analysis guide. In 15 invocations the three inputs were native, half and eighth scale together. Independent review found that Adaptive Tone still validates the main geometry twice. Try constructing it once at the RGB handover and using the same preparation for guides. Local Contrast and Universal sharpening ignored bounds. Once their overwritten dimensions move to dispatch, pass just the sampling they use.

**Proposal.** Apply the [sampling rule for shared RGB edits](../docs/specs/render-nodes.md#one-node-one-place) during the next spatial migrations. Let whole-photo pooling derive its divisor and update sampling along with bounds and mapping. Keep sensor component reductions separate. This leaves the [per-output declaration](#working-scale-and-view-mapping) open. The graph trials applied the same rule to every output of an operation. They did not exercise independent port declarations or imported rendered inputs.

**Replay.** Start a session on each of `dp2-quattro`, `dp0-quattro`, `sd-quattro-h`, `blue-parking-sign`, `sd15` and `sd-quattro` X3F originals. From normalized family defaults enable Universal tone, Local Contrast 0.35, Universal sharpening 0.55 at radius 2 and shadows 0.2. Request final at working divisors `4 4 2 1 1 1 4 8 4 4 1 4`. Count requests from one.

- Raise sharpening to 0.8 on request 2 alone. On 4 and 5 request native regions `[100,100,420,340]` and `[163,125,483,365]`. Classic falls back to the whole image.
- Use Speed and Natural response on 4–6 and 12. Use Speed also on 11. Add both filter outputs on 7 and switch to monochrome on 8 alone.
- Set output sizes on 9–11 to 678 × 452, 511 × 337 and 507 × 311 respectively.

**Evidence.** The recipe, graph with both values and node interface trials each matched all 84 image hashes and views, 3,322 execution decisions, 3,860 output records including cache availability, 12 forced copies, output byte counts and GPU activity across 72 requests each. The hashes cover returned storage. We did not measure the visual magnitude of differences in rejected trials.

All 14 focused checks passed on the node interface trial. Run the nine Adaptive Tone tests plus `gpu_shared_spatial_finishing_matches_full_and_regional_views`, `original_adaptive_tone_reuses_profile_analysis_and_replays_every_working_grid`, `original_dehaze_shares_whole_frame_analysis_with_fast_and_regional_correction`, `scaled_color_guides_match_fresh_edits_and_native_inspection_remains_explicit` and `working_scale_survives_output_views_monochrome_and_inspection`. These cover active Dehaze and Color Editor separately from the replay.

**Limits.** In all three matching trials and a second baseline run, scratch for the traced filters varied by at most 320 bytes per run. Only `TwoScaleNoise` varied by more than 1 KiB. The unchanged baseline alone varied by up to 21.8 MiB there. These debug runs establish neither peak memory nor latency equivalence. Compare release builds before landing.

### Delivery sizing

**Decision.** [Resize for delivery last](../docs/specs/processing-graphs.md#regional-demand). Classic, Merrill and Quattro use power-of-two sensor reductions for previews. The camera owns its real image frame and photograph window. Preserve the exposed margin on Merrill and the intrinsic sampling in Quattro’s `CodeCrop`. Keep [native Quality exports](../docs/specs/small-previews.md). Choosing the coarsest working grid that still covers the composed delivery on both axes is a separate speed experiment.

**Trials.** On `1e38d663`, Quattro applied explicit sizes in `CodeCrop`. Reduced Classic and Merrill applied them after shared spatial edits but before tone response. Clearing the size in effective recipe settings left those paths in place. Removing them eliminates `ResampleRgb`, the handover resize and grid parameters used only for delivery. The [export graph](../crates/foveonic/src/render.rs) already resizes the composed photograph during encoding. Resizing across a nonlinear response can change earlier sized exports beyond rounding.

**Replay.** Use one Metal session per original on `dp2-quattro`, `blue-parking-sign`, `sd15` and `dp0-quattro`. For each working divisor in `4 1 2 8`, start with normalized family defaults. Use monochrome at 8. Except at 2, enable Universal tone with Local Contrast 0.35 and Universal sharpening 0.55 at radius 2. Render final unsized, then at 511 × 337, 678 × 452, 511 × 337 again, 257 × 199 with a quarter turn and crop `[0.1,0.2,0.8,0.9]`, then unsized. Compare storage against a fresh unsized render. Apply each composition and size to that completed image and compare its encoded bytes with the session result. Trace execution, cache flags and dispatch counts before encoding.

**Review.** A Quattro request combining native detail with a delivery size failed with an invalid region. Use the common whole-photo fallback. The [reservation](../crates/foveonic/src/render/driver.rs) covers one full-precision display view and both uniforms. Compare it with the actual delivered texture for shrinking, enlargement and sensor inspection. A 600 × 400 delivery request leaves the Tiger recovery mask at 3328 × 2240. This check does not measure export peak memory.

**Checks.** All 22 focused Metal checks passed. The three new regressions cover unchanged working pixels and final encoding across families, a native patch combined with a delivery size, and reservation against a materialized view. Independent review found the mixed request and the reservation errors. Reproduced each before fixing it. Follow up separately on whether a whole-photo fallback can displace a genuine patch’s restart inputs when cache settlement reads the original request.

**Integrated checks.** Workspace tests, native Clippy, formatting and documentation checks passed. Six Mac trials per workflow using `coordinate.py compare --memory` on snapshot `40c34daf` against main `9c8c8e90` were within noise. Two-photo foreground zoom took 315.2 ms on main and 333.7 ms here, with peak memory down 3.5 MiB. Single-photo warm Quality editing took 16.6 and 16.7 ms with peak memory down 41.7 MiB against a cached baseline. The comparison covers interaction. Export timing, the full ignored inventory and GUI release checks remain unmeasured in this slice.

**Cache coverage.** Nine focused checks passed after review. On each family at quarter scale, `whole_photo_delivery_preserves_photographic_cache_versions` checks the delivered view and destination while comparing each named output’s version in the same cache across crop, quarter turn, straightening, size and destination changes. Exposure changes the versions. This lets retention and dispatch counts vary. Encoder options enter after photographic processing.

**Owner check.** Export the same Quattro edit at native size and two smaller sizes. Look at edges and local contrast after scaling the completed photo to each smaller size. Native output should stay unchanged. A previously sized export may look different.

### Spatial filter trials

**Decision.** Migrate Local Contrast and Universal sharpening together. Share the typed RGB port pair with the curves. Let the two filters own their support rules and generated dispatches. Preserve family sampling, whole input storage on the supplied grid and the existing no-clear allocation for fully overwritten temporary planes. Keep the [grid checks](#binding-input-grids) as a separate decision.

**Scratch initialization.** Apply [explicit choices at their owner](../docs/architecture/principles.md#make-meaningful-choices-explicit-at-their-owner). Keep one `scratch_plane` method with a required `InitialContents` argument. Use `Zeroed` or `Unspecified` to describe what the allocator guarantees. Review every existing caller when the signature changes. Verify any use of `Unspecified` with dirty recycled storage.

**Evidence.** On Metal at `7c7ef74b`, repeat the [six-original replay](#scale-on-rgb-grids) after [delivery sizing](#delivery-sizing). Across 72 requests the typed trial matched all 84 returned images and views, 3,318 execution decisions, 3,856 output observations, 12 forced copies and 1,239 measured output lengths.

- Prepare the Merrill recipe for the whole photo and the native region `[400,400,820,670]` with both filters active. Use `Engine::prepare_recipe` so the second build includes actual patch storage. Calling the family builder alone produced two full grids. Both old parameter keys changed with the prepared dimensions. Both typed keys stayed equal across those grids and changed at quarter scale. Input ancestry still distinguishes the two images.
- Local Contrast prepared its six integer strides once for both support and execution. Sharpening used its effective sigma, including the 0.3 minimum. Dispatches got width and height from their actual input. This removed recipe writes to shader uniforms and the two manual execution branches. The derive trial let fixed arrays satisfying `Pod` use the existing scalar visitor.
- Using reciprocal working scale everywhere also passed the replay. Its eighth-scale case used monochrome at radius 2, where the sigma floor hides small changes. Repeat in color on DP2 Quattro at one eighth. The 678 × 451 grid gives 451 / 3616 under current sampling. Using 1 / 8 matched at radius 2. At radius 4, Local Contrast matched but 19,773 of 917,334 encoded RGB samples changed, by up to 54 of 65,535 levels. Decide separately whether to correct this tuning.

**Storage.** The typed scratch helper cleared recycled buffers. Dispatch counts matched but 50 requests added 186 submissions. Both shaders write all scratch samples before reading them. Reusing the existing full-overwrite allocation removed those clears. Seed output and scratch planes with NaNs and compare with cold output. The first 171 × 131 trial missed the recycler’s 1 MiB minimum. At 529 × 501 each filter reused all 6,360,696 bytes, matched cold pixels and submitted exactly one command per dispatch. Share the plane size calculation. Keep clearing for partial writes. Defer testing reuse of sharpening’s brightness plane for the second blur and earlier release of horizontal scratch until after migration.

**Windows.** Combining full-overwrite allocation with binding checks and `Window::Keeps` changed two stored Merrill patches. All 70 other requests matched GPU activity. One of 18 focused checks failed because compact upstream storage violated the existing whole-input expectation. In a separate paired replay of requests 4–6 the visible 320 × 240 crops and subsequent whole photograph matched. Each pan added two submissions and about 7.3 MB of device copies. Keep `Window::Whole` for these nodes. The camera still prepares a regional buffer for native pans.

**Timing screen.** Alternate old and typed filters on Metal for ten pairs of eight consecutive runs. Use RGB channel values `((37 * i) % 200) / 100` in floating point, the replay filter settings and one wait after each batch. Discard two warmups. Median per pair of filters at 1356 × 904 quarter scale was 6.37 ms before and 6.39 ms after. At 524 × 594 native it was 6.00 and 5.89 ms. Both paths submitted 144 dispatches in 144 submissions per batch with identical output and reuse. These isolated debug measurements leave release workflow timing and peak memory for the integrated change.

### Spatial filter implementation

Local Contrast and Universal sharpening now share input validation and typed RGB ports with Brightness and Contrast. The filters declare how many extra pixels they need while keeping the supplied grid whole. Family code supplies the existing sampling ratio. Local Contrast uses its six strides for both support and execution. Sharpening uses the clamped sigma. Only dispatch uniforms contain width and height. The graph still checks actual geometry before reuse.

All eight earlier scratch requests keep their zeroing guarantee. Five fully written planes use `InitialContents::Unspecified`. The [node guidance](../crates/foveonic/src/nodes/AGENTS.md) records how to test that choice. No change to WGSL, camera sampling, cache retention or shared grid validation.

**Independent review.** Check the gain count against the stride count at compile time so a shorter table cannot silently shorten the loop. Both spatial filters now have to produce finite, distinct results on the same asymmetric samples arranged as 9 × 3 and 3 × 9. The two pointwise curves must produce identical results. The key test covers the DP2 Quattro eighth-scale case, including the sigma floor, changed brightness units and changed contrast amount. Keep sharpening’s extra support pixel for now. The extrema clamp reads the source directly, so measure whether dropping that extra pixel is safe after migration.

**Focused checks.** All 40 selected Metal and CPU checks passed, including the formerly failing patch-key case, partial renders, original-file DNG and cache behavior, GPU timestamps and dirty scratch. The three affected GPU checks passed again after review. Run the photographic module’s tests with ignored checks enabled, plus `spatial_parameters_distinguish_sampling_from_patch_dimensions` and `local_contrast_keeps_its_preceding_adaptive_and_hdr_work_whole`.

**Integrated evidence.** The [six-original replay](#scale-on-rgb-grids) against `7c7ef74b` matched all 84 images byte for byte, their views, 3,318 node execution decisions, 3,856 output records, 1,239 output lengths, 12 forced copies and all 72 GPU activity summaries. Graph output and node sizes stayed at 144 and 448 bytes. Recorded peak scratch varied by up to 192 bytes for Local Contrast and 96 bytes for sharpening. The only operation varying by more than 1 KiB was TwoScaleNoise, by up to 22.7 MiB. The [earlier unchanged baseline](#scale-on-rgb-grids) also showed this variability.

**Direct timing.** Repeat the [alternating filter screen](#spatial-filter-trials) on the integrated code with both filters enabled. Median per pair at 1356 × 904 went from 5.94 to 5.85 ms. At 524 × 594 it went from 5.63 to 5.69 ms. Pixels, reused bytes and the 144 dispatches and submissions per batch matched. No device copies. The small timing differences moved in the opposite direction from the trial.

**Workspace.** All 1,703 enabled tests passed with Metal. The initial sandboxed run failed four white-balance tests at adapter initialization. Native workspace Clippy passed with the existing vendor warning.

**Release comparison.** On the trusted Mac, compare snapshot `80ea91a0` against main `9c8c8e90` with `--trials 6 --memory --workflow latency-cache-workflow-2 --workflow latency-warm-edit-quality-1`. Both workflows fell within noise for latency and peak memory. Warm edits measured 16.6 ms on both builds. Peak memory went from 1,629.2 to 1,623.8 MiB in the cache workflow and from 1,153.0 to 1,117.4 MiB for warm editing. The coordinator reused the warm-edit baseline. These workflows measure the branch as a whole. The direct timing screen exercises both filters explicitly.

### Binding input grids

Extend the [input grid cases](#shared-input-grid-validation) through the real executor. In a test graph feed Residual RGB cached 8 × 12 RGB and gain inputs, keep their bytes and transpose the description of either or both. Repeat with the planned grids transposed too. These are injected failures. No supported photograph is known to produce them.

- The current executor dispatched with a transposed cached RGB input. Comparing each materialized input against its planned grid and logical length caught the three description mismatches. With the plan also transposed, the operation caught the errors after the executor took or shared the rewrite buffer. It made no GPU copy or dispatch in these three cases.
- Checking input declarations during handle binding with a single required invocation extent rejected all six bad cases before taking the rewrite buffer. Both valid controls ran. Ratio and SignedPhotographic also rejected all injected transposes before dispatch. Twelve focused checks passed, including optional clipping, rewrites and regional pixels. Separate trials covered doubled blue, half-size masks, packed rows and cropped inputs.
- Independent review caught misleading diagnostics when the last failed comparison blamed a valid secondary input. In the next trial check the prepared extent first, inherit it by default and specify different grids only where needed. Avoid repeating the same expectation in each input and execution. Check coverage before deleting local checks. A shape check cannot distinguish two interchanged sources with identical types and grids. Retain asymmetric pixel tests.

### Input binding implementation

Binding compares each declared input with its planned and stored dimensions and exact logical length. A node prepared for a specific grid states it once. The doubled blue plane and half-size detail mask declare their own grids. Only a successful binding supplies the ports used for execution. The executor then transfers a rewrite buffer. Reads carry the typed buffer without another copy of its dimensions. The checks apply to typed operations as they migrate.

The regression test injects transposed descriptions into the cached RGB and gain inputs of Residual RGB, separately and together. On `6a49eeb0` the RGB-only swap dispatched. The valid pair must still dispatch once. A mismatch must identify the first wrong input and submit no dispatch or copy. The previous [binding trials](#binding-input-grids) explain the limits of plan checks alone.

Independent review found two GPU assertions tied to the old messages. Both failed before updating the expected diagnostics. The cached-input regression now also checks that rejection leaves the RGB slot populated. Column and local NoiseBase tests use the same compact grid calculation as production. All 81 focused checks passed on Metal, including the untyped banding path and the compact sensor allocation test. The next tranche checks this change together with nine new users of input binding.

### Nine-operation migration

Three groups started from `6a49eeb0` in separate copies. They migrated nine operations and split out one scalar mask operation. Of 117 operation variants, 65 now use `#[node]`. Keep the remaining 52 separate from the later graph-wide cleanup.

**Signed sensor data.** SignedRepair and SignedDespeckle use the same ordered copy and typed bindings. Active repair preserves both the original and the ordered result. The sweep needs one dispatch per batch of up to 32 rows. Both a trait method and setting the local trace count inside the sweep recorded three batches with three workgroups each on a 401 × 71 input. Setting the count where the loop already computes it keeps that calculation local. Classic interprets the shutter threshold and converts RedSharpen strength once before reading any weights for RedDetail.

**Smoothing and optical correction.** ChromaSmooth and CodeChromaSmooth share preparation and lookup tables. Their input types select different support rules and dispatch sequences. Recursive smoothing on 513 × 263 needed 2,127,492 bytes of storage with two smaller scratch grids. Allocating both on the whole grid used 4,857,084 bytes. Keeping the explicit grids matched output bytes and GPU activity in 25 paired cases including PurpleFringe. Match the order of the cases too. A different order changed which reused allocations needed clears.

**Photographic edits.** LinearColorEditor, AdvancedColor and PerceptualGrade build shader dimensions at execution. Changing the recipe crop used to change their keys even when dispatch replaced the dimensions. A regional test reproduced this before migration. PerceptualMask uses the same kernel and keys the weights and selected band independently of colour adjustments. Test regional edits separately from mask inspection because inspection selects the whole image. Recursive uniform checks and parallel arrays both passed 26 focused tests. Checking nested records preserves the shader and the 1,632-byte Advanced Color layout without three extra field mappings.

**Review.** Keep typed output IDs through adjacent migrated stages, including optional PurpleFringe before highlight restoration and both Classic smoothing paths. The first implementation still copied an empty repair and dispatched a dummy record. Two regressions caught that work and the missed graph identity. Empty repairs and sweeps too small to have an interior now pass through on a matching grid. A mismatch still reaches binding and fails before dispatch. The separate [inspection checkpoint issue](#inspection-checkpoints) also affects this case.

**Metal checks.** The first combined run passed 72 checks. After review, 80 passed including both empty-repair regressions and the Classic preview sweep at divisors 2, 4, 8 and 16. Compare the combined work with `6a49eeb0`. For each of seven Classic, two Quattro and one Merrill original, render five quarter-scale edits, an eighth-scale monochrome view and two native regions in one session. Include all three mask outputs with the fifth edit. All 110 images matched byte for byte, including their names, descriptions and views. Across 80 requests all 3,160 output observations, 2,762 execution decisions, 957 returned capacities and 80 GPU activity summaries matched after accounting for the new mask operation name. Every request retained the same bytes. Individual scratch measurements varied by up to 352 bytes for these nodes. Whole-graph peak differences ranged from −56.7 to +3.1 MiB.

**Inspection.** The first supplemental probe asked for recursive smoothing with filtering disabled and was stopped. Enable reconstruction and use SD9 and SD10 for both smoothing stages and RedDetail. Check the signed repairs on DP1 and those two originals, and PurpleFringe with its input on DP1 Quattro. Request masks alone, change saturation and clipping, then compare combined and mask-only requests with fresh sessions across three families. Include six SD9 requests with an empty defect list supplied in memory. All 93 returned images across 33 requests matched the previous build, including the aliased names. Mask outputs ran again in both builds. The new key alone does not cause retention.

**Checkpoint cost.** On that empty input, opening `repair.layers` saved one dispatch and a 42,329,088-byte copy. Repeating it ran calibration again, five dispatches in place of one. Adding calibration and despeckle cost 57 dispatches in place of 53 the first time and 52 on both builds next time. Subsequent final requests used the same 87 then one. Held bytes matched throughout. Keep this case with the checkpoint work. Do not require an empty stage to allocate an image just to change which input the cache holds.

**Estimation.** All ten migrated kinds ran in the 80-request replay. Across 256 measured runs the largest underestimate of returned capacity plus scratch remained 21,620,736 bytes for PurpleFringe on the first DP1 Quattro native region. The largest excess was 173,408,032 bytes for the first DP1 SignedDespeckle, 64 bytes less than before. Keep model selection with the post-migration work.

**Integrated checks.** All 1,704 enabled workspace tests passed. The five focused identity and binding tests passed again after sharing the GPU fixture. Clippy found one RGB iteration in the PurpleFringe test. Both affected tests and workspace Clippy passed after the fix. Formatting and the documentation index passed. The full ignored and native GUI suites remain for the broader gate.

**Release comparison.** Compare the same production code against `9c8c8e90` over six trials per workflow. The first Mac run failed to launch the baseline during an Xcode installation. The retry with a fresh baseline and the Linux run both classified the two-photo cache workflow and the one-photo Quality edit within noise. Warm edits measured 16.7 to 16.6 ms on both hosts. On Metal, peak process memory measured 1,629.6 to 1,629.3 MiB for the cache workflow and 1,157.2 to 1,117.6 MiB for the edit. Both fell within the comparison’s noise criteria. The original-file replays above cover operations that the timing workflows can skip.

**Deferred.** Check whether Color Editor can share its three identical uniform uploads. Measure dirty reuse before removing clears from the editors or a fully copied repair output. Revisit Basic Color Editor identity on Advanced-only requests with the other inspection and checkpoint cases. These optimizations do not change how to connect a node.

### Automatic profiling

**Tick at `01ca4a18`.** Disposable release builds on Metal tested the [diagnostic event boundary](../docs/specs/performance-diagnostics.md#instrumentation-and-capture). The engine can observe dispatches without asking authors to predict their count. The automatic trials removed 38 fixed declarations, SignedDespeckle’s variable reservation, Ratio’s explicit flush and ColorField’s manual query groups. Some older helpers still took inert trace arguments. No production code changed.

One round requested `despeckle.layers` on sd9, `detail.raw-ratio` on blue-parking-sign and `highlight.layers` with LocalGradient and Faithful on sunlit-red-flower. The harness compared submitted work in order with Perfetto events by task, node, submission and kernel, including repeats. RedDetail’s disabled path shared its input and added no dispatch, submission or resolve. The four artifact hashes from the last round of each run matched the control.

| Timestamp storage | Timed dispatches of 2,521 | Resolve readbacks | Peak pending groups |
| --- | ---: | ---: | ---: |
| Existing manual grouping | 2,521 | 71 | 4 |
| One query set per dispatch | 1,231 | 1,231 | 32 |
| One set per submission | 2,521 | 260 | 11 |
| Shared within a node, room for 64 passes or the next batch if larger | 2,521 | 57 | 3 |

The per-dispatch trial exhausted the device’s 32 pending groups inside ColorField. Both grouping strategies kept batches intact. As today, GPU timestamps split a timed ColorField batch into compute passes within its submission. Ordinary rendering keeps the single pass. Four more rounds each with manual and node grouping matched all 10,084 dispatches. Metal intervals overlapped within one submission. Comparing in emission order confirmed the encoded order where sorting by GPU start tick failed.

**Regression screen.** With recording off, control and automatic builds ran in ABBA order with one warmup and six measured rounds per process. Median summed render and settlement time for 12 rounds each was 992.8 ms for control (958–1,060) and 980.5 ms for automatic (966–1,010). GPU activity counters matched, including 315 work submissions, 40 algorithm readbacks and zero timestamp resolves per round. Scheduler cost tables populated in both builds. The ledger counted 135 versus 140 tick and submitted-work waits across the 12 rounds. These counts exclude admission and mapping. Two separate memory runs matched graph peak and held bytes. SignedDespeckle scratch varied by hundreds of bytes. Four recorded rounds per build took medians of 1,074 and 1,065 ms, including a test observer at submission. These serial trials include forced settlement and a final drain for recording. GUI pacing, concurrent requests, full wait attribution and process memory remain unverified.

**What independent review exposed.**

- The existing [node report](../scripts/profiling/trace_analysis.py) counted only 217 launches and included 57 diagnostic submissions in its 372 submissions. Emitting a dispatch observation for each batched kernel and excluding diagnostic submissions restored 2,521 launches and 315 work submissions.
- Forcing the first query allocation to fail preserved the photograph. FixedPointCalibration launched five kernels and timed four. The existing query report marked all 58 groups resolved and the capture complete. A genuine empty group can also resolve with zero passes. Record allocation failure and compare observed launches with available timings before ranking costs.
- The synchronous headless profiler excluded three sensor widening dispatches. A separate in-memory consumer of the same async results matched all 2,521 kernels by graph node, order and submission grouping with Perfetto off. It used existing wall observations, test-only global state and a final drain. This proves the data is available. It does not establish report parity or safe ownership across requests.
- [Summary](../scripts/profiling/summarize.py), [smoothness](../scripts/profiling/smoothness.py), [ColorField](../scripts/color_field_report.py) and [checkpoint](../scripts/profiling/checkpoints.py) reports still consume aggregate profiles. Checkpoint analysis needs graph ancestry, boundary memory and unique timing membership. ColorField reuses seven solver kernels across brightness and color. Kernel identity alone loses the distinction.

**Tock.** Nodes issue the work. The [GPU context](../crates/foveonic/src/gpu/context.rs) groups timestamps lazily for 64 passes or the next whole batch. It closes the final group when execution finishes. A dispatch carries a kernel, grid, device clock, submission and index within the batch. ColorField also names the solver stage so a reused kernel keeps its meaning. The scheduler continues to learn from submissions with diagnostics off.

The [device](../crates/foveonic/src/gpu/diagnostics.rs) resolves each group once. Perfetto records the events. Headless GPU mode collects the same results in launch order when the graph finishes. The engine records one range per node and rebases it when combining profiles. Wall mode and ordinary rendering add no timestamp waits. Stopping a recording does not drain the device.

**Independent review and reproductions.** A dropped executor could stay alive through a mapping callback. The device now holds pending readbacks and callbacks borrow through a weak pointer. Headless queries share the same device limit as recordings. A full budget suppressed every later attempt in a recording-only node, even after space returned. A group can accept a batch only if it owns the query set and has space. Diagnostic resolves no longer appear as photographic copies or readbacks.

A launch with unavailable timings keeps its identity and a missing duration. Reports check observed counts where available, keep valid CLI timings without separate activity counters and withhold costs for incomplete groups. Two nodes claiming the same timing used to rank a 6 ms checkpoint path at 4 ms. The report now flags both owners and omits affected rankings. A shared ancestor still counts once.

**Integrated checks.** The 21 focused Metal tests passed. Recording and profiling the same Faithful highlight inspection on sunlit-red-flower produced 1,596 matching launches across 51 submissions containing kernels and 26 resolved groups. The node report counted 80 work submissions including transfers, with no unattributed passes. The recorded warm checkpoint passed the report round trip. Headless probes timed all 117 pipeline launches on blue-parking-sign, 93 followed by four single-dispatch checkpoint requests and 1,823 and 983 launches on the two sunlit-red-flower ColorField methods. Algorithm readbacks were zero for the pipeline and checkpoints, then 26 and 14 for ColorField.

**Repeat of the tick on the integrated code.** The four artifact hashes matched `01ca4a18` with profiling off, recording on and headless GPU timing on. With profiling off, work counters, graph peaks and held bytes matched. Each build recorded 11 ledger waits in the measured round. Both timed modes covered 2,521 launches with 57 resolves, 315 work submissions and 40 algorithm readbacks. No pass lacked node attribution. A separate simultaneous quarter-scale render of blue-parking-sign and sunlit-red-flower on two executors matched all 57 launches per photo with the saved trace by task, node, clock, submission, index, kernel, stage, grid and duration.

**Mac change gate and comparison.** All 62 change-gate jobs passed on snapshot `6a652b52`, including 1,705 enabled workspace tests, the browser and the native GUI. The full release inventory was outside this check. Six trials per build against main at `9c8c8e90` classified all three workflows and their separate peak-memory runs within noise. Two-photo slider drag measured 149.2 to 149.4 ms, zoom foreground 331.8 to 329.8 ms and a warm Quality edit 16.7 to 16.6 ms. Initial selection in the drag run rose 339.6 to 360.3 ms. Initial selection in the two-photo cache workflow rose only 2.7 ms. With a fresh baseline over eight more trials per build, the first shift did not repeat. Initial selection measured 347.2 to 345.0 ms and slider drag 150.4 to 146.8 ms, both within noise.

### Classic reconstruction, Quattro repairs and Merrill detail

Three parallel groups started at `b70d9740`. Nine more operations use typed execution, bringing the total to 74 of 117. None needs a profiling declaration.

**Classic.** HighlightStream, LogReconstruct and RangeReconstruct declare their inputs and allocate through the node context. Log reconstruction writes its second transpose into the original power plane. The kernel skips the last row, leaving the original samples in the last column. This removes a full RGB copy while keeping all 23 launches. Range reconstruction uses compact scratch grids and keeps the existing key order. Appending the immutable table fingerprint directly preserves the old key. Joining a separate table key changes it. A test compares the keys.

**Quattro.** ChromaClusters, ChromaRepair and RgbDespeckle use typed bindings. Cluster weights start with uploaded data and change during the search. `upload_scratch` gives the node that private storage directly. General repair no longer uploads the single-stage projection matrix. Supporting scalar fields in the generated record check preserves the names and layout of the despeckle controls. In disposable builds, a wrong scalar type failed Rust type checking and swapped offsets or extra padding failed constant evaluation.

**Merrill.** Sharpen, MonoSharpen and MonoTexture share the same input and output pair as Color Editor. The pair can forward the input or allocate the result. Extra inputs such as the signed detail signal stay separate. The pipeline includes enabled texture and the graph removes it at neutral settings. Inspection and explicit requests only offer the active texture output.

**Independent review.** Two tests failed before removing empty clusters and a dummy repair record. A 5 × 5 input with one target and no valid template also failed on Metal. The upload rejected zero bytes before the shader could use its existing fallback. Give the binding one element while retaining a candidate count of zero. Serial and parallel repairs must agree, change the active pixels and leave a retained input untouched. The old range test used a 320 × 240 grid whose RGB result was too small for recycling. Seed the matching buffers with nonzero data at 529 × 501 and check the amount reused.

**Release replay against `b70d9740`.** Use the same ten originals as the [previous group](#nine-operation-migration). In one session per photo run quarter-scale defaults, zero and active sharpening, a repeated Color Editor adjustment, eighth-scale monochrome, two native pans and paired inspection requests. Include native Merrill texture and sharpening, then quarter-scale requests with and without sharpen. Each of the two profiling modes matched 138 images byte for byte across 104 requests, 2,557 output observations, 2,188 execution decisions and eight forced copies. GPU timing covered all 4,007 kernel launches in order. Across the replay, work dropped by 25 submissions, 113 allocations and 996,588,672 copied bytes.

**Memory.** Independently multiplying width, height and bytes per pixel matched all 130 observed outputs across the nine operations and Color Editor. Another 139 entries did not run. All 130 returned capacities matched the earlier build. On both builds 27 differed from the estimate. The largest remaining underestimate including scratch was 21,618,707 bytes on DP1 Quattro RgbDespeckle. It reused 86,482,944 bytes for 64,862,208 logical bytes. Keep spare capacity separate from grid conformance.

Peak LogReconstruct scratch fell from 521,495,904 to 251,778,512 bytes. Per-request graph peaks ranged from 257.25 MiB lower to 57.15 MiB higher. The largest increase was on the following DP2 preview during calibration after a change to spare storage. End-of-request capacity outside the spare pool changed only on two Color Editor edits. LinearSignedResponse held an extra 571,776 bytes on SD9 and SD10. The largest graph peak stayed at 1,280,506,304 bytes on Merrill.

**Buffer traces.** Ten focused Metal checks recorded 192 dispatches, seven copies and 296 allocations with matching releases. The range test reused all seven seeded planes, including the output, and matched fresh bytes. For later optimization, the power plane stays live through the remainder of the second edge helper and the guide combination. The reduced range planes stay live during expansion. Check earlier release against repeated requests and cleared bytes. Neither change needs a new node interface.

**Checks.** All 88 focused Metal tests passed, including original files, native regions, preview grids, enabled and neutral controls, inspection and retained inputs. The sandbox could not open a GPU for four white balance tests. With Metal access all 1,707 enabled workspace tests passed. Formatting, workspace Clippy and index checks passed. The full ignored and native GUI suites remain for the broader gate.

**Mac release comparison.** Six trials per build on snapshot `7fcef233` against the cached main baseline at `9c8c8e90` placed both workflows and their separate memory measurements within noise. Two-photo foreground zoom measured 331.8 to 335.8 ms and workflow peak memory 1,630.3 to 1,621.9 MiB. A warm Quality edit took 16.7 ms on both builds, with peak memory 1,160.7 to 1,165.8 MiB.

**Next group.** Try Classic fixed-point calibration and color, Quattro ordered blue repair and the shared linear basis, white balance and gain operations in parallel. Check the separate and joint outputs of fixed-point color and blue repair. Confirm that the earlier blue repair map survives inspection when the general repair also consumes it.

### Fixed-point color, blue repair and linear edits

Three parallel groups started at `bebf33f3`. Eight operations now use the typed contract, bringing the total to 82 of 117.

**Classic.** FixedPointCalibration and FixedPointColor declare their inputs and outputs. Check both codes and corrected layers as sole requests, as a pair and with either already cached. A recycled buffer can be larger than the logical image. Test dimensions and logical bytes independently of the capacity that admission learns.

**Quattro.** Directional repair returns blue and a packed defect map. A separate dark-offset kernel uses the sorted defect records and blue. This removes dummy bindings while keeping one lane per job. General repair can change the earlier map privately. Declaring that input with `scratch_input` lets it use the same ownership check as the blue rewrite without publishing another map. The two transfers report copies independently. On DP2 Quattro the four combinations of retained inputs copied 0 bytes, 5,405,184 for the map, 86,482,944 for blue or 91,888,128 for both. All returned the same pixels. The map remains internal. Defect expansion still uses one manual call with a checked uniform layout because phase detection also expands private maps. Revisit the call with FppdMono and FppdColor.

**Linear edits.** LinearBasis reads nominal white from the bound image. LinearWhiteBalance preserves code units. TransferLinearGain takes the original samples and a pair of linear images in the same color space. The generated call accepts a bare vector uniform such as the two dimensions and two padding values here. Including neutral white balance in the graph made an inactive inspection available before pruning. Reuse the active bias check at graph composition and inspection.

**A pre-existing DNG failure.** On DP2 Quattro, baking gain, color or monochrome gain failed before dispatch. The DNG path returned after CodeCrop applied camera framing but before updating the dimensions, crop and orientation for subsequent edits. Move that update before the output paths diverge. The maintained gain and color test checks the view, description, changed finite samples, sample packing and appearance fitting. It stops before file writing.

**Independent review.** Empty general repair could prune a transposed map with the correct byte count before validation. Check every input grid before removing an identity. With empty directional repair, asking for blue alone expanded unrequested marks and reserved a second blue plane. Forward it directly and count the original storage once through its last reader. Requesting the map still expands the marks. Keep validation of both inspection names for pairs of public outputs. In a partial hit on active directional repair, a checkpoint still holds the incoming blue plane. The test verifies the reason and size of that necessary copy.

**Release replay.** Use DP1, DP1s, DP2 dpreview, SD9, SD10, SD14, SD15, DP1 Quattro pblog, DP2 Quattro and blue-parking-sign. Exercise quarter-scale defaults and repeated and changed white balance, eighth-scale monochrome, two native regions and separate and joint inspections. Add native DNG edits on SD10, SD14, DP2 Quattro and Merrill. Discard the intermediate migration run whose memory log mixed two executions. Compare each build in wall and GPU timing modes.

- Against `bebf33f3`, the framing fix alone restored the three failed DNG requests. The other 128 requests matched 164 images byte for byte, 2,785 output observations, 2,372 execution decisions, all activity counts and 5,031 timed launches.
- Against that corrected build, both modes matched 167 images byte for byte over 131 requests, 2,947 output observations and 2,507 execution decisions. All 5,553 timed launches matched in sequence and grid after accounting for the 48 renamed dark-offset launches. Across the replay, submissions fell by 199, allocations by 62 and device copies by 2,508,005,376 bytes. The profile now attributes four retained blue copies and eight retained map copies that previously went unreported.
- All 245 observed logical output lengths agreed with independent layout calculations, including one word per 16 blue pixels rounded up separately per row for the map. Four requests changed returned capacity. The largest graph peak stayed at 2,287,274,904 bytes. Individual peaks ranged from 57,802,752 bytes lower to 19,457,736 higher. At the higher SD10 peak, SignedRepair and FixedPointCalibration storage overlapped. That request ended at the same capacity. Outside spare storage, only DP1 calibration changed end-of-request capacity, down 19,267,584 bytes.

**Admission follow-up.** On DP1 Quattro, request directional, then dark offsets, then general repair. When blue is cached but the map is missing, the active kernel still needs blue as scratch. The map took the predicted 5,405,184 bytes. Scratch took 88,203,416 against 7,125,528 predicted. The earlier build underestimated this run by 81,077,568 bytes and the new build by 81,077,888. A separate DP2 partial-hit probe learned the larger scratch amount on the next run. Include this case with [Banding](#learning-peak-memory-across-output-choices) when comparing peak and scratch prediction after migration. Leave admission policy unchanged here.

**Lifetime checks.** Eight focused Metal checks recorded 42 dispatches, seven copies and 86 allocations with matching releases. The final uses preceding later dispatches belonged to held test inputs.

**Checks.** All 141 focused release Metal tests and 1,711 enabled workspace tests passed. Independent review found no outstanding defects on recheck. Formatting, workspace Clippy and documentation checks passed. All 62 Mac change-gate jobs passed on snapshot `6d46e201`, including the browser, desktop scenarios and slider matrix. The full release inventory was outside this run.

**Mac comparison.** Six trials per build on `544d67fd` against the cached main baseline at `9c8c8e90` placed both workflows and their separate peak-memory measurements within noise. Two-photo foreground zoom measured 331.8 to 333.7 ms and workflow peak memory 1,630.3 to 1,625.5 MiB. Initial selection rose from 333.6 to 348.8 ms. The warm Quality edit measured 16.7 to 16.6 ms and workflow peak memory 1,160.7 to 1,118.3 MiB.

### Remaining operation migration

**Scope.** Starting with the reviewed [eight operations](#fixed-point-color-blue-repair-and-linear-edits), migrate the remaining 35 in four groups. All 117 variants have a prepared type in the candidate. The derive checks every variant. The shared invocation handles binding, transfers, output publication and profiling. Shader calls inside a node and recipe connections still have mixed coverage. See [render nodes](../docs/specs/render-nodes.md) and the [migration checks](../docs/architecture/node-memory.md#before-marking-a-node-migrated).

- **Graph inputs, views and three processing nodes.** Source, SourcePhaseCells and RenderedInput import existing data. ImageAlias, LinearCodeBase and LinearCodeRgb preserve storage. Monochrome varies its input kind by stage. Texture and DirectionalBanding use output handles for new planes. They may forward an existing atlas while producing a separate projection.
- **Sensor repair.** FppdMono, FppdColor, CalibratedDefects, BluePattern, HlpCalibration, SparseRepair and HighlightEvidence. FppdColor reads its own sites. FppdMono's largest offsets are 11 horizontally and 12 vertically on sites spaced 16 and 32 pixels apart. Calibrated defects exclude marked neighbors by channel. The LOW sparse path can return the second input as the second output and compute RGB separately. Use both slot handles for its lifetime and release credit.
- **Merrill.** Black, Calibrate, ShieldNoise, RowGuard, Multiscale, Despeckle, Highlights, HighlightDensity, Color and ColorField. A single layer port with the prepared sample kind replaced two optional results and four checks in recipes. RowGuard and Multiscale use the same calibration fields for cache identity and retained-memory accounting. The executor supplies clipping lazily. ColorField can return an input after seeing the data. Its solver still synchronizes with the GPU.
- **Tone and delivery.** DehazeEstimate, Dehaze, AdaptiveToneGuide, AdaptiveToneFit, AdaptiveTone, ExpandBrightnessGuide, ToneMask, TonalRanges and Encode. Global tables keep their own grids through local renders. Neutral tonal ranges can still crop. Picker and render share the haze estimator.

**Shader coverage.** Zero uniforms and multiple uniforms occur in real passes. Check each actual uniform. Layout checking caught a 48-byte shader declaration against a 64-byte pool record. The trailing field holds the start of the pooling window. Quattro leaves it at zero. Shader arithmetic stayed unchanged. Remaining direct calls in this batch include the shared ShieldNoise measurements used by training and their prediction passes, ColorField's staged solver, Texture's retained blur bands and DirectionalBanding's measurement and fitting passes. The last two also share tile packing or projection helpers. Test generated calls on these separately before treating any as a permanent exception.

**Independent review.** An empty calibrated defect list prepared for 16 × 8 disappeared before validation on an 8 × 16 image. Declaring the prepared extent keeps the mismatched node live for validation. Inactive directional correction already returned its tile input, yet planning reserved and released another 688,128 bytes in the 256 × 224 probe. Both amounts became zero. Retest an active run, a held input and projection demand separately. Review also moved the new tile allocations behind handles, counted the three shared noise preparations, shortened the normalized blue plane's lifetime and removed positional lookups for the new multi-output decisions.

**Release replay.** Use the preceding ten-file replay plus 40 requests each for SD14, DP2 Quattro and Merrill. Exercise detail, exposure, color, tone, dehaze, two native regions, directional banding and monochrome. Against the reviewed eight-operation state, all 287 returned images matched byte for byte, including descriptions and views. All 6,193 execution decisions, 7,375 output observations and recorded forced copies matched. The ten-file GPU replay matched all 5,553 kernel launches, their grids and order. That replay made 58 fewer submissions and 15 more logical allocation requests. The edit replay made 25 fewer submissions and two more logical allocation requests. Across 2,167 operation runs, all 2,352 required results matched their declared logical sizes. The largest tracked GPU peaks stayed at 2,287,274,904 and 1,815,528,536 bytes respectively. Individual runs did move. DP1 Quattro eighth-scale monochrome rose by about 70 MiB with PhaseGain still resident at the peak.

**Coverage.** The broad Metal run passed 426 of 428 tests on the first attempt. The Merrill directional banding export and leaf camera repair checks reported incomplete GPU work. Both passed three paired reruns on each build. The cause remains open. Combine the first successful rerun of those two with the other 426 tests, both primary replays and six focused checks. Explicitly request perceptual masks, execute the prepared defect map, use the pattern-blending original and supply synthetic unit column gains. Across 42,095 executions of 117 kinds, all 44,012 required outputs matched their declared lengths. Measured capacity agreed in all 33,446 runs with an observation. This checks the paths exercised, including repeated requests. It leaves untested combinations of demand and geometry.

**Isolated trials.** These findings inform the next discussion. They leave production policy unchanged.

- Moving eight Texture and DirectionalBanding kernels to generated calls worked with a nested shader uniform or a flat upload record. Both matched all 319 captured synthetic buffers. The flat record kept the existing shader and shared call interface. Moving seven window adjustments behind a default method also worked. That loses an exhaustive reminder to decide which inputs need rebasing.
- Reordering a sparse output broke a numeric forwarding method. Handles followed the change. Removing every single-output forwarding node changed photographic scale from two to one through a unit pool. Separate permission to remove a node from the storage it forwards.
- Interning before checking dirtiness halved the payload bytes passed to exact comparison on a repeated Merrill recipe. All 98 version decisions matched across seven requests. Compare the end-to-end cost before changing identity handling.
- In the Classic DP1 eighth-scale monochrome case the source and calibration estimates agreed with their observations. Upload staging and source scratch still overlapped calibration. Tracked growth exceeded the graph forecast by 21 MiB on both builds. In a wider Merrill case the miss was 124 MiB even with substantial spare storage. Substituting observed node sizes left both gaps. Check lifetimes and whether released buffers actually fit before tuning prediction by operation.
- Keeping edit inputs, sensor data and tone inputs preserved the 129 slider dispatches across three photos. It added 169 launches over the full 120 requests. Two first pans accounted for 156. Keeping dehaze analysis in that smaller set recovered 101 launches for at most 64 more checkpoint bytes per photo. Current selection already retains the analysis. Recheck latency and memory pressure before selecting a policy.

**Checks.** Independent reviews and the focused retests preceded the long checks. Workspace tests, native Clippy, formatting and documentation checks passed. All 62 Mac change-gate jobs passed across two runs on snapshot `5918cca5`. A separate Cargo build tripped the profiling guard during the first run. All 32 affected GUI and scenario jobs passed after the build and probes finished. The broad Metal run above was a separate instrumented test. Linux, Windows and the full release plan remain unchecked in this tranche.

**Mac comparison.** On the M1 Pro, six trials per build against main `9c8c8e90` placed all four workflows and their separate peak-memory measurements within noise. The one-photo and two-photo baselines came from the coordinator cache. One-photo warm edit held at 16.7 ms. Two-photo foreground zoom went from 331.8 to 337.5 ms. Eight-photo warm edit held at 33.2 ms. With memory pressure it went from 74.5 to 71.8 ms. Peak memory for these workflows changed by −39.7, −14.2, +1.9 and −47.4 MiB respectively.

**ColorField.** Defer only redesigning how its multi-pass solver waits for GPU results and resumes across scheduler ticks. Include the rest of the node in the same review of ports, dispatch, scratch buffers, ownership, cache keys and accounting as every other operation.

**Next review.** Decide which inter-node work to take through a tock. Compare explicit removal permission with storage forwarding, simplify rebasing and optional input wiring, and review reuse and admission using both remaining work and full requests. Keep the [static checkpoint preferences](#static-checkpoint-preferences) and [comparison issue](#editing-after-a-comparison) in view. The measurement experiments do not establish a new policy.

### Conformance trials after migration

Two isolated prototypes tested how much of the existing contract could cover the remaining paths. The migration checkout keeps its current implementation.

- **Dispatch.** All 105 ordinary manual launch sites in the node files could use generated calls, including the Classic preparation and two pickers. Generating calls by default worked with separate handling for display textures, training and lazy field batches. Generating a call does not force its use. Training still duplicates Black's histogram and mean launches outside the nodes.
- **ColorField.** Passing a solution into the solver and returning it removed two temporary 16-byte allocations on each of eight solver requests. The wider four-file replay kept all 1,938 submissions and 134 readbacks. Build-time reflection covered access masks and widths for 26 kernels while pipeline creation stayed lazy. Six individual dispatch sites could use the reflected width. Batch grids still need review. Sizing the 21 other planes by type worked, but erasing them into a numbered resource table left the batch bindings unchecked by Rust. Keep the exclusive borrow over a whole batch.
- **Scratch.** Independent review questioned a removed polyphase input check. A Metal test confirmed that the prototype accepted scalar storage as RGB tiles. Both use float elements and graph validation cannot see this internal call. Restoring the length check rejected it and preserved valid tiles. The checkout already rejects it. Review removed checks individually. Byte counts still cannot validate a transposed grid.
- **Connections.** Passing producer handles reduced named links using numeric IDs from 87 to 12 sites. Recovering types after erasure grew from 16 to 47 sites and the recipe trial added 119 lines. Keeping types through sensor imports recovered two of those sites. Prefer carrying existing handles through a chain. Keep runtime checks where a recipe actually chooses the kind.
- **Ownership.** Prepared methods could supply rebasing, stored regions and image descriptions. Default methods lose exhaustive reminders. Moving checkpoint tags into those methods still hardcodes policy. Four tables kept their existing flat cache keys with shared storage. Freeze after preparation to avoid rebuilding Despeckle's table up to three times. Review the Quattro wait before ResidualRgb with admission and in-flight scratch lifetimes.

**Evidence.** Each prototype matched the migrated build on 307 image hashes over 271 requests on Metal. The traced requests matched 12,920 ordered kernel launches and their grids. The 120 wall-time edits matched by count at 2,436 launches. The replays recorded 91 operation kinds. Both prototypes passed 889 regular library checks. The first passed 131 focused ignored checks and the follow-up passed 31 including the new rejection. A first unfiltered run invoked the disposable replay without its settings. It passed separately with the replay configuration. No latency, peak-memory, GUI or cross-platform claims for these trials.

### Node conformance implementation

**Scope.** The [authoring guide](../crates/foveonic/src/nodes/AGENTS.md) covers the common path. Keep all photographic operations in the audit, including ColorField. Defer splitting its multi-pass waits across ticks. The executor’s existing scale, view, region, checkpoint and admission rules remain in place for the inter-node work.

**Shader calls.** The build now generates ordinary calls by default. The 100 manual sites and five unary helper sites in production node files use generated calls, including both pickers and Classic preparation. This count excludes raw binding tests and ColorField batches. One invocation per cell uses the inherited grid or an explicit cell grid. Cooperative kernels specify groups. Sharing the explicit grid method with standalone helpers removed repeated kernel names and group arithmetic. Cap training and the graph share Black’s two launches. Display textures and cap training’s special storage module request only handles.

**Private buffers.** Scratch planes take an explicit initial state. The resampler consumes the downscale input and the reconstructed tiles can be a private plane or declared output. Retain the length checks on flattened storage at helper boundaries. The new rejection test supplies one scalar per pixel where three were expected. Check equal-length transposes separately at the graph boundary.

**ColorField.** Each solve takes its equations and solution, then returns just the solution. The GPU still borrows the resource table for a whole batch. Build-time reflection supplies access masks and group widths, including the compaction and solver grids. Single-group steps stay explicit. The node sizes zeroed storage by element type. Its batch table still erases bindings to numbered slots. Neither the solver’s waits nor the branch that can return an existing image changed.

**Wiring and keys.** Only tests can insert a positional list directly. Production recipes use named ports. The recipe census went from 102 to 146 typed links, 87 to 43 named links carrying numeric IDs and 16 to 30 type recoveries. Keep runtime validation where the kind varies or the recipe boundary erases it. Despeckle and Row Guard build for the selected grid before freezing the result. Shield Noise and ColorField also share their prepared tables with their cache keys. The four flat keys keep their original layout.

**Evidence.** Two independent reviews covered wiring, tables, shader calls and buffer lifetimes. The production replay matched 307 image hashes, the recorded grids and cache decisions over 271 requests. All 12,920 ordered launch records matched. The edit replay matched 2,436 launches by count. The eight active solver requests saved 16 placeholders in total. One edit changed recycler byte credit. No change in forced copies or submissions.

**Enforcement.** The [node lint](../crates/foveonic/src/nodes/clippy.toml) denies raw dispatch and both untyped storage methods inside production nodes. The generated dispatch method lowers typed bindings and is the one local exemption. Running the configured command on a disposable copy passed cleanly and caught all three injected calls. An unscoped ban also caught the generated code and GPU internals. Using a path beginning with `crate` silently missed the violations. Use the resolved crate name and repeat the negative check after renaming methods. The browser platform lint keeps its own configuration.

**Checks.** The production replay build passed 891 regular library checks and 138 focused Metal and original-file checks. All 62 Mac gate jobs passed on snapshot `3ed8766f`. Adding the lint brought the gate to 63 jobs. The affected Python suites, node lint and browser lint passed on `0f23c20f`. Independent review covered the new rule and both runners. Workspace Clippy, formatting and documentation checks passed. Linux, Windows and the full release plan were outside this check.

**Mac comparison.** Against main `9c8c8e90` on the M1 Pro, all latency actions stayed within noise. Warm edits held at 16.7 ms for one photo, 33.2 ms for eight and 74.9 ms for eight under pressure. The one-photo workflow used 51.0 MiB less peak memory. The other three peak changes were within noise. This compares the whole branch with main and cannot attribute the reduction to this tock alone.

## Readiness for parallel migration

Use these checks during each tranche. A typical migration should eventually require no new architectural decisions.

1. **Output declarations.** Enforce exact sizes on migrated outputs. See [what the engine needs from a port](#what-the-engine-needs-from-a-port). Use the [migration checks](../docs/architecture/node-memory.md#before-marking-a-node-migrated). Profile the whole graph and record coverage gaps. Evaluate prediction separately from conformance.
2. **Input ownership.** Exercise pass-through and last-reader rewrites on a real node such as LumaClusters. Compare fresh, shared and cached inputs. Verify that a retained input stays unchanged. Check conditional pass-through and in-place reuse against the [cached input results](#cached-inputs-and-admission).
3. **Identity and accounting.** Settle neutral operations, cache keys and retained data. Check what invalidates reuse, where identity forwards an input and which owner counts shared preparation.
4. **Registration and examples.** Use the [kernel migration checklist](#kernel-migration-checklist) to settle the shared work before dividing up nodes. Show the shortest complete migration for an ordinary node and a more complex one. Identify shared files that need one editor.
5. **Rehearsal.** Give independent agents small batches from different domains. Record actual mistakes, integration conflicts and decisions that had to be repeated. Use the [design principles](../docs/architecture/principles.md#justify-each-design-choice) to remove the cause of an observed mistake with the simplest effective change. Different implementations alone do not warrant a new check.
6. **Migration and measurement.** Correct each layout with its producer, including tile outputs. Verify pass-through and last-reader accounting. After migration, repeat the [prediction trials](#predicting-peak-and-returned-storage) on verified nodes. Check delivery reservations separately before interpreting job admission.

Compare pixels to rounding tolerance where shader arithmetic changes and require byte identity for moves. Check regional renders, partial hits, latency and memory. Keep ColorField suspension, a Highlights redesign, systematic allocation reporting and mixed inspection requests separate unless they block the work.

## Shared execution helpers

At `8d5a869d` the executor handles 116 variants in 108 match arms. A static survey followed calls into processing modules, including composite operations. The groups describe the most involved path identified for each variant. They count neither frequency nor elapsed time.

| Host control flow | Variants | Examples |
| --- | ---: | --- |
| Source transfer, imported image, alias or copy | 7 | Source can widen samples during upload. ImageRegion copies rows. |
| At most one processing dispatch | 53 | PhaseExtraction writes two buffers. Monochrome chooses a kernel by stage. |
| Several passes in an explicit sequence | 31 | PurpleFringe calls one helper three times. ChannelNoise composes filters. |
| Passes repeated across levels, batches or refinements | 24 | Local Contrast iterates over bands and axes. Adaptive Tone refines the response. |
| Solver iterations depend on GPU feedback | 1 | Color Field reads convergence between batches. |

The following patterns overlap. In the executor, 33 arms compare an inherited extent to a prepared extent, 28 forward the GPU context, first input buffer, prepared parameters and profile, 20 assemble side output values, and seven call the rewrite or last-reader helpers. Together they touch 55 arms. The four-argument call alone spans 15 single-pass and 16 multi-pass variants.

Agreed order for D2, with separate comparisons and reviews at each step:

1. **D2.3** — Share recurring mechanical work. Keep the graph, algorithms, scheduler and execution structure intact. Compare small helpers on the same callers and preserve photographic bytes, ownership, profiling and timing.
2. **D2.4** — Pilot node-owned execution with Tone, a spatial filter and a scratch user. Compare ways of supplying the context using what remains after D2.3.
3. **D2.5** — Test declarations for facts needed before execution, starting with the distinction between required outputs and unavoidable writes. Compare the simplest working imperative approach. Keep the learning rule unchanged until reviewed.
4. **Stress-test the contract** — Try nodes with different support rules per output, rectangular storage, buffer reuse and complex control flow. Revisit the contract if migrating a node forces unrelated changes elsewhere.
5. **Migrate the remaining nodes** — Once typical migrations follow the same pattern without further design decisions, divide independent groups among agents. Keep one owner for shared engine changes.

**Later** — Test suspension within Color Field. The scheduler already steps between nodes. The solver currently reads back convergence after batches of up to 16 iterations. Let the node keep solver state and let the scheduler use the wait for another job where possible. Preserve cancellation, memory attribution and the existing arithmetic. Publish outputs and retire inputs only on completion. A wait to release reconstruction storage in ResidualRgb is a different problem.

### D2.3 trials

We used three isolated builds alongside `8d5a869d`. Each ran the same 33 focused release checks on Metal. The [seven workflows](./refactor.md#output-geometry-and-memory-estimates) ran in four blocks per build, reversing the order and rotating the starting build. Each block included one warmup and four measured photo and edit pairs per workflow.

| Trial | What worked | Limit |
| --- | --- | --- |
| Fixed bindings and one result constructor | CodeGain and ExtractBlue shared bindings despite returning different sample types. MaskImage exercised row padding. All 24 side value constructions used the same metadata. | The binding order only fits a subset. A constructor alone leaves each caller deciding when to publish. |
| One profiled dispatch with caller-supplied bindings and a side output helper | The same call worked with a single plane, two planes in PhaseExtraction and three in HlpCalibration. A common publication check handled kernels that always write sibling buffers. | A projected inspection output can cost another dispatch. Its demand check must precede that work. |
| Local extent and rewrite helpers with declared output allocation | A single comparison covered 29 checks. Color and SharpSignal already had exact lengths. | An initial mechanical edit also picked up the check of both RGB and gain extents and failed to compile. Keep compound comparisons local. The rewrite wrapper needed an indirect call to pass four different closures to an existing helper. |

All builds passed the checks. Across 1,120 renders, displayed pixel hashes, dimensions, operation order hashes and retained cache bytes agreed. Each build also matched the same 35 pooling, side output and partial hit records. In the first two blocks the initial Merrill patch was 25.2 ms slower with fixed bindings. The four-block median reversed that difference. The first Quattro Strong render stayed slower across all three trials, 179.5 ms on the baseline against 202.3, 201.2 and 192.0 ms. The largest increase on the edits was 0.69 ms. Recheck the initial render on the integrated build.

### D2.3 implementation

The [GPU context](../crates/foveonic/src/gpu/context.rs) opens and finishes a trace for one dispatch. Ten callers share the 8 × 8 input, uniform and output convention. They pass the logical extent explicitly because sensor pooling may write padded storage. Another 49 callers supply their own bindings and workgroup counts. Algorithms retain their loops, grouped traces and choices about clearing recycled storage. No shader, scheduler or cache policy changed.

The [executor](../crates/foveonic/src/render/execute.rs) builds values with the same scale and view and preserves primary image metadata. It publishes eagerly produced side buffers only when requested after cache cuts. Expensive projections remain conditional. Existing last-reader and rewrite helpers keep ownership and copy reporting. The GPU storage labels for Color and SharpSignal now come from the ports. Their profiling stage names stay the same.

**Independent review.** The reviewer found that Color still recomputed the region dimensions after validation and that the raw tile kernel could share the image helper. Both now use those shared paths. The partial cache test retains each RootDetail output in turn, requests both and verifies that the retained allocation survives and only the missing one is published. The reviewer checked the fixes and found no outstanding code issues.

**Direct comparison with `8d5a869d`.** The integrated build passed 33 focused release checks. All 1,680 renders in twelve pairs of blocks agreed on displayed bytes, dimensions, operation order and retained GPU cache bytes. All 35 additional pooling, side output and partial hit records matched. The initial Quattro Strong gap did not repeat. Pooled medians were 190.23 vs 189.83 ms, with seven pairs slower and a median paired difference of +1.66%. Initial native Merrill patches took 146.35 vs 145.70 ms. The largest increase in the pooled edit medians was 0.003 ms.

**App comparison with main.** On the M1 Pro, the harness classified all five workflows within noise in six fresh trials per build, with memory sampled separately. The quality edit took 16.6 vs 16.7 ms and foreground zoom took 322.2 vs 323.3 ms. The eight-photo edit took 30.4 vs 32.8 ms for the group and 58.3 vs 63.0 ms under pressure. Process peak changed by +26.3 and −15.8 MiB respectively. Keep watching the [eight-photo trend](./refactor.md#node-ports-and-grid-inheritance) through the migration. Initial selection of eight photos took 1049.5 vs 1082.5 ms. In twelve fresh trials per build against the preceding commit `8d5a869d`, the selection took 1058.0 vs 1055.6 ms and the edit took 33.0 vs 32.5 ms. Neither slowdown appeared in that comparison.

**Handoff.** All 62 local macOS change-gate jobs passed, including 341 core GPU tests, browser checks, original files and native GUI scenarios. The tested crate sources agree with the app comparison. Workspace Clippy, formatting and documentation checks passed. The full release matrix was outside this slice.

For owner testing, open a Merrill photo at Fit, drag exposure, switch to a native patch with sharpening and return to Fit. On Quattro inspect the blue plane, switch to RGB and back, then return to normal rendering. Watch for stale content, changed framing or a missing output after switching.

## D2.4 three-node pilot

The [render node contract](../docs/specs/render-nodes.md#ports-and-outputs) needs one answer to three questions. Which data does this operation read, how much of it does it need for a rectangle, and how does it get those values when it runs? The pilot splits those responsibilities as follows.

- **The prepared node** describes named local inputs and outputs in ordinary Rust. The graph can collect types and grids, collect support rules, or obtain just the handles from the same method. Each handle identifies a port within a node. It holds no graph ID, image or producer.
- **The recipe** passes a prepared node and its connections to the graph. The graph validates the links and returns the outputs of that insertion. Store the prepared value once in `Operation`. Forward to it for declarations and execution.
- **The execution context** lends inputs, exposes demand and allocates typed outputs from their declared sizes. Attach the output slot at allocation. Distinguish fully overwritten buffers from packed masks that require zeros. Leave arithmetic, shader bindings, pass order and scratch within the node.
- **The engine** takes the owned results once the input borrows end. It checks for missing requested results before cache storage and learning, attaches view and scale, attributes storage, preserves cached siblings and retires inputs. D2.4 preserved the existing primary and side publication rules. [D2.5](#d25-publication) addresses the extra RGB result.

| Node | Declaration | Execution |
| --- | --- | --- |
| Tone | Linear RGB in the selected space, pointwise reads on a retained rectangle, one mapped image on the inherited grid | Read the image, reuse the prepared curve, upload the exposure uniform and dispatch once. The curve is prepared data. |
| SharpSignal | Linear RGB with a halo, one signed detail image | Use the same scale-dependent margin in the support rule and shader parameters. An 8 × 8 request needs 12 × 12 input at full scale and 10 × 10 at half scale away from edges. |
| Highlight Restoration | Corrected RGB, optional clipping information and unfiltered RGB together, restored RGB, coverage and optional flags | Keep the multi-pass algorithm local. Return named buffers. The node knows why clipping data exists. The engine only needs the connections. |

### What changed the proposal

Four isolated designs ran against `5474f849`. Reordering the two optional clipping inputs broke explicit slot constants and prefilled input structs at graph validation. A builder and a macro both followed the new order through a Quattro render and edit. The stored builder grew every node from 448 to 456 bytes on the M1 Pro. The macro introduced special syntax for optional groups. Reuse ordinary Rust declarations on demand. All 2,170 release render records across the comparison and repeat matched on displayed bytes, dimensions, operation sequence and retained cache bytes. Initial render differences changed direction on repeat.

Compile probes caught wrong input kinds and delivery of an image as a mask. Wrapping raw buffers only at return allowed an RGB and mask swap. Typing them at allocation caught it. Both coverage and recovery flags are byte masks, so exchanging them still compiled. The pooled-mask test caught the wrong bytes. Keep behavioural tests for same-type roles. Recipe IDs, configured colour spaces and shader bindings still need checks beyond the Rust type of a local handle.

Independent review found the first combined trial could lose side reads when a side appeared before the last input, panic on incomplete links and look up a side on an unrelated producer. The revision derives shared side reads after all inputs are known, rejects incomplete or duplicate links and resolves outputs through the insertion. It declared the masks before the optional inputs and supplied links out of order. A mask-only demand still reached all three sources. The revision also removed repeated reconstruction of Tone and SharpSignal in the central matches.

### Combined trial checks

The revised prototype passed 820 non-ignored release library tests and 44 focused checks on Metal. Against `5474f849`, all 350 render records per build across the [seven workflows](./refactor.md#output-geometry-and-memory-estimates) matched on displayed pixel hashes, dimensions, operation sequence and retained cache bytes. All 38 output probes, 43 publication combinations and both [request orders](#d25-writes-and-delivery) agreed. A separate audit at two Tone sizes and on Quattro matched six renders, ten memory plans, ten allocation records and the requested, cached and published output flags. This leaves process peaks and full profiling coverage for the integrated build.

On the M1 Pro, four timed blocks per build reversed order within each pair. Each step had 16 measured trials per build. The largest increase in median edit time was 0.013 ms. The largest initial increase was 2.11 ms on dp1 Fit. The initial Merrill patch took 155.7 vs 153.0 ms and Quattro Strong took 191.4 vs 192.9 ms. Recheck initial renders and the eight-photo edit in the integrated app.

### Pilot limits

The pilot covers whole storage with inherited grids and side outputs that share all primary reads. Test different per-output support rules and rectangular storage before expanding it. RootDetail is a useful check because only its detail output needs a halo. Keep the existing typed graph validator and diagnostics. The scratch builds used declared output names for three GPU storage labels. Kernel registration, identity, cache keys and the broader migration remain separate work.

### Production pilot

[Tone](../crates/foveonic/src/nodes/finish/tone.rs), [SharpSignal](../crates/foveonic/src/nodes/finish/sharpen.rs) and [Highlight Restoration](../crates/foveonic/src/nodes/sensor/highlight_restoration.rs) implement [PreparedNode](../crates/foveonic/src/graph/contract.rs). A declaration can produce the existing graph ports, region requirements or just the handles without allocating vectors during dispatch. The recipe wires named inputs. The graph checks completeness and types, including the runtime colour space. The algorithm receives the current buffers and returns typed results. The executor handles publication after the borrows end.

The Quattro recipe prepares restoration once. Only early reduction needs a copy for the second grid. The preview uses that copy for both clipping evidence and working-grid restoration. The GPU context sizes cleared buffers from their output declarations and preserves the original allocation labels. SharpSignal still uses the generic estimate. No shader, scheduling, retention or memory learning policy changed.

**Independent review.** A direct GPU test rejected missing evidence in its own helper and repeated the input order. The graph now exercises the failure, the GPU fixture uses the same named wiring as recipes, and the duplicate input check is independent of sample types. Tone now owns the curve and uniform estimate alongside the uploads. The reviewer rechecked both findings. A partial-hit test retains RGB and each mask in turn, checks the original buffers survive and verifies the other mask’s bytes when it is produced again.

**Direct checks against `885e27fc`.** The release library passed 819 non-ignored tests. Four GPU tests could not initialise an adapter in the sandbox and passed on the Mac with Metal access. All 40 focused checks and three additional Merrill original-file tests passed. The additional cases compared exposure and sharpening with fresh renders, and high-resolution patches with whole-image crops across edits and rotations. Swapping the two clipping input declarations in an isolated build preserved both graph tests and both affected GPU tests.

The instrumented comparison on the M1 Pro passed 44 checks per build. All 910 render records per build across seven workflows matched on pixel hashes, dimensions, executed operation sequence and retained cache bytes. All 38 output probes, 43 publication combinations and both request orders agreed, including the 11 extra RGB publications. At two Merrill sizes and on Quattro, six renders, ten memory plans and ten allocation records agreed. The three nodes kept their shared and nested GPU trace ranges, completion waits and output flags. The trace audit checked attribution and wait presence.

Each of twelve paired timing blocks ran a warmup and four measured pairs, alternating which build ran first. The initial dp1 Fit difference reversed on repeat. The native Merrill patch took 122.82 vs 124.65 ms with five of twelve blocks slower. The Tone-only edit took 1.503 vs 1.498 ms. The Strong Merrill Fit edit took 5.81 vs 6.38 ms. Ten of twelve paired block medians were higher, with a median paired difference of +0.28 ms.

The isolated Strong Fit comparison matched all 512 render records per build. Across four paired blocks the first edit took 7.94 vs 7.30 ms and sustained exposure edits took 7.56 vs 7.75 ms. The small differences did not warrant a production change.

**App comparison against main.** On the M1 Pro, `coordinate.py compare` tested the change-gate snapshot against `5d1f44bf` with `--fresh-base --trials 6 --memory`. All five workflows were within the harness’s noise thresholds. The eight-photo edit took 33.1 vs 32.0 ms for the group and 58.3 vs 58.3 ms under pressure. Peak process memory changed by +10.3 and −21.2 MiB respectively. One-photo initial selection took 151.3 vs 158.6 ms. The Quality edit took 16.6 vs 16.7 ms and foreground zoom in the two-photo cache workflow took 311.8 vs 316.4 ms.

**Handoff.** All 62 jobs in the local macOS change gate passed, including 342 core GPU tests, browser checks, original photographs and native GUI scenarios. Workspace Clippy, formatting and documentation checks passed. The release matrix and the unidentified [Linux worker sequence](#allocation-coverage) remain untested.

For owner testing, adjust exposure and sharpening on a Merrill at Fit, zoom to native detail and return to Fit. On Quattro, switch between blue and RGB inspection, then return to the photo. Check the recovery mask where available. Watch for shifted framing, stale detail or a missing mask. See [D2.5](#d25-publication) for the change to mask-only requests.

## D2.5 writes and delivery

A shader may write storage that a request will never consume. Distinguish the outputs needed after cache lookup, the storage the selected passes must write and the results the engine publishes. Cache retention is a separate decision.

In 43 combinations of highlight mode, requested targets and cached siblings, the executor at `c18a9eed` also published RGB in 11 requests that only needed side outputs. A separate trial filtered that RGB out. The cached siblings still shared their original storage. These are synthetic combinations, not frequencies from a real editing session.

| 96 × 64 Highlight Restoration on Metal, bytes | D2.4 | D2.5 |
| --- | ---: | ---: |
| Live graph storage after mask-only execution and input retirement | 79,872 | 6,144 |
| Cache storage at that point | 79,872 | 79,872 |
| Next uncached full request, learned estimate | 1,297,056 | 338,592 |
| Full request followed by mask only, first mask estimate | 178,848 | 178,848 |
| Measured node peak for that mask request | 258,720 | 258,720 |

In D2.4 the learner divided 79,872 returned bytes by 6,144 requested bytes and applied that factor of 13 to future output sizes. Filtering RGB shifts its cost into scratch. Reversing the request order still leaves 79,872 bytes of RGB and flags missing from the first mask estimate. The node writes both. Publication alone cannot fix this.

### D2.5 trials

Isolated release builds on Metal against `c18a9eed` compared the current renderer, filtering publication alone, a node method that expands the missing outputs into the set it writes, and rules expressing which outputs are written together or require another output. One further trial limited the accounting change to restoration. Another corrected the NoiseBase tile lengths. The rules gave the same answers as the method and added an interpreter.

Each of the six variants ran 335 cases covering both request orders, partial cache hits, scales, padded tiles and reuse. Requested bytes, geometry, recorded kernel order and grids, dispatch and submission counts matched across variants. A six-request restoration sequence preserved cached storage and hits. A separate downstream check credited 6,144 bytes on the last read of the mask and 1,536 for the pooled mask. With selective publication the extra RGB disappeared from live graph storage. The peak during restoration stayed the same.

The accounting trials kept the maximum-rate calculation but changed its inputs. They compared the logical lengths and actual capacities of all written outputs before discard. Only the share needed after execution counted as live. This changes [learning](../docs/specs/render-nodes.md#memory). These figures measure attributed GPU storage before headroom.

- **Highlight Restoration.** Counting all writes predicted the measured 258,720 bytes in both orders above. A change of dimensions can still reuse oversized buffers. Going from 1152 × 1024 to 1025 × 1024 cost 49.6 MB against 44.2 MB predicted.
- **Phase Extraction.** A follow-up compared 24 cases on triplets and an uncalibrated Quattro original, including either output cached. Requested results and dispatch matched. After RGB alone, the next request for both improved from 237.8 MB predicted to the measured 151.3 MB. On the first RGB request the generic fourfold allowance grew from 259.4 to 605.4 MB. With RGB cached, reuse raised the peak to 173.0 MB against 151.3 MB predicted. With blue cached next, those figures reversed. The baseline matched both. Before extending this approach, compare an initial estimate based on the two allocations and parameters. Start with both outputs on a fresh engine and reverse the partial-hit order too.
- **NoiseBase.** Inspecting layers writes filtered tiles too. Edges alone skip them. Even sizing filtered and seed tiles at 12 and 4 bytes per native atlas pixel, half-scale layers followed by all outputs on a padded 640 × 576 input predicted 25,952,632 bytes against 30,966,368 measured. The extra temporary storage depends on the passes selected. Keep that decision local.

The short screen covered eight photo workflows, initial renders and edits, in two blocks with variant order reversed. All 800 records across the first five variants matched for displayed hashes, dimensions, operation order and retained cache bytes. Timing varied across runs. None of the 20 restoration executions per variant requested only the green mask. Leave the shader alone. These trials do not establish application memory savings or replace the integrated comparison.

### D2.5 publication

The [executor](../crates/foveonic/src/render/execute.rs) applies the same demand after cache lookup to the primary result as to side results from typed nodes. Highlight Restoration still returns all enabled planes. The executor drops an unwanted RGB guard before it records returned storage or offers results to the cache. The earlier trials showed no need for an additional node method to do this. Keep dispatch, cache retention, scheduling, the audited first estimate and the learning rule unchanged.

The regression test failed on `c18a9eed` because a coverage-only request published RGB. A direct Metal run on a 96 × 64 input recorded 6,144 returned bytes and 252,576 temporary bytes for a single mask. Previously it recorded 79,872 and 178,848. The peak stayed at 258,720. This changes what the learner observes. It does not fix the full-then-mask underestimate in the [trial table](#d25-writes-and-delivery). Leave any change to how the engine learns from physical writes for separate review if the estimate affects a workload.

**Verification.** Independent review called for direct accounting checks. The maintained test runs coverage alone, all three outputs and then flags alone on a fresh engine. It checks both masks against the full render, live graph storage, publication flags and learned output and scratch rates. The two cold request orders were checked separately in isolated runs.

All 30 focused Metal checks passed. Across 90 isolated runs covering mask modes, both request orders, different sizes, reuse and partial hits, the requested bytes, geometry, recorded kernels, dispatch counts and submission counts matched D2.4. The 11 unwanted publications disappeared. The six-request cache sequence preserved hit decisions, cached bytes and results. A first comparison of downstream masks counted the kernel trace twice in the new digest. After correcting the probe, all four downstream digests matched. After pooling a mask, the graph held 1,536 bytes instead of 75,264. The final mask image held 6,144 instead of 79,872.

**Integrated checks.** All 62 local macOS change-gate jobs passed, including 343 core GPU tests, original photographs and native app scenarios. Workspace Clippy, formatting and documentation checks passed. The release matrix and the Linux worker sequence remain outside this check.

On M1 Pro, six trials per build against main at `5d1f44bf` with separate memory trials placed all five workflows within the harness’s noise thresholds. The eight-photo edit took 32.8 vs 25.3 ms and 58.2 vs 58.3 ms under pressure. Process peaks changed by −26.5 and +21.8 MiB respectively. Initial selection took 151.7 vs 152.1 ms and the Quality edit 16.7 vs 16.6 ms. In the two-photo cache workflow, first foreground exposure took 6.1 vs 10.5 ms and zoom 311.3 vs 316.0 ms. These comparisons cover the branch as a whole. The isolated mask checks establish the effect of D2.5.

**For owner testing.** Inspect highlight coverage, return to the image, then inspect recovery flags where available. Check that the image and both masks agree with a fresh render after switching views.

### Node boundaries and scheduling

Apply the [node boundary test](../docs/specs/render-nodes.md#what-is-a-node) to each proposed split in the survey. Record the independent decision and the workload that benefits. Check whether a named output would suffice. Review any change to the proposed splits before migration.

Keep scheduling unchanged during D2.5. Today each job advances at most one executing node per tick.

An isolated release test on M1 Pro Metal at `c18a9eed` ran nine PackedLab dispatches on a 640 × 480 input. With one job and no render cache, median completion took 2.50 ms for one processing node in one tick, 2.52 ms for nine in one tick, 2.48 ms for nine in two ticks and 5.23 ms for nine in nine ticks. Output bytes, submissions and copy volume matched. The test varied processing ticks after the common input. It gives no fixed cost per split or evidence about multi-edit throughput.

Revisit scheduling if a real workflow slows repeatedly after a split. Hold the graph and dispatches fixed and compare tick grouping. Check edit latency, eight-photo completion time and cancellation responsiveness before considering a scheduler change.

## RootDetail trials

D2.6 tested three isolated migrations from `3a94930a`. RootDetail has one source. RGB needs the requested pixels. Detail needs two extra pixels on every edge, clipped to the image. Both outputs keep their existing grids, whole storage and three dispatches.

| Trial | What the node author owns | Finding |
| --- | --- | --- |
| Override `regions()` | A separate description of both reads | Repeats the primary rule and contradicts the port declaration that detail inherits it. |
| List typed input reads per output | Each input handle and its support rule | Can express mixed reads and subsets. An omitted input can drop a live graph dependency. No current side output needs this flexibility. |
| Give a side output one support rule | Only the rule that differs from the primary | Covers every current side output together with `side_like_primary`. Expands over all inputs once the declaration is complete. |

**Decision.** Keep the third option’s shared read rule. The [output roles investigation](#output-roles) leaves the naming and representation open. RootDetail declares the halo beside `detail.signal`. The engine already accepts the expanded reads. Revisit explicit input lists when an actual side output needs different rules across inputs that it cannot inherit. Independent review checked this against the current graph, including optional inputs in RawColorBlend and mixed primary reads in DirectionalBanding. Preserve declaration order independence. The [later grid probes](#broader-node-trials) reproduced inconsistent dimensions. Cover the mismatch when moving execution. Keep test imports local.

**Checks.** All four builds passed 21 graph tests and seven focused Metal tests each. Supplying just the planned source pixels reproduced full-frame crops byte for byte in 16 cases across both outputs, filter orders, corners, interior and single-pixel requests. Deliberately inheriting the RGB rule for detail failed both the bounds assertion and pixel comparison. Twelve whole-buffer cache observations matched, including storage identity with either output cached first. Peak, returned and scratch bytes matched across 26 executions. The memory comparison distinguishes node owners from retained outputs and excludes four cache-only hits.

Four interleaved blocks on M1 Pro Metal matched DP1 pixel hashes, dimensions, operation sequences and cache bytes in all 480 renders including warmups. Classic intentionally renders the whole photo for regional requests. At roughly six megapixels, the expected savings did not justify a separate patch path. Only the synthetic test exercised the patch boundary. This trial establishes neither rectangular storage nor reduced work on partial cache hits.

| Median milliseconds, 16 samples per step | Current | Override | Input list | One support rule |
| --- | ---: | ---: | ---: | ---: |
| Quarter scale, strong response, initial / edit | 69.56 / 7.07 | 66.76 / 7.13 | 70.45 / 6.64 | 70.39 / 6.69 |
| Quarter scale, default response, initial / edit | 52.98 / 1.55 | 54.48 / 1.55 | 55.37 / 1.55 | 54.19 / 1.55 |
| Native fallback, initial / edit | 75.82 / 10.90 | 75.61 / 8.81 | 76.27 / 11.90 | 74.19 / 10.92 |

RootDetail ran on the initial renders. The exposure edits reused earlier work. The proposed variant showed no consistent render slowdown across blocks. Planning a two-node graph with both outputs requested took 167, 169, 198 and 235 ns respectively. Check planning cost again on the integrated implementation. Run the usual comparison against main before landing.

## Output roles

Before the peer-port change, the graph used the first output as a default connection, as the source of input support rules and as the target of rectangular storage. These roles can differ. For example, the Merrill monochrome recipe continues with `column.layers`, a side output, while the primary output carries tiles. Of the four operations that can choose a new storage rectangle, only Merrill Banding also declares another output.

**Why the existing guard matters.** Banding corrects image layers and computes a table of row biases and counts. A cropped run allocates a full-height table but skips fitting patches outside the requested rows. That table cannot satisfy a whole-table request. Today requesting both disables the image crop. Keep this behaviour during the refactor.

**Isolated Metal checks at `3a94930a`.** The original synthetic pattern produced an all-zero table. Independent seeded channel noise exercised real corrections. Nine crops at native, half and eighth scale reproduced the full image’s pixels and all table entries used for correction. For the native centre crop, 385 of 640 table entries elsewhere differed. In a separate kernel test, preparing the full analysis and then restricting the image write reproduced both the complete table and each crop byte for byte. This used the existing shaders and bypassed graph planning, allocation estimates and caching. It establishes feasibility only. The graph still needs to keep partial and complete results distinct for reuse.

**Reversing the ports.** A scratch build moved the storage target, input reads, wiring and publication with the named Banding outputs. Both declaration orders matched on image alone, table alone and both request orders. Region planning preserved simulated compact and whole reuse and the input retained for a later pan. With whole buffers, either cached result survived a request for both. The experiment covered a synthetic graph, leaving real recipe wiring and a compact-to-whole cache transition untested.

Independent review identified an ordering dependency. With a pre-transformed input, moving the image to slot one lost `view_baked` from its description. Applying image metadata per output preserved it in both positions on a whole image. Nondefault linear white, baked crops and differing output views remain untested. The final experiment passed 37 graph tests and three Metal tests. The control with the old metadata path failed as expected.

### Peer outputs and inspection roles

**Tick on the Merrill identity pilot.** Disposable release builds on Metal at `a4889287`. Start from the [earlier reversal](#output-roles). Keep the current declaration as the control. Try one typed output declaration with shared input reads and an optional support rule override on all seven migrated nodes. Then declare Banding rows first and connect the image by its typed handle. The trial translated declarations to the existing engine schema. The trial kept the existing execution path and port names. No production changes.

**Why there was a primary.** It supplied a convenient return value for wiring, the input read defaults and an implicit crop target. These need separate answers. RootDetail’s signal needs a halo. Its RGB reads one pixel. Banding can restrict its image when rows are unrequested. Fitting the table alone still needs image-scale scratch. Neither operation needs a ranking of its results. Publication already depends on demand after cache lookup.

**Findings.** Reversing Banding required naming its image in the recipe, rectangle selection, view rebasing and the cold table estimate. The old executor propagated the baked flag only to the description at slot zero. It failed the reversal test. Preparing metadata per output fixed that test. The synthetic matrix checked both declaration orders, four request orders and both partial cache hits. A patch on `blue-parking-sign.x3f` followed by the whole row table and a combined request matched a fresh table. The color and monochrome pooling check passed. The peer trial passed 830 unit tests including its additional plan test.

**Matched control.** On 46 DP3 Merrill low and medium graphs, both peer orders and the conservative alias trial matched 69 image and patch readbacks, three row tables, 14 metadata records, six rejected requests and a Dehaze pick. Changing order alone preserved requested roots, executed operations, peak and delivery estimates and held bytes on every graph. A first run used inactive row correction and a tone method that cleared brightness. Repeated with the row method explicitly enabled, reconstruction on for rows, and Universal tone for the brightness cases.

**Aliases.** Independent review prompted checks on the delivered artifact, including its name and view. The following distinctions affected behavior.

| Experiment | Observed result |
| --- | --- |
| Remove aliases and recover names from producers | With Universal tone, brightness 0.2 and contrast zero, a request for `tone.rgb` and `final` returned `tone.rgb` twice. Keeping the recipe’s explicit `finish.base` label preserved both roles on one result. |
| Drop a Dehaze guide’s camera basis | The picker refused the guide. Carrying the basis on the requested artifact restored the same measured color. The calculation still has its own keyed parameters. |
| Remove all framing aliases | A DP2 Quattro `linear.base` patch at [120, 300, 400, 495] became a 284 × 199 whole image. The same bytes were meant to show a 280 × 195 patch inset by two pixels, with white level 16384. |
| Treat an absent view as inheritance | With baked pixels the unframed output shows full storage. After folding, an unframed alias of a cropped 10 × 8 image incorrectly showed the input’s 6 × 6 crop. Requiring equal explicit view options preserved both views and the Quattro patch. |

**Reuse.** With public labels and picker context preserved and equal declared views required, 41 executed ImageAlias operations across the twelve inspection requests fell to eleven. On the first change from zero sharpening to 0.75 in each cached sequence, Despeckle and Color were reused. Six graphs held 15.5 to 93.2 MB less at completion. These are two originals and a particular edit sequence. They establish neither a general saving nor a reduction in peak memory.

**Timing screen.** Six rotating rounds on the same Mac, reversing the order halfway. Each round timed ten inspection or final requests and twelve cached edits, counted once per request before readback. Median sums were 940 ms on the unchanged processor, 963 ms with the peer adapter and 917 ms with the adapter and conservative alias removal. The adapter alone ran 2.4% slower by this measure. Its instrumentation and conversion to the old schema are included. The combined trial changed cache hits. Check the two changes separately on the integrated build before drawing a performance conclusion.

**Trial proposal.** Require local port names. Use `output` by convention for a single result. Connect multiple outputs by typed handle. Keep graph IDs, stable recipe scopes and public inspection names distinct. Declare a crop target or a storage transfer through the affected port when needed. Keep the complete-table guard. Start with removing aliases that preserve the exact view and interpretation, carrying public names and delivery metadata with the requested roles. Keep changes to framing or interpretation explicit. LinearCodeBase and LinearCodeRgb share bytes but change the sample contract. No trial removed those conversions.

**Limits.** The trial still uses the first slot in legacy diagnostics and did not reverse Texture, migrate its checkpoint and storage rules, or change patch alignment. The picker prototype omitted the heap allocation for its copied basis in retained CPU accounting. Resolve that before using it for admission. After a combined render, the table-only Banding run predicted 6.27 MB of scratch and used 67.81 MB in both orders and the control. Keep this as evidence for [mixed requests](#mixed-output-requests). This trial did not test concurrent admission.

### Peer ports

**Tock A.** The seven prepared nodes use a single output declaration. Rust fields name the local inputs and outputs. Recipes select each result through its handle. The graph owns one list of connected inputs per node. Each input specifies a support rule. An output can override the rules for all inputs with `output_with_support_rule`. No existing output needs to select a subset of inputs. The pipeline owns the choice between valid connections.

Banding identifies its image through the handle when preparing a rectangle or sizing cold scratch for a table request. The table still requires full coverage. A node can share the first input’s storage through a particular output. Texture still has a legacy numerical slot contract. Its layers and change slots have names and a check against the declaration. Other legacy operations still use positional bindings. This slice leaves inspection aliases, checkpoint selection policy, shader code and the estimator’s learning rules in place.

**Review.** Reversing all four migrated multi-output declarations exposed six tests that assumed an ID or a profile position. Check by handle or output ID and exercise both request orders. Reversing RootDetail also changed which of its 12-byte RGB and 4-byte detail samples survived a single restart eviction. The cache now orders only newly admitted siblings by the existing plan. An intermediate version used the temporary execution’s checkpoint list. Two pressure tests caught lost checkpoints when the driver created a fresh execution on a later tick. The persistent cache holds the plan across ticks.

**Support region check.** Both the unchanged processor and the first implementation failed 38 of 143 isolated noise checks. Stand-alone inputs inherited sensor dimensions even after a grid change. Seed the real graph at the operation’s inputs and compare each output on its own grid. The full support region check then passed in the reversed build. The test still cannot check data types it cannot seed or compare on noise.

**Evidence.** The normal release build and a disposable build with the four multi-output declarations reversed matched the pre-slice processor on 47 graphs and 362 executed nodes. The 46 Merrill graphs repeated the [trial checks](#peer-outputs-and-inspection-roles). The Quattro patch also matched its original pixels, view and white level. Requested roots, executed operations, estimated graph peaks, delivery estimates and held bytes matched throughout. Individual observed peaks varied on repeats of both builds. The highest was 543.6 MiB in all three. The partial-hit, restart eviction, scheduled pressure, table, pooling and retained-cell checks passed in both orders. The integrated allocation and support region checks passed.

**Performance.** Six trials per workflow on the same Mac against main at `5d1f44bf`. The comparison used cached baselines for four workflows. All five latency and memory results were within the harness thresholds. Eight-photo warm edits held at 33.2 ms. Eight-photo initial selection moved from 1058.5 to 1077.4 ms in the edit workflow and to 1082.8 ms under pressure. Both changes were below the 31.8 ms threshold. Keep these initial timings with the earlier small differences for the final review. Peak memory changes ranged from −14.1 to +10.5 MiB.

**Checks.** Independent review found no remaining blocker after the cache and diagnostic fixes. All 833 library tests across the two crates passed on the Mac, including four GPU tests that had no adapter inside the sandbox. Workspace Clippy, formatting, documentation checks and all 62 macOS change-gate jobs passed. The full release inventory and other platforms were outside this slice. Ready for owner testing.

### Inspection names and shared results

**Tick B on `0f0e0921`.** An inspection can ask for two names that describe the same pixels. Test whether they can share one physical result without changing what the caller receives. These were disposable release builds. The [earlier trials](#peer-outputs-and-inspection-roles) explain why an absent view must match another absent view, even when the underlying bytes are identical.

**Naming.** Request the source, `final` and an explicit alias from a graph with neutral sharpening immediately before and after that alias. Removing both kinds of identity and taking the surviving producer's name for `final` returned `import.image` instead of the alias. Resolving neutral operations first and then removing plain labels passed but compacted the graph twice. A single pass kept two temporary output IDs per result. A neutral operation forwards both the value and its name. A plain alias with the same declared view forwards only the value. The final result uses the resolved name. Explicit requests keep their original names and order. All four combinations of framed and unframed input and alias gave the original names. Equal frames shared one root. Different frames kept two.

**Picker.** Compare keeping the Dehaze guide in the graph with copying its camera basis onto the requested result and counting its heap allocation. Prepare six requests per geometry on eight Merrill, Quattro and Classic originals, using native, half scale and regional requests where supported. Multiple inspection requests fall back to a whole image. There were 126 requests. Counting patch rebuilds, all 131 guide edges had different declared views. Moving the basis removed no further operations. Both approaches reduced the total node count in the returned plans from 3,353 to 3,137.

**Metal.** On 48 graphs the single pass matched the control on 70 image and patch readbacks, three tables, 14 metadata records, two baked views, six rejected requests and the picker value. The twelve inspection requests executed 11 alias operations, down from 41. These aliases shared buffers already. On the first change from zero sharpening to 0.75 on both originals, hitting the Color checkpoint skipped Despeckle and Color. Six graphs held 15.5 to 93.2 MB less at completion. Delivery estimates matched on all 47 graphs with estimates. The baked view probe had none. Individual observed peaks varied and the largest stayed at 543.6 MiB. The [table-only estimate](#mixed-output-requests) remains open.

**Checks.** The control and two-stage trial passed the same eleven focused Metal tests. The single pass matched the two-stage trial on delivered results, planned roots, execution, estimates and held bytes. Its four pressure and retention checks and 830 non-ignored library tests passed, including the extra alias chain test. Six alternating pairs on the same Mac timed ten inspection or final requests and twelve cached edits before readback, counting each request once. The median sum went from 947 ms in the instrumented control to 931 ms in the single pass. Paired differences ranged from −41 to +113 ms. This screen showed no consistent slowdown. Repeat the comparison against main on the integrated change.

**Owner direction.** The [pipeline author](../docs/architecture/design.md#camera-capabilities-and-the-graph) chooses the photograph's output port, even when a node produces several results. The host decides how to display or serialize it. “Finishing” is a legacy grouping. Shared and camera-specific operations can interleave wherever their inputs and intended photographic effects require. Preserve the existing order during this refactor. [Revisit global Universal Contrast placement separately](./general-raw-editor.md#open-decisions).

**Direct binding trial on `0f0e0921`.** Compare the one-pass prototype above with registering inspection names on existing outputs during recipe construction. For example, `finish.base` names the input to Universal Contrast when active. On Merrill it can refer to either `tone.rgb` or `saturation.rgb`. The direct trials also had to change early inspection stops, duplicate checks and the DNG bake's lookup of `linear.edits-input`. They left the Dehaze guide and sample conversions intact.

| Disposable build | Result |
| --- | --- |
| Bind names to matching ports immediately | Lost the alias after neutral sharpening. The immediate input's view can still change when a neutral stage disappears. The two Color checkpoint hits disappeared and six runs held 15.5 to 93.2 MB more than the single pass. |
| Follow neutral inputs to recover the inherited view and label | Restored the four framing cases and both checkpoint hits. A new label on a sibling branch could still rename the photograph or cause a valid joint request to fail. |
| Resolve distinct named connections in one pass | Kept the chosen name in both branch tests. Equal views shared one physical root. View changes and the picker's camera basis survived. |

**Why the connection matters.** Independent review suggested giving one producer two names, selecting the first as the photograph and requesting `final` with the second. The original renderer delivered both names as two graph roots. The one-pass trial delivered both names from one root. Looking up the last name on the port rejected the pair as a duplicate. In a second test, adding an inspection branch to the input of a neutral edit changed the reported photograph from `import.image` to `alternative` only in the inherited lookup. A registry could preserve the selected connection separately, but the authored graph already has that information.

**Evidence.** All three trials matched the unchanged renderer on the earlier 70 readbacks and on another 81 requests across DP3 Merrill low, DP2 Quattro and SD14. Of those 81 requests, 59 returned 115 images and patches in total. The other 22 were rejected. Some intended comparisons requested duplicate results or unavailable combinations. Follow-up coverage requested six valid pairs separately and in both orders on Merrill, including active Universal Contrast, Color Editor and adaptive masks. All 36 results matched the unchanged renderer in the inherited and single-pass trials. Each combined request matched its separate renders. Preserve the [mixed-request gap](#mixed-output-requests).

**Cost.** Across 267 completed plans including patch rebuilds, direct binding left 5,915 nodes, inherited binding 5,840 and the single pass 5,876. Counts include branches that need no execution. Across twelve inspection requests these builds executed 18, 12 and 11 aliases respectively. Six matched pairs timed the same 22 requests before readback. The median sums were 931 ms for the single pass and 935 ms for direct binding. Paired differences ranged from −26 to +37 ms. The inherited trial was excluded from timing. Seven focused Metal checks including DNG, cache pressure and panning passed on the direct and single-pass builds. The expanded one-pass build passed 832 non-ignored library tests including the trial tests. A separate retained-image check across six originals passed.

**Build limitation.** The Mac's developer tools became unavailable after the first two builds. Later scratch builds used the installed Clang and Rust linker with temporary link metadata from the first single-pass build's system library imports. Repeat the integrated checks with the normal SDK before landing. No production changes or release checks in this tick.

**Returned names on `0f0e0921`.** The host requests `final` and the photographic pipeline selects a port. The request controls preview geometry. The GUI uses the returned `Artifact.name` in presentation snapshots and diagnostics. No display, export, scheduling or cache decision in the caller trace needed that returned name. The public field, one processor test and a [GUI worker assertion](../crates/foveonic-gui/src/rendering/worker/mod.rs) make a change observable. DNG already builds a different graph. These trials kept the current string adapter, DNG preparation and early inspection stops.

| Trial | What a caller gets |
| --- | --- |
| Report the surviving producer | Lost the selected inspection label after removing a redundant alias. |
| Carry a second ID for each output, or walk back from the chosen photograph through neutral edits before compaction | Both preserved existing names. The walk only visits the selected chain and needs the selected port in graph resolution. |
| Keep each request label and forward only value IDs | The photograph always returns as `final`. Explicit inspections keep their names and order. The graph needs no knowledge of the photograph. |

**Why it matters.** In the chain test, a neutral edit follows the port named `picked`. Requesting `final` and `picked` returns two results named `picked` today. Keeping the request labels distinguishes the two even when they share storage. If the pipeline selects `picked` itself as its endpoint, the same request names address one authored port twice and are rejected. Validate duplicates before forwarding. Preserve different views and the picker's camera basis.

**Checks.** Disposable release builds using the normal Mac SDK. The two-ID, selected-chain and request-label trials matched the original across 106 image and patch digests, three tables, two baked views, the picker and six unavailable requests. This includes six pairs rendered separately and in both orders. Both branch tests and four framing combinations passed under each naming convention. A separate build removed stage-name handling entirely from graph resolution. That build and the selected-chain build passed seven focused Metal tests including DNG, panning and cache pressure. The selected-chain and two-ID builds passed all 830 non-ignored processor tests. The request builds passed 829 with only the existing resolved-name assertion failing. The GUI assertion was read, not run.

**Timing screen.** Rotate three modes in the same executable over three rounds. Median sums before readback for ten inspections or photographs and twelve cached edits were 922 ms for two IDs, 927 ms for walking and 929 ms for request labels. The ranges overlapped. All three kept the two Color hits and executed 11 aliases across twelve inspection requests, down from 41. No timing reason to choose a naming convention.

**Retention.** Independent review and a follow-up allocation inventory confirmed a cost shared by all three trials. On a fresh DP3 Merrill low session requesting `linear.edits-input` and `linear.edits`, the names shared one GPU buffer in every build. Removing both aliases moved the [initial checkpoint](../crates/foveonic/src/interactive.rs) to the input of Color. The cache grew by 1,811,904 bytes. Counting cache and delivered buffers once per allocation revealed the larger change. The cache used to share the delivered RGB buffer. Keeping Despeckle instead raised the combined size from 94,698,048 to 142,953,024 bytes. The photograph alone and the photograph requested first alongside `linear.edits` held the same combined bytes as before.

**Keep requested aliases.** Leaving a directly requested label in the graph restored the pair's original combined size. The pair shared the cached allocation and its pixels survived destruction of the session cache and three subsequent edits. This version executed 25 aliases, retained both Color hits and matched all 106 digests. All 830 processor tests passed after updating the name assertion in the disposable build. Review flagged a new dependency. Tone reads Color for the photograph alone and the `linear.edits` alias for a combined request.

**Alternating requests.** On the same original, independent review suggested changing only the requested results on one session. All variants matched the original's 26 pixel digests across 15 requests. The first request mattered even after swapping the order.

| Change | Result on a fresh session |
| --- | --- |
| Forward all redundant labels | Starting with `[linear.edits, final]` held 189,396,096 combined bytes. Starting with `[final, linear.edits]` held 142,953,024. Reversing the order later preserved each total. |
| Keep requested aliases | After `[final, linear.edits]`, switching to `[final]` reran Despeckle and Color. The original ran only Tone. Starting with the photograph alone avoided the repeat. |
| Disable the initial fallback to the first producer in a disposable build | Restored the inspection pair's original combined size by dropping its RGB checkpoint. Repeating the pair reran Despeckle and Color. |

This tests the initial fallback on one Merrill input without an explicit reconstruction pivot. It does not establish the right policy for other graphs. Measure the union of held results and checkpoints, repeat work and changes in request order together. Keep this separate from [availability of mixed outputs](#mixed-output-requests).

**Name change alone.** A final control set the return label during request lookup and kept the original graph and cache code. All 830 non-ignored processor tests passed with the new name assertion. It matched the original on 106 image and patch digests, three tables, all 26 alternating-request digests and the recorded execution and allocation measurements. Both inspection results shared a checkpoint allocation and remained readable after cache teardown and later edits.

### Selecting the photograph after node migration

**Deferred by the owner.** Preserve the current `final` request and returned stage name during migration. After migrating the nodes, revisit whether the host needs a synthetic selector at all. Can the pipeline expose its chosen output port alongside the other available outputs so hosts can request any of them through the same render API? Decide what the host receives when a neutral operation forwards its input. Returning `final` was one trial and remains unapproved.

**Neutral duplicate.** In the [Quattro response replay](#quattro-code-response), requesting `tone.rgb` and `final` together at neutral settings failed with `duplicate requested output` on all four originals in both builds. Both names resolve to the same output ID. With Universal contrast active the two requests returned `tone.rgb` and `finish.tone`. Include this case when revisiting output selection. The migration keeps the current behaviour.

**Discovery cost.** On an M1 Pro at `0f0e0921`, listing Inspect choices with metadata took 1.6–16.6 µs. Preparing a full photographic graph took 3.3–22.5 ms on first use and 0.048–0.442 ms on repeat. These are medians across three release runs per original with default colour edits on blue-parking-sign, DP2 Quattro and SD14. Timings exclude decoding, GPU startup and graph execution. Six Merrill menu entries including `pattern.mask` were absent from the prepared photograph graph. Consider sharing lightweight output declarations with the builders before introducing a separate graph preparation phase.

**Checks to carry forward.** Include the GUI and [scheduler hosts](../crates/foveonic/src/render/scheduler.rs). The [DNG adapter](../crates/foveonic/src/render/recipes/mod.rs) also uses `final`. The trials checked DNG pixels but did not assert the returned label. Investigate the [checkpoint dependence on request order](#inspection-names-and-shared-results) before removing aliases. Neither question blocks node migration.

### Diagnostic needs

**Inspection retention.** For the [publication rule](../docs/specs/render-nodes.md#execution), compare a final-only request with an explicit inspection and a combined request. Check allocation and writes separately from publication and checkpoint retention. Merrill projects `detail.ratio` and computes `texture.change` on demand. Quattro HLP calibration always writes the sampled `hlp.scratch` image at a stride of 16 × 4, then releases it if unrequested. Revisit the cost of that write when migrating HLP calibration. The five focused Metal checks at `0f0e0921` covered selective reconstruction, sparse repair, unrequested highlight planes and two partial cache hits. The HLP finding comes from tracing the shader and executor.

**Migration follow-up.** Apply the [per-output demand check](../docs/architecture/node-memory.md#before-marking-a-node-migrated) to RootDetail. An RGB-only request currently runs both detail passes. Measure how often this occurs and test skipping their dispatches and buffers while preserving the shared first pass. Keep this separate from inspection naming.

**Consumer audit at `3a94930a`.** The 27 side declarations use 25 distinct names. Grouping each name by the first applicable use across recipes gives the following inventory. A name can serve both processing and Inspect. Counts describe the source, not how often a path runs.

| Use | Count | Names |
| --- | ---: | --- |
| Feeds another operation in at least one recipe | 13 | `color.corrected-layers`, `column.layers`, `detail.signal`, `extraction.blue`, `highlight-restoration.mask`, `highlight-restoration.recovery-flags`, `hlp-repair.blue`, `hlp.blue`, `luma-repair.defects`, `noise.global-edges`, `noise.pattern-seed-tiles`, `noise.source-after`, `reconstruction.residual` |
| Selectable image without a downstream processing consumer found | 8 | `detail.ratio`, `detail.raw-ratio`, `hlp.scratch`, `noise.edges`, `noise.layers`, `pattern.mask`, `sensor.blue`, `texture.change` |
| Independently requested engine table | 2 | `banding.rows`, `black.histogram` |
| Unlisted intermediate without a production consumer found | 2 | `raw-color.neutralized`, `raw-color.response` |

[Inspect](../docs/specs/pipeline-inspection.md) selects images, including the sampled calibration image called `hlp.scratch`. The CLI’s inspect command reports source metadata. The profiling examples that capture named images require image results. The [row diagnostics requirement](../docs/specs/row-banding.md) and [histogram behaviour](../docs/render-resources.md) support asking the engine for a complete table without running later stages. An observer attached to a running node cannot by itself satisfy those requests.

**Real-file probes.** On Metal with Merrill row correction enabled, asking for rows alone ran 11 Banding dispatches and skipped correction of the image. Asking for both ran 12. Histogram alone ran one Black dispatch and skipped the mean. Both Black results took two. Each table matched its combined request byte for byte. Neither diagnostic table was published on the final-only path.

The Quattro recipe returned `hlp.scratch` alone. It rejected both raw colour intermediates individually and together with `final`. Independent review identified a second path. Including `finish.base` makes [camera construction](../crates/foveonic/src/render/recipes/mod.rs) request only `final`, then [artifact selection](../crates/foveonic/src/render/artifacts.rs) searches all ports. Both hidden images were returned that way. Each matched across mixed requests. This proves inconsistent availability. Decide which names callers should be able to request before changing validation or removing ports. Publication checks do not measure allocation savings.

**What needs access inside a node.** Eight focused Metal tests passed across RawColorBlend, Banding and Color Field. Tests need the neutralized samples before colour response, patch acceptance decisions and reliability masks. Some tests deliberately supply artificial inputs to one pass. A shared private function can expose that step to tests. Calibration training already shares Shield Noise’s measurement function. Color Field’s solver reads its own state to decide whether to continue. Neither requires a general diagnostic facility.

**Owner direction.** An intermediate belongs in the graph when another node consumes it or a host needs it as a result. Test access alone does not justify a graph port. Revisit the standalone row and histogram requests and the two unlisted raw colour outputs under this rule. Preserve existing callers until we resolve the [inspection contract](../docs/specs/render-nodes.md#ports-and-outputs) and the table requirements above.

**Trial brief.** Compare a private processing function with a named observation at the point where RawColorBlend finishes neutralization. In the latter trial, the test selects an observation for a run. The node briefly lends its existing buffer to the observer. A test that needs the value later owns a separate snapshot. Verify that subsequent writes and recycling remain possible and that disabled capture adds no copies, waits or retained guards. Identify repeated observations by invocation and iteration, and report the region actually computed. A cache hit or skipped step has no observation. A test needing the value runs the node on purpose.

### Dispatch observation

**Owner direction for a trial.** Within one node execution, select a kernel dispatch by its optional name or by its occurrence among calls to that kernel. Named calls still count. Both selectors should identify the same dispatch for logging and capture. Try a repeated kernel across batch boundaries. Decide how to handle repeated names before committing to a lookup API.

**Owner direction on types.** Start with separate abstractions for node ports and shader bindings. Share design principles including typed names, explicit access and one source for each declaration. Consider sharing implementation only after both abstractions demonstrate a common need.

**Compile-time check.** An isolated Naga probe read the actual `fit` entry point in Banding and generated a Rust struct with five named fields using placeholder typed buffer wrappers. The correct call compiled. Rust rejected a missing patch buffer, a float buffer in place of patches, a shared borrow for coefficients and conflicting borrows of one wrapper. Swapping pixels and lookup tables compiled because both are `array<f32>`. Distinguishing their meaning would require additional type information at construction and binding. The probe did not validate binary layout, dynamic sizes, aliases through separate guards or actual GPU dispatch. The current upload and uniform helpers erase type information into `ReadGuard` before dispatch.

**Binding question.** [Banding](../crates/foveonic/src/nodes/sensor/banding.wgsl) already names its bindings and accepts an array of structured patches. [Color Field](../crates/foveonic/src/gpu/field.rs) already derives per-entry-point access from shader declarations. Compare selecting an existing binding by shader name with generating typed Rust handles from the same source. A storage array of floats alone says nothing about its channel layout or valid region. Preserve exclusive writes and avoid another hand-maintained list of slots. Test ordinary dispatches and a value overwritten within a batch. Verify logging can identify the dispatch without enabling capture or changing normal batching.

## Node and kernel survey

At `3a94930a`, all 116 operation variants have a port declaration, a region rule and a path through the 108 execution arms. The following checks update the [earlier survey](#survey-2026-12-04-code-read-nothing-run). Keep the two interfaces separate. Node ports describe the meaning and geometry of a result. Kernel bindings describe the resources one shader entry point can read or change.

### Shader declarations

A disposable test assembled the registered WGSL with its shared helpers, format substitutions and both Color Field modules. Naga validated 335 production registrations across 122 distinct assembled sources, excluding two test kernels. All 1,458 active bindings have names in group zero. They comprise 1,100 storage buffers, 356 uniforms and two storage textures. Generated Rust field declarations compiled for every registration using placeholder buffer and structure types.

| Finding | Consequence for a trial |
| --- | --- |
| 204 kernels have gaps in their binding numbers and 22 declare active bindings out of numeric order. | Keep the shader's actual slot for each named field. Reflect only the resources used by that entry point. |
| 168 uses of writable storage are read-only in the selected entry point. 60 kernels write several resources. | Derive exclusive access from entry-point use. Identify observations by binding. A writable slot can be an unused placeholder. |
| 169 kernels have at least two fields with the same proposed Rust type. | Names help authors bind the intended values. Keep behavioural checks for swaps and validate layouts, lengths and strides separately. |
| 335 registrations have 293 distinct entry names. Both Adaptive Tone gain variants use the same module and entry with different compilation options. | Identify the registered kernel, including its specialization. Keep human labels for display. |

### Migration risks

- **Types across dispatches.** [RawColorBlend](../crates/foveonic/src/nodes/color/raw_color_blend.rs) shares one uniform between two shader modules. Its inactive unsigned mask can reuse the float source. RGB prefilter has a similar fallback. Highlight Restoration writes atomic mask words that subsequent kernels read as ordinary unsigned words. Prove that generated bindings can describe these uses without extra allocations, copies or unchecked conversions in node code.
- **Conditional inputs and batches.** Monochrome, Dehaze, Multiscale and Row Guard assemble different binding lists according to the selected kernel. Color Field borrows a set of resources once for many dispatches. Keep the ability to choose a kernel and reuse resources locally. [BluePattern](../crates/foveonic/src/nodes/sensor/blue_pattern.rs) starts a new trace for each step with the same kernel. Count occurrences within the node invocation independently of trace positions, allocation generations and submissions.
- **Sizing and reuse.** Thirteen [data types](../crates/foveonic/src/graph.rs) still have estimates only, so the exact output allocator cannot serve them yet. Resolve their layouts as each migrates. GeneralBlueRepair may reuse its defect-map input for temporary work while returning a separate blue plane. Texture can pass conditioned tiles through under the filtered tile type. Check ownership, layout and aliasing together.
- **Publication.** The legacy executor arms for ChannelNoise, TwoScaleNoise, RawColorBlend and NoiseContext can return the primary buffer when only a sibling is needed. Confirm reachable requests before changing them. Compare publication, cache identity and memory charges separately from shader writes.

### Evidence and next trial

The static comparison matched binding slots and access for 271 call sites covering 253 distinct kernels. Instrumented Metal runs encountered 326 registrations, including all 82 outside that comparison. The nine without a Metal sighting were BoxContrastApply, BoxContrastHorizontal, DngConvert, DngQuantize, LinearBasis, NoiseEdgeGuide, NoiseRecursiveMean, PurpleFringe and WbMean. Ordinary dispatches checked submitted guard kinds and slots against reflection before encoding. Color Field batches reused reflected masks and the view path used a fixed layout, so those sightings give weaker evidence. Neither check proves Rust memory layout or shader semantics.

All 39 focused graph and shader checks, 343 GPU fixtures, ten maintained original-file tests and the separate Merrill and Quattro diagnostic survey passed in the scratch build. The survey encountered the two known standalone raw colour rejections. The negative binding test tripped the experimental check first. Independent review identified the shared uniform, inactive bindings, scratch reuse and publication risks above. No integrated generated dispatch, performance comparison or release matrix was run.

See the [typed dispatch trials](#typed-dispatch-trials) for the comparison on real calls.

### Simplify nodes before generalizing

**Owner direction.** Apply the [shared principle](../docs/architecture/principles.md#test-an-abstraction-by-simplifying-its-callers) between nodes and inside them. Redesign internals as needed. Preserve useful reuse, performance and photographic outputs within the existing rounding tolerances. Verify consumers before removing unused results. Internal dispatch sequences can change. Keep any larger redesign of highlight recovery separate. In particular, allow Color Field to keep its solver control flow local while testing the common path elsewhere.

**What looked dynamic.** Of the 25 dispatch sites the static comparison could not resolve, nine belong to Color Field's batch machinery. UV conversion and photographic tone each accept a kernel with a fixed argument list. The other 14 choose among known calls. For example, [global tiles](../crates/foveonic/src/nodes/color/reconstruction.rs) checks the component count twice to select the output slot and the kernel. One branch could choose the complete call. [Adaptive Tone](../crates/foveonic/src/nodes/finish/adaptive_tone.rs) tests whether sharing six arguments still pays when one variant omits the regions buffer. These counts describe sites in the survey, not executed work.

**Isolated Metal trials at `3a94930a`.** No change to the graph or production code.

| Node | Local rewrite | Evidence and limits |
| --- | --- | --- |
| [BluePattern](../crates/foveonic/src/nodes/sensor/blue_pattern.rs) | Pass the compact field directly to refinement on the vertical path. Only horizontal cleanup changes samples. | Final blue bytes matched on four sizes × three strengths. Dispatches fell from 26 to 25. At 640 × 480 the node requested three fewer allocations and 307,204 fewer storage bytes. The other steps still use placeholder bindings. |
| [RawColorBlend](../crates/foveonic/src/nodes/color/raw_color_blend.rs) | Give plain and masked neutralization separate entry points sharing the arithmetic. Only the masked call binds a mask. | Eight synthetic comparisons matched neutralized, response and RGB bytes with four dispatches and 11 allocations each. The probe toggled the mask flag on masked controls. All five DP2 Quattro digests matched the earlier survey. Keep the conditional graph input. |
| [Ordered blue repair](../crates/foveonic/src/nodes/sensor/ordered_blue_repair.rs) | Let dark offsets bind the sorted marks. Let directional and general repair bind the packed map. | On one synthetic sequence all three stages matched blue and map bytes at the same dispatch counts. Each avoided one 4 or 8 byte allocation. The trial supplied owned maps directly. General repair needs the directional updates and must still protect a retained map. |
| [Color Field](../crates/foveonic/src/nodes/sensor/color_field.rs) | Move the solution guard into the solver and return it. | Removes the 16-byte stand-in per solve. All 16 focused Metal tests passed, including numerical checks and cancellation. Keep convergence reads and ordered batches. |

**Original files.** A separate build ran both versions on the same inputs during final renders. All three RawColorBlend buffers matched byte for byte on DP2 Quattro and sd Quattro (plain) and sd Quattro H (masked). BluePattern ran on the H. Its output differed from the input and matched across versions at 6656 × 4480. The comparisons covered node results. The probes added readbacks and measured neither latency nor peak memory.

**What stays local and what survives.**

- Try ordinary fixed calls before supporting arbitrary lists or inactive arguments. Check RGB prefilter, Texture and Highlight Restoration for unused inputs. Keep atomic writes and subsequent reads of packed masks safe. Independent review flagged [startup compilation](../crates/foveonic/src/gpu/kernels.rs). Measure that cost before multiplying entry points, particularly for BluePattern's 17 stages.
- Try moving BlueDespeckle's Reject check to tests. Production uses Preserve. Separate the status readback from the shader's status write. Check whether ChannelNoise can route its unchanged input directly to reconstruction while preserving the selectable name, cache behaviour and region planning. TwoScaleNoise really changes that source.
- Preserve real differences in support rules, coverage, storage reuse and publication. See [RootDetail](#rootdetail-trials) and [Banding](#output-roles). Independent review also identified [BlueGuidedReconstruct](../crates/foveonic/src/nodes/color/blue_guided_reconstruct.rs), which reuses the vertical guide as the RGB output after its last read. Allocating every output up front could cost a whole plane.
- Keep optional observation names for meaningful steps in the trial. A removed copy changes subsequent occurrence numbers. Ordinals describe one execution. BluePattern rebinds on each call, while a Color Field batch can reuse bindings.

### Simplifying both sides of a dispatch

**Trial at `3a94930a`.** The [tile copy](../crates/foveonic/src/nodes/color/noise_base.wgsl) repeats the same coordinate calculation for RGB and scalar data. The caller already supplies the component count. Both can write to slot two and use the existing unary image helper. [Adaptive Tone](../crates/foveonic/src/nodes/finish/adaptive_tone.wgsl) already scores coarse and refined candidates, with or without regional terms, in the refinement shader. Region summaries exist before the first search. One fixed call can bind the real buffer even when the global search skips those terms.

| Approach | What the caller still has to know |
| --- | --- |
| Current dynamic lists | Pair each choice of kernel with its own binding list. |
| Complete fixed calls in each branch | Repeat the arguments, including six common ones in three score calls. |
| Share a fixed array | Choose the output slot for tiles and the valid prefix length for each score call. A binding change can silently invalidate the count. |
| Share shader arithmetic and bindings | Select the work and its dimensions. The tile shader branches on component count. The initial global fit binds one additional existing buffer. |

**Checks.** All four approaches matched bytes for RGB and scalar tiles across three geometries, and for the fitted responses and rendered RGB across Natural and Strong at three exposures. The Metal screen rotated the four variants in one build. Medians below cover 64 warm samples per variant over four runs. Each sample waits for the GPU. The fit timings exclude application of the result.

| Milliseconds | Current | Complete calls | Shared array | Shared shader |
| --- | ---: | ---: | ---: | ---: |
| Scalar tiles | 0.982 | 0.983 | 0.983 | 0.981 |
| RGB tiles | 0.990 | 0.990 | 0.989 | 0.991 |
| Natural fit | 3.418 | 3.487 | 3.448 | 3.493 |
| Strong fit | 4.968 | 4.951 | 4.938 | 5.136 |

Dispatch counts matched. Submission counts varied with buffer reuse and clearing. Check the small fit timing differences again on integrated workflows.

**A failed simplification.** Giving each shared shader a single stage name lost the regional candidate fit in the GPU profile. The [session test](../crates/foveonic/src/nodes/finish/adaptive_tone_test.rs) caught this on an edit to limits. Fifteen other tests passed. Independent review found that the [submission ledger](../crates/foveonic/src/gpu/ledger.rs) also uses the stage label and the size class of the workgroup count to learn costs. Combining labels can mix unlike work and change viewport admission.

**Revised trial.** Keep all five named kernel registrations. The two tile stages share one WGSL entry point and the three scoring stages share another. The existing registry can already express this. It preserves the profiling and cost labels and needs no new dispatch API. All 16 unchanged focused tests passed, including the session failure above. All pipelines built and 17 additional kernel and ledger checks passed. The build still creates five pipelines. The byte and timing comparisons above preceded this revision. Startup, scheduling under pressure and end-to-end performance against main remain open.

### Typed dispatch trials

Four isolated release builds at `3a94930a` exercised global tiles, Adaptive Tone scoring and selection, RawColorBlend neutralization and response, BluePattern and ordered blue repair. They used the same shaders, stage registrations and guard rules. The baseline includes the [local rewrites](#simplify-nodes-before-generalizing), including separate masked and plain calls and separate repair resources. The bindings for other dispatches stayed imperative.

| Build | What the node author writes | Finding |
| --- | --- | --- |
| Simplified imperative | Existing helpers or numbered bindings | The unary helper already expresses global tiles concisely. Extra fields are most useful when it is easy to confuse resources. |
| Generated from WGSL | Named fields with types derived from the active bindings for each entry point | Nine argument structures cover twelve registrations. Stage selection remains explicit when multiple stages share a shader. |
| Declared in Rust | The same calls and 40 hand-written fields with names, types, access and slots checked against reflection | A changed slot trips validation. Generation follows the slot automatically. Both catch the same six call-site mistakes. |
| Generated with a second local rewrite | The same generated interface, with simpler BluePattern and ordered repair callers | Steps return their actual result. The selected defect resource determines both group count and dispatch. No extra engine feature. |

**What Rust checked.** Both typed builds rejected a missing recovery mask, float data supplied as a mask, a read used as a destination, a conflicting borrow of one buffer, a scalar matrix element instead of a pair and a different uniform type of the same size. A source and a table of floats remain interchangeable to Rust. The guards still enforce exclusive writes across retained handles.

**Where types start.** Uploads can infer the type from the Rust value. A legacy buffer still needs a type supplied by the caller. Size divisibility cannot distinguish float and unsigned words. One adaptation of an existing guard took the caller's word entirely. Uniform size and array stride assertions also miss field layout errors. In a simulated reflection change, swapping equal-sized fields in a shared RawColorBlend uniform passed both approaches. Validate the layout across both modules before relying on that share.

**What simplified.** The first typed translation of [BluePattern](../crates/foveonic/src/nodes/sensor/blue_pattern.rs) asked the caller for two allocation sizes and then also asked which output to keep. Splitting the local calls into `samples` and `mask` let each caller specify one length and receive one typed result. The shader still requires a small unused output. All 25 dispatches remained. After formatting, excluding comments and blank lines, the node went from 333 lines to 380 in the direct translation and 255 in the local rewrite. Most of that improvement is available independently of generation. The other four node files changed by two lines in total in the last build. The trials also needed 56 shared wrapper lines and 285 generated lines across the five cases.

Independent review identified two remaining risks in BluePattern. Separate Rust enums can reuse a shader stage number and a required input could still use the fallback. The last trial also creates its uniform after storage, which changes allocation order. Preserve the original order when isolating a binding change. In [ordered repair](../crates/foveonic/src/nodes/sensor/ordered_blue_repair.rs) the trial kept the directional map intact when another reader held it. The extra device copy was exactly the 1,536-byte map in the synthetic case.

**Checks on Metal.** Each build passed 17 shader and ledger checks, four comparison probes and 21 focused GPU and original-file checks. All 23 comparison records matched, including final pixels and stage sequences on DP2 Quattro, sd Quattro H and Merrill. All 12 tile and fit activity records matched. Stage comparisons are against the simplified baseline. The raw colour and blue repair prototypes used temporary labels. Keep the established profiling and learning identities when integrating.

Median milliseconds over four interleaved blocks of 16 warm samples per case and build, including the wait for GPU completion. Fit timings exclude applying the response.

| Operation | Imperative | Generated | Rust declarations | Local rewrite |
| --- | ---: | ---: | ---: | ---: |
| Scalar tiles | 0.973 | 0.975 | 0.973 | 0.974 |
| RGB tiles | 0.974 | 0.973 | 0.975 | 0.972 |
| Natural fit | 3.251 | 3.252 | 3.245 | 3.233 |
| Strong fit | 4.370 | 4.357 | 4.338 | 4.329 |


A second screen rotated the same builds over four runs of all three original files. Median seconds for the whole process were 5.68, 5.72, 5.63 and 5.67 in table order. This includes loading, profiling, readback and hashing. It can expose a large regression. It cannot resolve a small change to one dispatch. Check startup, interactive latency, batch throughput and peak memory against main on the integrated build.

**Follow-up.** These trials generated offline from an already compiled baseline, with explicit kernel groups and Rust type mappings. The [graph to shader trials](#graph-to-shader-trials) cover generation from a clean build, typed graph inputs and shared uniform layout. Keep local rewrites useful independently of generation. Named observation and solver batches remain separate decisions.

### Graph to shader trials

**Question.** What can we prevent without describing the same dispatch twice? Three disposable builds at `3a94930a` carried [Tone](../crates/foveonic/src/nodes/finish/tone.rs) and [SharpSignal](../crates/foveonic/src/nodes/finish/sharpen.rs) from typed graph ports to actual shader bindings. A fourth build kept the existing dispatches as a baseline.

**Build.** An empty target directory and a source archive were enough to build the explicit roles version offline with the locked dependencies. The build script and renderer shared the kernel registry, WGSL assembly and clipping constants. Naga reflected each selected entry point. SharpSignal used slots 0, 2 and 3 because the other entry point uses slot 1. The generated Rust used kernel variants, preserving the stage identities even when the test registry changes indices. Moving the shared assembly out of the GPU runtime was the main integration cost. Only these two calls were generated.

**Deliberate mistakes.** A graph read supplies the element type. A table upload takes it from the slice. Only the binding code unwraps the typed views on these paths. The existing guards still own access. The trials left legacy dispatch available elsewhere.

| What the call requires | What it catches | What it costs or misses |
| --- | --- | --- |
| Element type and access | Rust rejected an unsigned mask in place of float pixels. | Swapping the float curve and image compiled. Detail and mapped RGB both reduce to floats. |
| Explicit resource roles | Rust also rejected the curve swap and a detail destination for mapped RGB. | The generator repeated the expected graph kind or upload role for each storage binding. WGSL cannot infer those meanings from identical arrays. |
| A table declared in WGSL | Wrapping the curve array in a single-field `Table` struct made Rust reject both sides of the swap. The shader still uses the array length. | No list of storage roles. The generator recognizes the table declaration. Images with the same element type and access remain interchangeable at dispatch. |

**Uniform layout.** Swapping `neutral` and `gains`, both four floats, kept the [RawColorBlend](../crates/foveonic/src/nodes/color/raw_color_blend.rs) uniform size unchanged. A test comparing shader layouts caught the change in one module and missed it in both together. Checking each module against the Rust struct rejected the double change at compile time. Compare field offsets, element types, vector widths and total size. The trial covered vectors of 32-bit words and scalar storage arrays with four-byte stride. Nested arrays and matrices need their own evidence. Tone's `exposure` field maps explicitly to `ScalarParams.value`.

**Where a lint helps.** The existing [unary helper](../crates/foveonic/src/gpu/context.rs) already hides the three positional slots. Checking the active bindings and workgroup size passed for 12 kernels used by its callers. Moving the LinearBasis output or changing its workgroup failed the predicate. SharpSignal has three active bindings but a gap, so it cannot use the helper unchanged. The survey used a manual list. A maintained check should get coverage from the helper's callers or registration. It cannot see a swap of two Rust read guards. Avoid a second kernel inventory.

**Metal checks.** All four builds passed the same 41 focused unit and nine GPU and original-file checks. The element build added the shared layout test and the table build added both that and the unary check. For each build, 21 renders of `blue-parking-sign.x3f` at quarter scale with a 613 × 409 output matched the baseline bytes and GPU cache totals. The three profiled renders matched executed nodes and stage sequences. The first ran SharpSignal and Tone. Alternating exposure ran only Tone.

Six rotated blocks per build measured 16 warm edits each, through GPU completion and before readback. Median block times were 1.304 ms for baseline, 1.289 ms for elements and 1.303 ms for explicit roles. A separate paired run gave 1.298 ms for baseline and 1.286 ms for the WGSL table. No warm regression stood out. This screen says little about SharpSignal timing, startup, peak memory or other backends. Compare the integrated build against main before landing.

**Agreed for inputs.** When two inputs have the same type and access, we can rely on a [GPU test](../docs/specs/render-nodes.md#ports-and-outputs) that would catch a swap. A separate Rust type for each input needs another justification. The PhaseExtraction trials below exercised outputs.

**Two float outputs.** [PhaseExtraction](../crates/foveonic/src/nodes/sensor/phase_extraction.rs) writes RGB and blue in one dispatch. Reversing the pair of guards it returns compiled. The three parameter tests still passed. All five [Metal tests](../crates/foveonic/src/nodes/sensor/phase_extraction_test.rs) passed on the control and failed on the reversal. These tests exercise the node return value directly, before graph publication. The shader bindings were unchanged. In [typed nodes](../crates/foveonic/src/graph/contract.rs) each image already carries its output slot, which the [executor](../crates/foveonic/src/render/execute.rs) uses when collecting results. Keep that association when migrating this node.

A separate Metal probe swapped write slots 2 and 3 in a direct call to the [shader](../crates/foveonic/src/nodes/sensor/phase_extraction.wgsl). Both buffers held 16 bytes, enough for either output of one cell. The first RGB and blue values changed from 7 and 13 to 13 and 7 for triplets, and from 7 and 2 to 2 and 7 for packed cells. Element type, access and sufficient capacity cannot distinguish these destinations. The real node requests 12 bytes for RGB and 4 or 16 for blue. The probe bypassed graph sizing and generated calls. It does not establish a defect in the current node.

**Recommendation after independent review.** Pilot the WGSL table and Rust layout checks. The review identified duplicate kernel names and layout code, and an overly permissive address-space check. The revised prototype derives each kernel name once, shares the layout check and requires storage for the unary input and output. The generated calls stayed identical after the review changes. All 43 unit and nine focused checks passed again, and the 21 renders still matched. During migration, check whether named bindings and existing output slots suffice before adding more roles. Keep the unary helper where it fits. The [pilot](#typed-dispatch-pilot) covers only these calls and uniform checks.

### Typed dispatch pilot

**Scope.** [Tone](../crates/foveonic/src/nodes/finish/tone.rs) and [SharpSignal](../crates/foveonic/src/nodes/finish/sharpen.rs) supply named arguments. The [build script](../crates/foveonic/bindings.rs) generates calls from the entry points the [renderer](../crates/foveonic/src/gpu/pipelines.rs) compiles. The registry and clipping layout are shared between the build host and the renderer. Both shader modules use the Rust uniform's field names. The extra host compilation of Naga is the main build cost. The shipping renderer does no additional reflection.

**Which checks belong where.** The [port kind](../crates/foveonic/src/graph/contract.rs) supplies the shader element type. Calls borrow the graph read or a mutable image directly, retaining its kind through dispatch. Uploads supply the type of a table or uniform. Tone distinguishes its curve with a WGSL table. The generator supports scalar storage arrays and uniform vectors of 32-bit floats or unsigned integers. Each of the two RawColorBlend modules is checked against the same private Rust struct. Their calls remain handwritten. A test build checks the unary helper's slots and grid at actual calls using the existing shader write audit. Unexercised calls get no such check.

**Negative checks.** An isolated copy of the integrated code failed to compile for each deliberate error. We exchanged Tone's image and table, omitted the table, passed a mask to SharpSignal and borrowed its destination immutably. Swapping `neutral` and `gains` in both RawColorBlend modules failed the Rust offset checks for both fields in each module. These were disposable probes.

**Independent review.** Two high-pass tests still supplied their own slot numbers, parameter packing and dispatch sizes. They now run the prepared node through the same test helper as Highlight Restoration. Both sharpening fixtures and all eight restoration checks passed. A clean release build with the comparison probe matched the 21 baseline renders in the [trials](#graph-to-shader-trials) exactly, including cache bytes and profiled execution order.

**Integrated checks.** The macOS change gate passed 61 of 62 jobs on its first run, including 343 core GPU tests, 46 GUI checks on original files, browser checks and native app scenarios. Five tests in the Python job copied the build script into a dependency-free project without the shader sources. Moving the shader imports into the generator let [that fixture](../scripts/test_build_identity.py) supply an empty generator while exercising the real identity code. The complete Python job passed on rerun. The generated calls and layout checks in a normal processor build stayed byte-identical. On the revised build all 41 focused unit and 28 GPU and original-file checks passed, along with workspace and WebAssembly Clippy, formatting and documentation checks.

**App comparison.** On M1 Pro, six trials per build against main at `5d1f44bf`, with separate peak memory runs, put all five workflows within the harness's noise thresholds. Initial selection took 156.9 vs 155.9 ms and the Quality edit took 16.6 ms on both builds. Eight-photo warm edits took 33.1 vs 33.2 ms and 58.2 vs 58.3 ms under pressure. These figures cover the branch as a whole.

A fresh repeat of the Quality and two-photo cache workflows reversed the two larger differences. Quality peak memory went from a 31.7 MiB increase to a 1.2 MiB decrease. Foreground zoom went from 7.1 ms slower to 6.4 ms faster. First foreground exposure measured 1.8 and 2.4 ms slower in those runs. Keep that action in the end-of-refactor comparison. Neither run established a regression. Linux and Windows were outside this pilot's checks.

**For owner testing.** Open a Merrill photograph with sharpening enabled. Change exposure in Fit, then inspect a native patch. Toggle sharpening between Auto and zero and check fine detail and borders against a fresh render.

### Broader node trials

**Question.** Can a node own its typed graph connections and dispatches without taking on cache policy, buffer accounting or knowledge of its neighbours? Disposable release builds started from `76ecc403`. The first trials changed one group at a time. A follow-up combined three nodes.

**How far the pilot reaches.** A build probe inspected the active bindings of the 309 ordinary entry points assembled by [the registry](../crates/foveonic/src/gpu/kernels.rs). It excluded the separately assembled Color Field solver. 79 met the pilot’s basic shape constraints, including one uniform with vector fields and scalar storage. Another 57 failed only the uniform array check. These counts screen shader shapes. They say nothing about matching Rust field layouts, the size of the work grid, which arguments mean the same thing, or how many calls are worth generating.

| Case | What the trial exposed |
| --- | --- |
| CodeGain, MaskImage and ExtractBlue | Compare a port struct per node with a shared input and output pair for pointwise operations. Both move the read rule next to the node. The shared pair saves a short declaration but two nodes with identical kinds would share a port type. ExtractBlue is also called inside ChannelNoise. A borrowed write target lets the same shader write either its named result or a temporary blue plane. |
| PhaseExtraction and RootDetail | The two phase outputs have different grids. RootDetail has a pointwise RGB output and a detail halo. The [shared read rule](#rootdetail-trials) worked with both. RootDetail’s horizontal pass reads temporary planes from earlier passes. Typed read and write borrows let the same call interface accept those planes and declared results. Only results can be returned to the graph. |
| RawColorBlend | Both intermediate outputs read pointwise from every active input. RGB needs a halo. The masked and plain entry points share arithmetic and a profiling label. A separate plain signature removes the false mask binding. A typed YUV intermediate still needs a representation independent of sensor RGB. |
| BluePattern and Adaptive Tone | The 26 pattern steps use local temporaries. Adaptive fitting submits groups of trials and application can write a larger temporary before cropping. The shader workgroup size alone cannot say how many groups to submit. Keeping both full and cropped paths added a branch over target types. The trial put cropping knowledge in the graph. That dependency and a net 393 extra substantive Rust lines across the two cases argue for another simplification pass. |

**Checks on Metal.** The simple variants and unchanged renderer each passed 38 focused unit tests and 19 GPU checks including a 1023 × 679 probe through the graph and direct blue helper. Across six alternating runs with 16 warm samples per run, median ExtractBlue times were 1.58, 1.57 and 1.57 ms for unchanged, explicit and shared ports. CodeGain took 1.96, 1.83 and 1.51 ms. The variants also changed allocation and tracing. These timings screen for regressions and cannot isolate a port abstraction’s cost.

The PhaseExtraction and RootDetail build passed 820 enabled tests and 16 focused Metal checks. All 16 RootDetail crops and 12 cache records matched the [earlier trials](#rootdetail-trials). Raw and calibrated phase outputs each survived a partial hit in either order. Swapping the two same-type scratch reads of the horizontal detail kernel compiled. Both existing pixel tests failed at the first detail sample, −694 instead of 387. This tests binding order independently of returned slots.

**A test defect.** The wider Classic sweep failed on `dp2-dpreview.x3f` in both the unchanged and graph builds. At half scale the stored grid was 1336 × 896 and the photograph occupied 1320 × 880 cells. The [assertion](../crates/foveonic/src/render/recipes/classic/preview_test.rs) compared against the 90° display dimensions. Comparing the unrotated crop dimensions in two disposable builds passed all four scales and cached versus fresh edits on this file. Carry that fixture into a separate test correction.

**Publication changes future work.** All 16 focused RawColorBlend checks passed, including all seven nonempty output sets with and without a mask. On a synthetic 31 × 14 graph, all requested hashes matched across 72 observations per implementation. Returning only requested outputs changed 24 records. With a cold cache, asking for a side alone saved one 5,208-byte live image. Both paths reran the node for RGB. After a previously retained RGB was evicted, the current side-only run refilled its cache entry. Selective publication forced four passes on the next RGB request. Keeping the current publication matched every record. This establishes a graph consequence. The [mixed request path](#diagnostic-needs) does not establish that a host relies on this sequence. Resolve which intermediates are public before changing it.

**Complex cases.** 41 focused unit and 14 Adaptive Tone Metal and original-file checks passed, including regional renders, panning, fit reuse and exposure invalidation. The profile still needs to distinguish individual passes and account for their batches. The generated calls repeated layout checks across entry points and some prototypes exposed private parameter types. Keep uniform checks in the module that can see those fields.

**Independent review.** A mutable dereference in the raw colour trial would let a caller replace the entire storage of an output slot with scratch. The graph trial reduced a read to its element type before any local helper saw it. Keep ownership with the allocated image, retain the kind until binding and let the shader borrow access. Allocate through the running node. Give any crop helper a borrowed destination. Avoid teaching graph ports how to run a particular finishing operation.

**Grid mismatch found in review.** In a deliberately inconsistent graph a 2 × 2 CodeGain preparation received a 3 × 2 source. The old node described six pixels and returned 48 bytes for four. The shared trial allocated 72 bytes but computed only four correct pixels. The allocations were distinct, so this does not prove stale samples were recycled. Keep a single source of dimensions where possible. Where a prepared grid is part of the key, check it against the invocation before allocating or dispatching. No normal camera recipe was shown to produce this mismatch.

**Photographs and timing.** Each of the three larger builds matched the baseline’s three final camera hashes and stage sequences and 21 Merrill edit records, including cache bytes, across four rotations. Warm exposure edits ran Tone and cannot time the new work. Other GPU checks overlapped the first timing run. A separate four-round Metal screen rotated the builds with no concurrent GPU checks. Medians are profiled full render milliseconds through GPU completion, excluding pixel readback.

| Original | Unchanged | PhaseExtraction and RootDetail | RawColorBlend | BluePattern and Adaptive Tone |
| --- | ---: | ---: | ---: | ---: |
| DP2 Quattro | 852.3 | 853.1 | 868.7 | 901.6 |
| sd Quattro H | 1130.0 | 1065.4 | 1107.2 | 1057.7 |
| Merrill blue parking sign | 935.4 | 879.1 | 949.3 | 902.5 |

DP2 was slower in all four rounds of the last build even though it ran neither of its changed nodes. The sd Quattro H exercised BluePattern and Merrill used Adaptive Tone. Both Quattros exercised PhaseExtraction and RawColorBlend. No file in this screen timed RootDetail. Recheck DP2 and a Classic edit in the integrated comparison. These short runs establish neither a speedup nor the cause of the DP2 difference.

**Combined trial.** Putting CodeGain, PhaseExtraction and RootDetail in one build kept each node’s own port type and converted graph kinds to shader elements at the binding boundary. The CodeGain check rejected both invalid requests before allocation. Both valid calls returned six correct pixels. All 820 enabled library tests, 33 focused GPU checks and the corrected Classic fixture passed. Independent review confirmed the 24 render digests, 28 crop and cache observations and two simple graph records matched. Uniform visibility and central registration still need work. The combined build has no dedicated performance or memory comparison.

A separate negative probe on the graph trial attached 12 × 12 and 26 × 6 RootDetail preparations to a 13 × 12 source. Both ran and changed the RGB and detail hashes while reporting 13 × 12. The second has the same pixel count. A byte-length check alone cannot detect that mismatch.

**Agreed scope.** Take CodeGain, PhaseExtraction and RootDetail through tock together. Use named port sets, borrowed shader reads and writes, private scratch and the shared read rule per output. Keep trace grouping intact. Resolve grid ownership explicitly for CodeGain and RootDetail and assert the malformed cases, including equal pixel counts. Keep checks beside private uniforms. Leave the generic port pair, node-specific graph helpers and interchangeable scratch and output storage behind. Keep RawColorBlend publication, diagnostic access, complex multi-pass simplification and rectangular storage separate. Run a combined performance and memory comparison against main before landing. Linux, Windows and the application gate were outside these disposable trials.

### Three-node implementation

**Scope.** The [broader trials](#broader-node-trials) led to one implementation for CodeGain, PhaseExtraction and RootDetail. The [prepared node](../crates/foveonic/src/graph/contract.rs) declares named ports and runs the algorithm. Recipes connect inputs and select siblings by handle. The executor still owns publication after cache lookup. Neither cache keys nor scheduling rules changed.

- [CodeGain](../crates/foveonic/src/nodes/color/code_gain.rs) keeps its keyed grid and Q12 gain. A mismatched invocation fails before output allocation.
- [PhaseExtraction](../crates/foveonic/src/nodes/sensor/phase_extraction.rs) declares the source layout and the blue grid alongside the RGB output. Both outputs need all source cells. The test runner now resolves each declared grid.
- [RootDetail](../crates/foveonic/src/nodes/finish/root_detail.rs) declares pointwise RGB reads. The side output overrides the support rule for all its inputs with a two-sample halo. The builder expands side reads after the declaration, so the rule also covers inputs declared later. Keep different per-input overrides out until a node needs them.

**Shader boundary.** Each node includes its generated calls in a private module so Rust can check the uniform fields there. The [build script](../crates/foveonic/bindings.rs) still selects kernels centrally. A node retains the sample kind up to the binding expression. A shader borrows the storage element type for reading or exclusive writing. A scratch plane offers those same borrows and has no graph slot. RootDetail uses two such planes across three passes. Its signed response table uses the same single-array WGSL layout as Tone’s float table. Keep the existing local profiling groups. Same-element binding order still relies on pixel tests.

**Independent review.** The first implementation skipped CodeGain’s clear on reuse. The signed ramp was below the recycling threshold, so the revised node preserves the clear. PhaseExtraction now takes its exact input length from the same kind it declares. A real graph test sends both undersized and equal-area wrong shapes to all three nodes. It replaced two separate checks and covers the moved phase check. The reviewer confirmed all findings were resolved.

**Correctness.** The revised release build passed 820 enabled processor tests and 44 focused Metal and original-file checks. The [Classic preview test](../crates/foveonic/src/render/recipes/classic/preview_test.rs) compares the stored crop to the root grid before display rotation. Formatting, native workspace Clippy, WebAssembly Clippy and documentation checks passed.

**Comparison with `76ecc403`.** Matching release probes on Metal agreed on all 16 RootDetail patches, 12 cache observations and 24 camera and edit records, including stage sequences. Recorded output, scratch and peak bytes matched across 26 RootDetail and two PhaseExtraction executions. Four alternating blocks produced 200 additional renders per build with identical pixels, dimensions, cache bytes and operation order across Classic DP1, DP2 Quattro and sd Quattro H. Median first renders at quarter scale with Strong response took 72.1 vs 71.2 ms, 193.5 vs 199.3 ms and 180.9 vs 181.5 ms respectively. DP2 moved in opposite directions in different blocks.

**Application comparison with main.** Six fresh trials per build on M1 Pro against `5d1f44bf`, with separate memory trials, put all five workflows within harness noise. Warm edits took 16.6 vs 16.6 ms for one photo, 33.2 vs 33.1 ms for eight and 58.3 vs 58.4 ms under pressure. First foreground exposure in the two-photo cache workflow took 6.6 vs 6.3 ms. Its initial selection took 276.8 vs 289.4 ms. Peak memory differences ranged from −9.5 to +25.3 MiB. Treat single-photo startup as inconclusive. Its median fell from 162.2 to 7.6 ms while the 95th percentile stayed near 175 ms.

**Additional Metal checks.** A second paired run added 30 SD9 renders and 20 Quattro renders per build. Pixels, dimensions, cache bytes and operation order matched. Both builds passed the SD9 low-ISO filter toggle for photographic and DNG brightness. Output, scratch and peak bytes matched over 17 CodeGain, 19 RootDetail and ten PhaseExtraction executions. Four more alternating full-resolution runs per build matched all three camera digests. Median times against `76ecc403` were 671.3 vs 673.7 ms for DP2 Quattro, 852.3 vs 856.6 ms for sd Quattro H and 666.2 vs 655.9 ms for Merrill. The earlier DP2 slowdown in the BluePattern and Adaptive Tone trial did not recur in this migration.

**Change gate.** All 62 macOS jobs passed, including the web build, original photographs and native GUI scenarios. Linux, Windows and packaged release checks were outside this slice.

**For owner testing.** On a low-ISO Classic image such as SD9, toggle reconstruction and compare brightness and edge detail in Fit and at native zoom. Check a rotated Classic preview. On Quattro, switch between Fit and zoom after an exposure change and compare with a fresh render. The automated cache checks also request sibling outputs in both orders.

### RawColorBlend diagnostic trials

**Question at `8ef3abb7`.** What must a host be able to request, and how can tests see values that a shader later overwrites? Keep [Inspect and Difference](../docs/specs/pipeline-inspection.md), [node output lifetimes](../docs/specs/render-nodes.md#ports-and-outputs), graph reuse, pixels and profile stages intact. These were disposable release test builds on Metal.

**Consumer trace.** The [Quattro catalogue](../crates/foveonic/src/render/recipes/quattro/inspection.rs) exposes `raw-color.rgb`. Difference can compare it with its input and use it as the input to Sector Color. Neither `raw-color.neutralized` nor `raw-color.response` has a downstream graph consumer or an entry in the engine or GUI lists. The [mask test](../crates/foveonic/src/nodes/color/raw_color_blend_test.rs) reads the neutralized samples. The response feeds the node's own RGB to YUV conversion. The [earlier table probes](#diagnostic-needs) show a distinct use for independently requested Merrill rows and histograms.

**Mixed requests.** [Camera construction](../crates/foveonic/src/render/recipes/mod.rs) replaces the entire list with `final` if any name starts with `finish.`. [Artifact selection](../crates/foveonic/src/render/artifacts.rs) then searches the built graph. This has effects in both directions.

- On DP2 Quattro and sd Quattro H, the two unlisted images failed alone and together with `final`. Requesting `finish.base` with either or both in four combinations per camera returned them. With Universal contrast enabled on sd Quattro H, `finish.tone` exposed them too. Removing the ports deliberately changes these calls to errors. The public engine method accepts names from outside the repository.
- Independent review suggested checking an explicitly constructed [Tiger recovery mask](../crates/foveonic/src/render/recipes/quattro.rs). On sd Quattro H this listed image succeeded alone and with `final`. The committed build lost it with `finish.base` in either order and with `finish.tone`. The original probe used inactive contrast and could not test this last case.

**Initial three approaches.** All removed the two unlisted ports and their pointwise read rules. RGB kept the three-sample halo. Each released neutralized RGB after response and response RGB after conversion. All passed the packed-mask and chroma checks. For 16 request sets per camera, the only changes in success were the eight mixed requests with `finish.base`. The other 19 returned images matched byte for byte. Eight edit, repeat and native-region renders matched on pixels, executed operations and retained cache bytes. Both full renders matched on pixels and GPU stage order.

| Trial | What the test can do | Cost or limitation |
| --- | --- | --- |
| Private function | Call the same neutralization dispatch and read its result directly. | The first test duplicated pass setup and bypassed the surrounding calls. |
| Local callback | Exercise the whole algorithm and copy only a selected value. | The node names observation sites. A GPU copy uses another submission. A caller can clone a borrowed read guard, extending its lifetime and preventing an exclusive write. |
| Dispatch capture | Select a kernel write by reflected WGSL field and optional name or occurrence. Snapshot it in queue order before it changes. | Requires encoder access. A copy between dispatches requires a pass boundary. The test instrumentation needed separate handling for the Color Field registry. |

**Capture stress test.** Both intermediate snapshots matched the four original mixed-request hashes. A cached edit produced no capture. A native-region request exposed the actual working allocation, which exceeded the displayed patch. Logging alone tracked 128 Color Field dispatches in two submissions without device copies or readbacks. Capturing five 36-byte states between writes still took two submissions and matched independent CPU equations. The probe labelled the first backward step of each batch inside the batch loop. Caller-provided batch labels remain untested. Selecting that label returned occurrences zero and 32 in order. Selecting 64 returned nothing. Requesting the same event by both selectors made two copies. Timing queries still worked with capture.

The probe scoped counters to a synchronous test closure. It lacked node identity, region metadata and a safe reset for repeated use of the same probe. The first test build also left unguarded calls into a test-only module. Discard the instrumentation. Any future facility needs a real second caller, unambiguous execution scope and a check outside test builds.

**Memory control.** Holding both guards until return in the same build reproduced the original full-frame node peaks. Releasing them at last use reduced those peaks from 268 to 124 MiB on DP2 Quattro and 427 to 313 MiB on sd Quattro H. Both whole-graph peaks stayed unchanged at 1,100 and 1,459 MiB respectively. Allocator reuse affects the exact differences. The reduced final renders kept four dispatches and six submissions with no RawColorBlend device copies or readbacks.

**Review follow-up.** The revised private helper owned mask validation, the uniform, allocation and dispatch dimensions. Both the isolated mask assertion and the complete path ran. The trial also kept explicit camera names when translating finishing names to a request for `final`. All six artifacts in the three previously failing recovery-mask pairs matched separate renders. Both camera-specific comparison pairs matched with and without `finish.base` (DP2 used `shading.rgb`, sd Quattro H used `noise.rgb`). Both cameras returned `linear.edits-input`. The inactive `brightness.input` was unavailable in both forms. Do not use the GUI list alone for validation. A comparison can require a result the GUI does not offer in its menu.

**Performance screen.** Four alternating full-resolution runs with GPU timestamps kept the camera and stage digests. On DP2 Quattro the median was 882 ms for the original, 873 for the helper, 888 for the callback and 893 for dispatch instrumentation. On sd Quattro H it was 1,074, 1,129, 1,116 and 1,073 ms respectively. The helper was slower in all four sd Quattro H pairs. Four further pairs repeated that signal (1,064 vs 1,124 ms).

**Warm timing control.** The revised helper also moved table uploads after the first dispatch. With the same full-resolution sd Quattro H and two warm-ups per process, unprofiled medians were 738.4 ms for the original (16 samples), 734.8 ms with early release and 741.3 ms when holding both guards (eight each, alternating within each process). With timestamps the corresponding warm medians were 1,052, 1,042 and 1,027 ms. All hashes matched. Neither warm check isolates the reason for the first-render result. Repeat cold and warm measurements on the integrated design.

**Why mixed requests need a separate decision.** Independent review identified camera policies that check for exactly `["final"]`. A further trial kept the original node and varied only the translation. With a native DP2 Quattro source, asking for `finish.base` and `raw-color.rgb` together dropped retained cache bytes from 482.1 to 358.4 MiB. The next patch matched on bytes and executed operations. The same check with Merrill's `black.histogram` preserved the cache and patch. Quattro and Merrill base hashes matched their standalone renders. Classic and Quattro can also switch processing paths when given a linear output name. On Classic DP1 a previously unavailable pair with `linear.edits-input` became available. The first comparison failed because the buffers were 2,688 × 1,792 and 2,640 × 1,760. In the aligned 600 × 400 views, 33,505 of 720,000 RGB samples differed. Maximum absolute error was 0.00004143. The standalone view matched across both translations.

**Fourth approach after review.** Test the mask through the only RGB result. Use the existing response bypass so the fixture measures neutralization through the real conversion and chroma limit. Render a 13 × 6 coloured grid with no flags, all flags and the original sparse packed flags. The sparse pattern leaves at least two samples of each state in every clamped 7 × 7 neighbourhood. Check all three channels of both controls and compare each sparse pixel with the corresponding control. Exactly 16 of 78 pixels changed. This passed on both the original node and the single-output trial, which also matched all 19 common image hashes, eight session records and two full camera digests. Real files exercise the ordinary response shader. No diagnostic API or special helper was needed.

The fourth trial's four paired, timestamped first renders measured 882.0 vs 883.1 ms on DP2 Quattro and 1,125.1 vs 1,081.6 ms on sd Quattro H. Camera pixels and stage labels matched. The earlier helper slowdown did not recur in this trial. Timing varied across runs, especially on sd Quattro H.

**Agreed scope.** Make `raw-color.rgb` the only RawColorBlend graph result. Keep the two earlier values as private storage and release them after their last reads. Test the mask through RGB. Preserve both Merrill tables and the selectable `hlp.scratch` image. Defer general dispatch observation until a caller needs it. Keep mixed-request translation in its own tick with cross-family checks of explicit demand, checkpoint selection and colour response. The first rollout would stop returning the two unlisted RawColorBlend names in mixed requests. The listed recovery-mask bug remains open.

### RawColorBlend implementation

The [node](../crates/foveonic/src/nodes/color/raw_color_blend.rs) returns one RGB buffer. It releases neutralized RGB after submitting the response pass and response RGB after conversion to YUV. The graph retains the three-sample halo for each input. The recipe, dispatch order, shader code and shared trace stay intact. No new test hooks or observation interface were needed.

The [packed-mask test](../crates/foveonic/src/nodes/color/raw_color_blend_test.rs) compares every output pixel against unmasked and fully masked controls. A [Quattro inspection test](../crates/foveonic/src/render/recipes/quattro/preview_test.rs) checks that requesting `finish.base` together with `raw-color.rgb` succeeds and that each private name fails in the same request. Independent review found no blocker. The test accepts rejection at either recipe validation or artifact lookup without requiring a particular error message.

**Checks against `8ef3abb7`.** On Metal, 19 shared image digests, eight session renders with operation order and retained bytes, and both full Quattro images and stage lists matched exactly. Of 32 request sets, eight formerly returned a private buffer beside `finish.base` and now fail. On both cameras an already invalid pair of `raw-color.response` and inactive `finish.tone` now reports the unavailable response first. The listed recovery-mask issue above remains separate.

RawColorBlend’s measured peak fell from 268 to 124 MiB for DP2 Quattro and from 427 to 313 MiB for sd Quattro H. Graph peaks stayed at 1,100 and 1,459 MiB. The reduced final renders kept four dispatches and six submissions with no device copies or readbacks in the node.

**Performance and validation.** Four alternating full-resolution pairs on Metal measured median first renders of 897.2 → 880.1 ms on DP2 Quattro and 1,097.6 → 1,070.0 ms on sd Quattro H. The ranges overlapped. The first disposable comparison build picked up a stale engine from the regional trials. Rebuilding the engine from the checked-out sources fixed the build. Future experiments sharing a target directory should refresh every changed crate.

The M1 Pro comparison of snapshot `cd716006` against main `5d1f44bf` found latency and peak memory within noise across initial selection, warm quality editing, cache workflow, eight-photo editing and memory pressure. Warm edits measured 16.6 → 16.6 ms for one photo, 33.2 → 33.1 ms for eight and 58.2 → 58.3 ms under pressure. All 62 macOS change-gate jobs passed, as did the focused mixed inspection test, formatting, native and browser Clippy and documentation checks. Linux, Windows and packaged release checks were outside this slice.

**For owner testing.** Open a DP2 Quattro or sd Quattro H photo with coloured highlights. Inspect the raw colour result and Difference, then switch to Final and pan at native zoom. Compare with a fresh render at the same settings.

### Mixed output requests

**Target.** Each compatible output keeps its [standalone meaning](../docs/specs/pipeline-inspection.md#requirements). Carry the explicit camera and finishing requests through recipe construction. Combine their dependencies and support regions before deciding what work can be shared.

**Gap.** [Request preparation](../crates/foveonic/src/render/recipes/mod.rs) can substitute `final` for the camera targets or clear the requested region. The [artifact lookup](../crates/foveonic/src/render/artifacts.rs) can then return only what that recipe happened to build. The [camera trials](#rawcolorblend-diagnostic-trials) show why simply appending names is insufficient. The [Banding trial](#rectangular-storage-trials) found a 500 × 500 request that became a whole image.

**Merrill example.** During the [inspection order change](#merrill-inspection-order), prepare a photographic recipe for `sunlit-red-flower.x3f` with Sunlight and Standard. Both `highlight.density` and `finish.base` work individually. Both request orders together report unavailable `highlight.density`. The shared dispatcher replaces the camera request before the layer builder sees it.

**LOW Quattro follow-up.** Check whether combining native blue inspection with a reduced preview can place both blue extractions under the same cache name. No incorrect reuse has been demonstrated.

**Revisit after node migration, or sooner if blocked.** Compare separate calls with both request orders. Cover sd Quattro H recovery mask plus active finishing, Merrill regional final plus row table, and Classic and Quattro linear and finishing combinations. Check visible geometry, sampling and pixels for every named result, including Difference inputs. Keep the private RawColorBlend names unavailable. Measure retained bytes, executed stages and the next pan separately. Shared work and cache choices can legitimately differ.

### Rectangular storage trials

**Agreed terminology.** A `SupportRule` determines an input’s support region from a requested render region. Each support region becomes a render region upstream during [demand propagation](../docs/specs/processing-graphs.md#regional-demand). The output grid’s extent gives its dimensions. The buffer’s physical coverage describes which part of that grid is stored. Both are separate from the requested regions. The peer-port implementation uses this naming throughout the graph and node interface.

**Question at `8ef3abb7`.** Which work belongs to a node when only part of an image needs storage? The engine propagates demand using input reads. It carries the renderer’s storage callback through `RegionRequirements` without using it. The [resolver](../crates/foveonic/src/graph/regions.rs) needs that choice later, after it knows all output demands and upstream storage.

Four disposable release builds exercised Banding, Monochrome Histogram, AdaptiveTone and TonalRanges. Counts below are allocator calls during one resolution of a small graph, excluding graph construction. The four cases are a Banding patch, that patch plus a whole row table, a finishing patch and that patch with a reusable broader result.

| Approach | Patch | With table | Finishing | Reuse | What changed |
| --- | ---: | ---: | ---: | ---: | --- |
| Existing | 61 | 45 | 79 | 79 | Looking up reads also constructs storage callbacks. |
| Resolve all output views together | 37 | 29 | 65 | 61 | Less repeated work inside the resolver. Demand walks still build callbacks. |
| Separate storage lookup | 52 | 36 | 63 | 63 | Removes an unused type parameter from the engine. Adds another central list of operations and keeps the callbacks. |
| Node proposes a prepared operation and its rectangle | 18 | 18 | 37 | 37 | The node handles alignment and cropping. Returning the rectangle twice lets views disagree with the operation. |
| Read bounds from the selected operation | 18 | 18 | 37 | 37 | Same allocation count. The installed operation supplies its own bounds and restart inputs for each cache probe. |

**Independent review.** The third trial also treated inherited storage as grounds to transfer a checkpoint to upstream inputs. No current restart node inherits a crop. The fourth trial restored the existing rule that only a node’s own compact result triggers that transfer. Each probe starts from the original views, including when switching back to the compact candidate after two cache misses.

**Input constraint.** A synthetic TonalRanges probe without a sampling map accepted one whole and one cropped `Keeps` input in either order. The first input decided the inherited rectangle. The existing validation only compares two concrete rectangles. Both branches currently derive from the same image. Before wiring independent branches, test their origins and decide whether mixed storage is valid. No new rejection was added.

**Real table demand.** On `blue-parking-sign.x3f` the original and fourth builds rendered a 500 × 500 patch. A subsequent `banding.rows` request in the same session ran only Banding. All 13,056 values matched a fresh whole table byte for byte, including when requested with `final`. That joint request returned a 3,136 × 4,704 image even with the patch setting. The [shared request preparation](../crates/foveonic/src/render/recipes/mod.rs) clears preview regions for multi-output requests. The [Merrill recipe](../crates/foveonic/src/render/recipes/merrill/technical.rs) also checks the names. Only the graph probes combined a regional image demand with the whole table. The session probe compared the joint image dimensions and table bytes. Include delivered geometry in the mixed-request review after node migration, or sooner if a migration depends on it.

**Screen on Metal.** All four prototypes matched the original four plans and 15 Merrill renders across four rounds each. Standard, monochrome and tonal edits each covered a patch, pan, return, whole image and edge. Visible RGBA hashes, dimensions, executed operations, cache bytes and graph peaks matched. All 160 node runs matched in order and output bytes. The fourth trial’s scratch estimates differed by up to 304 bytes. Repeating the unchanged build varied by up to 608 bytes.

In the four paired rounds the fourth approach took 0.76 vs 1.54 µs for patch planning and 1.79 vs 2.61 µs for finishing. These are medians of 2,400 resolutions per round with allocation counting. Render wall times summed across the three settings measured 51.1 vs 51.5 ms for the pan, 35.2 vs 36.2 ms for the return and 173.0 vs 169.3 ms for the edge. First patches and whole renders varied widely. No clear end-to-end regression or speedup.

All builds passed 37 maintained graph tests and four focused GPU tests covering regional row correction, monochrome, tonal ranges and reuse on pan. The fourth build passed both engine tests and 822 library tests including two disposable probes on Metal. Four numerical tests initially lacked a GPU inside the sandbox. The mixed-input probe only logged behaviour. This tick leaves production code unchanged. The full change gate, comparison with main and other platforms remain for integration.

**Proposal for owner review.** A node can prepare a smaller result and report the bounds it actually stores. The graph knows about sibling demand, cache hits, view rebasing and checkpoint selection. Keep input reads independent of storage selection. Banding needs whole rows for a table, Histogram needs two restart inputs, AdaptiveTone rounds to its grid and TonalRanges can inherit a crop. Try the split on a prepared Banding node using its declared input. The trials still rebuild operations in a central match and refer to restart inputs by index. Both restart lists select every input in declaration order. Try retaining the declared inputs as a group before supporting subsets. Check whether a typed node can remove the central reconstruction before standardising an interface.

### Banding regional trials

**Question at `acd3f59a`.** Can a node describe its input support and prepare a smaller result without knowing about caches? Compare the existing graph with four disposable release builds on Metal. Keep the original shader sequence and numerical work. Check patches, whole renders, table-only requests, checkpoints, byte sizes and time.

**Where memory is estimated.** [Artifact planning](../crates/foveonic/src/render/artifacts.rs) starts at the requested outputs. The graph combines support regions backwards, then selects storage forwards, including reusable results. The [driver](../crates/foveonic/src/render/driver.rs) starts traversal and resolves cache hits before it requests the [allocation plan](../crates/foveonic/src/render/execute.rs). The engine already knows the resolved output extents. A node can still do substantial private work to produce a tiny output.

In every trial the typed input reads across rows with a vertical margin for the image and requires the whole input for the table. Banding can omit the image when only the table is requested. Row correction still needs its offsets when only the image is requested. Give the table a grid of one four-float entry per working sensor row, including on a crop. Its allocation spans the height, but the contents after a crop are incomplete. Keep the existing whole-input rule for an independently requested table.

| Trial | What changed | Planning allocations, patch / patch with table |
| --- | --- | --- |
| Existing | Rebuild read declarations and the storage callback on each lookup | 61 / 45 |
| Attached | Keep that callback with the typed reads and apply output views together | 44 / 34 |
| Separate | Try a regional trait returning coverage, restart choice and optional candidate. Both restart nodes retained all declared inputs in order | 21 / 21 |
| Direct | Separate preparing a candidate from reading coverage. Use the corrected image size to seed a cold table request | 21 / 21 |
| Count patch rows | Share the actual patch bank geometry between preparation and a first-run estimate | 21 / 21 |

**Independent review.** The extra trait and wrapper did not improve on direct methods in this trial. The graph still reconstructs the three other regional operations and the executor still knows when Banding loses its inherited view. The first test helper passed output dimensions where execution supplies input dimensions. Using a 32 × 24 description with a 24 × 32 input reproduced a wrong crop despite equal lengths. The last two trials check the dimensions before dispatch and pass the full input grid through the test helper. A valid tiny image with no fitting patches kept the whole copy, crop and zero offsets.

**Memory gap.** The [original table declaration](../crates/foveonic/src/graph/ports.rs) used the image grid and the fallback of 16 bytes per pixel. On a native Merrill table-only request after a patch, the learned output estimate was 321,838,140 bytes. The exact grid reduced that estimate to 65,309 bytes for a 52,224-byte result. The excess in the old estimate hid an unrelated shortfall.

On a fresh engine, [generic allocation](../crates/foveonic/src/render/allocation.rs) reserves three times the output size for temporary buffers. That produced a 153 KiB scratch estimate for 204.8 MiB of measured work. The direct trial applied the same factor to the resolved image bytes for a table-only request, giving 552.2 MiB. The fourth trial counted patch rows using the same bank traversal as materialization. It counted the largest residual batch, coefficients, tables, row links and other temporary buffers without building the matrices at planning time. It also introduced a second accounting of the dispatch allocations.

| Fresh table request on `blue-parking-sign.x3f` | Generic scratch, bytes | From image, MiB | From patches, MiB | Measured, MiB |
| --- | ---: | ---: | ---: | ---: |
| Native | 156,672 | 552.2 | 204.8 | 204.8 |
| Half | 79,872 | 142.6 | 56.3 | 57.0 |
| Quarter | 40,704 | 36.8 | 17.1 | 18.7 |
| Eighth | 21,120 | 9.8 | 5.7 | 6.1 |

After the first run, [learning](../crates/foveonic/src/gpu/attribution.rs) replaces either initial estimate. For a native patch followed by the table, the input grid stayed the same. The observed patch scratch of 108.0 MiB predicted only 53% of the next run's scratch. A second effect is that scratch means peak minus returned buffer capacities. Asking for the whole table alone and then with the image gave nearly identical node peaks around 205 MiB, but scratch was 204.8 and 18.8 MiB respectively. A single rate per input pixel cannot distinguish either change.

The node estimate is one part of the reservation. In four additional sessions that enabled correction after an uncorrected render, upstream stages also ran. With delivery included, the initial job reservation covered observed peak growth. No failed admission was demonstrated. The estimates do not prove that another job always fits after earlier nodes retire.

The first probes used synchronous engine calls. They exercised planning and measured allocation, bypassing the scheduler’s admission decision. At eighth scale, once only Banding remains, the generic estimate plus headroom and delivery comes to 3,709,584 bytes against 6,393,088 bytes attributed to this run. Spare reuse can make actual growth smaller. Both alternative initial estimates covered that comparison. Neither changes learning after a patch.

**Scheduler follow-up.** A disposable test used the [scheduler harness](../crates/foveonic/src/render/scheduler_test.rs) with two Edit jobs and separate sessions of the same Merrill original. All three estimates used the corrected table declaration. Prime each at eighth scale without correction, then submit two table jobs. Use the harness’s roomy device limit, cap width at two, and vary the memory target above current holdings. With 2 GB of headroom all three estimates admitted both jobs. The scheduler needed 30.4 MB above holdings with the generic estimate, 45.1 MB with the image-based seed and 35.7 MB with the patch count.

At 40,000,000 bytes above holdings, two rounds in reverse order gave the same result. The image-based seed deferred a job and ran them in sequence. The other two admitted both together. All tables matched their standalone hashes. The counted runs used about 6.8 MB of scratch per node, above the 6.0 MB estimate. The difference in admission is real. The target deliberately falls between the estimates and these few trials do not establish a speed benefit.

After learning from a native whole render on another photo, both revised seeds gave way to a 349,575-byte scratch prediction for each reduced table. After a native patch the figure was 2,007,757 bytes. Both cases admitted the two jobs and delivered the correct tables. The test changed the scheduler’s target with a simulated device limit. It did not exhaust physical memory. No admission failure occurred.

**Checks.** Each trial matched four plans, all 15 Merrill renders and the patch → table → whole joint request → fresh whole table sequence. Visible pixels, dimensions, executed operations, retained cache bytes, table contents, all 196 runs’ output sizes and graph peaks matched. The last trial also matched standalone image and row-table digests for both whole-image request orders after priming either result. The joint probe initially expected the name `final`, which is an alias for the actual output `tone.rgb`. It then checked image type, slot order and byte identity. The existing [joint preview issue](#mixed-output-requests) remains.

All four builds passed 37 maintained graph tests and six focused GPU tests. The last two also passed the tiny-grid check and 821 processor library tests including the planning probe. Both engine tests passed on the fourth build. No production code changed. Main application comparison, the full gate and non-Metal testing remain for integration.

**Timing screen.** Four rotated rounds of the 15-render sequence gave median totals of 2,486 ms for the original, 2,856 ms attached, 2,584 ms separate and 2,697 ms direct. All three trials came in slower. Six further alternating pairs for the original and patch-count variant gave 2,710 and 2,615 ms. Median pan times summed over the three recipes were 55.4 and 52.7 ms. First renders varied by hundreds of milliseconds across rounds. No speedup established. Repeat the comparison on the integrated implementation.

**For owner review.** Keep support rules on typed ports. Have Banding prepare a smaller version of itself and report its actual coverage and restart choice together. The graph resolves sibling demand, checks cached candidates and transfers checkpoint priority to all inputs when requested. Direct methods suffice for the experiment. The trial still repeats operation lists in two matches. Avoid standardising that forwarding pattern or a new trait on this evidence alone.

For table-only cold starts, the image-based seed covered all four tested scales with less code. Counting patch rows is more accurate but also repeats allocation details. Both are replaced by the same learned rate. Prefer the simpler image-based seed for this uncommon table-only request unless the measured loss of concurrency matters. Keep the [learning policy](../docs/specs/render-nodes.md#memory) decision separate from node authoring. The same input grid can give different working sets and the same work can return different amounts of data.

### Banding implementation

**Decision.** Keep row fitting and application in one node. A request for the corrected layers reads across rows with vertical support at the working scale. An independent request for the table needs the full input. The [node](../crates/foveonic/src/nodes/sensor/banding.rs) can return the table alone through the same typed execution path. The table occupies 16 bytes per working row. The original dispatch sequence, patch banks and arithmetic stay intact.

**Ownership.** The engine propagates input requirements without constructing storage callbacks. After combining requests, the [graph](../crates/foveonic/src/graph/regions.rs) asks for a regional candidate only when the consumers and sibling outputs allow it. It probes each candidate with the right view and transfers checkpoint priority to the inputs in slot order when required. This covers Banding and monochrome histogram filtering. Adaptive Tone can align its output beyond the request.

**Independent review.** Pair regional preparation with the resulting bounds and restart choice in one method. Two separate matches allowed a new candidate to silently fall back to whole storage metadata. Check both artifacts in the joint request and compare all four columns bit for bit. Report the first table-only scratch estimate as generic and derive it from the declared image grid and type.

**Integrated checks.** On Metal, all 821 processor and two engine unit tests passed. Eight focused GPU tests passed, including a grid too small to fit any patches, swapped input dimensions with the same sample count, native and reduced edges, and the patch followed by table-only, joint and fresh table requests. Native and browser Clippy passed. The disposable release comparison against `acd3f59a` matched all four plans and all 15 renders of `blue-parking-sign.x3f` across colour, monochrome and edited tonal ranges. Visible bytes, dimensions, executed operations, retained cache bytes and every returned buffer size agreed. Both request orders matched the standalone whole renders. Planning allocations fell from 61 to 21 for a patch and 45 to 21 for a patch with a table.

**Transition check.** Six alternating Metal pairs measured 2,567 → 2,574 ms for the full 15-render sequence. The first colour patch-to-whole transition measured 515 → 576 ms. Reversing the order for six more pairs gave 2,062 → 2,056 ms overall and 381 → 391 ms for that transition. To isolate the signal, build both revisions with identical probes. For each fresh engine run the first colour recipe from the [regional trials](#banding-regional-trials) three times, starting a new photo session each time. Render the patch, move it, return, then request the whole frame. Record elapsed time through completion and the existing node timings. Across six pairs the first transition measured 385 → 382 ms. The twelve repeats measured 339 → 343 ms with Banding at 67.2 → 67.0 ms. Submission counts, allocations and reused bytes matched. The larger slowdown did not reproduce in isolation. Keep watching the transition.

**Application comparison.** The M1 Pro comparison of snapshot `9b1c6620` against main `5d1f44bf` found all five workflows within noise for latency and peak memory. Six trials per build covered initial selection, one-photo quality editing, two-photo cache workflow, eight-photo editing and memory pressure. Both builds measured 16.6 ms, 33.1 ms and 58.3 ms for the respective warm edits. All 62 macOS change-gate jobs passed. Linux, Windows and packaged release checks were outside this slice.

**Remaining gap.** The [first-run estimate](#banding-regional-trials) uses the image size for table-only scratch. The measured rate still replaces it after a run. With the fitting buffers scoped to the fit, the 500 × 500 patch run recorded 46.7 MiB of scratch, down from 108.0 MiB. The subsequent full table used 204.8 MiB. The engine predicted 46.7 MiB, about 23% of that. It correctly returned 52,224 bytes. The next standalone table estimate covered the measured scratch. All four graph peaks in that sequence matched the prior implementation. Use this order as a regression case for learning. No discrete memory limit was exercised. Keep the [mixed request issue](#mixed-output-requests) separate. The joint test verifies artifact order and table contents, leaving image framing to that work.

**For owner testing.** On a Merrill photo, choose Camera banding with Correct row offsets on. Zoom to native size, pan from the centre to an edge, return to Fit and repeat in monochrome. Check the same area in a fresh render for seams or a shift in row correction.

### Memory outliers in regional renders

**Question.** Can simpler execution and accurate port dimensions remove the need for a second description of memory use? These were disposable release builds from `acd3f59a` on Metal. No production code or [memory policy](../docs/specs/render-nodes.md#memory) changed. GPU time guides submission. The memory estimate helps the scheduler decide which jobs can coexist. Judge it by the work admitted and the peak of the whole job, including failures, retries and unnecessary serialization.

**What varied.** We compared 58 matching graphs with 730 node runs per build on blue-parking-sign, dp2-quattro and sd-quattro-h. The sequence includes cold tables at four scales, both whole request orders, the 15 Merrill regional renders, inspection and Quattro edits. Of 119 repeated combinations of operation kind and input pixel count, 17 differed in scratch by at least 1 MiB. That threshold describes this sample only.

- The ledger subtracts returned capacity from peak ownership. PhaseExtraction returned 199.1 MiB or 85.3 MiB with the same 199.1 MiB peak. HlpCalibration and HighlightRestoration show similar shifts. TwoScaleNoise and SparseRepair also changed total peak. Monochrome groups different stages under one name. Those cases need separate evidence before changing algorithms.
- RawColorBlend requested the same four images. The trace showed zero, one or two previous images still in flight before the fourth allocation. Reusing its two exclusive intermediate buffers as the next two destinations kept the four dispatches. At 2.03 MP, scratch varied from 23.3 to 69.8 MiB before reuse and held at 23.3 MiB with reuse. On sd Quattro H the node peak fell from 312.8 to 199.1 MiB. The full render still peaked at 1,459 MiB.
- NoiseBase processed one, four or sixteen tiles from the same 4928 × 3264 input.

**Tile geometry.** The packed tile grid already exists as `atlas_extent()`. Giving tile outputs that grid and their element sizes fixed output sizing and gave Ratio the right input size. NoiseBase and Column still read the sensor frame. A separate experiment used the packed grid for both recording and predicting their scratch. Here is a one-tile render after the engine had seen a whole image, in MiB.

| Node | Original scratch estimate | With tile dimensions | Measured scratch |
| --- | ---: | ---: | ---: |
| NoiseBase | 764.11 | 49.68 | 47.77 |
| Column | 240.81 | 15.70 | 15.06 |
| Ratio | 78.36 | 4.90 | 4.90 |

The first trial gave directional measurements the tile grid and missed the pattern seed. The follow-up used the actual band estimate count, including one inactive element, and four bytes per pattern seed sample. After the combined changes 14 of 124 repeated groups varied by at least 1 MiB when grouped by the grid used to learn. Changing the grid changes the groups. Compare individual predictions to judge benefit.

**Limit.** A separate sequence requested noise layers, edges, a pattern mask and the final image, first at 0.75 noise reduction and then at 0.5 with whole-image context. The same sixteen tiles could require 764 MiB of scratch on the first path and 61 MiB on the second. The earlier high estimate followed the second path. These probes checked delivery and allocation only. The trial used a central operation match for the two grid choices. Keep that out of production. If further evidence justifies it, test a node choosing an existing grid for learning. Keep the engine responsible for rates and admission.

**Banding.** Two trials used the same arithmetic and preserved patch order.

- Separating fitting from application isolated the fitting cost, but fitting ran again after a request for the complete table. A cold fit reserved about 0.15 MiB of scratch for 204.8 MiB of work. Two graph tests exposed problems after adapting the test graph to the split. A whole table no longer kept the image whole. A cached whole image passed cropped bounds downstream because the apply step inherited the fitted table's rectangle. Reject this split. Preserve both tests.
- Capping batches at roughly 32 MiB of requested residual storage reused the existing batch loop. A recycled allocation can have more capacity. Native table scratch fell from 204.8 to 56.9 MiB. Half scale still took 57.0 MiB. When a native table was followed by a joint request for corrected layers and the table, graph peak grew from 591.7 to 682.6 MiB. The largest peak across all 58 graphs stayed at 1,865 MiB. Check allocation reuse and retirement before choosing a batch size.

**Admission.** Repeat the [two-job scheduler trial](#banding-regional-trials) at eighth scale with 40 MB above holdings and a simulated roomy device. With one Banding node, bounded batches and the corrected table size, scratch predictions were 21,120 bytes cold, 349,575 after a native image, 926,279 after a native patch and 2,971,712 after a reduced image. Each table needed about 6.82 MB. Earlier work set the same 30,269,600-byte future reservation in every case. All four pairs ran together and produced matching tables. A tight discrete card and the decision when only Banding remains are still untested.

**Review and checks.** Independent review caught the grid errors and test paths that bypassed the split and the reused chroma destination. Rechecked regional edges and reduced scales through the split, a 32 × 24 image with no fitting patches, the shared chroma write path with recycled storage, and both graph regressions. The split passed 818 library tests and failed the two regional tests above. The combined single-node build passed 820 library tests, ten focused GPU checks, the separate output probe and four scheduler cases. The first sandbox run lacked a GPU for four numerical tests. They passed with Metal access. Matched graph sequences retained the same node order, visible pixel and table hashes, including 15 regional images, both Quattro final images, 19 inspection images and eight edits. Five regional renders changed retained bytes.

**Timing screen.** Four alternating pairs ran the same tests in each process. Median totals for the 15 Merrill renders were 2,654 ms before and 2,488 ms combined. The three whole-image requests summed to 805 ms in both. DP2 Quattro measured 909 and 917 ms. The sd Quattro H measured 1,134 and 1,054 ms. Ranges overlapped on both Quattro cameras. The screen cannot attribute a timing change to an individual edit. Compare the eventual implementation with main before landing. The full gate and non-Metal checks remain open.

**Proposed next step.** Keep Banding together. Separate regional integration from changes to learning. Try the two-buffer RawColorBlend change on its own, then correct tile declarations before deciding how much node-specific learning is useful. Keep the batch cap experimental. Before adopting a grid choice, check global context, output subsets and actual admission at low headroom in both request orders. The [learning trials](#learning-from-comparable-work) below test those choices.

### Learning from comparable work

**Question.** Can the engine estimate memory from a small choice of comparable runs and a size that the node already knows? These disposable Metal builds start at `acd3f59a`. The repository changes in this trial are limited to the plan.

**What the engine knew.** The Merrill recipe already selects one of two paths. At 0.75 reduction the local path reads calibrated sensor samples and filters tiles. At 0.5 it first runs NoiseContext on the whole image. The remaining node reads its filtered layers and edges and restores tiles. The node errors below cover that remaining node or its local counterpart. The scheduler measurements include the whole job.

**Comparison.** Start a fresh engine in each order. Run local, global, local and then global, local, global on the blue-parking-sign fixture. Use the [existing test calibration](../crates/foveonic/src/render/recipes/merrill/preview_test.rs) to exercise global context on the same samples. Request a whole image, an edge patch, an interior patch and the whole again per path. Six requests reused the result, leaving 18 measured executions. In two further orders, request projected noise layers, edges, the pattern mask and the final image separately. These produced 24 executions.

The table gives **mean absolute error in MiB per node run**, including first use. Compare predicted output capacity plus scratch with returned capacity plus measured scratch. A warm estimate has already seen its learning target. The warm subset varies by approach.

| Experiment | Whole and regional | Warm only | Inspection sequence |
| --- | ---: | ---: | ---: |
| Current node, input pixels | 204.9 | 226.3 | 554.9 |
| Separate local and restoration nodes | 93.9 | 111.3 | 211.6 |
| Correct tile declarations and use packed tile pixels | 184.7 | 163.7 | 359.9 |
| Split and use packed tile pixels | 80.4 | 2.6 | 177.2 |
| One node, explicit local or restoration marker and packed tile pixels | 80.4 | 2.6 | 177.2 |
| Split, use reduced tile pixels and estimate the first restoration | 8.5 | 2.6 | 150.2 |

**Learning target.** The split and the two-way marker gave identical predictions and observed sizes in all 42 runs with the same grid. Only the session's memory map needs a marker. Keep diagnostic attribution, cache keys and timing independent. With one shared rate, a whole local render followed by a restored one predicted 772 MiB of scratch for 59 MiB. Reversing the order predicted 59 MiB for 764 MiB.

**How much work.** Use the existing reduced tile dimensions times tile count for scratch and the restored dimensions for returned tiles. The first restoration that needs only RGB tiles can start with one reduced RGB tile atlas as its temporary estimate. In the whole and regional sequence this cold estimate alone brought the split with ordinary tile dimensions from 80.4 to 8.5 MiB mean error. Learning still replaces the first estimate. The first local run remained about 59 MiB low.

**How many targets.** Render noise layers for six offered white balances, then repeat the first two on each path. With geometry fields excluded, hashing the remaining prepared parameter values produced 12 cold estimates in 16 runs. Mean error was 218.6 MiB. The two-way marker had two cold estimates and 109.4 MiB mean error. Some balances changed local reduction from 0.75 to 0.875. Using the reduced tile grid with the same marker brought mean error to 43.1 MiB, including both cold starts. The 14 warm runs improved from 87.9 to 12.1 MiB. Hashes of the 16 rendered images agreed across these trials.

**Output choice.** Adding the required output set to the two-way marker produced 16 cold estimates in 24 inspections. Its eight repeats were accurate but overall error grew from 177.2 to 259.6 MiB. When outputs shared a learning target, the high rate for a projected image could still distort the prediction for tiles alone. Check mixed requests and partial cache hits before adopting a rule for them.

**Admission.** Prime one path on a third photo, then submit two whole jobs for the other path. With 6 GB of headroom the grid and marker trials overlapped both jobs. Select two tighter targets between the observed reservations. Independent review found that maximum admitted width included work later set aside. Compare host starts, successful render windows and the largest overlapping GPU peak above the first opening.

- With 3.1 GB above holdings, two restorations after local filtering took three starts and ran sequentially using either the split or marker with ordinary tile dimensions. With the reduced grid and initial restoration estimate, both versions took two starts and overlapped. The combined split's first reservation fell from 3.07 to 2.55 GB. Its measured GPU peak growth rose from 2.07 to 2.40 GB.
- With 2.8 GB above holdings, two local renders after restoration took three starts and ran sequentially in both versions. Each pair produced the same images as its roomy run. These simulated limits on Metal do not establish discrete GPU safety or general throughput.

**Checks.** The combined split and marker with the same grid and initial estimate matched predictions, measured node sizes and readback hashes across all five sequences. The 48 whole, regional and inspection images also matched the existing path. All 64 execution sequences matched their controls after accounting for the new operation name. The combined split removed the fallback that performed global filtering inside the local algorithm. It propagated invalid geometry and recorded the learning dimensions separately from input size. It passed 820 library tests, the reduced local and global fixture and the regional continuation test. Three alternating release pairs over the 12 local-first requests gave median totals of 3,070 ms for the existing path and 2,767 ms for the combined split. The ranges overlapped. This is a regression screen. No full gate or discrete GPU run in this tick.

**For review.** Let the recipe choose distinct nodes when inputs and algorithms differ, as the [node specification](../docs/specs/render-nodes.md#splitting-and-merging) already requires. Default to learning by node kind and input size. Let a node choose a different existing size when it predicts allocation better. For a single algorithm with more than one allocation pattern, consider a small typed marker only when a real case needs it. Derive it from the same decision that selects the work. A change to the [learning rule](../docs/specs/render-nodes.md#memory) requires owner agreement.

### Learning peak memory across output choices

**Decision to review at `ae68a267`.** What should a node tell the engine about comparable runs when its largest temporary buffers are released before its output image is allocated? This tick used disposable release builds on Metal. The [accepted rule](../docs/specs/render-nodes.md#memory) still applies in production.

**Banding.** The engine measures the high-water mark of one run. It subtracts the capacity of returned buffers to calculate scratch. A whole image, table and joint request each peaked near 205 MiB on the same photo. Depending on which outputs were returned, the recorded scratch differed by about 186 MiB. That difference comes from how the same peak is divided.

Use `blue-parking-sign.x3f`, Sunlight, Standard, default reconstruction, Camera banding and row correction. Start a fresh engine for each order and a fresh photo session for each request. At native scale render Final at the centre, the table, corrected layers, three more Final regions, the table and both layers and table. The four regions in order are `[600,800,1100,1300]`, `[0,0,480,320]`, `[500,750,750,3900]` and `[100,2100,2900,2250]`. Then request the table and layers separately at eighth scale, the table at quarter scale, layers at half scale, and native layers, centre and table. Repeat in reverse order. All 30 executions compared the predicted output capacity plus temporary bytes with the node's measured peak.

| What the engine learned | Mean absolute error, MiB | Largest underestimate, MiB | Cold starts |
| --- | ---: | ---: | ---: |
| Current scratch per input pixel | 158.7 | 158.1 | 2 |
| Separate table-only runs | 106.1 | 137.8 | 4 |
| Separate table, whole and region | 124.4 | 145.5 | 6 |
| Same three groups, scratch per support pixel | 108.0 | 109.7 | 6 |
| One group, scratch per support pixel | 124.1 | 122.3 | 2 |
| One group, peak per input pixel | 96.1 | 96.8 | 2 |
| One group, peak per support pixel | 60.0 | 42.4 | 2 |

**How the prediction works.** Keep learning returned capacity per declared output byte. For the peak trial, also keep the greatest measured total divided by the work size. Predict the larger of the scaled peak and returned capacity. Only the excess over returned capacity is temporary in the plan. A whole image and a standalone table both fit the whole grid. For a regional candidate, use the width times the supported row count, including the clipped vertical margin. Reuse [the existing row support calculation](../crates/foveonic/src/graph/regions.rs) in a tock. Physical input, resource attribution, cache identity and timing stay unchanged.

The first centre-to-table transition went from a 46.7 MiB prediction to 190.9 MiB for 204.9 MiB observed. A separate table marker instead fell back to a 552.3 MiB first estimate. The peak trial still underestimated seven runs. The largest shortfall was on the narrow strip. Two centre renders measured 108 and 169 MiB, so identical geometry does not imply identical peak allocation. A replay using peak per input pixel for every node made some other estimates worse, including StitchLayers. Keep the current default.

**Admission.** Prime two native photo sessions with the centre region. Submit two table jobs at width two with controlled headroom above current holdings. The memory log confirmed that only Banding remained. At 700 MB the current estimates admitted both together. Both peak over supported rows and the table-only marker deferred one job. At 1 GB the peak trial admitted both together and the marker still deferred one. At 2 GB all three admitted both. Two starts and overlapping graph windows indicate overlap. A deferral took three starts with disjoint windows. A post-tick width sample missed both one-node jobs. Each job also reserved 236,027,984 bytes for delivery. These simulated targets on Metal establish a difference in scheduling. They do not establish physical memory safety or a speed benefit. At eighth scale with earlier nodes still to run and 40 MB headroom, the marker again deferred a job while the peak and current estimates admitted both.

**Independent review and simplification.** The first prototype cached a second vector of sizes and targets without charging it to the traversal. The second derived the same facts in planning and execution from one method after region selection and cache cuts. It kept the input grid distinct from the work size. Both peak trials gave the same results. Keep the measured bytes literal in diagnostics. Use a typed choice between learning scratch and learning peak, so an observed peak cannot be read as a scratch rate. Keep the [optional marker](#learning-from-comparable-work) for evidence of different allocation paths that still belong in one node. Banding needs no marker on this evidence.

**A separate error in the graph.** Review found that [allocation planning](../crates/foveonic/src/render/execute.rs) records declared bytes as reusable at the input's last read, even when the learned allocation is smaller. On this sensor both black levels and histogram inherited the fallback of 257,359,872 bytes. Calibrate released this much credit for a 12-byte input. In the tall-region case, changing Banding learning alone left the graph estimate at 858,414,238 bytes. Giving the two outputs exact sizes raised it to 1,124,296,394 bytes against 974,359,584 bytes of observed growth. A later release cannot explain an earlier peak during calibration. Track staging and actual reuse separately. A declaration fix alone does not reconcile every learned capacity with the bytes eligible for reuse.

**Black table check.** Request levels alone, both tables, histogram alone, both in reverse order, levels and histogram. Repeat the sequence backwards. Compare the existing implementation, exact declarations, exact declarations with an initial estimate, then the same estimate with a fixed peak per run. The three levels occupy 12 bytes. The three 4,096-bin histograms occupy 49,152 bytes. Levels need the histogram internally even when it is omitted from delivery. Exact declarations alone seeded 36 bytes of scratch for 49,280 bytes of work. The trial seeded the histogram and 128 bytes of uniform storage, counting each returned buffer once. After histogram-only learning, the existing scratch rule predicted 128 bytes of scratch for a levels request. Fixed peak learning missed by at most 12 bytes across these orders. Varying preview scale left Black on the native grid throughout. Different sensor sizes remain untested.

**Checks.** Readbacks, cache sizes and operation sequences matched the controls across the Banding sequences. Whole joint requests in either order matched standalone readbacks. The isolated scheduler checks returned the same tables. All black table hashes matched, and the sizing changes preserved the 15-render forward sequence. Both learning prototypes passed 821 processor unit tests. Five focused GPU checks passed on the final disposable build. All 15 graph peak forecasts agreed across the three exact-size variants. The extra Black policies improved individual estimates without a demonstrated graph admission benefit. For integration, derive uniform bytes from CalibrationParams and update the [layout](../crates/foveonic/src/graph/tests.rs) and [exact length](../crates/foveonic/src/render/execute.rs) tests that use Histogram as an estimated type. Four alternating pairs of the 15-render Merrill screen measured median totals of 2,628 and 2,657 ms for the current rules and combined trial. Pan totals were 51.5 and 52.7 ms. Ranges overlapped. No main comparison, full change gate, or discrete GPU test for this tick.

**Follow-up.** The [black table correction](#black-table-sizing) and [cached input checks](#cached-inputs-and-admission) came first. The [prediction trials](#predicting-peak-and-returned-storage) led us to defer the proposed Banding learning rule.

### Black table sizing

The graph now describes one level and 4,096 histogram bins per channel on fixed three-row grids. Both tables still read the original sensor. The [calibration module](../crates/foveonic/src/nodes/sensor/calibration.rs) owns their layout and starting estimate. The executor allocates from the declared sizes and preserves the clear before atomic accumulation. Training and inspection use the same dimensions.

The [regression test](../crates/foveonic/src/render/execute.rs) exercises all three cold requests and checks release after learning from both outputs together. The old build reported a 4,928 × 3,264 grid for levels and 257,359,872 bytes. Calibration now credits 12 bytes after the last read of fresh levels, including when the histogram is requested too, and zero if levels are also a target.

On Metal the [two request orders](#learning-peak-memory-across-output-choices) matched all 16 table readbacks and all 30 render results, cache sizes and operation sequences at `ae68a267`. The tall region estimate was 1,124,296,394 bytes for 974,359,584 bytes of measured growth. This corrects the estimate without reducing actual allocations. Learning is unchanged. A histogram followed by levels still predicts 128 temporary bytes for 49,280 observed. Levels first can overpredict by the same 49,152 bytes on later histogram requests.

**Independent review.** Moved the initial scratch calculation into calibration. A separate Metal probe reproduced an existing issue with cached inputs. Retain the sensor for the session, render Calibrate through an interactive cache, then append an image alias of the calibrated layers and request the alias and histogram. Add the selected checkpoints to the roots on both runs. The second run selects the calibrated layers in place of levels. The cache still held the levels buffer after execution, yet the earlier planner credited 12 bytes at Calibrate. The owner extended the slice to [cached inputs and admission](#cached-inputs-and-admission).

### Cached inputs and admission

**Trial.** Compare excluding cache hits, checking each live buffer for sole ownership and starting with zero releasable bytes. All three agree on the table case and on the measured image and tile cases. The [driver](../crates/foveonic/src/render/driver.rs) plans once before the first step. The only values present then come from the cache. Each holds a clone. Subsequent ticks use the corresponding suffix of the original costs. All three remove the direct credit. None handles a new output name for the same cached storage.

**Aliases.** Independent review exposed that gap. A two-by-two test credited 48 bytes after an alias of a cached input. On `dp2-quattro.x3f`, Sunlight, Standard at quarter scale, render Final and switch to Universal tone with brightness 0.4. Four aliases each credited 14,709,888 bytes for the same cached crop. The direct fix predicted 48,542,630 bytes for the graph. Suppressing credit for alias outputs raised this to 64,723,507 but still released fresh inputs at the alias. Transferring the credit at each alias raised it to 80,904,384. A transfer at the last reader alone cannot handle a branch where another reader of the original intervenes. Readbacks matched the fresh edit in all three trials.

**Implementation.** Walk the same plan backwards. An alias extends its source's lifetime to the latest read through either name. A target or session hint keeps the buffer. Only an output produced by a running operation that owns storage contributes credit, once at its last reader. Cached inputs have no such producer in this plan. This replaces the copied consumer counts and capacity table with one last-read index per output. The execution order and learned rates stay the same. Operations that decide whether to return their input during execution remain a separate question.

**Review follow-up.** At eighth scale with chroma and luminance zero and detail disabled, request `color.rgb` and then Final. Texture reported no output allocation but StitchLayers credited 4,561,920 bytes of cached tiles. The planner now follows the shared primary output independently of `texture.change`. Requesting both had reserved 5,702,400 output bytes. Only the 1,140,480-byte diagnostic image is new. The temporary estimate includes the one-channel atlas over the selected tiles and the parameters uploaded for projection. The [allocation test](../crates/foveonic/src/nodes/color/texture_test.rs) covers partial tile windows. A four-by-four Sharpen run followed by zero strength tried to reserve 192 image bytes and 32 temporary bytes for a pass-through. Known pass-throughs skip learning from writing runs. An intervening reader and a retained alias are covered in the [planner tests](../crates/foveonic/src/render/execute.rs). Revisit externally owned RenderedInput in the ownership slice.

**Admission.** Use the scheduler tests' two native working photos of `blue-parking-sign.x3f`, width two, Sunlight, Standard, exposure auto off, reconstruction chroma zero and Camera row correction. Render `column.layers` separately on each photo, then submit Final for both. Give the scheduler the current held bytes plus the headroom below. Compare delivered image hashes, simultaneous admissions and total starts. A deferred job takes a third start.

| Scale | Extra room, decimal | Previous concurrent jobs | Corrected concurrent jobs |
| --- | --- | ---: | ---: |
| Eighth | 50 / 65 / 72 MB | 1 / 2 / 2 | 1 / 1 / 2 |
| Native | 3.6 / 4 / 4.5 GB | 1 / 2 / 2 | 1 / 1 / 2 |

At native scale Column previously credited 195,085,356 bytes of cached Banding storage. The initial graph forecast rose from 1,609,594,364 to 1,824,188,256 bytes including tile headroom. Both also reserved 236,027,984 bytes for delivery. The scheduler can still run both jobs together with enough room. These are simulated limits on Metal. They show a change in admission, without establishing physical memory safety on a discrete GPU.

**Integrated checks.** All six scheduler cases reproduced the corrected widths and start counts. The twelve deliveries matched the preceding table-only fix byte for byte. The Quattro edit matched a fresh render with zero credit for the cached crop under every alias. The neutral joint Texture request reserved 1,140,480 output bytes and 1,284,528 temporary bytes. Its two readbacks matched the earlier build. The planner still uses declared bytes for fresh storage. The [remaining ownership questions](#readiness-for-parallel-migration) include conditional rewrites and actual recycled capacity.

The independent reviews above were followed by 17 focused checks, 821 processor and two engine unit tests, native and browser Clippy, formatting and documentation checks. A concurrent prototype build interrupted eight GUI scenarios in the initial table-only run. The full combined Mac change gate passed all 62 jobs on a quiet host. Six trials per workflow against main at `5d1f44bf` were within noise for latency and peak memory on initial selection, warm quality edit, two-photo cache, eight-photo warm edit and eight-photo memory pressure. The eight-photo edit measured 33.2 and 33.1 ms. Under pressure it measured 58.4 and 58.3 ms, with peak memory 1,573.0 and 1,597.9 MiB. No discrete-GPU or cross-platform comparison in this slice.

### Predicting peak and returned storage

**Trial at `973868db`.** Ask the estimator for the peak additional GPU allocation during a node and the output capacity that survives it. Existing inputs are already live. The planner carries the outputs to their last readers and accounts for aliases and retention. A node can reach its peak before it allocates those outputs. The scheduler still needs a rule for when to credit reuse. No production policy or node interface changed.

**Method.** Keep the existing output capacity estimate and first-run rules. Compare two predictions for the peak. One adds predicted outputs to the largest observed excess over returned capacity per pixel, scaled to the current area. The other scales total peak per pixel and takes at least the predicted outputs. Use the first input's support for a resolved regional output and the input grid otherwise. The four-way trial also lets both formulas use the input grid. For each node kind, pick the lowest cumulative absolute error, favoring the larger prediction on ties. Score the predictions issued at planning time after a successful measured run. A separate replay fits a line through the origin from support area to peak, with the same output floor.

Run the [Banding orders](#learning-peak-memory-across-output-choices), joint and partial hits, three regional editing sequences, a DP2 Quattro edit and the [NoiseBase orders and white balances](#learning-from-comparable-work). The ten Metal sequences covered 120 graph plans and 55 measured node kinds. Of 1,490 planned operations, 1,261 supplied measurements. Skips and pass-throughs supply no learning evidence. Only 20 measured runs used a different support area. These cases do not establish a general rule for multi-input grids.

**Results.** Mean absolute errors in MiB. Graph error compares the padded graph estimate with peak growth above the opening allocation, excluding the separate delivery reservation. Replay each row against the same measurements within each group. An underestimate in the last column is a node miss of more than 64 MiB.

| Output sizing | Peak prediction | Node error | Graph error | Large underestimates |
| --- | --- | ---: | ---: | ---: |
| Current | Current | 61.3 | 467.5 | 10 |
| Current | Four candidates | 56.8 | 465.1 | 10 |
| Current | Two candidates on support | 56.4 | 462.4 | 10 |
| Current | Fitted line | 50.1 | 412.5 | 29 |
| Two NoiseBase tile sizes corrected | Current | 55.5 | 393.1 | 12 |
| Same | Two candidates on support | 53.4 | 400.5 | 12 |
| Same | Fitted line | 49.8 | 362.4 | 32 |

The two candidates improved Banding's worst shortfall from 186.0 to 42.4 MiB across all 97 Banding runs. A tie on the next Monochrome crop after seven cold stages raised one graph forecast from 10.2 to 268.9 MiB. Choosing scratch on ties instead missed the first crop-to-table transition by 122.3 MiB. Better node averages alone do not establish better admission.

**Declarations and comparable work.** A disposable sizing probe used 12 bytes per packed tile pixel for filtered layers and four for pattern seeds. Mean NoiseBase output error fell from 166.7 to 21.8 MiB. In the reverse inspection sequence, a pattern-mask request returned 313.4 MiB. Its output forecast fell from 1,880.6 to 331.7 MiB. Correct sizing exposed a different problem. After restoration, a local filter peaked at 999.2 MiB against a 480.5 MiB forecast.

Replay the 58 runs that alternate local filtering and restoration. Separate their peak histories using the known recipe choice, identifiable by one versus two declared input ports even on cache hits. Keep output learning shared and seed an unseen path at four times predicted output capacity. With two candidates, mean NoiseBase peak error fell from 216.5 to 158.9 MiB and the largest shortfall from 518.7 to 296.1 MiB. Cold starts doubled from five to ten. The remaining worst miss was a first request for projected layers. This replay did not implement automatic port grouping or test its admission effect.

**Reuse and admission.** Prime two photos at `column.layers`, then submit two eighth-scale Final jobs. At 70 MB headroom, immediately crediting reusable output storage forecast 68.34 MB and admitted both. Crediting it only after the current peak forecast 71.99 MB and deferred one. Ignoring reuse forecast 102.99 MB. At 72 MB the first two policies admitted both. Two runs with identical peak and output sizes can allocate the output on opposite sides of the peak. A winning formula does not establish that timing.

Independent review found that eight current plans credited more bytes on release than all predicted outputs had supplied. Ten did so after the isolated tile correction. Capping cumulative release credit changed no full graph peak here. Check individual output lifetimes and remaining work after a submission. In the [table-only test](#learning-peak-memory-across-output-choices), the two-candidate rule deferred one job at 700 MB and admitted both at 1 GB. Each table job still reserved 236,027,984 bytes for a view. Check delivery accounting before treating that deferral as necessary.

**Checks.** Review caught a mix of local and full-image coordinates and scoring against measurements learned after planning. The revised trial used the graph's region pass, checked translated crops and reproduced all 1,064 learned choices from the issued forecasts. Graph targets, node order and all 122 readback hashes matched across the current, two-candidate and corrected-size trials. The two-candidate build passed 823 processor tests and 14 focused GPU checks. Four alternating pairs of the 15-request Merrill sequence measured 3,332 and 3,285 ms median without memory logging. Ranges overlapped. These disposable builds did not run the full change gate, a comparison against main or discrete GPU trials.

**Decision.** Keep the current learning rule during migration. Correct output declarations first. Retest cold local filtering and restoration separately after migration. Peak and returned capacity remain the two quantities under evaluation.

### Exact output layouts

**Scope.** The migration check covers the outputs of a [prepared node](../crates/foveonic/src/graph/contract.rs). An older producer can still supply an input. In particular, Highlight Restoration reads HighlightEvidence on one path. Rejecting an estimated input would force a separate migration first. Keep profiling every node and check the [migration evidence](../docs/architecture/node-memory.md#before-marking-a-node-migrated) for each migrated one.

At `973868db` seven prepared nodes publish up to twelve outputs. All use the port for allocation. This inventory covers logical sizing only. Ownership, peak prediction and the general migration checks remain separate.

| Prepared node | Outputs and geometry to verify |
| --- | --- |
| Code Gain | One RGB grid at the input extent |
| Sharp Signal | One scalar grid, with a margin on the input read |
| Tone | One RGB grid in the selected color space |
| Root Detail | Signed RGB and scalar detail at the inherited extent |
| Phase Extraction | Cell-grid RGB and either cell-grid or double-width, double-height blue |
| Highlight Restoration | Sensor RGB, packed coverage and optional packed recovery flags, with independent row padding |
| Banding | Corrected layers at the stored extent and four floats per working row, including for a compact image |

Ten older types still have estimated lengths. They are HighlightEvidence, PackedLabCodes, BrightnessGuide, ShadowColorGuide, DehazeAnalysis, FilteredTiles, ConditionedTiles, BandEstimates, PatternSeedTiles and RatioTiles. Correct each with its producer and remove the fallback when the last one moves.

**Disposable trials.** The same phase extraction output changes type with calibration and changes dimensions with triplet input. Deliberately map the uncalibrated blue branch to PackedLabCodes to test whether an output can slip through with a planning estimate.

1. An output marker trait rejected HighlightEvidence as a primary or side output at compile time. The changed blue branch compiled and the size test exposed the estimate. The marker proved the handle had permission without checking its mapping.
2. An exhaustive storage match gave each graph type its image layout, fixed size, per-pixel size, packing rule or explicit legacy estimate. Omitting the arm for a new type failed compilation. The typed port builder rejected an estimated primary, side or runtime mapping during schema construction, including an unrequested side output. Existing input handles still worked. There was no new node method or sizing formula.
3. A separate enum for typed outputs rejected both the direct and remapped examples at compile time. The extra conversion to a graph type still depended on a separate sizing decision. Removing the RowTable sizing arm still compiled. A seven-row test expected 112 bytes and received an estimate.

**Checks and review.** Independent review checked both the enum conversion and the actual blue mapping. The storage match rejected the changed sensor.blue branch before execution. The storage trial passed 825 processor tests, including four new checks. The separate output enum passed 821. Each passed 22 focused Metal checks, including regional rows, phase and mask partial hits and sharpening before tone. Three rotations of the [15 Merrill requests](#learning-peak-memory-across-output-choices) matched readback hashes, cache bytes and operation order. Median totals were 3,402 ms for the current code, 3,418 ms for the storage match and 3,315 ms for the separate enum. The ranges overlapped. No change gate, comparison with main or discrete GPU run for the tick.

**Implementation.** The exhaustive [storage match](../crates/foveonic/src/graph.rs) supplies image descriptions and logical byte counts. The [typed builder](../crates/foveonic/src/graph/contract.rs) checks each resolved output type during schema construction. An estimated layout fails with the output name and type. Planning and allocation keep their shared geometry and checked arithmetic. The phase test checks dimensions and bytes separately because a transposed grid could have the right byte count.

**Scope of enforcement.** [NoiseBase](#predicting-peak-and-returned-storage) showed how a planned size can diverge from the allocation. The check prevents a migrated producer from relying on that fallback. NoiseBase itself still needs its tile layout declared when it migrates. The injected mistakes did not show any need for a registration check.

**Integrated checks.** Independent review found that two tests asked RowTable for its size directly. The [regional test](../crates/foveonic/src/graph/regions_test.rs) now looks up `banding.rows` and checks its declared type, grid and logical bytes. The duplicate was removed. All 824 processor tests and 22 focused Metal checks passed. Replaying the 15 Merrill requests on the integrated build matched `973868db` on every readback hash, cache byte count and operation sequence.

All 62 macOS change gate jobs passed on snapshot `0c526051`, including 350 core GPU checks and 52 GUI checks on original files. Native workspace Clippy, formatting, documentation indexes and diff checks passed. Snapshot `45abfbbe` had the same tree. Against main `5d1f44bf`, all five workflows were within noise with `coordinate.py compare --memory --trials 6` on an M1 Pro. The coordinator reused baseline measurements for four workflows. Single-photo initial selection, single-photo quality edits and the two-photo cache workflow had no flagged regressions. Eight-photo warm edits measured 33.2 ms on main and 33.1 ms here. Under pressure, eight-photo peak memory rose from 1,573.0 to 1,597.8 MiB, below the 47.2 MiB threshold for the difference. The full release matrix and discrete GPU comparisons remain outside this slice.

**Owner check.** Inspect RGB and blue separately on Quattro, then switch back to the photo. On Merrill with row correction enabled, pan at native zoom to an edge and return to Fit. Compare the image with a fresh whole render. The automated check covers the engine-only row table.

### What the engine needs from a port

**Direction.** Keep the engine independent of camera families and processing history. Defer photographic tags for authors. The [engine](../crates/foveonic-engine/src/lib.rs) already compares caller-supplied values for equality. The 35 variants belong to the [processor](../crates/foveonic/src/graph.rs). Keep the current [connection checks](../docs/specs/processing-graphs.md) while separating responsibilities.

**Connection trials.** In a disposable build of the output layout slice, change only the values compared by graph validation. Keep the original types for allocation, execution, display and cache identity. The reduced comparisons grouped selected floating-point layouts and left unexamined types distinct. All 40 existing graph tests passed with the current rule. Ignoring type lost six tests. Checking only the shader element lost the same six. Adding samples per cell lost five. Distinguishing grids, compact guides and atlases as well lost four. Those four enforce processing space or code scale. The alternatives also allowed swapped inputs of matching storage in Ratio and Pattern. These were deliberate miswirings at graph construction, with no evidence of a mistake in a shipped recipe.

Phase Extraction reads three or six floats per cell. Both bind as an array of floats. A Merrill ratio atlas and its projected view both declared a 512 × 384 grid. The Pattern parameters expected 1,032,192 bytes across 16 tiles and the projected view held 786,432 bytes. A check on floats per cell would accept this connection. Even current type equality accepted equal-sized atlases with different tile shapes. After independent review we also tried two 144 × 112 buffers from adjacent tile columns. Every rule accepted that mismatch. Keep the common tile calculation with the Merrill producers and consumers. The engine needs the resulting size and support region.

**RAF probe.** A synthetic one-plane input feeding half-resolution RGB and a shared edit passed whole, interior and two edge demand checks. The caller supplied the mapping and a two-sample margin. This tested traversal only. It did not decode a RAF or exercise demosaic, GPU allocation or timing.

### Merrill storage and typed connections

**Question.** Can a node author give two outputs different meanings in Rust while the engine handles both as ordinary buffers? Keep the existing generic engine unchanged. Separate the choice of grid from the choice of where to check compatibility. The trials use disposable builds of snapshot `0c526051`.

| Trial | What the graph sees | Result |
| --- | --- | --- |
| Stored grid | One or three floats per cell on the actual packed rectangle | Exact storage. Swapping two same-format inputs was accepted. |
| Separate grids | A shared Merrill layout supplies the projected image grid and a separate stored extent | Caught unequal stored dimensions but trained the memory estimator on the smaller image area. |
| Format trait | A standard grid and a Merrill type implement a trait that supplies the same description through [Kind](../crates/foveonic/src/graph/contract.rs) | The existing interface already carries a shader element and graph description. An additional trait alone did not improve compatibility. |
| Typed recipe | A local type implements Kind using a common grid. Typed IDs identify Ratio and Seed in the Merrill recipe. | Swapping them failed compilation. Manually wrapping an arbitrary numeric ID was still possible. |
| Runtime role | A private Rust marker supplies an opaque TypeId to the processor's port descriptor on the stored grid | Graph insertion rejected both the Ratio and Pattern input swaps. Debug output lost readable names and each graph output occupied 168 bytes versus 160 in the typed recipe trial. |

**Geometry.** Use the stored grid for a private buffer. In [Merrill](../crates/foveonic/src/nodes/color/noise.rs), the tile window maps that grid to the sensor. Projected image outputs have their own grid. Independent review traced an estimate to a 508 × 508 crop. Ratio processed 5,135,360 atlas samples on that crop. Learning from the crop dimensions predicted 1,166 MiB of scratch for the next whole frame. Learning from the stored dimensions predicted 78.36 MiB, matching the observed scratch. Both graph runs peaked at 1,155 MiB. The original code predicted 73.50 MiB for Ratio. No change to learning policy was needed.

**Tables.** Changing a producer's grid also changes what its consumers inherit. The old directional band estimate fallback rose from 257,359,872 to 328,663,040 bytes even for a 12-byte inactive table. A follow-up trial used the existing block calculation for the active grid and a single three-float cell for inactive bands. All 36 returned table lengths, including five inactive cases, and all 97 directional tile lengths matched. It passed 825 processor tests, the directional workflow and seven focused GPU tests. The dispatcher and allocation still need a shared declaration during migration.

**Authoring.** A smaller Rust experiment adapted Connected::id to return an ID typed by the declared output and In::from to accept that type. Both a swapped pair and a raw integer failed compilation. Independent review confirmed the valid fixed-slot example generated the same optimized ARM64 instructions as bare IDs through the successful return. This assumes the producer is correctly bound. It does not prove the whole graph has zero overhead. A typed ID must support multiple readers. Real recipes also choose inputs dynamically and have unconverted paths using numeric IDs. Keep their existing validation. Neither a role nor a byte count verifies that two tile windows have the same origin.

**Evidence.** Across the five trials, 79 readback hashes and 77 sequences of graph targets and operations matched the control. Recorded cache byte counts matched. The ordinary and Pattern checks covered 171 returned tile buffers across six output names. All matched their declared lengths. The two stored-grid trials also matched 97 more directional tile buffers. The nodes still allocated their own buffers, so the checks compare actual logical lengths with declarations independently of spare capacity. The stored-grid and shared-layout trials passed 824 processor tests each. The remaining trials passed 825 each. Each passed seven focused Metal checks. A separate banding-only sequence varied by up to 180 MiB at peak even without a changed node executing. Recheck on an integrated build before drawing memory conclusions.

Three rotations of 12 final-image requests on Metal, including patches and a synthetic reduced global configuration, measured median totals of 3,011 ms on the control and 2,585–2,790 ms across the first four trials. Two alternating pairs measured 2,927 ms on the control and 2,726 ms with runtime roles. These screen for regressions only. The full gate and comparison with main belong to the production pass.

**For review.** Keep the [graph engine](../crates/foveonic-engine/src/lib.rs) generic. Give each private output its own physical grid. Use the existing Kind interface for node-local types and test carrying the declared type through one real producer and consumer before expanding it. Preserve existing graph validation for numeric or dynamic connections. Defer broader photographic tags. Any removal of processing-space checks requires an explicit decision against the [graph specification](../docs/specs/processing-graphs.md).

### Typed connections in real recipes

**Question.** Can a recipe use Rust types to express what a connection means and pass ordinary buffer requirements to the engine? Three disposable variants extended the Merrill stored-grid trial on `0c526051`. The generic engine stayed unchanged.

**Wiring.** The producer’s declared output determines the type of the ID a consumer can bind. Rust rejected a Merrill Ratio connected as a Seed, both swaps of Quattro coverage and recovery flags, and a number supplied to a typed Classic input. A graph test fed the same CodeGain output to two RootDetail nodes. The actual Classic recipe still has conditional paths using numeric IDs. Inferring a type from the consumer of an old numeric ID repeats the graph check and gives no compile-time guarantee about the producer. Keep the ordinary insertion check there. Derive handles, layout and region requirements from one declaration.

**When to erase.** Graph assembly includes joining branches. Independent review identified a case where removing roles on insertion allowed two synthetic imports with the same name, key and storage to merge. Pattern then read the Seed twice. No shipped recipe was found importing these private tiles. Looking up the producer declaration again on each insertion missed the later join. Keeping a shared static Rust type ID through the join passed the same test. On this build the output record occupied 160 bytes, the same as early erasure, versus 168 with an inline type ID. The engine still needs only the physical description for allocation. The trial retained roles on processor outputs during execution. Keep opaque IDs out of logs and persistent identity.

**Quattro.** A file fixes the sensor layout for raw and calibrated [extraction](../crates/foveonic/src/nodes/sensor/phase_extraction.rs). Low-resolution capture has RGB triplets. A full-resolution capture retains its six samples per cell even when producing a small preview. Selecting the two extraction configurations with the source worked. A function pointer added no protection against missing a call. Both wrong source layouts failed insertion.

[Restoration](../crates/foveonic/src/nodes/sensor/highlight_restoration.rs) has two independent choices. Native restoration takes RGB. Restoration after early reduction also takes clipping evidence and unfiltered RGB. Directional restoration supplies coverage. Both channel modes also supply recovery flags, including when extension is off. A consumer can leave flags unused. The prepared node's declared slots stay fixed. Across all six combinations, insertion rejected the wrong input group before adding a node. Branch joins kept different output sets distinct.

[Pooling](../crates/foveonic/src/nodes/sensor/pool.rs) takes the maximum of coverage bytes and the bitwise union of recovery flags. Both use identical storage and numeric insertion accepted both wrong operations. The third trial kept typed outputs through native, pooled and early-preview recipes. A separate recipe adapter duplicated the pool declaration and could still associate the wrong reduction with an output type. Keep one pooling path for all signals. When migrating it, bind the reduction to its own declaration and check the actual graph connections. Avoid a separate node per combination of file layout, grid and restoration mode.

**Evidence.** The two variants that kept roles passed 826 and 828 processor tests respectively. Both matched 79 Metal readback hashes, 30 cache observations, 77 graph sequences and all 268 returned tile lengths. The compact version passed 35 focused Metal checks across camera families and five more on regional rendering, caching and allocation. Two alternating runs of 12 requests took 2,719 and 2,849 ms with compact roles versus 2,879 and 2,755 ms with the preceding stored-grid trial. This screens for regressions only. The full comparison with main belongs to the production pass.

The banding sequence again varied by up to 180 MiB above the control on three requests that ran none of the changed nodes. Repeating both builds gave the same three peaks on each at 533, 533 and 482 MiB. Other requests still varied. Keep the integrated memory check open.

**For review.** Try the smallest typed producer and consumer on existing prepared nodes first. A recipe may choose a configuration before connecting. Require a fixed contract for each prepared instance. Keep dynamic checks at graph construction for properties a marker alone cannot express, including color space, sensor layout and optional input groups. Keep the tile window calculation with Merrill.

### Typed output IDs

**Implementation.** The [contract](../crates/foveonic/src/graph/contract.rs) gives the recipe a copyable `OutputId<T>` from `node.id(&node.ports.gained)?`. The consumer calls `p.source.bind(codes)`. The kind survives until binding and costs no field in the stored graph. Multiple consumers can bind the same ID. IDs are local to a graph by convention. Older numeric inputs use `from`. Both go through the existing connection checks, including runtime properties and branch identity. No additional role table or new execution interface was needed.

**Classic.** With filtering off, the low-ISO code path can restore gain immediately before RootDetail. With filtering on, recursive chroma can still change the numeric input. Independent review identified a risk in keeping both a typed and numeric copy of the gained result across that choice. The [recipe](../crates/foveonic/src/render/recipes/classic.rs) now makes the gain connection last and passes its index directly to the inspection stop. No filter runs in a different order. Quattro still uses its existing dynamic checks. Its numeric consumers explicitly take the index of each named output.

**Checks.** In a disposable build Rust rejected both a Detail ID and a bare integer at RootDetail’s typed input. A graph test feeds two consumers from the same gain output. An SD9 test with malformed GreenWeight still inspects gained codes and fails when requesting root RGB. All 18 Metal readback hashes matched the prior output layout tree on SD9 with filtering off and on. They cover separate and joint inspection, native, half and quarter resolution photographs and the DNG base.

**Integrated checks.** Independent review found no remaining issue on the revised snapshot `1ed66589`. The macOS change gate passed all 62 jobs, including 824 processor tests. Separately, 26 maintained Metal tests and the temporary readback comparison passed. Workspace Clippy, formatting and documentation checks passed.

On an M1 Pro, [the comparison](../docs/testing-coverage.md#compare-two-builds) used six trials, peak memory measurements and cached main baselines from `5d1f44bf`. All five workflows were within noise. These covered single-photo initial selection and quality edits, the two-photo cache workflow, eight-photo warm edits and eight-photo memory pressure. Warm edits for eight photos took 33.1 ms versus 33.2 ms on main. Under pressure, initial selection increased by 30.9 ms against a 31.8 ms threshold and peak memory rose by 21.2 MiB against a 47.2 MiB threshold. These results cover the integrated branch. The full release matrix and discrete GPU comparisons remain outside this slice.

**Owner check.** On a low-ISO SD9 photograph, disable noise filtering and inspect the gained codes, root RGB and detail. Toggle filtering back on and compare the photo and DNG brightness.

### Input ownership trials

**Initial trial.** See the [combined trials](#identity-resolution-and-rewriting-trials) before choosing a production fix. The [node contract](../docs/specs/render-nodes.md#reading-passing-through-and-rewriting) separates forwarding an unchanged input from rewriting a buffer. The trials used the uncommitted typed output snapshot `1ed66589`. Keep the existing last-reader transfer and GPU exclusivity check. Give LumaClusters, ChromaClusters and each ChromaRepair stage one node-owned answer to whether it forwards its input. The graph can ask that question without knowing about jobs, regions or batches. Keep both ChromaRepair stages independent even though they share preparation.

**Reproduction.** Warm the estimator with an active LumaClusters repair. Supply a cached 128 × 128 blue plane, run an empty repair and pool the result. The repair forwarded the same 65,536 bytes, but the planner charged that much for a new output and credited it at the pool while the cache still held it. Declaring the pass-through removed both errors. Estimated additional peak fell from 90,182 to 18,092 bytes including headroom. Two successive empty repairs of the cached plane fell from 144,548 to zero. On fresh storage the final reader received credit exactly once.

**Alternatives.** A separate update trait duplicated the node interface. A runner accepting either read inputs or one transferred input excluded Repair, which reads original samples while modifying another input. Pairing typed input and output handles allowed ordinary execution and publication. The trial still selected the transfer separately from binding it and could copy before validating the prepared extent. Try the pair next on a node that also reads a second input before adopting a general rewrite interface. Validate first and bind once. ResidualRgb can select an out-of-place kernel when shared. Forcing every rewrite to copy would lose that option.

**Active writes.** Continue budgeting for a possible copy. A last graph reader can still share storage with a retained value under another name. In 23 Quattro graphs, removing the matched output charge and release credit retrospectively for both cluster rewrites changed no predicted graph peaks. Actual reuse still matters. Requesting both the original and repaired blue planes forced a copy on both cameras. The repaired pixels matched requesting the repair alone.

**Independent review.** A bare graph test omitted the [checkpoint roots](../crates/foveonic/src/render/artifacts.rs) and suggested a false release. Including those roots and recreating execution each tick preserved both direct and forwarded checkpoints with zero release credit. The copy profile called them requested. Avoid duplicating checkpoint state. A separate synthetic graph charged an externally held 48 KiB RenderedInput plus 144 KiB of scratch and later credited the image. Its current encoder uses the direct graph path without admission. Revisit external ownership before admitting imported graphs.

**Checks.** Disposable release builds on Metal. The small repair change passed 824 processor tests and nine focused checks including regional renders. All 24 initial blue-plane cases matched the baseline. Six more covered a later reader through an alias and checkpoint selection. Later readers matched an independent pool. Both forced chroma stages changed pixels while preserving the caller's RGB and the empty stage took zero additional bytes. Ten readbacks matched across eight requests on DP2 Quattro and SD Quattro H, including native and quarter-scale photographs. The originals exercised active repairs. Empty repairs used synthetic inputs.

**Regression screen.** Three rotating rounds on one Mac, summing render times across eight requests per round and excluding readback. The medians were 2,537 ms on the control, 2,553 ms with the three local declarations and 2,583 ms with the prebound typed pair. All ranges overlapped. Across 62 focused memory records the small change preserved all 92 repair output sizes. Maximum scratch difference was 32 bytes. Two regional peaks rose by 135 and 163 MiB in the first comparison. Repeating in reverse order put both within 1 MiB of the control. The maximum across the suite stayed at 2,212 MiB in all four runs. Repeat the integrated comparison during tock.

### Identity resolution and rewriting trials

**Proposal for review.** Keep read-only inputs by default. Where the algorithm permits it, have the node pair a typed input with its output. The node can declare from its preparation that the result is the same value, or that a real write can reuse storage. Those answers have different consumers. A graph can remove the first operation. The second still runs and needs a new cache version even when it keeps the same allocation.

**Resolve identity first.** In Merrill sharpening the signed detail signal reads a neighbourhood. Applying that signal reads just one RGB pixel and its corresponding detail. At zero strength the node returns the original RGB, including negative samples a dispatch would clamp. Compare the following ways of presenting that fact to the graph.

| Trial | Observation |
| --- | --- |
| Replace the operation with an image alias | Removes the need for detail but still creates a separate cache identity. |
| Redirect equal explicit views | Missed every neutral case in the two-file probe. An absent output view inherits framing from the input. A changed crop or storage window still prevents forwarding. |
| Reconnect readers before patch sizing, leave unused nodes | Pixels and patch sizes matched. The cache still saw the unused signal. Returning to neutral kept an extra 15,481,024 or 31,065,600 bytes alive on the low and medium files and saved work on later edits. |
| Remove unreachable producers as well | Restored the baseline operation and cache observations on all 12 edits. The extra detail planes disappeared. Explicit detail requests still ran the signal. |

**Ownership.** Resolve requested names first and keep each role paired with its resolved value. Several roles can use one render root. Simplify before patch sizing, regional demand, checkpoint selection and admission. Reuse the same step for a rebuilt patch and sensor retention. Keep the selection of inspection and analysis roots in the renderer. The trial's extra name list, parallel vectors and hard-coded analysis name in the graph are disposable. Start with a single output of the same type, grid and effective view. Keep metadata-bearing aliases and independently requested side outputs outside this rule until tested.

**When to overwrite.** Across eight focused Metal checks, 16 of 83 observed operation kinds had at least one run with a pointwise first input, one output, matching data type, bytes and grid. In 479 of 501 qualifying invocations the input was both exclusive and at its last reader. The workload repeats many Merrill patches. This is a shortlist for shader review. A pointwise declaration alone cannot establish safe GPU access. Keep the original available to neighbouring samples, later dispatches and any other input that still reads it.

Sharpening and ColorDQ exercised two inputs and one respectively. The unary trial exposed a hard-coded second-input check. Move extent checks to the node using its typed handles. The graph knows remaining readers and the GPU guard knows actual ownership. Both have to agree. Avoid assuming that one remaining reader means one input slot. These two nodes cannot bind the same value twice. Exercise that case before applying the mechanism to a node that can.

**Fallback experiment.** Three policies on one release binary, identical requests and cache decisions. Totals cover 15 sharpening and three ColorDQ dispatches. Storage requests include recycled buffers. They do not measure peak memory.

| Policy | Output storage requested | Device copies |
| --- | ---: | ---: |
| Always request a new output | 1,025,000,076 B | 0 B |
| Rewrite, copy shared inputs first | 605,002,560 B | 605,002,560 B |
| Rewrite, write a fresh output directly when shared | 605,002,560 B | 0 B |

Direct output needs a suitable shader path. The experiment generated two variants and selected one at execution. The paired ports worked. The duplicate dispatch setup and generic callback still need justification. Keep the existing copy helper for algorithms that require initialized storage. Avoid blanket conversion or an optimistic admission discount.

**Evidence and limits.** Disposable Metal release builds from the typed output snapshot. Independent review prompted the unary trial, the corrected view check and the comparison of actual cache activity. The final variant passed 824 processor tests and eleven focused checks including automatic and zero sharpening, monochrome, retained images and patches. Against the matched control, all 38 inspection and edit readbacks, four ColorDQ readbacks, nine patch buffers and 26 image metadata observations matched. The 40 probe graphs held identical bytes at the end. Their individual peaks varied by up to 31.4 MiB. The highest peak across the six main focused tests was 2,409 MiB on both builds.

The control deliberately made `sharpen.rgb` available for explicit inspection at manual zero. All four skipped signal runs were in those synthetic requests. The existing final-only recipe already avoids this work. Preserve current inspection availability until the [inspection decision](#identity) is settled. Neither the menu nor production code changed in these trials.

**Regression screen.** Three rotating rounds on one Mac. Each round measured 16 inspection or final requests and 12 cached edits on DP3 Merrill low and medium originals. Median summed render time through API return was 1,293 ms for the control. With pruning it was 1,259 ms for fresh outputs, 1,262 ms for copy on share and 1,261 ms for direct output on share. All ranges overlapped. These timers exclude test readback and hashing. ColorDQ and patch checks ran separately. No speed or peak memory benefit established.

**Decision.** [Pilot node-owned identity](#merrill-identity-pilot) and pruning on native Merrill sharpening with no change to inspection availability. Require agreement on pixels, active nodes, cache hits, retained bytes and patch storage before expanding. Keep the [empty repairs](#input-ownership-trials) as the next test of the same rule. Keep active writes separate. An ordinary out-of-place kernel needs evidence of a benefit before adding an in-place variant. Already ordered repairs can continue to use the engine's copy helper. Run the integrated comparison against main for production.

### Merrill identity pilot

Native Merrill color and monochrome sharpening now [declare when the RGB input is unchanged](../crates/foveonic/src/nodes/finish/sharpen.rs). The recipe selects the native method and resolves Auto. It builds the stage even when the selected strength is zero. The [graph](../crates/foveonic/src/graph.rs) follows chains of unchanged values, removes unneeded producers and remaps dependencies and retention hints before either patch sizing or cache planning. A different explicit frame keeps an ImageAlias with just the image input. Active sharpening still writes a fresh output. No shader changed.

The pilot covers single-output operations that forward their first input. All surviving nodes keep their full port lists. Selective side-output demand still belongs to the later required-set calculation. Resolve the typed pairing of input and output for active writes separately. The graph still has a low-level execution path for tests that construct operations directly. It uses the same neutral predicate.

**Inspection.** [Requested roles](../crates/foveonic/src/render/artifacts.rs) can share one graph root. Explicit names keep request order and spelling. The final role asks for the recipe's result and takes the surviving output's name, including for DNG. It has no node of its own. An inspection-only request has no photographic endpoint to keep alive. The existing BuiltRecipe still requires an endpoint, so it takes the first requested output after resolution. Only single-output previews use that ID for spatial planning. The menu is unchanged. With manual zero, sharpening stays unavailable. A direct request for detail still works. When a finishing request needs the entire camera result, only monochrome exposed that detail at manual zero. Preserve that behavior until the inspection decision.

**Independent review.** Reproduced three issues before fixing them. A mixed finishing request hid the original names from the camera and exposed manual-zero sharpening. An inspection-only request kept the unrequested photographic tail live. The final role used the removed stage's name. The reviewer rechecked all three. Regression tests cover these cases, chains, hints, shared roots and different framing.

**Checks.** All 62 macOS change-gate jobs passed on snapshot `7afba8b2`. The processor code matched the timing build. Formatting, processor Clippy and the documentation index passed. On Metal, 829 processor tests and eleven focused GPU checks passed. The expanded mixed inspection test also passed in both modes. Against the typed output snapshot at `1ed66589`, 14 original and inspection images, 12 cached edits, four ColorDQ images and nine patch buffers matched byte for byte. All 14 metadata records, six rejected requests, 12 edit traces and nine patch traces matched. All 34 graph records agreed on active operations, requested outputs, estimated output sizes and bytes held at completion. Individual peaks differed by up to 31.3 MiB.

**Comparison.** The coordinator compared the tracked snapshot at `a4889287` with cached main `5d1f44bf` on the same M1 Pro. Six trials with separate memory runs for `latency-initial-1`, `latency-warm-edit-quality-1`, `latency-cache-workflow-2`, `latency-warm-edit-8` and `latency-memory-pressure-8` stayed within the comparison thresholds. Eight-photo warm editing held at 33.2 ms. Initial selection for that workflow rose from 1,058.5 to 1,088.9 ms, close to the 31.8 ms threshold. The other eight-photo selection rose by 0.7 ms. Peak differences ranged from −22.6 to +21.4 MiB.

### Prepared empty repairs

**Tick at `0f0e0921`.** Disposable release builds on M1 Pro Metal. All 63 repair stages across seven Quattro originals at native and quarter scale had work. Their prepared dimensions matched their inputs. To exercise passthrough, the test builds also cleared the prepared work for luma clusters, chroma clusters and chroma repair. The two chroma repair stages share preparation. Check each stage’s own batches because either can be empty while the other still writes.

| Trial | What changed |
| --- | --- |
| Tell the planner that storage is shared | On a cached 128 × 128 plane followed by pooling, the estimate fell from 90,393 to 18,304 bytes. This removed both a fictitious 65,536-byte allocation and an invalid release credit. Adding one or two empty stages still made pooling run again. |
| Redirect empty outputs to their inputs before planning | Same estimate. Pooling hit the cache throughout the sequence of zero, one, two and zero empty stages after the first render. A malformed graph silently accepted a 64 × 64 input for a 128 × 128 repair. |
| Check the prepared dimensions before redirecting | Both a repair-specific check and declaring the prepared output extent and comparing the graph’s input and output extents preserved the rejection and the hits. |

**Inspect cost.** On a DP2 Quattro with empty repairs injected, requesting only `chroma-repair.single` used to keep `hlp-repair.rgb` as its checkpoint. After redirection the [cache](../crates/foveonic/src/interactive.rs) kept the inputs of the surviving producer instead. The current result and cache together rose from 82.5 to 226.8 MiB, counting shared buffers once. Repeating the request ran sparse repair again. Requesting `hlp-repair.rgb` directly already had that cost on the unchanged build. Across seven pairs of requests, the redirected names and their surviving outputs in the same order gave the same cache roles, bytes and work, cold and repeated. This is the [first requested output’s effect on checkpoint selection](#inspection-names-and-shared-results).

**Checks.** With declared extents, 36 synthetic results, 48 inspection results and 18 results with one chroma repair stage empty matched the control byte for byte. Active stages kept their copy counts. Across another 16 requests, all 37 names, views, descriptions and pixel hashes matched. Held results remained readable after session teardown. 829 processor tests and seven focused Metal checks passed.

**Timing screen.** Three alternating runs of eight DP2 Quattro and SD Quattro H requests each, before readback. Median total time went from 2,548 to 2,595 ms with normal repairs and from 2,435 to 2,416 ms with empty repairs. Ranges overlapped. The largest graph and cache sample after retirement was 596,377,600 bytes in all four cases. These samples do not establish peak usage or admission. An integrated comparison with main remains for implementation.

**Tock.** Each repair checks its own prepared work. The graph removes the stage only when its input matches the declared output extent. A mismatch leaves the normal validation in place. Active writes, copy budgets and checkpoint selection are unchanged. The Inspect cost above remains open.

**Geometry ownership.** A separate table passed from planning to execution had to be compacted with graph IDs, and reduced-photo preparation discarded it. Instead, compose each port’s geometry with its first input while adding the node. Each output carries either a fixed grid or the source grid. Pruning and appending move that geometry with the output. Demand and execution still collect their own arrays of dimensions from those outputs without asking every operation for its ports again.

**Regional checks and review.** Copying storage bounds alone left two NoiseBase outputs at 512 × 384 after Banding narrowed their input to 144 × 112. A reader can drop a window while inheriting the grid. Refreshing geometry only after storage selection then exposed the wrong size during a cache probe. The graph now resolves the candidate’s ports before probing, restores them on fallback and follows the downstream declarations after the first compact result. Independent review rechecked both failures. All 42 graph tests passed.

**Integrated checks.** The instrumented release build matched the control’s 36 synthetic, 48 inspection, 18 mixed-stage and 20 original-file results. All 37 named results also matched on pixels, views and descriptions. The 24 cold and repeated checkpoint observations matched the guarded trial, including the higher Inspect cost. With empty work injected, the eight-request run skipped all 18 empty repair operations. The normal run kept all 18.

**Test isolation.** The unchanged blue-plane check failed after the Quattro and Tiger monochrome regional tests on both the control and the implementation. Both passed alone. The shared device had learned a PhaseGain capacity of 129,724,416 bytes for an 86,482,944-byte output. Use a fresh device to check the original estimate before learning, keeping all three size assertions and the source-release check. Independent review confirmed the coverage. All 14 focused Metal tests passed in the same order, including active writes, region changes, sensor retention and reduced rendering. The release unit runs passed 831 processor and four engine tests.

**Mac verification.** All 62 change-gate jobs passed on snapshot `6326cd69`. The only subsequent Rust change isolated the blue-plane test above. Workspace formatting, Clippy and the documentation index passed. The coordinator compared snapshot `44bf5df1` against main `5d1f44bf` on M1 Pro with six trials and separate memory runs. Opening one photo, one-photo Quality editing, the two-photo Fit and zoom workflow, eight-photo warm editing and eight-photo memory pressure were all within noise. The Quality workflow used a cached baseline. Eight-photo warm edits went from 33.2 to 33.3 ms. Peak changes across workflows ranged from −6.4 to +18.6 MiB. None of these workflows forces empty repairs in Inspect.

### Initial checkpoints

**Tick on `e4c2eb33`.** On the first request the cache predicts where an edit will restart. If the graph needs Texture layers or BlueGuidedReconstruct it uses that stage. Otherwise it takes the producer of the first resolved output and protects the inputs needed to run it again. Reversing the order of the same outputs can change that guess. Subsequent edits use the dependencies that changed. The trials varied only the first guess when neither camera stage applied.

**Order experiment.** On a DP2 Quattro original with active repairs, request `chroma-repair.single`, `chroma-repair.rgb`, `chroma-despeckle.rgb` and `chroma-clusters.rgb` together. Repeat in reverse order. Start a fresh session with the orders swapped. Do the same for two independent branches, `luma-clusters.blue` and `chroma-clusters.rgb`. Cold renders took 10 and 16 operations respectively. The table counts operations on the repeat and capacity held by the cache alone for the four outputs.

| Initial fallback | Four stages | Two branches | Four-stage cache (MiB) |
| --- | ---: | ---: | ---: |
| First requested producer (current) | 4 or 9 | 11 or 13 | 82.5 |
| Earliest requested producer in graph order | 4 | 13 | 82.5 |
| Latest requested producer in graph order | 9 | 11 | 82.5 |
| Protect inputs for all requested producers together | 4 | 2 | 82.5 |
| Existing recipe and tone hints alone | 10 | 16 | 0 |
| Keep all requested results as optional entries | 0 | 0 | 288.7 |
| Keep only the highest output ID as an optional entry | 9 | 10 | 61.9 |

**What the GUI requests.** In comparison mode Inspect asks for a stage followed by its comparison input. Test five pairs using the camera defaults and `comparison_input` for both chroma repairs, chroma clusters, luma clusters and highlight repair. The current order took one operation to repeat each pair. Reversing it took two. Choosing the latest producer kept the one-operation repeat and the usual capacity in either order. Protecting inputs for all producers took two operations and added 82.5–165 MiB of combined cache and delivered capacity over the usual order. On the independent branches that policy also raised cold combined capacity from 226.8 to 350.5 MiB.

**Which outputs count?** Independent review identified a hidden request. Automatic Dehaze adds an analysis result to the graph roots. Choosing the latest producer across all roots protected DehazeEstimate instead of Tone in both monochrome trials. A follow-up chose the latest producer among the host’s resolved targets alone and kept all roots for rendering. All 60 images matched. In both orders the five pairs matched the usual GUI order on operation counts, retained names and capacity across all 40 steps. Automatic Dehaze kept the original checkpoints. The 11 cache tests and both retained-input checks passed.

**Pressure.** Using camera defaults, protect a single edit, trim all optional entries and raise exposure by 0.4. Using hints alone or keeping all requested results as optional entries raised the edit from one operation to seven for SD9 color, four for SD9 monochrome and fifteen for DP3 Merrill monochrome. Merrill color and DP2 Quattro kept their camera checkpoints. The hints-only and both optional-result policies failed the sibling eviction test. Both optional-result policies also failed the retained-grid test after sensor release.

**Two separate gaps.** Choosing a different producer cannot help a single forwarded result. Keeping the result itself cut combined capacity for the injected empty `chroma-repair.single` case from 226.8 to 82.5 MiB, with the tradeoffs above. Also, switching Inspect targets alone need not change any dependency. After requesting both branches and then blue alone, two consecutive requests for `chroma-repair.single` each ran all seven operations. The current policy and the three alternatives tested on this sequence all missed twice.

**Checks.** Disposable release builds on M1 Pro Metal. Each of the seven policies passed 11 cache tests and matched the control on 179 original and injected repair results, 78 direct or forwarded Merrill results and 84 results under simulated cache pressure, including held images after session teardown. The four policies tested on comparison pairs matched all 60 results each. Combined capacity counts shared buffers once, excludes previously displayed images and does not measure peak usage. The pressure test uses the cache’s edit protection and trim operations directly. These trials measure work and storage without establishing scheduler behavior or latency.

**Follow-up.** The host-only trial removes the order effect for the comparison pairs, but graph order still arbitrarily favors one independent branch. It does nothing for the single forwarded result. Investigate which facts should drive retention before adopting another rule.

### Checkpoint ownership

**Tick on `e4c2eb33`.** Distinguish what to keep before the first edit, which inputs a real edit can reuse, and what might help a repeated inspection. Test each choice against the same images, work after switching targets and retained capacity. The [scheduler](../docs/specs/render-scheduling.md) already distinguishes whole and detail images, and edits and other uses. The GUI submits comparison Inspect as a view and single Inspect as an edit. The GUI can also recompose a retained pair without asking the engine again. Repeats below measure engine work.

**Initial choice.** All four alternatives kept the existing camera preference and used the requested photograph when present. For the remaining cases they used only host targets. Each tried replanning when the set of resolved targets changed. The DP2 Quattro original, orders and five comparison pairs are the ones in [initial checkpoints](#initial-checkpoints).

| What to keep | Finding |
| --- | --- |
| Inputs of each requested stage that feeds no other requested stage, chosen before pruning | Repeated all five comparisons in one operation in both orders. The forwarded single repair shared its output allocation, but the four requested stages with injected empty repairs repeated six operations versus one when choosing after pruning. Required remapping an extra list of inputs through identity removal. This goes against planning checkpoints after identity resolution. |
| Those same inputs chosen after pruning | Matched the comparison work without remapping. Both input policies repeated the four-stage chain in nine operations and the two branches in two. |
| All delivered results as optional entries | Repeated the four stages without running any operations. After switching to the photo, cache and current delivery together held 1,345 MiB versus 995–1,016 MiB on the control. |
| Only delivered results with no other requested upstream result, as optional entries | Repeated the four stages in three operations and independent branches in zero. Repeating `hlp-repair.rgb` with `hlp.rgb` took six operations versus one in normal order. SparseRepair also needs blue. An upstream result can cover just one branch. |

**Switching.** Replanning on every target change overrode actual dependency changes. Inspecting a single repair twice and then rendering the photo held 1,139 MiB versus 995 MiB with the original rule. Checking whether any previously selected output still contributes also failed. The session hint for `sensor.phase-cells` survived a switch from the photo to the repair, yet the repair still ran six operations twice.

**Declarations.** A follow-up marked the existing reconstruction outputs in the Merrill and Quattro recipes. When neither applied, the cache used the existing preference for response inputs expressed through the operation interface. This removed the need for the photograph’s name in that fallback. The six camera-default exposure edits after trimming matched the original work counts. Automatic Dehaze kept the same restart inputs. This is evidence for declaring a preference, with the cache retaining authority over protection and eviction. The trial still used a legacy operation match to express response preference. It did not establish a new node requirement or test every appended branch.

**Repair check.** Switching the input of a cached preparation constructor did not actually reactivate repair. Instead clear the prepared batches only for the first two requests, then supply the real batches. Verify that the stage returns, executes and changes the digest. Keeping the forwarded result in the follow-up took 82.5 MiB combined versus 226.8 MiB, then ran one operation versus two on reactivation. This does not resolve the missing blue input above.

#### Editing after a comparison

**Reproduction.** Submit the DP2 Quattro photograph at camera defaults to the scheduler. Set exposure to 0.4, request `chroma-repair.single` and its comparison input as a view, trim all optional checkpoints of the protected photo, request the unchanged photograph as an edit, trim again and set exposure to 0.8. The scheduler ran 33 operations on the final edit. It ran one when skipping the comparison or leaving optional checkpoints alone.

**Why.** The first exposure edit protected `crop.rgb`. Returning from the view took one operation using that crop. The planner compared the photograph against the last planned inspection graph. It chose `chroma-repair.single` and `hlp-repair.blue` as restart inputs, even though the cache hit meant neither buffer had to be produced. The next trim removed the crop. The cache already records the generations of each completed image separately at commit.

**Scheduler alternatives.** Hold the opening policy fixed. Request the comparison twice, trimming before the repeat and before each subsequent edit. Vary only which input versions the edit keeps across the view. The whole-set equality trial ran only with two visits.

| Trial | Final exposure work | Cost or limitation |
| --- | ---: | --- |
| Current behavior | 33 operations | The previous plan belongs to a different use. |
| Restore the earlier restart inputs when all version numbers match | 33 | The cache can discard an unretained downstream version and assign a new number on return. |
| On commit, keep the previous inputs when all are still held and in the current graph and the new set is incomplete | 1 | Small local change. The planned and committed sets can disagree. A version’s presence in the graph alone does not establish its relevance. |
| Compare each resolved version with the last committed set for this image | 1 | Reuses records the cache already owns. Requires passing the edit or view distinction to planning. This trial covered the scheduler path only. |

**Direct return.** Skip the unchanged render. After one comparison, trim and set exposure to 0.8. Trim again and raise exposure to 1.2. The first edit took one operation on all three builds. The second took 33 on the control and one on both alternatives. With saturation also set to 0.4 on the first edit and held there, the second took 34 versus two. All ten additional submissions matched the control’s named images on both trials.

**Limits.** The last two alternatives matched all 39 image hashes and names across 32 scheduler submissions each, including one or two visits to the comparison. Neither helped single Inspect. The GUI treats it as another edit, which replaces the previous edit record. After trimming, returning to the photo ran 33 operations and the next exposure edit ran 15. Neither trial changes how sensor protection follows the current plan. A native working photo still owns the decoded source.

**Review.** Independent review identified the second input to SparseRepair, the role of the GUI’s retained comparison and the gap between a bare graph and scheduler requests. The direct sibling eviction and source-release checks exercised the original fallback. Five pressure and failure checks passed with each scheduler variant enabled. Only the failed edit and two jobs taking turns exercised the per-image comparison in those checks. A plan with no changed dependencies can still inherit a previous request’s selection. No guard triggered the commit fallback.

**Evidence.** Disposable release builds on M1 Pro Metal. Each of the four initial alternatives matched the control on active and injected empty Quattro repairs, all 60 comparison results, 44 edit and view results, 24 camera-default results and 52 direct and forwarded Merrill results. The follow-up declaration trial also passed two regional checks and five pressure and failure checks. The scheduler reproduction used one native photo with ample GPU room and forced optional trimming. Counts are executed operations. Capacity counts the cache and current results once per buffer. These trials establish neither peak memory nor GUI latency.

**Proposed boundary.** Hosts declare what result they want and how the job counts, as today. The recipe identifies unusually valuable opening inputs through its selected outputs. The graph resolves identity and dependencies. The cache chooses actual restart inputs and optional retention using the versions available for this image. No new checkpoint tuning for ordinary node authors. Defer general Inspect retention changes. Discuss the scheduler case before implementing. Favor comparing with the same committed image. Before adopting that approach, test the unchanged subset, cancellation, eviction, repeated planning, reduced photos after releasing the source and switching between whole photos and regions. Carry the opening preference into the relevant node migrations.

### Sliding and switching controls

**Goal.** Keep dragging fast. The owner usually adjusts detail in one pass, then moves between tone and color. Keep Before images available for toggling while space allows. Their retention and the comparison problem above remain separate.

**Workload.** Simulate seven tone drags (four exposure, two contrast, one shadows), three consecutive detail drags (Fine, Coarse, sharpening) after the first exposure and two color drags. Try two saturation drags, then replace the second with red saturation in Color Editor. Leave ColorDQ on automatic. It uses camera calibration and noise settings. Exclude the early experiment that varied its gain from workflow timings. Frequencies are assumptions.

**Exploration.** Compare restarting at changed inputs, moving upstream within a GPU time allowance, ranking saved GPU time per logical byte and adding one optional checkpoint to the bounded walk. A 2 ms allowance reached back to texture tiles and turned two operations per exposure update into twelve. Ranking chose a nearby buffer but missed the return to exposure. Trimming removed the hybrid’s extra buffer. These trials also changed opening preferences. Discard unstable timing runs with multi-second stalls.

**Isolated trial.** Keep opening policy unchanged. When the sole restart input has one parent already held for the previous whole edit, try protecting that parent, protecting both or protecting the parent and keeping the immediate input only while space allows. Only Tone followed by Saturation exercised this rule here. With the last option, the input to Tone survives a trim. Saturation can still reuse Tone’s output until then.

| Alternating exposure and saturation at 1200 × 800 | Current | Protect Tone input, keep output opportunistically |
| --- | ---: | ---: |
| First exposure update after saturation, trimmed | 23.25 ms (19 operations) | 1.47 ms (2) |
| Repeated saturation update, trimmed | 0.91 ms | 1.47 ms |
| First exposure update after saturation, ample room | 1.46 ms | 1.47 ms |
| Repeated saturation update, ample room | 0.90 ms | 0.90 ms |

Both retained 24.5 MiB during saturation after trimming. Protecting both buffers kept both updates fast at 36.8 MiB. With 48 updates per drag the time saved on return roughly paid for replaying Tone. At native size repeated saturation after trimming rose from 3.92 to 19.58 ms in two short runs. One upstream operation can be expensive.

**Session results.** With optional inputs trimmed after each update, median totals over four runs of 12 drags × 6 updates went from about 382 to 332 ms with two saturation drags. With Color Editor they went from 433 to 423 ms, within run variation. Color Editor itself still ran 30 operations then 14. With room that mixed session took about 346 ms either way.

**Evidence and limits.** Disposable release builds at `e4c2eb33` on M1 Pro Metal with `blue-parking-sign.x3f`. Time scheduler submission through GPU completion per update, excluding opening, trims, readback and GUI. Table shows medians across six runs. Memory counts cached buffer capacity. Separate checks matched pixels and view descriptions for 111 results per alternative, 20 more with scheduler release after saturation and 28 for the proposed option across four copies. Forced release exercises eviction without establishing admission under real pressure.

**Review and next decision.** Independent review flagged the ColorDQ assumption, unstable timings and eviction of the hybrid’s optional buffer. Keep the exact restart as the baseline. Before generalizing, test realistic partial eviction, expensive producers and branched inputs. The measurements support trying a change in eviction priority for short switches. They do not justify predicting control frequency in recipes or always moving one operation upstream.

### Static checkpoint preferences

**Direction.** Keep current sliding performance through migration. Protect required sensor storage and the unchanged inputs feeding the changed part of the graph for the active edit. These may be several inputs. Separately, let the cache use ordered preferences for optional outputs. Supply them statically for now. Keep one place to change how the order is chosen. An output preference must neither demand otherwise unused work nor guarantee retention.

**Current behavior.** In the Merrill trial the opening protects the three inputs to Texture and also retains the linear RGB entering Tone (`linear.edits`). This includes earlier edits. Exposure protects that linear image. Saturation protects `tone.rgb` and can still reuse the earlier image on return to exposure until it is evicted. The cache recognizes certain operations directly and the graph already carries ordered session outputs from recipes. On a protected photo, stale and ordinary optional entries can go before preferred ones. The planner currently also treats session outputs as live for the allocation estimate. Check this when changing selection. Keep special handling of opening, image comparison and overlapping storage explicit in tests.

**Latest inputs alone.** Disable the opening preference and extra checkpoint selection. Retain only sensor data on opening and shed optional inputs after each completed edit. Compare with unchanged behavior at `e4c2eb33` using the previous trial’s mixed sequence with Color Editor. Median time for the first exposure update after saturation, with room for all checkpoints, on M1 Pro Metal follows.

| Work per update | Current | Latest inputs only |
| --- | ---: | ---: |
| 1200 × 800 | 1.8 ms | 40 ms |
| 2400 × 1600 | 4.4 ms | 116 ms |
| Eight previews at one eighth scale | 17 ms | 179 ms |
| 4800 × 3200 whole image | 22 ms | 505 ms |

Six runs at quarter scale and four elsewhere. Native used exposure, contrast, saturation and exposure only. Each update waited for the whole batch. All photos were copies of one Merrill source. These are scheduler and GPU times, excluding presentation. At quarter scale the mixed session took 357 vs 486 ms with median cached capacity of 70 vs 25 MiB. Within the initial exposure drag, updates after the second took about 1.4 ms on either policy. Forcing all optional entries out after each update made both returns about 38 ms. This test isolates retention under ample admission headroom. It does not measure peak memory.

**Review.** All 116 paired deliveries matched in pixels and image metadata. Independent review identified a second expensive update when Color Editor first changes the graph. Count its first two updates separately from steady dragging. The trial also computes eviction bounds when discarding optional versions. No production change.

**Low-memory hosts after migration.** Implement the [checkpoint retention requirement](../docs/specs/render-scheduling.md#checkpoint-retention) in the existing planner and trim path. The owner agreed to automatic reduction under pressure plus an optional host ceiling. Today eviction-protected photos keep the latest edit’s inputs. Keep that behavior during migration. Later test sensor-only, restart-input and optional retention with single and multiple photos, regions and released decoded sources. Compare each with a cold render, verify held bytes and admission on a constrained device, and check recovery when room returns. Keep recycler policy, displayed results and execution peaks separate. No new user-facing setting is required for the migration.

**After migration.** Replay observed session edits to estimate how much time retaining each eligible output would have saved given the other retained inputs. Compare with static preferences before using that history to reorder them. Avoid baked-in control frequencies or latency budgets. Measure the gap between pressing a handle and the first value change separately before considering GUI preparation on press.

### Active writes

**Tick at `e4c2eb33`.** A Quattro LumaClusters repair can change a blue plane. The Merrill Repair operation updates calibrated layers while reading immutable sensor samples from a second input. Compare both against the existing last-reader transfer and GPU ownership check. Keep budgeting for a possible copy. Extra graph readers, retained checkpoints and external owners can prevent reuse even at the final read of one name.

**Trials.** Pair a typed input with its output. Attaching a guard to the pair worked but made the handle own storage, violating the [node contract](../docs/specs/render-nodes.md#ports-and-outputs). Keeping the guard in the execution context allowed the same operation to borrow another input normally. Both first attempts discarded the declared output slot on return. The revised context trial preserves it through ordinary publication and checks the declared output length before taking ownership or copying.

**Reproduction from independent review.** Supply a 128 × 128 imported blue plane with 16,385 floats. The importer accepts the larger buffer. The initial port trial silently returned 65,540 bytes for a 65,536-byte output in active and empty repairs. The old helper rejected the mismatch. The revised trial rejects it in both cases. The 16,384-float control succeeds. Keep the geometry check as equal byte lengths alone cannot distinguish different grids.

**Metal evidence.** Both initial trials and the revised context matched the baseline on 30 synthetic cases and 17 photographic outputs from DP2 Quattro, SD Quattro H and a Merrill photo. The comparisons include pixel hashes, transfer or copy decisions, copy reasons, and synthetic estimates and release credits. The Merrill repair reused 193,019,904 bytes when exclusive. Requesting calibrated layers too forced a copy and left both originals unchanged. The repair’s result was identical.

**Capacity and validation.** All ten expanded Metal checks passed. They included ordered repair fixtures routed through the new invocation and two equal-byte, different-grid failures. A recycled 3 MiB allocation held a valid 2 MiB blue plane. An exclusive repair reused it and recorded 3 MiB for the estimator. Forwarding an unchanged input taught nothing. Holding the original forced exactly 2 MiB to be copied. Preserve these checks in the implementation.

**Timing screen.** Four paired M1 Pro Metal runs alternating the order of instrumented release builds gave median totals of 3,365 ms on the branch and 3,448 ms on the checked trial for twelve requests. Timed calls included wall profiling and excluded pixel readback. The largest difference was the final Merrill render (630 vs 709 ms). In five more paired runs of the Merrill sequence alone the final medians were 696 vs 705 ms, with ranges of 669–729 and 520–738 ms. The initial gap did not repeat at that size. Recheck in uninstrumented application workflows against main before landing.

**Implementation.** LumaClusters and Merrill Repair declare one rewrite pair each through the [port builder](../crates/foveonic/src/graph/contract.rs). The normal invocation moves or shares the input guard according to graph readership. The runner checks the declared grids and the context checks logical length. For an active write it also checks actual ownership and supplies a copy when needed. An unchanged input keeps its owner. Both routes use normal output publication. The code leaves checkpoint preferences, admission estimates, shader work and ResidualRgb’s separate output kernel unchanged.

**Review.** The first version discarded the typed input handle after recording its slot. Both recipes still depended on positions. Each pair now exposes borrowed handles for recipe wiring and output selection. The capacity test measures actual device copy bytes and checks unchanged originals and identical repaired pixels. Independent re-review found no blocker. Merrill inherits its calibrated grid, so grid equality does not independently check the preparation’s source dimensions. The recipe gets both from the same photo. Revisit this assumption if the inputs can come from different sources.

**Checks.** The final implementation reproduced all 116 observations from the branch, including the 30 synthetic cases and 17 photographic outputs above. All 13 focused Metal checks and 831 processor unit tests passed. The two new GPU checks preserve the size, capacity, ownership and grid cases. Formatting and native workspace Clippy passed.

**Application checks.** All 62 macOS change-gate jobs passed. Six trials per build on M1 Pro against main `5d1f44bf` put latency and peak memory within the comparison thresholds for initial selection, quality edits, the two-photo cache workflow, eight-photo edits and eight-photo memory pressure. Eight-photo warm edits measured 33.2 ms on main and 33.3 ms on the working tree. Under pressure both measured 74.9 ms. Peak memory differences ranged from −21.2 to +17.6 MiB. This compares the entire branch with main.

**Owner check.** On `blue-parking-sign.x3f`, inspect `repair.layers` alone and alongside `calibration.layers`. The repair should match and the calibration should stay unchanged. On `sd-quattro-h.x3f`, compare `luma-clusters.blue` alone and alongside `luma-despeckle.blue`.

### Identity, cache keys and retained memory

**Tick at `89b8058a`.** Keep three decisions independent. Can this operation pass through its input unchanged? Which parameters affect the requested output? Which CPU allocations does the prepared value hold? The graph still resolves neutral operations before planning, validates output geometry and preserves views. A stored alias can share pixels without being removable. Do not change routing, checkpoint policy, GPU storage or admission rules here.

**Two alternatives.** Two disposable release builds applied the same parameter keys and pass-through predicates to the nine nodes using `PreparedNode`. Direct methods on each node worked, but repeated the shared-owner check in both repairs and left that check in the graph for HighlightRestoration. The second build let the preparation cache and graph use one accounting trait. The implementation for `Arc<T>` counts the allocation and visits its contents only for the first owner. The existing [inventory](../crates/foveonic/src/recipe.rs) still deduplicates shared tables across owners and cache keys. Inline fields already belong to the graph or containing allocation.

**Measurements.** Both alternatives reproduced all 69 observations from the control. These cover 24 inspection results, six edits, metadata, node execution, cache state and three requests where `sharpen.rgb` was already unavailable at zero. On 23 graphs, graph-first and preparation-first traversal agreed. Both alternatives produced the same 61 accounting observations. All 15 complete graphs stayed complete and all eight incomplete graphs still reported the remaining unmeasured owners. The [execution inventory](../crates/foveonic/src/render/driver.rs) uses the recorded bytes and currently ignores the completeness flag. A missing charge does not itself block admission.

- DP2 Quattro LumaClusters held 639,636 bytes on its own. The graph added zero after the preparation cache counted the owner. The only combined increase in these captures was 280 bytes per previously uncounted HighlightRestoration preparation.
- A Classic RootDetail table held 266,144 bytes of values in a 524,288-byte allocation. Reserving more capacity left its key unchanged. Modifying one entry changed the key. Independently allocated copies each cost their full capacity. On the SD9 original, seven graphs containing RootDetail each gained exactly 524,288 previously uncounted bytes. The eighth graph had no change. All eight cache snapshots matched the control.
- Keep the neutral check cheap. A synthetic scan across 17 blue repair stages took tens of nanoseconds when checking prepared work and several microseconds when building each key as well. This only measures the cost of eager work. The Merrill repair key alone held 1,383,324 bytes of payload for `blue-parking-sign.x3f`.

**Independent review.** The first checks did not exercise RootDetail, allowed zero bytes for the synthetic blue repair and used only nodes whose outputs share one parameter key. The expanded trial checked the table above and required 368 bytes for a shared blue repair on this build, counting equal but separately allocated preparations twice. Checks against the control verified each unknown owner list and the combined totals. The expanded trial moved the repair accounting implementations into the node modules, removed the trial’s second trait name and passed the output name to the key method.

**Cache behavior.** Changing only the projected rectangle of a Merrill NoiseBase changed the keys of `noise.layers` and `noise.edges` and preserved both tile keys. The trial moved the existing choice into a node-local helper without migrating the rest of NoiseBase. A node-wide key alone cannot express this. The [full cache identity](../crates/foveonic/src/interactive.rs) also includes the operation, data type, output name, view and parent generations. A change from sRGB to Adobe RGB invalidated both Tone and SharpSignal through this identity. Rebuilding in the same space reused both versions.

**Checks.** On M1 Pro Metal, three rotating rounds of each original alternative and the control matched all 30 pixel hashes per run. Median cumulative times for five warm Merrill edits were 49.46 ms on the control, 49.56 ms with direct methods and 51.33 ms with shared accounting. Ranges overlap. The expanded build matched the same 69 observations, passed 835 enabled processor tests including the probes and five focused Metal tests including regional rendering. Three more Classic checks passed on both the control and expanded build, covering the SD9 inspection session, TIFF, DNG brightness, filtering and cropped output. The expanded build was outside the rotating timing comparison. Rerun integrated latency and memory checks for production.

**Follow-up review.** Remove duplicate inherent and trait methods named `account` on migrated owners. Importing the trait can change which method Rust selects on an `Arc`. Call the same shared implementation in the graph, preparation cache and tests. Exercise a nonempty repair. In the maintained RootDetail test use the declared `root.rgb` role and the measured capacity of each clone. The disposable test assumed the clone allocated exactly its length.

**First proposal.** Ask each migrated node for a parameter key per requested output. Default to no pass-through and reuse existing neutral predicates. Share retained storage accounting across graph and preparation owners. Require each migrated type to say explicitly when it holds no additional storage. Keep existing exact key comparison, graph compaction and the accounting of unmigrated operations. Carry the capacity, colour space, per-output and shared ownership checks into production. Revisit the remaining neutral routes and registration separately.

### Deriving cache identity and retained memory

**Decision to test.** How much bookkeeping can the engine derive from the parameters, ports and spatial rules a node already needs to execute? Judge alternatives against the [cache requirements](../docs/specs/render-nodes.md#cache-identity). Keep the [first proposal](#identity-cache-keys-and-retained-memory) as the comparison. The Rust interface is open.

**Fault injection at `89b8058a`.** In a disposable Metal build, add a scalar to Tone and use it in exposure. Deliberately leave the handwritten key unchanged. After the edit a warm render returned 1.0 where a fresh render returned 1.5. This reproduces the risk of forgetting a field. There is no known stale Tone result in the shipped code from this test.

**Alternatives.** Try each on Tone, RootDetail, LumaClusters and Repair. Use one description of the fields for two independent operations. Keys compare values exactly after fingerprinting. Retained memory counts owned capacity and charges shared allocations once. A neutral check needs neither operation.

| Approach | What a node author maintains | Result |
| --- | --- | --- |
| Exhaustive Rust pattern | Struct, field bindings and visits | Omitting the binding failed compilation. A rest pattern or an unused binding still allows omissions. |
| Custom derive | Ordinary Rust struct with a derive | New fields participate automatically. Requires a procedural macro crate. |
| Separate algorithm and parameters | Same derive plus a forwarding implementation for Tone | Moving dispatch alone changed no dependencies and added no protection. |
| `parameters!` | One named struct declaration inside a small `macro_rules!` macro | Same field coverage as the derive. Handles the four tested structs. Check formatting and editor support before wider use. |

**Where the fields matter.** The engine still supplies upstream and spatial identity. It cannot infer which fields actually affect a shader from its ports.

- Local Contrast overwrites initial dimensions. With a fixed 64 × 32 render, changing only those placeholders changed the old key without changing any pixels. Keeping just the effective values and luminance restored a hit. Changing the amount invalidated the result and matched fresh GPU output. Independent review recommends constructing the uniform at dispatch from those inputs, preserving white-adjusted luminance and avoiding the trial’s round trip through two structs. Sharpen uses its initial axis, so there is no general rule to drop shape fields.
- Moving the projected rectangle changed two of four Merrill NoiseBase keys. Including every field changed all four, losing the distinction for `noise.tiles` and `noise.pattern-seed-tiles`. Preserve the existing selection. This measured keys only. Changing RootDetail’s pass order changed both trial keys while only `detail.signal` pixels changed. Check whether the real rotation and view permit a hit on `root.rgb` before adding an exception.
- Building a key and comparing it to the same allocation for a synthetic 266,144-byte Classic table took 23.4 µs with an owned vector and 81 ns with an existing immutable `Shared` table (median of seven runs of 1,000 lookups). This excludes table creation and comparison of independently allocated equal contents. Automatic field traversal alone still copies vector contents into keys.

**Checks.** The four alternatives and the additional Local Contrast trial matched 69 control observations and 61 accounting observations apart from eight extra Tone key bytes for the test scalar and colour space. Each reused an independently rebuilt equivalent graph, missed on the scalar edit and the upstream edit, then hit on repeat. Cold and warm pixels agreed. The last build passed 837 enabled processor tests including collision, capacity and scale checks, six focused Metal checks including multiscale regional output, and four further GPU checks. The fixed-size Local Contrast trial still needs a real region and resolution change if adopted.

**Timing.** Five rotating rounds on M1 Pro measured the total for five warm sharpening edits on `dp3-merrill-low.x3f`, excluding readback. Medians in table order were 53.32, 50.96, 52.53 and 55.03 ms against 52.83 ms for the handwritten trial. The macro ranged from 51.64 to 56.00 ms and the control from 50.99 to 54.23 ms. Recheck on the integrated change against main. These trials do not establish a speed difference.

**Agreed tock.** Use `#[derive(NodeParameters)]` on the four mixed parameter structs. The owner chose the derive to keep ordinary Rust declarations and editor support. It adds one small procedural macro crate. Both generated approaches covered new fields, while the manual pattern required repeating them. Visit fields separately for keys and retained memory so neither operation triggers the other. Keep plain data keys for packed values, preserve shared tables and existing output-specific rules, and leave routing, admission policy and checkpoints unchanged. Do not add a second algorithm type or field annotations.

### NodeParameters implementation

**Scope.** Tone, RootDetail, LumaClusters and Repair use [the derive](../crates/foveonic-derive/src/lib.rs). It enumerates every field without annotations. [The processor](../crates/foveonic/src/recipe.rs) interprets each field for an exact key or for retained bytes, on demand. The graph supplies output and upstream identity. The graph and preparation cache now share the owner check. This fills missing graph charges for RootDetail and LumaClusters. The camera repair’s mutable preparation vectors still contribute their contents to each new key.

**Review.** Compare consecutive Tone versions with one change at a time because the cache may release earlier versions. Check the nonempty LumaClusters payload against the expected job, batch, point and donor positions. A derive-only edit reproduced a stale build identity in the isolated build fixture. Adding the new source directory to the build watches fixed it. All seven build identity tests passed.

**Checks.** On M1 Pro, the integrated code with the temporary exposure field matched all 69 observations from `89b8058a`, including 30 pixel hashes. The edit now returned 1.5 both fresh and warm, with a hit on repeat. Adding an unsupported field type failed compilation. Combined preparation and graph totals agreed in both traversal orders for all 23 graphs. The graph alone now accounts for 639,636 bytes of LumaClusters on the DP2 Quattro example, with zero added when its preparation was already counted.

The production build passed 835 processor tests and 11 focused Metal checks, including full versus regional rendering, Classic outputs, repair and preparation reuse. Formatting, native and browser Clippy and documentation checks passed. Independent re-review found no blocker.

**Application checks.** The macOS change gate passed 55 jobs on snapshot `480594b8`. The other seven were blocked at discovery. Directly launching the procedural macro test executable failed to load Rust’s shared standard library. The [test planner](../scripts/profiling/rust_test_inventory.py) now supplies the host toolchain library directory for these executables. Only the planner and its tests changed in snapshot `ed581e5f`. All seven blocked jobs and the Python suites passed on rerun, covering all 62 jobs together. Linux and Windows loader paths have simulated coverage only.

**Performance.** `coordinate.py compare --memory` ran eight trials per build on the same Mac against main `5d1f44bf`. Initial selection, single-photo quality edits, two-photo cache reuse, eight-photo edits and eight-photo memory pressure were within the comparison thresholds. Single-photo warm edits measured 16.7 ms on both builds. Eight-photo edits measured 33.3 ms on both, or 74.6 ms on main and 74.4 ms on the branch under pressure. Peak memory differences ranged from −7.5 to +21.7 MiB. This measures the full branch.

**Owner check.** On `dp3-merrill-low.x3f`, change exposure, then the tone curve, then restore the initial settings. Compare the result with reopening the same recipe. On `dp2-quattro.x3f`, compare `luma-clusters.blue` alone and alongside `tone.rgb`.

### Ownership of variable-length parameters

**Investigation after the derive.** The [current key builder](../crates/foveonic/src/recipe.rs) copies each owned vector into a new exact payload. The graph and cache can outlive one another. Sharing a frozen allocation lets both keep it alive. Fingerprints reject differences quickly. Independently built equal tables still need a byte comparison. [Cache interning](../crates/foveonic/src/interactive.rs) discards repeated equivalent keys, so repeated copies need not all stay resident.

**Survey.** Among node structs outside tests and the ColorField reference code, 52 fields containing vectors in 31 structs across 28 modules contributed to keys. Eight used the derive, one in RootDetail and seven in Repair. The other 44 used handwritten paths. This counts declarations, including one array of two vectors. It excludes temporary construction data and execution scratch. No surveyed CPU table needed mutation after graph insertion.

- [ColorField](../crates/foveonic/src/nodes/sensor/color_field.rs) remaps and deduplicates repair coordinates. [Despeckle](../crates/foveonic/src/nodes/sensor/despeckle.rs) scales thresholds. [RowGuard](../crates/foveonic/src/nodes/sensor/row_guard.rs) rebuilds filter weights. [SpatialColorGain](../crates/foveonic/src/nodes/color/spatial_color_gain.rs) replaces axes. These adjustments consume the preparation before insertion. Freeze after the last adjustment.
- [Camera repair](../crates/foveonic/src/nodes/sensor/camera_repair.rs) builds lists, orders repairs and packs cluster batches before publication. Its detector and mask updates write private GPU uploads. Preserve those separate writable buffers. The trial duplicated seven fields in a mutable draft. Prefer local builders that return the finished tables to one construction of `Prepared`.
- [HighlightRestoration](../crates/foveonic/src/nodes/sensor/highlight_restoration.rs) builds 18 coefficient pairs from two 3 × 3 matrices. Consider fixed arrays for fixed lengths. [TwoScaleNoise](../crates/foveonic/src/nodes/color/two_scale_noise.rs) copies brightness into an expanded lookup and keys both even though the adaptive path only reads the expanded table. Revisit this during migration.

**Measurements.** Six rotating release rounds on M1 Pro compared vectors, existing `Shared<T>` tables and shared tables appended directly as key payloads. Each round used medians of nine runs, 400 repeated key builds and comparisons per run. The table counts retained CPU table storage plus one key, excluding containing structs, allocator overhead and GPU storage.

| Case | Vector bytes | Shared bytes | Same preparation, vector → shared | Separately built equal preparation, vector → shared |
| --- | ---: | ---: | ---: | ---: |
| Classic RootDetail, 66,536 entries | 790,608 | 266,352 | 24.1 → 0.15 µs | 24.2 → 7.0 µs |
| Repair, `blue-parking-sign.x3f` | 4,106,468 | 1,383,804 | 121.4 → 0.46 µs | 121.6 → 35.2 µs |

RootDetail shed 258,144 bytes of spare capacity and 266,112 net key bytes. Repair shed 1,339,644 spare bytes and 1,383,020 net key bytes. Other photos can have smaller tables. A Merrill sharpening session asked for the same Repair allocation three times. Classic constructs RootDetail per recipe and queried both output keys in the session test. Preparation plus one key cost 1.642 ms with vectors and 1.649 ms with shared tables for the Merrill example. Direct payload insertion saved another 224 key bytes there and also changed how Tone and LumaClusters keys were built. The measurements establish no application latency gain.

A second six-round comparison tested borrowing the cached Classic root slice and reserving exactly enough space for the additional ramp. Preparing RootDetail alone rose from 9.3 µs with vectors to 21.7 µs with sharing because the fingerprint moved earlier. Including the first key gave 26.5 µs for vectors, 21.9 µs for sharing and 21.4 µs for sharing with exact reservation. The last variant also required changing how white balance extends the root table. The small timing difference alone would not justify that change.

**Checks.** Both the simple sharing trial and the exact reservation variant passed 835 enabled processor tests and eight focused checks covering Classic and Merrill originals, cluster scheduling and warm reuse. Both the direct payload and exact reservation variants matched all 69 observations from the derive trial, including 30 pixel hashes. No production code changed in this investigation.

**Agreed.** Keep mutable vectors in preparation. Publish variable-length tables as `Shared<T>` and use fixed arrays where the length is intrinsic. Migrate the eight derived fields together, then remove vector support from the parameter visitor. Keep existing per-output selection. Migrate handwritten keys with their nodes. Independent review confirmed the ownership split. For production tests cover a clone, separately allocated equal tables, a changed entry, and the combined inventory with keys, in both traversal orders.

### Immutable parameter tables

**Implementation after `423a8979`.** Repair builds its ordered records, phases and packed clusters locally. Phase selection sees the original and JPEG records before adding room for runtime detections. RootDetail freezes its combined response table after appending the ramp. All eight variable-length fields now use `Shared<T>`. The parameter visitor no longer accepts vectors. Adding a `Vec<i32>` field to an otherwise valid derived struct in a disposable build failed with E0277 on that field. Existing handwritten keys migrate with their nodes.

**Review.** Independent review found stale vector guidance in the node instructions. Updated it to describe the final conversion. Tests cover cloned and independently built equal tables, a changed table entry, and nonempty Repair tables counted with their key in either order.

**Local checks.** All 836 enabled processor tests passed on M1 Pro with Metal access. The first sandboxed run could not obtain an adapter for four of them. All 15 selected GPU and original-file checks passed, covering both affected node suites, ordered and concurrent clusters, retained inputs, warm edits and regional renders. Workspace formatting, native and browser Clippy, and documentation checks passed.

The instrumented run reproduced all 69 observations from the derive trial, including 30 pixel hashes. Across 23 graphs the combined graph and preparation inventory agreed in both orders. It fell by 732,036 bytes in eleven cases and 1,339,756 bytes in three. Nine were unchanged. This inventory excludes keys, allocator overhead and GPU allocations. The graph still contains operations without full accounting.

**Application checks.** The macOS gate passed all 62 jobs across two runs of snapshot `b25585ba`. A simultaneous trial build interfered with GUI checks. The first pass completed 25 jobs successfully. After local builds and trials stopped, all remaining 37 passed on the same snapshot. Run future experiments separately from acceptance and timing.

**Performance.** Eight trials per build on the same M1 Pro compared snapshot `b25585ba` to main `9c8c8e90`. All five latency and peak-memory workflows were within noise. Both builds measured 16.7 ms for one warm quality edit, 33.2 ms for eight photos and 74.9 ms for eight under pressure. Peak differences ranged from −1.7 to +15.0 MiB. This covers the whole branch and establishes no application-level memory saving.

**Owner check.** Compare a Classic photo’s root and detail inspection with a fresh render. On `blue-parking-sign.x3f`, inspect `repair.layers`, change the repair cutoff, then restore it and compare with a fresh render.

### Camera metadata and node preparation

**Agreed.** Apply the [camera metadata boundary](../docs/specs/render-nodes.md#camera-metadata) before comparing nodes across families. Check whether two recipes can use the same implementation by supplying different values. Verify the photographs for both families before merging.

**Example.** Repair and Color Field both read camera defect records. Repair preserves record order, duplicates and flags. Color Field uses unique pixel locations. Share the family interpretation of the records and keep each algorithm’s selection and ordering local.

**Merrill trial, disposable builds only.** [Technical preparation](../crates/foveonic/src/render/recipes/merrill/technical.rs) already chooses the working grid before composing the reduction and recovery operations. Compared three ways to supply [Color Field](../crates/foveonic/src/nodes/sensor/color_field.rs) with typed camera facts. All three sort and deduplicate once, after mapping the native defects to the requested cells. Production currently sorts at both resolutions.

| Trial | Where the sampling facts came from | What it required |
| --- | --- | --- |
| Direct | The recipe’s `WorkingGrid` | Project records as the family reads the coordinates. |
| Forward | A CPU result from the configured pooling operations | Hold native indices until the producers are available, then map them. The probe inspected three reduction producers and still used recipe geometry. It tested the data dependency without implementing a general graph pass. |
| Reuse | The same recipe grid and the native records already prepared for Repair | Read only the original main and JPEG entries. Exclude the GPU detection slots. Preserve the flags and order for Repair. |

**Evidence.** All three produced the same exact keys as production on 144 graphs. Used `yellow-flowers-and-stroller.x3f`, `blue-parking-sign.x3f` and `dp3-merrill-low.x3f`, both recovery methods, colour and monochrome, repair on and off, and divisors 1, 2, 4, 8, 16 and 64. The pooling description and recipe also agreed on the scale, horizontal extent, origin and independent noise multiplier used in [noise preparation](../crates/foveonic/src/render/recipes/merrill/preview.rs). The noise check compared values only.

Independent review prompted further checks on the clipped `sunlit-red-flower.x3f`. All three alternatives matched production final pixels byte for byte in 24 fresh and 24 session renders covering both solvers, a selectivity edit and divisors 4 → 8 → 4. All three also matched a native render with manual repair cutoff 2. Zeroing the two camera lists in memory preserved the distinction between enabled repair with no entries and disabled repair.

**Ordering issue resolved by [Merrill inspection order](#merrill-inspection-order).** In the default noise path, removing `WhiteBalanceColorCorrections` still allowed `repair.layers` at divisors 1 and 4 while `highlight.layers` failed on the missing matrix. That matrix also feeds calibration in the multiscale path, so repeat the test with a setting used only by Color Field. With multiscale rows and columns and directional banding enabled, call the technical recipe builder directly with Color Field selectivity 2 (invalid). All four requests succeed with valid settings.

| Requested output | Native with invalid selectivity | Quarter scale with invalid selectivity |
| --- | --- | --- |
| `row-guard.layers`, `multiscale.layers` | Succeeds | Fails on Color Field |
| `repair.layers` | Succeeds | Succeeds |
| `highlight.layers` | Fails on Color Field | Fails on Color Field |

[Native layer construction](../crates/foveonic/src/render/recipes/merrill/native_layers.rs) prepares highlights before [technical construction](../crates/foveonic/src/render/recipes/merrill/technical.rs) appends reduced Row Guard and Multiscale. The production path ran first in the probe. This demonstrates the existing ordering in the builder. No public host behaviour was inferred from invalid settings. For the next implementation, reproduce this with a maintained test and prepare Color Field only after earlier requested outputs have returned. Keep the failure for a request that actually consumes the invalid control.

**Cost.** Rotated the four implementations for 28 rounds per case on M1 Pro. The table shows the lower median in milliseconds for Color Field CPU preparation at divisor 4. It excludes graph traversal, the cost of preparing Repair, GPU work and display. Treat this as a local screen while other checks ran.

| Photo | Current | Direct | Forward | Reuse |
| --- | ---: | ---: | ---: | ---: |
| Yellow flowers | 3.550 | 1.938 | 2.208 | 1.867 |
| DP3 LOW | 1.863 | 1.012 | 1.155 | 0.990 |

**Agreed direction.** Supply known grid facts directly. No dependency in these examples requires a new CPU pass. Have Merrill interpret native records once, then let Color Field project and deduplicate once. Reuse a family-owned view where the records already exist. Keep Repair’s private GPU padding out of that view. The extra saving from reusing records alone was 0.022–0.080 ms across the ten reduced cases and 0.143–0.286 ms at native resolution. Avoid coupling consumers to Repair or scanning graph producers to recover known settings.

Keep validation and early exits when moving metadata reads. The trial still used the existing raw-white reader and deferred saturation-map interpretation. Preserve lazy decoding of `SatMap*` onto the requested grid. Revisit forward preparation when a value depends on an earlier computation whose result the recipe cannot know.

### Merrill inspection order

**Tick on `bfd16d92`.** An inspection should skip preparation of corrections beyond the requested outputs. Preparing a later correction can reject an unrelated setting. It can also affect what the session retains for the next request. Test both the inspection and the transition out of it.

The order changes with scale. Native Row Guard and Multiscale precede Calibration and Repair. A reduced render applies Calibration and Repair first, pools the sensor data, then runs Row Guard and Multiscale on that grid. Both paths reach highlight recovery afterwards. The split between [native layers](../crates/foveonic/src/render/recipes/merrill/native_layers.rs) and [technical construction](../crates/foveonic/src/render/recipes/merrill/technical.rs) let preparation get ahead of that order.

| Disposable trial | Observation |
| --- | --- |
| Delay recovery in the existing handoff | Fixed the reduced Row Guard and Multiscale cases. The handoff now needed settings, metadata and profiling at the receiving end. |
| Build the layers in recipe order | Fixed the same cases and removed the recovery handoff. Keep native and working geometry distinct, including explicit output sizes. |
| Also delay Row Guard and stop immediately after pooling | Fixed unrelated ISO and highlight validation. Independent review found that returning before a consumer registered Black for retention made the next request run Black again. |
| Register the consumer’s inputs before stopping | Restored Black reuse without a new cache rule. Check for completion before preparing each dependent correction. |

**Regression cases.** With directional banding and multiscale rows and columns enabled, inspect Row Guard and Multiscale at divisors 1 and 4. Check invalid Color Field selectivity 2 and Classic threshold 3. Only validate recovery controls when requested. A mixed request including `highlight.layers` must still fail on its bad control. Requesting `highlight.density` with Multiscale needs the threshold but skips Color Field selectivity. Check standalone `preview.layers` and the same request with highlights, with and without noise filtering.

Remove ISO from the in-memory record. With directional banding enabled, native Calibration and Repair still need Row Guard and must fail. At quarter scale they precede Row Guard and should succeed. Row Guard and its downstream Multiscale still require ISO at both scales.

**Retention.** After pooling, the next stage matters. Row Guard registers Black as sensor data. Color Field does too when it follows pooling directly. With Multiscale alone before Color Field, production can stop before registering Black. Keep that decision with the consumer. An unconditional retention change or a second prediction of which controls are enabled would obscure this distinction.

**Noise dependency.** Independent review also identified a shared [noise preparation](../crates/foveonic/src/render/recipes/merrill/layer_noise.rs) step. With Repair off, removing `ColorNoiseModel` in memory broke even Shield Noise on the unchanged branch. The shield calculation uses the color basis. Multiscale needs the neutral direction from that basis and the noise matrix. Row Guard reads the same matrix separately. The refined trial passed the neutral triplet forward and read the matrix when preparing the filter. Shield Noise then succeeded at both scales, as did quarter-scale Calibration and Preview. Native Calibration, Row Guard and Multiscale still failed where the matrix was required.

**Metal screen.** Compared release builds on M1 Pro with `sunlit-red-flower.x3f`, Sunlight and Standard. The refined trial matched all 28 graph records for seven single and mixed inspection requests across two scales and both recovery modes. These records included wiring, output geometry, retained outputs and byte accounting. All 40 image readbacks matched byte for byte, and all 28 session execution traces matched across color and monochrome, scale changes, mixed requests and warm repeats. Preparation profiles now distinguish Shield Noise from Multiscale.

All 20 transitions from preview to highlights or the final image matched in pixels and executed operations. Tested Row Guard and Multiscale separately, together and both disabled, with Classic, Color Field and recovery off where applicable. The standalone preview graph omitted Row Guard, Multiscale and both recovery operations. Two preview → mixed preview and highlights → preview sequences also matched, including no execution on the last request.

At quarter scale with Color Field selected, building a Row Guard or Multiscale inspection fell from about 1.67 ms to 0.012–0.013 ms. Requesting recovery itself measured 3.55 ms on the unchanged branch and 3.56 ms in the trial. These are medians of six alternating release rounds of 15 warm recipe builds each. They measure CPU construction only.

**Implementation.** The [layer builder](../crates/foveonic/src/render/recipes/merrill/native_layers.rs) now owns native and reduced corrections through recovery. [Technical construction](../crates/foveonic/src/render/recipes/merrill/technical.rs) supplies both geometries and takes the resulting layers into reconstruction. The two builders no longer exchange prepared filters or recovery operations. Keep the current [retention policy](#static-checkpoint-preferences) through migration.

Four regression tests reproduced the early reads before the change. The invalid-control test calls the layer builder through the technical recipe. Public entry points still validate settings. The other tests exercise recipe preparation through the engine, including a preview with no consumer requiring Black. The graph test checks the retention declaration. The session comparison checks actual reuse.

**Tock checks.** Repeating the Metal screen against `bfd16d92` matched the 28 graph records, 40 readbacks, 28 execution traces, 20 preview transitions and two mixed sequences. Quarter-scale Row Guard and Multiscale preparation each fell from 1.65 ms to about 0.012 ms. Color Field recovery stayed at 3.50 ms. Independent review prompted a check that Black is absent from the preview retention list with Row Guard, Multiscale and recovery off.

All 62 macOS change-gate jobs passed on snapshot `cb7e2c91`. Formatting, native and browser Clippy, and documentation checks passed. The M1 Pro build comparison against main `9c8c8e90` used six trials per build. Initial selection, single-photo Quality editing, two-photo cache and zoom, eight-photo editing and eight-photo memory pressure were within the harness thresholds for latency and peak memory. Eight-photo warm edits measured 33.3 ms on main and 33.2 ms here. No Windows or Linux run for this slice.

**For owner testing.** With a Merrill original, choose Color Field, directional banding and multiscale rows and columns. At quarter scale switch between Row Guard, Multiscale, highlight recovery and the photograph, then repeat at native resolution. Check registration and the return to the edited photograph.

**Follow-up for camera metadata.** Independent review identified a pre-existing dependency in [calibration preparation](../crates/foveonic/src/nodes/sensor/calibration.rs). Remove `APERTURE` in memory on the same photo. On the unchanged branch Shield Noise fails at divisors 1 and 4. Native Row Guard and Multiscale also fail. They consume gains from a preparation that loads spatial tables. When supplying typed calibration facts, separate the gains from the aperture-dependent tables. Preserve failure for Calibration itself and reduced consumers of calibrated samples.

### Merrill defect records and gains

**Tick on `be789db0`.** The [earlier grid trials](#camera-metadata-and-node-preparation) established that the recipe already knows the working grid. The remaining question is where to keep the records while constructing [Repair](../crates/foveonic/src/nodes/sensor/camera_repair.rs) and [Color Field](../crates/foveonic/src/nodes/sensor/color_field.rs). The following alternatives ran in disposable builds only.

**Ownership.** Merrill reads the camera lists, cutoffs, packed clusters, model, matrix and white levels. Preserve original order, flags, duplicate locations and the main/JPEG split. Repair owns the processing order, masks, batches and GPU detection slots. The recipe borrows only the original prefix of Repair’s immutable table. It supplies Color Field with an optional iterator of native pixel indices alongside the matrix, raw white levels, gains, native size, working grid and controls. No iterator means disabled Repair. An empty iterator means enabled Repair with no records. Color Field projects onto its grid before sorting and deduplicating once. It needs no knowledge of Repair, its flags or its 1,000 reserved entries.

**Preparation cost.** Use `sunlit-red-flower.x3f`, Sunlight, Standard, camera Repair, directional banding, multiscale rows and columns, Color Field and divisor 4. Rotate the four paths for 12 rounds. Each round clears engine preparation, builds `highlight.layers` once, then takes the median of five warm builds. Report the upper median per column in milliseconds and the logical engine preparation bytes after explicitly releasing native preparation. These are CPU recipe builds on M1 Pro, excluding GPU work and display.

| Path | Cold ms | Warm ms | Bytes after release |
| --- | ---: | ---: | ---: |
| Current | 5.344 | 3.487 | 188,212 |
| Read the records again for Color Field | 4.214 | 2.329 | 188,212 |
| Cache a second, tightly sized family table and the gains | 3.772 | 1.846 | 1,339,336 |
| Borrow the existing records and read gains directly | 3.717 | 1.848 | 188,212 |

The separate table stayed resident after the engine dropped native Repair. Borrowing kept the same release behaviour as the baseline. Across six builds, reading separately decoded the camera records seven times. Borrowing decoded them once. One decode covers the main list and any JPEG list. The extra cache could share records across cutoffs, but its warm time was similar. Direct gain reads raised warm Repair-only construction from about 1 to 3 µs. Read the three gains directly.

**Dependencies.** Split white-balance gains from aperture-dependent shading. Supply gains after any learned defect inspection and before Shield Noise. Prepare the full calibration tables when the recipe reaches Calibration. With `APERTURE` removed in memory, Shield Noise at both scales and native Row Guard and Multiscale then succeeded. Calibration, mixed requests including Calibration and the two reduced filters still failed as required. With a matching learned defect profile and missing `WhiteBalanceGains`, only the version that waited until after `sensor.calibrated-defects` could inspect it. Shield Noise still required gains. Removing `DarkShieldTop` blocked that learned defect inspection in both the current and proposed paths. Revisit this dependency when separating Black preparation.

**Validation order.** Independent review suggested combining a duplicate member with a truncated next header. At manual threshold 2, use `[32897, 20, 20, 2, 1, 1, 7]` for `BadClustersF20`. Collecting all groups first reported the truncated header. Handing each selected, decoded group to Repair immediately preserved the original member error. Preserve class filtering, the end sentinel and the existing whole-list word validation. All alternatives matched the exact Repair key with overlapping groups from [the complete repair fixture](../crates/foveonic/tests/data/complete-camera-repair.json).

**Graph checks.** Each alternative matched 216 builds of `highlight.layers` for operation keys, input IDs, output names, view and both retention lists. Use `sunlit-red-flower.x3f`, `yellow-flowers-and-stroller.x3f`, `blue-parking-sign.x3f` and `dp3-merrill-low.x3f` with reconstruction off for LOW. Cross Classic and both Color Field solvers with camera Repair, manual threshold 2 and Repair off at divisors 1, 2, 4, 8, 16 and 64. Another 224 comparisons matched keys or errors across 14 metadata mutations at native and quarter scale. Preserve validation order and lazy `SatMap*` reads. Missing saturation maps still allow Color Field construction and fail when reading clipping flags.

**Metal sessions.** All three alternatives matched the original over 14 requests on the flower, including preview, highlights, final renders, selectivity edits, changes of Repair threshold, disabling and restoring Repair, and switches between divisors 4, 8 and 1. Compared readback hashes, views, operation order, execution and cache availability per output. Checked that Shield Noise preparation now precedes Calibration. The remaining preparation labels matched in order.

On `blue-parking-sign.x3f`, switching native Repair from Camera to Manual 8 changed the pixels and returning to Camera restored them. A separate quarter-scale session released its source before rendering selectivity 0 → 0.8 → 0. Both sequences matched the original readbacks and execution and cache traces. Borrowing and the original each retained 450,532 bytes of engine preparation immediately after release. The separate table path retained 1,601,944 bytes. GPU cache and parameter payload sizes matched. The first reduced render rebuilt preparation in both the original and borrowed paths. Leave retention policy unchanged.

**Implementation after `be789db0`.** [Merrill repair preparation](../crates/foveonic/src/render/recipes/merrill/repair.rs) reads the camera class once and applies separate pixel and cluster offsets. It checks all packed words and passes each selected group straight to Repair with an iterator of decoded members. Repair builds masks and batches. Its `recorded_pixels()` iterator exposes only native indices. Color Field maps them to the working grid before sorting once. [Merrill layer color](../crates/foveonic/src/render/recipes/merrill/layer_color.rs) reads gains, matrix and raw white levels at the first stage that needs them. No new cache or retention rule.

**Tock checks.** Both early inspections failed on the previous build with missing aperture or white balance. Both now succeed and the consumers still report the missing inputs. Independent review prompted moving these checks through engine preparation and extending the existing Color Field session test with Manual 8 → off → Camera, comparing with fresh renders after each edit. All 32 focused tests passed, including the malformed cluster and empty versus disabled Repair.

On M1 Pro the production path matched all 216 graph comparisons, 224 metadata cases and both cluster cases against `be789db0`. The disposable comparison included the full key payloads. All 14 session readbacks, views, executed operations and per-output cache traces matched. Checked the intended move of Calibration preparation after Shield Noise separately. Both three-edit sequences matched, including the source-free renders. Immediately after release both builds held 450,532 bytes of engine preparation, 51,449,868 GPU cache bytes and 1,615,012 bytes of parameter payloads. Cache structure differed by 128 bytes.

On the flower at quarter scale the median warm CPU build of `highlight.layers` fell from 3.491 to 1.850 ms. Warm Repair alone took 1 and 2 µs respectively. The production comparison ran the same 12-round preparation screen separately for each build.

**Application checks.** All 62 macOS change-gate jobs passed on snapshot `6f9829ab`. Formatting, native and browser Clippy and documentation checks passed. The six-trial M1 Pro comparison against main `9c8c8e90` placed initial selection, single-photo Quality editing, two-photo cache and zoom, eight-photo edits and eight-photo memory pressure within noise for latency and peak memory. Eight-photo warm edits measured 33.3 ms on main and 33.2 ms here. The pressure action itself measured 7.3 and 10.5 ms, below the harness’s 20 ms threshold for a change. No Linux or Windows run for this slice.

**Remaining camera work.** Leave Black and saturation maps for their own migrations. At `bd24b9d3`, `foveonic inspect` showed CAMF `Float32` for all eight white balances and all three correction factors on each of 17 Merrill originals. Widening each operand to `f64` before multiplication is exact. In [Color noise](../crates/foveonic/src/nodes/color/noise.rs), rounding the products to the layer path’s `f32` and widening them again before `effective_iso` changed all 136 gain triplets and 103 normalized triplets. Histogram estimates and effective ISO matched. Only luminance weights changed in the GPU parameters, by one `f32` step in 72 cases. On Metal with Standard, Quality and default noise controls, `noise.layers` and `noise.edges` matched throughout. Final RGB differed in exactly those 72 cases at both scales. Peak 16-bit channel differences were 168 at quarter scale and 542 at native size. The native peak repeated in reverse order on `rocks-and-tree-shadows.x3f` with Custom. Repeats at each precision matched. Other backends and visual impact remain untested. The shared gain representation and rounding point remain open.

**For owner testing.** With a Merrill original, select Color Field, switch Repair from Camera to Manual 8, disable it and restore Camera. Change selectivity, then return to the starting settings. Check both Fit and native zoom and compare the restored photograph with a fresh render.

## Node registration trials

**Question.** Can an ordinary node supply its own behavior and register once in [Operation](../crates/foveonic/src/graph/operation.rs)? At `bd24b9d3`, nine types implement `PreparedNode`. Each repeats its name in conversions, ports, support regions, execution, keys, labels, profiling and window handling. The disposable builds moved the common forwarding together. Recipes still choose and connect nodes.

| Trial | What changed | Median CPU time |
| --- | --- | ---: |
| Existing matches | Handwritten arms for each node | 158.5 ns |
| One list | Declarative macros emit the enum and forward calls. The macro also encloses legacy arms that rustfmt can no longer format normally. | 157.5 ns |
| Nested enum | A single arm delegates to the migrated nodes. Wrapping the existing variants required 50 additional edits across 16 files, including tests. | 161.2 ns |
| Marked variants | A derive reads `#[node]` on existing variants and generates conversions and a macro for exhaustive matches. Ordinary callers keep their syntax. Formatting reindents several large matches. | 157.7 ns |
| Marked variants with direct storage | Store the prepared type that implements the trait. Derive keys and retained bytes from the same parameter visits wherever available. | 157.0 ns |

**Proposed direction.** Mark each prepared variant once. Keep the derive mechanical. The node supplies its label, ports, support rules and execution. The enum variant supplies the profiling name. Keep parameter identity and retained ownership beside [NodeParameters](../crates/foveonic/src/recipe.rs). RootDetail and Tone store their parameters directly. Repair and LumaClusters share theirs. All four used the same field visits without individual forwarding methods. The other five retained their current key and accounting rules. CodeGain, PhaseExtraction and Highlight Restoration still report incomplete accounting. Keep that result conservative until each inventory is verified.

**Independent review.** Highlight Restoration wrapped its value in an `Arc` on conversion and borrowed the inner value for execution. No other owner shared that wrapper. Storing the 136-byte preparation directly removed the special conversion, the extra allocation and a trait method from the first trials. Operation stayed at 400 bytes throughout. The matrix still lives separately and its bytes remain uncounted.

**Limits.** A compiler probe reproduced conflicting `From` implementations when two variants take the same type. Highlights and HighlightDensity share one type today, as do SignedPhotographic and LinearSignedResponse. A distinct wrapper compiled. Check a real pair through typed connection, execution and shared accounting before adopting a wrapper. Decide first whether they are distinct nodes. The compiler also caught an unhandled legacy variant and rejected a marked variant with two fields. The latter diagnostic still produced a second missing-macro error.

The nine nodes use a single parameter key per operation. The existing NoiseBase test checks that moving a rectangle changes only the projected output keys. It still uses the old path. Exercise that case before generalizing key generation. Banding still has separate region, view and allocation rules, LumaClusters has an identity rule, and Tone and Highlight Restoration have allocation rules. Keep these visible for their migrations.

**Checks.** On M1 Pro each trial passed 80 focused tests including ignored Metal checks for graph behavior, executor observations, allocation, CodeGain and LumaClusters. Each matched 15 session requests against `bd24b9d3` for readback hashes, views, host stage order, executed operations and per-output cache availability. Use `sunlit-red-flower.x3f`, `dp1.x3f` and `dp2-quattro.x3f` with Sunlight, Standard and default reconstruction normalized by family. At quarter scale change Dehaze from 0 to 20 and back, then request native twice. Eight registered kinds executed in these traces. The focused tests exercised CodeGain.

Timing covers one CodeGain key, kind, label, ports and region query together. Rotate build order over 15 rounds of 500,000 iterations per build. This screens CPU forwarding only. No application timing, full change gate or other platform run for these prototypes.

**Enforcing the boundary.** Use the [crate dependency direction](../docs/architecture/boundaries.md#direction-of-dependencies) as the main safeguard. Processing owns the concrete enum and its generated forwarding. Give each engine algorithm only the declarations it uses. In an isolated build of `bd24b9d3`, [engine](../crates/foveonic-engine/src/lib.rs) compiled alone. Matching the processor’s Tone variant failed to resolve the crate. Adding the reverse dependency failed with a Cargo cycle. Calling `node.operation.kind()` in generic demand propagation failed because the operation type exposes no such method. The [processor](../crates/foveonic/src/graph/regions.rs) supplies the region requirements through a function.

That protection applies only to code behind the boundary. Validation can still read output names, and processing can still branch on concrete types. Keep diagnostic labels out of policy inputs where possible. When moving a policy into engine, try compiling a real node-specific shortcut against the new interface. Allocation and execution still live alongside the concrete operations.

**Next.** Agree on graph registration before the tock. See the [kernel registration trials](#kernel-registration-trials) for CodeGain and RootDetail.

## Execution across the crate boundary

**Question.** How much of a real render can the [graph engine](../crates/foveonic-engine/src/lib.rs) drive without importing a camera type, photographic operation or GPU library? Four disposable builds used the [direct storage trial](#node-registration-trials) for all nine prepared nodes and the existing `foveonic` crate as processing. Compared with `bd24b9d3`. No new processing package or production changes.

| Trial | Engine responsibility | Practical consequence |
| --- | --- | --- |
| Functions | Stop traversal at cached outputs, count readers, take or share an input, filter publication, retire inputs, plan release credit and peak bytes. | The same functions served legacy and prepared operations. The processor still assembled each call from parallel arrays. |
| Engine invocation | Also validate rewrite extents, bind input and request slots, call the algorithm and visit results. | A public visitor handed a custom result implementation a raw slot and buffer. A stand-alone test could supply an unrelated value at slot seven. Discard this interface. |
| Stored plan | Keep missing outputs, extents and targets together. Claim a rewrite input before the algorithm runs. Adapt the processor’s typed results to a second result trait. | Preserved the private output constructor. The extra result trait and wrapper only unpacked products. Independent review identified the raw slot shortcut and this extra adapter. |
| Scoped invocation | Keep the plan and input access. Return typed results to the existing visitor. Use the same publication check for every node. | Removed the second visitor. The source check and execution use the same missing outputs. Resolve the active alias once for release credit, learned estimates and cold estimates. |

**What the compiler protected.** The engine built alone. An independent caller with string values exercised the four combinations of keeping a rewrite input and hitting a sibling in cache. The last reader took the original string. Keeping the input cloned the string. With GPU values this clones a guard. The algorithm still checks ownership before writing. An existing sibling survived publication. Adding a Tone check via `node.operation.kind()` inside the new generic invocation failed to compile. A probe using the processor’s original product definition rejected construction outside its module. These checks cover those shortcuts only. A processor with access to the graph can still branch on concrete types or bypass a helper.

**What remains on the processing side.** The [executor](../crates/foveonic/src/render/execute.rs) still owns the traversal loop, node dispatch, GPU context, profiling and waits. The prototype invokes the real prepared operation via a closure. It uses the existing backend. The [allocation adapter](../crates/foveonic/src/render/allocation.rs) supplies learned data and operation estimates. The [interactive cache](../crates/foveonic/src/interactive.rs) still chooses checkpoints, resolves identities and retains buffers. The engine can plan from hits without knowing how a hit was found.

**Checks.** The original and all four trials passed 84 tests each on Metal. Repeat the 80 checks and 15 session requests from the registration trials. Add Merrill regional detail continuation, row tables after a patch, reduced cached edits and regional Tonal Ranges. Every session matched readback hashes, views, stage order, execution, required and published outputs, hits, logical byte lengths, working scales, copies, dispatch and submission counts and graph and cache bytes at publication and retirement. Eight pilots executed in the sessions. The focused tests exercised CodeGain.

All 15 estimated peaks matched. Across separate runs, learned temporary bytes differed by 32 for SignedDespeckle and by 112 for SparseRepair in the functions trial. For a separate paired check, pass both planners the same resolved graph, missing outputs and snapshot of learned rates. Each of 15 starting plans matched entry for entry, including skipped slots, as did 156 probes between execution steps. These extra probes test the remaining work at each step. Production reservations normally reuse the initial plan. This isolates planner arithmetic and does not independently validate the geometry or learning rule.

**Timing screen.** On M1 Pro, render the flower at quarter scale, increasing Dehaze from 5 through 18. In each process omit the first four requests and take the median of the remaining ten calls to `render_native_photo` without readback. Rotate build order across eight rounds. The first three trials ranged from 2.084 to 2.088 ms against 2.083 ms. The scoped trial measured 2.085 ms against 2.087 ms in a separate comparison. Some rounds ran near 1.2 ms. No clear regression in this one workflow. No application gate, system peak memory comparison or other platform run.

**Proposed next step.** Retain the common traversal and allocation calculations. Keep typed publication in processing. Before moving the whole executor, test the [remaining geometry declarations](../docs/architecture/boundaries.md#nodes) on an inherited image, a reduced grid and a compact Banding region. Trace the output extent, working scale and view from the first cache probe through publication. Today [region selection](../crates/foveonic/src/graph/regions.rs) maps authored views and the executor also derives views from operation types. Establish which facts can be known once. Leave scheduling and checkpoint preferences unchanged. Avoid making the prototype’s long argument lists and separately mutable reader counts the permanent interface.

## Working scale and view mapping

**Question.** Can the [executor](../crates/foveonic/src/render/execute.rs) publish correctly framed images without knowing which operation ran? Four disposable builds at `bd24b9d3` kept [region selection](../crates/foveonic/src/graph/regions.rs), support and storage rules in place. Compare [rendering a rectangle](../docs/specs/view-planning.md#rendering-a-rectangle) across changes in scale, crop and cache state.

| Trial | Result |
| --- | --- |
| Resolve from live inputs | Compute scale, inherited view, baked status and linear white at invocation. Apply the declared view and storage extent separately to each new output. Leave cached siblings alone. All traces matched. |
| Precompute after cache lookup | Seed cached outputs from live values and walk the remaining graph before execution. Same results. A second vector cost 84 bytes per output, 756 to 4,704 bytes per traversal here. No other caller needed it. |
| Fill in missing graph views during region selection | Image and table hashes matched. Quattro kept two additional buffers and skipped seven operations on returning to quarter scale. |
| Resolve from live inputs with registered nodes | Combined the [scoped invocation](#execution-across-the-crate-boundary) with the nine registered nodes. Eight inherited the view. Banding cleared it for compact storage. All traces matched. |

**Cache finding.** The [cache recipe](../crates/foveonic/src/interactive.rs) includes the view declared for an output, mapped to the selected storage. A missing declaration is meaningful. The value can still inherit a view from its inputs. Delivery also uses the declaration to distinguish an explicit crop from the full storage of an already cropped or rotated image.

Independent review traced the difference to the switch from quarter scale to the first native Quattro patch. Replay those two requests and the next pan in one binary, toggling only the assignment of inherited views to graph outputs. Log the previous and current views, compare the rest of each cache recipe and record the selected restart inputs. Both modes reproduced their original traces. Three previously unused outputs changed identity on the view alone, `chroma-despeckle.rgb`, `luma-repair.directional` and `luma-repair.defects`. The cache then selected `chroma-repair.rgb` and `hlp-repair.blue` as restart inputs. Their combined 151,345,152 bytes exactly explain the increase in the largest graph and cache total observed after node retirement in that request.

**Proposed direction.** Keep the declaration on the output and resolve the view of a new value from live inputs in processing. Give the engine the storage layout it needs to allocate. A working scale alone cannot size a buffer. At native scale Quattro PhaseExtraction returned RGB at 2,944 × 1,836 and blue at 5,888 × 3,672. On the rotated Merrill, whole Banding inherited the view while the 2,528 × 1,696 compact output cleared it. Keep mapping beside the node that changes the grid. The trial still handles legacy reductions, cropping and encoding in a processing match. Exercise a scale change and a baked crop as prepared nodes before settling the interface.

**Independent review.** Of 118 multi-input invocations in the sessions, 34 had differing input metadata. Taking just the first input happened to agree in all 118. Preserve the current first available view and combined baked flags until tested with an informative later input. Leave the white default and the decision to set it on linear RGB with the [image description](../crates/foveonic/src/image.rs). The prototype duplicated them.

**Checks.** Repeat the 15 [registration requests](#node-registration-trials). Add 26 requests on `blue-parking-sign.x3f`, `dp2-quattro.x3f` and `dp1.x3f` with the same normalized settings and Merrill Reference row correction. Start at quarter scale. At native scale request bounds `[600,800,1100,1300]`, pan by `[100,20]`, return, request the whole image and then `[0,0,512,414]`. Finish at half and quarter scale. Classic returned whole images. On the first Merrill region also request the row table alone and with the photo.

All five builds passed 85 focused checks on Metal. The Quattro rotation test includes an unpinned original and is supplemental. The three equivalent trials matched all 27 regional session results, eight storage probes, 573 output observations across both sets of sessions, and the corresponding execution, cache, copy and logical memory traces. Baseline and registered nodes also passed 14 checks covering imported images, retained buffers, crop, rotation, export, regions and cache history. All 251 additional output observations matched.

**Timing screen.** Repeat the [eight-round Dehaze screen](#execution-across-the-crate-boundary) on M1 Pro. Median warm calls measured 2.096 ms at baseline, 2.087 ms resolving live, 2.089 ms precomputed and 2.089 ms with registered nodes. Variation exceeded these differences. Omit the trial that changed cache behavior. No production change, full application gate, system memory comparison or other platform run.

## Kernel registration trials

**Question.** Can a node declare its kernels once for [binding generation](../crates/foveonic/bindings.rs) and [runtime compilation](../crates/foveonic/src/gpu/pipelines.rs)? At `bd24b9d3` the [registry](../crates/foveonic/src/gpu/kernels.rs) relies on parallel lists. In a disposable build, moving both CodeGain’s variant and its source before NoiseStitch added the noise helper to its shader. The helper was selected by an enum range. CodeGain still validated with the same three active bindings and 8 × 8 workgroup. Moving ColumnDeltas and its source outside the ColumnHorizontal through ColumnApply range removed the required helper. The WGSL parser then rejected the undefined type `NoiseParams`.

| Trial | What the author changes | Cost |
| --- | --- | --- |
| Named slots | Tag each source with its variant, helpers, specialization and reflection choice. | Still edit the enum and labels separately. Duplicate slots fail during assembly. |
| Grouped macro | Declare entries together by module. Generate the enum, labels, sources and lazy entry lists. | One large macro invocation for everyone to edit. Reflection metadata survives at runtime. Its syntax also made reflection and specialization mutually exclusive. |
| Node files | Put Rust declarations beside CodeGain, RootDetail, Tone and PhaseExtraction. Include each group once in a build-only list. Generate the enum and tables and embed assembled WGSL. | Adds code generation and a shared list of groups. The first version copied source per entry and duplicated helper detection. |
| Shared modules | Assemble once per group. Reuse one helper implementation. Index lazy pipelines relative to the number of ordinary sources. | Numeric indices change when groups move. Keep the source, label, entry and constants together by name. |

**Proposed direction.** Use ordinary Rust declarations beside the shader. Keep one explicit inclusion per group while migrating. The build supplies the same assembled text to reflection and the runtime. GPU pipeline creation stays on the device, including lazy [Color Field](../crates/foveonic/src/gpu/field.rs) compilation. Preserve current order during the move. Avoid adding kernel names or camera policy to the engine. Four node files exercised this approach. Most registrations still live together in the prototype.

**Independent review.** Using FieldPrepare as the dividing line made its position significant. Move FieldRepairs and FieldSolveMap to the front of their respective groups and CodeGain before NoiseStitch. The fourth build retained all mappings and passed the solves. The extra solver branch in the single-dispatch helper chose the same width as its fallback. Batched solver calls still use the solver width. Helper detection for precise arithmetic and clipping still searches WGSL text.

Keep reflection optional per entry. A follow-up build grouped three sharpen entries from the same module and generated a call only for SharpSignal. The ColumnHorizontal probe below exercised that selection with a named helper. Drop the trial’s second way to request calls for a whole module. Duplicate kernel names and a missing reflected RootDetail entry each failed the build probe.

### Typed dispatch coverage

Registration can migrate independently of converting each dispatch. Run the current call generator separately on all 309 ordinary production entries, recording the first failure for each. It emitted Rust for 94. A disposable change to check fixed arrays of tightly packed vectors raised that to 159 with no losses. Of the remaining 150, 77 first failed on non-scalar storage elements. These counts measure generation only. They include non-photographic kernels and do not establish that generated calls compile or dispatch correctly.

For ColumnHorizontal the [noise helper](../crates/foveonic/src/nodes/color/noise_common.wgsl) declares three four-component vectors. The generated checks required `[[f32; 4]; 3]` at byte 96. Compiling them against the [Rust layout](../crates/foveonic/src/nodes/color/noise.rs) exposed the field names `filter` and `filtering`. Aligning the name in an isolated copy passed. A same-size change to unsigned elements failed. Resolve representation differences with each producer. Use a real consumer before extending the generator. No ColumnHorizontal dispatch changed here.

The [implementation](#kernel-registration-implementation) preserves the existing uniform shapes and dispatch choices.

### Kernel trial checks

- Rebuild bindings in empty output directories to exclude stale files. Each trial matched all six generated Rust files, covering seven typed calls and two layout checks. Compare 309 build sources and 311 test sources including the two test-only entries, with their entry points and labels by kernel. Only AdaptiveToneGainSameGrid used the `SAME_GRID_APPLICATION` override at 1.0. Check the 17 field and nine solver entries separately. All matched.
- On M1 Pro each build passed 35 focused checks including compilation of every pipeline, CodeGain, RootDetail, PhaseExtraction, sharpening and adaptive tone. Baseline and the reordered build also passed 14 Color Field tests. The 41 [geometry trial requests](#working-scale-and-view-mapping) matched baseline for photograph and table hashes, views, work, cache, copies and recorded logical memory.
- Rotate the five builds over five rounds of the all-pipeline test in fresh processes. Median wall time including startup and lazy compilation was 508–511 ms. This includes test reflection and may reuse driver caches. The [warm Dehaze screen](#execution-across-the-crate-boundary) measured 2.082–2.091 ms against 2.086 ms. The reordered build measured 2.093 ms against 2.081 ms separately. No clear regression. No packaged startup, full application gate, system memory comparison or other platform run.

## Kernel registration implementation

The first implementation moved CodeGain, RootDetail, Tone and PhaseExtraction into four local registration files. The other entries stayed in the central registry in their previous order. Explicit shared source lists replaced position ranges and searches for function names. The [scoped kernel implementation](#scoped-kernel-implementation) supersedes those registration files and the central list.

**Independent review.** Removing the last typed call for Tone left a usable file in a reused build directory. The generator now replaces all binding groups together. Repeating the removal produced the same output as a clean build and the stale consumer failed to compile. Marking FieldRepairs test-only in a probe originally removed its variant while leaving its pipeline in production. The variant and the lazy entry now use the same condition. Color Field uses default compilation options and rejects overrides during generation. A layout check before a call in the same group used to suppress the call’s import. The generated types now use their full paths.

**Checks.** Compared with `bd24b9d3`, the compiled registry preserved names, order, labels, entry points, assembled WGSL and specialization constants across 309 ordinary kernels, two test-only kernels and 26 lazy entries. The six binding groups matched after normalizing Rust paths. Repeat the reorder probes by moving CodeGain before NoiseStitch and ColumnDeltas to a separate first module with the noise helper. Both the normal and test builds preserved every kernel’s source and entry by name.

On M1 Pro, 51 focused tests passed, including compilation of every pipeline, the two clipping-dependent module checks and 14 Color Field checks. The 41 [session requests](#working-scale-and-view-mapping) reproduced hashes, views, stage order, work, cache, copies and recorded logical memory. Formatting, workspace Clippy, documentation checks and all 62 macOS change-gate jobs passed, including browser, GPU, original-file and native GUI coverage.

The six-trial comparison against `main` at `9c8c8e90` found all latency and peak memory differences within noise for initial selection, a full-quality warm edit, the two-photo cache workflow, eight-photo warm edits and eight-photo memory pressure. The coordinator reused validated baseline samples for the first four. Eight-photo warm edits measured 33.2 ms against 33.3 ms. Eight-photo initial selection measured 1,146.1 ms against 1,126.6 ms and peak memory rose 9.2 MiB in that workflow. No Linux, Windows or full release checks in this slice.

### Declaring a compute pass once

**First trials.** Can an author add a pass to an existing shader by defining the function and calling it from the node? Three isolated builds tried CodeGain, Tone, PhaseExtraction and RootDetail. The node still chooses the buffers and dispatch order. The build still needs one inclusion per shader group.

- Move typed call generation to the group and import each Rust registration file once. This preserved all generated files byte for byte. Adding a WGSL function still required a Rust entry. Five groups with matching entry order mix functions that pass and fail [typed generation](#typed-dispatch-coverage). Keep per-entry selection available for those groups.
- Derive the Rust call from the WGSL function name. This removed the four registration files and generated a call for a new function automatically. Renaming existing functions changes [pipeline diagnostics](../crates/foveonic/src/gpu/pipelines.rs). Taking the label from ordinary prose or falling back to the function name lets a comment edit change the [GPU cost key](../crates/foveonic/src/gpu/ledger.rs).
- Require a WGSL doc comment such as `/// @kernel CodeRoot signed root-space RGB` immediately above the compute declaration. Naga attaches it to the function. The tag supplies the Rust name and stable label. This preserved the existing entry points, labels and generated calls. A missing tag failed generation. Unrelated prose and extra spaces before the label left the key unchanged after trimming. This adds a metadata convention and the prototype parsed the assembled source again.

**Limits.** Of 121 ordinary assembled sources, 109 have one registration group in shader order with no test filters or specialization. For 38 of those groups (67 kernels) the current generator emitted every call. This measures generation only. Independent review identified [PoolSignal](../crates/foveonic/src/nodes/sensor/pool.rs) as a useful distinction. Its named helper worked with tag discovery, but it dispatches over the logical extent, which can differ from the output extent. Keep explicit Rust selection for cases like Adaptive Tone’s two configurations of one function and Raw Color Chroma’s inclusion of a separately registered UV conversion function.

**Checks.** On M1 Pro the function-name trial passed 34 focused checks and matched the 41 session requests for hashes, geometry, work, cache, copies and recorded memory. Across eight alternating runs the all-pipeline test took a median 502 ms against 500.5 ms. In the tagged trial a fourth entry copied RootDetail’s horizontal pass and ran in its place. The only edits for the added pass were the WGSL declaration and the Rust call site. All six pipeline and RootDetail checks passed. The displaced call produced dead-code warnings. This checked a new callable kernel in a three-dispatch sequence. No full gate or application timing for the prototypes. The [next trials](#module-scoped-kernel-names) remove the tag convention.

### Module-scoped kernel names

**Second trials.** Declare how to assemble each module once beside its owner. Use its qualified path and each WGSL compute function’s local name for identity. Naga enumerates the assembled entry points. No per-entry list, globally unique function name or WGSL tag. For example, the build distinguishes `color::code_gain::main` from `finish::tone::main`. Both typed callers can write `shader::Main`. The node still supplies the actual bindings, grid when needed and order of dispatches. Keep typed calls, layout checks and manual calls separate from discovering the entries. These trials generated the seven current typed calls and two layout checks. They do not establish typed coverage for the other kernels.

**Membership.** An explicit list and a recursive scan emitted identical Rust and 125 assembled shaders. Scanning saved 42 module inclusions but still needed 83 declarations for composition or policy. A new standalone shader registered automatically. A spare helper with no entry failed the build, and including a file elsewhere could remove it from automatic discovery. Prefer explicit membership. The scratch list was central. Move declarations out with their owners. Keep explicit helper order, lazy Color Field compilation and test-only membership. Give the two view storage formats distinct logical paths and retain the existing check that the half-float substitution actually changed the source.

Separating shared UV conversion code from its compute function prevented Raw Color Chroma from registering UV conversion again. Separating the serial Dehaze test and the typed sharpening pass from their neighbours let each group use one policy. Color Editor and Adaptive Tone each assemble entries from several files. Distinguish private module parts from shared helpers. Injecting a compute function into a shared UV helper produced two registrations. Parsing helpers alone failed on symbols supplied by their consumers, including calibration. A literal `@compute` lint caught the injection but can misread comments and spacing. Decide how to check this convention at tock.

**Adaptive Tone.** The [gain implementation](../crates/foveonic/src/nodes/finish/adaptive_apply.wgsl) needs different sampling at regional boundaries. Compare the existing override with two entry functions passing a Boolean through the helpers, one function reading the uniform already supplied, and two modules calling one shared implementation with different WGSL constants. The uniform also merged the two [cost keys](../crates/foveonic/src/gpu/ledger.rs). The two modules each contain a constant and a `main` calling the shared logic. They keep separate measurements and remove the registry’s only override.

| Gain pass on M1 Pro, median GPU ms | Existing override | Two functions | Uniform | Two modules |
| --- | ---: | ---: | ---: | ---: |
| Speed, whole | 1.132 | 1.204 | 1.213 | 1.129 |
| Quality, whole | 1.188 | 1.264 | 1.264 | 1.189 |
| Quality, region | 0.086 | 0.085 | 0.106 | 0.086 |

Whole-edit timings varied enough to warrant isolating the gain dispatch. Interleave the four compiled forms over the same input and gain allocation on the native hazy coast photograph at two exposures. Rotate and reverse the order across 32 rounds per application, discard four warm-up rounds and take the median of the per-application medians across four runs. The first run overlapped other tests. The other three produced the same trend. The two-module form matched the original RGB bytes on all six captures. The other two forms matched Quality and region. Their maximum Speed difference was 3.1 × 10⁻⁸ in the stored RGB values. All three reproduced work, memory observations and GPU stage order after mapping names.

**Independent review and checks.** The two-module trial registered 309 ordinary, two test-only and 26 lazy kernels. Twenty-one functions are named `main`. Adding `alternate` to two typed shaders generated a call in each scope. Duplicating `main` inside one shader failed during parsing. A follow-up generator probe replaced exposed positional variants with path-derived names. All 337 names survived insertion of an earlier entry. Keep positions private, make compilation diagnostics use qualified identities and import the module once at call sites.

A GPU assertion still expected “column conditioning”. Negative assertions against old labels could pass without checking the intended work. Review also found [Color Field](../crates/foveonic/src/nodes/sensor/color_field.rs) using old labels to distinguish brightness and color solves. Switching comparisons to generated kernel identities recovered all seven stages for each domain in a traced solve. Audit remaining label consumers, including negative and prefix checks. Host operation names are independent. The last prototype touched 126 existing Rust files and left 88 unused imports. Most edits were mechanical changes to manual callers. Avoid rewriting them twice during migration.

On M1 Pro the two-module build passed 35 focused tests, 46 additional checks, nine targeted profile and rendering checks with some overlap, and the cold region, pan and whole continuation suite. The 41 session requests matched the earlier hashes and traces exactly. In six alternating runs against the reviewed build, median warm edits measured 50.0 vs 53.6 ms for Speed, 48.7 vs 48.8 ms for Quality and 11.1 vs 12.5 ms for the region. Treat these as a regression screen given the variation. The all-pipeline test measured 499 vs 519 ms. Standalone generation grew from about 19 to 78 ms. No full gate, packaged startup, system memory comparison or other platforms for this tick. Agree on the synthesis before production changes.

### Scoped kernel implementation

The [build](../crates/foveonic/bindings.rs) discovers every compute function in the modules assembled by [each domain](../crates/foveonic/src/gpu/registry.rs). A node imports the module, supplies buffers and controls dispatch order. The build emits typed calls for seven entries and checks layouts for two more. The other entries keep manual calls. See the [authoring examples](../crates/foveonic/src/nodes/AGENTS.md). Cost keys and profile labels now use qualified names. A rename changes the key. The pipeline index stays internal.

**Changes to carry forward.** Reserve shared helpers for code without compute functions. Give private files with entries one owner. Split modules by compilation or binding policy, as for the serial Dehaze test and typed sharpening signal. Use separate modules for different measurements of shared GPU logic, as in the two Adaptive Tone gain passes. Clippy caught a domain and module with the same name twice. Name the operation within the domain, as in `color::matrix` and `dng::encode`. Use the compiled shader in tests that need the assembled source. The DNG test previously repeated the helper list.

**Generator checks.** A disposable build resolved all 309 ordinary and 26 lazy names with and without the two test entries. Insert `alternate` before `main` in both CodeGain and Tone. Both typed calls appeared and the existing generated handles still resolved to their own qualified names. Duplicating `main` within Tone failed with `finish::tone` in the error. Removing both additions in the same output directory restored byte-identical generated Rust. Removing the view format substitution failed the build.

**Independent review.** All 337 mappings were checked. Comparing the assembled shaders after removing comments and whitespace gave 314 identical sources. The other 23 entries belonged to the four planned splits. The 45 original function bodies in those files matched after accounting for the new gain wrapper. A validation failure in Tone originally reported only `main`. A bad return value now reports `finish::tone::main`. Preserve unprofiled numerical checks on all nine Color Field scenes. Timestamps separate dispatches into individual passes, so trace an additional solve on scene 8 when the device supports it.

We dropped the literal check for `@compute` in helpers because it rejected a comment and missed `@ compute`. Injecting a spaced compute entry into the UV helper produced two unused generated handles. Both failed Rust’s existing dead-code check with warnings denied. A comment left generated Rust unchanged. This catches unintended registrations when at least one generated handle goes unused. Review shared files when both consumers use the entry.

**Behavior.** The focused Metal runs passed 36, 46 and 11 checks with some overlap. Three checks passed again after the review fixes. The M1 Pro replay reproduced the 41 session requests across all three camera families, including hashes, geometry, execution order, cache reuse, copies and logical memory. All six Adaptive Tone captures matched RGB bytes, work and stage order after mapping the names. The [solver check](../crates/foveonic/src/nodes/sensor/color_field_test.rs) exercises all seven gradient stages and seven color stages. The monochrome inspection exclusion now checks the actual [residual detail dispatch](../crates/foveonic/src/nodes/color/residual_finish.rs).

**Isolated timings.** On M1 Pro, alternate 0 and −0.2 EV on `merrill-hazy-coast.x3f` with the Natural response. Measure the whole image at Speed and Quality, then Quality in the region `[401, 503, 1581, 1373]`. Discard four warm-ups per sequence and take the median of eight edits. Each row summarizes six alternating rounds in milliseconds, from the preceding registry to the scoped implementation. Reverse the initial build order for the repeat. These tests use GPU timestamps.

| Run | Speed | Quality | Region | Speed gain pass | Quality gain pass | Region gain pass |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 50.80 → 55.38 | 50.66 → 51.59 | 11.17 → 10.90 | 1.94 → 2.04 | 1.87 → 1.81 | 0.11 → 0.12 |
| Repeat | 38.10 → 37.76 | 38.22 → 37.46 | 7.60 → 7.66 | 1.29 → 1.25 | 1.33 → 1.31 | 0.10 → 0.10 |

The 4.6 ms Speed increase in the first run did not repeat. All-pipeline test medians were 513 → 503 ms and 509 → 494 ms. Treat these as regression checks given the variation between runs.

**Handoff.** Tested the uncommitted sources on `bd24b9d3` using local snapshot `ed266515`. Formatting, workspace Clippy, documentation checks and all 62 jobs in `coordinate.py run --job change-gate@broken-screen-macbook-pro` passed, including browser, GPU, original photographs and native GUI scenarios. No Linux, Windows or full release run in this slice.

The [comparison](../docs/testing-coverage.md#compare-two-builds) used `coordinate.py compare --base main --memory --trials 6` against `9c8c8e90` on the same Mac. All latency and peak memory results fell within noise. The coordinator reused validated baseline samples except for the two-photo cache workflow.

| Workflow | Observed action | Main → scoped, ms | Peak memory change, MiB |
| --- | --- | ---: | ---: |
| `latency-initial-1` | Initial selection | 270.6 → 266.0 | −14.1 |
| `latency-warm-edit-quality-1` | Warm edit | 16.7 → 16.6 | −6.7 |
| `latency-cache-workflow-2` | Initial selection | 335.5 → 343.8 | −4.4 |
| `latency-warm-edit-8` | Warm edit | 33.3 → 33.2 | +6.2 |
| `latency-memory-pressure-8` | Warm edit under pressure | 75.0 → 75.0 | −26.5 |

**Owner check.** Open the hazy coast photo, adjust exposure at fit and native zoom, pan across an edge and return to fit. Check for seams, an unexpected change in tone or an extra pause. A GPU profile should identify the gain pass by module and function.

### Kernel migration checklist

See the [scoped-name trials](#module-scoped-kernel-names) and [integrated checks](#scoped-kernel-implementation). Keep recurring checks below for every batch.

#### Shared work before parallel migration

- [x] **Build and GPU owners.** Derive entries from each explicitly assembled module. Keep indices private. Check two modules with the same local name, a duplicate within one module, an earlier insertion, a removed entry in a reused build directory and a compilation error identifying the module. Compare kernel mappings across ordinary, test and lazy builds.
- [x] **Shader owners.** Separate shared UV conversion from its dispatch, isolate the serial Dehaze test and split the typed sharpening pass from manual calls. Exercise the shared-helper injection case. Keep Color Editor’s private parts together. Check both view formats and the half-float substitution guard.
- [x] **Adaptive Tone.** Keep one gain implementation and two module-local constants. Check separate cost keys, whole Speed and Quality edits, regional edge sampling, pan and continuation. Compare pixels and gain timings with the original specialization.
- [x] **Profiling and tests.** Migrate [Color Field’s solver labels](../crates/foveonic/src/nodes/sensor/color_field.rs) and verify all seven stages for each solve domain. Audit [submission checks](../crates/foveonic/src/render/interactive_test.rs), [inspection](../crates/foveonic/src/render/render_test.rs), [monochrome](../crates/foveonic/src/render/monochrome_test.rs), [fit reuse](../crates/foveonic/src/render/recipes/finishing_test.rs) and [Adaptive Tone](../crates/foveonic/src/nodes/finish/adaptive_tone_test.rs). Resolve the stale `residual detail mixing` expectation against the work the test intends to exclude.
- [x] **Integration owner.** Coordinate shared callers and macros, remove stale imports and obsolete lists, and update the [node authoring examples](../crates/foveonic/src/nodes/AGENTS.md) with an ordinary and a multi-pass node. Run the [handoff checks](./refactor.md#evidence-for-each-handoff).

#### For each migration batch

1. Identify the module owner, shared helpers, private parts, specializations and dispatch sites. Rename or reorganize them together. Keep the module name distinct from the domain. Import the module once and remove superseded declarations.
2. For multi-input nodes check every required grid, including transposed inputs with equal byte lengths. Use `ctx.read(port).extent()` for the actual input dimensions. Check the generated call against the host uniform layout, binding access and actual dispatch grid. For a grid change, count invocations in cells. [CodeCrop](#codecrop-and-dispatch-grids) uses the rotated output. A pool with padding uses the logical cells because each edge invocation fills several pixels. Record a specific blocker for a remaining manual call. [PoolSignal](../crates/foveonic/src/nodes/sensor/pool.rs) illustrates why a generated signature alone is insufficient.
3. Check empty workloads and active workloads with an empty auxiliary table separately. Verify that an active repair changes a sample and preserves any held input. For dirty storage tests, assert actual reuse. Use `upload_scratch` for mutable CPU uploads and `scratch_from` for a graph input changed privately. Check copies for each retained input separately. For an empty workload check forwarded storage, reserved bytes and dispatch count with and without each companion output. Keep scalar shader fields named in the checked record and use the matching array for a bare vector uniform.
4. Trace old GPU labels through diagnostics, timing, exact matches, prefixes and exclusions. Use generated identities where possible. Pair an absence check with a case that actually runs the pass. Preserve unrelated host stage and graph names.
5. Record the nodes covered, checks run and remaining exceptions with the batch’s [memory checks](../docs/architecture/node-memory.md#before-marking-a-node-migrated) and [render evidence](./refactor.md#evidence-for-each-handoff). Add newly observed recurring fixes here so the next batch applies them too.

## Allocation coverage

The [per-node measurements](./archived/one-memory-ledger.md#learned-per-node-estimates-2026-12-10) cover cache movement, supersession and switching on a Mac and a 6 GB GPU. The [mixed-camera replay](./archived/one-memory-ledger.md#recheck-after-reducing-quattro-working-memory-2026-12-12) exercised driver retries on sensor uploads and phase extraction. Neither identifies the six render-worker tests that [failed in sequence](./one-shutdown-owner.md#open-issues) on the Linux shutdown draft. Recover the test list and order if possible. Check the sequence on the base build before attributing failures to memory or the node contract.

[Tone](../crates/foveonic/src/nodes/finish/tone.rs) requests an RGB output, a shared curve and one uniform. The initial estimate reserves all three. At 409 × 613 and 818 × 1226 the measured temporary peak above returned storage was 262,144 bytes on a fresh upload and 32 on the edit. The node returns its image, and the shared upload cache can reuse the curve while its CPU owner lives. Keep the [eight-photo edit](./refactor.md#node-ports-and-grid-inheritance) in the comparison.

## Survey (2026-12-04, code read, nothing run)

All 115 operation variants and every engine site that singles out a variant were read.

- **At the time of the survey.** Facts were spread across about a dozen methods in `graph/operation.rs`, `graph/reach.rs`, `render/allocation.rs` and the execution match in `render/execute.rs` (about 1,670 lines of arms in a 3,181-line file, 109 arms for 115 variants). Kernels are registered in one ordered list of about 338 entries in `gpu/kernels.rs`, with shared shader code attached by position. ColorField compiles its own in `gpu/field.rs`.
- **Fit.** About 18 variants fit the contract as they are and about 15 more need small changes. The rest differ in the ways below.
- **Modes.** 33 variants switch behaviour on a parameter. 19 split:
  - 9 into chained stages: Monochrome's 7, DirectionalBanding's Tiles, Window, Measure and Correct, OrderedBlueRepair, ChromaRepair, BlueDespeckle's DarkPairs and General, PackedLab, Fppd, calibrated PhaseExtraction, and Encode's resize and encode (open, see the specification). OrderedBlueRepair and Fppd have since split into one operation per stage or plane, so that memory is learned per signature ([one memory ledger](./archived/one-memory-ledger.md#one-signature-per-node-kind-2026-12-10)).
  - 10 into methods of one output: Column, Despeckle, HighlightRestoration by camera and working scale, Multiscale and RowGuard on the native or working grid, NoiseBase, TwoScaleNoise, RawColorBlend and DehazeEstimate.
  - PerceptualGrade's mask becomes its own inspection node.
  - About 12 stay parameters, including RangeReconstruct, Color, Banding, TonalRanges, BlueGuidedReconstruct and Saturation. FixedPointColor, Texture and ColumnGain change only a port type, a layout size or optional inputs and stay single nodes (owner, 2026-12-04).
  - BlueDespeckle's NeighborRange is never a graph node and becomes a helper inside ChannelNoise.
- **Merges.** ToneMask with AdaptiveToneGuide, and PoolSignal with ReduceLayers. ChromaSmooth and CodeChromaSmooth split by algorithm, tapered or recursive, instead of by port type. Other shared bodies stay separate with a shared helper. Four composites (ChannelNoise, TwoScaleNoise, BlueGuidedReconstruct, RawColorBlend) call other nodes' functions and keep doing so through helpers.
- **Outputs.** 22 variants have side outputs, 14 can skip their main output and about 8 have outputs at a different extent from the main one. 16 pass an input through at identity. About 6 rewrite an input in place, including LumaClusters, ChromaClusters, ChromaRepair, Repair, PackedLab and ResidualRgb. The reports disagree on RgbDespeckle.
- **Context.** About 20 arms need more than inputs and parameters: metadata, the preparation store, cancellation, the submission ledger, other nodes' values. About 17 arms are inline in execution, 11 with no node module at all. Node modules make their own profiling traces in 88 files.
- **Outside the nodes.** About 20 sites single out variants: graph validation, working scale and view facts before execution, the interactive cache pivot, edit checkpoint priority, region rewrites (`take_input_windows`, `on_rectangle`), artifact copies.
- **Steps.** About 17 steps have more than one method. Pipelines pick methods five ways today: camera family, monochrome, user method settings, ISO or camera model, and working scale. Methods of one step do not always share an output name or a position: sharpening produces `sharpen.rgb` or `linear.sharpen`, and saturation `saturation.rgb` or `perceptual.rgb`.

## Waits inside nodes

- **ColorField** runs only in Color Field highlight mode. The default is Classic. It reads back several times per render. The counts size its solver buffers, skip work when nothing is clipped, and stop its convergence loops. A GPU-driven version would need about 1 GB of worst-case buffers on a full Merrill photo and tens of thousands of encoded dispatches, and would report errors only after later nodes were queued. It becomes the first several-tick node instead. Today it also yields to display motion before each batch (`before_gpu_step`), compiles its pipelines lazily on first use, and one long submission risks the Windows GPU timeout. Its tests compare against CPU equations within a tolerance, so proving the conversion byte-identical needs an old-versus-new comparison on the highlight corpus.
- **BlueDespeckle** reads back a status only in its Reject mode, which only tests use. Production uses Preserve. Moving Reject into the tests removes the wait.
- **ResidualRgb** waits for reconstruction to retire so macOS releases its scratch memory. It lowered peaks from 2,175 to 2,001 MiB on the sd Quattro and from 2,159 to 1,892 MiB on the DP3 for about 16 ms. The memory ledger takes this over.
- Encode's readback is the export's consumer.

## Identity

The original survey found 26 pipeline sites that left nodes out when controls were neutral, with several nodes checking again during execution. The specifications require that neutral operations skip their work and preserve samples. Leaving a node out also chooses routes (the fused or split response on Classic and Quattro, the DNG bake, Merrill's tile reconstruction bypass), prunes masks, guides and whole-photo branches, moves the interactive cache's restart point, and changes reach, estimates and progress counts. This is why identity is a graph pass after building, not a skip during execution. The [Merrill pilot](#merrill-identity-pilot) redirects readers before `interactive::Cache::resolve` assigns versions.

- **Structure encoded as values.** Section bypass and the tone method are written as neutral values in `processing_settings` and `active_tone_settings`. Pipelines gate on the enable flags and method directly instead.
- **Dead inputs.** At zero luminance cleanup, Ratio and Pattern are dropped as Texture inputs. That is an unread input, not a pass-through, and pruning covers it once Texture declares the inputs optional.
- **Missing declarations.** Dehaze, PerceptualGrade, AdvancedColor, LinearBrightness, LinearLocalContrast, LinearUniversalSharpen, PhotographicTone, Saturation, LinearWhiteBalance and ColorDq have no identity check. Several sensor nodes pass through internally with no pipeline check: directional banding, cell gain, spatial color gain, calibrated defects, red detail and pool.
- **Disagreements.** The [pilot](#merrill-identity-pilot) removes neutral MonoSharpen and any unused signal. Texture's node-level identity is broader than the pipeline's. The Color Editor node runs at identity when only Advanced Color is active. `linear_edits.rs:1083` and `finishing.rs:38` look like leftovers.
- **Inspection lists** hold a third copy of these checks.

## Defects found

- **Quattro blue memory was planned at a quarter of its size.** Fixed. PhaseExtraction's `sensor.blue` and `extraction.blue`, the blue side outputs of HlpCalibration and SparseRepair, and about ten blue-chain nodes after them were planned at the main output's extent, so the scheduler could admit concurrent Quattro jobs on that underestimate. Each [output port](../crates/foveonic/src/graph/ports.rs) now declares its geometry. Region resolution, memory planning and execution share the same grid calculation. On the synthetic 5888×3672 Quattro, `sensor.blue`, `extraction.blue` and `phase-gain.blue` were each planned at 21,620,736 bytes and rendered at 86,482,944 (`blue_plane_outputs_are_planned_at_their_rendered_size`).
- **Declared extents disagreed with real ones.** Regional demand was safe only because each sits behind a whole-image node or is requested whole. The same declaration fixed PhaseExtraction, HlpCalibration (`hlp.blue` and `hlp.scratch`), SparseRepair, DirectionalBanding and the NoiseBase, Column, Ratio, Pattern and Texture side outputs. ByteMaskDouble, whose output reported its input's extent but held twice its width and height, is gone: residual detail doubles the mask where it reads it ([defect sets](./archived/defect-sets.md)). The [engine](../crates/foveonic-engine/src/lib.rs) now inherits the first connected input’s grid, even for a skipped input or a packed mask. Every port groups its name, type and geometry together.
- **Cache keys.** Several keys leave out the colour space. TransferLinearGain's key is empty. Some parameter keys hold a build-time extent that execution overwrites.
- **Retained accounting.** 64 variants report nothing to `Operation::account`. Most of their prepared data is counted through the preparation store, so the undercount is small. The completeness flag has been discarded since `96c326b`.

Each defect gets a behavioural test before it is fixed.

## Documents to check against the accepted contract

- [Render scheduling](../docs/specs/render-scheduling.md): a job without an estimate running alone, traversal running the next uncached node, supersession seen only at the next node, and the per-tick wait being the only wait, for several-tick nodes and the ledger.
- [Processing graphs](../docs/specs/processing-graphs.md#resumable-execution): a node's own state between its ticks.
- [GPU memory limits](./archived/gpu-memory-limits.md): its GPU limit step and "better per-operation estimates" move to the memory ledger.
- The neutral-value wording in [pipeline handover](../docs/specs/pipeline-handover.md), [detail and noise](../docs/specs/detail-and-noise.md), [color editor](../docs/specs/color-editor.md) and [tonal ranges](../docs/specs/tonal-ranges.md).

## Open questions

Each is settled with the owner before the step that needs it.

- [ ] How chained instances of one node get distinct output names. Today a parameter supplies them.
- [ ] Whether inspection stage lists come from the graph after the identity pass or list every enabled step. The first changes the GUI stage list and the Difference chain at neutral values.
- [ ] How learning works for memory that depends on image data rather than output size, such as ColorField's solver buffers and the tile atlas, and how one observation splits into a per-byte part and a fixed part.
- [ ] How a several-tick node sizes its batches from the time budget.
- [ ] Whether splitting the export's resize and encode is worth its extra intermediate buffer.
- [ ] Whether recipe build cost matters once pipelines build every enabled step.

## Steps

- [x] Owner accepted the specification on 2026-12-04.
- [ ] Resolve the open questions that affect each slice before implementing it.
- [x] Fix the Quattro blue extents first, with a test, since admission underestimates them today.
- [x] Attribute each node's allocations to its owner and retag outputs on return. The [learned estimates](./archived/one-memory-ledger.md#learned-per-node-estimates-2026-12-10) include cache, rapid supersession and cached-switch measurements on a 6 GB card.
- [ ] Verify allocation coverage and check whether those runs exercise the original failing render-worker workload. Compare learned and actual peaks for that workload if the evidence is missing.
- [x] Compare port designs and independently review a combined scratch build with Tone, SharpSignal and Highlight Restoration.
- [x] Pilot the contract in production. Check both request orders and the eight-photo workload before migrating another domain.
- [x] Compare declarations for [unavoidable writes](#d25-trials) with the imperative calculation.
- [x] Verify [selective publication](#d25-publication) on the integrated build and make it available for owner testing.
- [x] Compare [RootDetail read declarations](#rootdetail-trials), including either output cached.
- [x] Investigate [output roles](#output-roles) with a multi-output operation that supports cropped storage.
- [x] Audit [diagnostic consumers](#diagnostic-needs) and check standalone and combined requests.
- [x] Survey [all nodes and shader declarations](#node-and-kernel-survey) for migration risks.
- [x] Compare changes inside nodes with [simplifying the shader and its callers together](#simplifying-both-sides-of-a-dispatch).
- [x] Compare [typed bindings](#typed-dispatch-trials) on real dispatches and independently review the trials.
- [x] Test [generation from a clean build](#graph-to-shader-trials), typed graph inputs, uniform layout and stage identity.
- [x] Check how the existing PhaseExtraction tests handle a reversed pair of float outputs and try a separate binding swap.
- [x] Implement the [typed dispatch pilot](#typed-dispatch-pilot) and check both shared RawColorBlend layouts.
- [x] Review the pilot with the owner and stress the contract on [more nodes](#broader-node-trials).
- [x] Test a same-type binding swap separately from output publication on RootDetail.
- [x] Cover mismatched grids in the combined migration, including equal pixel counts. Correct the rotated Classic assertion in the preview test.
- [x] Confirm host needs for the row table, histogram and two RawColorBlend intermediates before changing standalone or mixed requests.
- [x] Keep RawColorBlend intermediates private and check mask recovery and inspection through the public result.
- [x] Review the [RawColorBlend implementation](#rawcolorblend-implementation) with the owner.
- [x] Declare the detail halo at its output and check the integrated build against the trials.
- [x] Review the [three-node implementation](#three-node-implementation) with the owner before widening migration.
- [x] Compare [private processing, named observation and dispatch capture](#rawcolorblend-diagnostic-trials) on real nodes.
- [ ] Preserve [mixed output requests](#mixed-output-requests) and compare each result against its standalone request across families.
- [x] Stress-test [rectangular storage](#rectangular-storage-trials) separately.
- [x] Try [Banding with its declared inputs](#banding-regional-trials) before extending the design to the other three cases.
- [x] Test [memory outliers](#memory-outliers-in-regional-renders) with local rewrites, a graph split and existing tile dimensions.
- [x] Compare [learning targets and size overrides](#learning-from-comparable-work) with a real node split and a parameter sweep.
- [x] Compare scheduled table requests under a tight target before and after learning from a native whole render or patch.
- [x] Adopt the regional split and image-based first-run estimate for table-only requests.
- [x] Review the [Banding implementation](#banding-implementation) with the owner.
- [x] Compare typed allocation markers, work sizes and learned peak across whole, regional and inspection runs. Check admission with only Banding left.
- [x] Review the [learning tick](#learning-peak-memory-across-output-choices) and its separate black table finding with the owner.
- [x] Correct black levels and histogram sizing, including first use and both request orders. Verify what the planner credits on release.
- [x] Check [cached input release and admission](#cached-inputs-and-admission) with retained image buffers.
- [x] Compare [peak and returned storage](#predicting-peak-and-returned-storage) with automatic model selection, first-use estimates and reuse credit.
- [x] Compare [exact output layouts](#exact-output-layouts) on the seven typed nodes.
- [x] Require exact layouts for migrated outputs. Allow estimated inputs from older producers during migration.
- [x] Compare [node-owned identity and input rewriting](#identity-resolution-and-rewriting-trials) on single-input and mixed-input nodes, including cached edits.
- [x] Prove [input ownership and last-reader credit](#active-writes) on a real rewrite, including retained and shared storage.
- [x] Derive [parameter keys and retained storage](#nodeparameters-implementation) for the four trial nodes.
- [ ] The identity graph pass, its cache identity forwarding and the structure-not-value gates, with the neutral-controls conformance test.
- [ ] Defer splitting the [ColorField solver](#remaining-operation-migration) across scheduler ticks. If revisited, compare output bytes and trace the waits and submissions.
- [x] Replace BlueDespeckle's test-only Reject mode with [edge behavior checks](#parallel-migration-implementation).
- [ ] Migrate nodes one domain at a time: split the mode variants, make the two merges, declare outputs and fix the extent and key defects as each node moves, and prove each domain byte-identical. Decide what retained accounting the contract keeps. Keep profile `kind` strings stable or update their readers.
- [ ] Close the [kernel migration checklist](#kernel-migration-checklist) across the migrated domains and resolve remaining exceptions.
- [ ] Delete the execution match, the per-variant matches and the central kernel list.
- [ ] Reevaluate peak prediction after migration using verified layouts, ownership and separate delivery charges.
