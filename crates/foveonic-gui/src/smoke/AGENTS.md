---
summary: "Native app checks keep scenario expectations separate from shared input, capture and observation support."
---

# Native application checks

Follow the parent GUI source instructions and the [behavioral testing plan](../../../../plans/archived/behavioral-testing.md). Keep each feature's actions, readiness and assertions together. Shared support observes application behavior without reproducing processing or scheduling policy. Preserve the opt-in environment, stable scenario names and evidence formats.

Run performance checks serially on a quiet host. Correctness slider groups may run concurrently through the explicit bounded [cohort runner](../../../../scripts/profiling/correctness_workers.py), following [session isolation requirements](../../../../docs/specs/slider-test-sessions.md). Keep controlled delivery pauses separate from natural latency measurements. Independent test expectations must remain distinct from the application state they check.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[background.rs](./background.rs)** Drives a foreground exposure edit after a real import batch starts.
- **[browser_journey.rs](./browser_journey.rs)** Exercises browser commands and search against independently declared staged paths.
- **[cache_workflow.rs](./cache_workflow.rs)** Measures Smart detail viewports while several photos receive shared exposure edits.
- **[capture.rs](./capture.rs)** Saves existing smoke checks through the shared capture controller without changing their actions.
- **[choices.rs](./choices.rs)** Drives the shared white-balance menu and Tone bypass through egui input.
- **[collection.rs](./collection.rs)** Exercises bounded editing in a large folder of explicit source aliases.
- **[damaged.rs](./damaged.rs)** Checks recovery after the running app attempts to load an isolated truncated RAW.
- **[display_profile.rs](./display_profile.rs)** Applies a wide-gamut profile in the display check, through the Display profile setting, as the host's monitor profile and across the test monitor's Advanced Color modes, and asserts that the window's colors shift only where the host does not convert.
- **[journey.rs](./journey.rs)** Tracks independent per-photo Exposure expectations for native journeys.
- **[keys.rs](./keys.rs)** Sends key presses through egui-winit in the running app and checks that each workspace shortcut runs, or leaves a focused text field alone.
- **[lifecycle.rs](./lifecycle.rs)** Exercises recipe persistence and import review in the running application.
- **[loupe.rs](./loupe.rs)** Exercises held native-detail gestures, cancellation and the loupe on unedited viewport photos in the real app.
- **[mod.rs](./mod.rs)** Captures opt-in native workspace checks and the recipe-driven README image using isolated real GPU frames.
- **[monitor_profile.rs](./monitor_profile.rs)** Assigns the window's monitor a profile through the host, as a person would in the system's color settings, and puts the host's state back afterwards, also after a run that was killed.
- **[motion.rs](./motion.rs)** Drives a timed pointer path across native input frames without slowing the path when drawing stalls.
- **[multi_edit.rs](./multi_edit.rs)** Exercises bounded multi-photo selection, edits and retained image delivery.
- **[pan.rs](./pan.rs)** Times native detail through zoomed pans or loupe moves, and records when the background full-size image takes over.
- **[person_input.rs](./person_input.rs)** Keeps a person's pointer and keyboard input out of a running check.
- **[rotate.rs](./rotate.rs)** Keeps rotation smoke gestures, readiness and assertions with their capture steps.
- **[scenarios.rs](./scenarios.rs)** Runs declared native diagnostic cases through the existing application and capture controller.
- **[screenshot.rs](./screenshot.rs)** Loads the fixed README screenshot recipe and defines its capture steps.
- **[selection.rs](./selection.rs)** Drives and observes a bounded viewport selection journey during held delivery.
- **[slider.rs](./slider.rs)** Drives and records a real multi-photo slider gesture in a native scenario.
- **[smoothness.rs](./smoothness.rs)** Drives timed pan, zoom and loupe motion both idle and under active GPU compute to measure UI hitching.
- **[source_loading.rs](./source_loading.rs)** Proves a ready photo can be edited and rendered while another source load is held.
- **[test_monitor.rs](./test_monitor.rs)** Takes the monitor that the launch opened the window on, such as a virtual test monitor, as the display check's test monitor, switches its Advanced Color modes as a person would in Display settings and captures what Windows presents there, switching the modes off again afterwards, also after a run that was killed.
- **[transitions.rs](./transitions.rs)** Runs replayable transitions through the existing native scenario.

<!-- INDEX:END -->
