---
summary: "Deferred idea: use the disk cache as a warm tier of processing checkpoints under the memory cache, with the measurements that motivate it."
status: archived
---

# Disk warm cache

The owner deferred disk checkpoints pending evidence that memory eviction causes costly rebuilds. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

Deferred by the owner on 2026-11-29 for a later look. Nothing here is implemented or approved.

On 2026-12-03 the owner removed decoded samples and all decoding ahead of use from the disk cache ([no pre-decode plan](./no-predecode.md)). Photos now always decode from their originals when shown or exported.

## Why the disk cache needs a new purpose

The decoded-source cache was built to hide a decode of about 500 ms by decoding neighbours ahead of the cursor. Decoding now takes 35–52 ms. On an M1 Pro's internal SSD, opening photographs with the cache off against warm measured the same within noise (one Merrill 362 against 342 ms, eight Merrill 1620 against 1670 ms, eight mixed cameras 2120 against 2179 ms). A 10 GB budget holds about 70 Merrill photographs as decoded samples (88 MB) plus an original copy (about 50 MB), preview and metadata.

What still costs time on slow media is reading the original: about 500 ms for a 50 MB file from a 100 MB/s card. Copying originals to fast storage ahead of use remains useful there, most of all in Import mode, and needs no decode.

A first small step is done: the cache keeps no original bytes. Only an import reads them, and it reads the source ([capture record slices](./capture-record-slices.md)). A photograph is ready to open without a copy.

## The idea

Keep the memory cache as the hot tier and make the disk a warm tier of the same processing checkpoints. A photograph evicted from memory, or opened again later, restores a checkpoint from disk and renders only what follows it. Each camera family names the checkpoint that stands for a loaded file, which the recipes already mark as sensor data. The gain should be largest on machines with little memory, where the hot tier evicts constantly.

## Reading a checkpoint against recomputing it

M1 Pro internal SSD, reads bypassing the file cache, writes with a sync: about 8 GiB/s (12 MiB in 1.7 ms, 184 MiB in 23 ms, 235 MiB in 29 ms). Writes took 4.9 ms for 12 MiB and 36 ms for 235 MiB. The files had just been written, so the read rate may be optimistic. Copying into GPU storage is not included.

Upstream work is the time to recompute everything up to that output from a decoded source. The file read and decode come on top.

| Render | Checkpoint | Size | Read | Upstream work replaced |
|---|---|---|---|---|
| Merrill quarter (79 ms) | reduced sensor after repair | 12 MiB | 1.5 ms | 43 ms |
| Merrill quarter | tone input | 11 MiB | 1.4 ms | 68 ms |
| Quattro quarter (132 ms) | reduced corrected sensor | 23 MiB | 2.9 ms | 62 ms |
| Quattro quarter | tone input | 14 MiB | 1.8 ms | 113 ms |
| Merrill native (394 ms) | conditioned tiles | 235 MiB | 29 ms | 259 ms |
| Merrill native | tone input | 176 MiB | 22 ms | 326 ms |
| Quattro native (553 ms) | raw colour | 62 MiB | 7.7 ms | 278 ms |
| Quattro native | tone input | 224 MiB | 28 ms | 460 ms |

The earliest outputs are not worth storing: the widened sensor is 184 MiB and takes 23 ms to read against 11 ms to recompute. At quarter scale a photograph's useful checkpoints are about 25–40 MiB, so 10 GB would hold a few hundred photographs.

## What is hard

- **Identity across restarts.** The memory cache compares checkpoints exactly, using values that are valid only within one run. A disk tier needs a stable key tied to the build, and a way to rule out a false match.
- **Reading back from the GPU.** Writing at eviction needs memory at the moment memory is short. Writing in the background when a checkpoint is created avoids that and writes some that are never read.
- **More cache states.** Every rule about what is kept, evicted first and invalidated gains a disk counterpart, which the tests must cover.
- **Write volume.** Native checkpoints are 60–235 MiB each.

## Not yet known

- Where a 360 ms photograph open goes. Decode and a fresh quarter render account for about 115 ms. If most of the rest is outside rendering, checkpoints will not shorten browsing.
- What the app does on returning to a photograph that has a stored rendered preview: whether it shows the preview and stops or renders again.
- Read speed on a slower disk, and the slow-card case.

## Suggested order when revisited

1. Measure the open path.
2. Build the smallest slice: one checkpoint per photograph at working scale, written by the neighbour prefetch in place of decoded samples, and measure arrow-key browsing.
3. Generalise to later checkpoints only if that pays.
