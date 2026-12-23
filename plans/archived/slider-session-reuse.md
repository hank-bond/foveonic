---
summary: "Native correctness tests reuse app sessions unless a job needs a clean start, retaining declared case isolation and independent photographic comparisons."
status: archived
---

# Slider session reuse

Slider sessions share launches. The owner deferred sharing across smoke and scenario jobs. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Implement the agreed [test session requirements](../../docs/specs/slider-test-sessions.md). The existing release candidate's serial validation continues while the pilot is prepared. Keep the owner's primary Mac available for separate rendering work and use the dedicated remote Mac for native checks.

- [x] Review a finite native case queue and per-case reset design with Sol.
- [x] Add an opt-in grouped runner and native session support without changing normal application behavior.
- [x] Check malformed groups, distinct gesture identities, evidence ownership, interruption and failed-case propagation.
- [x] Compare representative reused cases with separate launches using the same app, inputs and image comparisons.
- [x] Review the implementation, record the actual runtime benefit and select the release validation mode.
- [x] Complete the packaged release acceptance sweep using the selected mode.

The previous native driver read one manifest at application startup and closed after writing its result. Session reuse therefore required a native automation change and a new app build. Existing release-package proofs retain their original binary identities and cannot be relabeled as evidence for that new binary.

The first same-binary pilot passed all seven standalone cases. The grouped run passed mixed Exposure and its reversal gesture, then failed to change Color Range Saturation. Its complete initial settings, slider geometry and injected pointer coordinates matched the standalone run, but egui never reported dragging. The failed group and its later unrun cases remain unsuccessful. A session-only pointer reset and separate target-hover frame corrected the subsequent pilot. The precise egui hit-testing mechanism was not established.

The updated pilot passed seven standalone and seven reused cases for Merrill HIGH in the dark theme at Quality. It included nested color controls, monochrome noise, equal Exposure and a repeat of the initial mixed Exposure after unrelated edits. Complete per-photo initial settings, final captured settings, geometry and raw image bytes matched across modes. Independent process observations confirmed seven standalone application processes and one reused process. Sol independently checked the raw bytes, source files, settings and process evidence.

The first standalone command took 39.4 seconds and the reused command took 23.3 seconds. These are descriptive whole-command durations, including staging and independent fresh renders, from one ordered pair. Cache and run-order effects were uncontrolled. They do not establish application latency or a general speedup. Select opt-in reuse for the broader release correctness matrix. Keep process-boundary checks and latency workloads in their existing modes.

Final acceptance combines the passing 1,440-case matrix in 20 reused groups at source `ea35235` with all 46 non-matrix jobs on the signed `232e232` package from [release CI](https://github.com/hank-bond/foveonic/actions/runs/43879368810). Reviewed processing-source equivalence connects the matrix to the final package. Each proof retains its original source and binary identity. This is coverage of the 47 declared catalog jobs across those proofs. Publication was subject to the native access-violation risk recorded in the [release regression plan](./gui-release-regressions.md).

## Reuse by default

The owner decided that native correctness tests reuse an app session by default. A job needs a clean start only when it depends on how the app starts or stops: startup and first-render timing, first-run or upgrade behavior, shutdown, or a clean memory baseline. Reused sessions still start each case from explicitly applied, known state and compare it with a fresh render. The rule is recorded in the [session requirements](../../docs/specs/slider-test-sessions.md) and [acceptance coverage](../../docs/testing-coverage.md).

- [x] Declare `clean_start` with a reason in the acceptance catalog. It marks the ten latency jobs, `scenario-initial` (cold first render), `scenario-warm-disk` (creates its disk cache), `capture-save-exit` and `shutdown-pending` (save on exit). A test pins this set.
- [x] Make the slider matrix reuse sessions by default. `behavioral.py --clean-start` replaces `--reuse-session` and `acceptance.py --reuse-slider-sessions`, and acceptance passes it only to a slider job marked `clean_start`.
- [x] Rerun a failed group's checked cases alone, up to where the session stopped, and report carry-over separately from case failures. The run still fails.
- [x] Measure launches and duration before and after on the 32 GiB M1 Pro.
- [ ] Share launches between smoke and scenario jobs. Deferred by the owner on 2026-12-04: a warm launch reaches ready in about 0.4 s, so sharing would save an estimated 20–80 s per host on a full run, while smoke suites would need a native case boundary, per-case results and state resets. They keep one launch per job.

The lifecycle journey reopens folders inside one process, and the memory-pressure scenarios exercise app cache budgets rather than process memory baselines, so neither is marked.

On the M1 Pro, with the same build, batch verification and pruning, the change-gate slider selection (12 cases) took 23 seconds in 12 launches before and 17 seconds in 6 launches after. Classic HIGH in the dark theme (116 cases) took 172 seconds in 116 launches before and 109 seconds in 2 launches after. All cases passed in every run and no group needed reruns. The full release matrix declares 1,440 cases, which now run in 20 launches instead of 1,440; its complete before/after duration was not measured. These are whole-command correctness durations from single runs, not application latency.

A follow-up pass removed redundant per-case work without changing coverage. Reused slider sessions without a disk cache now advance from `Phase::Folder` directly to `Action::Initial` on the frame the folder listing lands, skipping the single-photo render that `clear_all` immediately discarded. Sample pruning in `verified_images.py` now checks the finalized report's recorded SHA-256 digests, path ownership, link count, byte length and pre-unlink identity stability without re-reading raw sample bytes or calling per-case `fsync`. `behavioral.py` accumulates coverage incrementally across cases. On the 12-case change-gate selection, steady-state reused case time dropped from 1.02 s to 0.86 s on the M1 Pro and from 1.48 s to 1.22 s on Linux with an RTX 3090, with all cases passing.

Group-level verifier batching now runs one `profile_pipeline --verify-batch` process per reused slider session group instead of one per case. After each request in `verify_batch.rs`, `engine.release_reuse_storage()` drains shared spare GPU buffers and cached LUT uploads so only the device, adapter and compiled pipelines cross requests. The runner chooses guard cases once per run or stripe (every 20th case in declaration order plus the final case on runs of two or more) and passes them to each group. Guard cases are excluded from the group batch and verified alone through the per-case fresh verifier path. Any abnormal batch exit or timeout fails every batched case in the group by name; when the verifier stopped at a failed request, the failure names that request, and a case that then passes alone is recorded as `batch-stopped`, not carry-over.
Reused slider sessions now also eliminate idle 20 ms timer waits when UI-driven transitions advance and use `PresentMode::AutoNoVsync` (read once from the parsed `Smoke` state), while keeping all 12 drag steps, hover/press/release frames, layout-stability frames and settled-frame render and presentation checks. Standalone scenarios and latency or smoothness jobs keep `AutoVsync` and normal pacing.
