---
summary: "Each render node is one self-contained module beside its shaders that declares its ports, outputs, reach, identity and cache key, may run over several ticks, and has its memory learned while the app runs."
kind: reference
status: accepted
implementation: incomplete
---

# Render nodes

Agreed with the owner on 2026-12-04. The terms pipeline, step, method, node and recipe follow [camera pipelines](./camera-pipelines.md). In this document a step is always a pipeline step. A render advances one node per scheduler tick. The graph rules this builds on are in [processing graphs](./processing-graphs.md). Survey findings, defects and remaining work are in the [self-contained nodes](../../plans/self-contained-nodes.md) plan.

## Why

Many nodes still rely on a central execution match and shared registration code. Every graph output has a logical byte length. Some older nodes still allocate their own buffers. The aim is that adding a node, eventually including one a user contributes, means writing one module.

## Requirements

### What is a node?

A render node is one computation the graph can request and run independently once its inputs are available. Its typed ports describe what it reads and what it can produce. The node owns the algorithm, including any conditional passes. A dispatch runs a GPU kernel. One node can issue several dispatches. A tick gives the scheduler a chance to advance each admitted job. A node that suspends and resumes can span several ticks.

A pipeline method can use several nodes. To decide where one ends, ask **what decision could the graph make independently if we split here?**

| Need | Boundary | Example |
| --- | --- | --- |
| Only the algorithm needs an intermediate. | Keep it as private scratch. The node decides which passes run. | Highlight Restoration shares a work buffer across preparation, classification and finishing. |
| Another consumer or an inspector needs a result from the same computation. | Declare a named output. The engine can request and retain outputs individually. | Phase Extraction produces RGB and blue together. Either can be requested alone. |
| The pipeline needs to compose the work separately, or the graph can reuse, invalidate or request a region of one computation independently of the other. | Give each computation its own node and connect them through a typed output. | Adaptive Tone fits the whole photo once. Moving a patch reruns the local application and reuses the fit. |

Before splitting, check whether a named output is enough. A named output lets the engine keep a result. A separate node lets the graph feed that result back into the next computation as an input, skipping its producer entirely.

### One node, one place

- Nodes **must** be organised by domain. Each node **must** live in one module beside its shaders, holding its parameters, its declarations and its execution.
- Each prepared node **must** implement a common Rust trait. Nodes are registered in one enum that forwards to each node. A trait object **may** replace it if nodes are ever added outside the crate.
- Each domain **must** declare its shader modules and name their shared helpers. The build **must** discover compute functions from the same assembled WGSL used for device compilation. A module path and local function name **must** identify each kernel independently of registration order. Nodes **must** choose their dispatches and supply the resources each call needs.
- Ordinary shader calls use generated resource bindings. Pass cell dimensions when the kernel operates over an explicit grid. Pass group counts when the algorithm assigns work to whole groups. A dependent batch can hold its resource guards across several launches until submission. Its access masks and widths come from the same shader declarations.
- Recipes connect named input handles to producer outputs. Carry typed output handles while the kind is known. The graph checks connections whose kind is selected at runtime.
- Adding a node **should** need only its module and one line registering it.
- Engine code outside a node **must not** single out particular nodes to decide behaviour that belongs to the node. Working scale, view facts, the interactive cache pivot, edit checkpoint priority and graph validation **must** come from node declarations or from one named rule outside the nodes that reads only declarations.
- Recipes **must** supply the output working scale when preparing a pooling grid, including when it forwards the input. The pooling divisor describes input samples per cell along each axis. The working scale describes native pixels per pixel of the photograph’s working grid along each axis. These can differ for a component sampled at lower resolution.
- Working scale guides planning. Shared RGB edits **should** use the input grid’s sampling (RGB pixels per native image pixel) only when a spatial effect needs it to keep a similar appearance across resolutions. For example, sharpening uses sampling to convert a radius in native pixels to a radius on its input grid. Resizing before the edit can change that ratio without changing the requested working scale.

### Camera metadata

A node defines the typed values its algorithm needs, including their units and coordinate system. Camera family code **must** interpret file keys, encodings and missing values to supply those facts. Nodes **must not** look up file metadata during preparation or execution. A family-specific algorithm can still require a family-specific type.

