---
summary: "Give the app one owner of shutdown: one signal every long-lived thread listens to, one way to start such a thread, and one place that stops and waits for them before GPU state drops."
---

# One shutdown owner

**Next** — List the constructors that need the agreed scope and check the graphics startup lifetime against the existing joins.

**Review goal** — Worker checks, 100 Linux NVIDIA launches and exits, and native GUI suites show the owners finish before GPU teardown.

## Why

On Linux with the NVIDIA driver, the app crashed at exit when a thread that still held GPU objects ran after `main` returned. NVIDIA's EGL exit handlers called `dlclose` on the driver from the main thread's `exit()`, while the other thread was still dropping wgpu objects through it.

- The first case was the render worker dropping its engine. It was fixed by joining that thread, and the worker test `dropping_the_worker_waits_for_its_thread_to_release_the_engine` covers it.
- The 0.10.0 performance runs on the RTX 3050 Linux host crashed in 3 of 50 launches, all after the run had passed. The 0.10.0 release acceptance run left about twenty more SIGSEGV and SIGABRT core dumps. In every symbolized dump, the crashing thread was `navigator`. It was dropping `viewport::Resources` (egui renderer bind groups) through its `RenderState` clone, which was the last one, while the main thread was in `exit()`.
- For 0.10 the minimal fix joins each GUI thread that owns GPU state on its owner's drop, as the render worker already did: the navigator, the render coordinator, the batch worker and calibration training. The rendered-previews thread already joined. Each owner has a test that dropping it waits for its thread to release what it holds.

The `graphics-startup` thread is still unjoined. It builds the whole app, and if the window closes before the UI receives the app, the app drops on that detached thread.

The minimal fix leaves the rule implicit: any new thread that holds GPU state must remember to join, and nothing checks that it does. Threads with no GPU state still exit unjoined.

## Approach

A first version exists on the unpushed local branch `fix/exit-crash` as a single work-in-progress commit. It is not reviewed for merge.

- **Registry.** `shutdown::Shutdown` owns a stop signal (a crossbeam channel that disconnects) and a registry of named join handles. `spawn` starts a thread that waits only on channels it selects together with the signal. `spawn_waking` also takes a wake closure, for a thread that waits on its own condition variable.
- **Shutdown order.** It sits in one place, `Startup`'s drop: queue the final sidecar and settings writes, request stop, wake every thread, then join each one against one deadline. Rounds repeat until no new threads have registered, because graphics preparation can start threads while stop waits for it. Threads that do not stop are reported. GPU state drops only after that.
- **Bounded sends.** `Signal::send` sends a bounded reply unless stop comes first, so a full channel the closing app no longer reads cannot hold a thread.
- **Priority gate.** `Gate::close` ends every wait for demand or motion, so work held by state that drops after the threads stop still reaches its stop. It is registered by the app, never by a component, so tests that share nothing still own their gates.
- **Enforcement.** A GUI-crate `clippy.toml` bans `std::thread::spawn` and `std::thread::Builder::spawn` outside the registry. Tests are exempt.
- **Excluded.** Core-crate library threads (disk cache, support log, diagnostics control, rayon pools) are excluded. They hold no GPU objects and belong to the library, not the app.


### Direction (owner, 2026-12-05)

Replace the registry with a scope context. Each owner holds a scope; a thread started from it belongs to it; dropping the scope signals stop and joins its threads, so stopping follows ownership instead of one global list. Tests create a local scope rather than reaching a shared shutdown handle, which should remove most of the draft's test churn. Keep the lint ban on `std::thread::spawn` and `std::thread::Builder::spawn` outside the scope, so the rule is enforced.

## Open issues

- **Size.** The draft is too large for a mechanical change: about +1150/−640 lines across 46 files. Most of the growth is in tests and test helpers, because tests that relied on drop to stop and flush threads now need a shutdown handle. The next attempt should first try to keep each component's constructor unchanged, for example by registering through a handle the app passes in once.
- **Test cascade.** On the Linux host, 6 render-worker GPU tests failed when run in sequence and passed alone. It is not yet known whether they also fail without the registry (the 6 GB limit).
- **Startup.** Graphics preparation cannot stop partway, so closing during startup waits for it.

## Steps

- [x] Decide with the owner whether the registry replaces the per-owner joins: a scope context replaces both (owner, 2026-12-05).
- [ ] Propose which constructors take a scope.
- [ ] Reduce the draft to a mostly mechanical migration that deletes about as much stop and join code as it adds.
- [ ] Check the render-worker test cascade against the base revision.
- [ ] Run the launch-and-quit loop on the Linux NVIDIA host (100 launches, 0 crashes) and the native GUI suites.
