---
summary: "Linux desktop integration names the app app.foveonic.Foveonic in its desktop entry and AppStream metadata."
---

# Linux desktop files

Follow the [Linux packaging plan](../../../../plans/archived/linux-packaging.md). The file names, desktop entry, metadata ID and icon name match the window ID `preferences::DESKTOP_ID`, which lets desktops match the running window to its entry. Every package installs them through `install-desktop-files.sh`, which also resizes `../icon.png` to 512 pixels as `icons/hicolor/512x512/apps/app.foveonic.Foveonic.png`. `check-appimage-starts.sh` starts a built AppImage the way the AppImage catalog tests it, offline in a bare Ubuntu 22.04 container under Xvfb, and fails unless a window shows. The Flatpak manifest `app.foveonic.Foveonic.yml` builds this checkout; CI generates its `cargo-sources.json` from `Cargo.lock`. Each release adds its `<release>` entry first in the metadata; tagged release builds fail without it.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

_(none yet)_

<!-- INDEX:END -->
