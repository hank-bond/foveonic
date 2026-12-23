---
summary: "Small implementation plans track actionable steps, progress, discoveries, and checks."
---

# Plans

Start with the [roadmap](./roadmap.md) for priorities. Read the selected plan and its linked specifications. Keep one checklist for each piece of work. Discuss blockers and changes of direction with the owner.

The plans outline implementation work for review. Implementation begins with owner approval.

Every agreed behaviour change updates its specification. Write or extend a plan only for work that will take several passes or slices, or that belongs to a plan already open. A single fix or small change needs no plan.

Give an open plan a concrete next action and a way to tell when it is done. At tock, update the evidence, correct stale assumptions and name the next action. If the work landed or stopped, move it to the [archive](./archived/AGENTS.md). Transfer outstanding work to its active plan or record a reason to revisit it in the [backlog](./backlog.md). Leave uncompleted items unchecked in the historical record. Update the roadmap when priorities change.

Name plans by topic and give them no version targets. Write or update a plan as its work lands ([where planning lives](../docs/contributing.md#where-planning-lives)). Keep plans self-contained. Referenced filesystem paths must be checked in; do not cite temporary or ignored artifact locations. Summarize findings, methods, and limitations in the plan instead.

<!-- INDEX:START -->

<!-- Generated from document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

- **[app-event-stream](./app-event-stream.md)** Deferred proposal for observing application actions and results in order, with separate requirements for persistent photographic history.
- **[architecture-consolidation-remaining](./architecture-consolidation-remaining.md)** What the 2026-12 architecture consolidation left open: in-flight branches, approved follow-ups, deferred decisions and failures that predate it.
- **[archived/](./archived/AGENTS.md)** Archived plans record landed or set-aside work, its checks and findings, and what was left undone.
- **[backlog](./backlog.md)** Deferred work has a reason to resume and a link to the evidence that should inform that decision.
- **[coherence-cleanup](./coherence-cleanup.md)** Audit six areas for duplicated decisions and close each with evidence of what changed or why the remaining differences matter.
- **[comparable-runs](./comparable-runs.md)** Generate a render run from any revision and compare two runs for pixel changes and timing, and time every behavioral step, so release checks need nothing stored on one machine.
- **[general-raw-editor](./general-raw-editor.md)** Make Foveonic a general raw editor with Fujifilm RAF as the stress test: one camera description, steps with methods, one owner for an original, and a mosaic path to the shared RGB boundary.
- **[help-system](./help-system.md)** Rebuild control help as one source per control: a sentence on hover, folded detail, a guide link, generated facts and owner-reviewed text.
- **[merrill-defringe](./merrill-defringe.md)** Reduce the color fringes that Align layers leaves by matching the Merrill layers' local position and sharpness, as an off-by-default control for photographic review.
- **[merrill-layer-alignment](./merrill-layer-alignment.md)** Try moving the lower Merrill layers onto the top layer by offsets measured in each photo, as an off-by-default control for photographic review.
- **[monochrome-patch-latency](./monochrome-patch-latency.md)** Limiting the Merrill monochrome histogram to a zoomed patch makes the first zoom faster; in the app the background full-size image serves later moves, and only loupe moves stay slower.
- **[one-export-path](./one-export-path.md)** Track C of the coherence cleanup: one core export path for the app and the command line, one batch output naming rule, command-line flags generated from engine control descriptions, and export on the scheduler.
- **[one-shutdown-owner](./one-shutdown-owner.md)** Give the app one owner of shutdown: one signal every long-lived thread listens to, one way to start such a thread, and one place that stops and waits for them before GPU state drops.
- **[refactor](./refactor.md)** Compare prototypes and migrate one ownership boundary at a time, with photographic and performance checks for each handoff.
- **[render-memory](./render-memory.md)** Simplify buffer ownership, reuse and memory estimates under the existing scheduler.
- **[roadmap](./roadmap.md)** Prepare for new camera architectures and features by reducing how many places have to agree when one behaviour changes.
- **[self-contained-nodes](./self-contained-nodes.md)** Test typed graph ports, spatial reads, output ownership and shader dispatches on real render nodes.
- **[width-and-host-performance](./width-and-host-performance.md)** Speed up edits and renders by widening narrow GPU passes and removing repeated host preparation, one measured slice at a time.

<!-- INDEX:END -->
