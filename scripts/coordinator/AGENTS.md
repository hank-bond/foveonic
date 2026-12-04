---
summary: "The test coordinator plans jobs onto registered hosts, runs them through Rex and merges one result."
---

# Test coordinator

Follow the [coordinator usage](../../docs/testing-coverage.md#test-coordinator). Coordination runs on one machine and execution happens on the hosts, each in its own checkout and target. Keep host names, addresses, paths and display layouts in the local registry, never in this code. Each host builds for itself. Every step runs through the Rex transport; add no second way to reach a host. A host needs only its Rex server, Tailscale and its build and test tools beforehand, which the [install scripts](./install/) check and prepare without anything owner-specific: the coordinator copies everything else it uses, every run. Paths on a host come from [layout.py](./layout.py).

Putting a host back has two retry layers: each step's wait and capture ride out a dropped link for up to five minutes after the first failure (`RECONNECT_SECONDS`), plus one request of up to two minutes (`REQUEST_SECONDS`), and the whole restore is tried `RESTORE_ATTEMPTS` (3) times, `RESTORE_RETRY_SECONDS` (30 s) apart. With contact lost for good, a host is given up on after about 22 minutes: three attempts of about seven minutes and two pauses. A teardown command that hangs with contact intact can take up to `STEP_SECONDS` (3 hours) before its session is closed.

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
