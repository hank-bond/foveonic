---
summary: "A bounded temporary disk LRU keeps selection records and display previews of opened photos, each used only after re-checking its original's identity; photos are always decoded from their files when shown or exported."
kind: reference
status: accepted
implementation: conforming
---

# Disk cache

## Decoding happens on demand

A photo is decoded from its original file when the display or an export needs it, and at no other time. Nothing decodes or prepares a photo ahead of use, and no decoded sensor data is kept on disk. The owner decided this on 2026-12-03: decoding a Merrill takes about 120 ms against about 80 ms to read stored decoded samples, and that saving did not pay for the cache writes, repeated speculative preparation, contention with visible work and memory churn it caused while editing.

Decoding uses one persistent processing CPU pool sized from the host's available logical CPUs, separate from the GUI's own parallel drawing work. Independent planes and rows run on it in FIFO order without a photo-group completion barrier. Original loading may split Merrill, Quattro and Classic sensor streams and type-4 and type-5 CAMF after validating every join from the start of the stream; fragment storage is bounded by the declared sample count, every fragment decodes its verified lanes in lockstep on one worker, and the file caller joins each phase outside the pool. Decoding retains the full declared calibration block. Decoding for the display runs at User Initiated QoS on macOS, and export decoding at Utility QoS. Disk I/O and serialized GPU execution keep their existing owners.

The cache folder of earlier versions, which held decoded samples, is deleted once when the app starts. It is not read, and the cache settings saved under the earlier preference key reset to their defaults.

## What the cache keeps

The cache keeps, per photo, a selection record (capture summary and a small thumbnail) and a display preview of its latest photographic render. These let browsing, selection and import review show a photo's details and previews without reading its original again. Settings must distinguish disk caching from the shared memory-cache budget, including [browser thumbnails](./browser-previews.md). The cache defaults to enabled with a 10 GB decimal disk budget and covers every camera family. These are workspace preferences, separate from photo editing sidecars.

Storage must stay under the platform temporary directory. Cache identity includes canonical source location, modification time and file length. An entry is used only after its original's identity is read again at the time of use and matches the identity the entry was written under. That check reads file metadata, never the original's contents. It is the one rule for every entry: no entry is trusted without it. An original that is missing or unreadable serves no entries. A different observed identity must never reuse another source's entries. Records and previews share the same identity and disk budget. Records do not copy saved recipes: readers take a photo's recipe from its sidecar, so a recipe edited outside the app is picked up at its next use, and photo edits do not invalidate the identity.

Each identity check also updates the identity the cache reports for that photo, which the display compares with the source its images were made from, so a replaced original is noticed at its next use without reading the file again. Reports last while the photo's folder is open. A successful decode for display or export must report the identity verified during that decode. Export alone must not create a browsing record on disk.

Successful reuse updates recency. Eviction is plain least-recently-used across every entry: the oldest entries go first, records and previews alike. Consider an incoming entry before deleting existing files, and never evict it to make its own room. An entry larger than the whole budget is not written. Cache writes and maintenance run in bounded background work and must not delay image delivery. Failed or incomplete cache entries fall back to reading the original. Cache failures must not prevent ordinary rendering. Platform reboot boundaries invalidate retained entries. The app must not offer an arbitrary cache location outside temporary storage. Eviction that weighs an entry's value is planned separately.

The settings panel must offer the master switch, disk budget, cache usage and a clear-cache action. Preferences saved by earlier versions with the removed look-behind and look-ahead counts still load, ignoring those counts. Turning caching off retains existing disposable files until eviction, clearing or reboot, but prevents their use and further insertion. [Display previews](./browser-previews.md) share this temporary directory, source identity, LRU eviction, and byte budget. Clearing removes every entry. Usage counts every entry's bytes, and the photograph count is the number of selection records. No multi-photo decoded RAM cache is introduced.

## Writing entries

When the display opens a photo, its selection record is written in the background unless one already exists for its identity, with one pending write. The writer reads only the capture summary and the small embedded thumbnail, by seeking to them, and never decodes sensor data. A full queue drops the cache write, never an image request. Nothing else reads originals to fill the cache. The app does not read ahead of the selected photo: measured on 2026-12-11, reading neighbours ahead brought no render or preview latency benefit on SSD or a slow card, while costing about 1.4 s of CPU and 9–14 MB of reads per neighbour ([one-reader plan](../../plans/archived/one-original-reader.md#removing-read-ahead)). Exports decode from their originals and do not fill the cache. Display previews come only from completed photographic renders, written as the [browser previews](./browser-previews.md) describe. The cache does not store a preview made from the camera's largest embedded JPEG: measured on 2026-12-11, preparing one cost 380–574 ms of CPU and about 13 MB per open, it never appeared before the photographic render, and the render's preview replaced it ([one-reader plan](../../plans/archived/one-original-reader.md#removing-the-embedded-display-preview)).

## Using entries

Selection, capture/default loaders and preview checks read an entry's local metadata after the identity check, without reading the original's contents. An entry whose source changed or became unreadable stops being used. A corrupt entry falls back to the original. The browser shows no cache state: a visible thumbnail already shows its preview is there, and opening a photo always decodes its original.

[Browser thumbnail demand](./browser-previews.md) must take priority over cache publication and maintenance while yielding to selected-photo work, following the [priority tiers](./render-scheduling.md#priority). Foreground cancellation remains authoritative. Submitted batches outrank cache maintenance. Import-history matching reads only filesystem metadata and is not gated. Loading recipes and ratings for import review remains background work. Eviction runs after cache writes and policy changes, never on a timer.

The [single-read cache plan](../../plans/archived/single-read-cache.md) records the earlier complete-bundle design, including the decoded samples this specification removed.
