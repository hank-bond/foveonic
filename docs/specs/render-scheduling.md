---
summary: "One core Scheduler owns the prioritized job queue and the working set, admits jobs against the user memory target and advances them together one step per tick."
kind: reference
status: accepted
implementation: incomplete
---

# Render scheduling

The owner agreed this design on 2026-11-17 and 2026-11-18 after reviewing the 0.9.0 wide-rendering candidate. It replaces the separate serial and wide execution paths with one way to run every render. Names follow the [shared vocabulary](../architecture/concepts.md#scheduling-vocabulary). The [completion plan](../../plans/render-scheduler.md) tracks implementation. Application request ownership and result handling remain in [render orchestration](./render-orchestration.md).

## Goals

The user sets one memory target. It is the steady-state memory the app aims to hold, planned in whole jobs from estimates, not a hard cap. Peak use should stay close to it. The target has no artificial upper bound, so larger machines can raise it freely. The app uses it to balance speed and memory without exposing queue sizes, widths or other execution settings.

Running two to four photographs together while their working photos stay in memory is the fastest case. Rebuilding an evicted working photo costs a decode (about 25–400 ms on an M1 Pro, depending on the camera family) plus its graph (about 110 ms for Classic to 1.2 s for Quattro H at full resolution), while running wider gains roughly 100 ms. Avoiding thrashing of what the editing targets need therefore takes precedence over running wider: their working photos are never released to widen a group. Cache is different. It is released so the group can render together, because nothing on screen is waiting on it.

There must be one place and one way to do each thing. Prefer simple rules whose behavior follows from the target over special cases and defensive fallbacks.

## Jobs and the queue

- Every render **must** be a job submitted to one queue owned by the Scheduler. This includes viewport images, auxiliary images, browser thumbnails, color picks, scopes, exports, CLI conversions and speculative work.
- Each job **must** carry a purpose and a target. The purpose sets the job's priority and how its use counts toward keeping memory. A target identifies the photo and the requested view, so a requester can resubmit without retaining job state.
- Submitting a job for a target that is already queued **must** replace the queued job and take the new job's priority. Within a tier, targets are served in the order they joined the queue. Replacing a queued job **must not** reset its place. A newer job for a target that is running **must** join the back, so that when new jobs arrive faster than every target can run, each target is served in turn and none is served repeatedly while others wait.
- A requester **must** be able to cancel by job or by target. A job **must** end as finished, failed or cancelled. User-requested exports are not cancelled by replacement.
- Replacing a running job **must** cancel it unless finishing it remains useful. It remains useful when the newer request changes only the view, or only parameters the running job already recomputes. Otherwise its intermediate results would be invalid anyway.
- A job that needs sensor data **must** wait for it without occupying execution. Other jobs continue meanwhile. Waiting does not settle or cancel the job. [Render orchestration](./render-orchestration.md#communication-and-completion) covers how sources are acquired.

## Priority

One `Priority` type in core **must** define the order and govern both the queue and the shared cross-thread gate. Decode threads, file reads and render execution **must** use the same tiers. No other component may define its own priority ordering.

| Tier | Work |
| --- | --- |
| Viewport | Images shown in the editor's photo viewports, including zoomed regions and Before/After. |
| Auxiliary | Navigator images and scopes. |
| Thumbnail | Browser thumbnails needed to use the app, and larger previews of browser items on screen. While either is queued it holds Summary and Export work, which a frame never waits on; the reads are short and only for items being drawn. |
| Summary | Capture summaries the browser lists, sorts and filters by, read for every photograph of an opened folder. |
| Export | User-requested file output from the app or CLI. |
| Speculative | Run-ahead work: reading neighbors' capture details and previews into the [disk cache](./disk-cache.md) and full-image completion after a zoomed region. Nothing decodes or prepares a photo ahead of use. |

Higher tiers come first. [Motion](#motion) adds entries to this order that hold GPU work alone. Summary ranks above Export and Speculative because a summary takes a few milliseconds and the browser cannot sort or filter a photograph without it. Export ranks above Speculative so that, once interaction stops, exports run at roughly command-line speed. Speculative work uses leftover compute. Decoding for a job keeps that job's tier. Work in a lower tier **must** yield to new higher-tier demand at its next step or I/O checkpoint and return to the queue without reporting failure. Its stored intermediate results remain in its working photo, so a retry repeats little work. Earlier finer orderings, such as prefetching visible photos before invisible thumbnails, may return later as ordering within a tier.

## Working set

Memory serves the photos being edited. The rules below follow from seven statements:

1. Photos in the editing selection come first. Their working photos, the stages their latest edit restarts from and every image on screen are kept and are never released to make room for anything else.
2. Room is the target less what the first statement keeps and less one render of every editing target together.
3. Everything else is cache. It stays only in that room and is released oldest first. This includes working photos of displayed photos outside the editing selection, Native working photos left after zooming out, and photos no longer displayed.
4. A stage is held in one version. A newer version replaces the older at once.
5. Within an editing target, only the stages its latest edit restarts from are kept. Its other valid stages are cache. Its finishing input, where camera stages end and every finishing edit restarts, is released only to meet the target and never to let photos render together: losing it to run wider turned a photo's next finishing edit into a rerun of its camera stages.
6. A group renders as wide as it can. Cache is released whenever that lets another editing target render alongside the rest. Targets that still cannot render together take turns, and none is served twice while another waits.
7. The original file is the tier underneath. Releasing a working photo costs a decode from its file to rebuild.

- The Scheduler **must** own the working set. The working set holds everything rendering keeps in memory: working photos and cached images.
- A working photo **must** hold one photo at one resolution: Native or Reduced. Native keeps full-resolution sensor data. Reduced keeps sensor data downsampled to its working scale, so the file is no longer needed. Quality and Speed are a separate processing choice applied to either resolution.
- A job **must** hold a guard on its working photo while it runs. A guarded entry **must not** be dropped or replaced. Only one admitted job **must** use a photo at a time. Jobs for the same photo run in turn.
- Every time a job uses a working photo, the working set **must** record the use with the job's purpose. One table in the working set decides what each use refreshes:

  | Purpose | Priority | Refreshes |
  | --- | --- | --- |
  | Edit: the edit shown in a viewport | Viewport | The working photo and its edit's restart inputs |
  | View: other viewport work, such as Before images and color picks | Viewport | The working photo |
  | Auxiliary: navigator images and scopes | Auxiliary | The working photo |
  | Thumbnail | Thumbnail | The working photo |
  | Export | Export | Nothing |
  | Speculative | Speculative | Nothing |

- A working photo created only for an export **must** be released when the export finishes unless other use retains it.
- There is no single active photo. Recency, guards and one trimming order **must** give one photo and several photos the same protection.
- Trimming **must** return memory to the target through one ordering. Spare storage and cached uploads go first: whatever of them does not fit the target beside everything retained is freed, the oldest first, and the rest stays for the next render. Then it drops cached images, the optional checkpoints of photos that are not eviction protected, and preparation no retained photo owns. Then one recency pass drops whichever was used longest ago: an edit's restart inputs or a whole working photo that is not eviction protected. The optional checkpoints of an eviction-protected photo go last, only if the target is still exceeded. Keeping them means another photo's restart inputs or working photo can be dropped while the editing target still holds stages its latest edit does not restart from. Rebuilding those costs a decode and a graph rebuild when that other photo is next used, and it is accepted so that the photo being edited does not recompute a stage on its next change of control. A photo's own restart inputs go before the photo, so its sensor data, which needs a decode to rebuild, is dropped last. Each trimming step states an upper bound of what it freed, and retained memory is walked again only once that bound could have met the limit, so a trim walks memory a few times however many steps it takes and stops where walking after every step would. Walking after every step made trims on the render thread take 100–700 ms in the owner's traces.
- A render that completes **must** release every version that no image's latest render planned, so earlier values of a control are never kept. An edit **must** also record the stages its image restarts from, and each image keeps its own. A working photo can produce several images: a detail patch, the whole image, and a render that is not an edit such as a Before image. Each restarts from its own stages, because a patch computes them over its region alone and a Before image uses other settings. Each image therefore holds a stage in one version, and none replaces another's. Only an edit decides which stages the photo restarts from, so a Before image cannot displace the current edit's inputs. A photo's restart inputs carry the use of its latest edit, which orders them against other photos' inputs and working photos. In multi-edit, one change's inputs get adjacent recency across photos, so they leave close together. Valid stages the latest edit does not restart from, such as noise stages after a tone edit, are optional checkpoints and are dropped before any restart input.
- A working photo keeps its sensor data until it is evicted.
- Storage a finished render released **may** stay allocated as spare, and small read-only uploads **may** stay cached, so the next render reuses them. Both are resident memory. They are counted against the target when memory is trimmed, and the part over the target is the first thing released. Admission does not count them, because the next render allocates out of them.
- The render thread **must** be the one owner of trimming. An export and a calibration training each render on their own thread and leave spare on the device all share, so when one ends it asks the render thread to trim, which it does even when idle. No second trimming rule exists.
- Spare storage and cached uploads **must** be kept while a photo is open. A photo is open while it is shown or loading, whether or not it has work: a shown photo whose images are finished is open, and so is a photo just switched to whose settings are still being read. The app states this when it reconciles its photos, and the work plan carries it. It is not inferred from the plan's tasks. When no photo is open and nothing is left to run, run-ahead preparation included, the render thread frees all of them, since nothing would reuse them. There is no idle timeout while a photo is open.
- Every trim and release runs on the render thread, which checks for a moving photo view before it takes up any request, a clear and a new memory target included, and before the trim that follows a tick. Nothing is freed in a frame or while a photo view is moving. During a browser scroll the render thread keeps rendering the photo view, and trims after it as usual.
- Eviction-protected working photos **must not** be evicted, and each keeps the restart inputs of its latest edit. A working photo is eviction protected while the latest plan has unfinished work from it, or its photo is in the editing selection. No photo is protected for being viewed or selected most recently. Any other photo shown only with finished images, or kept as history, may lose its working photo whenever the editing targets need the room, and its next render reloads it. Protection is per working photo, so a Native photo left over from zooming in ages out normally. When eviction-protected photos alone exceed the target, the overage is reported instead of rebuilding them after every render.

## Cached images

- An image the GUI may show again but does not draw, such as a Before image after returning to After, **must** move into the image cache. The GUI **must** hold only a weak handle to it and take it back when it shows it again.
- Cached images **must** be dropped before any checkpoint or working photo. When the GUI finds a weak handle empty, it resubmits the job.
- The GUI **must not** report its own retained memory separately. The working set accounts for all of it.

## Admission and width

- The first non-speculative job in a tick **must** always run. Trimming after the tick returns memory to the target.
- Another job **must** be admitted only when its estimated peak fits the target alongside retained entries and admitted jobs. To make a Viewport job fit, admission **must** release cache: cached images first, then whatever the working set holds that no admitted job and no eviction-protected photo needs, in the trimming order. An eviction-protected photo's finishing input is not released for admission; it goes only when a trim meets the target. Its other optional checkpoints are released for admission like other cache. After the GPU runs out of memory, the retry releases the finishing inputs too. Admission is what makes the room of the second statement: the trim after a render returns memory to the target, and a job running alone may peak above it by its own render. Admission **must not** release cache that cannot make the room. When an upper estimate of all of it is less than the job lacks, the cache stays and the job waits its turn: a drag retries admission after every render step, and releasing each time made a six-photo drag show a third fewer updates. Work in other tiers runs wider only in free memory.
- A job that must load or prepare its working photo **must** start only when no other job is admitted. Loading beside admitted jobs was measured on 2026-12-03 (six cold Merrill HI patches after a zoom, M1 Pro, 6 GB target): the last patch arrived no sooner, 1.7 s either way, and the first arrived 0.8 s later, because cold patches are bound by GPU work and a group steps together. The source loader still reads the next original while a photo renders. A job that does not fit or must load alone retries after another job finishes or retires, after trimming frees memory, or when the target grows, not on every tick. Restating an unchanged target or submitting a newer value for the waiting target does not retry it: neither changes the memory it waits for.
- A patch that did not fit beside the admitted jobs **must** hold back whole images in its tier until memory changes and it retries, so whole images never take the room it waits for. Patches still take turns, and other work, such as picks, scopes and idle preparation, is not held. A first job that missed free memory with nothing admitted holds nothing back, since no admitted job will free room for it. A replacement at another tier is admitted by that tier's rules, so it tries again.
- Speculative jobs **must never** cause eviction. They run only when their delivered result fits in free memory. The target describes the steady state, so their transient peak is not counted.
- Width **must** be the number of jobs admitted under these rules. Users **must not** see a width or concurrency setting. Performance tests and profiling tools may cap width through one Scheduler setting that is off by default.
- One tick **must** contain jobs from one priority tier only.
- Every job **must** produce a memory estimate for every camera family, resolution, region, quality and diagnostic mode. The estimate is the peak new memory the remaining steps need: outputs accumulate, released inputs become spare storage that later outputs reuse, and each step's temporaries add while it runs. Diagnostics and profiling **must not** change estimates or admission. Until a case is covered, that job runs alone. Treat the gap as a defect to close, not a fallback.
- Between ticks, if retained memory has grown and admitted jobs no longer fit, the Scheduler **must** release cache as admission does and then return the latest-submitted jobs to the queue.

## Execution

- Every render **must** use one execution path. A job steps through its graph: traversal skips cached nodes and runs the next uncached node. Each tick, every admitted job takes one step, followed by one GPU wait. A single job is a tick of one.
- A tick with one job **must** wait for the previous tick's work, so one step stays in flight and the GPU does not idle while the next step is prepared. This bounds unfinished GPU work, and the storage it holds, to one step. A tick with several jobs **must** keep its work in flight the same way while every job has steps left. A tick in which jobs finish **must** also wait for their own work, once for all of them, so their results are complete before they are delivered. It does not wait for the work of jobs that continue. An error **must** wait for all submitted work.
- Each GPU device **must** keep one ledger of the engine's submissions, shared by every executor on it. Each submission gets an id, its tier and its work, and one completion callback. Waiting until a submission has finished, and with it everything before it, is the only wait for submitted work. A job records its last submission and waits for that alone. Waiting for everything on the queue remains for errors and for trims of the whole device. Diagnostic captures submit outside the ledger. Once the device is lost, wgpu keeps work-done and mapping callbacks pending, so every wait, a buffer mapping's included, fails then instead of polling forever. The device's one ledger owns its device-lost callback, of which wgpu keeps one, and marks the loss on the priority gate that everything sharing the device uses.
- **GPU work that did not run must never be delivered or kept.** macOS aborts command buffers under GPU contention, and wgpu counts them as complete. With a local wgpu-hal patch (`vendor/wgpu-hal/FOVEONIC.md`) the device advances a submission's fence value only after all its command buffers have finished and the failed ones are counted, so the work-done callback that retires a submission already sees its own failure. The ledger keeps every failed submission's id (failures are rare), and also marks a submission failed when wgpu drops its callback. A job fails when any submission from its first to its last failed; other executors' submissions lie between them, so their failures fail it too. A readback fails when its copy failed. A failed render keeps none of the stages it stored: they hold whatever their storage held before. Stages stored earlier stay valid, since a GPU write needs sole ownership of its storage, which a stored stage never gives. A job whose work did not run is retried once, alone, through the same rule as a job out of GPU memory, and fails if its work fails again. The app's previews are written to disk, so a preview fails when the device counted a failed command buffer while its work ran. Vulkan and DX12 report the equivalent, a device removed or timed out, as a lost device, which fails every wait; DX12 needs the same patch, because a removed device reports every submission as finished.
- Every engine submission **must** pass one admission, which is its only wait. The priority gate first holds it while a motion holds its tier, and work that can pause waits while higher demand lasts. Then Viewport work waits until the GPU time predicted for the unfinished submissions, plus its own, fits 8 ms, or nothing is unfinished. The 8 ms is a declared policy (`VIEWPORT_QUEUED_GPU_TIME` in `gpu/ledger.rs`): on an M1 Pro at 120 Hz, heavy drags missed refreshes with 16 ms queued and none with 8 ms. It is to be checked on a 240 Hz display. Work of lower tiers waits until at most one submission is unfinished. Higher demand never lifts this bound, so a lower tier never has more than two unfinished, and a newer or higher-priority job starts behind at most those. Nothing waits after it is submitted. Work holding an operation with no learned cost counts as the whole allowance, so it joins only an empty queue and the next Viewport submission waits for it at admission. That wait times it when the work outlasts the next submission's encoding. Work shorter than that stays unmeasured and keeps running alone, which costs nothing: it is done before the next submission is ready. A drag that brings new sizes therefore adds no waits.
- A submission's tier is stated, never inferred from missing context. Each executor is created for a tier, the scheduler restates its tick's tier, and work run through the priority gate states its own there. Viewport work never runs in a gate context, so its tier is its executor's.
- The bound is on predicted time, not on time. Costs **must** be learned per device as GPU time per workgroup, for each kernel and power-of-two size class, and per 4 KiB for copies and clears. A submission is charged only for an interval seen at both ends: it starts at its submission or at the completion before it, seen the same way, and a poll that found it unfinished ran after that start and at most 2 ms before the poll that saw it done. No operation outside the ledger may lie between it and the one before it in queue order. The priority gate owns the device's queue order: every queue operation runs under it, and the ones the ledger does not track count themselves there atomically with the operation. These are the app's frame submissions and the uploads its painter makes before them, its own empty flush when nothing is drawn, its texture uploads, preview and rotation submissions, and the engine's diagnostic readbacks. An upload counts when it is queued, since it runs ahead of the next submission, whoever makes it. Completions that one poll finds together, and the kernels of one submission, are seen only as their combined time, so a kernel learns its own cost only where it is timed apart from others. Once all of them are measured they scale together by how far the prediction was off, so kernels always submitted together, such as a color-field batch, keep the split they were first measured with and are predicted correctly together. A kernel new to measured company is charged the time beyond their prediction, and theirs stay as they were; if they took all of it, each takes its share by size, so the batch is measured from then on. With none measured the time is shared by size. Unmeasured work counts as the whole allowance, so it runs only on an otherwise empty queue. A single submission can take longer than the allowance.
- Admission re-checks motion and demand on every poll: work that can pause waits there while higher demand lasts. Work that cannot pause, such as a lower-tier tick of the scheduler, waits within its bound and gives way at its next checkpoint. An encoded submission is never withdrawn: that would need every dispatch to be fallible. The supersession of a viewport job is seen only at its next graph node. A place taken by admission and never submitted, as after a panic, is given back.
- Export **must** be an ordinary job: the same graph, stepped by ticks like any other, with file writing in place of display output when it finishes. The CLI **must** submit export jobs to a Scheduler with a target it chooses. Neither keeps its own execution path.
- Progress **must** be reported after the tick's GPU wait, so a step's progress can show one tick before its work has finished.
- Failure or cancellation of one job **must** retire its own submitted work before releasing its guard. Peers continue and settle independently.
- Output **must** be identical at every width. Every camera family **must** be eligible to run with others.
- GPU profiling **must** work at any width.

## Motion

Motion is part of the one priority order. It adds four entries that hold GPU work alone:

| Rank | Entry |
| --- | --- |
| 1 | The window is being resized, or the photo view is moving: a pan, a zoom or a loupe sweep |
| 2 | Viewport |
| 3 | Auxiliary |
| 4 | The browser is scrolling |
| 5 | Thumbnail |
| 6 | Summary |
| 7 | Export |
| 8 | Viewport work ran within the last 300 ms |
| 9 | Speculative |

- While a motion lasts, the tiers below it **must** give the GPU no work. Where each motion sits in the order is the whole policy, stated once in `priority.rs`. With several in force, a tier waits if any holds it.
- A motion holds GPU work only. Decoding, file reads and thumbnail reads are CPU work, delay no frame, and **must not** wait for a motion. Browser thumbnails are read on the CPU from cached previews and embedded images, so no motion holds them.
- The priority gate holds the motions. Everything that shares a GPU device shares one gate with the disk cache, so one question decides whether a tier may give the GPU work.
- Work asks the gate wherever it is about to give the GPU something: before it encodes a dispatch or a batch of dispatches, before it uploads, before it submits, and each time it polls for submitted work to finish. A held tier does none of these, in the middle of a job as at its start.
- A GPU step already running cannot be recalled. One step submitted just before a motion begins can still land in a frame. This is the accepted cost, and it is why motion stops steps from starting instead of relying on their size.
- While a photo view moves, the frame being drawn is the photo, so nothing ranks above the motion and Viewport work waits where it is.
- While the window is resized, its surface is reconfigured at each new size and every frame waits on the whole queue, so the resize ranks with a moving photo view and holds every tier. The app arms it when the window's size changes, through the same rest as the other motions. Presentation is a separate question with one answer: frames are presented through a Core Animation transaction only while AppKit reports a live resize.
- **A surface configuration must not race a GPU submission.** wgpu 30 waits for the queue to go idle before configuring a surface; a submission landing during that wait fails the configuration and drops, without running, the work-done callbacks it had collected, so a thread waiting on one sees a closed channel. Every surface configuration therefore runs through the gate's reconfiguration: it waits until no thread is inside a queue operation that can create a submission (a submit, or registering a work-done callback, which flushes pending writes), holds new ones, configures, and releases them. Every such queue operation off the UI thread, in the engine and on the app's navigator and preview threads, runs through the gate's `submitting`. The UI thread configures the surface itself, so its own submissions cannot race a configuration. The drain waits only for operations already under way, not for GPU work.
- Viewport work ran recently: an edit renders in rounds, and between rounds, and between slider values, the queue briefly holds no viewport work. Run-ahead work that submitted in such a gap delayed the next round: at native zoom on 8 Merrill photos, UI frames over two refreshes fell from 46 to 0 of about 7,200 when it waited (one M1 Pro at 120 Hz). The render thread arms this motion when it starts a viewport tick and again when the tick ends, so it rests 300 ms after the last viewport work ends, however long its steps take. The 300 ms is a declared policy (`VIEWPORT_WORK_REST` in `priority.rs`). It holds only Speculative GPU work, which includes the app's rendered previews: they too wait until 300 ms after viewport work.
- While the browser scrolls, the photo beside it **must** keep rendering. A photo that stopped rendering whenever the grid moved read as a fault. The cost is that a viewport render in flight can delay a scroll frame by up to one submission, which is at most one operation over the photo. The owner accepted that cost, and the release smoothness comparison measures it.
- A thread that serves several tiers **must not** stay held for a lower tier while work that outranks the motion is wanted. Work that higher demand can cancel waits on the gate, so that demand wakes it and it hands back as at any other checkpoint. The submission it was about to make may still go through. No timer rechecks.
- The render thread runs each tick at one tier, the highest with work. While a motion holds that tier the tick does not run, and the thread sleeps no longer than until the motion rests. A tick already running when a browser scroll starts finishes that tick.
- Rendered previews and the navigator are drawn on the app's preview and navigator threads. They ask the same gate before they start: previews as Speculative work, the navigator and scopes as Auxiliary work.
- A motion **must** state when it rests, 120 ms after the last movement for display motions and 300 ms after the last viewport tick ends for viewport work, and it ends then by itself. A frame that never arrives (a hidden or minimised window, a modal dialog) therefore cannot leave rendering and export stopped.
- Memory is not trimmed and storage kept for reuse is not released while a photo view moves.
- A frame **must not** wait on render work. The app talks to the render thread through calls that return at once.

### What tests prove and what is measured

Tests in the ordinary plan prove structure and never compare a time against a limit:

- Nothing is submitted while a photo view is moving, for Viewport, Thumbnail and Export work, and the work proceeds when the motion is ended or reaches its rest.
- A job of each tier that is between two GPU steps when a photo view starts to move submits nothing more until the view rests.
- During a browser scroll, Viewport and Auxiliary work submits and finishes while Thumbnail and Export work submits nothing until the scroll is ended or reaches its rest. With both motions in force, a tier waits if either holds it.
- During a browser scroll the render thread renders the photo view and leaves run-ahead work until the scroll rests.
- A browser scroll arms only the browser's motion, and a pan, zoom or loupe move arms only the photo view's. A browser scroll holds previews and not the navigator or scopes, and a moving photo view holds all three.
- Each motion holds exactly the tiers below it in the order, checked tier by tier.
- No motion holds CPU work at the Thumbnail or Summary tier.
- A window resize arms only its own motion, which holds every tier.
- Run-ahead work waits after viewport work: once a zoomed region is delivered, the rest of that photo is held, and it arrives no sooner than the rest after the region, even when the region's last step took longer than the rest.
- A reconfiguration waits for a queue operation under way and holds one that starts during it. A surface reconfigured 400 times while another thread submits, each through the gate, fails no configuration and drops no work-done callback; without the gate the same race fails configurations and drops callbacks on wgpu 30. A surface reconfigured while the app's preview path renders and reads back previews beside engine work fails no configuration.
- Run-ahead work waiting for a browser scroll gives way when the photo view asks for work. It is woken by that demand; the test would hang if it stayed held.
- Lower-tier work has at most two submissions unfinished.
- Against a fake clock and queue: the GPU time predicted for the queue never exceeds the Viewport allowance unless the queue was empty, while learned costs let several submissions queue together; a submission waits once, only before it is submitted; work that can pause is admitted only after higher demand ends; an aborted command buffer or a lost callback counts as a failure without leaving a wait hanging, and a lost device fails its wait; only intervals seen at both ends and clear of untracked work are charged; a tiny kernel is not charged the encoding after it; operations seen together share their time, and a new kernel beside measured ones takes only the unpredicted time; withdrawn places return.
- A lower-tier tick without a priority context keeps at most two submissions unfinished while higher demand lasts.
- From a cold start, with no cost learned, each tick waits for submitted work at most once. Against the fake clock, unmeasured work of a new size each time, with the app's frames between every submission, never waits after it is submitted and joins only an empty queue.
- Jobs that finish in the same tick wait once between them, and each is delivered with nothing it submitted unfinished.
- A job with a submission that did not run is retried once, alone, and delivered; when both attempts fail it fails, delivers nothing and leaves its photo none of their stages. A failed edit leaves the stages stored before it byte for byte, and jobs for one photo take turns when one fails. A readback whose copy did not run fails. On a real device, each submission marked failed is marked when it retires, never the one after it.
- One submission of an edited render makes at most four shader invocations for each stored sample of the photo, for one original of each family. The largest is the widening of the sensor codes, one invocation for each of a sample's three layers. So a submission is at most one operation over every layer of the photo, and never several operations queued together. This is a bound on work, not on time. Such a submission is far more than a slice of a frame, which is why motion stops submissions instead of relying on their size.
- The calls a frame makes on the render worker return while the render thread is held with work pending.

How long frames take is measured, not asserted. The smoothness harness records the median, p95, p99, p99.9 and maximum frame gap and the frames over budget for each interaction. Those numbers belong to the [release performance comparison](../releases.md#compare-performance-before-publication).

## Validation

- Compare outputs at width one and at wider widths for Classic, Merrill, Quattro and Quattro H, including Native regions and Reduced views, Quality and Speed.
- A slider drag while speculative work runs **must not** cause the next step to recompute upstream of the changed parameter.
- A Before render **must not** remove the current edit's restart inputs.
- Measure latency and memory against published 0.8.4 under the [release performance checks](../releases.md#compare-performance-before-publication).
