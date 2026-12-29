---
summary: "Migration steps bring what earlier versions saved into the current settings format, apart from the code that reads current settings."
---

# Migrations

Follow [saved-file migrations](../../../../docs/specs/saved-file-migrations.md). Each step is named for the format it reads, known by its file's name and location, and writes the next format, on JSON rather than today's types. Never change a step to follow today's types: add a step when a saved format changes. Each step names one file saved in its format, kept in `fixtures/`, and declares what it changes on purpose. Tests carry that file through every later step into the settings today's app saves and fail on any other difference. The tests see only what a step's `read` returns, so `read` returns everything the step brings over, not a narrowed copy of it. The `app.ron` step reads only the preset library, since that is all it brings. Everything about a format sits in its module's `STEP`: its label, how it is found, brought and removed, what its releases left to clean up, and for tests its fixture and declared changes, with tests of its own rules beside it. A new format adds a module and its place in `STEPS`, and nothing else.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[arrival_tests.rs](./arrival_tests.rs)** Checks that everything each earlier format's fixture holds arrives in today's settings file, except what the steps declare they change.
- **[mod.rs](./mod.rs)** Brings what earlier versions saved into the current settings format, so the code that reads settings knows only the current one.
- **[offer.rs](./offer.rs)** Asks once at startup whether to bring earlier settings over, and lists them in Settings until they are removed.
- **[settings_v1_json.rs](./settings_v1_json.rs)** The step from `settings.v1.json`, whose presets and family defaults held whole recipes, to `settings.v2.json`, where they hold control entries.
- **[settings_v2_json.rs](./settings_v2_json.rs)** Moves partial edits into Noise and Detail and replaces Corrections in the saved panel order.
- **[settings_v3_json.rs](./settings_v3_json.rs)** Unifies the highlight threshold in presets and family defaults.
- **[unversioned_app_ron.rs](./unversioned_app_ron.rs)** The step from the `ui.preferences` entry in eframe's `app.ron` to the unversioned settings file: it brings presets and family defaults, and removes the cache folder this format's releases left.
- **[unversioned_settings_json.rs](./unversioned_settings_json.rs)** The step from the unversioned `settings.json` to the current settings file, whose name carries its format version.

<!-- INDEX:END -->
