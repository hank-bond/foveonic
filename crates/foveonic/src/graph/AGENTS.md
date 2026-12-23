---
summary: "Graph operations define supported node parameters, typed ports, cache keys, and named output dependencies."
---

# Graph definitions

The [graph builder](../graph.rs) supplies operation declarations to the [engine](../../../foveonic-engine/src/AGENTS.md) for connection checks, output sizing and regional demand. Keep sampling transforms and support rules here with their operations. Keep each input type and each output’s name, type and geometry in the same [port declaration](./ports.rs). The prepared node owns the declaration. Recipes author connections. The graph resolves each output grid relative to the source as it connects nodes. When a storage choice changes a grid, refresh it before probing the cache and propagate the change to downstream ports. An operation can inherit dimensions even when it drops the storage window. Use [typed handles](./contract.rs) to describe ports and support rules together on the prepared node. Its execution method owns the algorithm. The [renderer](../render/AGENTS.md) supplies inputs and publishes returned storage.

Add one single-field variant to [Operation](./operation.rs) for each prepared node. The [derive](../../../foveonic-derive/src/lib.rs) supplies the conversion and forwards the common matches. Implement `PreparedNode` on the stored type. Use `NodeParameters` for ordinary keys and retained storage. Use `NodeIdentity` for exceptions such as a shared response with a separately applied detail strength. Check whether a node also changes the view, scale or storage lifetime. Those decisions still have explicit callers.

Use `Graph::connect` in recipes and bind each input to its producer’s typed output handle. For runtime-selected sample kinds, use the named input with the numeric output ID and leave kind validation to the graph. Recover a typed ID once when a branch needs a concrete kind again. Positional insertion and lookup by name are available only to tests.

Use a stable recipe scope when repeating an operation with the same public output name. This keeps cache versions independent without adding camera identities to numerical operations.

Preserve named output identities and exact parameter keys during organizational changes. When a key includes values that execution overwrites, first write a failing test for the [cache identity requirement](../../../../docs/specs/render-nodes.md#cache-identity). Move dispatch dimensions to execution and verify the effective edits, full images and regional cache behaviour. See the [curve tests](../render/recipes/finishing_test.rs).

`Operation::region_requirements` describes which regions each output reads and which input windows it accepts. Keep storage decisions separate. When a node can produce a smaller result, `Operation::prepare_region` returns that candidate with its actual bounds and whether a moved view restarts from the inputs. The graph chooses which result to use. See [rendering a rectangle](../../../../docs/specs/view-planning.md#rendering-a-rectangle).

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[boundary.rs](./boundary.rs)** Declares graph inputs and named views that preserve their input storage.
- **[contract.rs](./contract.rs)** Describes node-local connections and support rules, and binds them for one invocation.
- **[operation.rs](./operation.rs)** Defines supported operations, parameter keys, and storage window transforms.
- **[ports.rs](./ports.rs)** Describes each prepared operation's typed inputs and named output grids.
- **[reach.rs](./reach.rs)** Declares, per operation, how far each output reads each input and which inputs may be rectangles.
- **[regions.rs](./regions.rs)** Maps render regions to input support regions and selects storage that every consumer can use.

<!-- INDEX:END -->
