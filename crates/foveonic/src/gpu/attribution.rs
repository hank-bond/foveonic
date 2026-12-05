//! Charges every GPU resource the engine creates to the owner that asked for
//! it, and keeps released bytes counted until the GPU work that used them retires.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard},
};

#[cfg(test)]
#[path = "attribution_test.rs"]
mod tests;

/// Who holds a GPU resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    /// What a node of this kind holds while it runs: its scratch, and its
    /// outputs until it returns them.
    Node(&'static str),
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
            Self::Node(_) => "node",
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
            Self::Node(node) | Self::Output { node, .. } => Some(node),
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
    /// The most this owner held at once since the window opened.
    pub peak_bytes: u64,
    /// What it held when all owners together held the most.
    pub at_peak_bytes: u64,
}

/// GPU memory the engine created, by owner, over one window.
#[derive(Clone, Debug, serde::Serialize)]
pub struct MemoryReport {
    /// Owners that held anything since the window opened, largest peak first.
    pub owners: Vec<OwnerBytes>,
    /// Held by all owners now.
    pub held_bytes: u64,
    /// The most all owners held at once since the window opened.
    pub peak_held_bytes: u64,
    /// Released but still in use by unfinished GPU work.
    pub released_in_flight_bytes: u64,
    /// Held plus released in flight, at its highest since the window opened.
    pub peak_resident_bytes: u64,
    pub device: super::DeviceMemory,
}

impl MemoryReport {
    pub fn owner(&self, owner: Owner) -> Option<&OwnerBytes> {
        self.owners.iter().find(|entry| {
            entry.category == owner.category()
                && entry.node == owner.node()
                && entry.output == owner.output()
        })
    }
}

#[derive(Clone, Default)]
struct Peaks {
    by_owner: HashMap<Owner, u64>,
    held: u64,
    at_held: HashMap<Owner, u64>,
    resident: u64,
}

#[derive(Default)]
struct Books {
    next_id: u64,
    /// Every live charge: its owner and bytes.
    live: HashMap<u64, (Owner, u64)>,
    held: HashMap<Owner, u64>,
    held_total: u64,
    /// Released bytes by the submission after which they are no longer in use.
    in_flight: BTreeMap<u64, u64>,
    in_flight_total: u64,
    /// Open windows by id.
    windows: Vec<(u64, Peaks)>,
    /// Bytes ever created and ever freed.
    #[cfg(test)]
    created: u64,
    #[cfg(test)]
    freed: u64,
}

impl Books {
    fn raised(&mut self, owner: Owner) {
        let held = self.held.get(&owner).copied().unwrap_or(0);
        let resident = self.held_total + self.in_flight_total;
        for (_, peaks) in &mut self.windows {
            let peak = peaks.by_owner.entry(owner).or_default();
            *peak = (*peak).max(held);
            if self.held_total > peaks.held {
                peaks.held = self.held_total;
                peaks.at_held.clone_from(&self.held);
            }
            peaks.resident = peaks.resident.max(resident);
        }
    }

    fn add(&mut self, owner: Owner, bytes: u64) {
        *self.held.entry(owner).or_default() += bytes;
        self.held_total += bytes;
        self.raised(owner);
    }

    fn remove(&mut self, owner: Owner, bytes: u64) {
        let held = self.held.get_mut(&owner).expect("a charged owner");
        *held -= bytes;
        if *held == 0 {
            self.held.remove(&owner);
        }
        self.held_total -= bytes;
    }

