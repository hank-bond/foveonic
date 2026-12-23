---
summary: "Open architecture decisions are reviewed in implementation order instead of becoming a speculative type system."
kind: reference
---

# Open questions

The [roadmap](../../plans/roadmap.md) directs current work. The [scheduler](../../plans/archived/render-scheduler.md) and [runtime](../../plans/archived/render-runtime.md) plans record earlier evidence. This page holds the unresolved choices. Close a question by updating its owning contract and vocabulary rather than retaining conflicting answers here.

## Current review

The [ownership proposal](./boundaries.md) and [refactor sequence](../../plans/refactor.md) identify the next decisions.

- Which non-default request parameters reach the loaded editing store? Which fields must each writer preserve when a photo leaves Auto?
- [Demand reconciliation](./design.md#demand-and-delivery) belongs where changed requests can be reconciled once. Which decisions require view context and which are common to core callers? Review before V2.
- Does the existing shared patch planner leave duplicated decisions after lens placement and background completion are accounted for?
- Which family-specific inputs are still needed after RGB handover? Can a request for Dehaze analysis use the same graph without changing its effective inputs?

## Later evidence

- The [session contract](../specs/session-history.md) settles history scope. Review the [event stream proposal](../../plans/app-event-stream.md) when undo is scheduled. Check whether tests need ordering across observations before adding a transport.
- Decide how to measure the time to cull a collection larger than the editing selection. Include burst navigation and choosing keepers without increasing the number of simultaneous editing targets.
- Revisit idle acquisition, broader cache reuse and GPU submission policy only against measured workflow costs. The [scheduler](../specs/render-scheduling.md) owns execution order and admission.
