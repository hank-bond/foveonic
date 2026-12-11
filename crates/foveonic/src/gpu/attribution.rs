//! Charges every GPU resource the engine creates to the owner that asked for
//! it. Bytes an owner lets go stay counted to it until the GPU work that used
//! them retires. Each node run is an owner of its own, so the books also keep
//! the most each node kind took: outputs per planned byte, scratch per
//! pixel of its input.

use crate::platform::sync::{Mutex, MutexGuard};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(test)]
#[path = "attribution_test.rs"]
mod tests;

/// Who holds a GPU resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// What one run of a node of this kind holds: its scratch, and its
    /// outputs until it returns them. Each run is its own owner, so runs of
    /// one kind in other jobs or on other threads do not mix their bytes.
    Node { kind: &'static str, run: u64 },
    /// A node's declared output, by node kind and output name.
    Output {
        node: &'static str,
        output: &'static str,
    },
    /// Storage released by its user and kept for a later request.
    Spare,
    /// Read-only tables kept for later edits.
    UploadCache,
    /// Host-visible copies of uploads until the GPU has copied them.
    UploadStaging,
    /// Host-visible copies of results being read back.
    Readback,
    /// Timestamp queries and their results.
    Profiling,
    /// Textures and parameters for showing an image.
    Display,
    /// Color, white balance and haze picks.
    Picks,
    /// Histogram and waveform counts.
    Scopes,
    /// DNG packing.
    Export,
    /// GPU statistics taken while a recipe is built.
    Preparation,
    /// Noise calibration training.
    Calibration,
    #[cfg(test)]
    Test,
}

impl Owner {
    /// The owner's kind, without the node and output names.
    pub fn category(self) -> &'static str {
        match self {
            Self::Node { .. } => "node",
            Self::Output { .. } => "output",
            Self::Spare => "spare",
            Self::UploadCache => "upload-cache",
            Self::UploadStaging => "upload-staging",
            Self::Readback => "readback",
            Self::Profiling => "profiling",
            Self::Display => "display",
            Self::Picks => "picks",
            Self::Scopes => "scopes",
            Self::Export => "export",
            Self::Preparation => "preparation",
            Self::Calibration => "calibration",
            #[cfg(test)]
            Self::Test => "test",
        }
    }

    pub fn node(self) -> Option<&'static str> {
        match self {
            Self::Node { kind: node, .. } | Self::Output { node, .. } => Some(node),
            _ => None,
        }
    }

    pub fn output(self) -> Option<&'static str> {
        match self {
            Self::Output { output, .. } => Some(output),
            _ => None,
        }
    }
}

/// One owner's bytes in a [`MemoryReport`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OwnerBytes {
    pub category: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<&'static str>,
    /// Held now.
    pub held_bytes: u64,
    /// Let go, but still in use by its unfinished GPU work.
    pub in_flight_bytes: u64,
    /// The most this owner held and had in flight at once since the window
    /// opened. For a node kind, the most one of its runs held.
    pub peak_bytes: u64,
    /// What it held and had in flight when all owners together had the most.
    /// For a node kind, summed over its runs, so it can exceed `peak_bytes`.
    pub at_peak_bytes: u64,
}

/// GPU memory the engine created, by owner, over one window.
#[derive(Clone, Debug, serde::Serialize)]
pub struct MemoryReport {
    /// Owners that had anything since the window opened, largest peak first.
    pub owners: Vec<OwnerBytes>,
    /// Held by all owners now.
    pub held_bytes: u64,
    /// Let go by all owners but still in use by unfinished GPU work.
    pub in_flight_bytes: u64,
    /// The most held and in flight at once since the window opened.
    pub peak_bytes: u64,
    /// Held and in flight when the window opened. The peak less this is
    /// what the window's work added, with any other work running beside it.
    pub opened_bytes: u64,
    pub device: super::DeviceMemory,
    /// Whether CPU and GPU memory count as one total on the device.
    pub pool: super::MemoryPool,
    /// The device's usage less the engine's held and in-flight bytes: what
    /// the engine cannot see, such as the GUI's textures, wgpu's own
    /// resources and driver padding. `None` without a usage figure.
    pub untracked_bytes: Option<i64>,
}

impl MemoryReport {
    /// For a node run's owner this finds its kind's entry; prefer [`Self::node`].
    pub fn owner(&self, owner: Owner) -> Option<&OwnerBytes> {
        self.owners.iter().find(|entry| {
            entry.category == owner.category()
                && entry.node == owner.node()
                && entry.output == owner.output()
        })
    }

