---
summary: "A pinned egui-wgpu patch enables managed floating-point presentation."
kind: reference
---

# egui-wgpu presentation patch

Imported from the published egui-wgpu 0.37.0 crate by the egui authors. Upstream is [egui 0.37.0](https://github.com/emilk/egui/tree/0.37.0/crates/egui-wgpu), licensed under MIT OR Apache-2.0. Preserve upstream notices and the accompanying license files.

Local changes add an optional preferred framebuffer format, use it only if supported by the native surface, and preserve upstream UI blending. The client owns platform color-space tagging and matching shader transfer. The default framebuffer choice remains upstream behavior. This supports macOS display color management without changes to photographic arithmetic.

The published manifest's license include paths are adjusted to the licenses retained in this vendored directory. The manifest names wgpu 31 rather than 30, and texture descriptors and the framebuffer check follow wgpu 31's API without changing behavior.

Screenshot readback handles RGBA16Float's eight-byte pixels and converts encoded float components into bounded sRGB8 screenshots. Wide values remain available on screen but are clipped in these standard sRGB screenshots. The conversion uses the `half` dependency the manifest adds and runs only for requested captures. Ordinary eight-bit capture remains unchanged.

The gamma encoder extends the sRGB transfer symmetrically to negative components for opaque floating photographic textures. Nonnegative UI colors and the upstream blending and alpha policy are unchanged. Photographic filtering occurs in linear light.

Managed egui textures retain sRGB texture formats, rather than upstream's non-sRGB formats, so texture sampling supplies linear values consistently with native floating photographic textures.

The renderer accepts a generic ColorTransform containing two RGB matrices and a limit flag. The application supplies the colorants and gamut policy. A shared WGSL function maps into the chosen gamut, limits samples to 0..1, and maps back before transfer encoding. The application uses the same function for its photographic callback. The backend contains no photographic gamut presets or profile matrices. Offline preview preparation leaves limiting disabled.

An optional native paint observer reports the existing host intervals around surface acquisition, queue submission and presentation, with viewport and egui pass identity. The application can connect these intervals to its diagnostic recorder without a backend dependency on photographic processing. The observer defaults to absent and must remain nonblocking. These timings do not measure GPU execution or physical screen presentation.

An optional setup observer reports host intervals for instance, adapter, device, UI renderer and surface preparation. Surface configuration receives the whole configuration so it can report its interval. It has no photographic dependency and defaults to absent. The client can retain early observations while its asynchronous recorder starts. Observations include backend waits and do not measure physical window visibility.

After each presented frame the painter polls the device without waiting. Completed UI frame resources then retire incrementally, so wgpu's lifetime tracker does not accumulate hundreds of frames and stall a later queue submission when a worker thread polls.

Surface configuration runs inside `WgpuConfiguration::on_surface_configure`, which the application uses to hold every other thread's GPU submissions and drain those already under way. wgpu waits for the device to go idle before reconfiguring and fails the configuration when another thread submits during that wait (`GpuWaitTimeout`), dropping the work-done callbacks it collected; a waiting thread then sees a closed completion channel. Retrying the configuration would not recover those callbacks, so the patch does not retry. The preferred framebuffer format and its colour space are one choice (`preferred_color_space`): the format is used only where the surface reports that colour space for it, and the surface is configured with it. The painter leaves eframe's resize state once AppKit reports no live resize, since eframe clears it only on a later window event that a programmatic resize may never get.

Every operation the painter puts on the queue, the texture and buffer uploads before a frame, the frame's submission and the empty flush when nothing is drawn, runs inside the optional `WgpuConfiguration::on_queue_operation` wrapper. The application uses it to keep them in the queue order its engine shares, so the engine can tell which of its submissions had the painter's work between them.

An optional `WgpuConfiguration::final_pass` lets the client present egui's composition itself. egui and paint callbacks then draw into a per-viewport texture of the pass's composition format, which `RenderState::target_format` names, and the pass draws that texture into the surface or a capture texture. `RenderState::surface_format` and `RenderState::surface_color_space` name the surface's own format and color space. The application uses this on Windows and Linux to convert the composition to a display profile and to encode it for an scRGB surface. Capture textures take the surface format, so screenshots show what the pass presents. Readback decodes linear scRGB captures to sRGB8. Without a final pass, painting is unchanged.
