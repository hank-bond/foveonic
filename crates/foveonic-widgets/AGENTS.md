---
summary: "Editing widgets lay out named controls and turn user input into gestures."
---

# Editing widgets

Follow [Editor interactions](../../docs/specs/editor-interactions.md) for control behavior. Keep this crate independent of the application and processor. The [editor](../foveonic-gui/src/multi_edit_controls.rs) supplies display values and applies gestures to photographs. Keep layout calls on the typed control interface. The [widget plan](../../plans/editing-widgets.md) tracks the remaining migration.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[src/](./src/AGENTS.md)** Section layouts request controls by name, and numeric widgets draw a range and return gestures.

<!-- INDEX:END -->
