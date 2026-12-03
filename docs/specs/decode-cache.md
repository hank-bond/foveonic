---
summary: "A bounded temporary disk LRU keeps selection records and display previews read ahead from originals; photos are always decoded from their files when shown or exported."
kind: reference
status: accepted
implementation: conforming
---

# Disk cache

## Decoding happens on demand

A photo is decoded from its original file when the display or an export needs it, and at no other time. Nothing decodes or prepares a photo ahead of use, and no decoded sensor data is kept on disk. The owner decided this on 2026-12-03: decoding a Merrill takes about 120 ms against about 80 ms to read stored decoded samples, and that saving did not pay for the cache writes, repeated speculative preparation, contention with visible work and memory churn it caused while editing.

Entries that earlier versions stored as decoded samples (`.decode` files) are removed by the cache's next maintenance pass. They are not read.

## What the cache keeps

The cache keeps, per photo, a selection record (capture summary, saved editing settings and a small thumbnail) and a display preview. These let browsing, selection and import review show a photo's details and previews without reading its original again. Settings must distinguish disk caching from the shared memory-cache budget, including [browser thumbnails](./browser-previews.md). The cache defaults to enabled with a 10 GB decimal disk budget. Merrill and Quattro default on, Classic off. Each family has its own checkbox. These are workspace preferences, separate from photo editing sidecars.

Storage must stay under the platform temporary directory. Cache identity includes canonical source location, modification time and file length. Source changes must invalidate the associated identity during background refresh or folder reload. Foreground access to a ready entry uses the last background-verified identity without opening or statting the source. Cached entries may remain usable while the original is unavailable. A different observed identity must never reuse another source's entries. Records and previews share the same identity and disk budget. Photo edits update the recorded settings and do not invalidate the identity.

Successful reuse updates LRU recency. Eviction must prefer keeping the current selection neighborhood. Remove unrelated entries in LRU order, then farther neighbors before closer ones when necessary. Within one photo, the selection record takes preference over its display preview. Consider an incoming entry before deleting existing files. A farther insertion must be skipped if admitting it would evict closer data. The configured byte budget still applies when the full neighborhood cannot fit. Cache writes and maintenance run in bounded background work and must not delay image delivery. Failed or incomplete cache entries fall back to reading the original. Cache failures must not prevent ordinary rendering. Platform reboot boundaries invalidate retained entries. The app must not offer an arbitrary cache location outside temporary storage.

The settings panel must offer the master switch, disk budget, architecture checkboxes, cache usage, separate behind/ahead read-ahead counts and a clear-cache action. Neighbor counts persist as application preferences and default to three photos behind and seven ahead, plus the current photo. Either count may be zero. Turning caching off retains existing disposable files until eviction, clearing or reboot, but prevents their use and further insertion. [Display previews](./browser-previews.md) share this temporary directory, source identity, architecture policy, LRU eviction, and byte budget. Clearing removes every entry. Usage counts every entry's bytes, and the photograph count is the number of selection records. No multi-photo decoded RAM cache is introduced.

## Reading ahead

The app reads ahead the originals of eligible files within the configured neighborhood of the selected photo, one photo at a time, to write their selection records and embedded display previews. Reading ahead never decodes sensor data. Counts follow the browser's visible folder/image order, excluding concealed rows except for a concealed photo still active in the viewport. Clamp at either end without extending the opposite side. No selected photo means no reading ahead. Start with the current photo, then increasing distance, favoring forward neighbors on ties. Changing selection, filtering, folder or policy must replace the remaining queue and cancel obsolete work. A repeated unchanged snapshot must not restart a completed or cleared pass. Respect all architecture switches. Queued and active photo rendering and scopes take priority. Reading ahead runs at the Speculative [priority tier](./render-scheduling.md#priority) and yields at bounded checkpoints, with lower CPU and I/O priority on macOS. A new foreground request cancels it at those checkpoints, and the interrupted photo is retried first after foreground work finishes. A changed source folder or cache policy discards the old attempt. Foreground source loading uses an independent thread and never waits for reading ahead. Submitted import batches retain their separate pause/resume policy.

When the display opens a photo that has no complete entry, the original it just read also prepares that photo's record and previews in the background, with one pending write. A full queue drops the cache write, never an image request. Exports decode from their originals and do not fill the cache.

## Readiness

Grid and list previews must show small muted status dots beside filenames. In the grid, place the dot at the bottom right in the caption area, outside the photograph. Gray means disabled or unsupported caching, yellow means queued or being prepared, green means the photo's selection record and its previews are ready, and red means supported but currently uncached. Red may follow eviction, clearing, a failed insertion or an entry larger than the budget. Hover text must explain the state. Unknown eligibility may remain yellow while metadata checking is queued. The badge must follow source identity, policy, clearing and eviction. Each photo must publish readiness as soon as its entry is written, without waiting for other photos or a complete folder scan. All image assets must be extracted from the same original buffer. Foreground selection and previews must use a ready entry without synchronous source-card reads. Capture/default loaders and preview recipe checks must use its local metadata snapshot. Source identity and external sidecar changes are checked in background work. Successful local sidecar saves update cached settings asynchronously. Readiness scanning runs off the UI thread. Clearing the cache stops the current read-ahead pass. A neighborhood larger than the budget must not cause an endless read/evict loop.

[Browser thumbnail demand](./browser-previews.md) must take priority over reading ahead, publication and maintenance while yielding to selected-photo work, following the [priority tiers](./render-scheduling.md#priority). Foreground cancellation remains authoritative. Submitted batches outrank reading ahead. Import-history matching reads only filesystem metadata and is not gated. Loading recipes and ratings for import review remains background work.

Readiness scans and eviction bookkeeping must follow the same cancellation policy as reading ahead. A changed selection must stop an obsolete directory walk at its next checkpoint, and the replacement neighborhood must take priority over a directory-wide readiness scan. Interrupted scans must not publish stale readiness or postpone a retry as though the scan completed.

The [single-read cache plan](../../plans/archived/single-read-cache.md) records the earlier complete-bundle design, including the decoded samples this specification removed.
