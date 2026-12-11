//! Owns the job queue, the working set and admission, and advances admitted jobs together one step per tick.

use super::{
    image_cache::ImageCache,
    memory::{MemoryTarget, Side, SideBytes},
    queue::{Queue, Queued},
    Engine, MemoryReservation, MemoryResources, MemoryTrim, PhotoKey, PhotoRender, Purpose,
    RenderExecution, RenderExecutionStart, RenderProgress, Settings, WorkingSet,
};
use crate::{
    gpu::{GpuMemoryNow, SpareRelease},
    inspection::Artifact,
    interactive::Superseded,
    priority::Priority,
    profile::Profile,
    source::Result,
};

/// Work the scheduler orders. The host defines what a job means.
pub trait Job {
    type Target: PartialEq + Clone;
    fn target(&self) -> &Self::Target;
    fn purpose(&self) -> Purpose;
    /// Exclusive jobs, such as color picks and exports, start only when no job is admitted.
    fn exclusive(&self) -> bool {
        false
    }
    /// The photo a job renders. Only one admitted job uses a photo at a time.
    fn photo(&self) -> Option<&std::path::Path> {
        None
    }
    /// The job's place within its tier. Lower ranks start first, and equal ranks
    /// start in submission order.
    fn rank(&self) -> usize {
        0
    }
    /// Whether this job waits while `ahead`, which did not fit beside the
    /// admitted jobs, waits for room. Whole images wait behind a patch.
    fn waits_behind(&self, _ahead: &Self) -> bool {
        false
    }
}

/// What starting a job needs next.
pub enum Start {
    /// The host completed the job itself, for example by reusing a visible image.
    Finished,
    /// The job waits for an input the host is acquiring until `Host::ready` reports it.
    Waiting,
    /// The job cannot start without changing the working set beside other jobs, or
    /// cannot get its input at all. It retries after a job finishes or retires,
    /// memory is freed, or the target changes.
    Deferred,
    Render(Box<Render>),
}

/// A render of one working photo.
pub struct Render {
    pub key: PhotoKey,
    pub settings: Settings,
    pub names: Vec<String>,
    pub profile: Profile,
}