    /// Free released bytes whose GPU work has retired.
    fn settle(&mut self, progress: super::ledger::Progress) {
        while let Some((&after, &bytes)) = self.in_flight.first_key_value() {
            if !progress.retired(after) {
                break;
            }
            self.in_flight.pop_first();
            self.in_flight_total -= bytes;
            #[cfg(test)]
            {
                self.freed += bytes;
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

impl Attribution {
    pub(super) fn new(ledger: Arc<super::ledger::Ledger>, device: wgpu::Device) -> Self {
        Self {
            books: Default::default(),
            ledger,
            device,
        }
    }

    /// Held and released-in-flight bytes now.
    pub(super) fn now(&self) -> (u64, u64) {
        let progress = self.ledger.progress();
        let mut books = self.books();
        books.settle(progress);
        (books.held_total, books.in_flight_total)
    }

    // Charges are released while unwinding, so a poisoned lock must not panic again.
    fn books(&self) -> MutexGuard<'_, Books> {
        self.books
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Charge `bytes` just created to `owner`. Charging does not settle
    /// released bytes, so it stays off the ledger's lock. Until the next
    /// release or report, the resident peak may count retired bytes.
    pub(super) fn charge(self: &Arc<Self>, owner: Owner, bytes: u64) -> Charge {
        let mut books = self.books();
        books.next_id += 1;
        let id = books.next_id;
        books.live.insert(id, (owner, bytes));
        books.add(owner, bytes);
        #[cfg(test)]
        {
            books.created += bytes;
        }
        Charge {
            attribution: self.clone(),
            id,
            release_after: None,
        }
    }

    fn release(&self, id: u64, after: Option<super::SubmissionId>) {
        let progress = self.ledger.progress();
        let mut books = self.books();
        let (owner, bytes) = books.live.remove(&id).expect("a live charge");
        books.remove(owner, bytes);
        // Work that used the resource was submitted before its owner let go,
        // so it is no later than the latest submission taken.
        let after = after.map_or(progress.latest, super::SubmissionId::get);
        *books.in_flight.entry(after).or_default() += bytes;
        books.in_flight_total += bytes;
        books.settle(progress);
    }

    fn transfer(&self, id: u64, to: Owner) {
        let mut books = self.books();
        let (owner, bytes) = *books.live.get(&id).expect("a live charge");
        if owner == to {
            return;
        }
        books.live.insert(id, (to, bytes));
        books.remove(owner, bytes);
        books.add(to, bytes);
    }

    fn owner(&self, id: u64) -> Owner {
        self.books().live[&id].0
    }

    pub(super) fn open_window(self: &Arc<Self>) -> MemoryWindow {
        let mut books = self.books();
        books.next_id += 1;
        let id = books.next_id;
        let peaks = Peaks {
            by_owner: books.held.clone(),
            held: books.held_total,
            at_held: books.held.clone(),
            resident: books.held_total + books.in_flight_total,
        };
        books.windows.push((id, peaks));
        MemoryWindow {
            attribution: self.clone(),
            id,
        }
    }

    /// Bytes ever created and freed, and held and in flight now.
    #[cfg(test)]
    pub(super) fn totals(&self) -> Totals {
        let progress = self.ledger.progress();
        let mut books = self.books();
        books.settle(progress);
        Totals {
            created: books.created,
            freed: books.freed,
            held: books.held_total,
            in_flight: books.in_flight_total,
            held_by_owners: books.held.values().sum(),
            held_by_charges: books.live.values().map(|(_, bytes)| bytes).sum(),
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
    pub(crate) held_by_owners: u64,
    pub(crate) held_by_charges: u64,
    /// Resources charged and not yet released.
    pub(crate) charges: usize,
}

/// A resource's bytes on its owner's account. Dropping it releases them,
/// counted in flight until the GPU work that used them retires.
#[derive(Debug)]
pub(crate) struct Charge {
    attribution: Arc<Attribution>,
    id: u64,
    release_after: Option<super::SubmissionId>,
}

impl std::fmt::Debug for Attribution {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Attribution")
    }
}

impl Charge {
    pub(crate) fn owner(&self) -> Owner {
        self.attribution.owner(self.id)
    }

    /// Move the bytes to another owner.
    pub(crate) fn transfer(&self, to: Owner) {
        self.attribution.transfer(self.id, to);
    }

    /// The resource is in use until `id` retires. Upload staging passes the
    /// next submission to be reserved, which flushes the queued copy.
    pub(super) fn release_after(mut self, id: super::SubmissionId) {
        self.release_after = Some(id);
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.attribution.release(self.id, self.release_after);
    }
}

/// Peaks by owner from when the window opened. Windows are independent:
/// each sees every executor on the device.
pub struct MemoryWindow {
    attribution: Arc<Attribution>,
    id: u64,
}

impl MemoryWindow {
    pub fn report(&self) -> MemoryReport {
        let device = super::device_memory::read(&self.attribution.device);
        let progress = self.attribution.ledger.progress();
        let mut books = self.attribution.books();
        books.settle(progress);
        let peaks = &books
            .windows
            .iter()
            .find(|(id, _)| *id == self.id)
            .expect("an open window")
            .1;
        let mut owners: Vec<OwnerBytes> = peaks
            .by_owner
            .iter()
            .map(|(&owner, &peak)| OwnerBytes {
                category: owner.category(),
                node: owner.node(),
                output: owner.output(),
                held_bytes: books.held.get(&owner).copied().unwrap_or(0),
                peak_bytes: peak,
                at_peak_bytes: peaks.at_held.get(&owner).copied().unwrap_or(0),
            })
            .collect();
        owners.sort_by(|a, b| {
            b.peak_bytes
                .cmp(&a.peak_bytes)
                .then_with(|| (a.category, a.node, a.output).cmp(&(b.category, b.node, b.output)))
        });
        MemoryReport {
            owners,
            held_bytes: books.held_total,
            peak_held_bytes: peaks.held,
            released_in_flight_bytes: books.in_flight_total,
            peak_resident_bytes: peaks.resident,
            device,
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
