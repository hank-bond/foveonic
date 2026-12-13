---
summary: "Small implementation plans track actionable steps, progress, discoveries, and checks."
---

# Plans

Read the selected plan and its linked specifications before work. Update checklists and findings as work proceeds. Discuss blockers with the owner and correct assumptions when evidence changes them. Keep lasting requirements in specifications.

The plans outline implementation work for review. Implementation begins with owner approval.

Every agreed behaviour change updates its specification. Write or extend a plan only for work that will take several passes or slices, or that belongs to a plan already open. A single fix or small change needs no plan.

Archive a plan in [`archived/`](./archived/AGENTS.md) once its main work lands or no one is working on it. Move each follow-up still wanted into the open plan that will do it; record the rest as left undone in the archived plan rather than marking them complete. An open plan has a next step someone is working on. Archived plans preserve historical findings and limitations, not current implementation instructions.

Name plans by topic and give them no version targets. Write or update a plan as its work lands ([where planning lives](../docs/contributing.md#where-planning-lives)). Keep plans self-contained. Referenced filesystem paths must be checked in; do not cite temporary or ignored artifact locations. Summarize findings, methods, and limitations in the plan instead.

<!-- INDEX:START -->

<!-- Generated from document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

- **[app-event-stream](./app-event-stream.md)** Recorded direction, not started: one ordered stream of what the app does, with undoable actions and short-lived observations, so undo history and test observation share one primitive.
- **[archived/](./archived/AGENTS.md)** Archived plans record landed or set-aside work, its checks and findings, and what was left undone.
- **[behavioral-testing](./behavioral-testing.md)** Extend real-app interaction checks and diagnostic feedback across camera families without binding behavior to the current render architecture.
- **[classic-coverage](./classic-coverage.md)** Complete ordinary color rendering and editable DNG export across all pre-Merrill Sigma Classic cameras.
- **[coherence-cleanup](./coherence-cleanup.md)** Finish removing duplicated owners and near-duplicate paths in the release after 0.10.0, before RAF support starts, in six tracks with a test of value for each.
- **[comparable-runs](./comparable-runs.md)** Generate a render run from any revision and compare two runs for pixel changes and timing, and time every behavioral step, so release checks need nothing stored on one machine.
- **[complete-reference-algorithms](./complete-reference-algorithms.md)** Track remaining reference-algorithm follow-ups and the completed default photographic output resizer.
- **[cross-scale-reuse](./cross-scale-reuse.md)** Serve a requested buffer from the same buffer cached at a finer scale, as an engine capability enabled in Speed first and compared node by node.
- **[damaged-originals](./damaged-originals.md)** Three donated SD1 Merrill files: one healthy, two damaged; follow-ups for reporting, batch continuation and rescuing the embedded JPEG.
- **[defect-sets](./defect-sets.md)** Replace the dense per-pixel defect-flag maps with sparse structures chosen from an inventory of their producers and readers, then record when future nodes should use each pattern.
- **[disk-warm-cache](./disk-warm-cache.md)** Deferred idea: use the disk cache as a warm tier of processing checkpoints under the memory cache, with the measurements that motivate it.
- **[display-color-management](./display-color-management.md)** Integrate ICC-derived display limits, managed macOS presentation and gamut-preserving previews.
- **[dng-export](./dng-export.md)** Implement uncompressed uint16 DNG export through the existing TIFF writer, with baked technical corrections and one embedded appearance; evaluate compression later.
- **[general-raw-editor](./general-raw-editor.md)** Make Foveonic a general raw editor with Fujifilm RAF as the stress test: one camera description, steps with methods, one owner for an original, and a mosaic path to the shared RGB boundary.
- **[gpu-memory-limits](./gpu-memory-limits.md)** Keep discrete GPUs inside their memory: catch and retry out-of-memory, give GPU memory its own limit, and let the owner choose the GPU.
- **[gpu-output-mismatch](./gpu-output-mismatch.md)** Intermittent GPU output differences remain unresolved, with strict regression checks and retained investigation evidence.
- **[help-system](./help-system.md)** Rebuild control help as one source per control: a sentence on hover, folded detail, a guide link, generated facts and owner-reviewed text.
- **[interactive-rendering-follow-ups](./interactive-rendering-follow-ups.md)** Leftovers from the interactive rendering foundation and smooth editing: Quattro and Classic regions, reduced-scale patches, decoding into staging, budget costs, measurements owed and the process-footprint check.
- **[linux-packaging](./linux-packaging.md)** Package the Linux app as a desktop application through a tarball, Nix flake, AppImage and Flathub under one app ID.
- **[loupe-motion-diagnostics](./loupe-motion-diagnostics.md)** Attribute loupe-motion stuttering through sustained input and native presentation timing before changing scheduling.
- **[monochrome-patch-latency](./monochrome-patch-latency.md)** Zoomed Merrill monochrome patches compute the whole-frame histogram before the patch is cut, so they cost 1.6–1.8 times a colour patch per photo until the histogram is limited to the patch.
- **[multi-edit](./multi-edit.md)** Implement independent viewport editing selection, Pointer-only selection routing and shared mixed-value controls before finalizing memory policy.
- **[one-export-path](./one-export-path.md)** Track C of the coherence cleanup: one core export path for the app and the command line, one batch output naming rule, command-line flags generated from engine control descriptions, and export on the scheduler.
- **[one-memory-ledger](./one-memory-ledger.md)** Hold derived products in memory stores that share one ledger, so one budget and one trim order replace the fixed splits and per-cache trim rules.
- **[one-original-reader](./one-original-reader.md)** Take everything from an original through one read-through reader that reads each part once, in display order, and hands the same bytes to the disk cache.
- **[one-shutdown-owner](./one-shutdown-owner.md)** Give the app one owner of shutdown: one signal every long-lived thread listens to, one way to start such a thread, and one place that stops and waits for them before GPU state drops.
- **[performance-diagnostics](./performance-diagnostics.md)** Integrate the owner-approved Perfetto recorder and application scenarios, then validate causal coverage, capture completeness and overhead before renderer experiments.
- **[render-scheduler](./render-scheduler.md)** Replace the separate serial and Merrill-only wide paths with one core Scheduler, working set and priority order before releasing 0.9.0.
- **[sectional-rendering](./sectional-rendering.md)** Reduce native sectional rendering work through explicit input support and measured Whole comparisons.
- **[self-contained-nodes](./self-contained-nodes.md)** Move each render node into one self-contained module that implements the render node contract, after surveying how today's 115 operations differ from it.
- **[shader-helpers](./shader-helpers.md)** Share the precise-arithmetic shader helpers that 37 shaders copied: one function per exact variant, then variants merged where outputs stayed identical.
- **[slider-session-reuse](./slider-session-reuse.md)** Native correctness tests reuse app sessions unless a job needs a clean start, retaining declared case isolation and independent photographic comparisons.
- **[startup-watch](./startup-watch.md)** Fail a test launch whose workspace is not ready within its host's limit, so a startup that waits forever for frames reports what it saw instead of hanging.
- **[upstream-wgpu-issues](./upstream-wgpu-issues.md)** A wgpu defect for the owner to file upstream: Metal command-buffer aborts counted as completed.
- **[web-build](./web-build.md)** Make the browser build a supported build and test target with one platform owner, cooperative scheduling and a scripted check against native exports.
- **[whole-photo-companion](./whole-photo-companion.md)** Let a node declare that it needs the whole photo at a fraction of its input size, and have the engine supply it once per render, starting with Adaptive Tone on Merrill.
- **[width-and-host-performance](./width-and-host-performance.md)** Speed up edits and renders by widening narrow GPU passes and removing repeated host preparation, one measured slice at a time.

<!-- INDEX:END -->
