---
summary: "Documentation uses concise requirements, evolving progress plans, frontmatter summaries, and generated directory indexes."
kind: reference
read_when: "Read before writing documentation or source summaries."
---

# Contribution conventions

## Place knowledge

- `README.md` introduces the app to end users in friendly, nontechnical language. Advertise capabilities and keep a small Mac build section at the end. Keep implementation details, validation reports and contributor checks in developer documentation.
- `AGENTS.md` gives operating instructions and routes readers to relevant files.
- `docs/specs/` records required behavior agreed with the owner.
- `plans/` tracks steps, progress, checks, discoveries, and corrected assumptions for an implementation attempt.
- Research references in `docs/` catalog evidence and alternatives independently of the current implementation proposal.
- Comments beside code explain local intent and constraints. Separate documents capture knowledge that code does not explain.

Create additional document categories when work needs them. Give each fact one home and link instead of duplicating it. Keep documentation lean, plain, and grounded in actual discussions and work. User-facing copy uses camera names such as **Quattro H**. **Tiger** is an internal architecture name for code and developer documentation. User-facing copy, including method menus, help and messages, calls the Reference method **Camera**. Code, serialized values and repository prose keep **Reference**. Cameras and their maker may be named, for example Sigma X3F files or the Sigma DP2 Merrill. Do not name the camera maker's software, its SDK or libraries, or the company as the author of processing software, in prose, comments, test names, commit messages or UI text. Say "the original software" instead.

### Where planning lives

- Local notes under `.local/`, which are untracked, hold everything leading up to a change: exploration, release sequencing and version targets, conversation scratch, and handoffs between sessions and agents.
- The [roadmap](../plans/roadmap.md) sets priorities. The [backlog](../plans/backlog.md) records when to revisit deferred work. Keep the steps in the plan that owns the work. At tock follow the [plan lifecycle](../plans/AGENTS.md).
- The repository holds what has landed or been decided, recorded in the same change. Requirements go in `docs/specs/`. A plan in `plans/` holds its decisions, progress, discoveries and remaining steps. Plans are named by topic, never by version.
- Release information lives with the release: its changelog section and the GitHub release description. The repository keeps no per-release plans.

## Keep documentation portable

Use repository-relative paths or clearly marked placeholders in examples, not personal absolute paths or private checkout locations. Historical evidence references must point to checked-in files or public sources. Summarize findings and limitations instead of citing machine-only captures, logs, scripts, or binaries. Directory conventions and reproducible command examples may use ignored cache and output paths.

## Write specifications and plans

Give each specification one subject. Record durable requirements, not personal setup or temporary investigation details. Summarize investigation findings and limitations in plans without depending on private historical artifacts. State required behavior separately from implementation choices and reasons. Use **must**, **should**, and **may** when they clarify requirements.

Set `status: accepted` when requirements are agreed and contain enough detail for their stated scope. Set `status: draft` when requirements remain unresolved, and identify the open questions. Ask the owner about missing decisions.

Set `implementation: incomplete` until code and evidence satisfy all stated requirements. Set `implementation: conforming` once they do. Acceptance and implementation are separate states.

Link plans to the requirements they implement. Use small action-oriented checklists and update them during work. Move lasting requirements into specifications and keep temporary techniques and findings in the plan. Creating a plan does not authorize implementation.

Keep open-ended research and candidate workflows outside specifications. Keep exploratory plans in local notes until a direction is agreed. When starting a concrete implementation slice, record its agreed behavior in the relevant specification without turning the wider research catalog into requirements.

## Format documents

Every Markdown file except `README.md` starts with frontmatter containing a one-sentence `summary`. Ordinary documentation also has `kind: reference`, `explanation`, `how-to`, or `tutorial`. Plans and `AGENTS.md` omit `kind`.

Specifications include `status` and `implementation`. Open plans omit `status`. An open plan has a next step someone is working on. A plan moves to `plans/archived/` with `status: archived` once its main work lands or no one is working on it. Preserve its findings, update links, and remove obsolete continuation instructions. Transfer active and deferred work as described in [the plans index](../plans/AGENTS.md). Add `read_when` only when the summary does not make the reading trigger clear. Put each field on one line and quote prose values.

Use one top-level title, sentence-case headings, relative repository links, and prose without hard wrapping. README layout is flexible. Avoid unnecessary negative framing and inventories readers can derive from code.

