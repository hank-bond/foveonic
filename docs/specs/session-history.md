---
summary: "Portable sessions restore the workspace from disk while application undo and each photograph’s persistent history have different lifetimes."
kind: reference
status: accepted
implementation: incomplete
---

# Sessions and history

## Opening a folder

Opening a directory opens a session. The filesystem defines membership and folder organisation. Store persistent state in open formats with paths relative to the session so a photographer can move a shoot between drives. Keep the original and its [sidecar](./editing-sidecars.md) together. Edits, ratings, tags and photographic history travel with each photograph. Other groupings can be derived from filters and tags.

Restore the workspace, including filters, selection, layout and view positions, when the session reopens. Keep application preferences and preset definitions separate from session state.

An optional index can show the last known session immediately while the app checks for moved or deleted files and changed sidecars in the background. Saving a sidecar can refresh its index entry. A stale entry cannot author a change or supersede a sidecar. Removing the index must lose no photographic work or workspace state.

## Two histories

Application undo and redo follow the order of user actions across photos, including selection changes, edits, ratings and tags. A slider drag is one action on release. Intermediate values can render during the drag. A change applied to several photos is one application action. Closing the application discards its undo and redo stacks.

Each photograph keeps its development history across launches. A person can revisit a state through the history panel. Choosing an earlier state is itself an application action. Undo restores the state that preceded the choice. Reopening the application does not put old actions on the undo stack.

For example, select A, B and C, lower exposure, select A alone and change shadows. The first undo restores A’s shadows. The second restores the selection of three with exposure still lowered. All three photos have an exposure change in their individual histories.

## Scope

This describes future behaviour. The current sidecar format and write rules still apply. History encoding, mask storage, conflict handling for concurrent writers and the treatment of irreversible file actions remain open. See the [event stream proposal](../../plans/app-event-stream.md) for the separate question of how tests observe actions and results.
