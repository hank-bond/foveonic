---
summary: "Saved files carry their format version, the app reads only the current one, and separate steps bring what earlier versions saved into it when the person asks."
kind: reference
status: accepted
implementation: conforming
---

# Saved-file migrations

## Requirements

- Every file the app saves, other than photographs and exports, **must** carry its format version. The application settings file carries it in its name, `settings.v2.json`. Sidecars, ratings and import history carry it inside the file. Starting with the next [editing sidecar](./editing-sidecars.md#requirements) format, the containing directory **must** also identify the schema version. For separate ratings and import history files, the next format change **must** add the version to the filename.
- The app **must** read and write only the current version of each file. Code that reads or saves a file **must not** handle an earlier format. Bringing an earlier version's file into the current format is the job of the migration steps alone.
- The steps live in one place. Each step reads one format and writes the next, and is named for the format it reads, not for a release. Identify the format from the path. The version can appear in the filename or the sidecar directory. For files predating path versioning, use their original location and the last format saved there. A step's check finds its format there and reads it; a file that does not read is not offered, and neither is one that holds nothing the step brings, such as an `app.ron` entry without presets or family defaults. A step works on the saved data, never on today's types, so it stays as written when they change. From the oldest format found, the steps run up to the current one, so what any earlier version saved arrives in the current format, however many releases were skipped.
- Each step **must** ship, beside it, one file in the format it reads, saved through the own code of a release that saved that format, or of a build that saved the same format (owner, 2026-12-13, for `settings.v1.json`). It **must** declare what it changes on purpose: values it converts and values it moves. Each declared change **must** apply to the shipped file. Tests **must** check that everything else the step reads from that file arrives unchanged in the settings today's app saves, so a saved value that today's code no longer reads fails them where it was saved. A change that breaks this adds a step.
- A format's version **must** go up when a file the previous release saved would fail to read or read with a different meaning: a key renamed, moved or given another type, or a value renamed or given another meaning under the same key. It stays the same when the change leaves old files reading as they did: a new key with a default, a key no longer read, or a value old files cannot hold. Each new version adds a step, with a file in the outgoing format, and the startup question appears once for it.
- A step **must** merge what it brings into what the newer format already holds, by key, and what the newer format holds wins. Each step defines its own keys. Presets go by name, family defaults by family, and other settings by setting.
- When the app starts with an earlier version's settings and no settings in the current format, it **must** ask once whether to bring them over or start fresh. Either answer saves settings in the current format, so it is not asked again. Bringing settings over **must** change nothing in the earlier files. If they cannot be brought over, the question **must** say why and offer only a fresh start.
- Settings **must** list each earlier version's settings that remain, with Bring over and Remove. Bring over adds what is missing, as above. Remove deletes only that earlier record, after which it is no longer listed.
- What an earlier version left that holds nothing of the person's, such as a cache folder, **must** be removed at startup without asking.

## Scope

From what 0.9 and earlier saved, only presets and family defaults are brought over. Their other preferences start from the defaults. Every setting of 0.10 and 0.11 is brought over, with presets and family defaults converted to control entries.

Files in photograph folders, such as sidecars and ratings, have had one format so far. Their first format change adds the same question when a folder opens, with its own steps.

## Steps

| Step | Reads | Brings or removes |
| --- | --- | --- |
| `unversioned_app_ron` | `ui.preferences` in eframe's `app.ron`, as 0.9 last saved it | Presets and family defaults. Removes the `foveonic-decoded-v1` cache folder. |
| `unversioned_settings_json` | `settings.json`, as 0.11 last saved it. 0.10's files read the same way. | All settings. A 2 GiB cache memory number, the default before Automatic, arrives as Automatic. |
| `settings_v1_json` | `settings.v1.json`, as 0.11.1 and later builds of main saved it | All settings. Each preset's and family default's whole recipe becomes the [control entries](./family-controls.md#requirements) its family offers within its scope, as today's editor saves them. Presets of one name and scope merge where their entries agree, and otherwise each keeps its family and scope in its name, such as `Soft (Quattro Tone)`. A family's whole-editor and section defaults merge into its one set of entries. The step keeps its own copy of the controls and sections it converts, so it stays as written when the editor's change. |

The steps are in [`crates/foveonic-gui/src/migrations`](../../crates/foveonic-gui/src/migrations/AGENTS.md).