pub enum Outcome {
    Rendered(Vec<Artifact>),
    Cancelled,
    /// The reduced working photo's sensor data is stale and needs the file again.
    NeedsOriginal,
    Failed(Box<dyn std::error::Error + Send + Sync>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Interruption {
    Continue,
    /// The job is obsolete.
    Cancel,
    /// The job is still wanted but gives way to higher-priority work.
    Yield,
}

/// The application side of every job: preparing inputs, deciding whether it is
/// still wanted, and delivering what it produced.
pub trait Host<J: Job> {
    /// Whether a job can start now. A `waiting` job returned `Start::Waiting` and
    /// must not be ready again until its input has changed.
    fn ready(&self, working: &WorkingSet, job: &J, waiting: bool) -> bool;
    /// `alone` is true when no other job is admitted. Otherwise the host must not
    /// load or prepare a working photo and returns `Start::Deferred` instead.
    fn start(
        &mut self,
        engine: &mut Engine,
        working: &mut WorkingSet,
        job: &mut J,
        alone: bool,
    ) -> Start;
    fn interruption(&self, job: &J) -> Interruption;
    fn progress(&self, job: &J, progress: RenderProgress);
    /// A started job returned to the queue to give way to other work.
    fn yielded(&mut self, job: &J);
    fn finish(&mut self, engine: &mut Engine, job: J, outcome: Outcome);
    /// Memory the host holds outside the working set, counted against the same target.
    fn retained(&mut self) -> MemoryReservation;
}

/// What admission weighs: memory held now and what running jobs will add.
#[derive(Clone, Copy)]
struct Needed {
    held: MemoryResources,
    /// The estimated GPU peaks of the jobs' remaining steps.
    future_bytes: u64,
}

impl Needed {
    /// Held memory with every job at its peak.
    fn at_peak(self) -> MemoryResources {
        MemoryResources {
            gpu_bytes: self.held.gpu_bytes.saturating_add(self.future_bytes),
            total_bytes: self.held.total_bytes.saturating_add(self.future_bytes),
            ..self.held
        }
    }

    #[cfg(test)]
    fn total(self) -> u64 {
        self.at_peak().total_bytes
    }
}

/// What a decision is checked against: the target, and at admission the
/// GPU limit, both from one reading of the device.
#[derive(Clone, Copy)]
struct Bounds {
    target: MemoryTarget,
    /// The device's memory with the engine's GPU limit. Running jobs are not
    /// checked against it between ticks: their usage grows into estimates
    /// already counted.
    gpu: Option<GpuMemoryNow>,
}

impl Bounds {
    /// How far jobs whose remaining peaks are `future_bytes` would take the
    /// device past the GPU limit. The device's usage already counts what is
    /// held, so this needs no walk of it.
    fn over_gpu_limit(self, future_bytes: u64) -> u64 {
        self.gpu.map_or(0, |gpu| {
            gpu.used_bytes
                .saturating_add(future_bytes)
                .saturating_sub(gpu.limit_bytes)
        })
    }

    /// What must be released to meet the target and the GPU limit.
    fn to_release(self, needed: Needed) -> SideBytes {
        let missing = self.missing(needed);
        SideBytes {
            gpu_bytes: missing.target.gpu_bytes.max(missing.over_gpu_limit_bytes),
            ..missing.target
        }
    }

    /// Whether releasing `releasable` could meet the target and the GPU
    /// limit. Only GPU memory released lowers the device's usage, while a
    /// combined target counts either side.
    fn within_reach(self, needed: Needed, releasable: SideBytes) -> bool {
        let target = self.target.shortfall(&needed.at_peak());
        let target_reached = match self.target {
            MemoryTarget::Combined(_) => {
                target.bytes() <= releasable.cpu_bytes.saturating_add(releasable.gpu_bytes)
            }
            MemoryTarget::Split { .. } => {
                target.cpu_bytes <= releasable.cpu_bytes && target.gpu_bytes <= releasable.gpu_bytes
            }
        };
        target_reached && self.over_gpu_limit(needed.future_bytes) <= releasable.gpu_bytes
    }

    /// What the target and the GPU limit lack with every job at its peak.
    fn missing(self, needed: Needed) -> Shortfall {
        Shortfall {
            target: self.target.shortfall(&needed.at_peak()),
            over_gpu_limit_bytes: self.over_gpu_limit(needed.future_bytes),
            future_bytes: Some(needed.future_bytes),
            gpu: self.gpu,
        }
    }
}

/// Why jobs do not fit together, which a job that waits for memory records.
#[derive(Clone, Copy, Debug, Default)]
struct Shortfall {
    /// What the target lacks on each side: with every job at its peak, or
    /// for a first speculative job, beside its delivered result alone.
    target: SideBytes,
    /// How far the device would go past the GPU limit.
    over_gpu_limit_bytes: u64,
    /// The estimated remaining peaks of every job counted. `None` when one
    /// of them has no estimate, which alone keeps it from fitting beside others.
    future_bytes: Option<u64>,
    /// The device's memory and the GPU limit, when admission read them.
    gpu: Option<GpuMemoryNow>,
}

impl Shortfall {
    /// Neither the target nor the GPU limit lacks anything. A job without
    /// an estimate may still not fit beside others.
    fn lacks_nothing(&self) -> bool {
        self.target == SideBytes::default() && self.over_gpu_limit_bytes == 0
    }
}

/// Why a job is retried once.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Retry {
    /// The device refused an allocation.
    OutOfMemory,
    /// Its GPU work did not run.
    WorkFailed,
}

struct Admitted<J> {
    job: J,
    /// When the target was first submitted.
    order: u64,
    execution: RenderExecution,
    profile: Profile,
    outcome: Option<Result<()>>,
}

pub struct Scheduler<J: Job> {
    engine: Engine,
    working: WorkingSet,
    /// The owner's memory cache preference, `None` for the default. With
    /// the device it sets the target memory settles at (`MemoryTarget`)
    /// and lowers the GPU limit beside a discrete GPU. Jobs may exceed the
    /// target while they run. Only a job too large to fit the GPU limit
    /// alone exceeds that.
    preference: Option<u64>,
    width_cap: Option<usize>,
    queue: Queue<J>,
    admitted: Vec<Admitted<J>>,
    image_cache: ImageCache,
    widest: usize,
    #[cfg(test)]
    abandoned: u64,
    /// First jobs that ran over a limit because nothing could make room.
    #[cfg(test)]
    over_limit_alone: u64,
    /// Jobs admitted after waiting for memory.
    #[cfg(test)]
    memory_waits: u64,
    /// Bytes released from cache to admit jobs.
    #[cfg(test)]
    released_for_admission: u64,
    /// GPU memory shortages seen, and jobs retried after one.
    #[cfg(test)]
    out_of_memory_shortages: u64,
    #[cfg(test)]
    out_of_memory_retries: u64,
    /// Why each job that waited for memory did not fit.
    #[cfg(test)]
    shortfalls: Vec<Shortfall>,
    /// Targets retried once after GPU memory ran out or their GPU work did
    /// not run. They run alone, and another such failure fails them. A
    /// target leaves when its job ends.
    retried: Vec<J::Target>,
}

impl<J: Job> Scheduler<J> {
    pub fn new(engine: Engine, preference: Option<u64>, image_cache: ImageCache) -> Self {
        Self {
            engine,
            working: WorkingSet::new(),
            preference,
            width_cap: None,
            queue: Queue::new(),
            admitted: Vec::new(),
            image_cache,
            widest: 0,
            #[cfg(test)]
            abandoned: 0,
            #[cfg(test)]
            over_limit_alone: 0,
            #[cfg(test)]
            memory_waits: 0,
            #[cfg(test)]
            released_for_admission: 0,
            #[cfg(test)]
            out_of_memory_shortages: 0,
            #[cfg(test)]
            out_of_memory_retries: 0,
            #[cfg(test)]
            shortfalls: Vec::new(),
            retried: Vec::new(),
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_and_working(&mut self) -> (&mut Engine, &mut WorkingSet) {
        (&mut self.engine, &mut self.working)
    }

    /// Host memory plus cached images.
    pub fn with_cached_images(&self, mut retained: MemoryReservation) -> MemoryReservation {
        retained.merge(&self.image_cache.reservation());
        retained
    }

    /// Release memory down to the target: cached images first, oldest
    /// first, then the working set in its trimming order. Returns host
    /// memory plus the cached images that remain, and the trim.
    pub fn trim(&mut self, retained: &MemoryReservation) -> (MemoryReservation, MemoryTrim) {
        let target = self.bounds(false).target;
        let resources = self.resources(retained);
        self.release_down_to(retained, resources, target, target, SpareRelease::Target)
    }

    /// The target and, when `admitting`, the GPU limit, from one reading.
    fn bounds(&self, admitting: bool) -> Bounds {
        let gpu = self.engine.gpu.memory_now();
        Bounds {
            target: MemoryTarget::for_device(self.preference, gpu),
            gpu: gpu.filter(|_| admitting).map(|gpu| GpuMemoryNow {
                limit_bytes: super::memory::gpu_limit(self.preference, gpu),
                ..gpu
            }),
        }
    }

    /// Release cache, in the trimming order, until `shortfall` has gone
    /// from each side, or only what jobs and eviction-protected photos need
    /// is left. Below the target, eviction-protected photos keep their
    /// finishing inputs: their next finishing edits restart from them.
    fn release_shortfall(
        &mut self,
        retained: &MemoryReservation,
        target: MemoryTarget,
        shortfall: SideBytes,
    ) {
        let before = self.resources(retained);
        let limit = target.lowered(&before, shortfall);
        let (_, trim) =
            self.release_down_to(retained, before, limit, target, SpareRelease::Admission);
        let released = SideBytes {
            cpu_bytes: before.cpu_bytes.saturating_sub(trim.resources.cpu_bytes),
            gpu_bytes: before.gpu_bytes.saturating_sub(trim.resources.gpu_bytes),
        };
        if released.bytes() == 0 {
            return;
        }
        #[cfg(test)]
        {
            self.released_for_admission += released.bytes();
        }
        crate::diagnostics::event(
            crate::diagnostics::Category::Memory,
            "memory.released_for_admission",
            |fields| {
                let evicted: Vec<String> = trim
                    .evicted_photos
                    .iter()
                    .map(|key| format!("{}:{}", key.photo, key.resolution.name()))
                    .collect();
                fields
                    .u64("shortfall_cpu_bytes", shortfall.cpu_bytes)
                    .u64("shortfall_gpu_bytes", shortfall.gpu_bytes)
                    .u64("released_cpu_bytes", released.cpu_bytes)
                    .u64("released_gpu_bytes", released.gpu_bytes)
                    .str("evicted_photos", &evicted.join(","));
            },
        );
    }

    /// Host memory, cached images and the working set.
    fn resources(&self, retained: &MemoryReservation) -> MemoryResources {
        let held = self.with_cached_images(retained.clone());
        self.engine.memory_resources(&self.working, &held)
    }

    /// An upper estimate of what releasing could free on each side: cached
    /// images, counted on both, and the working set's releasable entries.
    fn releasable_bytes(&self) -> SideBytes {
        let images = self.image_cache.reservation().bytes();
        let working = self.engine.releasable_bytes(&self.working);
        SideBytes {
            cpu_bytes: working.cpu_bytes + images,
            gpu_bytes: working.gpu_bytes + images,
        }
    }

    /// Return a job to the queue, through `requeue`, for its one retry. After
    /// a shortage, the device refused what the estimate allowed, so no figure
    /// says how much the job needs: everything on the GPU side goes that
    /// running jobs and eviction-protected photos do not hold, finishing
    /// inputs and spare storage too. Requeueing first returns the failed
    /// attempt's storage as spare, so it goes as well. The job's photo is
    /// guarded meanwhile, so the retry still finds it and its stored stages.
    fn retry(
        &mut self,
        retry: Retry,
        photo: PhotoKey,
        host: &mut impl Host<J>,
        requeue: impl FnOnce(&mut Self),
    ) {
        requeue(self);
        if retry == Retry::WorkFailed {
            return;
        }
        let retained = host.retained();
        let shortfall = SideBytes {
            cpu_bytes: 0,
            gpu_bytes: u64::MAX,
        };
        let resources = self.resources(&retained);
        let limit = self.bounds(false).target.lowered(&resources, shortfall);
        // Absent when it was never loaded, or when a job for it still runs.
        let guard = self.working.guard(photo).ok();
        self.release_down_to(
            &retained,
            resources,
            limit,
            limit,
            SpareRelease::OutOfMemory,
        );
        drop(guard);
        self.wait_for_released();
    }

    /// Release down to `limit`, starting from `resources`, the caller's walk
    /// of what is held now: a walk costs far more than the decisions it feeds.
    fn release_down_to(
        &mut self,
        retained: &MemoryReservation,
        resources: MemoryResources,
        limit: MemoryTarget,
        target: MemoryTarget,
        reason: SpareRelease,
    ) -> (MemoryReservation, MemoryTrim) {
        let walk = |scheduler: &Self| {
            let held = scheduler.with_cached_images(retained.clone());
            let resources = scheduler.engine.memory_resources(&scheduler.working, &held);
            (held, resources)
        };
        let mut walked = (self.with_cached_images(retained.clone()), resources);
        // Cached images are GPU memory.
        super::memory::bounded_trim(
            self,
            &mut walked,
            0,
            |(_, resources)| limit.over(resources, Side::Gpu),
            walk,
            |scheduler| scheduler.image_cache.drop_oldest(),
        );
        let (held, resources) = walked;
        // Dropped image storage returns as spare, which the trim counts.
        let trim =
            self.engine
                .release_memory(&mut self.working, limit, target, &held, resources, reason);
        (held, trim)
    }

    /// The preference Automatic stands for on this device.
    pub fn automatic_preference(&self) -> u64 {
        MemoryTarget::automatic_preference(self.engine.gpu.memory_now())
    }

    /// Set the memory cache preference. The app restates it after every
    /// delivered frame, so an unchanged one must not retry deferred jobs. A
    /// smaller one retires running jobs instead (`retire_overflow`).
    pub fn set_memory_preference(&mut self, preference: Option<u64>) {
        let changed = preference != self.preference;
        self.preference = preference;
        if changed {
            self.memory_changed();
        }
    }

    /// Working photos that trimming never evicts.
    pub fn set_eviction_protected(&mut self, keys: impl IntoIterator<Item = PhotoKey>) {
        self.working.set_eviction_protected(keys);
    }

    /// The host freed memory, for example by trimming, so deferred jobs may fit now.
    pub fn memory_changed(&mut self) {
        self.queue.memory_changed();
    }

    /// Performance tests and profiling may cap how many jobs run together.
    pub fn set_width_cap(&mut self, cap: Option<usize>) {
        self.width_cap = cap;
    }

    /// The most jobs that have stepped together in one tick, for performance tests.
    pub fn widest(&self) -> usize {
        self.widest
    }

    /// Executions begun and then set aside because they did not fit. Each
    /// one costs building the job's graph.
    #[cfg(test)]
    pub(crate) fn abandoned(&self) -> u64 {
        self.abandoned
    }

    #[cfg(test)]
    pub(crate) fn over_limit_alone(&self) -> u64 {
        self.over_limit_alone
    }

    #[cfg(test)]
    pub(crate) fn memory_waits(&self) -> u64 {
        self.memory_waits
    }

    #[cfg(test)]
    pub(crate) fn released_for_admission(&self) -> u64 {
        self.released_for_admission
    }

    #[cfg(test)]
    pub(crate) fn out_of_memory_retries(&self) -> u64 {
        self.out_of_memory_retries
    }

    #[cfg(test)]
    pub(crate) fn out_of_memory_shortages(&self) -> u64 {
        self.out_of_memory_shortages
    }

    pub fn is_idle(&self) -> bool {
        self.admitted.is_empty() && self.queue.is_empty()
    }

    pub fn admitted(&self) -> impl Iterator<Item = &J> {
        self.admitted.iter().map(|admitted| &admitted.job)
    }

    pub fn queued(&self) -> impl Iterator<Item = &J> {
        self.queue.jobs()
    }

    /// A newer job for a queued target replaces it and keeps its place in line.
    /// A newer job for a running target waits behind the targets still queued.
    /// Otherwise, when edits arrive faster than every target can run, the
    /// targets served first would be served every time and the rest never.
    pub fn submit(&mut self, job: J) {
        self.queue.submit(job);
    }

    /// Change queued jobs in place, such as their rank, keeping whether each is
    /// waiting for its input or deferred.
    pub fn update_queued(&mut self, update: impl FnMut(&mut J)) {
        self.queue.update(update);
    }

    /// Drop queued jobs the host no longer wants. Admitted jobs learn of it
    /// through `Host::interruption`.
    pub fn retain_queued(&mut self, keep: impl FnMut(&J) -> bool) {
        self.queue.retain(keep);
        let (queue, admitted) = (&self.queue, &self.admitted);
        self.retried.retain(|target| {
            queue.contains(target) || admitted.iter().any(|a| a.job.target() == target)
        });
    }

    /// Drop every queued and admitted job without delivering them.
    pub fn drop_jobs(&mut self) {
        while let Some(admitted) = self.admitted.pop() {
            let mut profile = admitted.profile;
            let _ = admitted.execution.finish(
                &self.engine,
                &mut self.working,
                Err(Box::new(Superseded)),
                &mut profile,
            );
        }
        self.queue.clear();
        self.retried.clear();
    }

    /// Run one tick. Returns false when nothing could run.
    pub fn tick(&mut self, host: &mut impl Host<J>) -> bool {
        let mut progressed = self.apply_interruptions(host);
        let Some(tier) = self.best_tier() else {
            return progressed;
        };
        // The tick's submissions are admitted at its tier.
        self.engine.gpu.set_tier(tier);
        let lower = self
            .admitted
            .iter()
            .any(|admitted| admitted.job.purpose().priority() > tier);
        if lower {
            for admitted in &self.admitted {
                host.yielded(&admitted.job);
            }
            self.retire_all();
        }
        self.retire_overflow(host);
        progressed |= self.admit(tier, host);
        if self.admitted.is_empty() {
            return progressed;
        }
        // Viewport work rests from when its tick ends too, so a long step
        // does not use the rest up. A tick that steps nothing arms nothing.
        let viewport = tier == Priority::Viewport;
        if viewport {
            self.engine.priority().viewport_worked();
        }
        self.step_all(host);
        if viewport {
            self.engine.priority().viewport_worked();
        }
        true
    }

    fn apply_interruptions(&mut self, host: &mut impl Host<J>) -> bool {
        let mut changed = false;
        let mut index = 0;
        while index < self.admitted.len() {
            match host.interruption(&self.admitted[index].job) {
                Interruption::Continue => index += 1,
                Interruption::Cancel => {
                    let admitted = self.admitted.remove(index);
                    self.finish(admitted, Err(Box::new(Superseded)), host);
                    changed = true;
                }
                Interruption::Yield => {
                    host.yielded(&self.admitted[index].job);
                    self.retire(index);
                    changed = true;
                }
            }
        }
        changed
    }

    /// The highest tier with queued or admitted work, which the next tick runs.
    pub fn best_tier(&self) -> Option<Priority> {
        self.queue
            .best_tier()
            .into_iter()
            .chain(
                self.admitted
                    .iter()
                    .map(|admitted| admitted.job.purpose().priority()),
            )
            .min()
    }

    /// Start queued jobs of this tier, in order, while they fit.
    fn admit(&mut self, tier: Priority, host: &mut impl Host<J>) -> bool {
        let mut progressed = false;
        loop {
            let full = self.width_cap.is_some_and(|cap| self.admitted.len() >= cap)
                || self.admitted.iter().any(|admitted| {
                    admitted.job.exclusive() || self.retried.contains(admitted.job.target())
                });
            if full {
                return progressed;
            }
            let (admitted, working) = (&self.admitted, &self.working);
            let short = &self.retried;
            let Some(next) = self.queue.next(tier, |queued| {
                let job = &queued.job;
                host.ready(working, job, queued.waiting)
                    && (admitted.is_empty() || !short.contains(job.target()))
                    && !admitted.iter().any(|admitted| {
                        admitted.job.target() == job.target()
                            || job.photo().is_some() && admitted.job.photo() == job.photo()
                    })
            }) else {
                return progressed;
            };
            let exclusive = next.job.exclusive();
            if exclusive && !self.admitted.is_empty() {
                return progressed;
            }
            let target = next.job.target().clone();
            let mut queued = self.queue.take(&target).expect("next job is queued");
            progressed = true;
            let alone = self.admitted.is_empty();
            let render =
                match host.start(&mut self.engine, &mut self.working, &mut queued.job, alone) {
                    Start::Finished if exclusive => return progressed,
                    Start::Finished => continue,
                    Start::Waiting => {
                        queued.waiting = true;
                        self.queue.put_back(queued);
                        continue;
                    }
                    Start::Deferred => {
                        queued.deferred = true;
                        self.queue.put_back(queued);
                        continue;
                    }
                    Start::Render(render) => *render,
                };
            if !self.begin(queued, render, host) || exclusive {
                return progressed;
            }
        }
    }

    /// Returns false when admission should stop for this tick.
    fn begin(&mut self, queued: Queued<J>, mut render: Render, host: &mut impl Host<J>) -> bool {
        let priority = queued.job.purpose().priority();
        let names: Vec<&str> = render.names.iter().map(String::as_str).collect();
        let started = {
            let job = &queued.job;
            let host = &*host;
            let cancel = || host.interruption(job) != Interruption::Continue;
            let progress = |stage| host.progress(job, stage);
            self.engine.begin_render_execution(
                &mut self.working,
                render.key,
                &render.settings,
                &names,
                &cancel,
                &mut render.profile,
                Some(&progress),
            )
        };
        let started = match started {
            Ok(started) => started,
            Err(error) => {
                let Some(retry) = self.retries_once(&*error, queued.job.target()) else {
                    self.forget_retry(queued.job.target());
                    host.finish(&mut self.engine, queued.job, Outcome::Failed(error));
                    return true;
                };
                self.retry(retry, render.key, host, |scheduler| {
                    scheduler.queue.put_back(queued);
                });
                return false;
            }
        };
        let mut execution = match started {
            RenderExecutionStart::Ready(execution) => execution,
            RenderExecutionStart::Missing | RenderExecutionStart::NeedsOriginal(_) => {
                host.finish(&mut self.engine, queued.job, Outcome::NeedsOriginal);
                return true;
            }
            RenderExecutionStart::Superseded => {
                self.settle_cancelled(queued, host);
                return true;
            }
        };
        let retained = host.retained();
        let speculative = priority == Priority::Speculative;
        let fits = if !self.admitted.is_empty() {
            self.group_fits(priority, &retained, Some(&execution), self.bounds(true))
        } else if speculative {
            // A first speculative job runs only when its result fits in free
            // memory, so it never forces an eviction. The target describes
            // the steady state, so its transient peak is not counted against
            // it, only against the GPU limit.
            let bounds = self.bounds(true);
            let held = self.with_cached_images(retained);
            let needed = self.needed(&held, Some(&execution));
            let shortfall = Shortfall {
                target: self.result_shortfall(&held, &execution, bounds.target),
                over_gpu_limit_bytes: needed
                    .map_or(0, |needed| bounds.over_gpu_limit(needed.future_bytes)),
                future_bytes: needed.map(|needed| needed.future_bytes),
                gpu: bounds.gpu,
            };
            // A job without an estimate runs alone.
            if shortfall.lacks_nothing() {
                Ok(())
            } else {
                Err(shortfall)
            }
        } else {
            self.make_room_alone(&retained, &execution);
            Ok(())
        };
        if let Err(shortfall) = fits {
            self.abandon(execution, queued, render.profile, shortfall);
            return false;
        }
        if let Some(since) = queued.short_of_memory_since {
            #[cfg(test)]
            {
                self.memory_waits += 1;
            }
            crate::diagnostics::event(
                crate::diagnostics::Category::Memory,
                "memory.admitted_after_wait",
                |fields| {
                    fields.f64("waited_ms", since.elapsed().as_secs_f64() * 1000.);
                    // The graph's memory log line gives its estimate and what it then added.
                    if let Some(graph) = execution.graph_id() {
                        fields.u64("graph_id", graph);
                    }
                },
            );
        }
        execution.edit_use = self.working.record_use(render.key, queued.job.purpose());
        self.admitted.push(Admitted {
            job: queued.job,
            order: queued.order,
            execution,
            profile: render.profile,
            outcome: None,
        });
        true
    }

    /// Whether admitted jobs and the candidate fit `bounds`. Viewport jobs
    /// release cache down to the room they leave: cache has room only beside
    /// one render of every editing target together, so a group that still
    /// cannot fit leaves it none, and takes turns. Each side releases only
    /// what it lacks. Other work runs wider only in free memory.
    fn group_fits(
        &mut self,
        priority: Priority,
        retained: &MemoryReservation,
        candidate: Option<&RenderExecution>,
        bounds: Bounds,
    ) -> std::result::Result<(), Shortfall> {
        let held = self.with_cached_images(retained.clone());
        if priority != Priority::Viewport {
            return self.fits(&held, candidate, bounds);
        }
        let Some(needed) = self.needed(&held, candidate) else {
            return Err(Shortfall::default());
        };
        let shortfall = bounds.to_release(needed);
        if shortfall == SideBytes::default() {
            return Ok(());
        }
        // Cache that could not make the room stays: releasing it would cost
        // its next use and the group would take turns all the same.
        if !bounds.within_reach(needed, self.releasable_bytes()) {
            return Err(bounds.missing(needed));
        }
        self.release_shortfall(retained, bounds.target, shortfall);
        // Released memory shows in the device's usage once it is freed.
        let bounds = Bounds {
            gpu: bounds.gpu.and(self.bounds(true).gpu),
            ..bounds
        };
        let held = self.with_cached_images(retained.clone());
        self.fits(&held, candidate, bounds)
    }

    /// Whether every admitted execution, and the candidate, fit `bounds`
    /// alongside retained memory without evicting anything, and if not, why.
    fn fits(
        &self,
        retained: &MemoryReservation,
        candidate: Option<&RenderExecution>,
        bounds: Bounds,
    ) -> std::result::Result<(), Shortfall> {
        let shortfall = self
            .needed(retained, candidate)
            .map_or_else(Shortfall::default, |needed| bounds.missing(needed));
        if shortfall.future_bytes.is_some() && shortfall.lacks_nothing() {
            Ok(())
        } else {
            Err(shortfall)
        }
    }

    /// The first job runs whatever the target, which describes the steady
    /// state: trimming after the tick returns memory to it. It must still fit
    /// the GPU limit beside what is held. When its estimate does not, it
    /// releases what it can: GPU-side cache in the trimming order, then spare
    /// storage, and it waits for released memory that submitted work still
    /// uses. No other job of this scheduler is admitted to free memory for it.
    /// A job still over the limit then runs alone, since only the device can
    /// tell whether a large estimate is right, and a shortage retries it once.
    fn make_room_alone(&mut self, retained: &MemoryReservation, execution: &RenderExecution) {
        // A job without an estimate runs alone.
        let Some(future_bytes) = execution.future_bytes() else {
            return;
        };
        let over = |scheduler: &Self| {
            let bounds = scheduler.bounds(true);
            (bounds, bounds.over_gpu_limit(future_bytes))
        };
        let (bounds, shortfall) = over(self);
        if shortfall == 0 {
            return;
        }
        let gpu_side = SideBytes {
            cpu_bytes: 0,
            gpu_bytes: shortfall,
        };
        self.release_shortfall(retained, bounds.target, gpu_side);
        let (_, still_over) = over(self);
        if still_over > 0 {
            // Spare does not count as used, but a full device cannot place a
            // request no spare buffer fits.
            self.engine
                .gpu
                .trim_kept_for_reuse(0, SpareRelease::Admission);
            self.wait_for_released();
        }
        let (bounds, shortfall) = over(self);
        if shortfall == 0 {
            return;
        }
        #[cfg(test)]
        {
            self.over_limit_alone += 1;
        }
        crate::diagnostics::event(
            crate::diagnostics::Category::Memory,
            "memory.over_limit_alone",
            |fields| {
                fields.u64("over_bytes", shortfall);
                fields.u64("future_bytes", future_bytes);
                if let Some(gpu) = bounds.gpu {
                    fields.u64("gpu_used_bytes", gpu.used_bytes);
                    fields.u64("gpu_limit_bytes", gpu.limit_bytes);
                }
            },
        );
    }

    /// Wait for submitted work, so memory released for a job is free on the
    /// device before the job allocates: released memory stays in use until
    /// the work that last used it retires.
    fn wait_for_released(&self) {
        let _wait = crate::diagnostics::scope(
            crate::diagnostics::Category::Memory,
            "memory.wait_for_released",
        );
        // A lost device fails the job's own work, so the error is its to report.
        let _ = self.engine.wait_for_submitted_work();
    }

    /// What retained memory, every admitted execution and the candidate need
    /// at their peak. `None` when a job has no estimate.
    fn needed(
        &self,
        retained: &MemoryReservation,
        candidate: Option<&RenderExecution>,
    ) -> Option<Needed> {
        let executions: Vec<&RenderExecution> = self
            .admitted
            .iter()
            .map(|admitted| &admitted.execution)
            .chain(candidate)
            .collect();
        let future_bytes = executions.iter().try_fold(0_u64, |total, execution| {
            total.checked_add(execution.future_bytes()?)
        })?;
        Some(Needed {
            held: self
                .engine
                .execution_memory_resources(&self.working, retained, &executions),
            future_bytes,
        })
    }

    /// What the target lacks for retained memory plus the execution's
    /// delivered image. A job without an estimate lacks nothing: it runs alone.
    fn result_shortfall(
        &self,
        retained: &MemoryReservation,
        execution: &RenderExecution,
        target: MemoryTarget,
    ) -> SideBytes {
        let Some(delivery) = execution.delivery_bytes() else {
            return SideBytes::default();
        };
        let held = self
            .engine
            .execution_memory_resources(&self.working, retained, &[execution]);
        let delivered = Needed {
            held,
            future_bytes: delivery,
        };
        target.shortfall(&delivered.at_peak())
    }

    /// Return the latest-submitted jobs to the queue while the admitted set no
    /// longer fits even after releasing cache.
    fn retire_overflow(&mut self, host: &mut impl Host<J>) {
        if self.admitted.len() <= 1 {
            return;
        }
        let retained = host.retained();
        let bounds = self.bounds(false);
        while self.admitted.len() > 1 {
            let priority = self
                .admitted
                .iter()
                .map(|admitted| admitted.job.purpose().priority())
                .min()
                .unwrap();
            let Err(shortfall) = self.group_fits(priority, &retained, None, bounds) else {
                break;
            };
            let newest = self
                .admitted
                .iter()
                .enumerate()
                .max_by_key(|(_, admitted)| admitted.order)
                .map(|(index, _)| index)
                .unwrap();
            // It stays deferred so the same tick does not start it again.
            let admitted = self.admitted.remove(newest);
            self.requeue(admitted, Some(shortfall));
        }
    }

    fn step_all(&mut self, host: &mut impl Host<J>) {
        self.widest = self.widest.max(self.admitted.len());
        self.count_admitted();
        let tick = self.engine.tick();
        for admitted in &mut self.admitted {
            let job = &admitted.job;
            let host = &*host;
            let cancel = || host.interruption(job) != Interruption::Continue;
            match admitted
                .execution
                .step(&self.engine, &mut self.working, &cancel)
            {
                Ok(true) => {}
                Ok(false) => admitted.outcome = Some(Ok(())),
                Err(error) => admitted.outcome = Some(Err(error)),
            }
        }
        // A finished job's results must be complete before they are delivered.
        // Jobs that finish together wait once, for their own work only, and
        // ongoing steps stay in flight.
        let finished = self
            .admitted
            .iter()
            .filter(|admitted| admitted.outcome.is_some())
            .filter_map(|admitted| admitted.execution.last_submission())
            .max();
        let waited = tick.complete(finished);
        for admitted in &mut self.admitted {
            match &waited {
                Ok(waited) => {
                    let job = &admitted.job;
                    let host = &*host;
                    admitted
                        .execution
                        .complete_tick(*waited, &|stage| host.progress(job, stage));
                }
                Err(error) => admitted.outcome = Some(Err(error.to_string().into())),
            }
        }
        let mut index = 0;
        while index < self.admitted.len() {
            if self.admitted[index].outcome.is_none() {
                index += 1;
                continue;
            }
            let mut admitted = self.admitted.remove(index);
            let outcome = admitted.outcome.take().unwrap();
            if outcome.is_err() && host.interruption(&admitted.job) == Interruption::Yield {
                host.yielded(&admitted.job);
                self.requeue(admitted, None);
            } else if let Some(retry) = outcome
                .as_ref()
                .err()
                .and_then(|error| self.retries_once(&**error, admitted.job.target()))
            {
                let key = admitted.execution.key();
                self.retry(retry, key, host, |scheduler| {
                    scheduler.requeue(admitted, None);
                });
            } else {
                self.finish(admitted, outcome, host);
            }
        }
        self.count_admitted();
    }

    /// How many jobs run together, traced when it is stepped and after.
    fn count_admitted(&self) {
        crate::diagnostics::counter(
            crate::diagnostics::Category::Coordinator,
            "render.admitted_jobs",
            self.admitted.len() as f64,
        );
    }

    fn finish(&mut self, admitted: Admitted<J>, outcome: Result<()>, host: &mut impl Host<J>) {
        let Admitted {
            job,
            order,
            execution,
            mut profile,
            ..
        } = admitted;
        let key = execution.key();
        // `step_all` already offered a step's retryable error its one retry,
        // so the target has had it.
        let offered = outcome.as_ref().is_err_and(|error| retryable(&**error));
        let rendered = execution.finish(&self.engine, &mut self.working, outcome, &mut profile);
        // Work that did not run is found when the job retires its work, here,
        // and packaging its results can run out of memory. Its execution has
        // ended, so it goes back as it came.
        if let Some(retry) = rendered
            .as_ref()
            .err()
            .filter(|_| !offered)
            .and_then(|error| self.retries_once(&**error, job.target()))
        {
            self.retry(retry, key, host, |scheduler| {
                scheduler.memory_changed();
                scheduler.queue.put_back(Queued {
                    job,
                    order,
                    waiting: false,
                    deferred: false,
                    short_of_room: false,
                    short_of_memory_since: None,
                });
            });
            return;
        }
        let outcome = match rendered {
            Ok(PhotoRender::Rendered(artifacts)) => Outcome::Rendered(artifacts),
            Ok(PhotoRender::Superseded) => Outcome::Cancelled,
            Ok(PhotoRender::NeedsOriginal(_)) => Outcome::NeedsOriginal,
            Err(error) => Outcome::Failed(error),
        };
        self.memory_changed();
        self.forget_retry(job.target());
        host.finish(&mut self.engine, job, outcome);
    }

    fn settle_cancelled(&mut self, queued: Queued<J>, host: &mut impl Host<J>) {
        if host.interruption(&queued.job) == Interruption::Yield {
            host.yielded(&queued.job);
            self.queue.put_back(queued);
        } else {
            self.forget_retry(queued.job.target());
            host.finish(&mut self.engine, queued.job, Outcome::Cancelled);
        }
    }

    /// Release a started execution that does not fit now. Nothing is committed,
    /// and the job retries after memory changes.
    fn abandon(
        &mut self,
        execution: RenderExecution,
        mut queued: Queued<J>,
        mut profile: Profile,
        shortfall: Shortfall,
    ) {
        #[cfg(test)]
        {
            self.abandoned += 1;
        }
        let estimated_bytes = execution.future_bytes();
        let _ = execution.finish(
            &self.engine,
            &mut self.working,
            Err(Box::new(Superseded)),
            &mut profile,
        );
        queued.deferred = true;
        // A first job that missed free memory waits for room no admitted
        // job will free, so it holds nothing back.
        queued.short_of_room = !self.admitted.is_empty();
        self.short_of_memory(&mut queued, false, shortfall, estimated_bytes);
        self.queue.put_back(queued);
    }

    fn retire(&mut self, index: usize) {
        let admitted = self.admitted.remove(index);
        self.requeue(admitted, None);
    }

    /// Return a started job to the queue, `short_of_room` when it no longer
    /// fits for that reason. Its released memory may let deferred jobs fit.
    fn requeue(&mut self, admitted: Admitted<J>, short_of_room: Option<Shortfall>) {
        let estimated_bytes = admitted.execution.future_bytes();
        let mut queued = self.release(admitted);
        queued.deferred = short_of_room.is_some();
        queued.short_of_room = short_of_room.is_some();
        if let Some(shortfall) = short_of_room {
            self.short_of_memory(&mut queued, true, shortfall, estimated_bytes);
        }
        self.queue.put_back(queued);
    }

    /// Record that a job waits for memory: it did not fit, or, `running`, it
    /// no longer fit beside the jobs admitted with it, for `shortfall`. Its
    /// remaining peak, with its delivered view, was estimated at `estimated_bytes`.
    fn short_of_memory(
        &mut self,
        queued: &mut Queued<J>,
        running: bool,
        shortfall: Shortfall,
        estimated_bytes: Option<u64>,
    ) {
        queued
            .short_of_memory_since
            .get_or_insert_with(web_time::Instant::now);
        #[cfg(test)]
        self.shortfalls.push(shortfall);
        crate::diagnostics::event(
            crate::diagnostics::Category::Memory,
            "memory.admission_deferred",
            |fields| {
                fields
                    .bool("running", running)
                    .u64("admitted", self.admitted.len() as u64)
                    .u64("target_short_cpu_bytes", shortfall.target.cpu_bytes)
                    .u64("target_short_gpu_bytes", shortfall.target.gpu_bytes)
                    .u64("gpu_limit_over_bytes", shortfall.over_gpu_limit_bytes);
                if let Some(bytes) = estimated_bytes {
                    fields.u64("estimated_bytes", bytes);
                }
                if let Some(bytes) = shortfall.future_bytes {
                    fields.u64("future_bytes", bytes);
                }
                if let Some(gpu) = shortfall.gpu {
                    fields
                        .u64("gpu_used_bytes", gpu.used_bytes)
                        .u64("gpu_limit_bytes", gpu.limit_bytes);
                }
            },
        );
    }

    /// End a started job's execution without committing it.
    fn release(&mut self, admitted: Admitted<J>) -> Queued<J> {
        let Admitted {
            job,
            order,
            execution,
            mut profile,
            ..
        } = admitted;
        let _ = execution.finish(
            &self.engine,
            &mut self.working,
            Err(Box::new(Superseded)),
            &mut profile,
        );
        self.memory_changed();
        Queued {
            job,
            order,
            waiting: false,
            deferred: false,
            short_of_room: false,
            short_of_memory_since: None,
        }
    }

    /// Whether a job gets its one retry, and why: after GPU memory ran out,
    /// when `retry` makes room, or after its GPU work did not run, which is
    /// transient.
    fn retries_once(
        &mut self,
        error: &(dyn std::error::Error + Send + Sync + 'static),
        target: &J::Target,
    ) -> Option<Retry> {
        let out_of_memory = error.is::<crate::gpu::OutOfGpuMemory>();
        let retried = retryable(error) && !self.retried.contains(target);
        if out_of_memory {
            #[cfg(test)]
            {
                self.out_of_memory_shortages += 1;
                self.out_of_memory_retries += u64::from(retried);
            }
            crate::diagnostics::event(
                crate::diagnostics::Category::Memory,
                "memory.out_of_gpu_memory",
                |fields| {
                    fields.bool("retried", retried);
                },
            );
        }
        if !retried {
            return None;
        }
        self.retried.push(target.clone());
        Some(if out_of_memory {
            Retry::OutOfMemory
        } else {
            Retry::WorkFailed
        })
    }

    fn forget_retry(&mut self, target: &J::Target) {
        self.retried.retain(|short| short != target);
    }

    fn retire_all(&mut self) {
        while !self.admitted.is_empty() {
            self.retire(self.admitted.len() - 1);
        }
    }
}

/// Whether an error gets a job its one retry: GPU memory ran out, or its GPU
/// work did not run, which is transient.
fn retryable(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    error.is::<crate::gpu::OutOfGpuMemory>() || crate::gpu::work_failed(error)
}

#[cfg(test)]
#[path = "scheduler_test.rs"]
mod tests;
