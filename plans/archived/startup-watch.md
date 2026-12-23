---
summary: "Fail a test launch whose workspace is not ready within its host's limit, so a startup that waits forever for frames reports what it saw instead of hanging."
status: archived
---

# Startup watch

Startup measurements are recorded here. Host display availability remains an operational constraint. See the [roadmap](../roadmap.md) and [backlog](../backlog.md) for current work.

The coordinator's `smoke-workspace` job on media-box (RTX 3050, KDE Plasma 6 Wayland) sometimes timed out at 600 s with an empty app log. The app had shown its first window. Startup prepares the engine only after the window's first frame is presented, and picks up the result on a later frame. Neither wait had a limit, and nothing was logged while waiting. A compositor that stops asking for frames, as seen with the displays powered off on 2026-12-02, would hold startup this way. The hang was not reproduced in 18 launches on 2026-12-05 covering a fresh rebuild, an empty NVIDIA shader cache, redoing the display setup and a foreground window, so the watch is there to make the next occurrence fail fast with evidence.

The owner approved the watch on 2026-12-05 and chose the limit from the measurements below.

- [x] A `startup-watch` thread, started at the beginning of native startup, waits until 10 s after process entry (now 15 s, or the host's own limit) for the workspace to become ready. Then it logs `startup.timed_out` with the elapsed time, whether the window presented a frame or reported itself occluded, the last surface failure and the last root drawing stage, saves the support log and exits with status 1. A startup that fails and shows its error ends the watch, and so does native startup returning, for example to show a launch error.
- [x] GUI support owns the support runtime. The normal exit and the watch save the log under one lock, so only one of them does it and the watch cannot exit while `main` is saving.
- [x] Confirm the watch fires on a real launch whose window gets no frames. The first coordinator run of this change on media-box, the first launch after a rebuild, failed at 10 s: the window presented its first frame at 293 ms, the last root drawing stage was that Present, no surface failure was reported and engine preparation never started. eframe ran no further frame, as with the displays powered off.
- [ ] Keep media-box's displays on through a whole coordinator run. Its displays turned off about 5.5 minutes after being turned on when nothing held an idle inhibitor, and stayed on for 7 minutes under `systemd-inhibit --what=idle:sleep`. The coordinator holds that inhibitor only around each GUI step, not between its display setup and a GUI launch after a long build. Launching with the displays off on purpose has not been tried yet.

- [x] Watch test runs only (owner, 2026-12-10). The first launch of the 0.11.1 draft on windows-box (UHD 630) with a cold shader cache had presented its window and prepared 155 of 310 graphics programs when the watch failed it at 10 s; the rerun was ready in 3.6 s. A person's slow first launch must finish, so only launches with `FOVEONIC_GUI_SMOKE_DIR` are watched.
- [x] Allow 15 s by default and let each host set its own limit (owner, 2026-12-10). The host registry's `startup_limit_seconds` reaches the app as `FOVEONIC_STARTUP_LIMIT_SECONDS`, and the packaged verifier takes `--startup-limit`. At the measured rate a cold first launch on windows-box takes about 20 s, so its 30 s leaves margin.

## Measurements

Milliseconds from `launch.started` to the app's `startup.first_present` and `startup.ready` events, release builds, 2026-12-05. Time before process entry is not included.

| Host | Launches | First present | Ready |
|---|---|---|---|
| media-box, RTX 3050, Vulkan | 18 | 201–302, typically 215 | 304–474 warm; 1638–1668 with an empty NVIDIA shader cache |
| MacBook Pro, M1 Pro, Metal | 23 | 132–175 | 160–228 |
| gaming-box-win, RTX 3090, DX12 | 23 | 307–331 | 1494–1548; DXC compiles every launch |

The first launch after a rebuild was the slowest on each host, but not by much. The slowest known host, windows-box (UHD 630), builds its pipelines in about 4 s ([shader caches](./shader-caches.md#measurements)). 10 s leaves about six times the slowest measured launch. That estimate was wrong for a cold first launch: on 2026-12-10 windows-box had prepared only 155 of 310 graphics programs at 10 s, which is why only test launches are watched.

## Findings

- The NVIDIA driver's own disk cache is the only shader cache on Linux: without an application `PipelineCache`, wgpu creates pipelines with a null Vulkan pipeline cache. With the host user's cache kept, launches stayed warm even right after rebuilding the app at the same path, and a launch with an empty cache wrote about 4.8 MB to it.
