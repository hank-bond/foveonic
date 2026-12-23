---
summary: "Simplify buffer ownership, reuse and memory estimates under the existing scheduler."
---

# Memory for repeated edits

**Recovery, 2026-12-23.** The [GPU allocation recovery](#gpu-allocation-recovery) passed the simulated limits. Confirm it on physical 4 GiB hardware.

**Handoff, 2026-12-22.** The [production tock](#production-tock) on representative nodes landed in `da45c255`. Extend declarations in [small groups](#scratch-migration) under the existing scheduler. The [TwoScaleNoise tock](#twoscalenoise-tock) covers each requested output combination. The [multiple-output tock](#multiple-output-memory-tock) covers RootDetail, Pattern and Banding. The [uniform migration](#uniform-only-operations) covers the small uploads. The [filter and table migration](#filters-tables-and-resize) covers all the generic estimates seen in the mixed edit replay. The [remaining static declarations](#repair-monochrome-tone-and-reconstruction) bring coverage to 110 of 111 processing variants. [ColorField sizing](#colorfield-sizing-study) remains open. The [sequential execution tick](#sequential-execution-tick) showed why width matters. The [cheaper admission tick](#cheaper-admission-tick) compares ways to avoid repeated graph preparation. The [scheduling comparison](#can-we-simplify-how-many-photos-run-together) covers how many graphs advance and how much GPU work stays queued. Keep the maintained performance suite unchanged this round.

**This cycle** covers declarations, allocation, ownership, retention, invalidation and fit. Keep the existing remaining-graph admission policy. The same memory rules must work for one active graph or several. [Execution scheduling has its own later cycle](#later-cycle-for-execution-scheduling).

**What changed our view.** With eight photos, Universal controls and a target of 896 MiB, the memory inventory took 497 of 503 ms spent checking whether deferred jobs fit. Working photos and reservations repeatedly searched camera metadata. [Counting each property once](#how-much-does-counting-metadata-cost) cut both eight-photo sequences on the M1 Pro by about 35%. On the [native slider](#does-faster-bookkeeping-help-during-a-slider-drag), the final change reached all eight 43–48% sooner. At [Automatic](#can-the-slider-result-survive-different-inputs-and-budgets), the reduction was 21–43% for eight and the difference for one was small. The [two discrete GPUs](#do-the-costs-carry-over-to-discrete-gpus) also benefited at Automatic.

**Profiling can change the outcome.** [Measure the cost of observation](#how-much-work-happens-between-nodes) separately. During [eight-photo drags](#what-does-recording-cost-during-a-drag), GPU profiling reduced updates by 43% compared with Off. The cache already indexes the versions we need to count. Using that index reduced counting time, but its effect on latency varied. Keep this decision separate from the metadata change. [Retries](#can-the-diagnostic-explain-scheduled-work) can repeat recipe preparation after the available inputs have changed.

**Reuse depends on the last successful edit.** One inspection left a 176 MiB sharpened image in place of its equally large input. The next adjustment went from five dispatches to 90 on the RTX 3090. Remembering the completed edit’s identity brought it back to five. In a two-photo zoom, a trim between deliveries could give up a result needed by the other photo. These cases distinguish what the user edited, what the executor needs now and what the scheduler chooses to keep.

### How much of the design has run?

| Question | What ran | Where the evidence stops |
|---|---|---|
| Can nodes state their needs once? | With exact-size reuse and memory learning off, [slots and existing formulas](#how-far-can-we-get-without-memory-learning) covered every required graph operation in 278 of 299 repeat renders. | All 23 opening renders still needed estimates for some operations. |
| Can the executor own live results? | [Publication as a last reader](#when-can-the-scheduler-reuse-an-output) preserved valid progress and withheld failed writes in the stepped API tests. | Immutable GPU uploads have their own reuse path. |
| Can the scheduler release any idle photo data? | The host [reopened sources as needed](#can-a-photo-give-up-its-sensor-input), even after releasing all graph pixels between requests. | The prototype refreshes one source at a time. |
| Can the allocator close the capacity gap? | [Exact matches](#what-does-exact-size-reuse-cost) passed the repeat sizing case. Both discrete GPUs ran the paired storage comparison. | Device headroom, staging and the 4 GB test remain separate. |
| Does retaining more or running wider win? | [Matched sequences](#how-far-can-we-get-without-memory-learning) show where the first change and subsequent adjustments trade places. | A fixed preference can win on total time and lose most individual edits. |

**Comparisons.** Check each migration against the preceding tranche and main. Keep the same requests, renderer settings, and display workload within each pair.

## GPU allocation recovery

[Issue 7](https://github.com/hank-bond/foveonic/issues/7) reported a failed export after editing. Replay a whole native Speed preview, a Quality JPEG export and two further exposure edits with the reported controls on three other Merrill originals. On Linux, a diagnostic Vulkan build refused allocations when the next request plus measured local heap usage reached a chosen ceiling. This differs from changing the app target and from testing the reporter’s physical card.

At 2,410 MiB the old path failed all six exports across a 3090 and a 3050. In one replay removing spares left the same 2,088 MiB of live allocations. The scheduler guarded the whole working photo across cleanup, including stages the export could not reuse. Releasing optional stages and restart inputs left 472 MiB including the delivered preview and sensor data. Clearing old stages alone still failed at 2,200 MiB on the 3050. Skipping new saves alone left the old results in memory. Doing both on the retry let all six exports match the decoded pixels of fresh exports at both limits.

The next bottleneck was a 113 MiB display texture after the graph had finished. The same refusal occurred during editing without export. Retry delivery from the completed image and keep normal retention on the next independent request. See the [recovery requirements](../docs/specs/render-scheduling.md#gpu-out-of-memory).

**Integrated checks.** The working set releases idle stages just before a non-speculative retry runs alone. This covers stages left by peers that finish while the job waits. A refused display texture retries from the delivered pixels, including when only framing changes. Ordinary submission failures keep their existing recovery.

On both Linux GPUs, 19 cases each covered fresh export, preview followed by export, resolution and exposure changes before export, and editing without export. Limits ranged from 2,200 to 4,096 MiB. All 38 completed with 32 allocation refusals across them. Every JPEG matched the decoded pixels of its earlier fresh control. After two further edits the final frames matched the higher-budget controls. The diagnostic readback ran after delivery with the simulated limit lifted. A physical 4 GiB device and the original file from the report remain unverified. Reduced-photo preparation before scheduling and GPU encoding or readback after graph completion are separate possible refusal sites.

**Validation.** Each Linux card passed 44 focused GPU checks. All 63 macOS change-gate jobs passed. A separate Metal run passed 44 scheduler and working-set checks including submission failure recovery. That run excluded the deliberate driver watchdog stall.

**Speculative work.** The first recovery pass allowed background completion after zoom to evict active edit inputs. Refusing either a graph allocation or a display texture reduced the active photo’s checkpoints from 14.6 to 3.3 MiB in the Metal tests. The same priority rule now governs eviction during admission and both retries. Speculative work may retry with fewer new checkpoints but cannot discard existing edit inputs. After this refinement all 46 focused Metal tests passed, including both regressions, along with four Linux GUI worker checks for export, framing and background completion.

**Follow-up.** For physical confirmation, keep a native Speed preview visible while exporting a Quality JPEG and make two more exposure changes. Include a framing change. If a foreground request interrupts a failed export, trace whether the scheduler handles its error as a yield and loses the retry reason. Review identified that ordering in the existing code, but the replays did not reproduce it.

Against main on M1 Pro, six trials per build left single-photo warm edits at 16.7 ms for both Speed and Quality. Eight-photo warm edits under memory pressure measured 41.8 vs 49.7 ms, below the suite’s 20 ms difference threshold. Track this on the next comparison. Peak memory for the three workflows changed by −42, +48 and −16 MiB respectively. The suite classified all three comparisons within noise.

## What to carry forward from the individual trials

The combined tick tests a subset. Items 3 and 4 below describe possible refinements if simpler retention falls short.

1. **Count camera properties once.** Give the ordered list one pass over the pairs it owns. Keep the existing charge for every name and value. This removed repeated searches without adding a cache. The gain shows up in [discrete edits](#how-much-does-counting-metadata-cost) and [drags](#does-faster-bookkeeping-help-during-a-slider-drag). Repeat the matched comparison on a clean implementation, including one photo and both discrete GPUs.
2. **Make successful handoff an executor responsibility.** Test [publication as a last reader](#when-can-the-scheduler-reuse-an-output) on its own. Only fresh, successfully retired results should become reusable. Check the separate path for GPU uploads before claiming that every write obeys this rule.
3. **Remember the last completed edit.** Keep its exact identity separately for the whole image and the region, independently of which pixels stay resident. An [inspection or cancelled attempt](#what-if-the-next-request-ends-the-graph-earlier) can otherwise change what the next edit saves. For current work, follow the requested outputs back to valid retained inputs. To speed up the next edit, find the unchanged inputs of changed operations. Those can include values the executor must produce now. Use the same decision at planning and successful publication. Releasing a buffer can leave the preference intact so a repeat can save its replacement.
4. **Let the scheduler weigh reuse across photos.** The executor offers results. The scheduler can keep or release its own guards. Compare the [next actual uses](#which-idle-result-goes-first), including any photos still waiting for the same edit. The allocator’s count after release tells us what storage became available. A fixed rule to keep or drop every edit input missed useful tradeoffs.
5. **Keep remaining-graph admission.** The [scratch trials](#first-isolated-trials-on-m1-pro-metal) support consumed slots for simple planes. Compare [declared requests](#can-declarations-cover-a-whole-edit) and [actual capacity](#what-does-exact-size-reuse-cost) separately. Cover opening and conditional work before deciding whether to keep memory learning. Real device limits remain open.

## What wins?

For a fixed budget and selection of N photos, including one, minimize the time from each repeated edit to the last requested result. Show individual results as they arrive. Measure initial selection separately. A fast first response during a drag, timely final feedback and batch completion also matter. Use [GPU saturation](../docs/specs/render-scheduling.md#memory-requirements) as the secondary measure. A wider group, more hits, lower peaks or better forecasts alone earn no credit.

Two photos at once with reusable work can beat four recomputed from scratch. The reverse can also happen. Match hardware, files, view, controls, starting conditions and edit sequence, then let each strategy decide what survives between edits. Compare tight, moderate and generous budgets on each host. At the tight end, try one photo at a time with no retained intermediates. At the generous end, look for faster edits without asking users to tune width or retention. A larger peak within budget needs a measured benefit. When outcomes are indistinguishable, prefer the simpler system to extend.

The [old trials](./archived/one-memory-ledger.md#can-we-drop-memory-learning) show why we started over. Counting excess capacity repeatedly across five outputs backed by two allocations raised a forecast by 113 MiB and changed whether a photo had to be rebuilt. The trial that replaced learning with parallel sizing code added 1,021 lines overall. Keep those cases as evidence. Reconsider the need for a central ledger, reservations, checkpoint tiers, a specific allocator, whole-job forecasts and memory learning independently. No previous mechanism has to survive as a package.

## Boundaries to test

Use **engine** for the whole processing system in relation to a host. Within it name the allocator, graph executor (executor for short) and scheduler. Call an allocated memory segment a **buffer**. Call capacity deliberately left unused **headroom**.

Keep the same standard as [node ports](../docs/specs/render-nodes.md#ports-and-outputs). Define a fact once and carry it forward. Let planning and execution use the same declaration. Keep imperative control flow inside the node. If an exception looks necessary, first reproduce it through an ordinary workflow. Check whether the node or the caller can remove the cause. Fix a demonstrated mistake where the choice is made. Use a small check or trace if stronger enforcement costs more than the mistake warrants.

### How work fits in memory

1. The executor resolves valid inputs and exposes the remaining work with its declarations. A change of controls can invalidate an earlier result while a previous consumer still uses it.
2. The allocator answers what fits alongside live allocations. It knows whether existing capacity can serve a request. Charging that capacity again would create a false shortage.
3. The scheduler can drop idle holdings, wait or choose a smaller set of photos. It knows the queue and the time a result might save. The allocator knows what the release actually freed. Recheck if needed. Keep a cheap second round while it is simpler than predicting all consequences.
4. The executor runs the chosen steps. The allocator supplies the requested slots and observes their lifetimes. The executor offers newly produced outputs to the scheduler. Each decides independently how long to hold its own guards. Repeat with the new live set.

Trace the decision from work proposed through pressure, release and actual progress. For a single photo the same flow applies even though there is no other photo to advance.

### Ownership across executions

These describe a logical value. Derive them from holdings instead of synchronizing flags.

| State | Why the value exists | What can change |
| --- | --- | --- |
| Unmaterialized | Only a declaration or a way to recreate the value remains | A request can materialize it |
| In use | Execution, an outstanding dependency or a live consumer needs the contents | The scheduler may independently keep or drop its guard |
| Idle | The scheduler alone retains populated contents for possible reuse | Acquire for a new execution or relinquish the holding |

An unused declaration allocates nothing. After the last consumer releases its guard, the value becomes idle if retained and unmaterialized otherwise. A retained value can cycle between idle and in use. After the last logical guard goes away, submitted work can still constrain physical reuse. The allocator can also keep spare capacity. Neither case preserves a usable graph value. A displayed result or an export can outlive its producer.

Only the owner releases its guard. Cancellation asks execution to unwind. The executor can hold a result for handoff until a submission succeeds. Once the scheduler takes the guard, retention alone gives execution no reason to keep another one. The scheduler has no handle that can revoke another owner's access. Dropping a collection releases its holdings recursively through Rust ownership. A separate global operation to destroy cached values should be unnecessary. Treat an idle result as available to give up, even if it remains valid.

- Invalidate by dropping unwanted holdings unconditionally. Earlier consumers stay safe. Determine which versions remain reusable before deciding which holdings to discard.
- Under pressure, consider idle results. An exclusive guard can indicate an opportunity to reclaim. It is a snapshot. Aliases, other guards and GPU retirement matter to what a release buys. Safety must hold even if that answer changes.
- Decoded input, linear RGB, pre-tone work, the input to a dragged control and a finished image are candidates for the same retention mechanism. They differ in value. Even the decoded source can be reacquired from the original on every request. Include the cost of doing so. The executor should not need to know how the input arrived.

### Declaring and using storage

A scratch declaration describes a typed, named slot with a size and initial contents. A size template callable arbitrarily many times gives no bound. Each slot permits at most one simultaneously live allocation. Use an execution-local token consumed on first materialization as the first trial. Compare a borrow that allows reacquisition after release. Keep prepared declarations reusable across invocations. A tile loop can allocate once and overwrite on each iteration when initialization and ordering allow. Distinct simultaneous planes require distinct slots.

Take every relevant GPU allocation through the node context. A node requests a declared handle when needed. Conditional paths can leave slots unused. Let ordinary scopes release scratch on completion, failure or cancellation. Preserve live temporaries across a genuine continuation. Early drop can reduce peak overlap. A trace showing later allocations after the last useful access would be more actionable than warning on every implicit drop. Defer linting until there is a demonstrated mistake. Scope CPU enforcement to substantial image storage first.

Only successful graph outputs are candidates for publication. The executor checks the requested subset and wires dependencies. A shader may write a plane nobody requested. Scratch, unrequested planes and unfinished writes must not become retained graph results. A successful host step can hand off ordered work before GPU completion. Test a failure reported after submission. Never deliver or reuse failed writes. Preserve earlier valid work on cancellation without introducing a wait per node. A forwarded output can extend an existing lifetime without allocating. An in-place write can require a copy when another branch or a retention guard still needs the original. Retention can cost both space between edits and a lost rewrite opportunity during an edit.

### Demand and supply

Graph peak is the largest simultaneous storage requirement across execution. In a fork, the second branch can still need the source while the first branch's output waits for the join. Count shared storage once. Include preparation and delivery when checking end-to-end fit. Account for display, staging, prior submissions and any other live work on the same pool.

Sum declared slots as a conservative bound on simultaneous **requested** storage for a node. Include actual live inputs separately without charging them twice. The sum can exceed the peak when paths are conditional or temporaries die early. An execution exceeding its complete logical declaration is a contract defect. Never assume a sum alone bounds physical residency.

Use allocation, transfer, release and retirement events for running totals and per-invocation peaks. Avoid polling buffers or adding GPU waits for measurement. Separate logical sizes from charged capacity. The [lifetime replay](./archived/one-memory-ledger.md#what-if-every-temporary-lived-to-the-end-of-its-node) found only 83 of 1,911 runs with more than 1 MiB excess temporary overlap under delayed drops. Three nodes explained most of the excess. That replay knew the taken path. Start with declarations and observations. Keep latency learning. Try remembered peaks only if conservative demand costs real performance. Matching sliders alone may miss different regions, branches, output selections or rewrite eligibility. A remembered peak is an estimate.

Supply comes from the device and the user's target. Observe shared versus separate memory pools. Distinguish a logical demand error, a stale supply estimate, an allocation refusal and device loss. Consider extra headroom after a refusal only with evidence. Distinguish transient pressure from a lasting limit. Keep allocator strategy opaque. The scheduler can choose to wait rather than surrender a useful result. Compare a fit query, a shortfall and checking proposed releases only where decisions require them.

Demonstrate progress for each individually feasible request alongside mandatory holdings. Include a solo run whose conservative sum exceeds available space while early release or an untaken path makes the real run fit. Exceeding an estimate or a soft target is different from a device refusal. If one cannot fit even alone, preserve the other jobs and report the failure. Do not infer device recovery from a simulated budget test.

## Decisions to bring back

1. **Graph demand.** What is knowable before execution versus before a tick? Can last reads, aliasing, conditional paths, in-place copies and intended retention compose without a second implementation of node logic?
2. **Communication.** Who resolves validity, discovers retained inputs, binds exactly the selected hits and invalidates versions? How does the scheduler see upcoming work and acquire guards on publication? Prove failed writes cannot escape. Preserve completed, valid work when a request is cancelled.
3. **Value.** Which valid holdings would we give up to fit a request? Consider recomputation time, bytes actually made available, probability of reuse and shared ancestors across outputs and photos. At a 50 MiB shortfall dropping a 50 MiB result worth 30 ms can beat dropping a 200 MiB result worth 100 ms even though the larger one saves less time per byte. Defer personalized control history.
4. **Failures.** Test supersession, allocation refusal and a job that cannot finish. What survives for retry? When is another attempt justified? Distinguish actual device loss. Keep [existing recovery evidence](./archived/one-memory-ledger.md#recovery-through-delivery) available.
5. **Allocator contract.** Can the allocator answer feasibility using the same storage rules as allocation? What must the scheduler know beyond guard size and exclusivity? Leave global pools, recycling policy, fragmentation and adaptive headroom for evidence of need.

## Vertical tick

- [x] Start isolated from the working renderer. Run two to four competing implementations of disputed decisions on the same workload. Keep the first policies crude. Compare traces as well as pixels.
- [x] Exercise representative real nodes, one cold photo, a repeat edit, an unused scratch slot, early release, a rewrite with and without a holder, a branch and a requested subset of fully valid outputs. Trace who actually owns each live value.
- [x] Exercise staggered peaks, mixed graphs, a queued third photo and the no-progress case. Check fresh source reacquisition, delivered results, cancellation and retry. Record which cases are models, replays or live execution.
- [x] Measure matched repeated edits and check the effects of choosing different outputs to retain. Combine the slot, lookup and scheduling experiments in one build. Review the results and their limitations independently.
- [x] Compare handoff latency and GPU saturation with reduced working photos and real display textures. Include mixed families, switches between controls and constrained multi-edit.
- [x] Compare tone, sharpening and color across 1, 2, 4 and 8 selected photos. Separately hold eight photos fixed and change only the width cap. Check the display allowance against the actual request.
- [x] Extend to continuous drags, native regions, selection switches and a real GUI consumer. Check discrete allocation latency before changing storage strategy. Keep simulated device limits and user targets distinct. Validate actual limits on physical 4 GB hardware in a later cycle.
- [x] Record measured costs, failures, missing coverage and friction. Review the evidence and proposed synthesis independently. Test the assumptions behind release and the cost under Automatic.
- [x] Check profiling overhead against runs with recording off. Compare what each observer changes in the next request and test cheaper ways to count the same retained storage.
- [x] Combine source reacquisition, declarations, publication and allocation choices on mixed edits. Compare total time, individual edits, GPU coverage and the work each policy triggers.
- [x] Run the simpler configuration as a normal application and compare repeated edits with the checkout. Keep the measurement harness out of the application.
- [x] Agree on the simple design, challenge it on Merrill reconstruction and archive the [previous trials](./archived/one-memory-ledger.md).
- [ ] Review the measured production change with the owner before extending the migration. Revisit maintained coverage after that review.

**Future composition check only.** At fixed budget and selection of four, repeat an edit, add masked layers to one photo, try an edit that can reuse that work and one that invalidates it, then remove the layers. Can the same policy adapt both ways? One possibility is a typed ordered list of mask inputs whose length varies by render. Preserve the association with each layer’s adjustments. Each buffer should follow ordinary rules. Keep connections stable during a prepared execution. No mask implementation, special scheduler path or commitment to a port API in this tick.

## Evidence

A trial ends when we can explain which choices improve an observed outcome, what they cost and which questions still need an owner decision.

### First isolated trials on M1 Pro Metal

The following prototypes ran separately on the refactor working tree based on `6beae1da`. The GPU tests exercised real nodes. We have not joined the three experiments into a production path.

**Scratch slots.** Give Column two planes of three-component values and Ratio one float plane. Bind either a consumed slot or a mutable borrow for each invocation. On a deterministic 80 × 72 input, eight Column and six Ratio cases matched all 1,059,840 output bytes against the unchanged nodes. Both used 77 allocations requesting 1,728,864 bytes overall. Disabled Column left 70,080 bytes of slots untouched. Ratio could overwrite once acquired. Explicit reacquisition after release added six requests with no reduction in peak. The maintained selective reconstruction check on the Merrill parking sign passed for both designs. On the original, reacquisition introduced four additional clears.

Double consumption failed to compile, even after release. Both designs rejected writing through a live read. Two deliberately constructed misuses defeated the simple borrow. A reader could clone an exposed owning guard. Shadowing a binding could end its borrow at the last use while the old allocation lived until scope exit. Each allowed 46,080 live bytes against a 23,040-byte slot. Hiding the owner behind a borrow and implementing `Drop` on the borrowed plane rejected the examples, but complicated flattening a plane for a shader. Start with consumed tokens. This checks two nodes and plane allocations only. The prototype checked recipe versus bound handles at runtime and left old allocation routes reachable.

**Publication.** Compare storing immediately with borrowing completed outputs and keeping selected guards private until the existing submission retirement. On 103 × 75 PackedLab, keeping a result added one 92,700-byte copy with one or two downstream readers. After binding a hit, dropping its retention guard allowed the next edit in place. An externally held result remained byte-identical. RootDetail published only the missing requested sibling. Between-step cancellation preserved completed valid work. An injected submission failure, including one reported on cancellation, kept the failed writes out of reuse. The direct harness could see an immediate entry before retirement. No ordinary concurrent reader was shown to observe it. Private guards hid it without adding a wait but needed a pending collection and obscured the copy reason in diagnostics. The harness exercised traversal directly. Delivery and guard order on the production error path still need testing.

Reopen the Merrill parking sign for each quarter-scale render. After exposure changed from 0 to +0.5, retaining just `linear.edits` took one dispatch and no copy, versus 57 dispatches and 11,520,000 copied bytes with no retained output. Counts exclude decoding and recipe preparation. Both paths matched fresh readbacks. Four names for one allocation held 12,862,464 bytes once. Dropping three holdings reclaimed nothing. A last-holder test on individual guards alone can miss a group of aliases that the scheduler could release together.

**Scheduling.** Hold node pricing, retention policy and the solo path constant. Compare the existing remaining-graph estimates for every active job, one-step estimates for all jobs, and the first job's remaining estimate plus steps for its peers. Reconsider which active executions to advance each tick. If none fits, try releasing eligible storage and waiting for retirement, then requeue the newest execution and delay new admission until one finishes. Let a lone job try above the soft target. The first-job rule is a heuristic. It does not establish a formal guarantee under future changes in held storage.

Across 15 sequences (66 requests, 237 delivered results per policy), every target matched by geometry and pixel digest with no allocation refusal. The sequences used one or four predecoded native sources, Merrill and mixed-family groups, scaled views, native regions, pans, exposure, white balance, reconstruction and tone changes at 512–4,096 MiB app targets. The test host dropped delivered results after readback. One-step estimates led to 12 requeues and 50 extra dispatches. Ten requeues came during opening and two on zoom. Neither comparator requeued a running graph. An independent review found that prioritizing the first graph could skip a peer even when only that peer fit. Trying the peer first in this case preserved all 237 digests. The branch did not fire in these runs.

A separate cold check cleared all working photos, released source handles and reopened the originals before each request. All three policies matched the 15 warm-source results for one Merrill and a mixed group of four. The four-photo repeats took 293 dispatches after clearing everything versus four with reuse. This establishes the cold route for these requests. The live trials still use existing cost estimates, device limits and solo admission. A scaled native source does not exercise a reduced working photo. Keep these readback runs separate from latency measurements.

**Does estimating one node better prevent stalls?** For a full Merrill calibration before downsampling, the generic estimate allowed 579,059,712 scratch bytes. The gain grid and uniform actually took 187,780 bytes. Derive just those two upload sizes and repeat the nine sequences where the step-only policy had requeued work. The first blockage moved to Repair. The step-only policy requeued 14 executions instead of 12. A more accurate local estimate let more work advance into the next expensive step. These were decisions under the application target. They do not show a physical GPU shortage.

**Repeated edits.** Five additional sequences matched 119 results per policy in separate readback runs. On the same M1 Pro, rotate through all six orders of the three policies. Use a fresh engine per sequence with decoded originals ready. Render at quarter scale, apply one edit, then alternate between two settings five more times. Use exposure +0.2 and +0.4 or warmth +0.2 and +0.35 at tint −0.2. The Merrill group uses the X3F fixtures `blue-parking-sign`, `sunlit-red-flower`, `rocks-and-tree-shadows` and `dp3-merrill-low`. Use the first for the single photo. The mixed group uses `blue-parking-sign`, `dp2-quattro`, `sd14` and `sunlit-red-flower`. Measure submission to delivery of the last photo, with no readback or profiling. Each cell is the median of six run medians in milliseconds.

| Photos and edit | App target | Whole graphs | Next steps | First graph plus steps |
| --- | ---: | ---: | ---: | ---: |
| One Merrill, exposure | 512 MiB | 2.00 | 1.57 | 1.10 |
| Four Merrill, exposure | 1,024 MiB | 4.66 | 4.62 | 5.08 |
| Four Merrill, white balance | 1,536 MiB | 8.20 | 7.77 | 8.76 |
| Four mixed, white balance | 768 MiB | 8.84 | 9.34 | 8.89 |
| Four mixed, white balance | 2,048 MiB | 8.65 | 9.73 | 9.48 |

There is no consistent winner. Even the identical single-photo path varied by about a millisecond. The 768 MiB group is the most informative. The control advanced at most three photos together while both alternatives advanced four. All dispatched eight kernels per repeated edit. Extra width did not buy faster delivery here. None of the repeat steps hit a stall. The experiment changed concurrency and left retention choices under the existing rules, so it cannot choose the best balance between the two. These are scheduler timings, excluding display and file reads.

### Combining the trials

Use consumed slots in Column and Ratio. Ask the same port declarations for plane sizes when scheduling. Include the calibration uploads. Store selected results immediately but restrict reuse to the entries covered by the existing submission completion boundary.

- **A release and a lookup need different information.** Two direct tests each made an extra 92,700-byte copy. The release helper looked only among readable entries and missed the guard it owned on an unfinished write. Looking among all holdings for that generation fixed both with the same assertions. All five direct publication checks and four existing failure and retry controls passed. Those four used whole-graph scheduling. Traversal still called `Execution::store_checkpoints` for selected results. The direct tests alone exercised private pending guards. Ordinary trimming skips executing photos. A further RootDetail probe released a cached RGB result after binding it while still requesting RGB and missing detail. The immediate path revisited every selected output on completion and took the RGB guard back. A handoff of newly produced outputs kept only detail. Both returned the same RGB allocation and matched both readbacks. If the scheduler can drop a guard between steps, binding a hit must not cause an implicit second offer when another output is produced. This concerns what gets handed off, independently of whether reuse waits for retirement.
- **A plane declaration covers just the plane.** At 1,312 × 896 the Column planes requested 15,507,840 bytes and Ratio requested 4,702,208. Uniforms and tables added 8,800 and 608 bytes respectively. Include those before calling this a logical bound. They are known requests, separate from device headroom.
- **Check progress separately from pixels.** Repeat both four-Merrill reconstruction cases at 1,024 and 1,536 MiB, the mixed group at 1,536 MiB and a single Merrill zoom, pan and full render at 512 MiB. All three policies matched all 66 earlier results across 21 requests each. Estimating only the next step requeued five executions on opening and dispatched 18 extra kernels overall. Neither comparator requeued work. Column and Ratio ran on the reconstruction openings. Later edits reused their work.

### What is worth retaining?

Hold scheduling to the first graph plus peer steps. Compare the existing selection, keeping only `linear.edits` and retaining no graph outputs. Leave the decoded sources available in each trial. Use four photos at quarter scale. Open, apply two warmth settings, then apply two exposure settings at the second warmth. Use default reconstruction on the Merrill group. Also try exposure immediately after opening four Merrill photos at 1,024 MiB without the reconstruction override. All three selections delivered the same 52 readbacks across 13 requests each, without requeues.

Time the same requests in separate runs without readback, profiling or plane logging. Rotate the three choices through all six orders. Each cell is the median milliseconds from submitting the second setting of that control to delivering the last photo. The display and decoding costs remain outside the measurement.

| Four photos | Target | Repeated edit | Current selection | Only `linear.edits` | No graph outputs |
| --- | ---: | --- | ---: | ---: | ---: |
| Merrill | 1,024 MiB | Exposure | 3.81 | 3.80 | 228.46 |
| Merrill with reconstruction | 1,536 MiB | White balance | 7.17 | 235.90 | 236.99 |
| Same Merrill selection | 1,536 MiB | Exposure | 6.09 | 4.09 | 234.56 |
| Mixed | 768 MiB | White balance | 10.38 | 326.38 | 329.62 |
| Same mixed selection | 768 MiB | Exposure | 7.17 | 5.19 | 320.51 |

The current selection preserved work upstream of white balance. The linear result alone became invalid on that edit. Repeating white balance took eight dispatches with the current selection versus 373 for Merrill and 297 for mixed with only the linear result. Retaining a useful earlier input also let more photos advance together by shrinking the work left to do.

For the subsequent mixed exposure repeat, both selections needed four dispatches. Keeping only the linear result let four photos advance together instead of three and saved about 2 ms. The Merrill exposure repeat saved a similar amount with both strategies already four wide. These timings cannot attribute the difference to concurrency alone. Trading away hundreds of milliseconds on a neighbouring control for that difference would need a compelling workload. Compare the smallest useful combination of results for both controls before introducing a ranking algorithm. This is evidence for the next experiment, with no choice of production policy yet.

### Does greater concurrency improve both latency and GPU saturation?

On the same M1 Pro, use four quarter-scale reduced working photos. Release decoded originals before timing. Hold each prior result and its half-float display texture until replacement. Count both through the host reservation. Use the same fixtures and controls as above. After opening, alternate warmth four times, then exposure four times with warmth fixed, then warmth four times with exposure fixed. Allow each edit to finish. This exercises texture production and previous frame ownership without drawing the GUI. It leaves out drag supersession and the cost of preparing reduced photos.

Compare remaining graph admission capped at one, capped at two and uncapped. Compare the hybrid uncapped. Repeat the two uncapped policies with a different set of retained and protected results. Compare rendered samples and view geometry in separate readback runs. The display textures were created but never read back. Rotate the six policies through all six positions and alternate the order of timed and instrumented blocks.

- Measure normal request latency through the tick that hands off the last texture. The GUI uses the same queue and can accept it before GPU completion. Also measure through the final trim and queue drain. No per-kernel queries or readbacks in either measurement.
- To estimate GPU saturation, measure the fraction of elapsed time through queue drain covered by at least one Metal command buffer executing for this edit. In separate runs, read start and end times at the existing completion callback. Merge overlaps on that GPU clock. Include transfers and any gaps inside a command buffer. This estimates how continuously the device had work. It cannot measure shader occupancy. Avoid mixing this with the earlier kernel timestamp probe. Resolving queries submits extra work that can interrupt latency learning.
- Keep opening, first change of a control, repeats and returning to a control separate. When counting a gain from concurrency, check the dispatch counts, admission attempts and which photos ran in each tick. The counts alone cannot establish that the same kernels ran. When retention also changes, measure the combination. Extra work can raise coverage while slowing the edit.

**Which results survive a control switch?** Repeated white balance bound `linear.base`. Exposure bound `linear.edits`. Keeping both on Merrill made the first white balance adjustment as cheap in dispatches as later ones. On the mixed selection the first adjustment still took 65 dispatches against 12 on repeats. The [Quattro recipe](../crates/foveonic/src/render/recipes/quattro.rs) can skip that linear path entirely on opening. Its earlier `crop.rgb` still feeds the adjusted graph. Including that output brought the first change down to 12 as well. The comparison below uses those three names where present and preserves required reduced inputs. Both selection and eviction protection change. The alternative can protect more inputs even while holding fewer bytes. The names are a probe for these two controls. A production policy would need to cover other controls and camera recipes without encoding them in the scheduler.

**Holding the existing retention policy constant.** Each cell compares the median across six blocks of that block's median repeat. White balance includes three repeats before exposure and three more after switching back. Exposure includes three repeats. Width is the most photos advanced together in a tick. The last column counts blocks where the wider variant both shortened the normal handoff time and increased GPU coverage.

| Four photos and target | Repeated edit | Width | Handoff ms | GPU coverage | Both improved |
| --- | --- | --- | --- | --- | ---: |
| Merrill, 1,536 MiB | Exposure | 1 → 4 | 12.62 → 10.15 | 31% → 33% | 4/6 |
| Same | White balance | 1 → 4 | 13.96 → 17.10 | 34% → 26% | 0/6 |
| Mixed, 448 MiB | Exposure | 1 → 2 | 15.95 → 10.29 | 36% → 44% | 6/6 |
| Same | Exposure | 1 → 3 | 15.95 → 13.70 | 36% → 31% | 0/6 |
| Mixed, 576 MiB | White balance | 3 → 4 with hybrid admission | 16.00 → 14.06 | 32% → 34% | 5/6 |

On Merrill, all four jobs started once and the repeat dispatch counts stayed at eight for exposure and twelve for white balance, including four display kernels. The direction of the latency changes also held through queue drain. On the mixed group, changing the width limit also affected what survived and whether admission had to try again. At 448 MiB the first switch back to white balance took 21.27 ms serially and 63.84 ms capped at two. GPU coverage rose from 33% to 52% while dispatches rose from 12 to 81. This is the cost of recomputation. Two at once won the exposure comparison but lost time over the twelve edits.

**Does a different retention policy change the conclusion?** Sum the twelve handoff times in each block, excluding opening. Take the median sum in milliseconds. The first four columns use existing retention.

| Selection | Serial | Cap two | Remaining graph | Hybrid | Three outputs, remaining graph | Three outputs, hybrid |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Merrill, 1,536 MiB | 188 | 247 | 222 | 228 | 184 | 201 |
| Mixed, 448 MiB | 296 | 329 | 376 | 303 | 251 | 253 |
| Mixed, 576 MiB | 253 | 269 | 285 | 236 | 157 | 168 |

With the three outputs, remaining graph admission and the hybrid were close at 448 MiB. The switch back took 21.97 ms with remaining graph admission and just 12 dispatches. There is no demonstrated need here to schedule subsets of active graphs once the useful inputs survive. The first comparison left serial and two-wide execution with the new selection untested. Test which work survives across a wider range of edits before adding scheduling machinery or hard-coding output names.

**Checks and limits.** The six alternatives matched all 156 results each. The separate timed and instrumented runs covered 2,808 requests. Dispatch counts, start attempts and per-tick selections matched the readback runs. The 1,404 instrumented requests had a matching Metal completion for every counted submission. Equal positive start and end times contributed zero duration. The callback can change waits and timings, so the percentages are diagnostic. All final trims met the app target. These are soft budgets on one unified-memory host. The existing delivery estimate budgets a full-precision texture even for half-float display. Check that estimate before attributing changes in admission solely to scheduling policy.

### Could one active photo be enough?

First separate the payoff from reuse. In the preceding 448 MiB comparison with remaining graph admission, the first warmth change and the return to that control after exposure accounted for 92% of the total handoff time saved across six blocks. Those two requests went from 118 and 81 dispatches to 12 each. The other ten requests already did little work. The test deliberately favoured these two controls.

Repeat with the same three-output policy and remaining graph admission throughout. Change only the cap on active photos. Run all six orders, timing normally and measuring GPU coverage separately as above. Each cell gives the median sum of twelve handoff times, followed by the median share of the twelve completed edit intervals covered by Metal command buffers. Exclude opening. Eight edits change warmth and four change exposure.

| Four photos | Serial | Cap two | As many as fit |
| --- | ---: | ---: | ---: |
| Merrill, 1,536 MiB | 174 ms / 32% | 215 ms / 25% | 187 ms / 28% |
| Mixed, 448 MiB | 196 ms / 33% | 240 ms / 28% | 255 ms / 26% |
| Mixed, 576 MiB | 211 ms / 35% | 198 ms / 33% | 156 ms / 35% |

Every sequence ran 128 dispatches for 48 results. At 448 MiB the three policies made 48, 67 and 82 start attempts respectively. The [scheduler](../crates/foveonic/src/render/scheduler.rs) prepares an execution before checking group fit. A repeated warmth edit started four times serially and eight times uncapped, with four deferrals. The time spent between Metal command buffers grew from about 10 to 17 ms with similar GPU work. The evidence points to costs outside the dispatches. It does not isolate the time spent preparing those attempts.

At 576 MiB all policies made 48 starts. Allowing four together beat serial on latency in all six blocks. The gain persisted through queue drain, 188 versus 231 ms. Coverage rose slightly from 34.7% to 35.3%, with both measures improving together in four blocks. Exposure repeats alone were faster and had higher median coverage uncapped in all three cases. At 448 MiB even a cap of two brought repeated exposure from 14.85 to 10.29 ms and coverage from 33% to 43%. The mix of controls matters.

Keep serial as the simplest baseline. A one-photo cap still uses the existing scheduler and allows asynchronous GPU work within each graph. The experiment cannot price a rewritten serial executor. All 156 results per cap matched. All 1,404 timing and coverage requests matched the readback runs on dispatch counts, start attempts and photos advanced each tick. No continuous drags, export throughput or discrete device were measured.

### Which work should survive an edit?

Use the [same display client and clocks](#does-greater-concurrency-improve-both-latency-and-gpu-saturation). On M1 Pro Metal, start with the camera’s color settings at quarter scale and Speed quality. Use the first 1, 2, 4 and 8 X3Fs from blue-parking-sign, dp2-quattro, sd14, sunlit-red-flower, dp1, dp1-quattro-pblog, rocks-and-tree-shadows and sd10. The application budget covers the whole group.

Run Camera and Universal controls separately. Carry the settings forward through 13 edits. Change Shadows twice, Saturation twice, Shadows once, Sharpening three times, Shadows twice, Saturation twice and Shadows once. Alternate Shadows between +0.25 and −0.25 and Saturation adjustments between +0.15 and −0.15. Apply sharpening amounts 0.75, 0.25 and 0.50. Universal radius 0.8 at threshold 0.01 left some reduced images unchanged. Use radius 2 and verify each edit changes every image.

Report times in ms. A block runs each policy once. Sum the 13 times to the last texture handoff before taking the median across blocks. Exclude opening. For individual controls, use only the indicated edits. Measure Metal coverage separately. Retain the existing admission policy. Compare three retention choices.

- **Current.** The cache guesses an initial edit and recognizes particular operations as useful places to restart.
- **Protect early inputs.** Replace those searches with unchanged inputs to changed operations plus pipeline hints. Keep the camera result that feeds shared processing and protect inputs to Merrill Texture and Quattro Residual when making room to run more photos.
- **Allow release.** Offer the same early inputs but let them go to make room. Also protect the pending edit’s inputs before admission. The comparison below measures both changes together.

**Separate current work from a future guess.** At 448 MiB with four photos, hints alone cost 241 dispatches on each Camera sharpening repeat. Adding the early inputs still cost 81. Deriving the restart inputs from the changed operations brought repeats down to 17. In separate eight-photo Universal traces at 896 MiB, protecting pending inputs reduced first Shadows from 442 to 392 dispatches. With that protection, allowing early inputs to go cut deferred starts from 260 to 84 at the same 2,472 dispatches.

**Why offer those early inputs?** For one photo at 512 MiB replace Universal sharpening with Merrill Fine (1.2, 1.4, 1.6) or Quattro Smooth/Crisp (4/6, 5/6, 1). The first detail change took 83 and 98 ms without the early inputs. Offering them with permission to release took 28 and 35 ms and won all six blocks on each file. Current retention already achieved 25 and 37 ms. Preserve that benefit.

**What did the traces expose?**

- Dropping a cache name can free nothing if a protected alias shares its storage. In an earlier four-photo Universal trial with different slider values and 448 MiB, skipping those releases cut first saturation from 423 to 200 dispatches. With the pipeline hint it saved no further work there. In the Speed slider sequence at that budget, reversing stored photo order alone changed the current policy’s total from 1,524 to 1,404. The first eligible photo can lose useful work before its peers.
- Timings keep the current 16 bytes per pixel delivery allowance. The host requested a half-float photograph. At 8 bytes per pixel plus the same uniforms, the estimate matched all 1,014 logical texture sizes checked. Correcting only this estimate at 896 MiB brought current Universal dispatches from 3,018 to 2,947. With early inputs releasable it left 2,472 dispatches and cut deferrals from 84 to 65. Use the host’s actual request. Inspection uses full precision and comparisons may need two views.
- The [GUI planner](../crates/foveonic-gui/src/rendering/viewport_plan.rs) knows the edit selection. The [coordinator](../crates/foveonic-gui/src/rendering/coordinator.rs) protects unfinished work too. Counting protected photos cannot reliably identify a single selection.

### How much does counting metadata cost?

With eight photos at 896 MiB, the current Universal sequence spent 602 ms in 169 deferred starts. Preparing graphs took 95 ms and checking fit, including releases, took 507 ms. Allowing early inputs to go and protecting the current inputs reduced the total to 324 ms over 84 deferrals. These scheduler intervals can overlap GPU work.

A second timer build localized the cost across three blocks. The same 169 deferrals made 416 calls to the [memory inventory](../crates/foveonic/src/render/memory.rs). They spent 497 of 503 ms in those calls, including 341 ms accounting for working photos and 150 ms for reserved metadata and sources. Identifying shared GPU buffers and totaling capacity took less than 1 ms. These clocks cover only deferred decisions. Checks during execution and trimming also walk the inventory.

[Metadata](../crates/foveonic/src/source.rs) enumerates each property name and searches the ordered list again for its value. Names are unique. A single pass over pairs preserves the existing charge for name length, value capacity and the size of the pair. The [working set](../crates/foveonic/src/render/working_set.rs) also asks twice per reduced photo. A separate trial uses the size stored by [reduced preparation](../crates/foveonic/src/render/reduced.rs) and skips recounting shared metadata already recorded by the owner check.

Keep current retention fixed. Rotate all four variants through every position in the same build.

| Eight photos, 896 MiB | Existing count | Single pass | Reuse known sizes | Both |
| --- | ---: | ---: | ---: | ---: |
| Camera | 992 | 644 | 663 | 656 |
| Universal | 2,059 | 1,318 | 1,267 | 1,277 |

The single pass won 103 of 104 paired edit intervals. Metal coverage rose from 30% to 50% for Camera and from 32% to 51% for Universal. Median time covered by Metal command buffers went from 296 to 344 ms on Camera and 667 to 662 ms on Universal. The higher percentage reflects a shorter overall interval. The readback runs checked the same logical charge on each metadata object and matched image hashes, geometry, bindings, releases and per-photo execution across variants. Bookkeeping capacity can vary between processes. All 896 measured requests matched their readback runs on starts, tick membership, dispatches, working GPU bytes and final overage. Each readback run added eight submissions per request.

Prefer the single pass as an isolated change. Reuse changed two accounting paths together and had mixed benefits. One Universal single-pass block took 1,486 ms versus 1,296–1,336 ms in the others.

**Why the selection matters.** Walk the calibration lists of each of the eight originals once. Searching by name performs 407,479 string comparisons for 4,111 entries. Three Merrill files account for 298,011 comparisons. Each one took about 88 µs per metadata count on the M1 Pro, falling to 1 µs with one pass. Use eight alternating blocks of 512 calls on the same metadata and require exact byte counts.

The first photo had one of those expensive lists. Compare one or two photos within each family, six balanced blocks apiece. With any single camera on the 3090 or 3050 the median paired difference over 13 edits stayed below 0.5 ms. Two Merrill photos saved 14–18 ms on Camera and 29 ms on Universal, winning every block. Two Quattros saved about 4 and 7–8 ms, two Classic photos about 3–4 ms. The second photo adds repeated admission checks as well as another list to count. All 234 edited images and their textures on each GPU changed with each edit and matched between counters.

### How much work happens between nodes?

Keep current retention and the single metadata pass. Repeat [the 13 edits](#which-work-should-survive-an-edit) at quarter scale with Universal threshold zero on the M1 Pro. Run both controls on one, two, four and eight photos at Automatic and on eight at 896 MiB. Rotate six orders. Measure time to the last handoff with profiling off. In separate runs, split the same interval into nonoverlapping sections on the scheduler thread. Charge nested calls once. Keep the work after delivery separate. Waiting and GPU execution can overlap host work.

| Eight photos, medians over 13 changes | Handoff, ms | Memory inventories | Cache key counts | Counting keys, ms | Metadata, ms | Graph and group estimates, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Camera, Automatic | 395 | 134 | 1,072 | 11 | 3 | 0.25 |
| Camera, 896 MiB | 727 | 320 | 2,597 | 32 | 9 | 0.48 |
| Universal, Automatic | 902 | 176 | 1,408 | 24 | 6 | 0.42 |
| Universal, 896 MiB | 1,465 | 794 | 6,487 | 100 | 22 | 1.04 |

One photo needed no such inventory before delivery. A group check counts every working photo, and trimming can count keys again. On the constrained Universal sequence, the scheduler made 273 attempts to deliver 104 edits, including 169 deferrals. The first Saturation change alone took 23 attempts, 86 memory inventories and 699 key counts. Counting keys cost 14 ms for that change.

**Where the rest of the time went.** Each attempt prepared a recipe. For eight Universal photos, 104 preparations at Automatic took 62 ms and 273 at 896 MiB took 149 ms. Resolving cache versions took 14 and 39 ms respectively. The estimate column covers only the two forecast functions.

The [GPU queue](../crates/foveonic/src/gpu/ledger.rs) checks whether it can submit work. Its admission calls took 591 and 692 ms respectively. Separate completion waits took 29 and 170 ms. Admission can include waiting for earlier work and polling the device. These elapsed times can overlap GPU processing. They do not measure possible savings.

**Check the instrument.** Over 60 paired sequences, enabling the section clocks in the same binary shifted median handoff time by +0.04% with the middle half between −6.9% and +5.9%. Headless Wall profiling against Off shifted it by +2.0%. The 5,040 requests across six configurations agreed on starts, dispatches, ticks, maximum width and working GPU bytes. In a separate 16-pair comparison with section clocks on, collecting Metal command times and discarding the records shifted the median by −1.3%. Emitting a similar volume of synthetic records between edits without collecting timestamps shifted it by −8.6%. The next edit can change even when output happens outside its timer. [Use Off to rank latency](../docs/profiling.md#check-the-cost-of-repeated-edits).

**Separate collecting from printing.** On eight photos, rotate four combinations of Metal command times on or off and reporting after each edit or after the sequence. Keep the section clocks on and build each row after its timer stops. With printing deferred, collecting command times shifted paired median handoff by −0.1% across 16 pairs. With printing between edits it appeared to speed the same work up by 12.4%. Both runs recorded 133,348 command intervals across the measured edits. This is evidence that reporting alters the next measurement. Keep report output outside the sequence and check the result against Off.

**Check the verification run too.** [Texture readback](../crates/foveonic/src/gpu.rs) used the renderer’s recycler. In both orders of a 28-request control it changed spare storage on 15 requests by up to 11.7 MiB. In the full set, working GPU bytes differed on 49 of 140 requests and one maximum width changed between five and six photos. Use a separate staging allocation for the trial’s texture copy. On Metal, each of three counting approaches then matched the timed work on all 140 requests, allowing for the extra readback submissions. All 644 images, view descriptions and displayed textures per approach matched the original checks. This finding concerns the test reader.

**Count live keys once.** [The cache](../crates/foveonic/src/interactive.rs) walks parent versions, clones handles, deduplicates and sorts to count their storage. Compare borrowing those parents and skipping the sort with walking the existing weak index and skipping expired entries. Cross-check version identities, storage and shared parameter bytes on every inventory call in separate runs. All three agreed on 44,424 calls on Metal, 41,351 on the RTX 3090 and 42,331 on the RTX 3050. Each GPU matched all 644 images and displayed textures per approach. Count ancestors even with an empty plan. Keep generation order when assigning a shared table’s bytes to the first owner in a diagnostic report. One synthetic test helper bypassed registration and the index missed 208 bytes. Register its distinct versions in the trial.

Across six runs of the same Universal inputs at 896 MiB, the index saved a median 18 ms on the 3090 and 25 ms on the 3050. All 78 paired edits per GPU matched dispatch counts. On the 3090, 59 also matched starts, submissions, ticks, width and working GPU bytes. On the 3050 all 78 did. The Linux proof runs here used pooled readback. Use those for pixel comparisons only. On Metal it reduced time counting keys from 105 to 61 ms, yet the whole sequence took a median 105 ms longer, losing four of six pairs. Work counts matched. The Camera sequence at 896 MiB varied in dispatched work even within a single alternative on Linux. Use the end-to-end results when judging this change.

On Linux at Automatic and eight photos, switching on Wall added 7.6–10.1 ms per sequence across both controls and devices. All 52 edit pairs per control and device agreed on work counters. The index saved 1.4–6.5 ms at the same settings. Recording can cost more than the change under test.

**Count private control values directly.** [Key construction](../crates/foveonic/src/recipe.rs) copies scalar values and shares large tables. Try owning the private bytes in the key. Only shared tables then require an ownership lookup. Rotate four orders of the original, the live index, private values and both in one binary. The following numbers are median paired savings in ms for 13 Universal changes. Measure with profiling off and check image and texture hashes in separate runs with isolated readback.

| Eight photos | Index | Private values | Both |
| --- | ---: | ---: | ---: |
| 3090, Automatic | 3 | 10 | 11 |
| 3050, Automatic | 0 | 2 | 12 |
| 3090, 896 MiB | 18 | 26 | 46 |
| 3050, 896 MiB | 32 | 43 | 63 |

On Linux with both changes at 896 MiB, all 42 pairs with the same work counters on the 3090 and all 52 on the 3050 were faster. Ten other 3090 pairs differed in scheduling. All 476 photo and texture comparisons per approach on each GPU agreed. For one photo the paired median difference stayed below 1 ms. Revisit the change only if the whole workflow benefits.

Keep exact comparisons between private and shared values. A test initially compared different vector capacities. Matching capacity preserved the storage charge and each version passed 17 unit and 18 GPU checks on each Linux device. In 215 of 224 requests, the number of cache inventories and total versions counted matched. Summed key storage and payload bytes agreed in those requests while about 83% fewer entries needed identity tracking. This comparison is local to each cache. A clone of a private key now copies its bytes. Large tables must still share one charge with preparation, active work and other keys.

**Repeat on Metal.** Hold text output until after each sequence. Each edit still constructs its report. Alternate the four choices across four orders. The combined change reduced time counting keys from 105 to 23 ms on eight Universal photos at 896 MiB. It saved a median 60 ms to the last handoff, winning all four pairs. At Automatic, counting fell from 27 to 5 ms while handoff took 48 ms longer. On Camera at 896 MiB, counting fell from 31 to 8 ms while handoff took 37 ms longer. The index alone saved 51 ms on constrained Universal in this trial after losing 105 ms in the earlier one. The trials also differed in build and order. All four approaches matched 644 image and texture checks each, and work counts agreed across 288 timed or instrumented sequences. The [native trial](#what-does-recording-cost-during-a-drag) improved eight-photo feedback during motion. It leaves the effect on final latency unresolved.

### Which choices hold up after the single pass?

Repeat the retention comparison with a single pass over metadata. Hold the application target at 896 MiB across all selection sizes. Use all six policy orders. Values are median sums in ms over 13 edits.

| Selected photos | Camera current | Protect early | Allow release | Universal current | Protect early | Allow release |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 48 | 47 | 48 | 137 | 137 | 133 |
| 2 | 147 | 152 | 151 | 293 | 276 | 287 |
| 4 | 211 | 210 | 217 | 503 | 475 | 462 |
| 8 | 660 | 531 | 588 | 1,357 | 1,140 | 924 |

At eight photos the fastest choice for each set of controls won all six blocks, including through queue drain. Camera Metal coverage fell from 50% to 39% and Universal from 51% to 48%. With one, two or four photos all policies advanced the whole selection together at some point in every edit. With eight photos, take the maximum advancing together in each edit. In table order, the medians were five, three and five for Camera and four, two and five for Universal.

- **Camera.** Protecting early inputs reduced dispatches from 848 to 430. The first sharpening change fell from 278 to 143 ms. The next two changes together rose from 79 to 117 ms. Each repeat still ran 33 dispatches but deferred 20 starts instead of seven. Committing to that protection throughout a long drag could erase the gain.
- **Universal.** Allowing early inputs to go and protecting pending inputs reduced dispatches from 3,018 to 2,472 and deferrals from 169 to 84. The first Shadows change fell from 310 to 182 ms. On the first Saturation change the current policy repeated camera processing. Reuse cut dispatches from 801 to 400 and elapsed time from 386 to 122 ms. Only the first Shadows and first Saturation requests ran different operations per photo. Total time to the first photo increased from 408 to 480 ms.

**Why repeat the comparison?** In the initial harness the eight-photo Camera totals were 966, 1,050 and 947 ms. Protecting early inputs cut total time to the first photo from 387 to 270 ms but took longer than current retention to finish the group in all six blocks. The two sharpening repeats cost 250 versus 166 ms. Another six blocks without extra clocks reproduced the slower total. Adding scheduler probes changed the order. The initial eight-photo Universal totals were 2,129, 1,801 and 1,495 ms. The later harness also removed an extra reservation, so compare both counts in the same executable.

In that direct check, rotate the four combinations of current retention or early protection and the old count or single pass. With the old count, early protection already won three of four blocks, 985 versus 1,004 ms. The single pass widened the lead in every block and early protection won all four, 558 versus 738 ms. The initial slowdown did not reproduce in the simpler harness. The cost of counting changed the size of the gain. This comparison cannot explain the earlier reversal by itself.

### Separate the two retention decisions

Hold the eight photos, 896 MiB target, quarter scale, single pass and 13 edits fixed. Offer the same early camera inputs in every case. Independently vary whether those inputs may be released to admit another photo and whether the inputs to a pending edit get protection before it runs. Rotate four orders. The timing and Metal runs matched the separate readback schedules on 896 requests. All 896 per-photo readbacks matched across variants.

| Inputs protected during admission | Camera total, ms | First Camera sharpening change, ms | Next two together, ms | Universal total, ms |
| --- | ---: | ---: | ---: | ---: |
| Early | 545 | 158 | 120 | 1,145 |
| Early and pending | 540 | 151 | 122 | 1,133 |
| Neither | 604 | 285 | 88 | 971 |
| Pending | 592 | 281 | 77 | 923 |

- **Camera.** Early protection saved 193 dispatches on the first sharpening change, from 367 to 174. Each repeat took 33 dispatches in every case. Early protection deferred 20 starts per repeat versus seven. With pending protection fixed either way, early protection won the first change and lost on the next two in every block. The number of repeats matters.
- **Universal.** Protecting pending inputs saved 46–50 dispatches on the first Shadows change. Holding that choice fixed, releasing early inputs cut deferred starts from 260 to 84 at the same 2,472 dispatches. It won all four blocks.

### Does the same work finish faster with more active photos?

Keep all eight photos selected. Use the Universal sequence and allow early inputs to be released. At 1,536 MiB change only the active photo cap, rotating four orders. Each edit reached its cap. All caps ran the same operations per photo. Each sequence took 2,472 dispatches and 104 starts with no deferrals. Each build advanced the same photos in each tick at a given cap.

Independent review found an extra host reservation in the experimental scheduler, paid 648 times serially versus 84 at width eight. The second build removed it and unused per-output lookups. The final columns use that simpler build with single-pass accounting.

| Cap | Initial trial | Simpler harness | Single pass | First photo | Through drain | Metal coverage |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1,106 | 1,178 | 1,088 | 165 | 1,103 | 51.0% |
| 2 | 1,251 | 1,229 | 925 | 298 | 942 | 51.5% |
| 4 | 1,032 | 1,012 | 908 | 491 | 934 | 49.9% |
| 8 | 1,001 | 1,035 | 845 | 841 | 869 | 50.4% |

With the single pass, the eight-photo cap saved 242 ms over serial at almost the same coverage. Four and eight beat serial in every block of all three builds. Two lost to serial in every block before the single pass and won every block after. Eight beat four in three of four blocks after the single pass. Serial delivered the first photo much sooner. The host observes delivery at tick boundaries. Check visible feedback during continuous drags before choosing how to schedule them.

Cross the two narrowest caps with both counting methods in one executable. With the existing count, the two-photo cap took 1,252 ms versus 1,207 ms serially and lost three of four blocks. With the single pass, two took 973 ms versus 1,111 ms serially and won all four. Both had 51% Metal coverage in the latter comparison. The cost of checking memory can change the value of concurrency even when no start is deferred for lack of memory.

### What can a selected photo release?

At 576 MiB, current retention and the policy that allows early release both settled 28–44 MiB above target after each eight-photo Universal edit. Protecting a selected photo also pins inputs to its last edit. Keeping only reduced sensor inputs in the graph cache fit with all displayed results held.

The trial lets the scheduler release a saved edit input from an idle protected photo once ordinary trimming cannot meet the target. The photo keeps the sensor source. At 896 MiB this extra release never fired. These runs protected just the eight selected photos. The same code can affect unfinished requests outside the selection and shortage recovery. Neither was exercised.

**Why did oldest first save nothing?** On the second sharpening adjustment photos 5–8 still had useful inputs. Displaying 1 displaced 5’s input, displaying 2 displaced 6’s and so on. Processing 5–8 then displaced the inputs just saved for 1–4. Oldest first ran the same operations as rebuilding on all 104 photo edits. Two fixed release orders shortened the operation list for 39 and 35 edits, concentrated on different photos. Reversing the working set also affects earlier releases. Submission order stayed fixed.

Rotate four orders with eight photos and the same 576 MiB total target. Every edit advanced one photo at a time. Opening reached three together when retaining only sensors in the graph cache and two in the other trials. All final trims met the target. Readback traces showed the same releases with both counts.

| What survives between edits | Dispatches | Deferred starts | Initial trial, ms | Single pass, ms | Single pass coverage |
| --- | ---: | ---: | ---: | ---: | ---: |
| Only reduced sensors in the graph cache | 10,653 | 364 | 4,786 | 4,448 | 53.6% |
| Release oldest edit inputs first | 10,653 | 364 | 5,204 | 4,581 | 52.3% |
| Release in working photo order | 8,092 | 364 | 4,270 | 3,731 | 49.5% |
| Reverse the working photo order | 8,180 | 352 | 4,141 | 3,507 | 51.5% |

Both fixed orders beat rebuilding in every block of each trial. The initial trial also had extra clocks and a host reservation. Use the columns to compare choices within each build. What matters is whether useful inputs survive until the next request. Neither fixed photo order has a general claim to be best.

**Can we avoid cycling without preferring a fixed photo?** Keep the same 576 MiB target and repeat the four-order comparison in one build. For the last release among idle selected photos, try giving up an input from the most recently edited photo first. This often releases a value just saved while its peers still need their previous results.

| Eight photos over 13 edits | Oldest first | Most recent first | Photo order | Reverse order |
| --- | ---: | ---: | ---: | ---: |
| Camera, ms | 4,175 | 3,518 | 3,724 | 3,464 |
| Universal, ms | 4,896 | 3,666 | 3,730 | 3,696 |

Most recent first beat oldest first in all four blocks for both sets of controls. All final counts met the target. It shortened the operation list on 48 of 104 Universal photo edits, with some savings on every photo, and 38 Camera photo edits, concentrated on five photos. Reverse order still had the lowest median Camera time despite running more kernels. The trial covers repeated visits in the same request order. It supports trying to preserve work until its next use, with no universal rule about age.

### Checks and limits of the selection trials

Check the rendered samples and geometry of every photo in separate readback runs. For each policy compare the normal timing and Metal runs against that schedule, including tick membership, dispatch counts, starts and delivery. When varying only the count, compare executed operations, bindings and releases across the readbacks as well.

The matched 13-edit studies covered 14,504 timing and coverage requests and 7,392 separate per-photo readbacks, including opening. All policies matched on samples and geometry. In an additional four-photo trial at 448 MiB, all 320 readbacks of the displayed half-float textures matched across four policies. The other trials checked the image supplied to texture production.

These are discrete edits on reduced working photos through delivery to a headless client. Timing excludes decode, continuous input and GUI presentation. The application budget guides scheduling and trimming. It does not limit peak driver allocations. Check physically constrained hardware separately.

### Does faster bookkeeping help during a slider drag?

Run the native GUI on the M1 Pro at 1,440 × 1,000 points, two pixels per point, Speed, Fit, 896 MiB and no disk cache. Use the same nested selections. Alternate exposure 0 and +0.125. Start Camera sharpening at 0.1 or 0.2 and Universal at 0.2 or 0.4. After the five Shadows and Saturation edits, drag about 0.7 forward, back and forward again. Sample the same 800 ms pointer path at actual UI frames. Use fresh launches and four counterbalanced blocks per combination.

Match the final photo, task, revision, scale and setting. Start when the last photo first requests the endpoint. Stop at the last photo’s draw command for that setting. Count distinct updated values drawn per photo per second during motion, including usable results superseded before arrival. Measure time from press until every photo first changes on the first drag after switching controls. For final latency, delay after release and update rate take the median of three drags per launch, then the median across launches. Physical display follows command encoding.

**Keep current retention and change only the metadata count.** Each arrow compares the original count to one pass. Latency is in ms.

| Photos | Camera final latency | Camera updates/s | Universal final latency | Universal updates/s |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 23.8 → 26.6 | 74.7 → 77.8 | 26.2 → 30.6 | 64.3 → 61.8 |
| 2 | 39.4 → 39.1 | 45.1 → 49.1 | 22.0 → 17.9 | 64.0 → 61.2 |
| 4 | 63.4 → 42.7 | 26.1 → 45.0 | 38.3 → 29.7 | 46.1 → 57.2 |
| 8 | 87.5 → 45.6 | 16.5 → 42.3 | 78.7 → 45.1 | 18.5 → 42.5 |

At four and eight the single pass won all four blocks on both measures for both controls. At eight the remaining time after release fell from 83 to 41 ms on Camera and 75 to 41 ms on Universal. The first change reached all eight photos in 83 instead of 112 ms on Camera and 50 instead of 67 ms on Universal. Different photos can show different intermediate revisions. At one photo the median final delay rose on both controls, with two wins in four blocks each. At two photos the benefits depended on the control.

**Hold counting fixed and change retention.** With eight photos, protecting the early and pending inputs gave Camera a faster first change than allowing early inputs to go in each block. The first change reached every photo in a median 83 versus 88 ms. During motion the rate fell from 41 to 39 updates/s. Both finished in about 46 ms. Current retention reached 42 updates/s. At four photos current retention was quicker to show a first change and delivered more updates on Camera. All four policies finished the Universal drag in about 45 ms at eight photos. The first change alone would give a misleading ranking.

**Verify that the controls changed the image.** At eight, Fit used quarter scale on six photos and eighth scale on the two Quattros. Universal sharpening with radius 2 and threshold 0.01 left both eighth-scale images unchanged even though all comparisons passed. Repeat Universal with threshold zero. All 30 photo, scale and control combinations then changed pixels. Separate readbacks matched fresh renders on all 180 final photos. Across the two timing studies above, all 576 gestures ended with the correct final group drawn together, covering 2,160 photo requests. Other controls and grids matched exactly. The largest spread on the dragged value was below 0.00000018.

### Can the slider result survive different inputs and budgets?

At eight photos, change only the budget on the same 800 ms gesture. With current retention the single pass reduced the median final delay in every block for both controls at 576, 704 and 1,536 MiB. All 192 independent endpoint readbacks matched at these targets.

| MiB | Camera, ms | Universal, ms |
| ---: | ---: | ---: |
| 576 | 150 → 63 | 133 → 54 |
| 704 | 113 → 54 | 96 → 44 |
| 1,536 | 64 → 45 | 58 → 53 |

At 576 MiB, protecting early camera inputs cut the time until every photo first changed from 225 to 158 ms on Camera. It reduced feedback from 20 to 17 updates per photo per second and increased final delay from 63 to 71 ms. At 1,536 MiB the same protection kept 47 updates/s and reduced final delay from 45 to 37 ms. A faster first change alone cannot settle which inputs to protect.

**Check the comparison at 896 MiB.** Drive identical sequences of control values with one pointer sample per UI frame, allowing gesture duration to vary. The single pass reduced final delay from 88 to 46 ms on Camera and 79 to 37 ms on Universal. Reverse direction within an 800 ms drag and the results were 80 to 46 ms and 67 to 44 ms. Reversals can request the same value under a new revision. Match those revisions to the same position while counting visible changes once. Turning off observation removed the draw clock. Including the full 800 ms motion and settling, the original drag then took 979 versus 883 ms for Camera and 929 versus 883 ms for Universal.

**Repeat the small selections.** At 896 MiB repeat the 800 ms drag in the same build for both controls. With one photo the median paired savings for the final change were 0.1 ms for Camera and 0.5 ms for Universal. The single pass won four and five of eight blocks respectively. With two photos it won all four Camera blocks and two of four Universal blocks. With identical commands sent one per UI frame, it won two of four blocks for either control with one photo and all four with two photos. All 240 additional gestures showed the entire final group. Single-photo results vary in both directions. Retain the four- and eight-photo checks.

**Return to Automatic.** Leave the memory preference unset, giving this Mac the [standard combined target](../crates/foveonic/src/render/memory.rs) of 4 GiB subject to the device limit. Verify the unset value in the native application and the launcher. Compare the same two counts, 800 ms gestures and four paired blocks as at 896 MiB, with current retention. All 192 timed gestures drew the final selection, covering 720 photo adjustments. Separate single-drag checks matched 60 fresh results byte for byte.

| Photos | Camera final, ms | Camera updates/s | Universal final, ms | Universal updates/s |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 23.0 → 22.5 | 77.9 → 76.7 | 30.4 → 30.2 | 64.2 → 64.2 |
| 2 | 47.1 → 38.7 | 45.7 → 50.4 | 22.2 → 21.9 | 63.4 → 62.4 |
| 4 | 54.7 → 38.5 | 30.5 → 49.6 | 38.3 → 30.1 | 49.5 → 60.1 |
| 8 | 72.4 → 41.5 | 24.3 → 46.7 | 57.1 → 45.4 | 27.8 → 43.9 |

At eight the single pass won all four pairs on both measures with both controls. The final delay fell by 43% on Camera and 21% on Universal. At four, the final change was faster in seven of eight comparisons and motion was smoother by the update count in all eight. At one and two, keep the individual results visible. A single percentage across all selections would overstate the benefit.

### What survives selection changes and native zoom?

Keep two Merrill photographs visible, blue-parking-sign and merrill-hazy-coast. Use the same GUI, 896 MiB target and single pass. Test current retention and the two alternatives protecting pending edit inputs. Check timings with tracing off. Separately check graph use under tracing and intermediate pixels against fresh renders.

**Editing targets.** Start with both, edit A, B and A in turn, then edit both again. After each click require the intended editing set in the next matching UI plan and both original texture identities in its draw pass. Across three timed launches per policy all four selection changes per launch reused the displayed results. In the traces they needed zero original reads and zero photographic dispatches. Each of the ten subsequent or preparatory exposure renders per trace used one dispatch. Both photos stayed visible throughout.

**Zoom.** At Fit both photos used quarter scale. Zoom one or both to 200%, make four shared exposure edits, pan the first beyond existing coverage and return to Fit. With one zoomed photo, all 12 exposure graphs per policy used one dispatch each. The first change could reuse the same allocation and generation under the name `linear.base` that later appeared as `linear.edits`. Count physical storage once while checking versions separately.

With both zoomed, the first edit needs two native regions and two updated Fit images behind them. The table gives median time from the edit until the application observed both foreground results and then both whole images current, in ms. The two times share a start. Rotate all six orders. Dispatch counts come from a separate traced run per policy.

| Retention | First foreground | First whole images | Later foreground | Later whole images | First edit dispatches, regions + whole |
| --- | ---: | ---: | ---: | ---: | ---: |
| Current | 33 | 44 | 8 | 9 | 14 + 14 |
| Protect early and pending | 191 | 259 | 8 | 9 | 69 + 146 |
| Allow early release, protect pending | 28 | 85 | 8 | 9 | 2 + 146 |

The three ranges for the first whole images never overlapped. After zoom the last trim before the first change left 1,040 MiB with current retention, 843 MiB while protecting both sets of inputs and 894 MiB while allowing early release. The target was 896 MiB. In the last case both Fit images lost their shared processing inputs before the new request reached them. Each started from reduced sensor data. Both native regions still had linear RGB. No exposure change or pan reopened an original. All 39 captured images in the selection runs and all 51 native regions matched fresh renders byte for byte, including geometry.

### Which idle result goes first?

Repeat the two-photo zoom at 896 MiB. Hold eligibility fixed and vary only how the scheduler chooses among eligible buffers. Try scanning photos in working order, reversing that scan, looking at the next candidate from each photo and choosing the largest, or choosing the largest eligible allocation across all photos. Use actual capacity for the comparison. Keep the same release and recount logic. Rotate four launch orders within each row. Times are medians in ms to both whole images on the first exposure edit.

| Inputs protected | Working order | Reverse order | Largest of each photo's next candidate | Largest eligible |
| --- | ---: | ---: | ---: | ---: |
| Current retention | 43 | 44 | 43 | 44 |
| Early and pending | 255 | 189 | 21 | 20 |
| Pending, early releasable | 86 | 194 | 20 | 20 |

**Why it changed.** With early release allowed, both Fit photos lost a 12.3 MiB linear RGB input in the first order. Choosing by size gave up two 184 MiB native inputs after despeckling while keeping linear RGB for all four views. The four deliveries needed four dispatches instead of 148. Reaching the two foreground patches took 12 ms instead of 32. All four approaches used 65 dispatches for the later pan. With more memory at 1,536 MiB the original ordering already kept enough inputs for one dispatch per view. Check the result after release. One size-based trim took the app's count from 1,382 to 736 MiB, giving up considerably more than the shortage.

**Try the ranking on an eight-photo drag.** At 704 MiB both orders gave the same tradeoff. Protecting early inputs let Camera start with 93 dispatches instead of 221. In working order the first change reached all eight in 129 instead of 175 ms. Allowing release cut the final delay from 62 to 54 ms and raised feedback from 22 to 34 updates/s per photo. In a separate trace it ended with 457 versus 567 MiB held and averaged 4.6 versus 2.7 admitted jobs while busy. Later Camera changes took about 3.2 dispatches per photo either way. Universal needed exactly five, yet its update rate also rose from 27 to 39. Keeping the input of the active control can leave room to admit peers.

At 576 MiB the first Camera change reached everyone in 150 versus 275 ms with protection. Both options took about 63 ms for the final change. Choosing by size gave no consistent benefit during either drag study. Across both budgets 192 gestures drew all 1,536 final photo results together in their respective groups. All 128 separate endpoint readbacks matched.

**Test the apparent threshold.** The two whole RGB inputs were 12.3 MiB each and the two regions about 3.5 MiB each. Starting from 703 MiB, it looked as though another 32 MiB should keep all four. Add trials at 720 and 752 MiB. Allow early release and choose the largest eligible capacity first. Use the last observed trim before the first change and confirm actual bindings during the edit. Times are medians of four separate launches without tracing or image reads.

| Target, MiB | Held before change, MiB | RGB inputs reused | Dispatches for regions + whole images | Both regions, ms | Both whole images, ms |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 704 | 703 | 0 | 135 + 146 | 346 | 413 |
| 720 | 710 | 2 | 2 + 146 | 17 | 101 |
| 752 | 734 | 3 | 2 + 73 | 15 | 57 |
| 896 | 734 | 4 | 2 + 2 | 16 | 17 |
| 1,152 | 1,140 | 4 | 2 + 2 | 15 | 20 |

At 752 MiB all four inputs fit at first. The scheduler deferred the second whole image. After the first arrived the count reached 764 MiB. The normal trim dropped both whole RGB entries, recovering about 12 MiB. When the second image resumed it ran 72 dispatches. The same initial count at 896 MiB allowed both to finish in one dispatch each. Current retention reached both whole images in 44 ms at 704 MiB while holding 1,041 MiB before the change. Report latency with the actual holdings.

**Let go of idle edit inputs last.** A selected photo can still have a saved edit input after its executor has finished. During the regular trim, once earlier choices are exhausted, try releasing those inputs from idle selected sessions. Compare the largest allocation with the most recently edited session’s first eligible input. Keep sensor inputs and leave admission alone. Check six launch orders. All 198 whole images and regions in separate verification runs matched the fresh renderer.

| MiB | Keep saved inputs, ms | Release most recent first, ms | Release largest first, ms | MiB held on return to Fit, same order |
| ---: | ---: | ---: | ---: | --- |
| 704 | 479 | 1,481 | 1,477 | 911 / 707 / 707 |
| 752 | 108 | 205 | 226 | 912 / 719 / 720 |
| 896 | 48 | 48 | 47 | 915 / 732 / 732 |

Times sum the four exposure edits through delivery of both whole images. Holdings follow the subsequent pan and return to Fit. At 896 MiB both release rules dropped one idle 184 MiB result of despeckling after the pan. At 704 MiB they also dropped all four RGB inputs on every adjustment. Each repeat then ran 281 dispatches instead of four. A measured trim could still end 23 MiB above target. Exposing a releasable input answers what the scheduler can do. The next use determines what it costs.

**When should the regular trim release useful inputs?** Keep admission and device checks fixed. Try postponing the last two release steps while work is queued or admitted, while an image is waiting for the frontend to account for it, or while either applies. These steps release selected photos’ remaining optional inputs and then saved edit inputs. At 704 MiB, sums for the four edits were 1,449 ms with immediate trimming, 849 ms waiting for work, 68 ms waiting for delivery and 69 ms waiting for both. All 264 verification images matched. Waiting for work produced a fast first change but alternated four and 281 dispatches in the trace.

The two fastest choices let the recorded count after a trim exceed the target by 444–446 MiB, even though both ended at 700 MiB. At 896 MiB all choices needed four dispatches per change. Waiting for delivery raised the total from 50 to 69 ms and allowed about 250 MiB excess. Delaying release for the whole transfer made a soft budget behave like a much larger one. Check how far over target the application runs during interaction as well as where it settles.

**Narrow the delay.** Keep earlier releases active. During handoff, try raising the last two release thresholds by the incremental reservation for incoming textures, or for those textures and shared buffers. An already counted frame can add zero. A third option delays only the release of idle edit inputs until handoff completes. Use the previous immediate policy as a control in the same build. Rotate four orders. All 132 whole images and 132 regions matched in separate checks.

| Target, MiB | Immediate, ms | Extra textures, ms | Extra textures and buffers, ms | Delay idle inputs, ms | Largest excess after a trim with that delay, edits / pan, MiB |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 704 | 1,449 | 1,516 | 1,536 | 455 | 75 / 187 |
| 752 | 209 | 189 | 204 | 109 | 31 / 168 |
| 896 | 45 | 48 | 51 | 51 | 0 / 25 |

The two allowances saved no dispatches in the traces. At 704 MiB the delay still took 281 dispatches on the first change. The repeats dropped from 281 to four, with median whole-image delivery at 17 ms versus 347 ms. The immediate trim went up to 22 MiB over target during adjustment. After returning to Fit it held 705 MiB and the delay held 702 MiB. At 896 MiB both always took four dispatches. These excesses are samples after regular trims in separate traces. They measure neither physical residency nor every instant of the gesture. The test left admission and device checks unchanged.

### What if the next request ends the graph earlier?

Change Universal sharpening from 0.2 to 0.9 on the Merrill parking sign, then request `linear.base` without changing controls. Both experimental policies that copied pending names to the protection list panicked on this quarter-scale request. The current renderer passed. The shorter graph lacked a name carried over from the photograph. Looking up the saved version, testing current priority and walking required outputs all avoided that panic. All three also reproduced the schedules of the ordinary eight-photo edits across 1,927 plans each. Those edits never exposed the difference.

**A second failure concerns actual release.** In a protected native session at quarter scale, request `final` and `noise.edges` together as a view, change Texture Fine from 1 to 1.2, then request only the edges as an edit. Drop the delivered images and trim toward zero. In the unmodified renderer three earlier inputs totaling 31.4 MiB remained protected. Even with edits throughout, 13.5 MiB of unused `noise.tiles` survived. This is an engine request. The GUI pairs an output with its designated comparison input.

The [graph](../crates/foveonic/src/graph.rs) keeps all ports of a surviving node. Only one sibling may be required. On a request with no changed dependency, the [cache](../crates/foveonic/src/interactive.rs) carried the old restart inputs into the saved edit. A check during admission alone left that protection intact. In a separate check of 104 requests, using current priority would also have protected the same unrequested sibling in four cases. All 152 outputs matched fresh renders. Test both the decision and the holdings after release.

**Repeat, narrow and return.** Compare three changes against checking priority. Clear restart inputs on every unchanged request, carry forward only versions the current request needs, or also omit unrequested outputs from version resolution. Each choice returned the correct pixels for 240 outputs over 168 requests. After a trim, clearing all restart inputs made a subsequent sharpening edit execute 19 nodes instead of four. Both ways of keeping the relevant inputs preserved the four-node return. They changed what actually survived the trim in four histories. Three of those returns then ran more nodes. Omitting unrelated versions from resolution brought no further reduction in work.

**An unchanged request can be an admission retry.** Replay both eight-photo sequences at 896 MiB. After the first Camera sharpening change, five photos in the clear-all trial lost their restart inputs on a repeated preparation within the same edit. The next two changes ran 233 and 231 dispatches. Each other trial ran 33 and 33. Both ways of keeping the relevant inputs matched the priority trial’s execution, bindings and tick membership on all 28 group requests. All four trials matched all 224 photo results each. Preserve still-relevant inputs across repeated planning.

**Hold the previous display through handoff.** At native scale, follow the [GUI’s choice of edit or view](../crates/foveonic-gui/src/rendering/coordinator.rs). Compare `linear.sharpen` and its declared input twice, then inspect `color.rgb` alone. Keep the previous artifacts and textures until the new display is ready. Under a trim toward zero the unchanged renderer still protected 184,320,000 bytes of the earlier sharpening input after display replacement. Letting it go reduced the GPU count from 820 to 644 MiB and raised the cost of returning to that comparison from four to 90 dispatches. Without pressure, return still took four. A temporary comparison between two edits preserved the last edit’s input and took five dispatches on return. This exercised actual display textures through the engine API. It did not replay every retention decision of the GUI.

**Apply the budget throughout.** Keep the normal renderer’s selection policy. Compare the unchanged code with intersecting the saved priorities with the required outputs or rebuilding the saved set while preserving order. Apply 768, 896 or 1,536 MiB after each delivery, first during handoff with both displays and then after replacing the old one. In all three trials the comparison had already lost the 176 MiB input by the time the shorter request arrived. Going back took 90 dispatches. Inserting a comparison between two actual edits still took five on return. With a 768 MiB target the two displayed comparison images and their other holdings could remain over target by 446 MiB. A retention target is no guarantee of physical fit.

Each variant passed 44 cache, cancellation and failure checks. Each matched 60 fresh native outputs. The 15 previously displayed artifacts and textures per variant still matched their original hashes after a replacement arrived. Repeating without readbacks preserved GPU counts and dispatched work. Filtering still changed four forced trims in the earlier 104-request experiment. Treat this as an ownership distinction. These fixed-budget runs demonstrate no saving from filtering.

**Cancel a shorter request.** In a separate engine check, abandon a prepared request for an earlier output after the second sharpening edit. Trim toward zero and change sharpening again. The return took five dispatches as usual. Insert a successful repeat of the identical full request before the trim and the next edit took 76 instead of five. Both filters missed this. The earlier attempt influenced which inputs the next success saved. This uses a directly superseded execution and no displayed frames. Returning to a displayed image in the application can skip rendering altogether.

**Try a real temporary view.** The [existing Before test](../crates/foveonic-gui/src/rendering/worker/mod.rs) checks one exposure edit on return. Through the GUI worker on the RTX 3090, show the parking sign at quarter scale, edit twice, optionally show Camera Before, then make three more changes. Try 64, 96, 128, 192, 512 and 1,536 MiB per pool. Every later Universal sharpening change took five dispatches and every later exposure change took one with or without Before. No original reopened. The Before request itself cost 74 sharpening-sequence dispatches at 64 MiB versus seven at 128 MiB. All 132 captured results agreed across matching settings. Omitting readbacks left the work counts unchanged. The worker ran without a desktop window.

**Keep sibling identities available.** With the original initial selection, the priority and required-output filters passed all seven sibling tests. Omitting a sibling from version resolution broke [the test that reads one result while computing another](../crates/foveonic/src/render/execute.rs). A separate trial that changed initial selection charged the consumer with 1,024 bytes released instead of zero, even with filtering off. Apply demand to selection and retention. Keep the identities needed to test existing results.

**Force a return through the worker.** At native scale, request `tone.rgb` at sharpening amounts 0.2 and 0.9. Compare `linear.sharpen` to its input and return to the identical 0.9 edit. Then change to 0.6, 0.7 and 0.8. The worker test forced Speed and a fresh request at every step, dropping each display. At 896 MiB per pool, returning to 0.9 saved the sharpened result and released its 184,320,000-byte input. The next adjustment took 90 dispatches, 96 ms on the RTX 3090 and 291 ms on the RTX 3050. Skipping the comparison and repeat took five dispatches. These are medians of four blocks through worker delivery, with the same targets. At 1,536 MiB the difference in work disappeared.

The temporary view ended earlier in the graph. The exact identity of the completed tone result had expired, so requesting the identical edit created a new version. Comparing generation numbers from the last edit alone still took 90 dispatches. Keeping the identity of each requested result, which already links to its ancestors, preserved equality without holding additional pixel buffers. Two uses of that identity restored the five-dispatch return in about 15 ms on the 3090 and 30–31 ms on the 3050. One planned against the last completed edit. The other kept the old restart inputs only when committing the same results again. In the second trial planning and saving disagreed on which input mattered.

**Look two edits past a cancellation.** Repeat the quarter-scale superseded request with a trim before each later adjustment. Without an intervening repeat the original renderer took five dispatches and then 76. Preserving restart inputs at commit for identical requests still cost 76 on the second change. Planning against the last completed edit’s identities took five on each change, with and without the repeat. The two solutions had looked equivalent in the worker test. Each option passed 44 existing checks and matched fresh images on 56 deliveries during interruption testing and 152 outputs from 104 changes of requested roots. All four still saved the 31.4 MiB of earlier inputs after switching from two views to the first edit. No earlier completed edit existed in that case.

**Measure the cost of keeping an identity.** On Metal at native scale, keep old and new frames during handoff and trim to 896 MiB between requests. While the comparison was displayed, the extra charge for the saved identity and its parameters was 262,792 bytes on this file. The next sharpening change took five dispatches when planning from this identity, versus 91 in the original renderer. Change exposure on the way back instead. The saved input then served exposure, and returning to sharpening took 91 dispatches either way. Each variant matched 25 fresh outputs, including comparison inputs, and preserved three earlier displayed images and textures during handoff. Keeping a valid identity does not determine which control to favor next.

**Let the view planner choose.** Drive the [viewport planner](../crates/foveonic-gui/src/rendering/view_images.rs) and real worker together with one selected photo. Use native Fit, a Speed workspace, its [Quality override for inspection](../crates/foveonic-gui/src/rendering/quality.rs), the stored frames and their memory inventory. Return to `tone.rgb` before making the same three sharpening changes. Count through worker delivery, without drawing a window. On the 3090, at 896 MiB in each pool, median sums for those three changes over four blocks were as follows.

| Between the 0.9 edit and the next adjustment | Work on restoring 0.9 | Current dispatches | From the last completed edit | Current → trial, ms |
| --- | --- | --- | --- | ---: |
| Ask for the same image | Already held | 5, 5, 5 | 5, 5, 5 | 60 → 60 |
| Compare sharpening, change amount directly | No restore requested | 5, 5, 5 | 5, 5, 5 | 52 → 52 |
| Compare sharpening, then restore | Render the inspection | 90, 5, 5 | 5, 5, 5 | 138 → 52 |
| Camera Before, then restore | Already held | 5, 119, 5 | 5, 5, 5 | 184 → 63 |

After Camera Before the first change still used the sharpening input. The renderer then kept `repair.layers` and released that input. The second change took 139 ms versus 22 ms. At 1,536 MiB the Before difference disappeared. Restoring after comparison still cost 90 dispatches on the next change, where the forced Speed test had shown five. Timed runs, untimed readbacks and traces agreed on dispatched work. The 3050 made the same decisions. At 896 MiB the three changes totaled 370 → 109 ms after the comparison and 443 → 113 ms after Camera Before. Each GPU matched 208 primary readbacks across the four alternatives. These timings exclude the comparison itself and end before presentation.

**Check an ordinary photograph.** Use the same planner for `final`, with native Quality or quarter-scale Speed. Use Camera Before and return to the held photograph. At native Quality with 896 MiB per pool on the 3090 the next three changes took 5, 90 and 5 dispatches. After the first change the renderer kept `reconstruction.rgb` instead of the sharpening input. With the completed edit as the basis, each took five. The second change fell from 98 to 18 ms. The three together fell from 135 to 52 ms. Both paths took five per change at 1,536 MiB and in all quarter-scale runs at 96, 128 and 896 MiB. The 3050 reproduced the same dispatches, with 287 → 31 ms on the second native change and 364 → 96 ms for all three at 896 MiB. All 130 primary readbacks per GPU matched. Repeat the check in a desktop window before inferring a visible benefit across the application.

**Repeat a noise adjustment.** Independent review identified a cost of rebuilding priorities. Add an identical repeat to the [two-photo release check](../crates/foveonic/src/render/scheduler_test.rs). Call the admission release function directly with the same shortfall relative to each run’s holdings. This bypasses the decision to admit a group. The original kept a 2,872,800-byte input while the target had room. Exposure then ran one node. Planning against the completed edit dropped its priority because the input was already present. Under the same pressure, exposure ran 12 nodes. Without room both paths took 12. Every result matched a fresh render. Eligibility to keep a result and the need to calculate it answer different questions.

**Check the first edit too.** Treat every plan without a completed edit as an initial render. After switching from two views to the first edit this cleared 31.4 MiB of earlier inputs and kept 4.5 MiB of needed edge data. The rule also changed repeated planning before a first success. Each version failed three of 44 checks. One repeated sensor work after switching scale. Two planning tests selected different inputs, four instead of one for exposure after a texture adjustment and a different set of three for guided reconstruction. Offering already available inputs again on a repeat recovered the one-node exposure change and left those failures in place. Reject the broad initial-render shortcut.

**Separate priority from availability.** Keep the existing first-plan rule. On an unchanged request intersect the prior restart inputs with the outputs this request needs. Use the latest successful edit when available and the previous plan otherwise. Offer the input to tone even if it already exists. Compare doing that on every plan or only changing the rule for repeats.

Both versions passed all 44 checks, preserved the one-node exposure change with room and took 12 nodes without. Each matched all 152 outputs from the 104 requests, 56 interruption results, 25 native results and three earlier displays. With the completed edit as the basis, the two adjustments after interruption still took five dispatches each. Compared with current behavior, four forced trims retained fewer inputs. Three returns then ran extra nodes, 16 → 18, 1 → 16 and 4 → 19. Both versions ran the same number of nodes and held the same allocations across the 104 requests. Two of 534 recorded entries differed in priority. On two returns after inspection, always offering the input marked the same 11,520,000-byte `linear.edits` as preferred.

**Does that preference matter under pressure?** Use separate photo IDs for the same Merrill parking sign from the [scheduler tests](../crates/foveonic/src/render/scheduler_test.rs) on the 3090. Protect the selection and exclude UI holdings. Render two quarter-scale views, changing Texture Fine or sharpening on the second. With that setting request only `noise.edges` or `linear.base`, then restore the full request. Apply pressure before changing exposure. Compare the peer previews and final exposure result with fresh renders.

- Trimming one photo to 11 lower or unchanged targets per case matched retained roles, logical sizes, node counts and dispatch counts in all 22 pairs. Both choices remained 0.6–24.6 MiB over target on six Texture Fine pairs.
- Admit a 64 × 64 preview at one-eighth scale for another ID with a simulated device limit. Offer the tone input every time and the next exposure change needs one dispatch. Skip the extra preference for an already held input on a change and some exposure changes need five or 19 dispatches. In seven of 30 pairs, keeping that input left the peer forecast over the simulated limit where releasing it fit. Both rendered. The app allows a first job to try alone.
- Queue two previews. Lowering the simulated device limit around the sum of their forecasts ran them serially in all 30 pairs. The combined target also covers resident photos. Give the device room, include held storage and sweep the combined target from 128 MiB above to 64 MiB below that sum. In seven of 42 pairs the same priority changed whether both photos started together. Preferring the input saved work on return and deferred a preview. Preferring the 11,520,000-byte input reduced capacity eligible for release by 14,106,624 bytes. [Eligibility](../crates/foveonic/src/render/working_set.rs) gives an upper bound on actual release.

The sweeps vary the shortfall relative to each run’s holdings. Corresponding combined targets differed by at most 248 bytes. The paired sweep prepared and abandoned each peer once to obtain its forecast and checked pixels during delivery. It tests a scheduling decision.

**Time the tradeoff at fixed targets.** On the M1 Pro, queue both previews without a preliminary forecast run. Once both arrive, request exposure +0.25 on the first ID through the same scheduler. At seven of 34 combinations of target and prior edit, preferring the input admitted one preview in the first tick instead of two. Pick a target with that difference for each edit. Alternate the policies in eight pairs. Each value is the median paired change in ms when preferring the input. Positive means slower.

| Previous edit | Combined target | First preview | Both previews | Exposure alone | All three | Faster overall |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sharpening | 1,592 MiB | −79 | +10 | −3 | +7 | 2 of 8 |
| Texture Fine | 1,600 MiB | −88 | +10 | −18 | −8 | 5 of 8 |

At those two targets, the first preview arrived sooner and exposure took less time once requested in all 16 pairs. The full sequence took longer in nine of the pairs. The Texture Fine total changed sign with run order. At 1,664 MiB both policies ran both previews together and used one dispatch on return. Paired median total shifts there were −4 and −7 ms despite matching work. The exposure savings are repeatable. The totals give little reason to choose one fixed priority.

Each of 68 verification runs matched fresh pixels for both previews and the return. All 64 timed runs matched the verification work after excluding one readback submission per photo. This measures scheduler delivery for repeated IDs of one source. It omits the GUI’s held frames and regular trimming.

**Can a preference survive releasing its buffer?** Move selection from one working photo to a second. Use the Merrill parking sign at one-eighth scale for both. With the second protected, reduce the combined target in 256 KiB steps through the regular scheduler trim until the first photo gives up an edit input. Restore Automatic, reselect the first and render either a new change or its previous settings followed by a new change. Use the scheduler test’s roomy device limit. Drive rendering directly and check each return against fresh pixels.

After a Texture Fine adjustment, trimming released the 3,851,520-byte `noise.tiles` allocation. Returning to the identical edit took 16 nodes. The [release operation](../crates/foveonic/src/interactive.rs) also erased its generation from the successful edit’s restart set. Planning from that reduced set meant the next adjustment took 16 nodes again. Keeping that generation as part of the edit, with no guard on the old allocation, let the repeat save a new allocation. The next adjustment took 12 nodes, matching the original renderer. Going straight to new settings took 16 on every path. Exposure and sharpening showed no extra work even though the priority changed. All nine checked returns per alternative matched fresh outputs, and the trial preserving the preference passed the 44 existing checks and both release checks. A GUI can already have a frame on return. This experiment measures the path when rendering is requested.

### Do the costs carry over to discrete GPUs?

Repeat the [13 edits](#which-work-should-survive-an-edit) headlessly on Linux with all eight photos at quarter scale, using threshold zero for Universal. Set separate CPU and GPU targets of the stated size. Compare the original count and the single pass, holding current retention fixed. Four counterbalanced blocks measure time to the last texture handoff. The GPU can still be completing work. Measure through drain as a check. Observe the host cost of supplying storage in separate runs.

| GPU at 896 MiB per pool | Camera, ms | Universal, ms | Camera supply / creation, ms | Universal supply / creation, ms |
| --- | ---: | ---: | ---: | ---: |
| RTX 3090 | 656 → 409 | 989 → 522 | 9.8 / 5.7 | 8.4 / 4.8 |
| RTX 3050 | 1,131 → 680 | 1,662 → 963 | 15.3 / 7.1 | 11.5 / 5.9 |

Supply times use the single pass. Start at a storage request of at least 1 MiB and stop when the allocator has constructed the guard. Include reuse, any clearing submission and the time in device buffer creation. Report creation separately as part of that total. Uploads, uniforms, display textures and later device work are outside this clock. These measurements alone cannot predict the effect of replacing the recycler.

At 576, 896 and 1,536 MiB the single pass won all 24 blocks on each GPU. Of 624 edit pairs, 522 agreed on dispatches, submission count, starts, ticks, widest group, working GPU bytes and final overage. All 522 were faster. Across 336 paired requests per GPU including opening, two dispatch counts differed on the 3090 and eight on the 3050. On the 3050 the first return to Shadows in Camera at 896 MiB ran 349 versus 218 dispatches in every block. On the final Shadows change the single pass ran more dispatches in three blocks. Identical per-object charges do not guarantee identical live schedules.

**Find the first changed decision.** Repeat opening through the first return to Shadows six times. On the 3050 the [live GPU count](../crates/foveonic/src/gpu.rs) first differed during the previous Shadows change. At Saturation both runs forecast another 41 MiB for the same photo. One saw 917 MiB used and [cleared spare storage and waited](../crates/foveonic/src/render/scheduler.rs). The other saw 853 MiB used and continued under the 896 MiB limit. The slower run kept the same working GPU bytes at that check. Both supplied the same set of large allocations in a different order. On the next Saturation edit the slower run released retained work twice. The single pass kept 22 MiB more working data. The return to Shadows took 84 versus 39 ticks and 349 versus 218 dispatches in all six pairs.

Keep the single pass but repeat the old lookup, assert the counts match and discard its result. This restored the 349 dispatches in all six trials. Waiting for the GPU after every tick also brought both versions to 349. The 3090 saw 349 in all these controls. Timing can change the live supply reading even with equal charges. The trials leave the origin of the 64 MiB step unresolved. Use identical decision inputs to test arithmetic and measure the live outcome separately.

In separate launches check images after every request, including an assertion that the old and new counts agree. On each GPU, all 390 edited photos in the change checks differed from their previous images, including after display conversion. All 7,056 photo and texture results per GPU across the three studies matched the corresponding checks, including opening.

**Read only after the affected edit.** Reading every delivery can change the path. At 896 MiB on the 3050, checking every step took 349 dispatches on both sides of the first return to Shadows. Repeat each changed Camera case without that observation or the discarded lookup. Read back after the target edit finishes. Check both returns at 896 MiB and the sixth edit at 1,536 MiB. Repeat the last edit an additional 16 times per variant to cover infrequent work counts.

All 640 additional images and textures per GPU matched their earlier geometry and hashes. For each of the 80 affected timing runs across both devices at least one readback trial matched that edit’s dispatches, start attempts, ticks and widest group. For 78 the same trial also matched those measures, submissions, working GPU bytes and final overage from opening through that edit. Two last-edit runs on the 3050 differed in their earlier schedules and submission counts. These counters cannot establish identical execution order.

**Change the selection size.** At 896 MiB compare the same two counters at one, two, four and eight photos. Keep current retention and let the scheduler choose how many run together. For the 13 Universal edits the median paired savings were −0.3, 22, 60 and 480 ms on the 3090 and −0.2, 23, 76 and 691 ms on the 3050. All those Universal pairs ran the same number of dispatches. At eight photos some Camera pairs differed. The single pass won all four blocks for each selection of at least two on both controls and both devices.

At 576 MiB, after opening with current retention, the last trim still left 99–119 MiB over target. Every subsequent edit finished within target. The two alternatives that protected pending inputs met the target at opening too. These are retained amounts after trim. They leave peak residency, physical 4 GB behavior and Vulkan GPU saturation unmeasured.

**Release order.** At 576 MiB, protect pending inputs and allow early inputs to go. Choosing the largest eligible buffer cut Universal from 3,367 to 2,898 dispatches. All four blocks were faster on both GPUs. Camera went from 774 to 754 dispatches, yet took 406 versus 400 ms on the 3090 and 626 versus 619 ms on the 3050. This changed the choice within photos as well as the order across photos.

**Does Automatic change the answer?** Leave the scheduler preference unset. Verify the targets on each launch, 4 GiB of system memory and the reported GPU limit, about 19.7 GiB on the 3090 and 4.9 GiB on the 3050. Hold retention fixed. Use four paired blocks and the same 13 edits. Each entry compares median total handoff times in ms for the current count and the single pass, excluding opening.

| Photos | 3090 Camera | 3090 Universal | 3050 Camera | 3050 Universal |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 56.6 → 56.5 | 38.6 → 38.4 | 73.4 → 74.1 | 60.8 → 60.6 |
| 2 | 86.6 → 77.0 | 90.5 → 69.4 | 121.4 → 110.9 | 140.6 → 117.9 |
| 4 | 184.5 → 150.2 | 170.5 → 123.0 | 264.0 → 210.0 | 259.3 → 209.1 |
| 8 | 361.3 → 258.0 | 375.0 → 253.5 | 522.9 → 380.4 | 623.5 → 423.9 |

The single pass won all 48 paired multi-photo sequences across these GPUs, including through queue drain. One photo showed no consistent gain. All 832 paired edit intervals matched on dispatches, submissions, tick counts, starts, maximum width, working GPU bytes and final overage. The separate checks observed zero deferred starts during editing. The cost of inspecting memory matters even when everything fits. On each GPU 420 pairs of photo and texture results matched between counters. All 224 eight-photo results including opening also matched the 896 MiB check.

### What does recording cost during a drag?

Run the [native slider](#does-faster-bookkeeping-help-during-a-slider-drag) at Automatic on the M1 Pro. Keep the same binary, single metadata pass, current retention and per-photo handoff recorder. Counterbalance Off, Wall, GPU and Wall with the memory report across four blocks per control and size. Separately alternate GPU with and without the memory report at eight. All 432 drags in 144 launches matched the requested final setting and revision for all 1,824 photo deliveries. Measure to draw encoding. Verify pixels separately. Each cell shows Off, Wall and GPU in that order.

| Photos | Camera final draw, ms | Universal final draw, ms | Camera updates/s per photo | Universal updates/s per photo |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 30 / 23 / 30 | 30 / 29 / 36 | 77 / 78 / 72 | 64 / 63 / 54 |
| 2 | 35 / 39 / 55 | 22 / 22 / 39 | 52 / 48 / 37 | 62 / 64 / 51 |
| 4 | 47 / 43 / 55 | 33 / 30 / 47 | 43 / 47 / 30 | 59 / 59 / 37 |
| 8 | 45 / 45 / 62 | 42 / 41 / 74 | 47 / 43 / 28 | 43 / 41 / 24 |

At eight, GPU versus Off raised median paired delay by 24 ms and reduced update rate by 43%. GPU versus Wall added 21 ms and reduced the rate by 39%. Both measures moved in that direction in all eight pairs. Wall versus Off shifted final delay by −0.1 ms and reduced update rate by 7%, with fewer updates in every pair. Adding the memory report to Wall cost a further 6% in updates. Adding it to GPU had mixed results. Off medians from another run of the same binary and gestures differed by up to 8.2 ms. Treat small timing differences cautiously.

[Native timestamp collection](../crates/foveonic/src/gpu/diagnostics.rs) submits extra resolve and readback commands asynchronously. In the eight-photo launches, [those submissions](../crates/foveonic/src/gpu.rs) accounted for a median 43% of recorded submissions on Camera and 27% on Universal. The three Universal drags completed 840 graphs under Wall and 516 under GPU at the median. Each run sampled the same 800 ms pointer path at UI frames. In 18 of 24 paired eight-photo drags, Off and GPU sampled different intermediate values. Endpoints agreed within 0.00000018. Compare latency and feedback with recording off. Use Wall to explain scheduling and GPU to study individual kernels. These measurements include the same experimental handoff recorder throughout, so they cannot price that recorder.

**Where the delay occurred.** With eight Universal photos the last requested change took a median 34 ms to reach the GUI with recording off and 66 ms under GPU profiling. The time from that handoff to encoding the last draw stayed near 8 ms in both. Over an entire drag the GUI accepted a median 296 results with recording off and 172 under GPU profiling. This locates the difference before final drawing. It leaves the split between scheduling, GPU work and delivery open.

**Count progress from the gesture itself.** The [report](../scripts/profiling/interaction_latency.py) counts changed tasks between the first busy frame and one frame after the last busy frame. Fast tasks can arrive while the worker looks idle. Replay 2,357 forward and reversing drags from 877 launches of the same trial binary. The busy window missed 436 deliveries, 362 at the start and 74 at the end. This affected 124 of 529 single-photo drags and 22 of 478 pairs. The single-photo case used an experimental driver. Four and eight had no misses.

Moving only the start still missed deliveries in 51 photo sequences. Use the [frame](../crates/foveonic-gui/src/smoke/slider.rs) before the press as the starting state and follow task changes through settlement. The offline trial matched all 344,282 first draws in order by photo, task and revision. Release-to-final times stayed unchanged. The seven [existing tests](../scripts/profiling/test_interaction_latency.py) passed. Before changing the report, cover early and late deliveries while idle.

**Keep timestamps distinct.** Across the 432 drags at Automatic and 96 earlier drags at 896 MiB, frame snapshots showed all 86,612 changes of setting in draw order per photo. They put 877 changes before release that reached draw encoding just after it. At Automatic the snapshots understated final latency by a median 13 ms. Count progress over the whole gesture from snapshots. Measure delay to a draw at draw encoding.

In 64 earlier launches at 896 MiB with profiling off, half also disabled the experimental handoff recorder. With that recorder disabled and current retention, the single metadata pass raised the median rate per photo during motion from 16 to 42 updates/s on Camera and 19 to 44 on Universal, using frame snapshots. With it enabled the corresponding rates were 17 to 43 and 19 to 44. The launches ran in separate batches. The large metadata result survives this check. The launches cannot distinguish small recorder costs from variation between batches.

**Cross the recorder with the key count.** Compare the existing walk with the live index and owned private values together. Both use the single metadata pass. Rotate four launch orders with profiling Off on the M1 Pro. Take the median of three drags per launch, then the median paired change across four blocks each of Camera and Universal. Check the handoff recorder independently at eight photos on Automatic. With the recorder active all 46,172 task changes in 1,104 photo sequences appeared in frame order.

- At Automatic with one, two or four selected, the median change at each size stayed within 1 ms for the last draw and 1 update/s per photo during motion. Splitting by control, Camera at four lost a median 3.25 updates/s. At eight, the combined change added 2.5 updates/s per photo at Automatic and 3.3 at 896 MiB. Last draw came about 7 ms sooner at Automatic and 0.2 ms sooner at 896 MiB.
- With the recorder off, use the same frame snapshots to compare both counts. At eight on Automatic the improvement during motion persisted in every pair, about 5% with either recorder setting. The last frame arrived 4.4 ms later with recording off and 8.0 ms sooner with it on. This measures from the frame with the final setting to the first frame showing it on all eight. Turning the recorder on with the key count fixed shifted that delay by +8.0 ms with the walk and −0.2 ms with the index. The effect changes sign within about a frame. Keep the current keys while evaluating the larger memory decisions.
- At Automatic with the recorder on, run one drag in each of 16 separate launches. All 60 endpoints matched fresh renders at their own settings and geometry. In 26 paired photos the settings matched exactly and so did the images. Four Camera sharpening endpoints differed by one representable float step. Three of those pairs still matched. One differed on `rocks-and-tree-shadows`. One verification was postponed when a build started. Its rerun passed. All 96 timing launches passed the contention check.

### Can the diagnostic explain scheduled work?

The [trace reader](../scripts/profiling/checkpoint_trace.py) reported valid history with only two preparation graphs linked and 12 orphan graph IDs during switching or 16 during single zoom. The [scheduler](../crates/foveonic/src/render/scheduler.rs) begins the graph after host startup returns. Carrying task context into [preparation](../crates/foveonic/src/render/driver.rs) and emitting the existing graph header there linked all 14 and 18 graphs in the trial. Follow requested roots back to bound inputs and check version, allocation and generation. A value in the inventory alone proves no reuse.

**Count actual progress.** In 24 separate eight-photo traces across four budgets and three retention policies, 6,260 of 10,355 graphs completed. These counts include 192 direct executions during opening. Of the remaining 4,095, the next admission deferral on the same worker followed 4,094 before another preparation. The event lacks a graph ID, so this is a timing association. During a setup edit at 576 MiB one Camera attempt had already run an alias with zero GPU dispatches. The group came up 80,207 bytes short, the scheduler requeued that attempt and the replacement finished. A trace needs to distinguish work stopped before admission from work paused or restarted after a step.

**What can a retry reuse?** Group the 10,163 scheduled attempts by launch, task, revision, photo, cache and purpose. Separate the 192 opening attempts and 1,313 attempts during setup edits from the 8,658 during drags.

- During drags, 2,016 retries requested the same output indices. Of these, 290 saw fewer retained versions. Another 1,726 incomplete attempts had no later attempt for that request. Of 798 retried tasks that finished, 154 lost versions between the first and final attempts. None needed those missing versions again.
- During setup, three completed retries needed an exact version released after the first attempt. All three occurred on the first Universal Saturation edit. Another entry still held the same allocation and generation in each case.

At 576 MiB one request took seven attempts. The cache dropped `linear.edits-input` version 66 while `tonal-ranges.input` version 72 still held allocation 1774, generation 1. The final attempt produced version 66 again on allocation 2897. The alias issued no dispatches. The whole graph issued 130.

Follow requested roots back to seeded inputs in the recorded graphs. This reproduced the required outputs and executed nodes on all 6,068 completed scheduled graphs. If the three released versions had remained usable, the same traversal leaves 53 recorded dispatches downstream in each graph, compared with 122, 130 and 130 in total. This replay cannot establish latency or the effect on other requests. Extend the check across requests. Require the earlier version, recorded release, matching allocation and generation still held under another version, and the same scale and length. This found 44 cases, all in the 960 completed setup graphs. In 28, the executor forwarded the same buffer with zero upstream dispatches to save. The other 16 included the three retries. All 16 ran under current retention on the first Universal Saturation change. The traversal attributed 568 upstream dispatches to those paths. No case appeared in 4,916 completed drag graphs or in a separate 41,274 completed graphs at Automatic. Keep validity tied to the exact version even when several names share storage.

The [driver](../crates/foveonic/src/render/driver.rs) builds the recipe before the trial’s `graph.prepare_execution` event. The traces identify retries but cannot assign recipe time to each one. Test reusing immutable preparation for a queued request separately from resolving which inputs remain available. Include memory held by waiting requests and discard superseded work.

Of 4,916 completed photo renders during the drags, 3,901 had already been superseded when accepted. Every one of those 3,901 reached draw encoding under its original task and revision. Counting every superseded result as wasted work would discard much of the feedback the user wanted.

**Check both deliveries independently.** Zooming two photos can produce two foreground regions and two whole images per change. In three launches the diagnostic observer ran out of readback capacity. Limit it to four outstanding reads and rerun verification separately from timings. All 330 native regions and 330 whole images across 30 launches matched the ordinary renderer on byte length, geometry and digest. Each exposure change accounted for both kinds of result for both photos. This limit applies only to the test observer.

### Can a photo give up its sensor input?

Yes, if the host can supply the source again. Start with eight reduced photos from three families. Keep real display textures and a quarter-scale working grid. At each delivery, release selected idle graph guards. A later request that reaches a missing source asks the host to reopen that file and refresh its reduced input. The trial does that on its own, synchronously. Metadata, version identities, preparation, allocator spares and host textures can survive. A new full decode uses additional CPU memory. The application target measures held resources after trim, not a physical peak.

Across 13 [Universal edits](#which-work-should-survive-an-edit) at 576 MiB, keeping only sensor inputs took 10,653 dispatches and no reopens. Giving up all idle graph pixels took 14,631 dispatches and 104 reopens. Both produced the expected results. With one photo at 896 MiB, releasing the sensor alone needed no reopen. With two, changing and restoring white balance on just the first photo needed two. Across these policies, pressure choices and submission orders, 5,908 photo results including openings agreed on pixels and geometry. A subset also checked 1,008 half-float display textures across six policies. All 840 comparisons with the 168 controls matched.

### Which idle allocations should stay?

Compare four policies on the same eight photos at 576 MiB. The first three group aliases of an idle allocation within a photo. Release a group only when its cache guards account for every reader. Check actual holdings again after each release. The first two only release at the steady target. The third also releases to admit a waiting photo. The last drops sensor guards after delivery and uses the existing rules for everything else.

| Policy | 13 edits | Reopens | Dispatches | Edits running wider than one | GPU coverage |
|---|---:|---:|---:|---:|---:|
| Prefer to keep recent restart inputs, then release largest | 2.19 s | 4 | 3,067 | 1 | 38% |
| Release largest idle allocation | 4.15 s | 14 | 3,723 | 1 | 36% |
| Also release largest to run a peer | 9.05 s | 54 | 8,572 | 12 | 35% |
| Release every idle sensor | 1.99 s | 8 | 3,205 | 13 | 40% |

All four ended every edit within target. At the per-edit median the sensor policy spent 513 ms on the first shadows change and 714 ms on the first saturation change. It reopened three and five photos respectively. Preferring restart inputs spread the cost differently. Its slowest per-edit median was 492 ms. Forcing width repeatedly lost the inputs needed by subsequent edits. The first row differs from the second only by priority, which accounted for nearly two seconds here. Looking back to the nearest available parent when a restart input was absent changed no work in 112 requests across eight sequences. This preference used the most recently planned versions still marked as restart inputs. A deferred plan or inspection can replace those versions. It does not cover the [last successful edit requirement](#what-if-the-next-request-ends-the-graph-earlier).

### What changes when the prototypes run together?

This first trial included the [early handoff attempt](#when-can-the-scheduler-reuse-an-output) that later failed cache checks. The preceding retention table and the comparison below both used it. The trial combined four typed scratch declarations, the resolved output sizes, a single half-float display and the pressure experiment. Use one optimized Metal binary with the metadata counting change throughout. The earlier sizing rule learns physical output capacity. The alternative charges declared output bytes and accounts separately for what an allocation actually holds. Both retain the existing scheduler and allocator. Keeping the same retention policy isolates the combined sizing changes.

| Photos | Target | Existing retention and sizing | Prefer restart inputs | Also change sizing |
|---|---:|---:|---:|---:|
| 1 | 896 MiB | 138 ms | — | 146 ms |
| 2 | 896 MiB | 602 ms | — | 614 ms |
| 4 | 448 MiB | 966 ms | 905 ms | 905 ms |
| 8 | 576 MiB | 2,428 ms | 2,146 ms | 2,142 ms |
| 8 | 896 MiB | 1,694 ms | — | 1,561 ms |

Change and restore the first photo’s white balance with two photos at 896 MiB, four at 448 MiB and eight at 896 MiB. In the 8 at 576 MiB case keep white balance fixed. Existing retention finished those 13 changes between 28 and 44 MiB over target. The joined trial stayed within target. It cut dispatches from 5,284 to 3,067 while GPU coverage fell from 49% to 39%. Changing only sizing allowed wider work in four edits instead of one, with little effect on time. Bypassing memory learning while keeping the generic fallback took 2,203 ms. This comparison does not establish whether a complete set of declarations could replace learning.

Both tables report medians of four counterbalanced runs on M1 Pro. Sum each edit’s time to the last submitted display result. Exclude opening, shader readback, allocation logging and final drain. The two further instrumented runs measure GPU coverage as the union of Metal command-buffer intervals over elapsed time through drain. All 72 latency runs and 36 coverage runs completed. All uninstrumented runs matched the corresponding readback checks on dispatch count, width, starts and reopens for every action. One instrumented peer run dispatched 32 fewer kernels on its first detail change. Keep that difference in the recorded results.

**Where the time went matters.** At 896 MiB with eight photos, the median first Shadows change fell from 366 to 300 ms. The first Saturation change, which also changed one white balance, fell from 569 to 311 ms. Each of edits 4 through 13 took longer in every paired run. The last seven did the same 1,152 dispatches with no reopens. They took 397 versus 522 ms, with 159 versus 216 attempts to start work. The pressure experiment changed which guards could be released to admit a peer as well as which survived a trim. The totals alone do not pick a retention rule.

### Can declarations cover a whole edit?

Ask the port builder for the sizes on the resolved input grid, then consume the corresponding handles when running the operation. Derive the half-size gain grid and the conditional full-size plane for a crop in one place. Adaptive tone and tonal ranges can share that part. A table slot carries its element type and length even when the allocator already holds the upload. Keep the imperative decisions about how to run the kernels inside the node.

Count each completed photograph after opening. A render qualifies when the planner uses an explicit rule for every operation it needs. This includes existing size formulas and forwarding. The first trial covers Column, Ratio, Universal sharpening and local contrast, plus selected existing rules. The extended trial adds the gain operations, color grading, signed and unsigned responses, the crop copy and guide sizing. Both may use learning elsewhere.

| Sequence | First trial | Extended | Measured operations using the new slots in the extended trial |
|---|---:|---:|---:|
| 8 photos, 576 MiB, mixed sliders | 6 / 104 | 89 / 104 | 262 / 441 |
| 8 photos, 896 MiB, Universal Shadows | 0 / 104 | 98 / 104 | 172 / 250 |
| 8 photos, 896 MiB, Camera Exposure | 39 / 104 | 104 / 104 | 65 / 104 |
| 4 photos, 448 MiB, local contrast on one during the mixed edits | 4 / 52 | 49 / 52 | 122 / 184 |

None of the 28 opening renders in this table qualified. The trial starts with reduced inputs. Preparation has its own cost and no graph forecast in these logs. The measured operation counts exclude operations without a recorded run, including forwarding. One Merrill on its own already covered all 13 exposure changes with the existing tone rule. The extra slots earn their coverage where several families and operations contribute.

**Three different quantities.** In the first eight-photo mixed run, including opening, 120 measured operations used explicit sizes, 366 used learning and 34 used a generic estimate. All 120 matched the sum of logical requests. With the extended rules, 350 of 441 repeat operations matched explicit sizes exactly. Of these, 32 held more bytes at peak than they requested because the recycler supplied extra capacity. Elsewhere a shared table can cost less than its declared maximum. In the eight-photo exposure repeats, 39 tone hits and 22 code response hits avoided 26.25 MiB of uploads.

A sum can also exceed what overlaps. One TwoScaleNoise run requested 223,839,504 bytes, held 142,306,528 at its attributed peak and had a learned forecast of 124,017,280. Its underestimate was 18,289,248 bytes. In separate full and regional adaptive renders, the existing fit formula left out 1,456 bytes of uniforms in each request sum while still covering the observed peak. The fit formula predates the slots. Keep both checks, one for declared requests and another for the storage the allocator actually supplies.

### When can the scheduler reuse an output?

**Reproduce the failure at the public API.** Start a reduced Merrill job with the [stepped driver](../crates/foveonic/src/render/driver.rs) and mark a submission failed. Drop the job before its last step, supersede the next start and retry. A second case passes a different engine to finish, which rejects the call. Both retries consumed a new `linear.edits` allocation from the failed attempt. Explicit cancellation correctly distinguished successful progress from a failed submission. This reproduced against the original working renderer, with only the two test modules changed. Its 59 existing controls passed. The normal scheduler explicitly finishes its attempts. The failure marker proves reuse of unverified storage. It cannot establish whether a physical write was corrupted.

The first attempt hid new cache entries until success and removed selected cache hits from the planned set. That combination failed 21 existing checks. Some callers ran the graph directly, some tests seeded ready entries and some planning checks still needed to know that an earlier hit was selected. Keep the set of values needed alive distinct from the subset eligible for a new handoff.

| Who holds new results until retirement? | Consequence |
|---|---|
| Cache with a corrected readable prefix | Every entry point must settle successful writes. An abandoned suffix can survive until the next bind or trim. |
| Execution with a private list of pending entries | Dropping the job drops unpublished results. Inventory must follow the extra collection of guards. |
| Execution with publication as a last reader | The graph already knows which values to keep alive. At retirement move the selected fresh outputs of completed nodes into the cache in graph order. |

All three alternatives passed the three direct cases and 57 cache and graph controls. With the existing sizing policy the last-reader version passed 38 driver and recovery checks, including the three direct cases. An earlier combined trial had one inconclusive driver test. The driver let a deliberately stalled command finish. It aborted the command on a standalone rerun and the check passed.

The private list and last reader agreed on photo digests, working GPU bytes, start attempts, width and dispatches across eight sequences. In the eight-photo 576 MiB comparison the cache version made 435 starts and ran wider than one on four edits. Both executor versions made 445 starts and ran one at a time. All three did 3,067 dispatches and reopened four files. This verification run cannot rank their latency.

Publication as a last reader keeps selected outputs alive until the scheduler can take them. It uses the existing retirement check without a new GPU wait. The trial still uses the existing cache to decide what to select. Independent review identified a narrower boundary. Let the executor check retirement and move the selected values in order. The cache then needs no access to the other execution values or to the retirement result.

**Trim during a partial delivery.** Five live sequences made 83 trim calls while other photos were still executing. At 69 of those calls, outputs waiting for handoff added GPU capacity beyond the cache count. On opening with four photos delivered and four still active, this reached 181 MiB plus 50 MiB in other active buffers. The [admission check](../crates/foveonic/src/render/scheduler.rs) sees live execution storage. The between-delivery trim counts host and cached results. Repeating each case with pending outputs included, then with all active graph buffers included, changed no starts, dispatches, width, reopens, final working GPU bytes or photo digests. None of those differences in measured holdings crossed the steady target. A single inventory can answer both questions without needing to drop a live guard.

**A second route to reuse.** In the ordinary scheduler, change Shadows to upload a new 256 KiB tone table and mark its sole submission failed. The retry issued no new table upload. The [shared table cache](../crates/foveonic/src/gpu/context.rs) can return the destination as soon as the copy is staged. The failure marker cannot prove the copy itself failed. Disabling table reuse in the trial made the retry upload again. Keep this question separate from the graph output handoff.

### What does exact-size reuse cost?

The [recycler](../crates/foveonic/src/gpu/storage.rs) can satisfy a request with up to 50% extra capacity. With flexible matches, the extended trial underestimated five operations in the existing repeat sizing check. That trial added declarations, charged the requested output bytes and adjusted the display allowance. Tone and ImageRegion already took the explicit size path before reaching the learner. ImageRegion requested 46,080,000 bytes and held 53,910,528. The original sizing rules passed. Changing only the extended trial’s allocator to exact-size matches also passed, with or without consulting learned memory. This check concerns the capacity attributed to an operation. A buffer already resident in the pool does not require a second device allocation.

Change only the match rule in the earlier Linux single-pass experiment at Automatic. Alternate four paired timing blocks for one, two, four and eight photos. Measure storage in two separate runs per arm at one and eight. Include [creation and clearing](#do-the-costs-carry-over-to-discrete-gpus) for requests of at least 1 MiB. The table covers 13 edits after opening.

| Eight-photo sequence | New large allocations, flexible → exact | Supply time | Time to last result, summed |
|---|---:|---:|---:|
| RTX 3090 Universal | 231 → 305 | 7.79 → 9.19 ms | 251 → 254 ms |
| RTX 3050 Universal | 231 → 305 | 9.35 → 12.75 ms | 422 → 418 ms |
| RTX 3090 Camera | 141 → 184 | 6.64 → 8.61 ms | 264 → 262 ms |
| RTX 3050 Camera | 141 → 184 | 6.90 → 6.94 ms | 385 → 386 ms |

For one Universal photo exact matching created 10 large buffers versus 41. A generous match can consume the only buffer suitable for a later request. The large request sequences matched, as did dispatches, ticks, widest group, start attempts and 420 pairs of image and display digests on each GPU. Edit latency moved in both directions. The 3050 has 6 GB. The comparison isolates the allocator rule on discrete devices and leaves physical 4 GB limits open.


### How far can we get without memory learning?

Use [publication as a last reader](#when-can-the-scheduler-reuse-an-output) throughout. Keep the single metadata pass and the existing scheduler, including latency learning. The extended sizing rules use resolved plane sizes, additional declarations and the single half-float display requested by this host. Switch memory learning off separately. Uncovered operations can still use the generic estimate of three temporary bytes per output byte.

**Coverage.** On five mixed slider sequences with exact-size matches and memory learning off, explicit rules covered 13/13, 24/26 and 49/52 repeat photo renders at one, two and four photos. At eight they covered 95/104 at 576 MiB and 97/104 at 896 MiB. Those are 278 of 299 repeat renders and none of 23 openings. These are repeated selections of the same files. The count excludes source preparation. Which inputs remain resident changes which operations execute. The planner also chooses between multiple estimates for the same operation. At 576 MiB, keeping learning on and changing only flexible matching to exact matching raised coverage from 89 to 92 repeats, all three on edit 11. Turning learning off reached 95 with identical operation sequences on all 104 repeats. On three renders the planner had preferred learned estimates to existing formulas for Texture, StitchLayers, Color and ColorDq.

Of 1,174 measured repeat operations, 1,066 used explicit rules. Those rules covered every observed request and attributed peak in that group. The other 108 used generic estimates. For 16 the sum of requests exceeded the forecast. Only six exceeded it at peak. NoiseContext and LogReconstruct accounted for those misses, the largest 10 MiB. NoiseBase also ran over on opening. Twenty kinds of operation still used generic estimates across the five sequences. Prioritize the three with observed misses when testing whether the same declarations suffice. With exact matches, turning learning off increased the largest underestimate of a repeat operation from 48 bytes to 5.95 MiB at 576 MiB and from 2.88 to 10.00 MiB at 896 MiB. Coverage measures how many graph operations have explicit rules. These misses measure a separate risk. Neither tells us whether a device would refuse an allocation.

**Retention and sizing interact.** At 896 MiB, change white balance on one of the eight photos during the mixed edit. Compare the existing pressure decisions with keeping recent restart inputs first during trim and declining extra releases for width. Repeat the comparison under each sizing rule. The times sum 13 edits, excluding opening.

| Sizing | Existing pressure decisions | Prefer restart inputs | Last seven edits, existing → prefer |
|---|---:|---:|---:|
| Earlier | 1,647 ms | 1,553 ms | 398 → 521 ms |
| Extended | 1,467 ms | 1,541 ms | 393 → 527 ms |

Preferring restart inputs saved work on edits one and three. The other 11 edits were slower on every paired run under both sets of rules. On the last seven it ran one photo at a time and made 237 start attempts. Existing pressure decisions allowed several photos to run together and made 159 or 138 attempts. The dispatch count differed by at most one on those seven edits.

**Isolate matching, then learning.** Repeat the eight-photo comparisons with extended sizing, changing only the match rule and then only memory learning. Use existing pressure decisions at 896 MiB and prefer restart inputs at 576 MiB. The tighter case keeps white balance fixed. Compare across each row.

| Target | Flexible matching | Exact matching | Exact without memory learning | GPU coverage in the same order |
|---|---:|---:|---:|---|
| 896 MiB | 1,457 ms | 1,317 ms | 1,314 ms | 42%, 41%, 40% |
| 576 MiB | 2,149 ms | 1,873 ms | 1,895 ms | 38%, 41%, 42% |

Exact matching helped in every paired block here. At 576 MiB, returning to Saturation on edit 11 reopened two fewer sources. That change alone went from 431 to 141 ms, while edit nine went from 486 to 518 ms. At 576 MiB both exact runs made 443 start attempts, did 2,831 dispatches and reopened two files. At 896 MiB turning memory learning off cut dispatches on edit three from 602 to 567 but raised overall starts from 158 to 162. The timings include those changes in work. Paired latency differences went in both directions within each row. These trials support testing a simpler allocator and completing the declarations. They leave the learning decision open.

**Check other selections.** Compare earlier sizing with the combination of extended sizing, exact matches and no memory learning under existing pressure decisions. Totals went from 145 to 131 ms for one photo, 605 to 630 ms for two and 1,011 to 928 ms for four. The targets were 896, 896 and 448 MiB respectively. The two-photo case had the same 848 dispatches, 30 starts and two reopens. Three of four runs took longer. This comparison cannot isolate any one of the three changes.

**Check what we give up.** Three separate comparisons used the extended rules with flexible matching.

- Dropping sensor inputs after delivery at 576 MiB allowed wider work on all 13 edits. It took 2,805 ms and 12 reopens compared with 2,149 ms and four when preferring restart inputs. The [first trial](#which-idle-allocations-should-stay) made dropping inputs look faster in total. Several other things changed between trials.
- At 896 MiB, allow extra releases to run a waiting photo while still protecting the most recent restart inputs from that choice. Wider work rose from five edits to all 13. Reopens rose from two to 12 and the total from 1,459 to 2,478 ms. GPU coverage went from 40% to 39%. Dispatches rose from 2,794 to 4,061 even as start attempts fell from 404 to 167.
- Turning off shared and keyed table reuse in the eight-photo Camera Exposure run increased uploads from 61.5 to 87.75 MiB. Both runs did 208 dispatches. The median went from 362 to 380 ms with three of four pairs slower. Keep [upload validity](#when-can-the-scheduler-reuse-an-output) distinct from deciding whether a particular table is worth keeping.

**Checks.** The final M1 Pro run used 20 readback sequences with 1,764 photo results including openings. The controls agreed across alternatives on pixels and geometry. Across eight comparison groups all 88 uninstrumented runs and 44 separate Metal interval runs matched their own readback checks on dispatch counts, start attempts, widest group and reopens. Every repeated edit ended within its steady target. Use four counterbalanced timings and two interval runs per alternative. Sum the time to the last submitted display result for each edit, excluding opening and drain. GPU coverage measures the union of command-buffer intervals through drain. Compare only within a group. These tests use quarter-scale reduced input and a display texture. They cannot establish full-size limits or presentation latency.

## Simpler renderer tick

Start from the refactor checkout at 6beae1da with its pending changes. Keep the trial in a separate source tree. Give the app one configuration and put the comparison harness in two other builds. This is a combined comparison. Use the earlier individual trials to reason about causes.

- Count each camera property once per inventory. Reuse only exact-size spares. Request and grant now agree at the storage boundary. This says nothing about driver overhead.
- Consume a declared slot for each migrated scratch plane. Keep the existing formulas and the generic estimate where declarations are incomplete. Remove learned memory adjustments from admission. Keep latency learning.
- Have the executor hold selected new outputs through completion. Expose only successfully retired work to the scheduler. Clear cached uploads on failure so a serial retry uploads fresh data. Reuse of a still-pending upload by overlapping calls to the public API remains unverified.
- Check whether the remaining work fits. Let a waiting peer wait when running it would require dropping retained work. Keep normal pressure relief, retry and the existing selection of restart inputs. Recount after each release and stop when the inventory fits. Keep the checkout’s conservative display allowance.

Independent review found two scratch planes budgeted when Merrill column correction was off. A single optional correction now controls declaration and use. The same acquisition method returns the existing scratch type to every migrated caller. The isolated tests check the conditional size, count each inventory walk and verify that a deferred peer finishes.

**Combined comparison on M1 Pro.** Sum the time from each of 13 edits to the last submitted display result, excluding opening. Use quarter-scale reduced input and display textures. Each comparison uses two counterbalanced wall-time pairs and one separate pair for Metal command-buffer coverage through drain. Repeat the two-photo case with the order reversed after it slowed down. Report medians across all pairs. The two eight-photo cases also vary whether the first photo changes white balance. Compare within a row.

| Photos | Target | Checkout | Tick | Change | GPU coverage, checkout to tick |
|---|---:|---:|---:|---:|---:|
| 1 | 896 MiB | 140.4 ms | 139.7 ms | −0.5% | 50% to 43% |
| 2 | 896 MiB | 596.5 ms | 615.1 ms | +3.1% | 38% to 35% |
| 4 | 448 MiB | 1,150.3 ms | 903.5 ms | −21.5% | 35% to 35% |
| 8 | 576 MiB | 2,909.9 ms | 2,519.4 ms | −13.4% | 40% to 48% |
| 8 | 896 MiB | 2,330.2 ms | 1,545.3 ms | −33.7% | 31% to 39% |

The two-photo result was slower in three of four pairs. Both builds had 848 dispatches, 30 starts and two reopens. Keep this case visible at tock. At eight photos the work changed. Dispatches fell from 5,284 to 4,851 at 576 MiB and from 3,141 to 2,793 at 896 MiB. All 322 photo results matched across builds, including openings, and so did the 322 display textures. Each timing and coverage sequence matched its own readback on dispatches, starts, widest group and reopens. These runs give direction on the combination. They do not isolate one choice or time physical presentation.

**What still exceeds the target?** At 576 MiB the checkout was 28–44 MiB over after each edit. The tick met the steady target after every repeat in all five cases. Opening eight photos at 576 MiB still left 151 MiB over, down from 196 MiB. The tick held about 727 MiB in total after opening and 567 MiB after the first edit. The sensor charge stayed at 279 MiB. Check what the working set protects between requests separately from how the graph estimates scratch. The inventory after delivery cannot establish peak device memory or predict success on a physical 4 GB card.

**Checks.** The isolated app passed the foreground scopes smoke. All 892 unit tests and 149 focused GPU and original-file checks passed on the final trial source, including retirement, retry, trimming and peer admission. Formatting and scoped Clippy passed. Independent review also caught a fixture whose simulated image exceeded its device limit even after raising the preference. The broader run on the preceding trial had one failing peer test out of 284. The final focused set exercised that case with both speculative and edit jobs. A separate, earlier checkout gate passed 62 of 63 jobs and timed out on background scopes. The isolated smoke does not close that gate. Repeat the gate and compare with main before landing a production implementation.

## Production tock

The graph sizes requested outputs and scratch using the same branch decisions as execution. The allocator grants an exact size. The scheduler counts what remains live after each release and admits other photos only in the remaining space. Keep waiting work queued while the current group fits. Existing pressure relief for a lone foreground job and shortage recovery still apply. Memory observations diagnose gaps. Kernel timing still guides GPU work.

**Merrill challenged the node as well as the interface.** The old filter walked through multiple operations to decide which planes to allocate. One prepared branch now serves native, reduced and global requests. NoiseBase and NoiseContext share the local filter. On synthetic input, reserving all destinations versus those actually written cost 271,720 versus 224,728 bytes for native edges alone, 243,168 versus 216,240 for reduced edges and 24,096 versus 304 for a global seed. Both choices agreed when all outputs were required. The Metal check compares actual requests with declared bytes across 24 cases. It measures total requests, which can exceed simultaneous use.

**A zero is meaningful.** An active regional crop with neutral controls needs no scratch. An explicit declaration distinguishes that case from unmigrated operations. Fixed shader destinations still occupy storage when a request omits the result. Charge them from the resolved output slot. Only selected graph results reach a consumer.

**Publication follows the last reader.** The executor keeps selected results until submitted work succeeds. Cancellation can preserve completed steps. A staged table follows the same rule. In a public stepped-render reproduction on Metal, job A uploaded a 262,144-byte Shadows curve. Before A retired, B uploaded zero bytes and delivered despite A's injected submission failure. After the fix B supplies its own curve. Count pending tables as live graph storage. Only successful retirement makes them available to other graphs. This case used two photo IDs sharing a source. We have no evidence of a GUI occurrence.

**Scope.** Sixteen node implementations declare scratch. Unmigrated contracts and generic estimates remain. The generic allowance can miss image-sized work, including LogReconstruct. Start the next round with a measured miss and reconsider the node before widening the interface. Check repeated table requests such as Adaptive Tone Fit and Apply if cold uploads are material. Defer concurrency changes, retention ranking, the display allowance and validation on a physical 4 GB card. The app target is distinct from a driver refusal.

**Production versus tick on M1 Pro.** Repeat the same 13-edit sequences, excluding opening. Alternate run order in two pairs, with two more pairs for the two-photo case. Report the median time through the last display handoff. Record Metal command coverage separately. These small samples can flag regressions but cannot establish a speedup.

| Photos | Target | Tick | Production | GPU coverage, tick to production |
|---|---|---|---|---|
| 1 | 896 MiB | 136.1 ms | 138.2 ms | 47% to 41% |
| 2 | 896 MiB | 589.5 ms | 603.9 ms | 38% to 37% |
| 4 | 448 MiB | 907.9 ms | 895.8 ms | 36% to 37% |
| 8 | 576 MiB | 2,493.0 ms | 2,394.2 ms | 48% to 50% |
| 8 | 896 MiB | 1,572.5 ms | 1,536.6 ms | 42% to 42% |

Across opening and edits, all 322 image digests and all 322 texture checks matched. Every sequence kept the same dispatch count. The two-photo difference fell from 6.2% to 2.4% after the extra pairs, with each build ahead twice. All repeated edits met the target. Opening eight at 576 MiB left both builds 151 MiB over target. The group estimate still treats released bytes as an aggregate allowance. Exact physical reuse does not guarantee that every released allocation matches a future request.

**Review and checks.** Independent review found the overlapping upload and the need to count pending tables between steps. The integrated run passed 894 unit and 131 focused Metal checks. A standalone resize test then exposed a missing retirement in its test harness. Identical scales uploaded another 16,384 bytes. Running the storage and resize tests through successful submission and retirement restored the zero-upload hit. All 23 focused rechecks passed. The extra coverage uses the existing test harness and adds no benchmark cases to the maintained suite.

**Mac application checks.** Compare the production snapshot with main (`9c8c8e90`) in six trials per build, with separate memory trials. The eight-photo warm edit under pressure fell from 66.6 to 41.8 ms. Ordinary eight-photo edits measured 32.9 and 25.0 ms, a one-photo edit 16.7 ms for both and the two-photo drag 150.3 and 153.2 ms. The harness rated only the pressure edit an improvement. No peak memory change cleared its threshold. These results include earlier branch work.

Opening one photo and zooming the first of two photos took about 27 ms longer than main. Repeat both workflows against the branch before this work (`6beae1da`) with eight trials per build. Opening measured 277.8 and 273.3 ms. Zoom measured 339.7 and 345.1 ms. Both were within noise. Keep the opening and zoom differences visible when comparing the full branch.

The Mac change gate passed 62 of 63 jobs, including the browser, GPU and workspace checks. Background `smoke-scopes` timed out at 600 seconds. An isolated background retry stopped after the waveform step and timed out at 60 seconds. The same release binary and input passed the foreground check. The background case remains unresolved. Workspace Clippy, formatting, document generation and index tests passed.

**Remaining limits.** Missing estimates are still handled inconsistently in the existing solo and group paths. The [scheduling requirement](../docs/specs/render-scheduling.md#admission-and-width) calls for rejecting the incomplete job. No valid request in these runs hit that case. Check reachability before adding recovery code. The tests here cover the Mac and the browser job in the change gate. Recheck discrete hardware and the full release matrix before release.

## Scratch migration

Start with the operations for which a bad estimate could change a real decision. Compare with the previous tranche on the same inputs. Use the [node memory checks](../docs/architecture/node-memory.md) before counting a declaration. Revisit each old allocation when it makes that declaration awkward.

### Inventory after the first group

Count variants in [Operation](../crates/foveonic/src/graph/operation.rs), including both code responses served by one implementation. Of 117 variants, 30 declare scratch, 14 have a [separate formula](../crates/foveonic/src/render/allocation.rs) for at least one path and 67 have neither. Account separately for three inputs (Source, SourcePhaseCells and RenderedInput) and three aliases (ImageAlias, LinearCodeBase and LinearCodeRgb). These six need a check on ownership and lifetime. They do not each imply a new allocation.

| Remaining work | Variants | What to check |
|---|---:|---|
| Generic estimates seen in the mixed edit runs | 7 | TwoScaleNoise, Banding, Despeckle, Highlights, Pattern, RangeReconstruct and RootDetail. Start with TwoScaleNoise. |
| Other operations without declarations or a formula | 60 | Exercise preparation, monochrome, inspection and optional controls with focused inputs. Include operations seen only in runs without estimates. |
| Separate formulas | 14 | Replace each as its node moves. Check partial outputs and stage-dependent formulas such as DirectionalBanding before removing them. |

The [TwoScaleNoise tick](#twoscalenoise-tick) tested direct declarations and workspace reuse on both grids and both filter paths. See the [tock](#twoscalenoise-tock) for the updated counts.

**Alias follow-up.** A second inspection name can refer to the same pixels. The [earlier trial](./self-contained-nodes.md#peer-outputs-and-inspection-roles) removed 30 of 41 ImageAlias executions with matching views on twelve inspection requests. Folding unlike views changed the visible crop. Revisit name-only operations separately from changes to framing, color interpretation and picker context. Keep the underlying allocation live through its last reader in either case.

One example to investigate is the [brightness input](../crates/foveonic/src/render/recipes/linear_edits.rs). The recipe creates `brightness.input` and retains it. [Inspection](../crates/foveonic/src/inspection.rs) separately maps `linear.brightness` back to that name. Test whether the declared edge can answer the comparison directly. Check that the UI can discover availability before a render, that the retained result is still reused and that the difference uses the correct input and units when a node has multiple inputs.

### First group

Migrated 13 operations. Compare the largest estimate and largest measured charge for each kind in MiB. The Mac runs opened and edited four photos at 448 MiB and eight at 576 and 896 MiB using quarter-scale inputs from all three families. The charge counts the node's outputs and temporary storage, excluding existing inputs. Different requests can set the two maxima.

| Operation | Previous estimate | New estimate | New peak |
|---|---:|---:|---:|
| LogReconstruct | 14.19 | 24.88 | 20.15 |
| BlueGuidedReconstruct | 124.03 | 38.89 | 38.89 |
| RawColorBlend | 93.02 | 46.54 | 46.54 |
| WaveletContrast | 93.02 | 40.76 | 40.76 |
| SectorColor, PackedLab and ResidualRgb, each | 93.02 | 23.26 | 23.26 |
| CodeCrop | 56.11 | 14.03 | 14.03 |
| FixedPointColor | 28.39 | 7.10 | 7.10 |
| ChromaSmooth | 14.19 | 7.10 | 7.10 |
| CodeChromaSmooth | 10.69 | 8.03 | 8.03 |

FixedPointCalibration ran during preparation without a paired estimate. ResidualDetail was absent from these runs. Both have focused GPU checks. Across the mixed runs, all 280 photo results matched the previous tranche exactly. No paired node exceeded its estimate in 1,407 executions. The initial 36 focused Metal checks passed.

LogReconstruct was the only underestimate observed before this group. It reached 21.33 MiB. A direct port declared 28.43 MiB. Reusing one workspace for both edge estimates and accumulating their maximum into one zeroed guide reduced the declaration to 24.88 MiB and removed the combine dispatch. Both trials reached 20.15 MiB. Early release explains why the declared sum can exceed the measured peak.

**Repeated edits.** Compare the first group with `da45c255` on M1 Pro using the [production tock](#production-tock) workload. All 322 photo digests and 322 display textures matched. The table gives median elapsed time for 13 edits after opening, with two pairs per case in opposite orders. Use these as a regression screen. The GPU coverage figures come from separate timed command buffers.

| Photos | Target | Before | After | GPU coverage |
|---|---|---:|---:|---|
| 1 | 896 MiB | 139.8 ms | 129.5 ms | 44% to 45% |
| 2 | 896 MiB | 592.4 ms | 595.2 ms | 34% to 37% |
| 4 | 448 MiB | 932.7 ms | 862.7 ms | 36% to 33% |
| 8 | 576 MiB | 2,400.5 ms | 2,267.3 ms | 49% to 47% |
| 8 | 896 MiB | 1,599.7 ms | 1,541.7 ms | 42% to 40% |

Two independent reviews found no blocker. For later optimization, try unspecified initial contents on fully written planes in the bilateral filters, RawColorBlend and LogReconstruct. Verify dirty reuse and count submissions. The accumulated guide and the first RGB transpose in LogReconstruct rely on zeros.

**Validation.** The production test build passed 894 unit tests and 164 focused GPU and original-file checks. Formatting, workspace Clippy, document generation and 12 index tests passed. The Mac change gate passed 62 of 63 jobs on snapshot `74ffe49d`. Background `smoke-scopes` timed out at 600 seconds again. The foreground rerun passed with the same binary (SHA-256 prefix `fb59ab8886`). The background failure remains open.

**Application comparison.** Six trials per build against main (`9c8c8e90`) on the same Mac with separate memory measurements. Four of five workflows reused the coordinator's cached baseline. Under memory pressure, eight-photo warm edits took 66.7 ms on main and 41.8 ms here, the same time as the previous tranche. The other four workflows and all five peak memory results were within the comparison's noise thresholds. Opening one photo took 20.6 ms longer and zooming the first of two photos took 27.2 ms longer than main. Both differences were also present in the previous comparison. Discrete GPU and release checks remain outstanding.

### TwoScaleNoise tick

Investigated at `98c59079` on M1 Pro. The prototypes were disposable. The scheduling policy stayed fixed.

**What must survive?** The Quattro filter returns denoised RGB and a second RGB image after applying and reversing white balance. Rounding changes some samples in that second image. It has a real reader in the camera pipeline and can also be inspected separately. Only the denoised output needs the full and half-scale filters. Below ISO 400 the node blends using brightness protection. At ISO 400 and above it runs two-axis guided means on both grids before blending. Long exposure also affects the parameters.

**What did the declarations expose?** Compare three approaches on 1,728 × 1,176 cells. MiB below cover the requested outputs and all temporary destinations. The existing input is already live. The direct and reuse estimates are the sums of actual requests. Early releases and recycling reduce the simultaneous charge. In-flight work can delay the transfer of a charge even after a guard drops.

| Path | Current estimate | Direct declaration | Reused workspace | Observed peak across trials |
|---|---:|---:|---:|---:|
| Brightness protection | 186.05 | 213.47 | 161.14 | 118–138 |
| Adaptive | 186.05 | 370.45 | 211.54 | 134–140 |
| Source alone, either path | 93.02 | Same as both outputs | 46.51 with filtering skipped | 46.51 with filtering skipped |

- Directly naming the existing allocations matched the total bytes requested. It charged every stage independently, including storage already released before a later stage began.
- After applying gain, use the eventual source output at full scale and the consumed input at half scale for color conversion. Reverse gain into those destinations once their conversion results have had their last read. Use the full balanced plane again for the upsampled candidate. This removes 27 bytes per full-grid cell from the sum.
- In the adaptive passes, write horizontal RGB into the balanced plane, then vertical RGB back into the input. Use one forward workspace for both axes and write the second guide transpose back into the original guide. This removes another 55 bytes per full-grid cell across both scales. The warm adaptive probe fell from 45 to 36 submissions at the same 27 dispatches.
- Make filtering conditional on the RGB port. A source-only request needs just the two gain dispatches. The other prototypes ran all 21 or 27. When only RGB is requested, the filter still needs the source plane internally. Count it once.

**A reachable underestimate.** Run a first-use plan and measure the node with a GPU memory window for each output subset of `dp2-quattro.x3f` at quarter scale, Sunlight, Standard, default reconstruction. The same test failed twice on the branch and passed with reuse and conditional filtering. These are node figures before graph headroom. All four delivered images matched exactly.

| Request | Branch plan / peak, MiB | Prototype plan / peak, MiB | Dispatches |
|---|---:|---:|---:|
| `noise.rgb` | 93.02 / 118.27 | 161.14 / 118.27 | 21 to 21 |
| `noise.source-after` | 93.02 / 135.71 | 46.51 / 46.51 | 21 to 2 |
| Both | 186.05 / 135.71 | 161.14 / 129.90 | 21 to 21 |

The generic allowance tracks requested output bytes. Asking for one output halved the estimate while the branch still ran the entire filter. The [inspection and sibling cache tests](../crates/foveonic/src/render/execute.rs) now cover these requests. In future groups, compare the actual plan with the peak on each reachable subset that changes demand. A full render alone missed both failures.

**Does the estimate change admission?** Both original Quattro photos exercised ISO 100. In all 13 measured runs of the node across the initial four workloads, it set the graph estimate. With headroom, that estimate was 204.65 MiB on the branch, 234.82 MiB with direct declarations and 177.26 MiB with reuse. Each graph also had 18.70 MiB of delivery storage.

| App target | Photos admitted together on opening, current | Direct | Reuse |
|---|---:|---:|---:|
| 576 or 640 MiB | 1 | 1 | 1 |
| 704 MiB | 1 | 1 | 2 |
| 768 MiB | 2 | 1 | 2 |
| 832 or 896 MiB | 2 | 2 | 2 |

**Latency.** Opening two photos at 704 MiB took 21 scheduler ticks with one admitted and 11 with two. The first three runs per build gave 163.5 ms on the branch and 190.2 ms with reuse. A second four-run comparison gave 170.7 ms on the branch, 163.2 ms with reuse and conditional filtering, and 167.4 ms with that same prototype limited to one active photo. At 768 MiB those medians were 167.1, 169.2 and 157.9 ms. Wider admission did not reliably improve latency. Keep scheduling separate.

The one-, four- and eight-photo screens used two pairs each. The 13 edits after opening took 173, 900 and 2,343 ms on the branch and 181, 901 and 2,463 ms with reuse. Separate GPU coverage for those edits went from 47% to 48%, 37% to 34% and 48% to 48%. The repeat at eight photos with conditional filtering took 2,426 ms on the branch and 2,397 ms on the prototype. These are short screens with substantial variation. Repeat against the clean implementation.

**Checks.** Each prototype matched all 224 photo digests in the initial four workloads. The direct and reuse trials matched a further 112 each in the budget sweep. The existing partial-cache check passed with either sibling retained and in either order. In 24 isolated probes per trial the declarations matched all requested storage, uniform and upload bytes. Check total charge in these probes because output publication happens later. Adaptive tests used generated input with the camera's own parameter preparation. Independent review identified little variation in the guide weights on the random input. Repeat with a low-contrast ramp and a step at 68 × 44 and 1,728 × 1,176. The 24 additional comparisons matched on requested pixels and declared bytes for ISO 100, 400 and 800, the last with long exposure.

**Review and proposed synthesis.** Independent review found no blocker. Share one gain and undo path, and make only the filter work optional. The prototype duplicated the gain calls and created a local trait to write either output or scratch. [Merrill reconstruction](../crates/foveonic/src/nodes/color/reconstruction.rs) already uses the same read and write interface in `FilterTarget`. Test sharing that small interface. Keep the ordering inside the node. No new scheduler or lifetime description was needed. Check the result against the existing partial-output and gain tests, the memory and pixel probes and matched timing before landing.

### TwoScaleNoise tock

[TwoScaleNoise](../crates/foveonic/src/nodes/color/two_scale_noise.rs) declares the gain round trip once. Only the RGB request adds the two-scale filter. The restored source is always written because the RGB path reads it too. Merrill and Quattro share [FilterTarget](../crates/foveonic/src/nodes/color/mod.rs) so the filter can borrow either a temporary plane or an eventual output. No scheduler, estimator, shader or cache change.

**What carried over?** The 24 isolated probes matched the requested pixels on `98c59079` and the declared byte totals matched the requests. Source alone took two dispatches and peaked at 46.51 MiB at 1,728 × 1,176. With RGB, the declarations totalled 161.14 MiB for brightness protection and 211.54 MiB for adaptive filtering. The [original-photo test](../crates/foveonic/src/render/execute.rs) checks that the plan covers the measured peak for each output combination. Both Quattro inputs in the mixed runs were ISO 100. Independent review found that the initial [generated test](../crates/foveonic/src/nodes/color/two_scale_noise_test.rs) let the noise threshold grow above the step. A constant variance now places the threshold between the ramp and the step. The corrected test passed on Metal.

**Photographs.** All 280 photo digests matched `98c59079` in the four original workloads and two additional budgets. A separate local trial used `dp3-quattro-iso800.x3f` (SHA-256 `5fb148e76631d7dea8a6de678dd1ef0de3168838dc20d4eb6ca0753000f424ed`) as the single Quattro input at quarter scale and 896 MiB. The trace confirmed adaptive filtering. All 14 digests matched. Both builds peaked at 133.72 MiB in the node. The estimate rose from 186.05 to 211.54 MiB. This local original lacks a reproducible public source. Keep it out of maintained acceptance.

**Mac timing against `98c59079`.** Medians in ms for opening and for the total of the next 13 changes. Rotate build order and measure GPU coverage for the changes separately. The three slower groups in the first four pairs got six further pairs.

| Photos | Target in MiB | Pairs | Opening before → after | Changes before → after | GPU coverage |
|---|---:|---:|---:|---:|---:|
| 1 | 576 | 4 | 80.7 → 79.9 | 178.8 → 181.6 | 47% → 50% |
| 2 | 704 | 10 | 168.4 → 203.8 | 325.1 → 342.6 | 50% → 47% |
| 2 | 768 | 4 | 163.1 → 154.5 | 316.5 → 302.9 | 50% → 49% |
| 4 | 448 | 10 | 317.1 → 325.9 | 894.7 → 918.8 | 36% → 38% |
| 8 | 576 | 10 | 580.9 → 588.8 | 2,390.0 → 2,366.2 | 49% → 49% |

Opening at 704 MiB changed from one photo at a time to two together, 21 ticks to 11. Eight of ten pairs were slower. Both builds executed the same 618 dispatches over 123 ticks for the subsequent changes. TwoScaleNoise only ran during opening. A second session tested all six orderings of three configurations to isolate width. Opening took 116.0 ms before, 109.3 ms after and 110.0 ms after with just one active photo. The next 13 changes took 206.7, 188.4 and 189.9 ms. Absolute timings shifted substantially between sessions. The slowdown did not repeat and the one-photo cap made little difference within the second session. Retain the 704 MiB case for scheduling work. Four-photo edits also ran slower in eight pairs, with unchanged ticks and dispatch counts. Keep watching that case.

**App comparison.** Six trials against main (`9c8c8e90`) on M1 Pro with separate memory trials. All five memory comparisons were within noise. Under pressure, eight-photo warm edits took 66.5 ms on main and 41.7 ms here. The initial comparison flagged zooming the first of two photos at 313.8 → 341.7 ms. The preceding tranche measured 341.0 ms. Eight fresh trials per build gave 314.7 → 335.8 ms, within the suite threshold. Keep this recurring branch gap open alongside the 21 ms difference opening a single photo.

**Validation.** Independent review found no production blocker. The library passed 894 unit tests and 88 focused GPU and original-file checks, including the local ISO 800 portrait check outside the maintained gate. The first GUI invocation omitted the dedicated Quattro argument and left that job unverified. With the argument supplied, the foreground Quattro monochrome, inspection and scopes checks passed on snapshot `b867a77b`. The full change gate, discrete GPUs and release checks were outside this focused pass.

**Remaining work.** Of 117 variants, 31 declare scratch, 14 use separate formulas, 66 use generic estimates and six are inputs or aliases. The six generic estimates still seen in the mixed edit sequences are Banding, Despeckle, Highlights, Pattern, RangeReconstruct and RootDetail. In each case check whether an output subset can remove work before declaring storage.

### Multiple-output memory tick

At `9ea0fe3a`, all six remaining generic estimates seen during mixed edits covered the measured peaks. Three operations have multiple outputs. Test the [first plan for each output subset](../crates/foveonic/src/render/execute.rs) using the camera's default white balance and color mode, color reconstruction, native and quarter scale. Read back every requested buffer and compare its digest to the same request on the branch. The estimates below include the node's outputs and scratch, excluding the existing input and graph headroom.

**Where full edits missed real demand.** On both SD14 and DP1, asking for the detail signal alone reduced the generic forecast but still ran the complete RGB path. On the Merrill parking sign, requesting the ratio still needed a tile buffer before projection. Six of 24 first plans missed the peak. None of those six requested both public outputs.

**RootDetail.** A direct declaration counted both outputs and both temporary planes even when only one output was requested. It matched the measured peaks across 15 operations in mixed edits. Separate RGB and mono kernels skip the sibling on inspection, but add a dispatch and a second source read when both outputs are requested. The four- and eight-photo sequences ran two and thirteen extra dispatches respectively. Keeping a joint entry alongside the individual ones preserved the normal three dispatches. Share the scalar arithmetic and source loads among those entries.

**Pattern.** Copy the original ratio into the tile destination and permute there. The final blend reads and writes only the current index in that destination. Store selected pixels as 4095 and the rest as zero, so projection can read the selection plane directly. Line counts test for nonzero values. This removes a mask conversion dispatch and a plane. Ratio-only requests still charge the tiles once even though only the projection is published. Native ratio and mask together requested 430.78 MiB before and 274.07 MiB after. These sums include storage that can be released between passes.

**Banding.** The old planner knew about row-only requests. Instead, select patch rows and count columns at declaration time. Materialize the fitting matrices, individual patches and contribution links only on execution. One uniform covers fitting and application. Keep each batch's uniform slot alongside its geometry when cleaning this up. On native requests with the image, the measured peak varied between 204.86 and 388.93 MiB depending on overlap. The declaration covers both. The fitting work alone justifies a large reservation even when returning a small table.

**Independent review** identified another reusable plane. In the last detail pass the neighbours come exclusively from the first pass. Each invocation reads only its own mono sample. Using the eventual detail output for mono saves four bytes per cell. The odd-sized test reused 1,060,116 dirty bytes, preserved the zero border and matched the joint result. The [cached sibling checks](../crates/foveonic/src/render/execute.rs) covered both orders, including the internal ratio tiles paired with the projected ratio.

| Native request | Previous plan / peak, MiB | Reuse plan / peak, MiB | Dispatches |
|---|---:|---:|---:|
| SD14 RGB | 220.50 / 110.50 | 55.38 / 55.38 | 3 → 1 |
| SD14 detail | 73.50 / 110.50 | 37.00 / 37.00 | 3 → 3 |
| SD14 both | 294.00 / 110.50 | 92.13 / 92.13 | 3 → 3 |
| Merrill ratio | 234.38 / 293.83 | 215.47 / 215.47 | 7 → 7 |
| Merrill mask | 234.38 / 215.31 | 136.95 / 136.95 | 3 → 2 |
| Merrill offsets | 552.28 / 204.86 | 204.86 / 204.86 | 11 → 11 |
| Merrill offsets and image | 736.51 / 388.93 | 388.93 / 388.93 | 12 → 12 |

**Checks.** Both combined prototypes matched every requested pixel digest in 24 original-file cases. Declarations equalled total requests and covered each measured peak. The first standalone probe omitted camera-specific presets. Only the corrected runs count here. The direct declaration and separate-kernel prototypes were checked against the Classic fixtures and mixed edits. The separate-kernel prototype has no standalone original-file subset comparison. Regenerate shader bindings after switching between disposable copies sharing a build directory. Preserved modification times led to compile errors against the preceding shader interfaces.

Each of the four alternatives matched all 168 photo digests over opening and 13 changes at four and eight photos. The shared-plane version passed 21 selected unit checks, 14 focused GPU checks including the subset probe, and seven further regional, original and cache checks on M1 Pro. Keep the nonzero row-bias fixture in addition to testing how many patch sizes execute. When counting graph operations, end the memory trace before starting unrelated focused checks.

**Timing screen.** M1 Pro, quarter scale, rotating build order. Compare the branch to the shared-plane version. Medians in ms cover opening and the sum of the next 13 changes. GPU coverage for those changes comes from a separate run. Repeat the initially slower four-photo screen with six extra pairs.

| Photos | Target in MiB | Pairs | Opening before → after | Changes before → after | GPU coverage |
|---|---:|---:|---:|---:|---:|
| 1 Classic | 576 | 5 | 35.7 → 35.1 | 122.0 → 122.9 | 24% → 23% |
| 2 Merrill | 704 | 4 | 170.0 → 160.0 | 242.0 → 229.5 | 55% → 55% |
| 4 mixed | 448 | 10 | 321.2 → 328.4 | 897.2 → 896.0 | 38% → 38% |
| 8 mixed | 576 | 4 | 559.0 → 541.8 | 2,309.7 → 2,314.5 | 52% → 51% |

At four and eight photos, opening width, tick counts, dispatch counts and deferrals matched the branch. The four-photo opening difference fell from 15.4 to 7.2 ms with repeats. The single Classic edit sequence took 122.6 ms with direct declarations, 122.7 ms with separate kernels and 122.6 ms with the joint kernel before plane reuse. The reason to keep the joint entry is to avoid extra work for ordinary edits. No clear timing winner emerged. Compare the clean implementation again before landing.

**Synthesis to review.** Keep the normal joint kernel, individual kernels and detail destination reuse. For Pattern keep the in-place blend and project the selection plane directly. For Banding keep the cheap patch layout and remove the planner exception. Preserve first-plan tests for the two observed misses. Group declarations by work that runs together. Exercise each output subset and both cached orders before counting these operations as migrated. Leave the scheduler alone. Despeckle, Highlights and RangeReconstruct are the other three generic estimates from mixed edits.

### Multiple-output memory tock

Use the requested ports to decide which work to run and which storage to declare. Keep the existing executor, scheduler and slot types.

- [RootDetail](../crates/foveonic/src/nodes/finish/root_detail.rs) shares the sampling math across three entries. The joint entry reads the source once. RGB alone skips filtering. Detail starts with mono in the destination and uses one scratch plane between filter passes.
- [Pattern](../crates/foveonic/src/nodes/color/pattern.rs) blends in place and projects the selection plane directly for mask requests.
- [Banding](../crates/foveonic/src/nodes/sensor/banding.rs) derives the patch batches from geometry and declares a uniform per batch. Only execution solves the fit. Each batch indexes its own residuals from zero. The planner no longer needs a Banding exception.

**Checks against `9ea0fe3a` on M1 Pro.** The clean implementation reproduced the [tick](#multiple-output-memory-tick) peaks and dispatch counts above. All 32 requested output digests matched in 24 native and quarter-scale cases. The declared bytes equalled total requests and covered the live peak in those cases and 16 partial hits. The mixed four- and eight-photo sequences matched all 168 photo digests and covered all 35 measured runs of these operations. The maintained [inspection tests](../crates/foveonic/src/render/execute.rs) check the first plan by requested subset across all three families.

**Timing against the preceding tranche.** Use the same quarter-scale cases and budgets as the tick. Four alternating pairs give the median times below. Each GPU coverage figure comes from one separately instrumented sequence. Opening width was unchanged. The timing ranges overlapped for every edit sequence.

| Photos | Open in ms | 13 changes in ms | GPU coverage during changes |
|---|---:|---:|---:|
| 1 Classic | 36.6 → 35.7 | 122.8 → 126.1 | 26% → 24% |
| 2 Merrill | 164.8 → 167.2 | 231.5 → 229.8 | 57% → 53% |
| 4 mixed | 312.5 → 315.6 | 910.3 → 922.8 | 37% → 34% |
| 8 mixed | 596.0 → 570.1 | 2,435.2 → 2,397.6 | 49% → 47% |

**App comparison.** Six trials against main (`9c8c8e90`) on M1 Pro with separate memory trials. All five peak memory comparisons were within noise. Under pressure, eight-photo warm edits took 66.6 → 41.7 ms, maintaining the previous tranche’s improvement. Two gaps remain within this run’s thresholds. Opening one photo took 258.3 → 277.0 ms and zooming the first of two took 313.8 → 340.9 ms. The latter took 341.7 ms in the previous tranche.

**Validation.** Independent review found no blocker. The library passed 894 unit tests and 82 focused GPU and original-file checks. The standalone comparison initially looked for the baseline in the coordinator’s working directory. Rerunning the comparison from the results directory verified the saved measurements. The foreground Quattro monochrome, inspection and scopes checks passed on snapshot `97fde8a4`. The full change gate, discrete GPUs and release checks were outside this focused pass.

**Later cache review.** A cached sibling stays intact but does not become an input to the missing operation. With ratio tiles cached, producing the projected ratio still took seven dispatches and a 4.48 MiB device copy on the quarter-scale Merrill parking sign. Producing a missing mask took two dispatches and no copy. Banding still fits the rows when only the corrected image is missing. Keep reuse decisions separate from this migration.

**Remaining coverage.** Of 117 variants, 34 declare scratch, 14 use separate formulas, 63 use generic estimates and six are inputs or aliases. Three generic estimates appeared in the mixed edits. Compare Despeckle’s compact and record paths, Highlights’ neighborhood and donor paths, and RangeReconstruct’s floating and reduced filters before choosing declarations.

### Uniform-only operations

**Inventory correction.** Of 1,045 operation runs in the four- and eight-photo traces at `271868f0`, 942 matched entries in the recorded estimates. Those included 666 runs with declarations, 239 with separate formulas and 37 with generic estimates. The three generic operations above refer to the matched set. Another 17 generic variants executed outside it. Check the full operation list alongside the traces.

**Migration.** Twenty variants needed only a typed uniform on the active path. This brings the total to 54 with declarations, 14 with formulas, 43 with generic estimates and six inputs or aliases. The fresh output size already comes from the ports. A [uniform slot](../crates/foveonic/src/graph/contract.rs) adds the aligned byte count of the Rust type. [CodeGain](../crates/foveonic/src/nodes/color/code_gain.rs) adds 16 bytes even when image area quadruples. Forwarding through [pooling](../crates/foveonic/src/nodes/sensor/pool.rs) or [sharpening](../crates/foveonic/src/nodes/finish/sharpen.rs) needs no upload. The planner already excludes the forwarded output from new storage. Test this through the graph so a caller cannot accidentally include it in a fabricated total.

The other active paths cover channel extraction, blue refresh and mismatch correction, camera saturation, masks, color editing, dehaze correction, shadow neutralization, guide expansion, brightness, contrast, linear basis conversion, white balance and gain transfer. The [input white test](../crates/foveonic/src/render/execute.rs) compares both DNG operations with their plan in the graph where descriptions are available. As the remaining single-input transforms move, check how much repeated wiring is needed to associate work with the compute branch.

**Checks.** Independent review strengthened the forwarding and high-pass tests. The first focused run caught a test that required CodeGain to use the old fallback. Its replacement checks actual GPU bytes and scaling at two sizes. The fallback arithmetic has its own unit test. On the M1 Pro, 894 unit tests and 100 focused GPU and original-file checks passed. No shader, allocator or scheduler policy changed.

Six trials per workflow against main on the same Mac found no flagged regression in latency or process peak. One-photo warm edits took 16.7 → 16.8 ms, eight-photo edits 32.9 → 25.2 ms and eight under pressure 66.6 → 41.6 ms. Watch one-photo opening (258.3 → 290.3 ms) and two-photo 200% zoom (323.5 → 338.1 ms). This comparison includes earlier branch work. The GUI checks for Quattro monochrome, inspection and scopes passed together after the first inspection attempt deferred during compilation.

### Filters, tables and resize

**Migration.** At `e2ad554b`, 20 parameter-only operations had joined the first 34. This group adds 33 variants including four former formulas (Black, Color, ColorDq and Tone). Of 117 variants, 87 now declare scratch, ten use separate formulas, 14 use the generic estimate and six import or forward storage. The scheduler and allocator are unchanged.

**What disappeared?** Despeckle binds record planes only for ordered repair. Highlights acquires the map after the donor work. The Classic reconstruction shader samples the reduced planes in the color pass, avoiding a full-size intermediate. Turning the filter off reads the input directly. The guide exists only when local iterations use it. The export node declares the resized plane and coefficient table only when resizing. Shield training and standalone kernel tests bind the same scratch declarations as the graph.

**What did we measure?** On M1 Pro, comparing with `e2ad554b`, all 12 synthetic Range cases and four DP1 inspection readbacks matched exactly. These are tracked peaks for RangeReconstruct, in MiB. They exclude other live graph buffers. The declared sum covers successive requests, even when releases lower the peak.

| DP1 filtering | Scale | Node peak before → after | New declared total | Dispatches |
|---|---|---:|---:|---:|
| On | Quarter | 12.49 → 7.62 | 8.83 | 12 → 11 |
| On | Native | 169.97 → 110.26 | 133.22 | 12 → 11 |
| Off | Quarter | 8.53 → 3.66 | 3.66 | 2 → 1 |
| Off | Native | 128.63 → 55.13 | 55.13 | 2 → 1 |

All 112 deliveries matched across eight mixed photos at 576 MiB, opening then 13 changes. Of 758 logged operations, 695 paired with a plan on graph and node. No measured peak exceeded the corresponding estimate in either build. The earlier build used generic estimates for 29 of those executions across Highlights, Despeckle and RangeReconstruct. The new build used none. The other 63 executions had no pair. The largest remaining difference on this trace was 42.87 MiB above peak for TwoScaleNoise. Check the effect on admission before optimizing it.

**Checks.** The first release build passed 895 units and 350 focused GPU and original-file tests. Independent review caught a test marker that the maintained planner rejected. After correcting it, the planner accepted the inventory. The same units and 13 focused checks passed after adding direct resize, no-guide Range and forwarded-only ChannelNoise cases. The resize check starts on a fresh device so a warm phase table cannot hide the upload.

**Mac comparison.** Six trials per workflow against main found no flagged regressions. One-photo warm edits took 16.7 ms in both builds. Eight-photo edits took 32.9 → 24.9 ms and 66.6 → 41.7 ms under pressure. Peak process memory in the two-photo cache workflow fell from 1,632 to 1,575 MiB. Keep watching opening one photo (258.3 → 278.5 ms) and foreground 200% zoom (322.9 → 341.6 ms). These comparisons include earlier branch changes. Quattro monochrome, inspection and scopes passed in the native app.

**Follow-up.** Measure dirty-plane reuse in ChannelNoise before removing three possible clears. BluePattern and Multiscale still charge successive allocations together. Compare that sum with measured live storage on active inputs before changing admission.

### Repair, monochrome, tone and reconstruction

**Coverage.** This group adds 23 processing variants. Of 111 processing variants, 110 now size scratch in their node declarations. The three named views declare zero scratch. Three imports and ColorField still use the generic estimate. No standalone per-operation formulas remain in the planner. The calculation of output bytes, input release and graph admission is unchanged.

**What simplified?** Recipes connect transforms directly. This removed the unary wrapper and six pairs of forwarding methods. Only tests still have access to the untyped scratch-plane requests on Run. Mutable uploads consume a declared table slot. A sequence of repair batches requests one uniform per batch. Schema, handle and spatial queries skip the vector of batch slots. Active repair can require a private copy of a held map. Empty repair still validates the grid.

**Memory.** Both texture paths reuse planes across passes. Monochrome blur uses its output for intermediate values. HighlightRestoration now charges fixed shader destinations as temporary when the graph asks only for a mask. Asking for a mask still runs the RGB work. Check whether a separate dispatch is worthwhile in the later optimization pass.

**Review.** Added partial-hit coverage for both cache orders of the active texture and directional banding pairs. Match the producer by graph index because the same operation can appear many times. For later cleanup, trace shared Merrill packing, stitching and polyphase uploads. The helpers still issue uploads that callers charge separately.


**Readbacks.** On M1 Pro all 112 mixed deliveries at 576 MiB matched the preceding tranche byte for byte. A separate varying monochrome signal at 529 × 501 pixels matched byte for byte at full, half, quarter and eighth scale. It kept ten dispatches and cut total storage and uniform requests from 10,601,480 to 4,240,752 bytes. Simultaneous usage can be lower.

**Mac checks.** The release build passed 898 unit tests and 361 focused GPU and original-file checks. Workspace formatting, Clippy, the scoped node lint, the test inventory and the documentation checks passed.

Quattro monochrome, inspection and scopes passed in the native app. The coordinator ran six trials per workflow against main (`9c8c8e90`), with separate memory sampling and cached baseline results where available. None of five workflows flagged a regression. One-photo warm edits held at 16.7 ms. Eight-photo edits took 32.9 → 25.0 ms and 66.5 → 41.7 ms under pressure. Peak process memory in the two-photo cache workflow fell from 1,632 to 1,573 MiB. Initial single selection (+17.8 ms) and foreground 200% zoom (+16.2 ms) remained below the 20 ms reporting threshold. This comparison includes previous branch changes.

### What changes the graph estimate?

Replaying the [planner](../crates/foveonic/src/render/allocation.rs) offline reproduced all 112 forecasts from the eight-photo run. All 695 paired executions used declarations. None exceeded the estimated node total. Replace each scratch estimate with the observed node peak less planned output bytes, floored at zero. Keep fresh output bytes, release credit and 10% headroom unchanged. This lowers 26 graph estimates, 20 by at least 1 MiB.

| Substitute one operation at a time | Graphs saving at least 1 MiB | Largest forecast reduction |
|---|---:|---:|
| TwoScaleNoise | 8 | 47.16 MiB |
| LogReconstruct | 8 | 6.51 MiB |
| NoiseBase | 4 | 14.80 MiB |

Changing Highlights, Despeckle, RangeReconstruct, Banding or Texture alone left every forecast unchanged. Check whether a different forecast actually changes admission before making declarations more precise. This replay cannot establish a change in latency or device residency.

### Repeated edit timings after the static declarations

M1 Pro, quarter scale, comparing with `762b0fb9`. The harness prepared the inputs before opening. Take the median opening time and the median sum of last-photo delivery times for 13 changes. Rotate build order across four pairs per size. GPU coverage comes from one separate timestamp run per size and build.

| Photos | Target MiB | Opening ms | 13 edits ms | GPU coverage during edits |
|---:|---:|---:|---:|---:|
| 1 | 576 | 96.7 → 93.8 | 142.0 → 139.5 | 47% → 46% |
| 2 | 704 | 182.0 → 188.0 | 313.6 → 295.2 | 50% → 48% |
| 4 | 448 | 324.1 → 314.0 | 691.8 → 722.1 | 44% → 43% |
| 8 | 576 | 615.8 → 577.2 | 2,335.9 → 2,352.0 | 49% → 50% |

The four-photo row includes six extra pairs after the first four gave 669.7 → 720.1 ms. Eight of ten pairs ran slower. Differences ranged from −121.5 to +149.2 ms. The median totals differed by 30.3 ms, about 2.3 ms per edit. Keep this case in the next timing pass. Both builds issued 1,275 dispatches in 350 ticks and 1,281 submissions. Dispatches, ticks, starts, maximum width and tracked working and sensor bytes matched at all four sizes.

**Where to probe next.** After opening, four and eight photos advanced one at a time. The scheduler counted 130 starts for 52 deliveries and 456 for 104 respectively in each build. Two photos advanced together with 26 starts for 26 deliveries. A start counts an attempt. Time candidate preparation and deferral directly in the [scheduling trial](#later-cycle-for-execution-scheduling) before attributing a cost to repeated attempts.

**Which runs have no paired estimate?** All 63 unpaired executions in the mixed replay belonged to the eight [reduced sensor preparations](../crates/foveonic/src/render/reduced.rs). Six target preview layers and two target Quattro's four prepared inputs. The harness prepares them before the timed edits. The direct [graph driver](../crates/foveonic/src/render/driver.rs) executes those graphs without the reservation log used by scheduled renders. Verify the preparation budget separately before drawing conclusions about first-open memory. A missing estimate here says nothing about whether the node declared its scratch.

Separately repeat the [Camera Before trial](#what-if-the-next-request-ends-the-graph-earlier) with other photos waiting. Compare the most recent plan and the last completed edit as the basis for retention. Check cancellation, trimming during display handoff and switching controls. Verify the returned pixels against a fresh render.

### ColorField sizing study

The [solver](../crates/foveonic/src/nodes/sensor/color_field.rs) reads GPU counts before allocating equations and solutions. Both the count of affected pixels and the count of affected color cells depend on actual samples. A zero first count returns the input. The second count can be zero even when the first is positive. Keep the existing compact allocations. Resolving the solver over multiple ticks remains deferred.

A disposable Metal probe on M1 Pro sampled a memory window around recovery and counted requested storage, uniforms and uploads separately. For standalone fixtures subtract the starting test allocation from that owner's peak. For the original use the node's own peak. The generic allowance is 48 bytes per pixel including output.

| Fixture | Active pixels | Active cells | Generic bytes | Peak bytes | Requested bytes |
|---|---:|---:|---:|---:|---:|
| 48 × 32, no recovery | 0 | 0 | 73,728 | 24,800 | 24,800 |
| 48 × 32, repaired site | 1 | 0 | 73,728 | 45,440 | 45,652 |
| 48 × 32, fully clipped | 1,536 | 24 | 73,728 | 129,424 | 153,200 |
| Sunlit red flower, native, global | 366,942 | 7,376 | 772,079,616 | 473,441,652 | 499,243,468 |
| Same original, local | 366,942 | 7,376 | 772,079,616 | 473,441,652 | 494,817,188 |

The generic estimate undershot for dense recovery and overshot on the Merrill original (736 MiB estimated against 452 MiB measured). The dense case above is synthetic. The probe did not exhaust device memory. A maximum based on the crop and entire grid would cover both cases but could push well over a GiB on Merrill. Before adopting any bound, compare its impact on admission and retention for sparse and dense originals. Test how the zero-count forward affects release credit. Keep this separate from scheduler design and from device supply.

## Later cycle for execution scheduling

Once the memory contract is stable, start a separate tick with one active graph and asynchronous GPU submission. The [one-photo cap](#could-one-active-photo-be-enough) kept all the existing scheduling machinery. Compare a genuinely serial implementation with remaining-graph admission at matched budgets and retention. Measure time to the last photo first and GPU saturation second. Prefer an improvement in both. When the measures disagree, rank by latency and investigate why coverage changed. Trace repeated preparation before deferral, submission pacing and the cost of giving up retained results to run more photos.

Revisit per-tick selection only if the simpler choices leave a measurable gap. The [first trials](#first-isolated-trials-on-m1-pro-metal) found extra work on opening and zoom with next-step-only admission. Preserve progress, priority and cancellation across mixed families. A paused graph still holds inputs. With 1,000 MiB available, two graphs holding 300 MiB each can take turns through 300 MiB steps. If each holds 400 MiB and each needs 300 MiB more, neither can advance until something is released.

### Sequential execution tick

**Question.** When does starting more photos improve the time to deliver a whole edit? On `a2a6933f`, compare the current [scheduler](../crates/foveonic/src/render/scheduler.rs), its one-photo cap and an isolated scheduler with one active graph. The latter holds an optional job and removes group admission, overflow retirement and multi-job stepping. It returns to the host after each step. All three keep the same priority queue, retention policy, asynchronous [GPU tick](../crates/foveonic/src/gpu/scheduling.rs), retry and completion rules. A finishing job still waits for its submissions. A serial graph can have several submissions in flight.

**Inputs and timing.** Use Universal controls on quarter-scale Speed inputs from the mixed selection, in order, on the M1 Pro. Each longer selection extends the previous one. The files are blue-parking-sign, dp2-quattro, sd14, sunlit-red-flower, dp1, dp1-quattro-pblog, rocks-and-tree-shadows and sd10, all X3F. Keep the displayed result and texture per photo. Open, then apply the same 13 settled changes across shadows, saturation, sharpening and returns to earlier controls. Time from submission through the last display texture submission for each change. Exclude opening, original decode and sensor preparation. Record the first result and time through final trim and GPU drain separately. Measure Metal coverage in another pass by taking the union of command buffer intervals over the drained time. Check fence identifiers against submissions. A single coverage pass gives direction only.

**The whole edit and the first photo favour different widths.** Keep the ability to advance several graphs together. With eight photos and 3,072 MiB the current scheduler finished the sequence about 25% sooner than the single-job prototype in the median and won in all three blocks. The single-job prototype delivered the first photo much earlier. At 576 MiB the same selection showed no consistent latency win either way. The four-photo result at 448 MiB favoured the serial prototype in the median but reversed in one of three blocks.

Each cell gives **current / cap one / single-job prototype**. Width is the most photos the current scheduler advanced together after opening. Times are milliseconds. Sum 13 last-photo latencies per run, then take the median of three runs, rotating the three schedules through each position. Treat this as a directional comparison.

| Photos | MiB | Width | Last photo, sum | GPU coverage (%) | First photo, sum | Opening |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 576 | 1 | 135 / 145 / 141 | 46 / 45 / 48 | 135 / 145 / 141 | 95 / 88 / 92 |
| 2 | 576 | 2 | 277 / 327 / 313 | 52 / 45 / 48 | 267 / 157 / 152 | 190 / 199 / 210 |
| 4 | 576 | 2 | 640 / 650 / 609 | 44 / 44 / 42 | 216 / 162 / 157 | 311 / 333 / 324 |
| 8 | 576 | 1 | 2310 / 2269 / 2322 | 49 / 48 / 47 | 355 / 322 / 305 | 574 / 556 / 539 |
| 2 | 704 | 2 | 287 / 397 / 348 | 48 / 50 / 45 | 279 / 191 / 170 | 174 / 212 / 197 |
| 4 | 448 | 1 | 718 / 763 / 606 | 44 / 43 / 42 | 208 / 190 / 165 | 317 / 344 / 342 |
| 4 | 1536 | 4 | 490 / 656 / 629 | 43 / 43 / 43 | 451 / 167 / 166 | 325 / 347 / 349 |
| 8 | 3072 | 8 | 917 / 1242 / 1225 | 49 / 40 / 42 | 857 / 159 / 177 | 497 / 557 / 548 |

**Hold the selection fixed.** Eight photos at 3,072 MiB, using the existing scheduler. With eight targets the uncapped run reached width eight. Each width made 104 starts and 2,564 dispatches. The caps of two and four ran after the three main schedules so small differences in their ranking need confirmation. Individual edit columns give medians for the first shadows change, the second shadows change, the first saturation change and the first sharpening change.

| Width | Last photo, sum | First photo, sum | Coverage | Shadows | Shadows again | Saturation | Sharpening |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1242 | 159 | 40% | 276 | 48 | 164 | 73 |
| 2 | 1031 | 324 | 47% | 237 | 25 | 130 | 63 |
| 4 | 995 | 490 | 50% | 243 | 26 | 118 | 51 |
| 8 | 917 | 857 | 49% | 268 | 21 | 124 | 47 |

Including final trim and GPU drain left the main result intact, 940 ms for all eight together versus 1,239 ms in the serial prototype. The difference between 1,242 ms under the existing cap and 1,225 ms in the single-job prototype before drain is small compared with the spread across runs. Removing multi-job bookkeeping alone has no demonstrated payoff here.

### What did a different estimate change?

A diagnostic substituted the 75,246,208 bytes of observed scratch for the 120,200,976 bytes declared by TwoScaleNoise on the matching 48,771,072-byte output path. This is a sensitivity test for these inputs. The opening measurement is unsafe as a general bound. In separate runs at eight photos and 576 MiB, six later executions in the current scheduler and one in the serial scheduler used 87,439,072 bytes of scratch with the same declared and output sizes. The declaration covered all of them. Keep the graph's output charge, release credit, delivery and headroom intact.

With four photos and 448 MiB, the second opening job fell short by 33.7 MiB under the declaration and 12.1 MiB under the substitution. At 472 MiB that difference changed the decision. The original order admitted photos 1, 3 and 4 together while 2 waited. The smaller estimate admitted 1 and 2 together, leaving less room for the other two. Maximum width fell from three to two and opening took 34 ticks instead of 29. At eight photos and 896 MiB the smaller estimate reduced opening attempts from 13 to 11 and ticks from 27 to 23. Neither example establishes a speedup.

The nine tested combinations covered two photos at 576 and 704 MiB, four at 448, 472, 576 and 1,536 MiB and eight at 576, 896 and 3,072 MiB. After opening, the substitution left edit starts, ticks and dispatch counts unchanged throughout. Keep the declared allowance. Measure a real fit decision before adding precision.

### The price of deciding a job cannot run

In two separate diagnostic passes, time [beginning the graph](../crates/foveonic/src/render/scheduler.rs) on attempts that end in a fit rejection. Measure the fit check including host inventory and the cost of abandoning the candidate separately. Exclude opening, queue scans and host startup. The timings below sum CPU-side elapsed intervals across the 13 changes. They can overlap outstanding GPU work. They do not directly measure the end-to-end savings from avoiding a rejection.

| Photos and target | Delivered | Rejected attempts | Preparing rejected graphs | Checking fit | Abandoning |
|---|---:|---:|---:|---:|---:|
| 4 at 448 MiB | 52 | 78 | 46–52 ms | 6–7 ms | <1 ms |
| 8 at 576 MiB | 104 | 352 | 285–296 ms | 58–60 ms | 3 ms |
| 8 at 896 MiB | 104 | 327 | 243–248 ms | 50–51 ms | 2–3 ms |

At the two lower targets, edits advanced one photo at a time even with the cap off. Each [change in memory](../crates/foveonic/src/render/queue.rs) makes deferred candidates eligible again. On each tick the scheduler can try a different waiting photo even while the first graph continues. The 352 rejected attempts were complete enough to create a graph and run the fit check.

### Why did one active graph do more work?

At eight photos and 576 MiB, both one-photo schedulers ran 4,931 dispatches after opening. The current scheduler ran 4,841. Node logs showed two more ToneMask runs on photo seven, on the ninth and thirteenth edits. Each rebuild cost 45 dispatches. The cache trace showed a 960,000-byte `tonal-ranges.guide` being released before those renders.

[Planning](../crates/foveonic/src/interactive.rs) updates the recipe that ranks optional results. A job that fails to fit never commits its outputs, yet its plan can influence the next trim. Here the scheduler tried photo seven six times before it could run the ninth change. The guide survived until that edit.

**Isolate the effect.** Keep the current scheduler. Save the previous plan before each attempt in two disposable trials. In just one trial restore that plan after an unsuccessful attempt. Both made 456 starts and produced 112 matching results. Restoring the plan reproduced the two releases and raised the dispatch count from 4,841 to 4,931. This tests the effect of the whole plan, including which identities stay alive. The experiment cannot isolate the guide’s rank or recency. The copy was for the experiment only.

### Checks and limits

All three schedules matched on 462 readbacks per schedule including image descriptions, views and pixels across eight selections and budget combinations. Caps of two and four also matched the 112 results at eight photos and 3,072 MiB. The readback pass synchronizes each delivery and stays separate from timing. The one-photo cap and the single-job implementation matched on starts, ticks, dispatches, sensor and working GPU bytes in each readback case.

Both implementations passed ten focused scheduler tests covering queue order, waiting, cancellation, retries, viewport rest and exclusive and speculative work. In a separate preemption test an edit interrupted thumbnails, finished first and all three jobs reported completion. A second test exposed a trade-off. A same-tier job for another photo that the host could finish immediately started on tick one with normal admission. It waited until tick 24 behind the active render with either one-photo scheduler. The harness used an immediate host completion to represent a held result.

These are reduced Speed renders with a recording host. The target governs trimming. At eight photos and 576 MiB, opening ended about 151 MiB above target in the readback runs. Subsequent edits returned to target. These tests do not establish a hard device limit, discrete GPU performance, native zoom, continuous drag behaviour, exports or time to screen presentation.

### Cheaper admission tick

**Question.** Can the scheduler avoid preparing a graph it will reject, while still admitting smaller jobs and delivering ready results? Run the [sequential trial](#sequential-execution-tick) workload against four isolated alternatives. Keep the existing check before actually admitting a peer. The first foreground job still runs alone when necessary.

| Alternative | What it does | Cost or limitation |
|---|---|---|
| Stop | After the first rejected graph, stop trying peers of that tier until memory changes. | Skips smaller jobs and the chance to serve an immediate hit. |
| Check active work | After the host asks for a render, check whether the work already running exceeds the budget by itself. If it does, defer before preparing the graph. | Another inventory when there is room. Preparing a rejected job can itself affect retention. |
| Remember bytes | After rejecting a graph, save its estimated remaining bytes on the queued job. Compare against current holdings before trying it again. | The job's demand can shrink after a cache hit. The previous estimate can delay a job that fits. |
| Keep recipe | Save the prepared final-image recipe and artifact plan after a rejection. Release the working-photo guard, execution and live inputs. Rebuild the traversal on retry. | Retains CPU storage and depends on a previous region decision. |

**Work after opening.** Each cell counts fresh recipe builds / GPU dispatches over 13 edits. The early checks still call the host. The recipe trial counts each saved description offered on retry as a reuse. It still sets up a traversal every time. The recording host keeps requests unchanged until they run.

| Photos | MiB | Current | Stop | Check active work | Remember bytes | Keep recipe |
|---:|---:|---:|---:|---:|---:|---:|
| 4 | 472 | 130 / 1,275 | 91 / 1,275 | 54 / 1,275 | 91 / 1,275 | 52 / 1,346 |
| 8 | 576 | 456 / 4,841 | 195 / 4,931 | 104 / 4,931 | 195 / 4,841 | 104 / 5,272 |
| 8 | 3072 | 104 / 2,564 | 104 / 2,564 | 104 / 2,564 | 104 / 2,564 | 104 / 2,564 |

At four photos and 472 MiB, checking active work skipped 76 of 78 rejected preparations. At eight and 576 MiB it skipped all 352. In one separate diagnostic pass these rejected graph preparations took 312 ms in the current scheduler. Checking active work cost 82 ms across the edits. At 3,072 MiB, all eight advanced together, and the extra checks cost 12 ms with no rejections. These are elapsed CPU intervals with possible overlap. The latency runs below exclude the diagnostic timers.

**What happened to the smaller jobs?** At 472 MiB, stopping after the first rejection took the opening from three photos together to one and from 29 to 58 ticks. Checking active work preserved all three and the original 29 ticks. Stopping also delayed a simulated immediate hit behind a rejected render. The other approaches let the host finish it on the next tick.

### Timing the admission alternatives

M1 Pro, same target per selection and same display and retention settings. Sum last-photo delivery times over 13 edits and take the median. Each alternative ran once in each position over five rotations in the two tight cases. Use three rotations at 3,072 MiB. Take GPU coverage in a separate pass through GPU drain. All results are directional.

Cells show last-photo sum in ms / first-photo sum in ms / GPU coverage.

| Photos | MiB | Current | Stop | Check active work | Remember bytes | Keep recipe |
|---:|---:|---:|---:|---:|---:|---:|
| 4 | 472 | 730 / 213 / 43% | 779 / 213 / 43% | 764 / 190 / 42% | 746 / 218 / 47% | 802 / 283 / 46% |
| 8 | 576 | 2,449 / 369 / 51% | 2,514 / 362 / 49% | 2,440 / 359 / 48% | 2,278 / 377 / 50% | 2,407 / 396 / 48% |
| 8 | 3072 | 979 / 917 / 50% | 994 / 932 / 47% | 973 / 909 / 46% | 977 / 921 / 50% | 946 / 890 / 48% |

At a fixed 576 MiB, medians for current → check active work across four rotations at one, two and four photos were 142 → 142 ms, 299 → 295 ms and 679 → 712 ms. At eight photos, the difference in the table was small compared with the range within either set of five trials. The second shadows change did get faster in both tight cases, 26.4 → 21.5 ms at four and 118 → 99 ms at eight. Remembering bytes won three of five blocks at eight and one of five at four. The current scheduler beat stopping in all five four-photo blocks.

### What a deferred job changes

- Checking active work repeated the [two guide rebuilds](#why-did-one-active-graph-do-more-work) at eight photos and 576 MiB. Remembering bytes still planned each waiting photo once and avoided both rebuilds here.
- Keeping a recipe charged up to 22.6 MiB for four photos and 47.0 MiB for eight. These are gross charges across the queue. The prototype counted shared payloads independently, so these figures can overstate additional storage. It ran 71 and 431 extra dispatches respectively. A retry also kept the region chosen by the [artifact plan](../crates/foveonic/src/render/artifacts.rs) before trimming. A whole-image hit used to select that region could be gone when a patch retries.
- Both queued-state prototypes cleared their saved work whenever the host updated a job. The [GUI host](../crates/foveonic-gui/src/rendering/worker/host.rs) refreshes queued ranks every tick. Replaying that call on a deferred native edit discarded the saved recipe and left no reuse on the next attempt. The timing trials give both prototypes the opportunity to reuse their state. They do not establish that the GUI would see that benefit.
- [Native change tracking](../crates/foveonic/src/render/driver.rs) remembers settings at preparation. On a warm photo a rejected exposure change left an empty change list on retry. Skipping preparation kept exposure in the list. The host uses this list to [decide whether to cancel](../crates/foveonic-gui/src/rendering/worker/mod.rs) on a different control change. Decide when an edit counts as attempted before relying on this behaviour. The test checked the change list. A live GUI replacement during a retry remains untested.

### Cancellation and waiting targets

**What did review catch?** The first early check deferred an already-cancelled native candidate until tick 24. The usual preparation path would have detected cancellation on tick one. In a separate build, check for interruption immediately before deferring. Let an interrupted job follow the existing path. Use the [scheduler's fit check](../crates/foveonic/src/render/scheduler.rs) with only the admitted jobs. Report only the known shortfall and leave the candidate estimate absent. Keep the ordinary path if any active estimate is missing.

**Is a previous byte count necessary?** A second variant of this correction used the [queue's wait marker](../crates/foveonic/src/render/queue.rs). Only check active work early for targets that have already waited for memory. This gives a newly queued target a first attempt to set retention priorities. It stores no estimate or recipe. The marker survives replacement and priority changes, so an updated request can inherit a previous wait. The marker currently serves diagnostics. Do not make a correctness decision depend on a timestamp.

Four paired trials with alternating order in a new build. Compare only within each row. The waiting-target check left starts, ticks, maximum width and dispatches unchanged. Count the preparations skipped during the 13 edits.

| Photos | Target | Skipped | Last-photo sum, current → waiting targets | First-photo sum | GPU coverage |
|---:|---:|---:|---:|---:|---:|
| 4 | 472 MiB | 37 of 78 | 707 → 767 ms | 204 → 226 ms | 44% → 41% |
| 8 | 576 MiB | 261 of 352 | 2,474 → 2,443 ms | 367 → 409 ms | 49% → 49% |

**Checks.** The four prototypes and the current scheduler produced matching pixels, descriptions and views for 378 deliveries per schedule. Independent review identified the interruption, native settings, queue refresh, region reuse and shared accounting issues. The corrected active-work check passed 18 current scheduler tests and four focused probes, including cancellation on tick one. Both follow-ups matched 280 deliveries apiece at four photos and 472 MiB and eight photos at 576 and 3,072 MiB. The waiting-target variant exercised the skip in the mixed replay. Its interaction tests did not exercise replacing a deferred request and then rejecting that replacement again while the first job was still running.

### Decision after the admission tick

Keep the current scheduler. Reducing preparation calls alone did not reliably reduce time to the last photo. The active-work check saved preparation but incurred inventory work and changed which buffers survived. Waiting until the second attempt preserved the work counts here, yet lost all four trials at four photos. Neither result justifies new queued state or changing the order of cancellation and memory decisions.

See [the follow-up timeline](#where-the-scheduler-waits) for candidate preparation, GPU submission and completion. Look for a gap where the GPU was waiting for the CPU to submit useful work. Revisit rejection cost if it accounts for that gap. Keep native edit tracking and retention after abandoned plans as separate ownership questions. The prototypes remain outside production. No discrete GPU, live GUI drag or export timings were taken in this tick.

## Where the scheduler waits

**What did we already try?** These studies used earlier renderers and different workloads. Use them to choose experiments. Compare times only within each study.

- [Width and depth](../docs/wide-rendering-experiments.md#width-and-depth). Interleaving two photos while waiting after each operation left eight-photo Merrill reconstruction at 101 ms. [At 100 µs polling](../docs/wide-rendering-experiments.md#completion-polling), serial took 41.66 ms. Advancing four operations on one photo before checking completion took 33.13 ms. Advancing four photos together took 28.91 ms. Busy polling brought no consistent gain.
- [Waiting one step behind](./archived/render-scheduler.md#discoveries) recovered most fresh-render throughput. [Two steps](./archived/coherence-cleanup.md#found-later) traded much of the memory saving for a small overall gain. Waiting after every step actually won a short warm single-photo case. Making depth follow spare memory stayed on the [backlog](./backlog.md). The [later scheduler](./archived/smooth-editing-performance.md#scheduling-and-ui-smoothness) also kept multi-photo work in flight.
- [Delaying submission](../docs/optimization-log.md#keep-submitting-each-dispatch-as-it-is-recorded-on-apple-and-discrete-gpus) to combine dispatches lost time on both Metal and Vulkan in most cases. Submitting immediately lets encoding and execution overlap. [Removing a wait after display conversion](./archived/coherence-cleanup.md#found-later) together with larger reply channels took an eight-photo warm edit from 104 to 77 ms.

### What happened in the current renderer?

Reuse the [sequential workload](#sequential-execution-tick) on the M1 Pro. Compare the same scheduler with its width cap set to one and then removed. Alternate order across four pairs per budget. Times below are means of 13-edit sums in ms through the last texture handoff in each edit. Use the earlier uninstrumented trials for latency comparisons. These traces explain where time went.

| Selection and target | Active photos, cap → current | Ticks | Tick completion checks | Time inside checks | Last photo |
|---|---|---|---|---|---|
| 4 at 448 MiB | 1 → 1 | 350 → 350 | 233 → 233 | 187 → 163 | 733 → 714 |
| 8 at 576 MiB | 1 → 1 | 1,083 → 1,081 | 722 → 720 | 480 → 351 | 2,457 → 2,366 |
| 8 at 3,072 MiB | 1 → 8 | 700 → 94 | 466 → 71 | 347 → 31 | 1,254 → 975 |

**When all eight fit**, each schedule issued 2,564 dispatches. The [tick](../crates/foveonic/src/gpu/scheduling.rs) checked completion less often and the CPU had more work to do before each check. All four pairs finished sooner, by 63–515 ms. The eight edits with 32–64 dispatches accounted for 192 ms of the mean 279 ms difference. Those same edits also won in each of the three earlier pairs without tracing. This grouping came from looking at the results. The checks include immediate returns and exclude [submission admission](../crates/foveonic/src/gpu/ledger.rs) inside steps.

**When only one fit**, both schedules already advanced one photo at a time. For eight at 576 MiB, rejected preparation and fit checks took 356 ms. Only 190 ms coincided with no measured command buffers outstanding. Removing those attempts also changed retained work and added 90 dispatches. Each schedule won two pairs. At four and 448 MiB, the tick, submission and dispatch counts matched and the cap won one pair. Neither case establishes a consistent advantage for serial execution.

**Cross-check on the Metal timeline.** Match every command buffer to commit entry by fence and order, check that GPU start and end fall between commit and drain, then clip to the last handoff. Independent review checked the interval unions. At 3,072 MiB, time covered by at least one command buffer fell from 582 to 467 ms. Time with buffers submitted but no measured span running fell from 339 to 192 ms. Time with none outstanding moved from 333 to 316 ms and went both directions across pairs. These intervals describe the same wall time as the CPU measurements. They cannot separately establish shader utilization, driver overhead or time saved by removing a wait.

**Next experiment to consider.** Keep immediate dispatch and vary only how far a single photo advances before the next completion check. Hold the active photo count, retention and work counts fixed. Check peak storage, interruption latency and first and last delivery for warm edits and fresh renders before contemplating any scheduling policy. No production change.

## Can submission limits replace the tick wait?

**Experiment.** Keep dispatch, work selection, memory trimming, cancellation and the [submission ledger](../crates/foveonic/src/gpu/ledger.rs) intact. The ledger bounds queued Viewport work to a predicted 8 ms. An unmeasured operation runs alone. A lower priority lets at most one other submission stay ahead. Compare four ways to end an ongoing [scheduler tick](../crates/foveonic/src/render/scheduler.rs). Every trial keeps the existing wait when a finishing job has a last submission. Direct execution outside the scheduler stays unchanged.

| Trial | When can the scheduler skip waiting for the previous tick? |
|---|---|
| Current | Keep the existing rule. Wait if this tick submitted and there was an earlier submission. |
| Ledger | Always on ongoing ticks |
| Device | When the device reports room for the sum of all active jobs’ remaining GPU estimates |
| Target | When the existing group admission check passes, including both the device limit and the app target |

The last two fall back to the current rule if a required estimate or device reading is missing. They check after stepping the group. This can limit how much earlier work carries forward. Neither check reserves storage before a node allocates. The target covers live graph and host holdings. A GPU allocation can stay in flight after those owners release it. On this Mac the app preference guides retention separately from the device limit.

### Repeated edits and storage

Same M1 Pro, mixed reduced Speed selection, displayed textures and 13 edits as the [earlier scheduling trial](#sequential-execution-tick). Median sum in ms to the last texture handoff, four blocks. Each arm ran once in each position per case. Check openings separately. In each case the edit sequences matched on starts, ticks, maximum width, dispatches and submissions. The app preference sets a trimming target in MiB.

| Photos | Target | Current | Ledger | Device | Target check |
|---:|---:|---:|---:|---:|---:|
| 1 | 576 | 138 | 133 | 136 | 133 |
| 2 | 576 | 291 | 326 | 305 | 303 |
| 4 | 448 | 706 | 741 | 714 | 694 |
| 8 | 576 | 2,424 | 2,229 | 2,252 | 2,424 |
| 8 | 3,072 | 1,018 | 1,005 | 980 | 989 |

The clearest tradeoff came at eight photos and 576 MiB. Ledger won three pairs by 178–312 ms and lost one by 193 ms. At two it lost every pair by 14–49 ms. At 3,072 MiB each alternative won twice. Median opening time for the eight at 576 MiB was 568 ms current and 572 ms Ledger after preparing the reduced inputs.

**Why fewer waits can disappoint.** At eight and 576 MiB, Ledger reduced the median count of waits that found unfinished submissions from 296 to 117. These include the drain at the end. Separate waits to get a place on the GPU queue went from 1,070 to 1,128. At 3,072 MiB the former count barely changed, 28 to 26. Counts do not measure time. A wait can move to submission admission or the end of the job.

**When did the checks change the decision?** Device allowed advancing as often as Ledger in the edit sequences. The reported GPU limit on this Mac was about 22.5 GiB. Target returned to the current rule on every ongoing edit tick at four and 448 MiB and eight and 576 MiB. It allowed advancing on the roomy selection. A separate four-photo check at 576 MiB reached width two and permitted advancing on 114 of 305 ticks. It gained 66 ms in one pair and lost 25 ms in another. Permission to advance includes ticks that would have waited for nothing anyway.

Separate memory runs used the GPU attribution window with counters and no pixel readback. Peak held plus in-flight GPU storage over the edits, in MiB. These are single samples and exclude driver overhead. The one-photo checks here used half-scale Speed with a different selection from the timing rows.

| Selection | App target | Current | Ledger | Device | Target check |
|---|---:|---:|---:|---:|---:|
| 4 mixed | 448 | 456 | 466 | 476 | 456 |
| 8 mixed | 576 | 680 | 693 | 693 | 680 |
| 8 mixed | 3,072 | 1,250 | 1,250 | 1,249 | 1,250 |
| Merrill | 3,072 | 646 | 676 | 676 | 676 |
| Quattro | 3,072 | 739 | 739 | 770 | 770 |

### Native slider response

The maintained slider harness requires at least two photos. The one-photo launch stopped at scenario validation. Use two, four and eight instead. Run a mixed Universal sharpening scrub, 48 movements, three drags per launch, three launch pairs for each selection, reversing order in the middle pair. Verify each launch's policy marker, successful scenario and timing eligibility. All 72 measured drags ran in background windows with profiling off. Times describe UI updates, before physical presentation.

| Selection | Input to update, p90 in ms, current → Ledger | Release to last update, median ms | Median updates per photo |
|---|---|---|---|
| 2 at 2 GiB | 8.9 → 8.9 | 0 → 0 | 36.5 → 39.5 |
| 4 at 2 GiB | 17.4 → 17.4 | 8.5 → 8.3 | 35.5 → 34.5 |
| 8 at 2 GiB | 25.6 → 25.7 | 16.6 → 16.5 | 23 → 23 |
| 8 at 896 MiB | 25.4 → 25.3 | 8.6 → 16.7 | 23 → 23 |

The [scenario summary](../scripts/profiling/interaction_latency.py) counts an interval over 1.5 times its drag's median as long. There were three of 1,764 intervals with the current rule and one of 1,764 with Ledger. These counts are too small to rank smoothness. At 896 MiB, all three launch medians favoured the current rule for final delivery. With 2 GiB, the time from input to a displayed revision showed little change. The scenario measures revisions that appeared. It also counts updates so skipping more revisions cannot look like faster delivery by itself.

### Simulated allocation ceilings

Use the allocator’s test limit starting with the first edit. Choose a ceiling just above the current peak. The GPU still reports its normal budget, so this tests a surprise refusal. These runs include verification readbacks. They are diagnostics on a Mac with ample physical memory.

- Four at 448 MiB with a 460 MiB ceiling. Current and Target had no shortages. Ledger reported one shortage, ran 1,321 dispatches instead of 1,275 and returned all matching images.
- Eight at 576 MiB with a 683 MiB ceiling. Current and Target completed with matching images and no shortages. Ledger returned only seven of the eight images on the first edit. The original harness stopped at the failed-job assertion before dumping the error. Two logged Ledger repeats and one Device repeat also delivered seven.

**Repeat the first edit with error reporting.** The same 683 MiB ceiling applied to tracked allocations. In the hidden case the scheduler still saw Metal’s usual limit. In the reported case the test device also advertised that ceiling and used tracked usage in place of driver usage. Keep the app preference at 576 MiB. A separate variant restored the ordinary tick wait only for a retried job. Both runs per cell agreed on the number of newly delivered photos. Exclude old retained textures. Every delivered image and view matched the original unconstrained run.

| Rule | Hidden | Reported |
|---|---|---|
| Current | 8 | 8 |
| Ledger | 7 | 7 |
| Device | 7 | 8 |
| Target | 8 | 8 |
| Ledger with ordinary retry | 8 after one shortage | Untested |

When only seven arrived, the second photo hit two allocation refusals. The failures included the ToneMask fine guide and CodeCrop output. The same latency allowance permitted more live storage than could fit. Restoring the ordinary wait on retry delivered all eight, at 559 dispatches versus 534 with the current rule. These ceilings were selected to expose the difference in peaks. They say nothing about how often users would encounter a shortage.

### Checks on completion and interruption

Each arm passed the same 42 scheduler tests on Metal, including cancellation, retry, failure injection and recovery. Skip the separate driver watchdog abort test. The original and three variants agreed on the pixels, descriptions and views of 294 deliveries each, covering opening and 13 edits at one photo, four and both eight-photo targets. Two photos ran in timing only. These tests are distinct from the probes below.

- After warming the device, replace a native render mid-flight and submit a peer. Six uncapped replacements saw both the preceding and the current tick unfinished in the ledger. The current schedule saw none. All six delivered the expected replacement and peer pixels. Seven additional replacements per schedule with a marked failure also matched, but none caught two ticks outstanding simultaneously.
- A [browser scroll](../crates/foveonic/src/priority.rs) held the worker while it retired a lower-priority render on both schedules. The probe started a Thumbnail job, armed a viewport demand and browser motion between ticks, yielded on higher demand and queued an edit. The worker reached the motion wait before starting the edit. Releasing motion let both jobs finish. The scheduler handles interruptions before setting the new tier. The probe used a recording host. Check a real [GUI worker](../crates/foveonic-gui/src/rendering/worker/host.rs) export interrupted by an edit before deciding whether this needs a change.

### A Metal failure can reach the wrong job

**Reproduced in the existing stepped executor.** Repeat the [overlapping render test](../crates/foveonic/src/render/scheduler_test.rs) on a Mac with two warmed native photos. Change Shadows to 0.25 and step A then B together with the Thumbnail allowance so both submissions can be outstanding. Mark the second submission failed using the existing Metal hook. Each render makes one dispatch. Complete the shared tick and finish A and B separately.

| Marked failure | Metal fence | A | B |
|---|---:|---|---|
| Neither | — | Rendered | Rendered |
| A | 385 | Failed | Rendered |
| B | 387 | Failed | Rendered |

In the last row, B returned a rendered image even with no added delay or stall. A separate 20 ms pause before polling confirmed one device failure and two outstanding submissions. The [Metal completion](../vendor/wgpu-hal/src/metal/mod.rs) increments one queue-wide count. Both callbacks, submissions 193 and 194 here, saw one. The first [ledger callback](../crates/foveonic/src/gpu/ledger.rs) consumed the increase. The second saw no change. These IDs identify this run only.

This violates the [failed-work requirement](../docs/specs/render-scheduling.md#execution). The backend test hook marks completion as failed and still runs the shader. It demonstrates wrong acceptance in the executor, without demonstrating damaged pixels or an actual driver abort. This test calls tick completion directly. It establishes a problem shared across schedules, independent of changing depth.

### Decision after the depth trials

Keep the existing one-tick wait. The eight-photo, low-target gain is worth remembering. It came with higher peaks, inconsistent results at other widths and no reliable improvement during native scrubbing. The full group check redoes the scheduler’s memory inventory and has no demonstrated general advantage. Keep the trials out of production.

Prioritize the Metal result before changing how much work can be outstanding. Start with both failure orders in the existing overlapping-render test. Verify the failed job cannot publish or keep work when one poll observes multiple completions. Check that later independent jobs can still succeed. Review how to preserve failure identity at the point where the backend still has it.

Independent review prompted the two interruption probes, the failure controls and memory measurements without image readback. These trials cover Metal. Discrete GPUs, actual low-memory hardware and physical screen presentation remain untested.

## Can we simplify how many photos run together?

**Goal.** Preserve repeated edit latency and responsiveness while fitting a smaller device. Use the existing node declarations and measured GPU times. Compare each change with the one above it. These are disposable experiments on `a2a6933f`.

| Trial | When does the scheduler check memory? | What paces ongoing work? |
|---|---|---|
| Current | Check the remaining graphs when a photo joins. Recheck the group's target between ticks and requeue the newest job if needed. | Existing tick wait and submission limits |
| Join | Keep admission. Recheck between ticks only on an app preference change. | Same as current |
| Join with deeper queue | Same as Join | Submission limits, with the tick wait restored during a retry |
| Next step | Use each job's next node cost to admit peers and choose which jobs advance each tick. Count paused jobs' live buffers. | Same as the deeper queue |

The join checks estimate room to finish. They do not reserve bytes. The next-step trial charges delivery with the last step. When no step fits, it tries to make room for the oldest job and advances it alone. Other jobs keep their buffers. All trials still wait for finishing work. The first speculative job keeps its separate admission check.

### Repeated edits across budgets

Same M1 Pro, quarter-scale Speed selection and 13 settled edits as the [sequential trial](#sequential-execution-tick). Each cell gives the median sum of times to the last display texture submission in ms across four blocks. Each policy ran in every position once per case. Exclude opening and keep readback separate. All three alternatives matched Current on 434 image and view digests each including opening.

| Photos | App target in MiB | Current | Join | Join with deeper queue | Next step |
|---:|---:|---:|---:|---:|---:|
| 1 | 576 | 136 | 131 | 138 | 134 |
| 2 | 576 | 312 | 331 | 313 | 336 |
| 4 | 576 | 693 | 733 | 686 | 657 |
| 8 | 576 | 2,493 | 2,373 | 2,290 | 2,229 |
| 8 | 896 | 1,309 | 1,285 | 1,290 | 1,342 |
| 8 | 3,072 | 999 | 992 | 1,021 | 970 |

**Where the time went.** Every timed policy executed the same dispatch counts per edit. Neither join trial changed starts, ticks, submissions or width. Current never had to requeue a job for overflow in these runs. At eight photos and 576 MiB, Current advanced just one job throughout the edits, so the group check already returned immediately. Treat the apparent Join gain there cautiously.

Both deeper schedules beat Current in all four blocks at eight photos and 576 MiB. Next step reduced starts from 456 to 378 and ticks from 1,081 to 1,052. It paused jobs for 560 individual turns and reached width eight on only one edit. At 896 MiB it gained width only on the first three edits and lost to Current on total time in all four blocks. The sum of times to the first photo rose from 276 to 377 ms. At four photos and 576 MiB Next step saved 36 ms to the last photo while adding 96 ms to the first across the 13 edits.

**Native slider check.** Eight photos, 896 MiB, Universal sharpening, two launches per policy in opposite orders with three scrubs each. All eight launches passed. The 90th percentile from input to an app update stayed between 25.1 and 25.5 ms. Median release to final update in table order was 16.7, 8.1, 16.8 and 17.0 ms. Join saved about one refresh at release in this small sample. These measure app updates, leaving physical presentation unmeasured.

**GPU activity.** In one separate pass, check Metal fence IDs against submissions and divide the union of command buffer intervals by elapsed edit time through drain. In table order this gave 44.0%, 43.3%, 44.4% and 44.3% at four photos and 576 MiB. With eight photos it gave 48.1%, 50.0%, 49.2% and 47.8% at 576 MiB and 45.0%, 43.1%, 43.7% and 43.0% at 896 MiB. The next-step latency win at 576 MiB came without a visible gain in GPU coverage in this pass.

### Changes in device headroom

Independent review suggested changing reported device room while keeping the app preference fixed. Start two original-file jobs and report a device budget smaller than the safety margin for one tick. Current returned the newer job to the queue. Both join trials advanced both jobs. Next step paused one and kept its storage live. Every trial finished both images after room returned. This probe observes the response to a simulated change. It does not force allocation failure.

Current and both join trials passed all 17 focused [scheduler checks](../crates/foveonic/src/render/scheduler_test.rs). Next step passed 16. At a sustained zero usable limit, it delivered both jobs one at a time but recorded 46 over-limit events instead of two. Each event follows another attempt to release cache, empty spare storage and wait for released work. Repeating that work on every step is a cost of this particular fallback.

**Allocation refusals.** Open normally and start enforcing a test allocation ceiling on the first edit. With eight photos and a 576 MiB app target, try that edit at 683 MiB once with the limit reported to the scheduler and once with it hidden. All eight results matched in both runs. Both deeper schedules hit one refusal per run and recovered on retry. Current and Join needed no retry. Only one photo advanced at a time during this edit under every policy. Starting fewer photos cannot address that particular shortage.

With four photos at 448 MiB and a reported 460 MiB ceiling, run all 13 edits without pixel readback. All finished. Join with deeper queue retried once on edit three. The other three schedules needed no retry. These are single simulations on a Mac. They leave real 4 GB device behaviour open.

**Tracked GPU peaks.** In separate runs without readback or an artificial device ceiling, these are the largest edit peaks in MiB. The app target guides trimming and can be lower than a transient peak.

| Photos | Target | Current | Join | Join with deeper queue | Next step |
|---:|---:|---:|---:|---:|---:|
| 4 | 576 | 575 | 575 | 584 | 593 |
| 8 | 576 | 680 | 680 | 680 | 693 |
| 8 | 896 | 876 | 876 | 884 | 881 |

### Scheduling decision for review

Keep the remaining-graph fit check, recheck the group between ticks and keep the current wait. The one place where queue depth consistently helped also exposed extra retries. Choosing individual steps adds paused jobs that keep their buffers and gives no consistent benefit across targets. Checking only when jobs join gives up the response to a changing device budget. A production version would need to recover that behaviour.

Resolve the [Metal failure attribution](#a-metal-failure-can-reach-the-wrong-job) independently. Validate the existing scheduler on the real 4 GB card with one, two, four and eight photos. Record whether every target finishes, retries, first and last delivery times and peak use. Revisit scheduling if those runs show a concrete shortfall. Keep these experiments outside production and the maintained suite.
