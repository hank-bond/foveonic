---
summary: "The library separates source decoding, metadata preparation, typed graph construction, GPU execution, and photographic packaging."
---

# Processor source

Keep decoding separate from image processing. Preserve original sensor samples, camera matrix encodings, and property-list order. Read [`x3f/AGENTS.md`](./x3f/AGENTS.md) for input implementation guidance.

Image arithmetic belongs in WGSL beside its owning [node group](./nodes/AGENTS.md). Shared presentation sampling and precise arithmetic live in `gpu/shaders/`. Host code prepares metadata-derived parameters, constructs typed nodes, and packages output. [Recipe builders](./render/recipes/AGENTS.md) choose processing order independently of [execution](./render/execute.rs). Keep the graph focused on supported operations. The selected plan records photographic gaps and pending work.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[disk_cache/](./disk_cache/AGENTS.md)** The disk cache groups selection records and display previews of opened photos, their identity checks at use and shared least-recently-used eviction.
- **[dng/](./dng/AGENTS.md)** DNG export owns camera-coordinate storage, ordered presentation composition, and uncompressed TIFF-based packaging.
- **[gpu/](./gpu/AGENTS.md)** GPU internals register node shaders and protect storage ownership and recycling.
- **[graph/](./graph/AGENTS.md)** Graph operations define supported node parameters, typed ports, cache keys, and named output dependencies.
- **[nodes/](./nodes/AGENTS.md)** Processing nodes group sensor corrections, color and monochrome reconstruction, and finishing with their shaders and tests.
- **[noise_calibration/](./noise_calibration/AGENTS.md)** Cap calibration separates capture review, GPU reductions, statistical fitting and validated user profile storage.
- **[output/](./output/AGENTS.md)** Photographic output adapters delegate image compression to encoder dependencies.
- **[platform/](./platform/AGENTS.md)** The platform owner states what each build target supports and supplies threads, locks, channels, files and records for it.
- **[render/](./render/AGENTS.md)** Rendering separates shared settings, authored recipes, graph execution, and owned inspection artifacts.
- **[support/](./support/AGENTS.md)** Support logging owns bounded persistence, snapshots and structured failure reports.
- **[x3f/](./x3f/AGENTS.md)** The X3F reader decodes sensor samples and camera metadata from original files.

### Source files

- **[acquisition.rs](./acquisition.rs)** Tracks which retained working photo belongs to which verified original, and prepares working photos for rendering.
- **[capture_facts.rs](./capture_facts.rs)** Resolves a photograph's capture details once, for EXIF export, the app's readout and Spotlight.
- **[capture_metadata.rs](./capture_metadata.rs)** Translates source capture details into shared EXIF directories for all exports.
- **[color_space.rs](./color_space.rs)** Defines RGB primaries, camera color-space selection, output colorants, and transfer functions.
- **[crop.rs](./crop.rs)** Composes saved oriented crop coordinates with camera framing and final output sizing.
- **[decode_pool.rs](./decode_pool.rs)** Runs X3F decoding and other independent CPU work on one host-sized pool.
- **[diagnostics.rs](./diagnostics.rs)** Records bounded application traces through Perfetto with shared clocks and scalar correlation.
- **[diagnostics_capture.rs](./diagnostics_capture.rs)** Runs capture control on one thread and saves bounded Perfetto captures outside the frontend.
- **[dng.rs](./dng.rs)** Exports original-derived linear DNG samples with explicit baked edits and separate camera appearance.
- **[export.rs](./export.rs)** Plans one output per photo for batch and command-line exports and binds each completed render to its reserved destination.
- **[file_permissions.rs](./file_permissions.rs)** Gives files published by renaming a temporary file the permissions an ordinary write would give.
- **[files.rs](./files.rs)** Plans each photo’s files together and publishes completed outputs under the batch conflict policy.
- **[gpu.rs](./gpu.rs)** Owns the GPU device, compute kernels, buffer uploads, and export readback.
- **[graph.rs](./graph.rs)** Builds typed dependency-ordered graphs and validates connections between operation ports.
- **[image.rs](./image.rs)** Keeps GPU images with their photo settings and defines crop and orientation views.
- **[importing.rs](./importing.rs)** Copies originals and stores destination import and hidden decisions.
- **[input_error.rs](./input_error.rs)** Adds actionable file-read messages while retaining typed damage evidence and technical causes.
- **[inspection.rs](./inspection.rs)** Describes named inspection artifacts and preserves the configuration behind each result.
- **[interactive.rs](./interactive.rs)** Reuses active-edit GPU inputs while preserving earlier images.
- **[json_file.rs](./json_file.rs)** Reads whole JSON files within a size limit and replaces them atomically.
- **[lib.rs](./lib.rs)** Shares X3F decoding and GPU photo processing between photographic and DNG exports.
- **[main.rs](./main.rs)** Inspects supported X3Fs and exports photographs or linear DNG through shared rendering settings.
- **[options.rs](./options.rs)** Parses a command line's editing flags once into control entries, for conversion and the profiling examples.
- **[output.rs](./output.rs)** Packages photographic RGB samples with destination colors and shared capture metadata.
- **[preview.rs](./preview.rs)** Decodes embedded bitmap and JPEG previews while retaining their declared colors at RGB16 precision.
- **[preview_color.rs](./preview_color.rs)** Preserves embedded display colors from camera metadata and JPEG profiles in declared RGB16 spaces.
- **[preview_pixels.rs](./preview_pixels.rs)** Resizes bounded preview samples in linear light while retaining their declared RGB primaries.
- **[priority.rs](./priority.rs)** Orders all work in one set of tiers, lets lower tiers yield to higher-tier demand across threads, and holds GPU work below a display motion.
- **[profile.rs](./profile.rs)** Collects render timings, activity counts and replayable diagnostic settings.
- **[recipe.rs](./recipe.rs)** Keeps compact parameter fingerprints with shared immutable payloads and exact collision checks.
- **[render.rs](./render.rs)** Shares GPU engine entry points for photographic rendering, inspection, display, and export.
- **[review.rs](./review.rs)** Persists independent star ratings in a bounded per-folder review file without touching editing recipes.
- **[rotation.rs](./rotation.rs)** Composes saved quarter turns and fine rotation with an interior photographic crop.
- **[scopes.rs](./scopes.rs)** Builds histograms and smooth waveform traces from GPU image regions.
- **[shared_settings.rs](./shared_settings.rs)** Defines the application settings the app saves and the command line and macOS Finder extensions read: where they are kept, presets, family defaults, recipe sources and preview choices.
- **[sidecar.rs](./sidecar.rs)** Keeps bounded editing recipes in a visible source-folder subdirectory with atomic replacement.
- **[source.rs](./source.rs)** Owns original sensor storage layouts and typed camera metadata.
- **[test_fixtures.rs](./test_fixtures.rs)** Loads checked-in fixtures of Foveonic's own stage output and rewrites them on request.

<!-- INDEX:END -->