The recipe supplies known values as typed parameters, including the working grid when the algorithm needs it. Each node owns its algorithm-specific transformations on that grid. Values computed by upstream nodes arrive through typed ports. Prepare only what the requested outputs need. Families can use the same node when they supply inputs with the same meaning and the algorithm is the same.

### Ports and outputs

Ports are the node’s typed inputs and outputs. The trait returns their descriptions for the current parameters so the graph can check connections before execution.

- A node **must** use named, typed handles local to its declaration. Use the Rust field names `input` and `output` for a single input or output. Give each port a descriptive name when there are several on that side. Recipes choose producers. The engine resolves each connection for the current invocation. A handle **must not** own image storage or identify a particular producer.
- Between migrated ports, the producer’s output declaration **must** determine the kind of the connection. Multiple inputs **may** read that output. Connecting a different kind **must** fail before execution. Graph construction **must** also check connections from older numeric IDs.
- Input borrows and allocated outputs **must** carry their sample type through the node interface. The engine **must** validate runtime properties such as the configured colour space.
- Shader bindings and the choice between two values of the same type still need behavioural checks. A GPU test can check for swapped inputs. Choose values whose order affects the result and verify the expected output.
- A node **must** declare its inputs as a list, each with a data type. An input **may** be optional. The recipe **may** select a configuration before connecting the node. The prepared instance **must** keep the same input and output slots and types through execution.
- Before transferring an input for rewriting or dispatching the node, the executor **must** check the invocation against any prepared extent and check each input's planned grid, stored dimensions when available and logical byte length against its declaration. An input inherits the invocation grid unless the node supplies another. Equal byte counts alone cannot establish matching dimensions.
- Each output **must** have a unique, nonempty name within the node, a data type and a geometry rule. A recipe **must** select an output by its handle. Reordering declarations **must** preserve the result, metadata, support, storage and cache behaviour of each named output. Images and packed masks can both inherit an input grid or specify their own extent. Any output **may** be skipped when nothing requires it.
- The node **must** supply the geometry of each output. The output type **must** give the byte length for that geometry, including row padding for packed masks. Fixed-size outputs can ignore image dimensions. A planning estimate **must not** serve as an exact buffer length.
- An output's declared size **must** be the one source that regional demand, memory planning and execution use. The inherited extent **must** be computed in one place.
- Inspection renders a named, declared output on demand. The cache decides which outputs to keep. Private scratch stays outside the graph interface.

### Inspection and dispatch capture

Processing **should** let GUI and command-line hosts discover and request the same inspection images for a given recipe. A host chooses how to present or save the result. When a visualization needs additional processing, the recipe **should** declare it as an ordinary branch alongside its source, even if only that visualization uses the source. The branch ends in a named inspection output. The graph follows dependencies from the requested outputs and skips unused branches. For example, the Merrill pipeline can declare stitches for both filtered layers and edge weights, although only the filtered tiles feed the photograph. Checkpoint policy governs what survives for reuse. It **must not** determine which visualizations are available.

A diagnostic capture observes a particular dispatch when it runs. A cache hit can satisfy a graph request without that dispatch running. A tool **may** use a visualization subgraph if it knows how to interpret the captured data. Capturing a binding alone implies no image layout or conversion.

### Reading, passing through and rewriting

- An input is read-only by default. A node **may** return a read-only input as an output, and the output then shares the input's buffer.
- A node that rewrites an input in place **must** declare which input becomes which output. The graph **must** hand over the buffer only when this node is its last reader and the buffer is not a requested target, a retained checkpoint or a cache entry. With a shared input, the graph **must** supply separate writable storage. It **must** copy the original into that storage before an in-place update. A kernel that writes every sample from a separate read-only input can use fresh storage directly. Only an actual copy counts as a forced copy. Nodes **must not** count consumers themselves.
- A node **may** take an input as writable scratch and discard it after use. The same ownership and copying rules apply to each input independently. When several inputs need copies, the executor **must** report each copy and its reason.

### Identity

