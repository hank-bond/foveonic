---
summary: "Deferred proposal for observing application actions and results in order, with separate requirements for persistent photographic history."
---

# App event stream and undo history

The owner recorded this direction on 2026-12-13 and deferred it until undo is scheduled. The [backlog](./backlog.md#owner-decisions) records when to revisit it.

## Why

The app reports what happened in two ways that do not share an order. Events such as a delivered render travel on an ordered queue. State such as the retained memory total sits in shared slots that hold the latest value (`Arc<Mutex<MemoryStatus>>` in the render worker). A test that needs the state after an event cannot ask for it. The `zoom-pan`, `loupe-pan`, warm-edit and multi-edit scenarios read memory as soon as a render arrives, before the trim that follows it, so they can read one trim early. Attempts to fix that with timestamps, request ids or by trimming before delivery either guessed at the order or changed the app's behavior for a test: trimming first cost a 4-photo slider drag one frame of latency. The app also needs undo history.

## Proposed mechanism

[Sessions and history](../docs/specs/session-history.md) settles the two lifetimes and the effect of undo. The cursor below concerns the running application only. Restoring a workspace must leave that cursor empty. A shared stream remains a design option to review when this work starts.

- **One ordered stream with topics.** Everything the app does is appended with one sequence number. Actions are what a person did that changes their work: an edit, a paste, a crop, a rating, a preset, an undo. Observations are what the app did in response: a render delivered, memory after a trim, a photo opened, an export finished.
- **History is a view of the action topic.** The undo position is a cursor over actions. Undo to a point is itself an action appended to the stream, so redo, tests and the support log need nothing extra, and rendering reacts to a recipe change the same way whichever action caused it.
- **Actions use the one `apply`.** An edit applies a map of control id to value to some photos, as track C's `controls::apply` does. The action records that map and the values it replaced, so undo applies the old values through the same function. Paste, presets and multi-photo edits become undoable without code of their own.
- **Retention differs by topic.** Actions are few (one per gesture, not one per slider frame) and kept as history. Observations are many and short-lived, kept in a rolling buffer for tests, traces and logs.
- **Readers.** The window, the scenarios, the support log, timing traces and a later agent protocol read the same stream instead of separate side channels.

## Open questions for the owner

- Actions that cannot be undone, such as exports, imports and file moves: markers that undo cannot pass, or outside history.
- How should a history entry identify a prior photographic state, especially when a mask changes?

## Before designing

Audit every shared or polled value the app exposes, how each scenario observes the app (events, polling or waits), which test workarounds exist because of it, and how much of such a stream the support log and traces already form.
