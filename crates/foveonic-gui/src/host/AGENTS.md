---
summary: "The host starts the interface in a native window or a browser page and owns the dialogs and storage location for each."
---

# Host

The rest of the interface calls `host` for its entry point, dialogs and storage location and does not check the target. Shared threads, files and records belong to the engine's `platform` module.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[appearance.rs](./appearance.rs)** Shows the interface light where the system reports no light or dark setting, and on Linux reads that setting from the desktop portal.
- **[browser.rs](./browser.rs)** Starts the interface in a browser page, and receives the files and folders the page chose.
- **[mod.rs](./mod.rs)** Starts the interface in a native window or a browser page, and owns the dialogs and storage location that differ between them.
- **[monitor.rs](./monitor.rs)** Opens the window in borderless fullscreen on the monitor a launch names, before it first shows, and reports the monitor it is on.
- **[native.rs](./native.rs)** Starts the interface in a native window, and asks for folders and files through native dialogs.

<!-- INDEX:END -->