- A node **must** declare, from its parameters alone, when an output passes an input through unchanged, including its storage window. A node whose neutral result still crops, such as a rectangle-storage node, is not an identity. ImageAlias always passes its input through.
- After a pipeline builds a graph, one graph pass **must** remove nodes whose declared identity holds, connect their readers to the passed-through input, and remove nodes that nothing reads any more. It **must** run before regional demand, patch storage, cache planning and edit checkpoint priority, the interactive pivot, the required set, progress counts and cost estimates.
- A passed-through output **must** keep its input's cache identity where cache versions are resolved, so caches downstream of a control returned to neutral still hit.
- Pipelines **must** decide structure from enable flags, methods, camera family and monochrome, not from neutral values. They **must not** repeat a node's neutral check.
- Decisions that choose a different route rather than drop nodes stay in the pipeline but **must** ask the nodes' identity declarations. These are the fused or split response on Classic and Quattro, the DNG bake with its statistics, and Merrill's tile reconstruction bypass. A costly branch that only an identity node would read, such as the Color Editor's colour-guide camera branch or the tonal-ranges whole-photo branch on a patch, **should** be decided the same way instead of being built and pruned.
- A repair stage with no work after preparation **must** declare that it passes through its input. Check each stage separately when several stages share preparation. The graph **must** preserve input validation when the prepared extent differs from the input grid.
- Skips that require sample values during execution, such as discovering that no pixels clipped, stay inside the node.

### Execution

