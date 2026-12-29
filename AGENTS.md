---
summary: "Repository instructions cover owner collaboration, implementation scope, and documentation maintenance."
read_when: "Read first when entering the repository."
---

# Working instructions

## Work with the owner

- Treat questions as requests for information. Discuss design choices and obtain approval before implementation.
- Implement agreed decisions. Ask when requirements are unclear or work encounters a blocker.
- Do not assume access to the owner's files outside this repository, other checkouts, or private projects. Ask for required external inputs.
- Keep changes within approved scope. Do not commit, publish, install, or make generated output the default without explicit approval. Work is reviewed before commit.
- Before closing every slice, get an independent review from a subagent that did not design or implement it. Start reviewers and stress testers in a clean conversation without inherited implementation discussion (use `fork_turns="none"` where available).
- Give them the agreed goal in observable terms, applicable specifications and guidance, the changes and the evidence, including failures and gaps. Leave out your preferred solution, rationale and expected verdict. Ask reviewers to challenge assumptions in both the change and the existing code, and assess correctness, ownership, simplicity, cleanliness and idiomatic Rust.
- Address review findings before closing the slice. [Trace how the problem can arise and prevent it at its source](./docs/architecture/principles.md#prevent-invalid-states-at-the-source). Reproduce reachable failures with behavioural tests before adding defensive production logic. Make each functional change available for owner testing before proceeding to the next slice.
- Keep responses concise. Use plain language and include contrasts only when needed to prevent significant confusion.
- Reserve "Reference" and "reference implementation" for each camera architecture's original processing approach in repository prose, source summaries, and filenames. Label other approaches by their function.

## Implementation approach

- Simplicity and coherence come first. Before adding a copy of a value, a second path or a special case, read [keep one owner and one path](./docs/architecture/principles.md#keep-one-owner-and-one-path) and its examples.
- Aim for a few simple, general primitives that features compose, not a mechanism per feature. Read [build features from a few general primitives](./docs/architecture/principles.md#build-features-from-a-few-general-primitives). Tock passes hold the implementation to that standard.
- Choose the simplest architecture that meets current needs. Add complexity when actual work demonstrates its value.
- Justify each edge case before pursuing it. Describe the real workflow, the harm to the user and why its likelihood or severity warrants the work. A possible sequence of inputs alone is insufficient. Prefer an existing general rule. Record the justification for any dedicated test or special handling in the plan or review. Leave unjustified cases out.
- Write the simplest code that does the job in the most obvious, least surprising way. Lines are a maintenance burden, but overly dense code is hard to read. Do as little as is needed and keep it readable.
- Comment only to explain a non-obvious choice: the why, not the what.
- Name things precisely for what the code actually does.
- Name configuration values and magic numbers as visible constants or settings instead of inlining them.
- Build the smallest useful end-to-end slice first, then add processing stages incrementally.
- Keep scope grounded in Merrill X3F requirements.
- Defer advanced logging and production hardening to a dedicated later phase.
- Use Rust for core code. Supporting scripts may use Python.
- For export-validator warning decisions and justifications, consult [the capture EXIF checks](./crates/foveonic/tests/common/capture_exif.rs).
- Follow the [test-input reproducibility contract](./docs/specs/performance-diagnostics.md#reproducible-test-inputs) when adding or changing maintained tests.
- Exercise the normal application path in behavioural tests. Start from real inputs and drive the interaction under test. Keep directly constructed internal state in unit tests and report which steps a test bypasses.
- Match checks to the work in hand. While a piece of work is in progress, run the unit tests, lints and the focused GPU or original-file tests for the code it touches. Run the full ignored-test plan and the native GUI suites once the work is far enough along to need that coverage, not after each small change.
- When a change could affect speed or memory, compare it with main on one host trusted for timing before closing it, with the workflows it touches: [`coordinate.py compare`](./docs/testing-coverage.md#compare-two-builds). Add `--memory` when it could affect memory; that runs on macOS hosts only.
- Get the independent review before the long checks, so its fixes are covered by one run.
- Before a release, run all maintained correctness tests, including GPU/original-file checks and native GUI acceptance suites, using the [test inventory](./docs/testing-coverage.md). Workspace unit tests alone are insufficient. Record skipped, unavailable and failed checks explicitly and discuss unresolved release blockers with the owner.
- Before publishing each release, compare the previous published app and the candidate for latency and memory on matched hardware, inputs, recipes, cache policy and display geometry. Follow the [release performance checks](./docs/releases.md#compare-performance-before-publication): their build comparison runs every latency workflow and samples memory in trials of its own. Review per-workflow regressions and unavailable comparisons before publication. Passing correctness checks does not establish acceptable performance.
- Shaders may change whenever their outputs stay within the expected rounding-error differences. Confirm that with the affected byte-identity or tolerance checks before closing the change.
- Platform priority (owner): we care about the app not being broken on Windows, but we only care about it being optimized for Mac and Linux. Windows gets correctness and smoke coverage, not timing or Windows-specific optimization work.
- Test the actual packaged release app on macOS, an interactive Windows desktop and a Linux desktop through startup, photographic rendering and the native GUI smoke checks. `--help` exits before graphics initialization and does not establish GUI coverage. Do not increase the tested application's stack to hide a failure.
- Preserve attribution when importing code.
- When replacing a choice, migrate existing callers and documents to the selected approach. Add compatibility paths only when requested.

## Tick and tock

During a migration, preserve the agreed behaviour. [Redesign the code being migrated](./docs/architecture/principles.md#test-an-abstraction-by-simplifying-its-callers) when that lets it use the new contract directly. Before adding an exception to the contract, show what requirement a simpler implementation cannot meet.

For routine node migrations, follow an established pattern directly, then simplify and check the integrated result. Use competing prototypes for a new decision or recurring friction. Give parallel migrations separate copies and one integration owner. Run focused checks in each group. Review the combined change independently before the longer integrated checks.

Use both passes for new work and refactors. Define the observable goal, representative cases and comparison criteria before trying designs.

- **Tick.** Build two to four rough prototypes that differ in how they solve the problem. Keep them isolated and exercise the same real use case in each. Compare behaviour, ownership and dependencies. Measure relevant costs under matched conditions. Record what each trial taught us, which unrelated changes it forced and what remains uncertain. When [isolation exposes hidden assumptions](./docs/architecture/principles.md#judge-a-boundary-by-what-has-to-change), pause and widen the search.
- **Before tock.** [Justify each design choice](./docs/architecture/principles.md#justify-each-design-choice) with a case from tick. Record what improves, what it costs and how the simpler approach performed. Leave unsupported ideas out of the synthesis.
- **Tock.** Reread the [design principles](./docs/architecture/principles.md), [architecture guidance](./docs/architecture/AGENTS.md) and applicable crate and directory instructions. Give reviewers the same reading. Design one clean implementation from the combined evidence. No prototype has to win or survive. Judge simplicity across the whole application and planned work. Raise changes to the agreed scope with the owner. Remove experimental paths and repeat the behavioural checks and measurements on the integrated result.

## Find and maintain documentation

Read the applicable specifications and selected plan before implementation. When resuming after a context reset, read the current instructions and the active plan’s handoff before choosing the next step. Follow directory indexes to relevant files and avoid rereading documents already in context.

Follow [`docs/contributing.md`](./docs/contributing.md) when writing comments, documentation, or source summaries. Keep `AGENTS.md` focused on operating instructions and `README.md` concise as the human entry point.

Host-specific notes, such as the owner's test machines and how to reach and use them, live in the main checkout's git-ignored `.local/environment/`. Read them before using another machine and record what you learn there, not in the repository.

Record agreed process refinements as soon as they are made. Update these instructions for how to work, the [design principles](./docs/architecture/principles.md) for how to judge a design and the active plan for the current decision, evidence, open questions and next action. Replace superseded guidance so a fresh session can resume from the repository alone.

Record agreed requirements in `docs/specs/`. Start with the [roadmap](./plans/roadmap.md) and follow the [plan lifecycle](./plans/AGENTS.md) at tock. Use small plans to track implementation progress, discoveries, and corrected assumptions ([where planning lives](./docs/contributing.md#where-planning-lives)). Capture project-specific knowledge from owner discussions and implementation experience.

After changing indexed documents or source summaries, regenerate indexes and run the checks in [`docs/contributing.md`](./docs/contributing.md#run-checks). Keep handwritten guidance outside generated markers.

<!-- INDEX:START -->

<!-- Generated from document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

- **[docs/](./docs/AGENTS.md)** Documentation contains agreed requirements and contribution conventions.
- **[plans/](./plans/AGENTS.md)** Small implementation plans track actionable steps, progress, discoveries, and checks.
- **[crates/](./crates/AGENTS.md)** Rust workspace crates carry their own source instructions and indexes.
- **[scripts/](./scripts/AGENTS.md)** Supporting tools provide reproducible external measurements without becoming part of photographic processing.
- **[site/](./site/AGENTS.md)** The static foveonic.app website is a placeholder that links to releases and source; the browser app is published beside it under /try/ (latest release) and /canary/ (main).

<!-- INDEX:END -->
