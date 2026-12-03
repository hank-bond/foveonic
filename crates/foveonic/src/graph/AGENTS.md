---
summary: "Graph operations define supported node parameters, typed ports, cache keys, and named output dependencies."
---

# Graph definitions

The [graph structure](../graph.rs) validates connections and traverses dependencies. Keep the supported operation enum and its port metadata together. Recipes author connections, while execution stays in [the renderer](../render/AGENTS.md).

Use a stable recipe scope when repeating an operation with the same public output name. This keeps cache versions independent without adding camera identities to numerical operations.

Preserve named output identities and exact parameter keys during organizational changes. Their identities drive inspection and interactive reuse.

Every operation declares a footprint for each output and input slot in `Operation::footprint`, with no default: pointwise, a halo with alignment, a mapping it computes itself, or global. Backward demand follows the footprints. Demand does not decide storage: an output is stored as a rectangle only when every consumer takes a window of its input (`Operation::input_storage`), so an operation that has no window yet keeps its producers whole.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[operation.rs](./operation.rs)** Defines supported operations, parameter keys, typed ports, and named side outputs.
- **[regions.rs](./regions.rs)** Resolves output demands backward through declared footprints, then selects regional storage that every consumer can take.

<!-- INDEX:END -->