- Nodes **must** retain control of their algorithms, including dispatch order, loops and numerical decisions. Declare facts the engine needs before execution. Share recurring work through ordinary Rust helpers, including the common case of a single image dispatch. A node with several passes can use the same helpers without exposing its control flow to the engine.
- A node executes against one context that provides its inputs and their descriptions, its parameters and prepared data, which outputs are required, the root input (source samples or a rendered image), GPU resource creation, uploads, dispatch and cancellation. A node **must not** reach into the executor's values, consumer counts, cache or other nodes' outputs.
- [Routine profiling](./performance-diagnostics.md#instrumentation-and-capture) **should** work without the node author declaring pass counts, managing traces or adding timing calls. The node decides which dispatches run and the engine observes them.
- A node **must** be able to check which outputs the request still needs. The engine **must** publish only the results still required after cache lookup. When an algorithm writes additional outputs, the engine **must** release its claim on those extra buffers and preserve any cached results. The engine chooses which required results to cache.
- A node **should** use per-output demand to skip allocations and dispatches that serve only unneeded outputs. A shared dispatch may still write several outputs. The engine enforces the same publication rule either way.
- A render **must not** retain an inspection-only result unless the host requests it. Listing a port for inspection does not create demand. An intermediate needed to compute the photograph remains eligible for checkpointing even if the inspector can also display it.
- A node reaches CPU preparation, such as clipping flags, through the preparation store in its context. Preparation **may** stay deferred to execution where retaining it in the graph would cost memory.
- A node **must not** block the CPU on the GPU. A node that needs GPU results to continue **must** run over several ticks: a tick **may** end by naming small buffers to read back, and the scheduler resumes the node with their values on a later tick. The node owns its state between its ticks. Each tick's work is admitted through the GPU time budget, and supersession, cancellation, progress and display-motion yields apply between its ticks as between nodes. A node finishes in one tick by default.
- A node's shaders **must** be prepared outside its execution, compiled once per device, with a failure remembered.
- Waits for memory to be released belong to the memory ledger, not to nodes.
- Reading results back to the CPU for export or display is a consumer of an output, not part of a node.

### Regions

- A node **must** declare the support rule and boundary condition for each input an output reads, as [camera pipelines](./camera-pipelines.md) and [processing graphs](./processing-graphs.md#regional-demand) require.
- Each output reads the node’s connected inputs. Declare the support rule once per input. An output **may** specify one support rule that overrides the defaults for all inputs. For example, RootDetail reads a single pixel for RGB and a neighbourhood for detail. The recipe chooses which result feeds each consumer.
- A node that changes its parameters to run on a rectangle **must** declare that change itself, replacing per-variant rewrites in region resolution.

### Cache identity

- A node’s declarations **must** supply enough information for the engine to identify each output before execution. The complete identity **must** account for the source, upstream inputs, output role, colour space, spatial dependencies, resolution and every effective parameter that can change that output. It **must not** depend on initial values that execution overwrites before use.
- A cache hit **must** preserve the result of a fresh render, even when fingerprints collide. Equivalent requests built independently **must** remain eligible for reuse. A change that only affects one output **should** leave unrelated outputs reusable.
- The engine **should** derive identity and retained memory from the data already declared for execution. Node authors **should** only have to describe exceptions the engine cannot infer. For derived parameters, variable-length tables **must** become immutable after preparation. Cache keys share the table storage and fingerprint. Repeated cache lookups **should** avoid copying or fingerprinting large immutable tables again.

### Memory

Use the [node memory guide](../architecture/node-memory.md) to check declarations and investigate estimates that vary across requests.

- All GPU resource creation **must** go through one allocator that accepts only allocations carrying an owner. Inside a node the owner comes from its execution context, so node code never passes a tag. Code outside nodes, such as display textures, upload staging, readback and thumbnails, uses its own fixed owners.
- The executor **must** create each output's buffer from the node's declaration, and the node asks its context for it by name. Everything else a node allocates is its scratch.
- Each scratch plane request **must** explicitly state whether the node requires zeroed contents or accepts unspecified contents. With unspecified contents, the node **must** write each value before reading it. The allocator decides how to meet the requested guarantee.
- Nodes **must not** reach the GPU device or the low-level creation functions directly, so an unattributed allocation does not compile.
- Released bytes **must** stay counted against their owner until the GPU work that used them retires.
- The engine **must** learn each node's memory while the app runs and keep the largest seen. Learning is keyed by node kind. For each kind it keeps, separately, the most one run returned as outputs per byte of the outputs the plan sizes from their declarations, and the most it held beyond them as scratch per pixel of its input, both read from the allocator's attribution. Only a run that finished, and whose outputs were all its own storage, allocated or an input it rewrote in place, is learned: a run that passed an input on teaches nothing about one that writes. The plan sizes a node at the extent it runs at. Each node run **must** be an owner of its own, so runs of one kind in other jobs or on other threads, and their scratch still in flight, do not add to it. Learned memory is kept for the session only. The [memory ledger](../../plans/one-memory-ledger.md) admits work against what is learned.
- When a node is known to pass an input through, the plan **must** account for the shared storage once. Estimates learned from writing a replacement image do not apply to this case. For a writing run, a node's estimate **must** be what its kind took, with no margin, once the kind has run on the device: its outputs scaled linearly by their declared sizes and its scratch by its input pixels.
- A node **may** give a starting estimate used until it has run once. Today's audited allocation contracts are starting estimates. Without one, the engine uses a generic estimate. A starting estimate need not be exact. A learned estimate replaces the starting estimate for a writing run.

### Splitting and merging

- A node **should** do one algorithm, in line with "a node does one step's job" in [camera pipelines](./camera-pipelines.md). A parameter that selects a different algorithm or an independently composed pipeline stage **must** become a separate node. A conditional pass within one algorithm **may** stay local. Use the [node boundary test](#what-is-a-node) to distinguish them.
- A parameter that changes only a port's type label, a layout's size or which optional inputs are present **should** stay a parameter. Check how the parameter affects allocations at the same input size.
- After moving file interpretation into family code, two nodes **should** merge only when their kernels, ports and keys are identical and only their names differ. Otherwise nodes that share work share a helper function.
- Restructuring that is meant to leave output unchanged **must** be proved byte-identical, as [camera pipelines](./camera-pipelines.md) requires.

## Conformance

Every graph output **must** have an exact logical byte length for its resolved grid, including optional outputs when present. A migrated node **must** obtain new output storage from the declared port. A test checks the requested logical length for each layout. A recycled allocation can have greater capacity. A shared output can require no new allocation.

Profile the whole graph throughout migration. Evaluate peak prediction primarily on nodes with verified declarations and ownership. Investigate a miss for incorrect declarations, unexpected allocation or release, and estimator error. Prediction accuracy alone does not determine whether a node has migrated. The engine owns prediction.

The migration is complete when every node is one module that implements the node contract and no execution match or central kernel list remains. A control dragged away from neutral and back executes no identity node and hits the same downstream cache entries as before the drag. A Merrill render in Color Field highlight mode with clipped highlights never blocks the render thread on a readback.
