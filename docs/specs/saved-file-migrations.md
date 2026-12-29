---
summary: "Versioned migration steps convert older data in memory before a host decides whether to save it."
kind: reference
status: accepted
implementation: incomplete
---

# Saved-file migrations

## Requirements

- Every file the app saves, other than photographs and exports, **must** carry its format version. The application settings file carries it in its name, `settings.v4.json`. Sidecars, ratings and import history carry it inside the file. Starting with the next [editing sidecar](./editing-sidecars.md#requirements) format, the containing directory **must** also identify the schema version. For separate ratings and import history files, the next format change **must** add the version to the filename.
- Only migration steps interpret earlier formats. The current reader and writer handle the current format alone. Conversion produces current data in memory. The host decides when and where to persist it through the ordinary writer.
- The steps live in one place. Name each step for the format it reads. It takes data in that format and returns data in the next format. Identify the format from the path. The version can appear in the filename or the sidecar directory. For files predating path versioning, use their original location and the last format saved there. A step's check finds its format there and reads it; a file that does not read is not offered, and neither is one that holds nothing the step brings, such as an `app.ron` entry without presets or family defaults. A step works on the saved data, never on today's types, so it stays as written when they change. Run the conversion steps from the selected format through each subsequent format, even when the user skipped releases.
- Each step **must** ship, beside it, one file in the format it reads, saved through the own code of a release that saved that format, or of a build that saved the same format (owner, 2026-12-13, for `settings.v1.json`). It **must** declare what it changes on purpose: values it converts and values it moves. Each declared change **must** apply to the shipped file. Tests **must** check that everything else the step reads from that file arrives unchanged in the file today's app saves, so a saved value that today's code no longer reads fails them where it was saved. A change that breaks this adds a step.
- A format's version **must** go up when a file the previous release saved would fail to read or read with a different meaning: a key renamed, moved or given another type, or a value renamed or given another meaning under the same key. It stays the same when the change leaves old files reading as they did: a new key with a default, a key no longer read, or a value old files cannot hold. Each new version adds a step with a file in the outgoing format.
- For application settings, start at the oldest available format and merge by key at each step. Existing values in the newer file take precedence. Presets go by name, family defaults by family, and other settings by setting.
- When the app starts with an earlier version's settings and no settings in the current format, it **must** ask once whether to bring them over or start fresh. The startup folder waits for this choice. An explicit photo under a remembered Import folder inherits its mode when settings are brought over. Either answer saves settings in the current format, so it is not asked again. Bringing settings over **must** change nothing in the earlier files. If they cannot be brought over, the question **must** say why and offer only a fresh start.
- Settings **must** list each earlier version's settings that remain, with Bring over and Remove. Bring over adds what is missing, as above. Remove deletes only that earlier record, after which it is no longer listed.
- What an earlier version left that holds nothing of the person's, such as a cache folder, **must** be removed at startup without asking.

## Scope

From what 0.9 and earlier saved, only presets and family defaults are brought over. Their other preferences start from the defaults. Every setting of 0.10 and 0.11 is brought over, with presets and family defaults converted to control entries.

### Editing sidecars

Select the newest available [sidecar format](./editing-sidecars.md#requirements) per photograph and convert that file alone if needed. It takes precedence as a whole, including any omitted fields. A failed read or conversion follows the host’s existing error policy. An unreadable current recipe must never cause an older edit to reappear.

The editor, disk previews, batch export and CLI use the same converted recipe. Opening or rendering a photograph must leave its files unchanged. Keep all earlier sidecars intact.

- Browse asks before persisting upgraded copies in the source folder. An ordinary edit saves the current recipe through the usual sidecar writer.
- Import uses converted edits in memory. When copying an original, it saves the frozen recipe at the destination only.
- CLI `--recipe sidecar` converts earlier edits in memory without prompting or saving sidecars. Other recipe sources bypass sidecar discovery.

Application settings keep their startup choice. Ratings remain on their existing format.

## Steps

| Step | Reads | Brings or removes |
| --- | --- | --- |
| `unversioned_app_ron` | `ui.preferences` in eframe's `app.ron`, as 0.9 last saved it | Presets and family defaults. Removes the `foveonic-decoded-v1` cache folder. |
| `unversioned_settings_json` | `settings.json`, as 0.11 last saved it. 0.10's files read the same way. | All settings. A 2 GiB cache memory number, the default before Automatic, arrives as Automatic. |
| `settings_v1_json` | `settings.v1.json`, as 0.11.1 and later builds of main saved it | All settings. Each preset's and family default's whole recipe becomes the [control entries](./family-controls.md#requirements) its family offers within its scope, as today's editor saves them. Presets of one name and scope merge where their entries agree, and otherwise each keeps its family and scope in its name, such as `Soft (Quattro Tone)`. A family's whole-editor and section defaults merge into its one set of entries. The step keeps its own copy of the controls and sections it converts, so it stays as written when the editor's change. |
| `settings_v2_json` | `settings.v2.json` from the shared controls build | Convert partial presets and family defaults using the [Noise and Detail rules](./family-controls.md#requirements). Preserve unrelated application settings. |
| `settings_v3_json` | `settings.v3.json` from the separate recovery controls build | Convert Merrill and Quattro highlight settings in family defaults and presets to the [shared Threshold](./highlight-restoration.md). If both settings yield the same choice, keep one preset. For different choices, including Auto versus manual, keep Merrill under the original name and copy the preset with the Quattro value. Append ` (Quattro)`, then ` (Quattro 2)` and so on to avoid existing names. Point Quattro Finder previews at the copy. |

The application settings steps are in [`crates/foveonic-gui/src/migrations`](../../crates/foveonic-gui/src/migrations/AGENTS.md).
