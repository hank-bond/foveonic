---
summary: "The processor crate decodes X3F sensor layouts and shares a GPU graph for inspection, photographs and editable DNGs."
---

# Processor crate

Read [`src/AGENTS.md`](./src/AGENTS.md) before implementation.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Directories

- **[examples/](./examples/AGENTS.md)** Rendering examples separate fresh processing, warm editing, resources, export and photographic checks. _Measure pipeline performance or compare an optimization with retained float-image goldens._
- **[src/](./src/AGENTS.md)** The library separates source decoding, metadata preparation, typed graph construction, GPU execution, and photographic packaging.

### Source files

- **[bindings.rs](./bindings.rs)** Discovers compute entries in each assembled shader and generates scoped kernel handles and checked calls.
- **[build.rs](./build.rs)** Generates checked GPU calls and records the source identity for support reports.

<!-- INDEX:END -->
