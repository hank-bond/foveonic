---
summary: "Profiling tools record owned native sessions, summarize shared JSON reports, and flag known overlapping workloads."
---

# Profiling tools

Follow [profiling requirements](../../docs/specs/profiling.md) and [measurement usage](../../docs/profiling.md). Keep portable analysis separate from platform-specific capture. Do not add compatibility formats for historical parsers or one-off experiments.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[baselines/](./baselines/AGENTS.md)** Versioned performance observations preserve matched workloads, hardware and accepted output identities.

### Source files

- **[acceptance.py](./acceptance.py)** Run or merge selected acceptance evidence and report maintained user-path coverage.
- **[behavioral.py](./behavioral.py)** Run declared real-app slider cases across camera fixtures and report observed coverage.
- **[cache_workflow.py](./cache_workflow.py)** Check and report the multi-photo native-detail cache workflow.
- **[checkpoint_trace.py](./checkpoint_trace.py)** Explain observed graph rebuilds using task timing and scalar checkpoint snapshots.
- **[checkpoints.py](./checkpoints.py)** Analyze graph checkpoint storage and measured GPU ancestry without changing retention.
- **[compare.py](./compare.py)** Compare matched, uncontended native Off reports: a verdict from the trials' separation and fixed floors, and explicit optional regression budgets.
- **[correctness_cohort.py](./correctness_cohort.py)** Authorize owned macOS slider workers without weakening ordinary quiet-host checks.
- **[correctness_workers.py](./correctness_workers.py)** Schedule finite isolated slider groups and validate their complete case evidence.
- **[fetch_samples.py](./fetch_samples.py)** Fetch pinned external RAW samples and verify cached originals without replacing them.
- **[file_hash.py](./file_hash.py)** Hash profiling inputs and tools without retaining their contents, and reuse a settled file's digest within a run.
- **[image_replay.py](./image_replay.py)** Validate captured image identity and compare its pixels with independent fresh graphs.
- **[inputs.py](./inputs.py)** Stage owned test inputs and recipes without modifying the supplied originals.
- **[interaction_latency.py](./interaction_latency.py)** Describe comparable application workloads and summarize observed UI timing.
- **[loupe_motion.py](./loupe_motion.py)** Check retained loupe coverage and sustained input independently of render scheduling.
- **[native.py](./native.py)** Record shared native captures and inject explicit macOS pointer drags without changing app scheduling.
- **[perf_compare.py](./perf_compare.py)** Compare two app builds on the same latency workflows in alternating trials, and judge each change against their spread.
- **[pipeline_benchmark.py](./pipeline_benchmark.py)** Record a render run from any revision and compare two runs by case for timing and pixel changes.
- **[prepare_inputs.py](./prepare_inputs.py)** Resolve tracked test recipes and explicit photo aliases into portable runner inputs.
- **[process_memory.py](./process_memory.py)** Identify owned macOS processes, guard their OS-accounted physical footprint, and read each owned child's exact whole-process peak memory from the kernel when it exits.
- **[render_fingerprints.py](./render_fingerprints.py)** Render the same cases with two revisions and compare their floating samples and exported TIFFs.
- **[render_matrix.py](./render_matrix.py)** Record exact rendered samples across an explicit camera and preview matrix.
- **[resources.py](./resources.py)** Sample settled macOS memory at explicit boundaries in an owned headless render run.
- **[results.py](./results.py)** Report shared preview-scale assertions and exact image comparisons across test drivers.
- **[rust_test_inventory.py](./rust_test_inventory.py)** Group ignored Rust tests by the markers in their ignore reasons and print pinned, serial libtest commands without running tests.
- **[scenario_checks.py](./scenario_checks.py)** Check declared scenario actions and intended edits independently of image replay.
- **[scenario_memory.py](./scenario_memory.py)** Join a scenario's GPU memory log with its trace: per step and per node what admission estimated and what graphs allocated, held memory, device usage, and what admission's memory decisions cost.
- **[scenarios.py](./scenarios.py)** Run declared real-app diagnostic scenarios with isolated inputs and shared Perfetto artifacts.
- **[slider_sessions.py](./slider_sessions.py)** Run finite slider correctness groups in one owned app, then check each case after exit.
- **[smoothness.py](./smoothness.py)** Record and compare portable UI hitching, single/multi-edit consistency, and GPU saturation.
- **[summarize.py](./summarize.py)** Summarize declared aggregate benchmark JSON; native SDK captures use trace_analysis.py.
- **[trace_analysis.py](./trace_analysis.py)** Query real Perfetto captures for loss, scenario correctness and shared-clock latency.
- **[verified_images.py](./verified_images.py)** Remove only verified raw samples from complete successful GUI slider cases.
- **[watch_workloads.py](./watch_workloads.py)** Check and record actual app, compiler and measurement processes that can contaminate timings.
- **[wide.py](./wide.py)** Compare opt-in wide-rendering mechanisms with pinned inputs and separately classified timing evidence.
- **[wide_native.py](./wide_native.py)** Compare experimental polling intervals through existing background-window application scenarios.
- **[wide_replay.py](./wide_replay.py)** Compare probe outputs with an independently frozen ordinary renderer using exact snapshots and geometry.
- **[wide_stress.py](./wide_stress.py)** Check wide-probe memory observations and independent settlement after submitted-work interruption.
- **[wide_suite.py](./wide_suite.py)** Run the bounded wide-rendering investigation serially and preserve each independent experiment's evidence.
- **[worker_resources.py](./worker_resources.py)** Resolve slider-worker guards and admit finite groups within a child-memory budget.

<!-- INDEX:END -->
