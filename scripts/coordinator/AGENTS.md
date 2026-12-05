---
summary: "The test coordinator plans jobs onto registered hosts, runs them through Rex and merges one result."
---

# Test coordinator

Follow the [coordinator usage](../../docs/testing-coverage.md#test-coordinator). Coordination runs on one machine and execution happens on the hosts, each in its own checkout and target. Keep host names, addresses, paths and display layouts in the local registry, never in this code. Each host builds for itself. Every step runs through the Rex transport; add no second way to reach a host. A host needs only its Rex server, Tailscale and its build and test tools beforehand, which the [install scripts](./install/) check and prepare without anything owner-specific: the coordinator copies everything else it uses, every run. Paths on a host come from [layout.py](./layout.py).

Putting a host back has two retry layers. The whole restore is tried `RESTORE_ATTEMPTS` (3) times, `RESTORE_RETRY_SECONDS` (30 s) apart, and within an attempt each step's wait and capture ride out a dropped link until `RECONNECT_SECONDS` (5 minutes) after their first failure. Every other Rex request, such as listing sessions at the start of an attempt, gives up after `REQUEST_SECONDS` (2 minutes), and a wait after the step's remaining `STEP_SECONDS` (3 hours) plus that. With contact lost for good, each attempt usually ends at its first request, so the host is given up on after about 7 minutes; an attempt whose link drops during a step can add the 5-minute window, and a wait that hangs without failing can last up to its step's limit.

<!-- INDEX:START -->

<!-- Generated from source summaries and document frontmatter. Do not edit by hand. Run `cargo run -p docs-index`. -->

### Source files

- **[__init__.py](./__init__.py)** Coordinate test jobs on registered hosts through Rex and merge their results.
- **[host_tool.py](./host_tool.py)** Run coordinator steps on a test host: check tools, update the checkout, prepare inputs and run tests.
- **[hosts.py](./hosts.py)** Load and validate the local host registry that names the coordinator's test hosts.
- **[jobs.py](./jobs.py)** Build coordinator jobs from the tested revision's test catalogs and plan which registered hosts run each one.
- **[layout.py](./layout.py)** Where the coordinator keeps things on a test host, read by both the coordinator and the host tool.
- **[report.py](./report.py)** Merge the host reports and the shard pool's results into one result for a revision.
- **[rex.py](./rex.py)** Run commands and copy files on one host through the Rex command-line tool.
- **[runner.py](./runner.py)** Run one host's work at a revision: take it, ship the revision, prepare stages, test, then put it back.
- **[shards.py](./shards.py)** Hand split jobs' shards to free hosts, retry a failed one once elsewhere, and record how each ended.
- **[shipping.py](./shipping.py)** Ship a tested commit to hosts as Git bundles, incremental from the commit each host already has.

<!-- INDEX:END -->
