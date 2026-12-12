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
- At the end of each implementation slice, kick off an independent review subagent to review code design, cleanliness and idiomatic Rust. Address its findings before closing the slice. Make each functional change available for owner testing before proceeding to the next slice.
- Give independent review and stress-test agents the agreed behavior, code and evidence without steering them toward a preferred design. Agreed behavior means what the application does under its specifications; the implementation's design, including existing code the change builds on, stays open to criticism. Favor simplicity and coherent ownership. Reproduce suspected problems with behavioral tests before adding defensive production logic.
- Keep responses concise. Use plain language and include contrasts only when needed to prevent significant confusion.
- Reserve "Reference" and "reference implementation" for each camera architecture's original processing approach in repository prose, source summaries, and filenames. Label other approaches by their function.

## Implementation approach

- Simplicity and coherence come first. Before adding a copy of a value, a second path or a special case, read [keep one owner and one path](./docs/architecture/principles.md#keep-one-owner-and-one-path) and its examples.
- Aim for a few simple, general primitives that features compose, not a mechanism per feature. Read [build features from a few general primitives](./docs/architecture/principles.md#build-features-from-a-few-general-primitives). Tock passes hold the implementation to that standard.
- Choose the simplest architecture that meets current needs. Add complexity when actual work demonstrates its value.
- Write the simplest code that does the job in the most obvious, least surprising way. Lines are a maintenance burden, but overly dense code is hard to read. Do as little as is needed and keep it readable.
- Comment only to explain a non-obvious choice: the why, not the what.
- Name things precisely for what the code actually does.
- Name configuration values and magic numbers as visible constants or settings instead of inlining them.
- Work in two passes, tick then tock. Tick: drive the problem or request to a working resolution by whatever means it takes. Tock: with that working result as the functional reference, rework it until it is the best way to reach the same state: simplest, smallest and clearest, without code golf. Start each tock by rereading [the design principles](./docs/architecture/principles.md), the other [architecture guidance](./docs/architecture/AGENTS.md) and the guidelines for the code the change touches, such as crate and directory instructions, and hold the change to them. Give independent reviewers the same reading. Judge simplicity against the whole application and its planned work, not only within the change: ask whether the change adds a second owner of an existing concept, or whether the code it builds on is what should change, and raise that with the owner rather than working around it. Check the tock against the tick's behaviour and evidence. Tock passes often find tangible improvements in speed, memory or reliability, so a slice is not finished until its tock is done.
- Build the smallest useful end-to-end slice first, then add processing stages incrementally.
- Keep scope grounded in Merrill X3F requirements.
- Defer advanced logging and production hardening to a dedicated later phase.
- Use Rust for core code. Supporting scripts may use Python.
- For export-validator warning decisions and justifications, consult [the capture EXIF checks](./crates/foveonic/tests/common/capture_exif.rs).
- Follow the [test-input reproducibility contract](./docs/specs/performance-diagnostics.md#reproducible-test-inputs) when adding or changing maintained tests.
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

## Find and maintain documentation

Read the applicable specifications and selected plan before implementation. Follow directory indexes to relevant files and avoid rereading documents already in context.

Follow [`docs/contributing.md`](./docs/contributing.md) when writing comments, documentation, or source summaries. Keep `AGENTS.md` focused on operating instructions and `README.md` concise as the human entry point.

Host-specific notes, such as the owner's test machines and how to reach and use them, live in the main checkout's git-ignored `.local/environment/`. Read them before using another machine and record what you learn there, not in the repository.

Record agreed requirements in `docs/specs/`. Use small plans to track implementation progress, discoveries, and corrected assumptions ([where planning lives](./docs/contributing.md#where-planning-lives)). Capture project-specific knowledge from owner discussions and implementation experience.

After changing indexed documents or source summaries, regenerate indexes and run the checks in [`docs/contributing.md`](./docs/contributing.md#run-checks). Keep handwritten guidance outside generated markers.

<!-- INDEX:START -->

<!-- Generated from document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

- **[docs/](./docs/AGENTS.md)** Documentation contains agreed requirements and contribution conventions.
- **[plans/](./plans/AGENTS.md)** Small implementation plans track actionable steps, progress, discoveries, and checks.
- **[crates/](./crates/AGENTS.md)** Rust workspace crates carry their own source instructions and indexes.
- **[scripts/](./scripts/AGENTS.md)** Supporting tools provide reproducible external measurements without becoming part of photographic processing.
- **[site/](./site/AGENTS.md)** The static foveonic.app website is a placeholder that links to releases and source; the browser app is published beside it under /try/ (latest release) and /canary/ (main).

<!-- INDEX:END -->
