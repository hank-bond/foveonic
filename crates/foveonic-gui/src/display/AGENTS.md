---
summary: "Display presentation submodules convert the window's composition to a destination profile where the host does not, and ask each host whether it converts."
---

# Display presentation

Follow the [display color management specification](../../../../docs/specs/display-color-management.md#other-hosts). The composition stays encoded extended sRGB in a floating texture on every host. Only the final pass converts it, and only while the host does not. Host queries and profile reads run in one-shot background tasks started by events, never in frame code.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[final_pass.rs](./final_pass.rs)** Draws the window's composition into its surface, converting to a destination display profile and encoding for the surface's tag.
- **[monitor.rs](./monitor.rs)** Evaluates, in one-shot background tasks, whether the host converts the window to its monitor profile and which profile the app converts to otherwise.
- **[profile.rs](./profile.rs)** Reads a destination display ICC profile and samples its conversion from the window's composition into a 3D LUT.
- **[wayland.rs](./wayland.rs)** Describes a floating window to the Wayland compositor and asks which image description it prefers for the window, which tells whether it converts the window to a monitor profile.
- **[win32.rs](./win32.rs)** Answers, for the window's monitor, whether Windows converts it (Advanced Color) and which ICC profile Windows assigns the monitor otherwise.
- **[x11.rs](./x11.rs)** Reads the `_ICC_PROFILE` root-window property that X11 color tools set for the first screen.

<!-- INDEX:END -->
