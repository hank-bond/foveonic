//! Tracks which retained working photo belongs to which verified original, and prepares working photos for rendering.

use crate::{
    disk_cache::Cache,
    profile::Profile,
    render::{
        Engine, NativePhoto, PhotoKey, Purpose, ReducedPreparation, RenderRequest, Resolution,
        WorkingSet,
    },
    source::{Metadata, Result, Source, SourceOrigin},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

type AcquireSource<'a> = dyn FnMut(&Path) -> Result<Option<Arc<Source>>> + 'a;

fn source_identity(
    verified: Option<SourceOrigin>,
    loaded: Option<SourceOrigin>,
) -> Option<SourceOrigin> {
    verified.or(loaded)
}

/// Whether a reduced working photo is ready to render.
pub enum Readiness {
    Ready,
    NeedsSource,
    Superseded,
}

/// Whether the caller added a working photo or borrowed one already in use.
pub struct NativeBinding {
    pub key: PhotoKey,
    pub inserted: bool,
}

struct Photo {
    path: PathBuf,
    identity: SourceOrigin,
    id: u64,
}
pub struct Loaded {
    pub metadata: Arc<Metadata>,
    path: PathBuf,
    identity: SourceOrigin,
    id: u64,
    source: Option<Arc<Source>>,
}
impl Loaded {
    pub fn origin(&self) -> &SourceOrigin {
        &self.identity
    }
    pub fn key(&self, resolution: Resolution) -> PhotoKey {
        key(self.id, resolution)
    }
}
/// Maps each original's path to the working photos made from its verified identity.
#[derive(Default)]
pub struct Photos {
    photos: Vec<Photo>,
    next_id: u64,
}
fn key(photo: u64, resolution: Resolution) -> PhotoKey {
    PhotoKey { photo, resolution }
}
impl Photos {
    pub fn id(&self, path: &Path) -> Option<u64> {
        self.photos
            .iter()
            .find(|photo| photo.path == path)
            .map(|photo| photo.id)
    }
    pub fn key(&self, path: &Path, resolution: Resolution) -> Option<PhotoKey> {
        Some(key(self.id(path)?, resolution))
    }
    /// Forget photos whose working photos were all released.
    pub fn prune(&mut self, working: &WorkingSet) {
        self.photos.retain(|photo| {
            working.contains(key(photo.id, Resolution::Native))
                || working.contains(key(photo.id, Resolution::Reduced))
        });
    }
    fn invalidate(&mut self, working: &mut WorkingSet, path: &Path, engine: &Engine) -> Result<()> {
        let Some(index) = self.photos.iter().position(|photo| photo.path == path) else {
            return Ok(());
        };
        let id = self.photos[index].id;
        let metadata = working.native(id).map(|native| native.metadata().clone());
        working.remove_photo(id)?;
        let photo = self.photos.remove(index);
        if let Some(metadata) = metadata {
            engine.release_native_preparation(&metadata);
        }
        crate::diagnostics::event(
            crate::diagnostics::Category::Cache,
            "cache.processing.invalidated",
            |fields| {
                fields
                    .str("source", &path.to_string_lossy())
                    .u64("session", photo.id)
                    .str("reason", "source_identity_changed");
            },
        );
        Ok(())
    }
    fn verified_id(
        &mut self,
        working: &mut WorkingSet,
        path: &Path,
        cache: &Cache,
        engine: &Engine,
    ) -> Result<Option<u64>> {
        self.prune(working);
        if self.photos.iter().any(|photo| {
            photo.path == path
                && source_identity(cache.source_origin(path), Some(photo.identity.clone())).as_ref()
                    != Some(&photo.identity)
        }) {
            self.invalidate(working, path, engine)?;
        }
        Ok(self.id(path))
    }
    fn register(
        &mut self,
        working: &mut WorkingSet,
        path: &Path,
        identity: SourceOrigin,
        engine: &Engine,
    ) -> Result<u64> {
        if let Some(photo) = self.photos.iter().find(|photo| photo.path == path) {
            if photo.identity == identity {
                return Ok(photo.id);
            }
            self.invalidate(working, path, engine)?;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.photos.push(Photo {
            path: path.to_owned(),
            identity,
            id,
        });
        Ok(id)
    }
    pub fn native<'a>(&self, working: &'a WorkingSet, path: &Path) -> Option<&'a NativePhoto> {
        working.native(self.id(path)?)
    }
    pub fn with_native<T>(
        &self,
        working: &mut WorkingSet,
        path: &Path,
        operation: impl FnOnce(&mut NativePhoto) -> Result<T>,
    ) -> Result<T> {
        let id = self
            .id(path)
            .ok_or("native working photo is not retained")?;
        working
            .with_native(id, operation)?
            .ok_or_else(|| "native working photo is not retained".into())
    }
    fn shared_source(
        &self,
        working: &WorkingSet,
        path: &Path,
        origin: &SourceOrigin,
    ) -> Option<Arc<Source>> {
        self.native(working, path)
            .filter(|session| session.source().origin() == origin)
            .map(NativePhoto::shared_source)
    }
    /// Acquire on demand. An offline view can reuse a previously verified photo.
    pub fn load_native(
        &mut self,
        working: &mut WorkingSet,
        path: &Path,
        cache: &Cache,
        engine: &Engine,
        purpose: Purpose,
        acquire: &mut AcquireSource<'_>,
    ) -> Result<bool> {
        if let Some(id) = self.verified_id(working, path, cache, engine)? {
            if self.reuse_native(working, path, id, purpose) {
                return Ok(true);
            }
        }
        let Some(source) = acquire(path)? else {
            self.native_event(path, "pending", "not_retained");
            return Ok(false);
        };
        self.bind_native(working, path, source, engine, purpose)?;
        Ok(true)
    }

    /// A caller already holding the decoded original knows its identity even
    /// when the browser's last observation of this path is stale.
    pub fn bind_native(
        &mut self,
        working: &mut WorkingSet,
        path: &Path,
        source: Arc<Source>,
        engine: &Engine,
        purpose: Purpose,
    ) -> Result<NativeBinding> {
        let id = self.register(working, path, source.origin().clone(), engine)?;
        let inserted = !self.reuse_native(working, path, id, purpose);
        if inserted {
            working.insert_native(id, NativePhoto::new(source), engine, purpose)?;
            self.native_event(path, "loaded", "not_retained");
        }
        Ok(NativeBinding {
            key: key(id, Resolution::Native),
            inserted,
        })
    }

    fn reuse_native(
        &self,
        working: &mut WorkingSet,
        path: &Path,
        id: u64,
        purpose: Purpose,
    ) -> bool {
        let key = key(id, Resolution::Native);
        if !working.contains(key) {
            return false;
        }
        working.record_use(key, purpose);
        self.native_event(path, "hit", "same_source");
        true
    }

    fn native_event(&self, path: &Path, decision: &str, reason: &str) {
        crate::diagnostics::event(
            crate::diagnostics::Category::Cache,
            "cache.native_source",
            |fields| {
                fields
                    .str("decision", decision)
                    .str("reason", reason)
                    .u64("requested_photo", crate::diagnostics::photo_id(path));
                if let Some(id) = self.id(path) {
                    fields.u64("session", id);
                }
            },
        );
    }
    /// Whether the photo at `path` has a retained working photo at this resolution.
    pub fn resident(&self, working: &WorkingSet, path: &Path, resolution: Resolution) -> bool {
        self.key(path, resolution)
            .is_some_and(|key| working.contains(key))
    }
    pub fn reduced_sources(&self, working: &WorkingSet) -> Vec<(PathBuf, SourceOrigin)> {
        self.photos
            .iter()
            .filter(|photo| working.reduced(photo.id).is_some())
            .map(|photo| (photo.path.clone(), photo.identity.clone()))
            .collect()
    }
    pub fn clear(&mut self, working: &mut WorkingSet, engine: &Engine) -> Result<()> {
        working.clear()?;
        self.photos.clear();
        engine.clear_preparation();
        Ok(())
    }
    pub fn load_reduced(
        &mut self,
        working: &mut WorkingSet,
        path: &Path,
        cache: &Cache,
        engine: &Engine,
        acquire: &mut AcquireSource<'_>,
    ) -> Result<Option<Loaded>> {
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Cache,
            "cache.processing.lookup",
            |fields| {
                fields.str("source", &path.to_string_lossy());
            },
        );
        if let Some(id) = self.verified_id(working, path, cache, engine)? {
            if let Some(session) = working.reduced(id) {
                crate::diagnostics::event(
                    crate::diagnostics::Category::Cache,
                    "cache.processing.hit",
                    |fields| {
                        fields
                            .str("source", &path.to_string_lossy())
                            .u64("session", id);
                    },
                );
                return Ok(Some(Loaded {
                    metadata: session.metadata().clone(),
                    path: path.to_owned(),
                    identity: self
                        .photos
                        .iter()
                        .find(|p| p.id == id)
                        .unwrap()
                        .identity
                        .clone(),
                    id,
                    source: None,
                }));
            }
        }
        crate::diagnostics::event(
            crate::diagnostics::Category::Cache,
            "cache.processing.miss",
            |fields| {
                fields
                    .str("source", &path.to_string_lossy())
                    .str("reason", "not_retained");
            },
        );
        let source = if let Some(session) = self.native(working, path) {
            session.shared_source()
        } else {
            let Some(source) = acquire(path)? else {
                return Ok(None);
            };
            source
        };
        let identity = source.origin().clone();
        let id = self.register(working, path, identity.clone(), engine)?;
        Ok(Some(Loaded {
            metadata: source.metadata.clone(),
            path: path.to_owned(),
            identity,
            id,
            source: Some(source),
        }))
    }
    /// Make sure a reduced working photo exists for these settings. `refresh`
    /// prepares sensor data again from the file after a render reported it stale.
    #[allow(clippy::too_many_arguments)]
    pub fn ready_reduced(
        &mut self,
        working: &mut WorkingSet,
        engine: &Engine,
        mut loaded: Loaded,
        settings: &RenderRequest,
        purpose: Purpose,
        refresh: bool,
        cancel: &dyn Fn() -> bool,
        profile: &mut Profile,
        acquire: &mut AcquireSource<'_>,
    ) -> Result<Readiness> {
        let reduced = key(loaded.id, Resolution::Reduced);
        if working.contains(reduced) && !refresh {
            return Ok(Readiness::Ready);
        }
        if loaded.source.is_none() {
            loaded.source = self.shared_source(working, &loaded.path, &loaded.identity);
        }
        let original = if let Some(source) = loaded.source.take() {
            source
        } else {
            let Some(source) = acquire(&loaded.path)? else {
                return Ok(Readiness::NeedsSource);
            };
            source
        };
        if working.contains(reduced) {
            crate::diagnostics::event(
                crate::diagnostics::Category::Cache,
                "cache.processing.refresh",
                |fields| {
                    fields.str("source", &loaded.path.to_string_lossy());
                    fields.u64("session", loaded.id);
                },
            );
            return Ok(
                match working.refresh_reduced(
                    engine, loaded.id, &original, settings, purpose, cancel, profile,
                )? {
                    Some(()) => Readiness::Ready,
                    None => Readiness::Superseded,
                },
            );
        }
        let session = match engine.prepare_reduced_photo(original, settings, cancel, profile)? {
            ReducedPreparation::Prepared(session) => session,
            ReducedPreparation::Superseded => return Ok(Readiness::Superseded),
        };
        working.insert_reduced(loaded.id, session, engine, purpose)?;
        crate::diagnostics::event(
            crate::diagnostics::Category::Cache,
            "cache.processing.inserted",
            |fields| {
                fields.str("source", &loaded.path.to_string_lossy());
                fields.u64("session", loaded.id);
                fields.u64("scale", settings.parameters.working_scale.divisor() as u64);
            },
        );
        self.prune(working);
        Ok(Readiness::Ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_cache::OpenFor;
    use crate::source::FileIdentity;

    use crate::{
        inspection::{Artifact, Content},
        render::{PhotoRender, RenderProgress, Scale},
    };

    enum RenderOutcome {
        Rendered(Vec<Artifact>),
        Superseded,
        NeedsSource,
    }
    impl RenderOutcome {
        fn artifacts(self) -> Option<Vec<Artifact>> {
            match self {
                Self::Rendered(artifacts) => Some(artifacts),
                Self::Superseded => None,
                Self::NeedsSource => panic!("test supplies ready source acquisition"),
            }
        }
    }

    /// Photo identity with its own working set, rendering each photo alone.
    #[derive(Default)]
    struct TestPhotos {
        photos: Photos,
        working: WorkingSet,
    }
    impl std::ops::Deref for TestPhotos {
        type Target = Photos;
        fn deref(&self) -> &Photos {
            &self.photos
        }
    }
    impl TestPhotos {
        fn load_reduced(
            &mut self,
            path: &Path,
            cache: &Cache,
            engine: &Engine,
            acquire: &mut AcquireSource<'_>,
        ) -> Result<Option<Loaded>> {
            self.photos
                .load_reduced(&mut self.working, path, cache, engine, acquire)
        }
        fn load_native(
            &mut self,
            path: &Path,
            cache: &Cache,
            engine: &Engine,
            purpose: Purpose,
            acquire: &mut AcquireSource<'_>,
        ) -> Result<bool> {
            self.photos
                .load_native(&mut self.working, path, cache, engine, purpose, acquire)
        }
        fn native(&self, path: &Path) -> Option<&NativePhoto> {
            self.photos.native(&self.working, path)
        }
        fn with_native<T>(
            &mut self,
            path: &Path,
            operation: impl FnOnce(&mut NativePhoto) -> Result<T>,
        ) -> Result<T> {
            self.photos.with_native(&mut self.working, path, operation)
        }
        fn memory_resources(
            &self,
            engine: &Engine,
            reservation: &crate::render::MemoryReservation,
        ) -> crate::render::MemoryResources {
            engine.memory_resources(&self.working, reservation)
        }
        fn shared_source(&self, path: &Path, origin: &SourceOrigin) -> Option<Arc<Source>> {
            self.photos.shared_source(&self.working, path, origin)
        }
        fn clear(&mut self, engine: &Engine) -> Result<()> {
            self.photos.clear(&mut self.working, engine)
        }
        fn trim_memory(
            &mut self,
            engine: &Engine,
            target: u64,
            reservation: &crate::render::MemoryReservation,
        ) -> crate::render::MemoryTrim {
            let trim = engine.trim_memory(&mut self.working, target, reservation);
            self.photos.prune(&self.working);
            trim
        }
        /// Prepare and render one reduced photo, preparing sensor data again once from the file
        /// when its inputs are stale.
        #[allow(clippy::too_many_arguments)]
        fn render_reduced(
            &mut self,
            engine: &Engine,
            loaded: Loaded,
            settings: &RenderRequest,
            purpose: Purpose,
            cancel: &dyn Fn() -> bool,
            profile: &mut Profile,
            acquire: &mut AcquireSource<'_>,
            progress: &dyn Fn(RenderProgress),
        ) -> Result<RenderOutcome> {
            let (id, path, identity, metadata) = (
                loaded.id,
                loaded.path.clone(),
                loaded.identity.clone(),
                loaded.metadata.clone(),
            );
            let mut next = Some(loaded);
            for refresh in [false, true] {
                let loaded = next.take().unwrap_or_else(|| Loaded {
                    metadata: metadata.clone(),
                    path: path.clone(),
                    identity: identity.clone(),
                    id,
                    source: None,
                });
                match self.photos.ready_reduced(
                    &mut self.working,
                    engine,
                    loaded,
                    settings,
                    purpose,
                    refresh,
                    cancel,
                    profile,
                    acquire,
                )? {
                    Readiness::Ready => {}
                    Readiness::NeedsSource => return Ok(RenderOutcome::NeedsSource),
                    Readiness::Superseded => return Ok(RenderOutcome::Superseded),
                }
                match self.working.render_reduced_with_progress(
                    engine, id, settings, purpose, cancel, profile, progress,
                )? {
                    Some(PhotoRender::Rendered(artifacts)) => {
                        return Ok(RenderOutcome::Rendered(artifacts))
                    }
                    Some(PhotoRender::Superseded) => return Ok(RenderOutcome::Superseded),
                    Some(PhotoRender::NeedsOriginal(_)) | None => {}
                }
            }
            Err("refreshed camera input is missing".into())
        }
    }

    #[test]
    fn verified_identity_snapshot_keeps_offline_reduced_edits_independent_of_source_stats() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("offline.x3f");
        std::fs::write(&path, b"identity").unwrap();
        let identity = SourceOrigin::File(FileIdentity::read(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            source_identity(Some(identity.clone()), None).unwrap(),
            identity.clone()
        );
        assert_eq!(
            source_identity(None, Some(identity.clone())).unwrap(),
            identity
        );
        assert!(source_identity(None, None).is_none());
    }
    #[test]
    fn newer_verified_replacement_wins_over_loaded_same_path_identity() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("same.x3f");
        std::fs::write(&path, b"old").unwrap();
        let old = SourceOrigin::File(FileIdentity::read(&path).unwrap());
        std::fs::write(&path, b"replacement with another length").unwrap();
        let current = SourceOrigin::File(FileIdentity::read(&path).unwrap());
        assert_ne!(old, current);
        assert_eq!(
            source_identity(Some(current.clone()), Some(old)).unwrap(),
            current
        );
    }

    #[test]
    #[ignore = "gpu originals"]
    fn newly_prepared_cancelled_sensor_data_remains_accounted_and_retries_without_reloading() {
        let root = crate::test_originals();
        let path = root.join("blue-parking-sign.x3f");
        let engine = Engine::new().unwrap();
        let cache = Cache::new();
        let mut photos = TestPhotos::default();
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.working_scale = Scale::new(8).unwrap();
        let original = Arc::new(Source::open(&path).unwrap());
        let source_lifetime = Arc::downgrade(&original);
        let mut acquired = Some(original);
        let loaded = photos
            .load_reduced(&path, &cache, &engine, &mut |_| Ok(acquired.take()))
            .unwrap()
            .unwrap();
        let prepared = std::cell::Cell::new(false);
        let cancelled = photos
            .render_reduced(
                &engine,
                loaded,
                &settings,
                Purpose::Edit,
                &|| {
                    let ready = source_lifetime.upgrade().is_none();
                    prepared.set(ready);
                    ready
                },
                &mut Profile::default(),
                &mut |_| panic!("source already acquired"),
                &|_| {},
            )
            .unwrap();
        assert!(
            prepared.get(),
            "cancel only after native source ownership retires"
        );
        assert!(matches!(cancelled, RenderOutcome::Superseded));
        let id = photos.id(&path).unwrap();
        assert!(photos.working.reduced(id).is_some());
        assert!(
            photos
                .memory_resources(&engine, &Default::default())
                .gpu_bytes
                > 0
        );
        let loaded = photos
            .load_reduced(&path, &cache, &engine, &mut |_| {
                panic!("prepared sensor data must be reused")
            })
            .unwrap()
            .unwrap();
        let artifacts = photos
            .render_reduced(
                &engine,
                loaded,
                &settings,
                Purpose::Edit,
                &|| false,
                &mut Profile::default(),
                &mut |_| panic!("prepared sensor data must be reused"),
                &|_| {},
            )
            .unwrap()
            .artifacts()
            .unwrap();
        let Content::Image(image) = artifacts.into_iter().next().unwrap().content else {
            panic!("image");
        };
        let fresh = engine
            .render(
                &Source::open(&path).unwrap(),
                &settings,
                &mut Profile::default(),
            )
            .unwrap();
        assert_eq!(image.description(), fresh.description());
        assert_eq!(image.view(), fresh.view());
        assert_eq!(
            engine.readback_image(&image).unwrap(),
            engine.readback_image(&fresh).unwrap()
        );
        photos.clear(&engine).unwrap();
        assert!(photos.working.is_empty());
    }
    #[test]
    #[ignore = "gpu originals"]
    fn reduced_photo_switches_reprepare_and_native_promotion_match_fresh() {
        let root = crate::test_originals();
        let paths = [
            root.join("blue-parking-sign.x3f"),
            root.join("merrill-hazy-coast.x3f"),
        ];
        let engine = Engine::new().unwrap();
        let cache = Cache::new();
        cache.configure(crate::disk_cache::Settings {
            enabled: false,
            ..Default::default()
        });
        let mut photos = TestPhotos::default();
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.working_scale = Scale::new(8).unwrap();
        settings.parameters.dehaze_estimate = true;
        settings.recipe.dehaze.shadow = None;
        for (round, index) in [0, 1, 0, 1, 0].into_iter().enumerate() {
            let path = &paths[index];
            settings.recipe.exposure = round as f32 * 0.1;
            if round == 4 {
                settings.recipe.noise.chroma = 4;
            }
            let loaded = photos
                .load_reduced(path, &cache, &engine, &mut |path| {
                    cache.open(path, OpenFor::Display, |_| {}).map(Some)
                })
                .unwrap()
                .expect("ready source");
            let weak = loaded.source.as_ref().map(Arc::downgrade);
            let Some(mut artifacts) = photos
                .render_reduced(
                    &engine,
                    loaded,
                    &settings,
                    Purpose::Edit,
                    &|| false,
                    &mut Profile::default(),
                    &mut |path| cache.open(path, OpenFor::Display, |_| {}).map(Some),
                    &|_| {},
                )
                .unwrap()
                .artifacts()
            else {
                panic!("expected reduced photo {round}");
            };
            if let Some(weak) = weak {
                assert!(weak.upgrade().is_none());
            }
            let trim = photos.trim_memory(&engine, 4 * 1024 * 1024 * 1024, &Default::default());
            assert_eq!(trim.over_target_bytes, 0);
            let artifact = artifacts.pop().unwrap();
            let Content::Image(image) = artifact.content else {
                panic!("expected image");
            };
            let verifier = engine.executor(crate::priority::Priority::Viewport);
            let fresh = verifier
                .render_artifacts(
                    &Source::open(path).unwrap(),
                    &settings,
                    &["final"],
                    &mut Profile::default(),
                )
                .unwrap()
                .pop()
                .unwrap();
            assert_eq!(artifact.dehaze_estimate, fresh.dehaze_estimate);
            let Content::Image(expected) = fresh.content else {
                panic!("expected image");
            };
            assert_eq!(
                engine.readback_image(&image).unwrap(),
                verifier.readback_image(&expected).unwrap(),
                "photo switch {round}"
            );
        }
        assert_eq!(photos.working.len(), 2);
        assert!(photos
            .load_native(&paths[0], &cache, &engine, Purpose::Edit, &mut |path| cache
                .open(path, OpenFor::Display, |_| {})
                .map(Some))
            .unwrap());
        let mut full = settings.clone();
        full.parameters.working_scale = Scale::NATIVE;
        photos
            .with_native(&paths[0], |session| {
                engine.render_native_photo(
                    session,
                    &full,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
            })
            .unwrap()
            .unwrap();
        let mut active_haze = settings.clone();
        active_haze.recipe.dehaze.amount = 10.;
        let loaded = photos
            .load_reduced(&paths[0], &cache, &engine, &mut |path| {
                cache.open(path, OpenFor::Display, |_| {}).map(Some)
            })
            .unwrap()
            .expect("ready source");
        assert!(photos
            .render_reduced(
                &engine,
                loaded,
                &active_haze,
                Purpose::Edit,
                &|| false,
                &mut Profile::default(),
                &mut |path| cache.open(path, OpenFor::Display, |_| {}).map(Some),
                &|_| {},
            )
            .unwrap()
            .artifacts()
            .is_some());
        assert!(photos.native(&paths[0]).is_some());
        let loaded = photos
            .load_reduced(&paths[0], &cache, &engine, &mut |path| {
                cache.open(path, OpenFor::Display, |_| {}).map(Some)
            })
            .unwrap()
            .expect("ready source");
        assert!(photos
            .render_reduced(
                &engine,
                loaded,
                &settings,
                Purpose::Edit,
                &|| false,
                &mut Profile::default(),
                &mut |path| cache.open(path, OpenFor::Display, |_| {}).map(Some),
                &|_| {},
            )
            .unwrap()
            .artifacts()
            .is_some());
        assert!(photos.native(&paths[0]).is_some());
        let trim = photos.trim_memory(&engine, 4 * 1024 * 1024 * 1024, &Default::default());
        assert_eq!(trim.over_target_bytes, 0);
        photos.clear(&engine).unwrap();
        assert!(photos.working.is_empty());
        assert_eq!(engine.cached_preparation_bytes(), 0);
    }
    #[test]
    #[ignore = "gpu originals"]
    fn native_photo_return_reuses_source_and_replacement_invalidates_both_grids() {
        let root = crate::test_originals();
        let directory = tempfile::tempdir().unwrap();
        let a = directory.path().join("a.x3f");
        let b = directory.path().join("b.x3f");
        std::fs::copy(root.join("blue-parking-sign.x3f"), &a).unwrap();
        std::fs::copy(root.join("merrill-hazy-coast.x3f"), &b).unwrap();
        let engine = Engine::new().unwrap();
        let cache = Cache::new();
        let mut photos = TestPhotos::default();
        let settings = RenderRequest::new("Sunlight", "Standard");
        let mut acquired = 0;
        let mut saved = Vec::new();
        for path in [&a, &b] {
            assert!(photos
                .load_native(path, &cache, &engine, Purpose::Edit, &mut |path| {
                    acquired += 1;
                    cache.open(path, OpenFor::Display, |_| {}).map(Some)
                })
                .unwrap());
            let artifacts = photos
                .with_native(path, |session| {
                    engine.render_native_photo(
                        session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                })
                .unwrap()
                .unwrap();
            let Content::Image(image) = artifacts.into_iter().next().unwrap().content else {
                panic!("image")
            };
            saved.push(image);
        }
        assert_eq!(acquired, 2);
        let a_id = photos.id(&a).unwrap();
        let b_id = photos.id(&b).unwrap();
        assert!(photos.working.contains(key(a_id, Resolution::Native)));
        assert!(photos.working.contains(key(b_id, Resolution::Native)));
        let reservation = Default::default();
        let trim = photos.trim_memory(&engine, 4 * 1024 * 1024 * 1024, &reservation);
        assert_eq!(trim.over_target_bytes, 0);
        for (index, path) in [&a, &b, &a].into_iter().enumerate() {
            assert!(photos
                .load_native(path, &cache, &engine, Purpose::Edit, &mut |_| panic!(
                    "retained native source must not be acquired again"
                ))
                .unwrap());
            let artifacts = photos
                .with_native(path, |session| {
                    engine.render_native_photo(
                        session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                })
                .unwrap()
                .unwrap();
            let Content::Image(image) = artifacts.into_iter().next().unwrap().content else {
                panic!("image")
            };
            assert_eq!(
                engine.readback_image(&image).unwrap(),
                engine.readback_image(&saved[index % 2]).unwrap()
            );
        }
        let verifier = engine.executor(crate::priority::Priority::Viewport);
        let fresh = verifier
            .render_artifacts(
                &Source::open(&a).unwrap(),
                &settings,
                &["final"],
                &mut Profile::default(),
            )
            .unwrap()
            .pop()
            .unwrap();
        let Content::Image(fresh) = fresh.content else {
            panic!("image")
        };
        assert_eq!(
            engine.readback_image(&saved[0]).unwrap(),
            verifier.readback_image(&fresh).unwrap()
        );
        let a_origin = photos.native(&a).unwrap().source().origin().clone();
        let native_source = photos.shared_source(&a, &a_origin).unwrap();
        let loaded = photos
            .load_reduced(&a, &cache, &engine, &mut |_| {
                panic!("reduced preparation should share the native source")
            })
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(loaded.source.as_ref().unwrap(), &native_source));
        drop(native_source);
        let mut reduced = settings.clone();
        reduced.parameters.working_scale = Scale::new(8).unwrap();
        assert!(photos
            .render_reduced(
                &engine,
                loaded,
                &reduced,
                Purpose::Edit,
                &|| false,
                &mut Profile::default(),
                &mut |_| panic!("shared source"),
                &|_| {},
            )
            .unwrap()
            .artifacts()
            .is_some());
        assert!(photos.working.contains(key(a_id, Resolution::Reduced)));
        let preserved = engine.readback_image(&saved[0]).unwrap();
        // A use of the replaced photo checks its identity through the cache the
        // worker asks, then the replaced photograph is requested through its owner.
        std::fs::copy(root.join("merrill-hazy-coast.x3f"), &a).unwrap();
        let replacement = Source::open(&a).unwrap();
        let replacement_origin = replacement.origin().clone();
        drop(replacement);
        assert_ne!(replacement_origin, a_origin);
        let verified = Cache::new();
        verified.configure(crate::disk_cache::Settings::default());
        // Any use checks the original, which records its new identity.
        assert!(verified.selection(&a).is_none());
        assert_eq!(verified.source_origin(&a), Some(replacement_origin.clone()));
        let mut replacement_acquisitions = 0;
        assert!(photos
            .load_native(&a, &verified, &engine, Purpose::Edit, &mut |path| {
                replacement_acquisitions += 1;
                verified.open(path, OpenFor::Display, |_| {}).map(Some)
            })
            .unwrap());
        assert_eq!(replacement_acquisitions, 1);
        let new_id = photos.id(&a).unwrap();
        assert_ne!(new_id, a_id);
        assert_eq!(
            photos.native(&a).unwrap().source().origin(),
            &replacement_origin
        );
        assert!(!photos.working.contains(key(a_id, Resolution::Native)));
        assert!(!photos.working.contains(key(a_id, Resolution::Reduced)));
        assert!(photos.working.contains(key(b_id, Resolution::Native)));
        assert_eq!(engine.readback_image(&saved[0]).unwrap(), preserved);
        photos.clear(&engine).unwrap();
        assert!(photos.working.is_empty());
        assert!(photos.native(&b).is_none());
        assert_eq!(engine.readback_image(&saved[0]).unwrap(), preserved);
    }
}
