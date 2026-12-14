---
summary: "Three donated SD1 Merrill files: one healthy, two damaged; follow-ups for reporting, batch continuation and rescuing the embedded JPEG."
status: archived
---

# Damaged originals

The samples remain useful for recovery tests. Batch continuation now has general coverage in the export work. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Found 2026-11-26. A user donated three SD1 Merrill files that an earlier version refused. They are in the [example release](../../docs/help-examples.md) under the examples' license, credited to applemax from DPReview.

- `sd1-merrill-low.x3f` is healthy and renders in the current build. Its error came from a version before reduced sizes were supported. No maintained test covers this body's LOW size from public inputs yet.
- `damaged-sd1-merrill-out-of-sync.x3f` (SHA-256 `0b6aa1ec8f4ae163dc5bc2e80fafbe4a6eff77425a5a2a2c9cbfafe76be9a83a`) has corrupt sensor data from row 932 of one layer. Letting the decoder continue soon reaches an invalid code, so rejecting it is correct.
- `damaged-sd1-merrill-zeroed-sectors.x3f` (SHA-256 `f349cc4a78c0654c9c0ac454c4a23f231b6a46b1aae5f673f6e06c869f98edc8`) has 31 zero-filled stretches aligned to 512-byte sectors, 11.3 MB of its 40.9 MB sensor data.
- Both damaged files have intact headers and properties. Their summaries read normally and they fail only when decoded. They do not exercise the case of a photo whose summary cannot be read.
- `cargo xtask examples sync` places `damaged-` files in a `damaged/` folder inside the examples folder. A checkout with the older command downloads them beside the working photographs.

Original follow-ups

- [ ] A maintained check over these files: listed, reported as damaged by name, and the rest of the folder keeps working. Add it with [no ignored tests left unsorted](../coherence-cleanup.md), which reworks how tests name their photographs.
- [ ] The command-line batch stops at the first damaged file and writes nothing for the files after it. It should skip damaged files, continue, and report them (owner, 2026-11-26).
- [ ] The user asked to rescue part of a damaged photograph. Each color layer is one compressed stream without restart points, so sensor data after the damage is lost. Both files carry a full-size embedded JPEG, intact in one and damaged near the bottom in the other. Exporting that JPEG is the realistic rescue.
- [ ] The user asked for the file name in the log where a time code appears.
- [ ] A synthetic damage routine was considered and set aside as low value (owner).
