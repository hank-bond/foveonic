---
summary: "NodeParameters visits struct fields and Operations forwards calls to marked enum variants."
---

# Processor derives

Keep field visits independent of field names and types. Generate conversions and match arms from each marked tuple variant. Keep legacy arms in the processor so the compiler checks that each match covers the entire enum.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[lib.rs](./lib.rs)** Enumerates parameter fields and registered operation variants for the processor.

<!-- INDEX:END -->
