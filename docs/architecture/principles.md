---
summary: "Architecture changes put one owner and one path per concern first, build features from a few general primitives, then responsive culling and one reviewable conceptual improvement at a time."
kind: reference
---

# Design principles

The [render orchestration requirements](../specs/render-orchestration.md) record the workflow and execution goals. These principles guide how we reach them.

## Keep one owner and one path

This is the first principle. Each concern has one owner and one path. When two pieces of code hold the same value or answer the same question, someone has to keep them in agreement, and that is where this project's bugs have come from. Remove the second path. Do not add handling for the cases where the two disagree.

Apply it in these situations. Each example is something this project built the other way and then had to undo.

- **When you need a value that already has an owner, read it from the owner.** The selected photo's settings lived in the app, in the editing runtime and in the sidecar session. Each frame copied them back and forth. A paste could be overwritten by a file read that finished later, because two copies each thought they were current. Now the editing store owns loaded settings and everything else reads from it.
- **When you change a value, send the owner an edit that names the change.** The panel edited a copy of the first photo's settings, and a diff worked out the edits afterwards. With several photos selected, the diff saw only the first photo, so a change that depended on each photo's own values could miss the others. Writers now name their change, and the store applies it to every target.
- **When a new case needs loading, saving or rendering, make it an input to the existing path.** The selected photo had its own sidecar load with its own ready, writable and dirty flags beside the path every other photo used. Rendering had five paths: serial, wide for one camera family, borrowed native sessions, preview prefetch, and fresh renders for the CLI. A new case is a priority or a target on the one path, and never a sibling of it.
- **When you need an answer something else already gives, ask it.** "Is this view still loading" was decided by the planner and again by a separate busy check. Memory admission was decided in the engine, in the GUI with hand-tuned constants, and again for prefetch. If the owner's answer is not enough, improve the answer there.
- **When you need a fact about a photo, read it from its one source and wait if it has not arrived.** The camera family was read from rendered metadata, or full metadata, or capture properties, whichever had arrived, and recipe resolution worked it out again. Photo size arrived by two routes. Now each photo has one summary, read once.
- **When something works on one item or many, write it for many.** Single-photo editing and multi-photo editing were separate paths with separate rules for automatic values. One photo is now a selection of one.
- **Derive the interaction from the operation.** A [menu choice](../specs/editor-interactions.md#dropdowns) can reach fewer photos than its parent control. Use the same participants for display, hover and application. Keep presentation choices such as headings in the GUI. Judge the resulting edits against the operation applied to each photo alone.
- **When a change always needs a follow-up step, the owner does it as part of the change.** After a recipe changes, the inspection choice may no longer be valid, and a recipe must fit its camera. Paste, editor actions and two places in the app each call the inspection check themselves. The camera fit runs in the store, again in the worker and again in core edits. A new writer that forgets the call leaves the state invalid.
- **When a fix needs a flag, a special case or a retry so that two paths agree, merge the paths.** The need for it is the signal that there are two paths.
- **When a test changes state, it does what a user would do.** Smoke scenarios wrote settings straight into app fields, so they did not exercise the path a real edit takes. Tests now write through the same edit the app uses, or through input events.

The cleanup that applies this principle started in 0.9.0. The [coherence cleanup plan](../../plans/coherence-cleanup.md) lists what remains.

## Build features from a few general primitives

When features look different, find the one operation they share and make it the primitive. A primitive is small, knows nothing of its callers, and handles every case through its inputs. A feature is a choice of input and a reaction to the result. Generality comes from finding that operation, not from options, modes or flags.

Aim for conceptual composability. One useful test is whether the result of an operation can serve directly as input to another use of it. In the [editing design](./design.md#from-a-gesture-to-a-recipe), applying a partial recipe can produce another partial recipe that reverses the edit. The caller decides whether to keep it for undo or redo.

- **Paste, presets, defaults and conversion apply a map of control ids to a photo.** One apply serves them all. A partial preset is a smaller map, and anything the map does not name stays as it was. The sources differ only in where the map comes from and in what the caller does with the entries the photo could not take.
- **A batch is many jobs submitted to the scheduler, not a loop around one job.** The scheduler already runs many jobs within the memory budget.
- **The app and the command line are two hosts of one scheduler and one export.** A host answers the scheduler's questions. It never renders around it.

A missing primitive shows as a loop that repeats what one submission could do, a flag that changes a function's behavior for one caller, a variant for each host or camera family, or a list kept in step with another by hand.

Test a primitive with a use it was not built for. A small headless host, a new camera family or a new recipe source should use it unchanged. If a new use needs the primitive to learn about it, the boundary is in the wrong place. Keep primitives readable: simple and general, not dense.

## Decide when to refactor

Before starting a feature, name the decision it needs to change. If the current design would force a second owner, break an existing workflow or prevent a meaningful test, isolate that decision first. Otherwise use the smallest working version of the feature to reveal which boundary needs to move. Keep the refactor independently checkable and leave unrelated cleanup for a concrete use.

## Discover a contract across real uses

Start a redesign with an outcome someone can observe. Survey the range of behaviours before settling on primitives. For each, trace a real caller through the handoff and ask what the next owner actually needs. Separate required behaviour, a policy we can change, and an accident of the current implementation. Try removing the accidental work.

1. Find the few facts only the caller knows. Give each one a single owner. List what the shared code could compute from those facts and what it would still have to observe or estimate at runtime.
2. During tick, try two to four materially different ways to divide those responsibilities. Include the simplest working approach. Run an ordinary case and the hardest known failures through each. Compare the decisions, work and resource lifetimes alongside the results.
3. Set aside a different real use to try once the contract works. Can it compose the same operations without a new mode, another list to keep in sync or knowledge of the caller in the shared code? Trace the first point where it cannot. Reconsider both sides before generalising.
4. Record what became derivable, which choices disappeared, what remains exceptional and which uncertainty could change the decision. During migration, track how often a new use forces a change to the contract and why. Use that evidence at the [next handoff](../../plans/refactor.md#migration-loop).

For example, nodes describe their ports and required input regions. The graph can work backwards from a requested output to the pixels each upstream node must supply. It can do this for a loupe without knowing what a loupe is. Whether a previous result is still resident is a separate observation.

## Align each slice with the three goals

Review maintainability, latency and future execution flexibility together, using the [agreed goals](../specs/render-orchestration.md#agreed-goals). Explain which responsibility becomes clearer, which coordination or waiting cost is removed or made measurable, and how application contracts remain independent of how many photographs the [Scheduler](../specs/render-scheduling.md) runs together. Follow the [refactor priorities](./design.md#choosing-a-refactor-design) when weighing the results. Measure the benefit of running wider rather than assuming it.

## Optimize the interaction

Judge progress by how quickly someone can cull and edit a collection. Avoid unnecessary work and reuse valid data before optimizing individual node arithmetic. Background preparation is useful only when its foreground latency and memory costs are acceptable. Running photographs together is worthwhile only when their working photos stay in memory. Avoid thrashing before running wider.

## Give each decision one owner

Requested edits, work coordination, numerical validity and displayed results have different responsibilities. Each needs a clear authority. A derived summary or cache must not become another writable copy of requested state. Share decisions at their owning boundary so callers do not reconstruct policy through scattered conditions.

## Make meaningful choices explicit at their owner

When a choice affects correctness, performance or ownership, require the code that owns it to state the choice. Prefer a required typed argument when callers own the decision. Adding that argument lets the compiler identify every caller that needs review. If the implementation already knows the answer, keep the decision there.

Use a default when one natural choice works in every context, such as starting an empty collection. For [scratch planes](../specs/render-nodes.md), the node knows whether it needs zeros. The allocator knows whether it needs to clear a recycled buffer to meet that requirement.

## Use few concepts with explicit boundaries

Prefer ordinary functions and collections. A planner can be a function of current requests and availability. It need not be another manager, thread or registry. Add a mechanism with its first concrete use. Keep operation implementation separate from the control flow that decides whether and when it runs.

Known consumers can use typed messages and explicit handler calls. Use library channels across threads. Track the application glue each unit adds, including which ready-made primitive could replace it. If a full synchronization or subscription primitive becomes necessary, use a library rather than recreate it.

## Preserve useful distinctions

Source identity, processing reuse and permission to display a result answer different questions. Disk readiness does not mean processing is prepared. Cancelling obsolete work differs from yielding still-useful work. Keep these distinctions where consumers need them, with names the owner understands.

## Judge a boundary by what has to change

Organise crates around responsibilities. Name the decision a crate owns and which dependencies the compiler should rule out. File layout helps navigation. A successful extraction lets a contributor change the decision in one place.

Separate the amount of work from the difficulty of isolation. Updating dozens of callers to use the same declaration can be routine. Moving a single field can expose a hidden assumption if the move forces a change to scheduling, caching or how a photo looks.

When that happens, pause the move. Identify the assumption and the smallest case that exposes it. Test both explanations. The current owner may be taking on another responsibility, or the proposed boundary may separate decisions that belong together. Try a different division of work before adding an adapter, a second owner or a special case. Bring any change of scope to the owner.

## Test an abstraction by simplifying its callers

A migration is an opportunity to redesign the code being moved. Start with the responsibility the new contract assigns it. Given that contract, how would we deliver the required behaviour today? Prefer that simpler implementation when it preserves the required results and performance, even if several callers share the old pattern.

Try an ordinary case and one that looks awkward. Trace the unusual behaviour to a consumer, a correctness requirement or a measured benefit. [Check who depends on a result](./design.md#choosing-a-refactor-design) before removing it. Agree on any change to supported behaviour with the owner. If the old implementation creates the edge case, remove its cause there.

For example, an early migration of [Merrill column correction](../../crates/foveonic/src/nodes/color/reconstruction.rs) budgeted two scratch planes even when correction was disabled. The node now declares both planes only when it runs the correction. The allocator needs no rule for disabled corrections.

Before expanding a shared contract, show which requirement still fails with the simpler caller and why the shared owner should handle it. Check the change against the callers the contract already serves.

Revise or discard the abstraction if callers still have to reproduce the decisions it should own, or if the complexity just moves into shared code. Keep a genuine outlier local when possible. If it needs a separate redesign, record what makes it different and when to revisit it.

For example, zoom and the loupe can both ask for pixels in a region. Try expressing both requests with the same content and geometry. The editor still decides how to position the loupe and which textures to composite. A shared request that makes the engine interpret those display choices would move the complexity across the boundary.

## Prevent invalid states at the source

Before designing a fix, trace how a supported caller or an external event can produce the condition. An injected state shows what would happen if it existed. If only the test can create it, stop there.

For an invalid state, change the operation that creates it so every consumer can rely on the same guarantee. Test that operation through its callers. For a legitimate failure such as a GPU refusing an allocation, inject the failure at that boundary and exercise the real recovery path.

## Stop when the simple approach works well

Start with the simplest mechanism that captures most of the benefit. Add complexity only when a representative workflow shows a meaningful improvement for the user. Include the cost of making the decision and any extra work it causes. If the simpler version meets the requirements and the difference is small or inconsistent, keep it. Record what would justify revisiting the choice.

For example, keeping a useful input can make a slider responsive. Giving it up to run more photos together can force another decode. Measure how soon the last photo updates across a sequence of edits. A wider batch or a more accurate estimate alone does not justify a new policy.

## Justify each design choice

When moving from tick to tock, point to a real case that gets better with each proposed mechanism. Evidence can be a mistake the compiler now catches, a decision a new caller no longer has to repeat, a failing test that now passes or a measured cost that falls. Compare against the simplest working approach. Include the cost of creating, maintaining and removing any extra state. If the benefit depends on a future use, record what would make it worth revisiting.

Give a coding agent one obvious way to perform each common operation. When an agent makes a mistake, reproduce it and identify the choice that allowed it. Fix the instance and remove that choice for future callers where practical. For example, if the planner and a node disagree about an output size, have both use the port declaration. Keep the rule in the stable layer that owns it.

Use the tick to find the simplest effective fix. Compare removing a decision with using an existing type, engine check, lint or behavioural test. Weigh the likelihood and impact of recurrence against the code, maintenance and routine work each option adds. A hypothetical mistake alone does not justify a new mechanism. Replay the observed failure to verify the fix covers the class of error.

For a failure visible only in measurements, a diagnostic or profile can provide enforcement if a [required release check](../releases.md#compare-performance-before-publication) runs it and blocks publication on an unresolved regression. An optional report helps investigation but cannot prevent a recurrence from shipping.

For example, a [rendering trial](../../plans/refactor.md#output-geometry-and-memory-estimates) timed repeated queries against a precomputed table of output sizes. Admission computes the plan once. Judge the table by the cost of building, using and retaining it for that one query.

## Build one understandable change

Start each unit with a conceptual pass: define meanings and owners, identify existing synonyms or overloaded terms, and review the proposed names. Use the agreed vocabulary consistently in contracts, code, tests and documentation. Implement the smallest complete production slice, explain the result, obtain owner review and revise the next step. Use [tick and tock](../../AGENTS.md#tick-and-tock) to explore alternatives and leave one supported implementation.

## Let implementation correct the plan

Maintain the [implemented map](../interactive-rendering-architecture.md), vocabulary and active plan as each slice lands. Record what was learned and the next unresolved choice. A high-level direction does not justify silently combining several concepts into one large refactor.

This approach draws on UIX's [principles](https://github.com/hank-bond/uix/blob/main/docs/architecture/principles.md) and [human-paced implementation](https://github.com/hank-bond/uix/blob/main/docs/architecture/human-paced-implementation.md), adapted to this application's numerical and interactive contracts.
