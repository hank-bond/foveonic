---
summary: "Audit six areas for duplicated decisions and close each with evidence of what changed or why the remaining differences matter."
---

# Coherence cleanup

**Next** — Review the [two-control reproduction](./refactor.md#b1-preserve-the-request-through-an-edit) with the owner. The [exposure trace](../docs/interactive-rendering-architecture.md#what-an-edit-writes) found a difference in how the GUI and core preserve request values.

**Done** — Each track identifies the single owner or explains the remaining split. Review the result against [one owner and one path](../docs/architecture/principles.md#keep-one-owner-and-one-path) with the owner before starting RAF.

The [original decisions and measurements](./archived/coherence-cleanup.md#scope-and-order-owner-2026-12-05) explain the scope. Keep a change when it removes more complexity than it adds and fixes a bug, improves a measured workflow or gives us a reproducible check. Discuss each design before implementation.

## Tracks

- [ ] **A. Cache and memory.** Reconcile retention changes with the [ledger](./one-memory-ledger.md) and [scheduler protection rules](./archived/render-scheduler.md#slices). Check visible photos, restart inputs and the GPU budget. Take one rule at a time and stop when a slice no longer removes a special case or regresses latency.
- [ ] **B. Application state.** Check who owns edits, settings writes and import history. Trace readiness and camera family per photo, the two meanings of normalization and any reliance on the selected photo. Check automatic values from one render reply after D settles the Dehaze input.
- [ ] **C. Export and controls.** The shared conversion and control paths landed. The [Quattro validation follow-up](./one-export-path.md#decisions-for-the-owner-to-check) addresses a second list of supported settings. Keep the manual release checks explicit. Compare camera defaults for an unedited Merrill photo, including noise reduction, in the app, CLI and render cases. Finder integration depends on that path.
- [ ] **D. Camera and finishing.** Trace shared linear edits, settings read by each camera, sample density, method names and the [whole-photo input](./archived/whole-photo-companion.md). If the boundary requires changing saved recipes, stop and raise [recipe organisation](./general-raw-editor.md#work) with the owner.
- [ ] **E. Shutdown.** Review the [scope and join policy](./one-shutdown-owner.md#approach) against existing joins and prove safe exit during startup and ordinary use.
- [ ] **F. Test harness.** Private capture comparisons have been removed. Decide with the owner which excluded timing probes to keep outside the test suite, how to cover the three Quattro tests with an unpinned DP3 input and whether to run the macOS footprint check alone. Check direct smoke jobs against the scenario driver, named waits and low-density displays. Reconcile [comparisons](./comparable-runs.md) with the [maintained inventory](../docs/testing-coverage.md).

## Closeout

Review outstanding [scheduler naming and comments](./archived/render-scheduler.md), stage reporting alongside traces, and the [wgpu upgrade evidence](./archived/coherence-cleanup.md#carried-from-090). The engine already uses wgpu 31. Keep remaining verification separate from the upgrade itself. Ratings, As Shot and step-based settings belong to the [general editor](./general-raw-editor.md#work). Move deferred work to the [backlog](./backlog.md) with its reason.
