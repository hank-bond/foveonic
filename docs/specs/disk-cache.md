---
summary: "A bounded temporary disk LRU keeps selection records and display previews read ahead from originals; photos are always decoded from their files when shown or exported."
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

The cache keeps, per photo, a selection record (capture summary, saved editing settings and a small thumbnail) and a display preview. These let browsing, selection and import review show a photo's details and previews without reading its original again. Settings must distinguish disk caching from the shared memory-cache budget, including [browser thumbnails](./browser-previews.md). The cache defaults to enabled with a 10 GB decimal disk budget and covers every camera family. These are workspace preferences, separate from photo editing sidecars.

Storage must stay under the platform temporary directory. Cache identity includes canonical source location, modification time and file length. Source changes must invalidate the associated identity when reading ahead next visits the photo. Foreground access to an entry uses its last verified identity without opening or statting the source. Cached entries may remain usable while the original is unavailable. A different observed identity must never reuse another source's entries. Records and previews share the same identity and disk budget. Photo edits update the recorded settings and do not invalidate the identity.

Successful reuse updates LRU recency. Eviction must prefer keeping the current selection neighborhood. Remove unrelated entries in LRU order, then farther neighbors before closer ones when necessary. Within one photo, the selection record takes preference over its display preview. Consider an incoming entry before deleting existing files. A farther insertion must be skipped if admitting it would evict closer data. The configured byte budget still applies when the full neighborhood cannot fit. Cache writes and maintenance run in bounded background work and must not delay image delivery. Failed or incomplete cache entries fall back to reading the original. Cache failures must not prevent ordinary rendering. Platform reboot boundaries invalidate retained entries. The app must not offer an arbitrary cache location outside temporary storage.

The settings panel must offer the master switch, disk budget, cache usage, separate behind/ahead read-ahead counts and a clear-cache action. Neighbor counts persist as application preferences and default to three photos behind and seven ahead, plus the current photo. Either count may be zero. Turning caching off retains existing disposable files until eviction, clearing or reboot, but prevents their use and further insertion. [Display previews](./browser-previews.md) share this temporary directory, source identity, LRU eviction, and byte budget. Clearing removes every entry. Usage counts every entry's bytes, and the photograph count is the number of selection records. No multi-photo decoded RAM cache is introduced.

## Reading ahead

The app reads ahead eligible files within the configured neighborhood of the selected photo, one photo at a time, to write their selection records and embedded display previews. It reads only each file's capture summary and embedded images, by seeking to them, never the whole original, and never decodes sensor data. The selected photo is not read ahead: the display decodes it, and that open writes its entry. Counts follow the browser's visible folder/image order, excluding concealed rows except for a concealed photo still active in the viewport. Clamp at either end without extending the opposite side. No selected photo means no reading ahead. Start with the current photo, then increasing distance, favoring forward neighbors on ties. Changing selection, filtering, folder or policy must replace the remaining queue and cancel obsolete work. A repeated unchanged snapshot must not restart a completed or cleared pass. Queued and active photo rendering and scopes take priority. Reading ahead runs at the Speculative [priority tier](./render-scheduling.md#priority) and yields at bounded checkpoints, with lower CPU and I/O priority on macOS. A new foreground request cancels it at those checkpoints, and the interrupted photo is retried first after foreground work finishes. A changed source folder or cache policy discards the old attempt. Foreground source loading uses an independent thread and never waits for reading ahead. Submitted import batches retain their separate pause/resume policy.

When the display opens a photo that has no complete entry, its record and previews are written in the background, with one pending write. A full queue drops the cache write, never an image request. Exports decode from their originals and do not fill the cache.

## Using entries

A written or reused entry records the source identity it was verified against, so selection, capture/default loaders and preview recipe checks read its local metadata without synchronous source-card reads. Reading ahead re-verifies each neighbour's identity and saved recipe on every pass: an entry whose source changed or became unreadable stops being used, and a recipe edited outside the app is copied into the record. Successful local sidecar saves update cached settings asynchronously. A corrupt entry falls back to the original. Clearing the cache stops the current read-ahead pass. A neighborhood larger than the budget must not cause an endless read/evict loop. The browser shows no cache state: a visible thumbnail already shows its preview is there, and opening a photo always decodes its original.

[Browser thumbnail demand](./browser-previews.md) must take priority over reading ahead, publication and maintenance while yielding to selected-photo work, following the [priority tiers](./render-scheduling.md#priority). Foreground cancellation remains authoritative. Submitted batches outrank reading ahead. Import-history matching reads only filesystem metadata and is not gated. Loading recipes and ratings for import review remains background work. Eviction runs after cache writes, selection changes and policy changes, never on a timer.

The [single-read cache plan](../../plans/archived/single-read-cache.md) records the earlier complete-bundle design, including the decoded samples this specification removed.