    /// Every run of node kind `kind` together.
    pub fn node(&self, kind: &str) -> Option<&OwnerBytes> {
        self.owners
            .iter()
            .find(|entry| entry.category == "node" && entry.node == Some(kind))
    }
}

/// Bytes over a measure of size, such as input pixels, from the run that
/// took the most for its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rate {
    bytes: u64,
    per: u64,
}

impl Rate {
    /// A run that took `bytes` at size `per`. A size of zero counts as one.
    fn new(bytes: u64, per: u64) -> Self {
        Self {
            bytes,
            per: per.max(1),
        }
    }

    /// Whether this takes more for its size than `other`.
    fn exceeds(self, other: Self) -> bool {
        u128::from(self.bytes) * u128::from(other.per)
            > u128::from(other.bytes) * u128::from(self.per)
    }

    /// The bytes at size `per`, rounded up, so a run of the same size gets
    /// exactly what it took.
    pub(crate) fn at(self, per: u64) -> Option<u64> {
        (u128::from(self.bytes) * u128::from(per))
            .div_ceil(u128::from(self.per))
            .try_into()
            .ok()
    }
}

/// The most GPU memory one run of a node kind took, each part the largest
/// seen for its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeMemory {
    /// The storage it returned as outputs, per byte the plan sizes its
    /// outputs. Above one when a reused spare buffer is larger than asked.
    pub(crate) output: Rate,
    /// What it held beyond its outputs at its peak, per pixel of its input.
    pub(crate) scratch: Rate,
}

impl NodeMemory {
    fn raise(&mut self, run: Self) {
        for (learned, seen) in [
            (&mut self.output, run.output),
            (&mut self.scratch, run.scratch),
        ] {
            if seen.exceeds(*learned) {
                *learned = seen;
            }
        }
    }
}

/// What one node run took: the storage it returned as outputs, and what
/// it held beyond them at its peak.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RunBytes {
    pub(crate) output_bytes: u64,
    pub(crate) scratch_bytes: u64,
}

/// One node run's owner. Its peak is kept while the handle lives.
pub(crate) struct Run {
    attribution: Arc<Attribution>,
    kind: &'static str,
    run: u64,
}

impl Run {
    pub(crate) fn owner(&self) -> Owner {
        Owner::Node {
            kind: self.kind,
            run: self.run,
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        self.kind
    }

    /// Learn from this run, which returned `output_bytes` of its own
    /// storage as outputs the plan sizes at `planned_bytes`, from an input of
    /// `pixels`.
    pub(crate) fn learn(&self, planned_bytes: u64, pixels: u64, output_bytes: u64) -> RunBytes {
        let mut books = self.attribution.books();
        let peak = books.runs.get(&self.owner()).copied().unwrap_or(0);
        let bytes = RunBytes {
            output_bytes,
            scratch_bytes: peak.saturating_sub(output_bytes),
        };
        let run = NodeMemory {
            output: Rate::new(output_bytes, planned_bytes),
            scratch: Rate::new(bytes.scratch_bytes, pixels),
        };
        books
            .learned
            .entry(self.kind())
            .and_modify(|learned| learned.raise(run))
            .or_insert(run);
        bytes
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.attribution.books().runs.remove(&self.owner());
    }
}

#[derive(Clone, Default)]
struct Peaks {
    by_owner: HashMap<Owner, u64>,
    total: u64,
    at_total: HashMap<Owner, u64>,
    opened: u64,
}

/// A live charge.
struct Live {
    owner: Owner,
    bytes: u64,
    /// Who the bytes are counted to. Another owner than `owner` while a
    /// hand-over waits for the previous owner's work to retire.
    counted: Owner,
    /// Counts hand-overs, so a stale one does not settle a later one.
    generation: u64,
}

/// What happens when a submission retires.
enum Settle {
    /// Released bytes are freed.
    Free { owner: Owner, bytes: u64 },
    /// A hand-over completes, if the charge has not moved since.
    HandOver { id: u64, generation: u64 },
}

#[derive(Default)]
struct Books {
    next_id: u64,
    live: HashMap<u64, Live>,
    /// Bytes counted to each owner: held and in flight.
    counted: HashMap<Owner, u64>,
    /// The in-flight part of `counted`.
    in_flight: HashMap<Owner, u64>,
    counted_total: u64,
    in_flight_total: u64,
    /// What each submission's retirement settles.
    settles: BTreeMap<u64, Vec<Settle>>,
    /// Upload staging charges whose copy no tracked submission has carried
    /// yet, by the order their copies were queued.
    staged: Vec<(u64, u64)>,
    staged_count: u64,
    /// Open windows by id.
    windows: Vec<(u64, Peaks)>,
    /// The peak of each node run that has not ended.
    runs: HashMap<Owner, u64>,
    /// What each node kind took, from runs that returned their outputs.
    learned: HashMap<&'static str, NodeMemory>,
    /// Bytes ever created and ever freed.
    #[cfg(test)]
    created: u64,
    #[cfg(test)]
    freed: u64,
}

fn add(map: &mut HashMap<Owner, u64>, owner: Owner, bytes: u64) {
    *map.entry(owner).or_default() += bytes;
}

fn subtract(map: &mut HashMap<Owner, u64>, owner: Owner, bytes: u64) {
    let value = map.get_mut(&owner).expect("a counted owner");
    *value -= bytes;
    if *value == 0 {
        map.remove(&owner);
    }
}

impl Books {
    fn raised(&mut self, owner: Owner) {
        let counted = self.counted.get(&owner).copied().unwrap_or(0);
        if let Some(peak) = self.runs.get_mut(&owner) {
            *peak = (*peak).max(counted);
        }
        for (_, peaks) in &mut self.windows {
            let peak = peaks.by_owner.entry(owner).or_default();
            *peak = (*peak).max(counted);
            if self.counted_total > peaks.total {
                peaks.total = self.counted_total;
                peaks.at_total.clone_from(&self.counted);
            }
        }
    }

