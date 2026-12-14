---
summary: "Explicit native display experiments validate presentation independently of photographic processing."
---

# GUI experiments

These examples run only when explicitly requested. Keep their preference storage isolated from the main application. Close only the subprocess created for the check.

Run the managed-color probe with `cargo run --offline -p foveonic-gui --example managed_color_probe` on macOS. It compares retained Adobe RGB colors with an sRGB-clipped row and a neutral ramp while preserving ordinary UI blending. `FOVEONIC_DISPLAY_PROBE_EXIT_MS` closes its own window automatically for native checks. The probe fails clearly if floating managed presentation is unavailable.

Run the presentation probe with `cargo run --release -p foveonic-gui --example presentation_probe` on any desktop host. It prints a JSON report of the adapter, the surface formats and color spaces the window offers, and what the host says about the window's monitor and color management. It shows sRGB, kept and clipped Adobe RGB and neutral patches. `FOVEONIC_PROBE_SURFACE=scrgb` or `extended-srgb` requests a floating surface. `FOVEONIC_PROBE_WAYLAND_TAG=scrgb` or `srgb` attaches that description to the window on Wayland, which ends the connection if the Vulkan driver already describes the surface. `FOVEONIC_PROBE_REPORT` writes the report to a file. On Windows, put `dxcompiler.dll` and `dxil.dll` beside the example. Its [findings](../../../plans/archived/display-color-management.md#host-adapters-and-issue-5) are in the plan.

The application uses managed floating-point presentation by default on macOS, with a tagged sRGB fallback when that format is unavailable. Viewport, navigator and browser previews follow the same presentation contract. The [plan](../../../plans/archived/display-color-management.md) records integration and validation.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[managed_color_probe.rs](./managed_color_probe.rs)** Compares extended photographic colors, sRGB clipping, neutral ramps and ordinary egui output in a managed window.

<!-- INDEX:END -->
