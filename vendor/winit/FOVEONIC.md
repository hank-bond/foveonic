---
summary: "A pinned winit patch adds a test-only KeyEvent constructor so the key drive can send key events through egui-winit."
kind: reference
---

# winit synthetic key event patch

Imported from the published winit 0.30.13 crate by the winit contributors. The registry package SHA-256 is `a6755fa58a9f8350bd1e472d4c3fcc25f824ec358933bba33306d0b63df5978d`. Upstream is [winit 0.30.13](https://github.com/rust-windowing/winit/tree/v0.30.13), licensed under Apache-2.0. Preserve upstream notices and the accompanying license file. The first commit that adds this directory holds the published sources unchanged.

winit 0.30 keeps a private platform field in `KeyEvent`, so code outside winit cannot build one. The [key drive](../../docs/testing-coverage.md) needs to, so its key presses pass through egui-winit's own translation in the running app. This copy adds `KeyEvent::synthetic` in `src/event.rs` for the desktop backends, behind a new `synthetic-key-events` feature in `Cargo.toml`. Builds that do not enable the feature are unchanged. The constructor takes the fields winit 0.31 makes public on `KeyEvent`, so a call becomes a struct literal after the upgrade.

Drop this copy once egui-winit supports winit 0.31. At that upgrade, delete `vendor/winit` and its `[patch.crates-io]` entry and `exclude` line in the root `Cargo.toml`, remove `winit/synthetic-key-events` from the `key-drive` feature in `crates/foveonic-gui/Cargo.toml`, and in `window_events` in `crates/foveonic-gui/src/smoke/keys.rs`, the only caller, replace the `KeyEvent::synthetic` call with a `KeyEvent` struct literal of the same fields.
