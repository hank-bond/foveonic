---
summary: "The test coordinator plans jobs onto registered hosts, runs them through Rex and merges one result."
---

# Test coordinator

Follow the [coordinator usage](../../docs/testing-coverage.md#test-coordinator). Coordination runs on one machine and execution happens on the hosts, each in its own checkout and target. Keep host names, addresses, paths and display layouts in the local registry, never in this code. Each host builds for itself. Every step runs through the Rex transport; add no second way to reach a host.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[__init__.py](./__init__.py)** Coordinate test jobs on registered hosts through Rex and merge their results.
- **[hosts.py](./hosts.py)** Load and validate the local host registry that names the coordinator's test hosts.
- **[jobs.py](./jobs.py)** Declare coordinator jobs and plan which registered hosts run each selected job.
- **[report.py](./report.py)** Merge per-host coordinator reports into one result for a revision.
- **[rex.py](./rex.py)** Run commands and copy files on one host through the Rex command-line tool.
- **[runner.py](./runner.py)** Run one host's assigned jobs at a revision: take its lock, ship and check out the revision, build and test.
- **[shells.py](./shells.py)** Render coordinator steps as scripts for a host's shell: POSIX sh or Windows PowerShell.

<!-- INDEX:END -->