    fn count(&mut self, owner: Owner, bytes: u64) {
        add(&mut self.counted, owner, bytes);
        self.counted_total += bytes;
        self.raised(owner);
    }

    fn uncount(&mut self, owner: Owner, bytes: u64) {
        subtract(&mut self.counted, owner, bytes);
        self.counted_total -= bytes;
    }

    fn mark_in_flight(&mut self, owner: Owner, bytes: u64) {
        add(&mut self.in_flight, owner, bytes);
        self.in_flight_total += bytes;
    }

    fn unmark_in_flight(&mut self, owner: Owner, bytes: u64) {
        subtract(&mut self.in_flight, owner, bytes);
        self.in_flight_total -= bytes;
    }

    fn release(&mut self, id: u64, after: u64) {
        let live = self.live.remove(&id).expect("a live charge");
        // A pending hand-over already moved the bytes in flight.
        if live.counted == live.owner {
            self.mark_in_flight(live.counted, live.bytes);
        }
        self.settles.entry(after).or_default().push(Settle::Free {
            owner: live.counted,
            bytes: live.bytes,
        });
    }

    /// Move the bytes to `to` now, ending any pending hand-over.
    fn transfer(&mut self, id: u64, to: Owner) {
        let live = self.live.get_mut(&id).expect("a live charge");
        let (from, bytes, handing_over) = (live.counted, live.bytes, live.counted != live.owner);
        if from == to && !handing_over {
            return;
        }
        live.owner = to;
        live.counted = to;
        live.generation += 1;
        if handing_over {
            self.unmark_in_flight(from, bytes);
        }
        self.uncount(from, bytes);
        self.count(to, bytes);
    }

    /// Give the bytes to `to` once the work submitted so far retires. Until
    /// then they stay counted to the current owner as in flight.
    fn hand_over(&mut self, id: u64, to: Owner, after: u64) {
        let live = self.live.get_mut(&id).expect("a live charge");
        if live.owner == to {
            return;
        }
        let (counted, bytes, started) = (live.counted, live.bytes, live.counted == live.owner);
        live.owner = to;
        live.generation += 1;
        let generation = live.generation;
        if counted == to {
            // Handed back before the hand-over settled.
            self.unmark_in_flight(counted, bytes);
            return;
        }
        if started {
            self.mark_in_flight(counted, bytes);
        }
        self.settles
            .entry(after)
            .or_default()
            .push(Settle::HandOver { id, generation });
    }

    /// Settle what retired submissions free or hand over.
    fn settle(&mut self, progress: super::ledger::Progress) {
        while let Some(entry) = self.settles.first_entry() {
            if !progress.retired(*entry.key()) {
                break;
            }
            for settle in entry.remove() {
                match settle {
                    Settle::Free { owner, bytes } => {
                        self.unmark_in_flight(owner, bytes);
                        self.uncount(owner, bytes);
                        #[cfg(test)]
                        {
                            self.freed += bytes;
                        }
                    }
                    Settle::HandOver { id, generation } => {
                        let Some(live) = self.live.get_mut(&id) else {
                            continue;
                        };
                        if live.generation != generation {
                            continue;
                        }
                        let (from, to, bytes) = (live.counted, live.owner, live.bytes);
                        live.counted = to;
                        self.unmark_in_flight(from, bytes);
                        self.uncount(from, bytes);
                        self.count(to, bytes);
                    }
                }
            }
        }
    }
}

/// The device's attribution books, shared by its executors.
pub(crate) struct Attribution {
    books: Mutex<Books>,
    ledger: Arc<super::ledger::Ledger>,
    device: wgpu::Device,
}

impl std::fmt::Debug for Attribution {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Attribution")
    }
}

