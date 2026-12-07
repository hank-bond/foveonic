---
summary: "Metadata-selected eighth-step reconstruction uses native polyphase reduced local or whole-image fixed filtering, restores full tile geometry, and preserves explicit transposed pattern scratch provenance."
kind: reference
status: accepted
implementation: conforming
---

# Reduced reconstruction

## Requirements

- Optional reconstruction **must** select its native eighth-quantized scale from effective-ISO/luminance metadata, minimum 0.375, including the 0.875 snap below the full-scale boundary.
- Local scales 0.625/0.75/0.875 **must** downsample raw tiles, run adaptive bilateral/edge/LocalMean at reduced geometry with the native 0.92 decay ceiling, then restore filtered RGB to full tile geometry. Scale 1 **must** retain direct full-resolution filtering.
- Scales 0.375/0.5 **must** prepare the working whole image, downsample once, apply fixed sparse bilateral and source blending, edge LUT margin 0, and LocalMean margin 4, then copy reduced tile contexts with native first-edge extension and restore full tile geometry. Column/detail/color/restoration **must** remain at their full-resolution positions.
- Polyphase preparation **must** preserve native Float32 coefficient generation, first-coefficient period detection, retained untrimmed source start, phase advances, signed top/left extension, linear right-row spill, and four untouched initialized-zero bottom rows. Photographic sampling **must** run on GPU.
- Compact local reduced source tails **must** remain zero rather than read the next processing tile. Final pattern scratch **must** be independently seeded from native reduced transposed F allocation writes; global F **must** be zero. Reconstructed, original, and retained buffers **must** remain immutable.
- Inspection **must** expose truthful full image geometry. Reduced edge diagnostics **may** use polyphase projection to the full tile lattice; this diagnostic **must not** substitute for the native compact transposed pattern seed.

## Implementation and evidence

Shared `Parameters` includes native scale, fixed window, and explicit mean/LUT margins. `resample.rs` prepares geometric coefficient phases; `resample.wgsl` samples immutable images. The base operation chooses the selected recipe. `noise.pattern-seed-tiles: PatternSeedTiles` replaces the prior raw edge alias and is an explicit pattern dependency. Base/edge roots remain selective; column/ratio/mixing/restoration stay at original sensor/tile extent. Original source/settings/crop/orientation provenance remains attached to projected inspection images.

Recorded fixtures cover coefficient metadata at all six down/restore scales, two independent tile resets, RGB/scalar sampling, zero bottom rows, reduced local filtering, restoration and seed, global fixed filtering with margin-4 means, and global half-size restoration. [Resampler tests](../../crates/foveonic/src/nodes/finish/resample_test.rs) and [reconstruction tests](../../crates/foveonic/src/nodes/color/reconstruction_test.rs) check them. Local edge mapping covers the recursive mean's complete footprint, including its outer columns. A separate strong-gradient test requires bounded coefficients and finite, constant-preserving recursive output across long columns.

[Noise tests](../../crates/foveonic/src/nodes/color/noise_test.rs) check recorded scale and window selection for six photographs and five noise choices. The photographic output crop/resize kernel is distinct from this triangular processing-buffer resampler.
