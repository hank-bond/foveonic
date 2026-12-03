//! Browses X3F paths with workspace keyboard selection and bounded embedded and rendered previews.

use crate::{preview_image::PreparedPreview, shortcuts::BrowserAction};
use eframe::egui;
use foveonic::decode_cache::EntryState;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
};

mod chrome;
pub(crate) mod folders;
mod items;
mod loader;
mod metadata_loader;
mod query;
mod review;
use loader::{Kind, Reply, Request, Worker as Loader};
pub use query::{Field, Sort};

pub struct Selection {
    pub path: PathBuf,
    /// Captured from the navigation event, independently of loading time.
    pub preserve_viewport: bool,
}

// Leave a quiet status column beside the filename, outside photographic content.
const STATUS_RADIUS: f32 = 3.;
const STATUS_INSET: f32 = 10.;
const STATUS_GUTTER: f32 = 20.;
const THUMBNAIL_BYTES_PER_PIXEL: u64 = 8;
const PREVIEW_CACHE_ENTRIES: usize = 8;
// Texture uploads must leave time for input and the selected image every frame.
const REPLIES_PER_FRAME: usize = 4;
// A miss may become ready after background rendering or folder prefetch.
const PREVIEW_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(test)]
const GRID_TILE_HEIGHT: f32 = 176.;
const LIST_ROW_HEIGHT: f32 = 40.;
// Start another column only when every grid cell can reach this width.
const GRID_REFLOW_TILE_WIDTH: f32 = 100.;
const MIN_BROWSER_WIDTH: f32 = 200.;

/// Keep a native 3:2 landscape thumbnail limited by its height at one column.
/// List mode shares this bound so switching organizer modes preserves its width.
pub fn minimum_panel_width(style: &egui::Style) -> f32 {
    MIN_BROWSER_WIDTH + egui::Frame::side_top_panel(style).inner_margin.sum().x
}
fn cache_color(state: EntryState) -> egui::Color32 {
    match state {
        EntryState::Disabled | EntryState::Unavailable => egui::Color32::from_gray(100),
        EntryState::Queued => egui::Color32::from_rgb(158, 136, 75),
        EntryState::Ready => egui::Color32::from_rgb(85, 137, 99),
        EntryState::Uncached => egui::Color32::from_rgb(155, 91, 88),
    }
}

#[derive(Clone)]
pub struct Thumbnail {
    pub texture: crate::display_image::Texture,
    /// Oriented full-size presentation dimensions, independent of the thumbnail's resolution.
    pub native_extent: [u32; 2],
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    Unmarked,
    Pick,
    Hidden,
    Imported,
}
impl Mark {
    pub fn hidden(self) -> bool {
        matches!(self, Self::Hidden | Self::Imported)
    }
}
#[derive(PartialEq)]
struct OrganizerLayoutKey {
    revision: u64,
    width: u32,
    folder_height: u32,
    gap: u32,
    columns: usize,
    list: bool,
    icons: bool,
    captions: bool,
}

struct OrganizerView {
    key: OrganizerLayoutKey,
    files: Vec<PathBuf>,
    layout: folders::Layout,
}

pub struct Browser {
    organizer_revision: u64,
    organizer_view: Option<OrganizerView>,
    metadata_loader: metadata_loader::Loader,
    metadata_generation: u64,
    records: HashMap<PathBuf, query::Entry>,
    list_columns: Option<items::ListColumns>,
    metadata_loaded: HashSet<PathBuf>,
    /// Photos sent to the metadata loader's needed lane in this listing.
    metadata_needed: HashSet<PathBuf>,
    rating_changes: HashMap<PathBuf, foveonic::review::Rating>,
    rating_errors: std::collections::BTreeMap<PathBuf, String>,
    pub sort: Sort,
    applied_sort: Sort,
    filter: query::Filter,
    query_dirty: bool,
    render_state: Option<eframe::egui_wgpu::RenderState>,
    pub files: Vec<PathBuf>,
    file_order: HashMap<PathBuf, usize>,
    review_counts: (usize, usize),
    pub root: Option<PathBuf>,
    pub import_mode: bool,
    pub marks: HashMap<PathBuf, Mark>,
    pub recorded_marks: HashMap<PathBuf, Mark>,
    pub excluded: HashSet<PathBuf>,
    pub hide_reviewed: bool,
    pub show_ratings: bool,
    pub clear_selection: bool,
    actions: Vec<(BrowserAction, egui::Modifiers)>,
    highlighted: HashSet<PathBuf>,
    anchor: Option<PathBuf>,
    /// Where arrow keys move from: the browser's own position, so the app
    /// choosing another photo within the selection does not move it.
    cursor: Option<PathBuf>,
    last_active: Option<PathBuf>,
    review_clicked: bool,
    focus_requested: bool,
    advance_hidden: bool,
    pub decode_states: Arc<HashMap<PathBuf, EntryState>>,
    pub cache_enabled: bool,
    prefetch_dirty: bool,
    selection_generation: u64,
    thumbnail_worker: Loader,
    preview_worker: Loader,
    thumbnail_pass: bool,
    visible: Vec<PathBuf>,
    receiver: mpsc::Receiver<Reply>,
    pending: HashSet<PathBuf>,
    pending_previews: HashSet<PathBuf>,
    preview_demand: HashSet<PathBuf>,
    // Complete one larger-preview lookup per thumbnail. The bounded viewport
    // cache must not make every visible row reload its larger image each second.
    preview_checked: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Option<Thumbnail>>,
    previews: HashMap<PathBuf, Thumbnail>,
    preview_order: VecDeque<PathBuf>,
    versions: HashMap<PathBuf, u64>,
    sequence: u64,
    preview_attempts: HashMap<PathBuf, std::time::Instant>,
    rendered_revisions: HashMap<PathBuf, u64>,
    order: VecDeque<PathBuf>,
    thumbnail_budget_bytes: u64,
    thumbnail_bytes: u64,
    resource_revision: u64,
    reveal_selection: bool,
    scroll_state: Option<ScrollState>,
    scrolled: bool,
}
/// Where the grid was scrolled to in the last frame, and the sizes that
/// offset was measured against.
#[derive(Clone, Copy)]
struct ScrollState {
    offset: egui::Vec2,
    content: egui::Vec2,
    view: egui::Vec2,
}
impl Drop for Browser {
    fn drop(&mut self) {
        // Metadata joins during field destruction. Release queued thumbnail
        // priority first, even when image replies can no longer be drained.
        self.thumbnail_worker.stop();
        self.preview_worker.stop();
    }
}
/// A photo's metadata summary, or why there is none.
#[derive(Clone, Copy, Debug)]
pub enum Summary<'a> {
    /// The read has not finished.
    Pending,
    /// The file cannot be read or its camera is not supported.
    Unreadable,
    Read(&'a foveonic::source::MetadataSummary),
}
impl<'a> Summary<'a> {
    pub fn read(self) -> Option<&'a foveonic::source::MetadataSummary> {
        match self {
            Self::Read(summary) => Some(summary),
            Self::Pending | Self::Unreadable => None,
        }
    }
}

