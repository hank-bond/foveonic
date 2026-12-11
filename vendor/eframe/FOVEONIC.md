---
summary: "A pinned eframe patch builds its browser painter against the wgpu that the vendored egui-wgpu uses, and lets the key drive queue window events."
kind: reference
---

# eframe wgpu 31 patch

Imported from the published eframe 0.37.0 crate by the egui authors. The registry package SHA-256 is `9c5642501a65ca657d05f00c643a5c14ff2346cb3818032bfe23d58e1f8e5f84`. Upstream is [egui 0.37.0](https://github.com/emilk/egui/tree/0.37.0/crates/eframe), licensed under MIT OR Apache-2.0. Preserve upstream notices and the accompanying license files, which are the egui repository's at 0.37.0. The first commit that adds this directory holds the published sources unchanged, with those license files.

eframe depends on wgpu directly only for the browser, where its painter passes its own wgpu types to egui-wgpu. Foveonic's egui-wgpu uses wgpu 31, and no eframe release does, so this copy names wgpu 31 for the browser and adds the texture field wgpu 31 requires. Native builds use eframe's wgpu only through egui-wgpu and are unchanged. The published manifest's license include paths are adjusted to the licenses retained in this vendored directory.

The [key drive](../../docs/testing-coverage.md) also needs to deliver key events to the running app through egui-winit, as the platform's event loop does. eframe owns the event loop, so this copy adds `queue_window_event` in `src/native/run.rs`, behind a new `synthetic-window-events` feature in `Cargo.toml`: queued events reach the root window's ordinary `window_event` handler at the start of the next event loop iteration. Builds that do not enable the feature are unchanged.

Drop this copy once an eframe release depends on the same wgpu version as egui-wgpu and offers a way to deliver window events to its handler.
