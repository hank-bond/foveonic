---
summary: "Documentation contains agreed requirements and contribution conventions."
---

# Documentation

Give each requirement or fact one home and link to it from related documents. Read [`contributing.md`](./contributing.md) before adding or changing documentation. Implementation progress belongs in [`plans/`](../plans/AGENTS.md).

<!-- INDEX:START -->

<!-- Generated from document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

- **[advanced-color-range-research](./advanced-color-range-research.md)** _(reference)._ Color-wheel inspection separates soft range selection, overlapping adjustments and a possible selective lightness inversion.
- **[architecture/](./architecture/AGENTS.md)** Architecture guidance connects shared concepts, design principles and unresolved decisions to the implemented application.
- **[building](./building.md)** _(how-to)._ Install the tools needed to build Foveonic from a fresh macOS or Windows machine.
- **[color-and-tone-research](./color-and-tone-research.md)** _(reference)._ Research catalog of perceptual saturation, color grading, tonal adjustment, highlight rendering and automatic exposure methods.
- **[color-field-evaluation](./color-field-evaluation.md)** _(how-to)._ Reproduce saved-sidecar highlight comparisons, completed GPU timings, and a private toggleable browser report.
- **[contributing](./contributing.md)** _(reference)._ Documentation uses concise requirements, evolving progress plans, frontmatter summaries, and generated directory indexes. _Read before writing documentation or source summaries._
- **[decoder-optimization-research](./decoder-optimization-research.md)** _(explanation)._ Fixed-stream X3F decoder experiments compare fused Huffman payload tables, explicit NEON predictors and independent Classic rows.
- **[fuji-rendering-research](./fuji-rendering-research.md)** _(reference)._ Film-rendering inspection connects Fujifilm DR metadata, simulation transforms and candidate X3F/DNG rendering approaches.
- **[gui-screenshot](./gui-screenshot.md)** _(how-to)._ Explicitly refresh the README's lossless WebP screenshot from a fixed native GUI capture recipe and shared example-photo cache.
- **[help-examples](./help-examples.md)** _(how-to)._ Download official photographs and explicitly render named comparisons whose PNGs are embedded in photographic help.
- **[interactive-rendering-architecture](./interactive-rendering-architecture.md)** _(explanation)._ Maps implemented editing, scheduling, cache ownership and delivery boundaries, including places where control policy is distributed.
- **[optimization-log](./optimization-log.md)** _(how-to)._ Measured graph and shader optimizations, with the signs that another node can use them and the constraints that make them safe.
- **[profiling](./profiling.md)** _(how-to)._ Capture native application behavior with shared Perfetto traces and compare explicit Off baselines, aggregate benchmarks and separate numerical checks.
- **[releases](./releases.md)** _(how-to)._ Configure signing, review the macOS, Windows and Linux packages, and manually publish a draft GitHub Release.
- **[render-resources](./render-resources.md)** _(reference)._ The render API returns owned full-sensor floating images with separate logical views, GPU texture preparation, and export consumers.
- **[specs/](./specs/AGENTS.md)** Specifications record agreed application, graph, and output behavior independently of implementation progress.
- **[support-logs](./support-logs.md)** _(how-to)._ Find, review and copy local support logs when reporting a Foveonic problem.
- **[testing-coverage](./testing-coverage.md)** _(reference)._ The acceptance inventory connects user paths to available behavioral, smoke and numerical evidence and records gaps.
- **[visibility-tone-research](./visibility-tone-research.md)** _(reference)._ Visibility-oriented tone research separates useful contrast, spatial compression, noise and color appearance for an isolated Auto HDR experiment.
- **[wide-rendering-experiments](./wide-rendering-experiments.md)** _(explanation)._ GPU probes and real-worker experiments separate rendering width, completion waits, latency, memory and task attribution.

<!-- INDEX:END -->