impl Browser {
    #[cfg(test)]
    pub fn new(context: egui::Context) -> Self {
        Self::start(context, None, None)
    }
    pub fn with_cache(
        context: egui::Context,
        cache: Option<Arc<foveonic::decode_cache::Cache>>,
        render_state: eframe::egui_wgpu::RenderState,
    ) -> Self {
        Self::start(context, cache, Some(render_state))
    }
    fn start(
        context: egui::Context,
        cache: Option<Arc<foveonic::decode_cache::Cache>>,
        render_state: Option<eframe::egui_wgpu::RenderState>,
    ) -> Self {
        let (ready, receiver) = mpsc::sync_channel(loader::REPLY_CAPACITY);
        let metadata_loader = metadata_loader::Loader::new(context.clone(), cache.clone());
        let thumbnail_worker = Loader::start(
            Kind::Thumbnail,
            cache.clone(),
            context.clone(),
            ready.clone(),
        );
        let preview_worker = Loader::start(Kind::Preview, cache, context, ready);
        Self {
            organizer_revision: 0,
            organizer_view: None,
            metadata_loader,
            metadata_generation: 0,
            records: HashMap::new(),
            list_columns: None,
            metadata_loaded: HashSet::new(),
            metadata_needed: HashSet::new(),
            rating_changes: HashMap::new(),
            rating_errors: Default::default(),
            sort: Sort::default(),
            applied_sort: Sort::default(),
            filter: query::Filter::default(),
            query_dirty: false,
            render_state,
            files: Vec::new(),
            file_order: HashMap::new(),
            review_counts: (0, 0),
            root: None,
            import_mode: false,
            marks: HashMap::new(),
            recorded_marks: HashMap::new(),
            excluded: HashSet::new(),
            hide_reviewed: true,
            show_ratings: false,
            clear_selection: false,
            actions: Vec::new(),
            highlighted: HashSet::new(),
            anchor: None,
            cursor: None,
            last_active: None,
            review_clicked: false,
            focus_requested: false,
            advance_hidden: false,
            decode_states: Arc::new(HashMap::new()),
            cache_enabled: false,
            prefetch_dirty: true,
            selection_generation: 0,
            thumbnail_worker,
            preview_worker,
            thumbnail_pass: true,
            visible: Vec::new(),
            receiver,
            pending: HashSet::new(),
            pending_previews: HashSet::new(),
            preview_demand: HashSet::new(),
            preview_checked: HashSet::new(),
            cache: HashMap::new(),
            previews: HashMap::new(),
            preview_order: VecDeque::new(),
            versions: HashMap::new(),
            sequence: 0,
            preview_attempts: HashMap::new(),
            rendered_revisions: HashMap::new(),
            order: VecDeque::new(),
            thumbnail_budget_bytes: crate::preferences::DEFAULT_THUMBNAIL_BYTES,
            thumbnail_bytes: 0,
            resource_revision: 0,
            reveal_selection: false,
            scroll_state: None,
            scrolled: false,
        }
    }
    #[cfg(test)]
    pub fn open(&mut self, path: &Path) -> std::io::Result<()> {
        let scan = crate::folder_loader::discover(path)?;
        self.open_discovered(scan.folder, scan.files);
        Ok(())
    }
    pub(crate) fn finish_open(
        &mut self,
        ready: crate::folder_loader::Ready,
    ) -> std::io::Result<(
        Option<PathBuf>,
        crate::preferences::FolderMode,
        Option<PathBuf>,
    )> {
        let (discovery, mode) = ready.result?;
        self.open_discovered(discovery.folder, discovery.files);
        let selected = discovery.selected.or_else(|| self.files.first().cloned());
        Ok((selected, mode, discovery.canonical))
    }
    pub(crate) fn open_discovered(&mut self, dir: PathBuf, files: Vec<PathBuf>) {
        self.thumbnail_worker.replace(Vec::new(), &[]);
        self.preview_worker.replace(Vec::new(), &[]);
        self.thumbnail_pass = true;
        self.visible.clear();
        self.files = files;
        self.metadata_generation = self.metadata_loader.replace(&self.files);
        self.records.clear();
        self.metadata_loaded.clear();
        self.metadata_needed.clear();
        query::sort(&mut self.files, &self.records, self.sort);
        self.reindex_files();
        self.review_counts = (0, 0);
        self.rating_changes.clear();
        self.rating_errors.clear();
        self.query_dirty = true;
        self.invalidate_organizer();
        self.invalidate_prefetch();
        self.root = Some(dir);
        self.marks.clear();
        self.recorded_marks.clear();
        self.excluded.clear();
        self.highlighted.clear();
        self.anchor = None;
        self.cursor = None;
        self.last_active = None;
        self.clear_selection = false;
        self.decode_states = Arc::new(HashMap::new());
        self.resource_revision = self.resource_revision.wrapping_add(1);
        self.cache.clear();
        self.thumbnail_bytes = 0;
        self.previews.clear();
        self.preview_order.clear();
        self.versions.clear();
        self.pending.clear();
        self.pending_previews.clear();
        self.preview_demand.clear();
        self.preview_checked.clear();
        self.preview_attempts.clear();
        self.scroll_state = None;
        self.scrolled = false;
        self.rendered_revisions.clear();
        self.order.clear();
    }
    pub(crate) fn reindex_files(&mut self) {
        self.file_order = self
            .files
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, path)| (path, index))
            .collect();
    }
    /// The photo arrow keys move from: the browser's cursor, else the app's selected photo.
    pub fn arrow_origin<'a>(&'a self, selected: Option<&'a Path>) -> Option<&'a Path> {
        self.cursor.as_deref().or(selected)
    }
    pub fn set_actions(&mut self, actions: Vec<(BrowserAction, egui::Modifiers)>) {
        self.actions = actions;
    }
    pub fn invalidate_previews(&mut self) {
        for path in &self.files {
            self.thumbnail_worker.cancel(path);
            self.preview_worker.cancel(path);
        }
        self.sequence += 1;
        self.versions.clear();
        self.pending.clear();
        self.pending_previews.clear();
        self.preview_demand.clear();
        self.preview_checked.clear();
        self.preview_attempts.clear();
        self.resource_revision = self.resource_revision.wrapping_add(1);
        self.cache.clear();
        self.thumbnail_bytes = 0;
        self.previews.clear();
        self.preview_order.clear();
        self.rendered_revisions.clear();
        self.order.clear();
        self.thumbnail_pass = true;
    }
    fn invalidate_organizer(&mut self) {
        self.organizer_revision = self.organizer_revision.wrapping_add(1);
        self.organizer_view = None;
    }
    pub fn invalidate_prefetch(&mut self) {
        self.prefetch_dirty = true;
        self.selection_generation = self.selection_generation.wrapping_add(1);
    }
    /// Highlight exactly these photos, as scenarios do instead of clicking.
    pub(crate) fn highlight_paths(&mut self, paths: &[PathBuf]) {
        self.highlighted = paths.iter().cloned().collect();
        self.selection_generation = self.selection_generation.wrapping_add(1);
    }
    /// Ordered viewport paths need rebuilding only after a browser input changes.
    pub fn selection_generation(&self) -> u64 {
        self.selection_generation
    }
    /// Publish order changes once. Selection changes also invalidate this snapshot.
    /// A photo concealed by a history update may remain active in the viewport.
    pub fn take_prefetch_order(&mut self, selected: Option<&Path>) -> Option<Vec<PathBuf>> {
        std::mem::take(&mut self.prefetch_dirty).then(|| {
            self.files
                .iter()
                .filter(|path| !self.excluded.contains(*path) || selected == Some(path.as_path()))
                .cloned()
                .collect()
        })
    }
    pub fn receive(&mut self, ctx: &egui::Context) {
        self.receive_metadata(ctx);
        for _ in 0..REPLIES_PER_FRAME {
            let Ok(Reply {
                path,
                version,
                kind,
                image,
                memory: _memory,
            }) = self.receiver.try_recv()
            else {
                return;
            };
            if self.versions.get(&path) != Some(&version) || !self.files.contains(&path) {
                continue;
            }
            match kind {
                Kind::Thumbnail => {
                    self.pending.remove(&path);
                }
                Kind::Preview => {
                    self.pending_previews.remove(&path);
                    self.preview_checked.insert(path.clone());
                }
            }
            if let Ok(Some(image)) = image {
                self.insert(ctx, path, image);
            } else if kind == Kind::Thumbnail {
                // A missing larger preview says nothing about a small thumbnail
                // that may have been evicted while this reply was in flight.
                self.cache.entry(path).or_insert(None);
            }
        }
        ctx.request_repaint();
    }
    fn upload(
        &self,
        _ctx: &egui::Context,
        pixels: crate::display_image::Pixels,
    ) -> Result<crate::display_image::Texture, String> {
        if let Some(rs) = &self.render_state {
            return pixels.upload(rs);
        }
        #[cfg(test)]
        {
            pixels.validate(foveonic::decode_cache::PREVIEW_MAX_SIDE)?;
            Ok(pixels.headless(_ctx))
        }
        #[cfg(not(test))]
        {
            unreachable!("browser requires the shared display device")
        }
    }
    fn insert(&mut self, ctx: &egui::Context, path: PathBuf, image: PreparedPreview) {
        self.resource_revision = self.resource_revision.wrapping_add(1);
        let native_extent = image.thumbnail.native_extent;
        let entry = self.records.entry(path.clone()).or_default();
        if entry.extent != Some(native_extent) {
            entry.extent = Some(native_extent);
            self.query_dirty = true;
        }
        let texture = match self.upload(ctx, image.thumbnail.image) {
            Ok(texture) => texture,
            Err(error) => {
                self.cache.entry(path.clone()).or_insert(None);
                Self::upload_failed(ctx, &path, error);
                return;
            }
        };
        let thumbnail = Thumbnail {
            texture,
            native_extent,
        };
        self.thumbnail_bytes += Self::thumbnail_bytes(&thumbnail);
        if let Some(Some(previous)) = self.cache.insert(path.clone(), Some(thumbnail)) {
            self.thumbnail_bytes -= Self::thumbnail_bytes(&previous);
        }
        self.order.retain(|p| p != &path);
        self.order.push_back(path.clone());
        if let Some(preview) = image.preview {
            let texture = match self.upload(ctx, preview) {
                Ok(texture) => texture,
                Err(error) => {
                    Self::upload_failed(ctx, &path, error);
                    return;
                }
            };
            self.previews.insert(
                path.clone(),
                Thumbnail {
                    texture,
                    native_extent,
                },
            );
            self.preview_order.retain(|p| p != &path);
            self.preview_order.push_back(path);
            while self.preview_order.len() > PREVIEW_CACHE_ENTRIES {
                if let Some(old) = self.preview_order.pop_front() {
                    self.previews.remove(&old);
                }
            }
        }
    }
    fn upload_failed(ctx: &egui::Context, path: &Path, error: String) {
        crate::activity::communicate(
            ctx,
            crate::activity::Event::Error(format!(
                "Cannot display preview for {}: {error}",
                path.display()
            )),
        );
    }
    /// Whether a rendered image at `revision` is newer than what the browser
    /// shows for a listed photo. A reloaded folder forgets what it showed.
    pub(crate) fn needs_rendered(&self, path: &Path, revision: u64) -> bool {
        self.files.iter().any(|file| file.as_path() == path)
            && self
                .rendered_revisions
                .get(path)
                .is_none_or(|old| *old < revision)
    }
    fn claim_rendered(&mut self, path: &Path, revision: u64) -> bool {
        if self.files.iter().any(|file| file.as_path() == path)
            && self
                .rendered_revisions
                .get(path)
                .is_none_or(|old| *old <= revision)
        {
            self.rendered_revisions.insert(path.to_owned(), revision);
            self.sequence += 1;
            self.versions.insert(path.to_owned(), self.sequence);
            self.pending.remove(path);
            self.pending_previews.remove(path);
            self.preview_checked.insert(path.to_owned());
            self.thumbnail_worker.cancel(path);
            self.preview_worker.cancel(path);
            true
        } else {
            false
        }
    }
    pub(crate) fn rendered(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        revision: u64,
        image: PreparedPreview,
    ) {
        if self.claim_rendered(&path, revision) {
            self.insert(ctx, path, image);
        }
    }
    pub(crate) fn rendered_texture(
        &mut self,
        path: PathBuf,
        revision: u64,
        thumbnail: Thumbnail,
        preview: Thumbnail,
    ) {
        if !self.claim_rendered(&path, revision) {
            return;
        }
        self.resource_revision = self.resource_revision.wrapping_add(1);
        self.thumbnail_bytes += Self::thumbnail_bytes(&thumbnail);
        if let Some(Some(previous)) = self.cache.insert(path.clone(), Some(thumbnail.clone())) {
            self.thumbnail_bytes -= Self::thumbnail_bytes(&previous);
        }
        self.order.retain(|p| p != &path);
        self.order.push_back(path.clone());
        self.previews.insert(path.clone(), preview);
        self.preview_order.retain(|p| p != &path);
        self.preview_order.push_back(path);
        while self.preview_order.len() > PREVIEW_CACHE_ENTRIES {
            if let Some(old) = self.preview_order.pop_front() {
                self.previews.remove(&old);
            }
        }
    }
    pub fn rendered_revision(&self, path: &Path) -> Option<u64> {
        self.rendered_revisions.get(path).copied()
    }
    pub fn preview(&mut self, path: &Path) -> Option<Thumbnail> {
        self.preview_demand.insert(path.to_owned());
        if let Some(preview) = self.previews.get(path) {
            return Some(preview.clone());
        }
        if self.cache.contains_key(path)
            && self
                .preview_attempts
                .get(path)
                .is_none_or(|t| t.elapsed() >= PREVIEW_RETRY_INTERVAL)
        {
            self.preview_attempts
                .insert(path.to_owned(), std::time::Instant::now());
            self.request(path, Kind::Preview);
        }
        self.thumbnail(path)
    }
    fn request(&mut self, path: &Path, kind: Kind) {
        let pending = match kind {
            Kind::Thumbnail => &mut self.pending,
            Kind::Preview => &mut self.pending_previews,
        };
        if !pending.insert(path.to_owned()) {
            return;
        }
        let version = if kind == Kind::Thumbnail {
            self.pending_previews.remove(path);
            self.preview_checked.remove(path);
            self.preview_worker.cancel(path);
            self.sequence += 1;
            self.versions.insert(path.to_owned(), self.sequence);
            self.sequence
        } else if let Some(version) = self.versions.get(path) {
            *version
        } else {
            pending.remove(path);
            return;
        };
        let request = Request {
            path: path.to_owned(),
            version,
        };
        match kind {
            Kind::Thumbnail => self.thumbnail_worker.request(request),
            Kind::Preview => self.preview_worker.request(request),
        }
    }
    /// Retire preview work only after every browser and viewport consumer has drawn.
    pub fn finish_previews(&mut self) {
        let wanted: Vec<_> = self.preview_demand.drain().collect();
        self.preview_worker.retain(&wanted);
        self.pending_previews.retain(|p| wanted.contains(p));
        self.trim_thumbnails(&wanted);
    }
    pub fn resource_revision(&self) -> u64 {
        self.resource_revision
            .wrapping_add(self.thumbnail_worker.resource_revision())
            .wrapping_add(self.preview_worker.resource_revision())
    }
    pub fn memory_resources(&self, inventory: &mut crate::memory::Inventory) {
        for thumbnail in self
            .cache
            .values()
            .filter_map(Option::as_ref)
            .chain(self.previews.values())
        {
            thumbnail.texture.memory_resources(inventory);
        }
        self.thumbnail_worker.memory_resources(inventory);
        self.preview_worker.memory_resources(inventory);
    }
    pub fn set_thumbnail_budget(&mut self, bytes: u64) {
        self.thumbnail_budget_bytes = bytes;
    }
    pub fn thumbnail_budget(&self) -> u64 {
        self.thumbnail_budget_bytes
    }
    fn thumbnail_bytes(thumbnail: &Thumbnail) -> u64 {
        let [width, height] = thumbnail.texture.size();
        width as u64 * height as u64 * THUMBNAIL_BYTES_PER_PIXEL
    }
    fn trim_thumbnails(&mut self, wanted: &[PathBuf]) {
        while self.thumbnail_bytes > self.thumbnail_budget_bytes {
            let Some(index) = self
                .order
                .iter()
                .position(|p| !self.visible.contains(p) && !wanted.contains(p))
            else {
                break;
            };
            if let Some(old) = self.order.remove(index) {
                if let Some(Some(thumbnail)) = self.cache.remove(&old) {
                    self.thumbnail_bytes -= Self::thumbnail_bytes(&thumbnail);
                    self.resource_revision = self.resource_revision.wrapping_add(1);
                }
            }
        }
    }
    fn schedule_thumbnails(&mut self, visible: Vec<PathBuf>) {
        self.visible = visible;
        self.metadata_loader.visible(&self.visible);
        if std::mem::take(&mut self.thumbnail_pass) {
            let requests = self
                .files
                .iter()
                .filter(|p| !self.cache.contains_key(*p))
                .map(|path| {
                    let version = if self.pending.contains(path) {
                        self.versions[path]
                    } else {
                        self.sequence += 1;
                        self.versions.insert(path.clone(), self.sequence);
                        self.pending.insert(path.clone());
                        self.sequence
                    };
                    Request {
                        path: path.clone(),
                        version,
                    }
                })
                .collect();
            self.thumbnail_worker.replace(requests, &self.visible);
        } else {
            self.thumbnail_worker.visible(&self.visible);
        }
        for path in self.visible.clone() {
            if self.cache.get(&path).is_some_and(Option::is_some)
                && !self.preview_checked.contains(&path)
            {
                self.preview(&path);
            }
        }
    }
    pub fn reveal_selection(&mut self) {
        self.reveal_selection = true;
    }
    pub fn take_scrolled(&mut self) -> bool {
        std::mem::take(&mut self.scrolled)
    }
    pub fn thumbnails_ready(&self) -> bool {
        self.pending.is_empty() && self.cache.values().all(Option::is_some)
    }
    /// How far reading the photo's metadata summary has got. Every listed
    /// photo's is read in the background; `need_summaries` reads some at once.
    pub fn summary(&self, path: &Path) -> Summary<'_> {
        if !self.metadata_loaded.contains(path) {
            return Summary::Pending;
        }
        match self
            .records
            .get(path)
            .and_then(|entry| entry.summary.as_ref())
        {
            Some(summary) => Summary::Read(summary),
            None => Summary::Unreadable,
        }
    }
    /// The photo's camera family, once its summary is read.
    pub fn family(&self, path: &Path) -> Option<foveonic::source::ProcessingFamily> {
        self.summary(path).read().map(|summary| summary.family)
    }

    /// Read these photos' metadata summaries now, without yielding to rendering.
    pub fn need_summaries(&mut self, paths: &[PathBuf]) {
        let missing: Vec<_> = paths
            .iter()
            .filter(|path| {
                !self.metadata_loaded.contains(*path) && !self.metadata_needed.contains(*path)
            })
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.metadata_needed.extend(missing.iter().cloned());
            self.metadata_loader.need(&missing);
        }
    }

    pub fn thumbnail(&mut self, path: &Path) -> Option<Thumbnail> {
        if let Some(texture) = self.cache.get(path) {
            let texture = texture.clone();
            if texture.is_some() && self.order.back().is_none_or(|p| p != path) {
                self.order.retain(|p| p != path);
                self.order.push_back(path.to_owned());
            }
            return texture;
        }
        self.request(path, Kind::Thumbnail);
        None
    }
    pub fn mark(&self, path: &Path) -> Mark {
        self.marks
            .get(path)
            .or_else(|| self.recorded_marks.get(path))
            .copied()
            .unwrap_or_default()
    }
    fn cache_state(&self, path: &Path) -> EntryState {
        if !self.cache_enabled {
            EntryState::Disabled
        } else {
            self.decode_states
                .get(path)
                .copied()
                .unwrap_or(EntryState::Queued)
        }
    }
    fn file_help(&self, path: &Path) -> String {
        let mut lines = vec![path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()];
        if let Some(summary) = self
            .records
            .get(path)
            .and_then(|entry| entry.summary.as_ref())
        {
            lines.extend(crate::metadata::capture_values(&summary.capture));
        }
        lines.join("\n")
    }
    fn cache_badge(&self, ui: &egui::Ui, path: &Path, center: egui::Pos2) {
        let color = cache_color(self.cache_state(path));
        ui.painter().circle_filled(center, STATUS_RADIUS, color);
    }
    fn photo_click(
        &mut self,
        ui: &egui::Ui,
        path: &Path,
        files: &[PathBuf],
        response: &egui::Response,
    ) -> bool {
        if !response.clicked() || self.review_clicked {
            return false;
        }
        self.highlight(path, files, ui.input(|i| i.modifiers));
        self.highlighted.contains(path)
    }
    pub fn rotate_cached(&mut self, path: &Path, clockwise: bool) {
        self.resource_revision = self.resource_revision.wrapping_add(1);
        for thumbnail in self
            .cache
            .get_mut(path)
            .and_then(Option::as_mut)
            .into_iter()
            .chain(self.previews.get_mut(path))
        {
            if let Some(texture) = thumbnail.texture.quarter_turn(clockwise) {
                thumbnail.texture = texture;
                thumbnail.native_extent.swap(0, 1);
            }
        }
        self.sequence += 1;
        self.versions.insert(path.to_owned(), self.sequence);
        self.pending.remove(path);
        self.pending_previews.remove(path);
        self.thumbnail_worker.cancel(path);
        self.preview_worker.cancel(path);
        self.preview_checked.insert(path.to_owned());
        if let Some(extent) = self
            .records
            .get_mut(path)
            .and_then(|record| record.extent.as_mut())
        {
            extent.swap(0, 1);
        }
        self.invalidate_organizer();
    }
    pub fn organizer(
        &mut self,
        ui: &mut egui::Ui,
        selected: Option<&Path>,
        mode: crate::preferences::Organizer,
    ) -> Option<Selection> {
        let _scope =
            foveonic::diagnostics::scope(foveonic::diagnostics::Category::Ui, "ui.browser");
        self.apply_query();
        self.review_clicked = false;
        self.clear_selection = false;
        let focus_requested = std::mem::take(&mut self.focus_requested);
        if self.last_active.as_deref() != selected {
            if let Some(path) = selected.filter(|path| !self.excluded.contains(*path)) {
                // A photo outside the selection replaces it and moves the cursor;
                // one within it leaves the cursor where the user put it.
                if !self.highlighted.contains(path) {
                    self.highlighted.clear();
                    self.highlighted.insert(path.to_owned());
                    self.selection_generation = self.selection_generation.wrapping_add(1);
                    self.restart_range(path);
                }
            }
            self.last_active = selected.map(Path::to_owned);
        }
        // Rows come and go as the list scrolls. A stable organizer-level focus
        // target keeps keyboard selection working when the focused row disappears.
        let focus = ui.interact(
            ui.available_rect_before_wrap(),
            ui.make_persistent_id("organizer focus"),
            egui::Sense::focusable_noninteractive(),
        );
        if focus_requested && ui.is_enabled() {
            focus.request_focus();
            ui.ctx().request_repaint();
        } else if focus.clicked_elsewhere() || !ui.is_enabled() {
            focus.surrender_focus();
        } else if ui.input(|input| input.pointer.primary_pressed())
            && ui.rect_contains_pointer(focus.rect)
            && !focus.has_focus()
        {
            // Keep one focus target while virtualized image rows come and go.
            focus.request_focus();
        }
        let mut chosen = None;
        let panel_width = ui.available_width();
        let icons = mode == crate::preferences::Organizer::Icons;
        let list = mode == crate::preferences::Organizer::List;
        let columns = if icons { icon_columns(panel_width) } else { 1 };
        let list_columns = list.then(|| self.list_columns(ui));
        let width = if let Some(columns) = &list_columns {
            panel_width.max(columns.width())
        } else {
            panel_width
        };
        let header_height = if list { items::LIST_HEADER } else { 0. };
        let tile_width = width / columns as f32;
        let tile_height = items::dense_height(tile_width);
        let folder_height =
            ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let gap = if icons {
            0.
        } else {
            ui.spacing().item_spacing.y
        };
        let key = OrganizerLayoutKey {
            revision: self.organizer_revision,
            width: width.to_bits(),
            folder_height: folder_height.to_bits(),
            gap: gap.to_bits(),
            columns,
            list,
            icons,
            captions: self.import_mode || self.show_ratings,
        };
        let view = self
            .organizer_view
            .take()
            .filter(|view| view.key == key)
            .unwrap_or_else(|| {
                let files: Vec<_> = self
                    .files
                    .iter()
                    .filter(|path| !self.excluded.contains(*path))
                    .cloned()
                    .collect();
                let layout = folders::Layout::new(
                    &files,
                    self.root.as_deref(),
                    columns,
                    |range| {
                        if icons {
                            tile_height
                        } else if list {
                            LIST_ROW_HEIGHT
                        } else {
                            self.large_height(&files[range.start], width)
                        }
                    },
                    folder_height,
                    gap,
                );
                OrganizerView { key, files, layout }
            });
        let files = &view.files;
        let layout = &view.layout;
        let mut active = self
            .arrow_origin(selected)
            .and_then(|path| files.iter().position(|p| p == path));
        let actions = std::mem::take(&mut self.actions);
        if !actions.is_empty() {
            ui.ctx().request_repaint();
        }
        if ui.is_enabled() {
            for (action, modifiers) in actions {
                match action {
                    BrowserAction::SelectAll => {
                        self.highlighted = files.iter().cloned().collect();
                        self.selection_generation = self.selection_generation.wrapping_add(1);
                    }
                    BrowserAction::TogglePick | BrowserAction::Hide => {
                        if self.import_mode {
                            if self.highlighted.is_empty() {
                                if let Some(path) =
                                    selected.filter(|path| files.iter().any(|file| file == *path))
                                {
                                    self.highlighted.insert(path.to_owned());
                                    self.selection_generation =
                                        self.selection_generation.wrapping_add(1);
                                    self.restart_range(path);
                                }
                            }
                            if matches!(action, BrowserAction::TogglePick) {
                                self.toggle_highlighted(files);
                            } else {
                                self.hide_highlighted(files);
                            }
                        }
                    }
                    BrowserAction::Arrow(key) => {
                        let next = layout.arrow(active, key);
                        if next != active {
                            active = next;
                            chosen = next.map(|index| Selection {
                                path: files[index].clone(),
                                preserve_viewport: modifiers.alt,
                            });
                            if let Some(selection) = &chosen {
                                self.highlight(&selection.path, files, modifiers);
                            }
                        }
                    }
                    BrowserAction::Rate(stars) => {
                        let targets = self.processing_selection(selected);
                        self.rate(
                            &targets,
                            foveonic::review::Rating::try_from(stars).expect("registered rating"),
                        );
                    }
                }
            }
        }
        let scroll = if list {
            egui::ScrollArea::both()
        } else {
            egui::ScrollArea::vertical()
        }
        .id_salt("organizer items")
        .animated(false);
        let reveal_selection = std::mem::take(&mut self.reveal_selection);
        let reveal = active.filter(|_| chosen.is_some() || reveal_selection);
        let highlighted = self.highlighted.clone();
        let output = scroll.show_viewport(ui, |ui, viewport| {
            ui.set_height(layout.height + header_height);
            ui.set_width(width);
            let origin = ui.max_rect().min;
            if list {
                self.list_header(
                    ui,
                    egui::Rect::from_min_size(origin, egui::vec2(width, header_height)),
                    list_columns.as_ref().unwrap(),
                );
            }
            let origin = origin + egui::vec2(0., header_height);
            if let Some(index) = reveal {
                let row = layout.photo_row(index);
                let top = if index == 0 { -header_height } else { row.top };
                ui.scroll_to_rect(
                    egui::Rect::from_min_max(
                        origin + egui::vec2(viewport.left(), top),
                        origin + egui::vec2(viewport.right(), row.top + row.height),
                    ),
                    None,
                );
            }
            if files.is_empty() {
                ui.weak("No matching images");
            }
            let visible = layout
                .visible(
                    viewport.top() - header_height,
                    viewport.bottom() - header_height,
                )
                .iter()
                .filter_map(|row| {
                    if let folders::Content::Photos(range) = &row.content {
                        Some(range.clone())
                    } else {
                        None
                    }
                })
                .flat_map(|range| files[range].iter().cloned())
                .collect();
            self.schedule_thumbnails(visible);
            for row in layout.visible(
                viewport.top() - header_height,
                viewport.bottom() - header_height,
            ) {
                let rect = egui::Rect::from_min_size(
                    origin + egui::vec2(0., row.top),
                    egui::vec2(width, row.height),
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(match &row.content {
                            folders::Content::Folder(path) => ("folder", path),
                            folders::Content::Photos(range) => ("photos", &files[range.start]),
                        })
                        .max_rect(rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                    |ui| {
                        let folders::Content::Photos(range) = &row.content else {
                            if let folders::Content::Folder(directory) = &row.content {
                                // The first group shares the browser header's divider.
                                folders::heading(
                                    ui,
                                    rect,
                                    directory,
                                    self.root.as_deref(),
                                    row.top > 0.,
                                );
                            }
                            return;
                        };
                        if list {
                            let path = &files[range.start];
                            let response = self.list_item(
                                ui,
                                path,
                                highlighted.contains(path),
                                selected == Some(path.as_path()),
                                egui::vec2(width, row.height),
                                list_columns.as_ref().unwrap(),
                            );
                            if self.photo_click(ui, path, files, &response) {
                                chosen = Some(Selection {
                                    path: path.clone(),
                                    preserve_viewport: false,
                                });
                            }
                        } else {
                            ui.horizontal(|ui| {
                                if icons {
                                    ui.spacing_mut().item_spacing.x = 0.;
                                }
                                for path in &files[range.clone()] {
                                    let response = self.tile(
                                        ui,
                                        path,
                                        highlighted.contains(path),
                                        selected == Some(path.as_path()),
                                        egui::vec2(tile_width, row.height),
                                        icons,
                                    );
                                    if self.photo_click(ui, path, files, &response) {
                                        chosen = Some(Selection {
                                            path: path.clone(),
                                            preserve_viewport: false,
                                        });
                                    }
                                }
                            });
                        }
                    },
                );
            }
        });
        let current_scroll = ScrollState {
            offset: output.state.unclamped_offset(),
            content: output.content_size,
            view: output.inner_rect.size(),
        };
        if !reveal_selection
            && reveal.is_none()
            && self.scroll_state.is_some_and(|previous| {
                previous.content == current_scroll.content
                    && previous.view == current_scroll.view
                    && previous.offset != current_scroll.offset
            })
        {
            self.scrolled = true;
        }
        self.scroll_state = Some(current_scroll);
        // Background history updates may conceal a row, but must not move the
        // viewed photo or trigger another render as each import completes.
        let advance_hidden = std::mem::take(&mut self.advance_hidden);
        if let Some(path) = chosen
            .as_ref()
            .map(|selection| selection.path.as_path())
            .or(selected)
            .filter(|path| advance_hidden && self.excluded.contains(*path))
        {
            chosen = self.next_visible(path).map(|path| Selection {
                path,
                preserve_viewport: false,
            });
            self.highlighted.clear();
            self.selection_generation = self.selection_generation.wrapping_add(1);
            if let Some(next) = &chosen {
                self.highlighted.insert(next.path.clone());
                self.restart_range(&next.path);
            }
            self.clear_selection = chosen.is_none();
            ui.ctx().request_repaint();
        }
        if (chosen.is_some() || self.review_clicked) && !focus.has_focus() {
            focus.request_focus();
            ui.ctx().request_repaint();
        }
        if self.review_clicked {
            ui.ctx().request_repaint();
        }
        if self.organizer_revision == view.key.revision {
            self.organizer_view = Some(view);
        }
        chosen.filter(|selection| Some(selection.path.as_path()) != selected)
    }
}
fn icon_columns(width: f32) -> usize {
    (width / GRID_REFLOW_TILE_WIDTH).floor().max(1.) as usize
}
#[cfg(test)]
#[path = "interaction_test.rs"]
mod interaction_tests;