impl Attribution {
    pub(super) fn new(ledger: Arc<super::ledger::Ledger>, device: wgpu::Device) -> Self {
        Self {
            books: Default::default(),
            ledger,
            device,
        }
    }

    // Charges are released while unwinding, so a poisoned lock must not panic again.
    fn books(&self) -> MutexGuard<'_, Books> {
        self.books
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The books with everything retired settled. The ledger is read before
    /// the books are locked, never while.
    fn settled(&self) -> MutexGuard<'_, Books> {
        let progress = self.ledger.progress();
        let mut books = self.books();
        books.settle(progress);
        books
    }

    /// Held and in-flight bytes now.
    pub(super) fn now(&self) -> (u64, u64) {
        let books = self.settled();
        (
            books.counted_total - books.in_flight_total,
            books.in_flight_total,
        )
    }

    /// Charge `bytes` just created to `owner`. Charging does not settle, so
    /// it stays off the ledger's lock. Until the next release or report, the
    /// counts may include retired bytes.
    pub(super) fn charge(self: &Arc<Self>, owner: Owner, bytes: u64) -> Charge {
        let mut books = self.books();
        books.next_id += 1;
        let id = books.next_id;
        books.live.insert(
            id,
            Live {
                owner,
                bytes,
                counted: owner,
                generation: 0,
            },
        );
        books.count(owner, bytes);
        #[cfg(test)]
        {
            books.created += bytes;
        }
        Charge {
            attribution: self.clone(),
            id,
            staged: false,
        }
    }

    /// A new owner for one run of a node of `kind`.
    pub(super) fn begin_run(self: &Arc<Self>, kind: &'static str) -> Run {
        let mut books = self.books();
        books.next_id += 1;
        let run = Run {
            attribution: self.clone(),
            kind,
            run: books.next_id,
        };
        books.runs.insert(run.owner(), 0);
        run
    }

    /// What node kind `kind` took, once one of its runs has been learned.
    pub(crate) fn learned(&self, kind: &str) -> Option<NodeMemory> {
        self.books().learned.get(kind).copied()
    }

    /// How many staged copies have been queued, for [`Self::carried`].
    pub(super) fn staged_count(&self) -> u64 {
        self.books().staged_count
    }

    /// Submission `id` was put on the queue after the first `staged` copies
    /// were queued, so it carries them: they are in use until it retires.
    pub(super) fn carried(&self, id: super::SubmissionId, staged: u64) {
        let mut books = self.books();
        // In queue order, since each takes its order under this lock.
        let count = books.staged.partition_point(|(order, _)| *order <= staged);
        let carried: Vec<u64> = books
            .staged
            .drain(..count)
            .map(|(_, charge)| charge)
            .collect();
        for charge in carried {
            books.release(charge, id.get());
        }
    }

    pub(super) fn open_window(self: &Arc<Self>, pool: super::MemoryPool) -> MemoryWindow {
        let mut books = self.settled();
        books.next_id += 1;
        let id = books.next_id;
        let peaks = Peaks {
            by_owner: books.counted.clone(),
            total: books.counted_total,
            at_total: books.counted.clone(),
            opened: books.counted_total,
        };
        books.windows.push((id, peaks));
        MemoryWindow {
            attribution: self.clone(),
            id,
            pool,
        }
    }

    /// Bytes ever created and freed, and held and in flight now.
    #[cfg(test)]
    pub(super) fn totals(&self) -> Totals {
        let books = self.settled();
        let pending_free: u64 = books
            .settles
            .values()
            .flatten()
            .map(|settle| match settle {
                Settle::Free { bytes, .. } => *bytes,
                Settle::HandOver { .. } => 0,
            })
            .sum();
        Totals {
            created: books.created,
            freed: books.freed,
            held: books.counted_total - books.in_flight_total,
            in_flight: books.in_flight_total,
            counted_by_owners: books.counted.values().sum(),
            in_flight_by_owners: books.in_flight.values().sum(),
            counted_by_charges: books.live.values().map(|live| live.bytes).sum::<u64>()
                + pending_free,
            in_flight_by_charges: books
                .live
                .values()
                .filter(|live| live.counted != live.owner)
                .map(|live| live.bytes)
                .sum::<u64>()
                + pending_free,
            charges: books.live.len(),
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) created: u64,
    pub(crate) freed: u64,
    pub(crate) held: u64,
    pub(crate) in_flight: u64,
    /// Held and in flight, summed over owners.
    pub(crate) counted_by_owners: u64,
    pub(crate) in_flight_by_owners: u64,
    /// The same two figures from the charges and pending frees themselves.
    pub(crate) counted_by_charges: u64,
    pub(crate) in_flight_by_charges: u64,
    /// Resources charged and not yet released.
    pub(crate) charges: usize,
}

