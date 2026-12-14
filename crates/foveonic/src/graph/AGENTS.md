---
summary: "Graph operations define supported node parameters, typed ports, cache keys, and named output dependencies."
---

# Graph definitions

The [graph builder](../graph.rs) supplies operation declarations to the [engine](../../../foveonic-engine/src/AGENTS.md) for connection checks, output sizing and regional demand. Keep sampling transforms and footprint calculations here with their operations. Keep the supported operation enum and its port metadata together. Recipes author connections, while execution stays in [the renderer](../render/AGENTS.md).

Use a stable recipe scope when repeating an operation with the same public output name. This keeps cache versions independent without adding camera identities to numerical operations.

Preserve named output identities and exact parameter keys during organizational changes. Their identities drive inspection and interactive reuse.

`Operation::reach` is each operation's one declaration of how far it reads every input and whether it can run on a rectangle of it, with no default; [rendering a rectangle](../../../../docs/specs/view-planning.md#rendering-a-rectangle) states the model.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[operation.rs](./operation.rs)** Defines supported operations, parameter keys, typed ports, and named side outputs.
- **[reach.rs](./reach.rs)** Declares, per operation, how far each output reads each input and which inputs may be rectangles.
- **[regions.rs](./regions.rs)** Maps footprints to input regions and selects storage that every consumer can use.

<!-- INDEX:END -->