## Maintain indexes and source guidance

Each directory index describes how its files fit together and lists local documents and indexed immediate subdirectories. Add an `AGENTS.md` where navigation or local instructions are useful.

Rust files start with a `//!` responsibility summary. Python tools start with a module docstring summary. Use descriptive names and keep required attribution for third-party code.

### Write comments

Use simple, friendly language. Explain why a choice matters when the reason is not obvious from the code. Record useful lessons, surprising reader or library behavior, and constraints that a future change could accidentally break. Do not narrate routine steps that the code already makes clear.

Keep API contracts clear, including units, ownership, failure behavior, and caller obligations. Short module summaries still describe each file's responsibility. Use technical terms where precision needs them, and explain unfamiliar terms rather than piling them together.

Use short, plain sentences in prose, including comments and user-facing copy. Do not use semicolons. Split separate thoughts into sentences. Leave code examples and required license text intact.

The Rust tool generates index blocks between `<!-- INDEX:START -->` and `<!-- INDEX:END -->`. Edit summaries and regenerate rather than editing generated content. Source indexes omit adjacent test files.

## Run checks

Run from the repository root. Check tools and prepare photographic inputs using [test environment setup](./testing-coverage.md#test-environment-setup).

On every change, run the [change gate](./testing-coverage.md#change-gate) on a macOS GPU host. It runs the Python suites below and, in release mode, the workspace tests and the renderer example's tests. It adds Clippy for the browser build, without `--offline`, since a host may not yet have the browser-only crates, the ignored-test groups the inventory marks for the gate, every native smoke and scenario job and a narrowed slider matrix. Formatting, native Clippy and documentation checks remain separate commands.

Use one test harness thread for workspace and required ignored checks. Selected core numerical and artifact checks share device/kernel setup with fresh executors; initialization, diagnostics and lifecycle checks keep fresh devices. These fixtures do not establish cold-start or latency results. Tests that exercise concurrency still create their own threads. Dedicated parallel diagnostic controls keep their existing scheduling. Debug GUI test workers use the same 8 MiB stack budget as CI; keep that override scoped to the test command. Packaged application checks use their normal stack, and the release smoke verifier removes this override.

```sh
RUST_MIN_STACK=8388608 cargo test --offline --workspace -- --test-threads=1
RUST_MIN_STACK=8388608 cargo test --offline --release -p foveonic --example profile_pipeline -- --test-threads=1
cargo clippy --offline --workspace --all-targets -- -D warnings
CLIPPY_CONF_DIR=crates/foveonic/src/nodes cargo clippy --offline --locked -p foveonic --lib -- -A clippy::disallowed_methods
CLIPPY_CONF_DIR=crates/foveonic/src/platform cargo clippy --offline -p foveonic -p foveonic-gui --lib --bin foveonic-gui --target wasm32-unknown-unknown -- -D warnings
cargo fmt --all -- --check
cargo run --offline -p docs-index -- --root "$PWD"
cargo run --offline -p docs-index -- --root "$PWD" --check
.local/test-python/bin/python -m unittest discover -s crates/foveonic-gui/assets -p 'test_*.py'
.local/test-python/bin/python -m unittest discover -s scripts/profiling -p 'test_*.py'
.local/test-python/bin/python -m unittest discover -s scripts -p 'test_*.py'
```

The explicit renderer-example command covers render options, replay requests, sample comparisons and independent verification. Keep it alongside the workspace and required ignored-test commands.

Documentation checks cover metadata, titles, relative file links and stale indexes. Review prose and requirement meaning separately. Artwork tests need Python. Ordinary app builds do not.

Run every required GPU/original-file command from the [ignored Rust capability inventory](./testing-coverage.md#ignored-rust-test-inventory), using its exact disposable fixture sets and environment assignments. The planner groups the compiled tests by the markers in their ignore reasons before emitting serial libtest commands. Give a new ignored test the markers it needs, or an `excluded:` reason. A blanket workspace `--ignored` selection also includes the inventory's exclusions and does not supply their inputs. Missing required inputs and failed checks must remain explicit release blockers.

Tests check behavior Foveonic promises. Delete research probes once their result is recorded, as [the suite's scope](./testing-coverage.md#what-the-suite-tests) describes. Do not assume access to private originals.