/// A resource's bytes on its owner's account. Dropping it releases them:
/// they stay counted to the owner until the GPU work that used them retires.
#[derive(Debug)]
pub(crate) struct Charge {
    attribution: Arc<Attribution>,
    id: u64,
    /// An upload's staging, released by the submission that carries its copy.
    staged: bool,
}

impl Charge {
    pub(crate) fn owner(&self) -> Owner {
        self.attribution.books().live[&self.id].owner
    }

    /// Move the bytes to another owner now.
    pub(crate) fn transfer(&self, to: Owner) {
        self.attribution.books().transfer(self.id, to);
    }

    /// Give the bytes to another owner once the work submitted so far,
    /// which may still use the resource, retires.
    pub(super) fn hand_over(&self, to: Owner) {
        let latest = self.attribution.ledger.progress().latest;
        self.attribution.books().hand_over(self.id, to, latest);
    }

    /// A charge for an upload's staging. Dropping it means the copy is
    /// queued: the staging stays held until a submission carries the copy,
    /// and wgpu frees it once that submission retires.
    pub(super) fn into_staged(mut self) -> Self {
        self.staged = true;
        self
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        if self.staged {
            let mut books = self.attribution.books();
            books.staged_count += 1;
            let order = books.staged_count;
            books.staged.push((order, self.id));
            return;
        }
        // Work that used the resource was submitted before its owner let go,
        // so it is no later than the latest submission taken.
        let progress = self.attribution.ledger.progress();
        let mut books = self.attribution.books();
        books.release(self.id, progress.latest);
        books.settle(progress);
    }
}

/// Peaks by owner from when the window opened. Windows are independent:
/// each sees every executor on the device.
pub struct MemoryWindow {
    attribution: Arc<Attribution>,
    id: u64,
    pool: super::MemoryPool,
}

impl MemoryWindow {
    pub fn report(&self) -> MemoryReport {
        let device = super::device_memory::read(&self.attribution.device);
        let books = self.attribution.settled();
        let peaks = &books
            .windows
            .iter()
            .find(|(id, _)| *id == self.id)
            .expect("an open window")
            .1;
        // Runs of one node kind report together.
        let mut merged = HashMap::new();
        for (&owner, &peak) in &peaks.by_owner {
            let counted = books.counted.get(&owner).copied().unwrap_or(0);
            let in_flight = books.in_flight.get(&owner).copied().unwrap_or(0);
            let at_peak = peaks.at_total.get(&owner).copied().unwrap_or(0);
            let entry = merged
                .entry((owner.category(), owner.node(), owner.output()))
                .or_insert(OwnerBytes {
                    category: owner.category(),
                    node: owner.node(),
                    output: owner.output(),
                    held_bytes: 0,
                    in_flight_bytes: 0,
                    peak_bytes: 0,
                    at_peak_bytes: 0,
                });
            entry.held_bytes += counted - in_flight;
            entry.in_flight_bytes += in_flight;
            entry.peak_bytes = entry.peak_bytes.max(peak);
            entry.at_peak_bytes += at_peak;
        }
        let mut owners: Vec<OwnerBytes> = merged.into_values().collect();
        owners.sort_by(|a, b| {
            b.peak_bytes
                .cmp(&a.peak_bytes)
                .then_with(|| (a.category, a.node, a.output).cmp(&(b.category, b.node, b.output)))
        });
        let counted = books.counted_total;
        MemoryReport {
            owners,
            held_bytes: counted - books.in_flight_total,
            in_flight_bytes: books.in_flight_total,
            peak_bytes: peaks.total,
            opened_bytes: peaks.opened,
            device,
            pool: self.pool,
            untracked_bytes: device.untracked(counted),
        }
    }
}

impl Drop for MemoryWindow {
    fn drop(&mut self) {
        self.attribution
            .books()
            .windows
            .retain(|(id, _)| *id != self.id);
    }
}
