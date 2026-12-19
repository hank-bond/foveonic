---
summary: "Finishing nodes prepare tone and resampling beside sharpening and encoding shaders."
---

# Finishing operations

Preserve signed samples and headroom until the selected operation requires encoding or clipping. The polyphase resampler also serves color reconstruction. Keep its existing tile and border behavior unchanged. Linear Color Editor classifies ranges from the same cleaned neutral color guide in Color and Monochrome. Lightness applies a scalar gain to the main image. Color also offers perceptual Hue/Saturation. Preserve the source reconstruction and declared code units. Linear basis mapping and scalar gain transfer have distinct DNG contracts.

Linear gain transfer accepts a reference pair related by scalar brightness multiplication. Use its strongest absolute RGB component to avoid luminance cancellation in signed samples. Do not use this operation to transfer arbitrary color transforms or reconstruct an inverse camera tone curve.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[photographic/](./photographic/AGENTS.md)** Shared finishing operations own tone, local contrast and sharpening with explicit brightness units.

### Source files

- **[adaptive_tone.rs](./adaptive_tone.rs)** Fits regional visibility and rescues structured near-black detail through one spatial RGB gain.
- **[advanced_color.rs](./advanced_color.rs)** Applies bounded soft color selections and perceptual edits from an independent clean guide.
- **[base_response.rs](./base_response.rs)** Defines regional base-response choices and shared per-profile application caps.
- **[box_contrast.rs](./box_contrast.rs)** Applies ordered box-mean local contrast to integral RGB codes with explicit noise and gain bounds.
- **[code_channel_map.rs](./code_channel_map.rs)** Mixes integral RGB codes with normalized channel weights or copies selected channels.
- **[code_crop.rs](./code_crop.rs)** Crops, rotates and resizes integral RGB codes with fixed-point mapping and source-derived interpolation phases.
- **[code_response.rs](./code_response.rs)** Maps unsigned RGB codes and linear edits through the same photographic response tables.
- **[color_editor.rs](./color_editor.rs)** Edits linear Hue, Saturation and Lightness and picks subject ranges from the same cleaned color guide.
- **[color_sharpen.rs](./color_sharpen.rs)** Sharpens integral RGB channels with wrapped neighborhood sums and signal-dependent thresholds.
- **[dehaze.rs](./dehaze.rs)** Estimates dark-channel haze and applies bounded correction in recipe-supplied camera RGB.
- **[image_region.rs](./image_region.rs)** Copies a rectangular numerical signal on the GPU while preserving every component bit.
- **[linear_basis.rs](./linear_basis.rs)** Maps declared linear RGB codes into another linear sample basis without tone or clipping.
- **[linear_gain.rs](./linear_gain.rs)** Transfers a known scalar brightness edit between two linear RGB representations.
- **[mask_image.rs](./mask_image.rs)** Converts a byte mask into a binary floating image for inspection.
- **[mod.rs](./mod.rs)** Prepares tone and resampling with shaders for sharpening and final encoding.
- **[perceptual_grade.rs](./perceptual_grade.rs)** Shapes gamut-relative colorfulness with saturation, saturation contrast and three overlapping tonal bands.
- **[photographic.rs](./photographic.rs)** Defines shared photographic controls and luminance-scaled GPU finishing parameters.
- **[proportional_sharpen.rs](./proportional_sharpen.rs)** Sharpens integral RGB codes from signed quarter-code detail and an adaptive amount table.
- **[reference_saturation.rs](./reference_saturation.rs)** Applies camera saturation after tone mapping with optional clipping protection.
- **[resample.rs](./resample.rs)** Prepares camera resampling weights and leaves image calculations on the GPU.
- **[resize.rs](./resize.rs)** Prepares reference photographic resize kernels and samples owned floating RGB on the GPU.
- **[root_detail.rs](./root_detail.rs)** Maps signed linear codes into root space and extracts detail with a signed separable filter.
- **[saturation_guard.rs](./saturation_guard.rs)** Samples the native saturation shoulder for DNG appearance fitting.
- **[shaders.rs](./shaders.rs)** Assembles the finish shaders and their shared WGSL for kernel discovery.
- **[shadow_neutralize.rs](./shadow_neutralize.rs)** Selectively reduces green and magenta chroma in dark, nearly neutral regions on GPU.
- **[sharpen.rs](./sharpen.rs)** Computes the signed high-pass signal and the edge margin needed for regional sharpening.
- **[signed_response.rs](./signed_response.rs)** Restores linear detail or applies photographic response to signed root-domain samples.
- **[tone.rs](./tone.rs)** Prepares the camera-derived tone table and maps linear RGB through it on the GPU.
- **[tone_equalizer.rs](./tone_equalizer.rs)** Prepares coordinated HDR ranges and a reusable multiscale log-brightness base.
- **[wavelet_contrast.rs](./wavelet_contrast.rs)** Adjusts packed-Lab lightness through scale-aware lifting levels and bounded detail gains.
- **[white_balance.rs](./white_balance.rs)** Neutralizes sampled white points and applies camera-relative warmth and tint in a shared cone-response basis.

<!-- INDEX:END -->
