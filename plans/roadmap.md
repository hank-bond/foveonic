---
summary: "Prepare for new camera architectures and features by reducing how many places have to agree when one behaviour changes."
---

# Roadmap

## Product direction

Judge speed by how quickly a photographer can go from a full memory card to importing the tenth of the photos they want to keep. Include the time spent deciding between similar frames in a burst. Responsive previews, editing several photos together and aids such as focus peaking and eye detection all serve that decision. Measure rendering latency and memory alongside the time and interactions the whole workflow takes.

Favour portable sessions. Photographers should be able to move a shoot between a local drive, an external drive and a backup with its edits intact, without maintaining a central catalogue. Give this workflow priority over expanding the feature list. When we add layers, follow familiar photographic editing conventions. Automated masking can wait.

Make the processing engine useful to someone building a different application. Share photographic controls, rendering, scheduling and memory management across hosts. A photographer should be able to automate a conversion through the command line or a Finder preset using the same controls as the editor. Each host decides how to present those choices.

## Refactor principles

Give each decision [one owner and one path](../docs/architecture/principles.md#keep-one-owner-and-one-path). Build features from [a few general primitives](../docs/architecture/principles.md#build-features-from-a-few-general-primitives). Make ownership and dependencies visible in the modules and their interfaces. Follow the [Google Rust Style Guide](https://google.github.io/styleguide/rustguide.html) by default.

A contributor should be able to find the owner of a decision, change it there and prove the result through its callers. Apply the [design priorities](../docs/architecture/design.md#choosing-a-refactor-design) and [migration loop](./refactor.md#migration-loop) to each boundary. Test the [proposed crates](../docs/architecture/boundaries.md#direction-of-dependencies) with real edits and render nodes.

## Design record

Read the [architecture direction](../docs/architecture/design.md) before choosing a mechanism. It records the design discussions independently of the current module layout. When a decision changes, update its owning requirement and the corresponding open question or proposal, then check affected handoffs. A proposal remains open until reviewed with the owner.

## Now

Work through the [editing plan](./refactor.md#editing-intent) from the [agreed behaviour](../docs/architecture/design.md#from-a-gesture-to-a-recipe). Review how the decisions fit together across hosts and persistence before implementation.

Keep the current scheduler after the [scheduling comparison](./render-memory.md#can-we-simplify-how-many-photos-run-together). Track [physical 4 GiB validation](./render-memory.md#gpu-allocation-recovery), [Metal failure attribution](./render-memory.md#a-metal-failure-can-reach-the-wrong-job) and [mixed requests](./self-contained-nodes.md#mixed-output-requests) separately.

The [implemented map](../docs/interactive-rendering-architecture.md#from-a-host-to-a-photograph) follows a relative drag, a CLI assignment and an Auto preset. The GUI and core restore different sets of request parameters. Review the [proposed boundaries](../docs/architecture/boundaries.md) and [migration sequence](./refactor.md) with the owner. For the editing track, first reproduce the difference on exposure and sharpening and establish which values reach the editing store. The [three-family comparison](./refactor.md#comparing-the-three-families) supports sharing coverage calculations. Use the [spatial cases](./refactor.md#proposed-first-spatial-change) to check execution and retention changes. The [coherence audit](./coherence-cleanup.md) tracks the wider scope.

Keep [sessions and history](../docs/specs/session-history.md), layers and new camera support as tests of the design. Implementation of those features is separate. Prefer a simpler editor over generalising for a hypothetical host. Source-level extension is sufficient.

## Before expanding

Review the [six cleanup tracks](./coherence-cleanup.md) before RAF. [Decide which changes need to precede the feature](../docs/architecture/principles.md#decide-when-to-refactor) and which need evidence from the first RAF workflow. Each implementation decision still needs owner approval.

- **Application state and lifetime.** Check pending edits, late replies and switching photos against the [editing contract](../docs/specs/multi-edit.md). Review [shutdown](./one-shutdown-owner.md) separately, including closing during graphics startup.
- **Engine boundaries.** Follow the [memory redesign](./render-memory.md) and keep the [earlier trials](./archived/one-memory-ledger.md) as evidence. Ask whether Tone, a neighbourhood filter and an operation with scratch storage can each change without another special case in the executor. Verify fresh and reused output, actual reuse and memory charges.
- **A different camera.** Review [the RAF probe](./general-raw-editor.md#work) against the [pipeline handover](../docs/specs/pipeline-handover.md). Identify X3F assumptions that leak into shared work. A decoded RGB image can exercise shared RGB adjustments. Mosaic handling needs its own evidence.

At each review, name the old decisions removed and explain any unexpected callers that changed. Keep a module boundary where Rust visibility suffices. Consider a crate when a concrete dependency needs enforcing. Use the [test inventory](../docs/testing-coverage.md) for correctness, latency and memory evidence.

## Other open reviews

- Review the [monochrome loupe trade-off](./monochrome-patch-latency.md) separately from ordinary zoom. Check [Quattro working memory](./width-and-host-performance.md#quattro-working-memory-and-sparse-repair-2026-12-12) against the ledger’s evidence on allocation retries.
- Check [comparable runs](./comparable-runs.md) against the current harness and [help](./help-system.md) against the merged control table.

The [backlog](./backlog.md) holds deferred work and the conditions for reconsidering it. The [architecture map](../docs/interactive-rendering-architecture.md) describes the running application.
