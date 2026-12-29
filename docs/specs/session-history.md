---
summary: "Portable sessions restore the workspace from disk while application undo and each photograph’s persistent history have different lifetimes."
kind: reference
status: accepted
implementation: incomplete
---

# Sessions and history

## Opening a folder

Use one workspace for browsing, culling and editing. Importing photographs and opening a session are actions within it. Whether an edit persists depends on the photograph's relationship to a session.

The workspace must always make clear which edits are temporary and which save automatically. A photographer must be able to keep temporary work by adding the photographs to a session without repeating the edits.

Keep review edits in memory and leave source sidecars untouched. When a photograph is added to a session, save its authored state with the session's original. The other photographs remain temporary. For photographs in the session, automatically persist committed changes to each [sidecar](./editing-sidecars.md). Viewing a photograph alone creates no sidecar.

## Session membership

Create a session in an existing directory by adding the session files and folders. Leave originals and their folder structure in place. Preserve edits already made while browsing those photographs.

The session root defines the scope for discovery and indexing. Discover supported originals in the root and its descendants, including files added outside the application. Reconcile additions, moves and removals against the filesystem. A session cannot reference originals outside its root. Import copies selected originals into the session and persists their review edits at the destination. The same discovery rules cover a copy made in Finder.

Store persistent state in open formats with paths relative to the session so a photographer can move a shoot between drives. Keep the original and its sidecar together. Edits, ratings, tags and photographic history travel with each photograph. Other groupings can be derived from filters and tags.

Allow callers to save arbitrary per-photo metadata in a dedicated section separate from photographic settings and built-in fields. For example, a script can save a species label from an external classifier. Writing that label must leave the photographic recipe unchanged.

Save the workspace when the session closes, including when switching sessions or quitting normally. Restore its search, filters, browser selection, viewport editing targets and view positions when it reopens. Keep [browser view and sorting](./browser-review.md), layout preferences and preset definitions at application scope. Committed photographic changes still save as they happen.

An optional index can show the last known session immediately while the app checks for moved or deleted files and changed sidecars in the background. Saving a sidecar can refresh its index entry. A stale entry cannot author a change or supersede a sidecar. Removing the index must lose no photographic work or workspace state.

## Variants

Allow one original to have several independently editable photographs. Variants share the source file and its capture metadata. Each owns its recipe, ratings, rejection status, tags, custom metadata and history. A host can select, compare, edit and export them individually or together. Creating a fresh variant and cloning an existing one are distinct operations. Cloning copies authored state. Subsequent changes to either variant must leave the other intact.

Each variant owns a UUID. Restore it from the sidecar when present. Assign a fresh UUID in memory when creating a variant, including a clone, and persist it on the first ordinary sidecar save. Moving or renaming the photograph preserves the UUID. The index may cache it. Discovering originals and displaying source thumbnails must work without loading sidecars or allocating variant IDs.

## File operations and Trash

Support creating folders and moving, copying, renaming and removing photographs and folders. Keep originals and associated sidecars together through file operations. Reversible file operations participate in application undo and redo. Session templates may offer ordinary folders such as Selects and Output. Photographers can use their own folder structure.

- During temporary review, Delete removes the selection from the browser and leaves files on disk untouched.
- In a session, removing one of several variants leaves the original and remaining variants in place. Removing the last variant moves the original and its associated sidecars to that session's Trash. Undo must restore them.
- Exclude session Trash from ordinary discovery. Permanent deletion requires a separate, explicit action such as Empty Trash and a confirmation dialog that makes the loss clear. Delete must never bypass Trash and permanently erase an original.

## Two histories

Editing operations take explicit photo targets. A script can rate the results of a query without opening a window or changing a selection. The GUI resolves its selection to targets. Neither history requires recording or replaying a session.

Application undo and redo follow the order of user actions across photos, including explicit browser selections, filter changes, edits, ratings and tags. A change applied to several photos is one application action. Closing the application discards its undo and redo stacks.

The [browser selection](./multi-edit.md#selection-and-tools) determines which photos appear in the viewport. Changing it is independently undoable. Choosing editing targets within the viewport creates no history entry and preserves redo. Undoing or redoing a viewport edit selects its original editing targets while leaving the browser selection intact.

For example, select eight photos in the browser. In the viewport, select three and lower exposure, then select one and adjust shadows. The first undo restores shadows with one editing target. The second restores exposure with three editing targets. All eight remain displayed until the third undo restores the previous browser selection.

Continuous edits update live and commit once if the final value differs from the starting value. Escape restores the starting value. Cancellation creates no entry in either history and queues no save for the gesture.

- A slider drag starts on press and may render intermediate values. Releasing the slider, losing window focus or switching photos commits the gesture on its original targets. Finish the gesture before changing targets, starting another edit or closing the app normally. Cancellation restores authored choices such as Auto. After cancellation or interruption, further movement during the same press cannot restart the edit.
- Search starts with the query at focus. Results update as the user types. Pausing leaves the gesture open. Enter or focus loss commits the query. Clicking a result commits the query before selecting the photo, so the first undo restores the previous browser selection and the second restores the previous query.

The GUI derives the [visible selection](./browser-review.md) without recording a deselection each time a photo leaves the results. Under the Unrated filter, giving three selected photos five stars hides them and advances the view to the next match. One undo restores their previous ratings, the viewed photo, browser highlights and editing targets.

For a paste or preset, resolve the targets and load the editing state needed for each before applying changes. Report [skipped entries](./family-controls.md#requirements) per photograph. Once the live recipes have been updated, record one application action with the previous values of the fields that changed. If nothing changed, there is nothing to undo.

Recording the action makes it undoable immediately, without waiting for disk writes or renders. Queue saves for session photographs and render on demand. If a save fails, report the failure and keep the edit marked unsaved. Undo restores the changed values through the same editing operation and follows the same save rules.

Each session photograph keeps one sidecar history across launches. Every committed change to the photograph's sidecar state participates, including edits, ratings, tags, rejection and custom metadata. Each entry stores the previous values of only the fields that changed. Writing the history itself creates no further entry.

Undoing a sidecar edit applies its previous values and keeps the inverse for that photograph's redo. Redo works in the opposite direction. The sidecar preserves both directions and the current position across launches. Reopening the application starts with empty application undo and redo stacks.

Choosing a step in the history panel moves through the photograph's existing entries without adding a sidecar edit. A single application undo returns to the position before that choice. Merely viewing another photograph or closing the application preserves the later entries.

Editing from an earlier step replaces the photograph's subsequent history. The inverse application action keeps the displaced entries while that action is undoable. For example, move from D back to B in A → B → C → D and make edit E. The photograph now holds A → B → E. Undo E to restore A → B → C → D with B selected. Undo the navigation to return to D. Closing immediately after making E leaves A → B → E on disk and releases the displaced C and D. A new action clears application redo.

## Scope

This describes future behaviour. The current sidecar format and write rules still apply. History encoding, mask storage, conflict handling for concurrent writers and the treatment of irreversible file actions remain open. See the [event stream proposal](../../plans/app-event-stream.md) for the separate question of how tests observe actions and results.