#[cfg(test)]
mod tests {
    use crate::DiscardTextures as _;
    #[test]
    fn file_tooltips_show_only_filename_and_available_capture_values() {
        let mut browser = super::Browser::new(eframe::egui::Context::default());
        let path = std::path::Path::new("/card/DCIM/photo.X3F");
        assert_eq!(browser.file_help(path), "photo.X3F");
        browser.import_mode = true;
        browser.records.insert(
            path.into(),
            super::query::Entry::new(
                Some(
                    foveonic::source::MetadataSummary::new(
                        [
                            ("SHUTTER", "0.00625"),
                            ("APERTURE", "5.6"),
                            ("FLENGTH", "19"),
                            ("ISO", "100"),
                            ("EXPCOMP", "0"),
                            ("CAMMODEL", "SIGMA DP2 Merrill"),
                        ]
                        .into_iter()
                        .map(|(key, value)| (key.into(), value.into()))
                        .collect(),
                        Default::default(),
                    )
                    .unwrap(),
                ),
                None,
                Default::default(),
            ),
        );
        assert_eq!(
            browser.file_help(path),
            "photo.X3F\n1/160\nf/5.6\n19 mm\nISO 100\n+0.0 EV"
        );
    }
    fn prepared(color: [u8; 3], extent: [u32; 2]) -> super::PreparedPreview {
        super::PreparedPreview::new(
            foveonic::preview::Preview {
                color_space: foveonic::color_space::TiffColorSpace::Srgb,
                rgb: color
                    .map(|v| u16::from(v) * 257)
                    .repeat((extent[0] * extent[1]) as usize),
                extent,
                rotation: 0,
                native_extent: [6000, 3000],
            },
            true,
        )
        .unwrap()
    }
    #[test]
    fn thumbnail_budget_counts_pixels_and_evicts_least_recently_used() {
        use std::path::PathBuf;
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let paths = ["a", "b", "c", "d"].map(PathBuf::from);
        browser.set_thumbnail_budget(64 * 1024);
        for (i, path) in paths.iter().enumerate() {
            let extent = if i == 0 { [64, 64] } else { [64, 32] };
            let mut image = prepared([128; 3], extent);
            image.preview = None;
            browser.insert(&context, path.clone(), image);
            if i == 2 {
                browser.finish_previews();
                assert_eq!(browser.cache.len(), 3);
                browser.thumbnail(&paths[0]).unwrap();
            }
        }
        browser.finish_previews();
        assert!(!browser.cache.contains_key(&paths[1]));
        assert!(browser.cache.contains_key(&paths[0]));
        assert_eq!(browser.cache.len(), 3);

        // Replacing a large texture releases its full previous charge.
        browser.insert(&context, paths[0].clone(), prepared([128; 3], [32, 32]));
        browser.set_thumbnail_budget(40 * 1024);
        browser.finish_previews();
        assert_eq!(browser.cache.len(), 3);
        browser.set_thumbnail_budget(8 * 1024);
        browser.finish_previews();
        assert_eq!(browser.cache.len(), 1);
        assert!(browser.cache.contains_key(&paths[0]));
        assert_eq!(browser.thumbnail_bytes, 8 * 1024);
        browser.invalidate_previews();
        assert_eq!(browser.thumbnail_bytes, 0);
        browser.insert(&context, paths[0].clone(), prepared([128; 3], [32, 32]));
        browser.finish_previews();
        assert_eq!(browser.thumbnail_bytes, 8 * 1024);
    }
    #[test]
    fn thumbnail_budget_pins_sidebar_and_viewport_until_both_finish() {
        use std::path::PathBuf;
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let paths = ["sidebar", "comparison", "offscreen"].map(PathBuf::from);
        browser.set_thumbnail_budget(8 * 1024);
        for path in &paths {
            browser.insert(&context, path.clone(), prepared([128; 3], [32, 32]));
        }
        browser.visible = vec![paths[0].clone()];
        browser.preview(&paths[1]).unwrap();
        browser.finish_previews();
        assert_eq!(browser.cache.len(), 2);
        assert!(!browser.cache.contains_key(&paths[2]));
        // Once the comparison leaves the viewport its texture can be evicted.
        browser.finish_previews();
        assert_eq!(browser.cache.len(), 1);
        assert!(browser.cache.contains_key(&paths[0]));
    }
    #[test]
    fn rendered_images_are_needed_once_per_listing_whatever_the_caches_evict() {
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let path = std::path::PathBuf::from("photo.x3f");
        assert!(!browser.needs_rendered(&path, 4), "an unlisted photo");
        browser.files.push(path.clone());
        assert!(browser.needs_rendered(&path, 4));
        browser.rendered(&context, path.clone(), 4, prepared([128; 3], [1024, 512]));
        assert!(!browser.needs_rendered(&path, 4));
        assert!(browser.needs_rendered(&path, 5));

        browser.set_thumbnail_budget(0);
        browser.finish_previews();
        assert!(
            !browser.needs_rendered(&path, 4),
            "an evicted thumbnail is not rebuilt from the same image"
        );

        browser.invalidate_previews();
        assert!(
            browser.needs_rendered(&path, 4),
            "a reloaded listing shows it again"
        );
    }
    #[test]
    fn rendered_thumbnails_replace_embedded_images_and_reject_late_replies() {
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let path = std::path::PathBuf::from("photo.x3f");
        browser.files.push(path.clone());
        browser.sequence = 1;
        browser.versions.insert(path.clone(), 1);
        browser.insert(&context, path.clone(), prepared([255, 0, 0], [16, 8]));
        let original = browser.thumbnail(&path).unwrap().texture.id();
        browser.rendered(
            &context,
            path.clone(),
            2,
            prepared([0, 255, 0], [1024, 512]),
        );
        let rendered = browser.thumbnail(&path).unwrap().texture.id();
        assert_ne!(original, rendered);
        assert_eq!(browser.preview(&path).unwrap().texture.size(), [1024, 512]);
        let (tx, rx) = std::sync::mpsc::channel();
        browser.receiver = rx;
        tx.send(super::Reply {
            memory: None,
            path: path.clone(),
            version: 1,
            kind: super::Kind::Thumbnail,
            image: Ok(Some(prepared([0, 0, 255], [16, 8]))),
        })
        .unwrap();
        browser.receive(&context);
        assert_eq!(browser.thumbnail(&path).unwrap().texture.id(), rendered);
        assert_eq!(browser.preview(&path).unwrap().texture.size(), [1024, 512]);
        // A GPU snapshot remains the latest view when a delayed CPU preview arrives.
        let snapshot = browser.preview(&path).unwrap();
        browser.rendered_texture(path.clone(), 4, snapshot.clone(), snapshot.clone());
        browser.last_active = Some("another.x3f".into());
        browser.rendered(&context, path.clone(), 3, prepared([255, 255, 0], [16, 8]));
        assert_eq!(
            browser.preview(&path).unwrap().texture.id(),
            snapshot.texture.id()
        );
        assert_eq!(browser.rendered_revision(&path), Some(4));
    }
    #[test]
    fn larger_previews_are_bounded_independently_of_thumbnails() {
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        for index in 0..9 {
            browser.insert(
                &context,
                format!("{index}.x3f").into(),
                prepared([128; 3], [16, 8]),
            );
        }
        assert_eq!(browser.previews.len(), super::PREVIEW_CACHE_ENTRIES);
        assert_eq!(browser.cache.len(), 9);
        assert!(!browser.previews.contains_key(std::path::Path::new("0.x3f")));
        assert!(browser.thumbnail(std::path::Path::new("0.x3f")).is_some());
    }
    #[test]
    fn sidebar_and_comparison_share_preview_retention_until_both_finish_drawing() {
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let sidebar = std::path::PathBuf::from("sidebar.x3f");
        let comparison = std::path::PathBuf::from("comparison.x3f");
        browser.files = vec![sidebar.clone(), comparison.clone()];
        for path in &browser.files.clone() {
            let mut image = prepared([128; 3], [16, 8]);
            image.preview = None;
            browser.insert(&context, path.clone(), image);
            browser.pending_previews.insert(path.clone());
        }

        browser.preview(&comparison);
        browser.schedule_thumbnails(vec![sidebar.clone()]);
        browser.finish_previews();
        assert!(browser.pending_previews.contains(&comparison));
        assert!(browser.pending_previews.contains(&sidebar));

        browser.schedule_thumbnails(vec![sidebar.clone()]);
        browser.finish_previews();
        assert!(!browser.pending_previews.contains(&comparison));
        assert!(browser.pending_previews.contains(&sidebar));
    }
    #[test]
    fn sidebar_preview_lookup_finishes_once_while_the_selected_view_can_retry() {
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let path = std::path::PathBuf::from("photo.x3f");
        browser.files.push(path.clone());
        browser.versions.insert(path.clone(), 1);
        let mut small = prepared([128; 3], [16, 8]);
        small.preview = None;
        browser.insert(&context, path.clone(), small);
        browser.pending_previews.insert(path.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        browser.receiver = rx;
        tx.send(super::Reply {
            memory: None,
            path: path.clone(),
            version: 1,
            kind: super::Kind::Preview,
            image: Ok(None),
        })
        .unwrap();
        browser.receive(&context);
        browser.schedule_thumbnails(vec![path.clone()]);
        assert!(browser.pending_previews.is_empty());
        assert!(browser.preview(&path).is_some());
        assert!(browser.pending_previews.contains(&path));
    }
    #[test]
    fn a_late_preview_miss_does_not_suppress_reloading_an_evicted_thumbnail() {
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        let path = std::path::PathBuf::from("evicted.x3f");
        browser.files.push(path.clone());
        browser.versions.insert(path.clone(), 1);
        browser.pending_previews.insert(path.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        browser.receiver = rx;
        tx.send(super::Reply {
            memory: None,
            path: path.clone(),
            version: 1,
            kind: super::Kind::Preview,
            image: Ok(None),
        })
        .unwrap();
        browser.receive(&context);
        assert!(!browser.cache.contains_key(&path));
        assert!(browser.thumbnail(&path).is_none());
        assert!(browser.pending.contains(&path));
    }
    #[test]
    fn folder_pass_prepares_offscreen_thumbnails_once_and_keeps_visible_textures() {
        use std::time::{Duration, Instant};
        let folder = tempfile::tempdir().unwrap();
        let mut data = vec![0; 40];
        data[..4].copy_from_slice(b"FOVb");
        data[4..8].copy_from_slice(&0x20000_u32.to_le_bytes());
        data.extend(b"SECi");
        for word in [0x20000_u32, 2, 3, 2, 1, 6] {
            data.extend(word.to_le_bytes());
        }
        data.extend([128_u8; 6]);
        let directory = data.len() as u32;
        data.extend(b"SECd");
        for word in [0x20000_u32, 1, 40, 34] {
            data.extend(word.to_le_bytes());
        }
        data.extend(b"IMAG");
        data.extend(directory.to_le_bytes());
        let count = 673;
        for index in 0..count {
            std::fs::write(folder.path().join(format!("photo-{index:04}.x3f")), &data).unwrap();
        }
        let context = eframe::egui::Context::default();
        let mut browser = super::Browser::new(context.clone());
        browser.open(folder.path()).unwrap();
        let draw = |browser: &mut super::Browser| {
            context
                .run_ui(
                    eframe::egui::RawInput {
                        screen_rect: Some(eframe::egui::Rect::from_min_size(
                            eframe::egui::Pos2::ZERO,
                            eframe::egui::vec2(350., 400.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        eframe::egui::CentralPanel::default().show(ui, |ui| {
                            browser.organizer(ui, None, crate::preferences::Organizer::Icons);
                        });
                        browser.finish_previews();
                    },
                )
                .discard_textures()
        };
        let _ = draw(&mut browser);
        assert!(!browser.visible.is_empty());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !browser.pending.is_empty() && Instant::now() < deadline {
            browser.receive(&context);
            let _ = draw(&mut browser);
            std::thread::yield_now();
        }
        assert!(browser.pending.is_empty(), "folder warmup did not finish");
        assert_eq!(browser.versions.len(), count);
        assert_eq!(browser.order.len(), count);
        assert!(browser
            .visible
            .iter()
            .all(|p| browser.cache.get(p).is_some_and(Option::is_some)));
        let revision = browser.sequence;
        for _ in 0..3 {
            let _ = draw(&mut browser);
        }
        assert!(browser.pending.is_empty());
        assert_eq!(
            browser.sequence, revision,
            "eviction restarted the greedy pass"
        );
    }

    #[test]
    fn unavailable_folder_does_not_open_its_parent_or_replace_the_organizer() {
        let mut browser = super::Browser::new(eframe::egui::Context::default());
        browser.files = vec![std::path::PathBuf::from("retained.x3f")];
        let missing =
            std::env::temp_dir().join(format!("foveonic-missing-folder-{}", std::process::id()));
        assert!(browser.open(&missing).is_err());
        assert_eq!(browser.files, [std::path::PathBuf::from("retained.x3f")]);
    }
    #[test]
    fn pane_width_reflows_icon_columns() {
        for (width, count) in [
            (100., 1),
            (199., 1),
            (200., 2),
            (299., 2),
            (300., 3),
            (499., 4),
            (500., 5),
        ] {
            assert_eq!(super::icon_columns(width), count);
        }
    }
}

#[cfg(test)]
mod selection_generation_tests {
    use super::*;
    use crate::DiscardTextures as _;
    #[test]
    fn ordered_selection_generation_changes_for_inputs_and_stays_idle_between_them() {
        let ctx = egui::Context::default();
        let mut browser = Browser::new(ctx);
        let files: Vec<PathBuf> = ["first.x3f", "second.x3f"].map(PathBuf::from).into();
        browser.open_discovered("photos".into(), files.clone());
        let initial = browser.selection_generation();
        browser.highlight(&files[0], &files, Default::default());
        assert!(browser.selection_generation() > initial);
        let selected = browser.selection_generation();
        assert_eq!(browser.processing_selection(None), files[..1]);
        assert_eq!(browser.selection_generation(), selected);
        browser.invalidate_prefetch();
        assert!(browser.selection_generation() > selected);
    }

    #[test]
    fn scrolling_browser_marks_scrolled_until_taken() {
        let ctx = egui::Context::default();
        let mut browser = Browser::new(ctx.clone());
        let files: Vec<PathBuf> = (0..40)
            .map(|index| PathBuf::from(format!("photo-{index:02}.x3f")))
            .collect();
        browser.open_discovered("photos".into(), files.clone());
        let mut time = 0.0_f64;
        let mut run_frame = |browser: &mut Browser,
                             selected: Option<&Path>,
                             events: Vec<egui::Event>,
                             dt: f64| {
            time += dt;
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        time: Some(time),
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(260., 220.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            browser.organizer(ui, selected, crate::preferences::Organizer::Icons);
                        });
                    },
                )
                .discard_textures();
        };
        run_frame(&mut browser, None, Vec::new(), 0.016);
        assert!(
            !browser.take_scrolled(),
            "initial browser layout must not report scroll motion"
        );

        run_frame(
            &mut browser,
            None,
            vec![
                egui::Event::PointerMoved(egui::pos2(100., 120.)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -120.),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            0.016,
        );
        assert!(
            browser.take_scrolled(),
            "scrolling the browser strip should report scroll motion"
        );
        assert!(!browser.take_scrolled());

        // Let egui's smooth-scroll decay finish before checking an idle frame.
        for _ in 0..8 {
            run_frame(&mut browser, None, Vec::new(), 0.1);
            let _ = browser.take_scrolled();
        }
        run_frame(&mut browser, None, Vec::new(), 0.016);
        assert!(
            !browser.take_scrolled(),
            "an idle frame without scroll motion must not re-mark scrolled"
        );

        // Programmatic reveal_selection must not trigger a user scroll pause.
        browser.reveal_selection();
        run_frame(&mut browser, Some(&files[39]), Vec::new(), 0.016);
        assert!(
            !browser.take_scrolled(),
            "programmatic reveal_selection must not report user scroll motion"
        );

        // Shrinking content while scrolled down clamps offset without user scrolling.
        browser.open_discovered("photos".into(), files[..4].to_vec());
        run_frame(&mut browser, None, Vec::new(), 0.016);
        assert!(
            !browser.take_scrolled(),
            "opening a shorter folder must not report user scroll motion"
        );

        // Re-open long list, scroll to bottom, then shrink visible content via exclusion.
        browser.open_discovered("photos".into(), files.clone());
        run_frame(&mut browser, None, Vec::new(), 0.016);
        browser.reveal_selection();
        run_frame(&mut browser, Some(&files[39]), Vec::new(), 0.016);
        assert!(!browser.take_scrolled());
        for path in &files[10..] {
            browser.excluded.insert(path.clone());
        }
        browser.invalidate_organizer();
        run_frame(&mut browser, Some(&files[0]), Vec::new(), 0.016);
        assert!(
            !browser.take_scrolled(),
            "content-shrink offset clamping must not report user scroll motion"
        );
    }
}
