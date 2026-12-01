//! Checks bounded preparation ownership, exact invalidation and sharing across repeated edits.

use super::*;
use crate::{
    nodes::{color::color_mode, finish::tone},
    source::{Matrix, MatrixEncoding},
};

impl Cache {
    /// What `Engine::prepared` does, without the lock.
    fn prepared<T: Preparation>(
        &mut self,
        metadata: &Arc<Metadata>,
        key: Key,
        keep: Keep,
        build: impl FnOnce() -> Result<T>,
    ) -> Result<Arc<T>> {
        if let Some(prepared) = self.find(metadata, &key, keep) {
            return Ok(prepared);
        }
        Ok(self.insert(metadata, key, keep, build()?))
    }
    /// What `Engine::clipping_flags` does, without the lock.
    fn clipping_flags(
        &mut self,
        metadata: &Arc<Metadata>,
        grid: Option<super::super::WorkingGrid>,
    ) -> Result<Shared<u32>> {
        let key = highlight::clipping_key(grid);
        let flags: Arc<Shared<u32>> = self.prepared(metadata, key, Keep::Recent, || {
            Ok(highlight::clipping(metadata, grid)?.into())
        })?;
        Ok((*flags).clone())
    }
    /// What `Engine::materialize_highlights` does, without the lock.
    fn materialize_highlights(
        &mut self,
        metadata: &Arc<Metadata>,
        description: &highlight::Prepared,
    ) -> Result<Arc<highlight::Prepared>> {
        let flags = self.clipping_flags(metadata, description.grid)?;
        Ok(Arc::new(highlight::materialize(
            metadata,
            description,
            Some(flags),
        )?))
    }
    fn highlights(
        &mut self,
        metadata: &Arc<Metadata>,
        threshold: Option<f32>,
    ) -> Result<Arc<highlight::Prepared>> {
        self.materialize_highlights(metadata, &highlight::deferred(metadata, threshold)?)
    }
}

fn blue(stage: ordered_blue_repair::Stage) -> ordered_blue_repair::Prepared {
    ordered_blue_repair::Prepared::new(
        [128, 128],
        (0..1000)
            .map(|i| [12 + i / 100, 12 + i % 100, 0x03ff])
            .collect(),
        0,
        1.,
        stage,
    )
    .unwrap()
}

#[test]
fn repair_preparation_is_lazy_shared_and_separate_for_metadata_and_stage() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let mut builds = 0;
    for stage in [
        ordered_blue_repair::Stage::Directional,
        ordered_blue_repair::Stage::DarkOffsets,
        ordered_blue_repair::Stage::General,
    ] {
        let first = cache
            .prepared(&metadata, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
                builds += 1;
                Ok(blue(stage))
            })
            .unwrap();
        let second = cache
            .prepared(&metadata, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
                panic!("warm repair was rebuilt")
            })
            .unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let mut retained = RetainedBytes::default();
        cache.account(&mut retained);
        let prepared_bytes = retained.bytes();
        first.key().account(&mut retained);
        second.key().account(&mut retained);
        assert!(
            retained.bytes() - prepared_bytes < 1024,
            "keys must share catalogue bytes"
        );
    }
    assert_eq!(builds, 3);
    assert_eq!(Arc::strong_count(&metadata), 1);
    let distinct = Arc::new((*metadata).clone());
    cache
        .prepared(
            &distinct,
            Key::pod(&(ordered_blue_repair::Stage::Directional as u32)),
            Keep::ForPhoto,
            || {
                builds += 1;
                Ok(blue(ordered_blue_repair::Stage::Directional))
            },
        )
        .unwrap();
    assert_eq!(builds, 4);
    let chroma = || {
        chroma_repair::Prepared::new(
            [64, 64],
            vec![],
            0,
            [1.; 9],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            false,
            false,
        )
    };
    let first = cache
        .prepared(&metadata, Key::default(), Keep::ForPhoto, chroma)
        .unwrap();
    let second = cache
        .prepared(&metadata, Key::default(), Keep::ForPhoto, || {
            panic!("warm chroma was rebuilt")
        })
        .unwrap();
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn repair_history_evicts_old_sources_and_retains_a_large_current_bundle() {
    let mut cache = Cache::default();
    let sources: Vec<_> = (0..=PREPARED_SOURCES).map(|_| metadata()).collect();
    let stage = ordered_blue_repair::Stage::Directional;
    let mut oldest = None;
    for source in &sources {
        let prepared = cache
            .prepared(source, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
                Ok(blue(stage))
            })
            .unwrap();
        oldest.get_or_insert_with(|| Arc::downgrade(&prepared));
    }
    assert_eq!(cache.prepared.len(), PREPARED_SOURCES);
    assert!(oldest.unwrap().upgrade().is_none());
    let current = sources.last().unwrap();
    cache.prepared.last_mut().unwrap().bytes = PREPARED_BYTES + 1;
    let second = cache
        .prepared(
            current,
            Key::pod(&(ordered_blue_repair::Stage::General as u32)),
            Keep::ForPhoto,
            || Ok(blue(ordered_blue_repair::Stage::General)),
        )
        .unwrap();
    assert_eq!(
        cache.prepared.len(),
        2,
        "large current stages must not evict one another"
    );
    cache
        .prepared::<ordered_blue_repair::Prepared>(
            current,
            Key::pod(&(stage as u32)),
            Keep::ForPhoto,
            || panic!("large current stage was rebuilt"),
        )
        .unwrap();
    // An over-budget photograph still turns over its own responses and keeps
    // its constants.
    for step in 1..=3 {
        let controls = tone::Controls {
            contrast: f64::from(step) * 0.1,
            ..Default::default()
        };
        merrill_tone(&mut cache, current, &mode(), controls, false).unwrap();
    }
    assert_eq!(cache.prepared.len(), 2 + RECENT_PER_PHOTO);
    assert_eq!(
        cache
            .prepared
            .iter()
            .filter(|entry| entry.keep == Keep::ForPhoto)
            .count(),
        2
    );
    let weak = Arc::downgrade(&second);
    drop(second);
    drop(sources);
    let other = metadata();
    cache
        .prepared(&other, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
            Ok(blue(stage))
        })
        .unwrap();
    assert_eq!(
        cache.prepared.len(),
        1,
        "expired metadata preparations must release their payloads"
    );
    assert!(weak.upgrade().is_none());
}

fn metadata() -> Arc<Metadata> {
    let mut value = Metadata {
        width: 64,
        height: 128,
        rotation: 0,
        processing_version: None,
        properties: Default::default(),
        matrices: Default::default(),
        lists: Default::default(),
    };
    for (name, values) in [
        ("ActiveImageArea", vec![8., 34., 48., 64.]),
        ("DarkShieldColRange", vec![0., 2., 56., 63.]),
        ("SatMapR", vec![8192.]),
        ("SatMapG", vec![8192.]),
        ("SatMapB", vec![8192.]),
    ] {
        value.matrices.insert(
            name.into(),
            Matrix {
                encoding: MatrixEncoding::Uint32,
                representation: "u32",
                dimensions: vec![values.len()],
                values,
            },
        );
    }
    Arc::new(value)
}
fn mode() -> color_mode::Settings {
    color_mode::Settings {
        tone_index: 0,
        contrast: 0.,
        compensation: None,
    }
}
fn merrill_tone(
    cache: &mut Cache,
    metadata: &Arc<Metadata>,
    mode: &color_mode::Settings,
    controls: tone::Controls,
    monochrome: bool,
) -> Result<Shared<f32>> {
    kept_tone(cache, metadata, mode, controls, monochrome, Keep::Recent)
}
fn kept_tone(
    cache: &mut Cache,
    metadata: &Arc<Metadata>,
    mode: &color_mode::Settings,
    controls: tone::Controls,
    monochrome: bool,
    keep: Keep,
) -> Result<Shared<f32>> {
    let curve: Arc<Shared<f32>> = cache.prepared(
        metadata,
        tone::key(mode, controls, monochrome),
        keep,
        || Ok(tone::prepare_selected(metadata, mode, controls, monochrome)?.into()),
    )?;
    Ok((*curve).clone())
}

#[test]
fn tone_preparation_reuses_exact_inputs_and_bounds_changed_responses() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let original = merrill_tone(&mut cache, &metadata, &mode(), Default::default(), false).unwrap();
    let repeat = merrill_tone(&mut cache, &metadata, &mode(), Default::default(), false).unwrap();
    assert!(original.shares_storage(&repeat));
    assert_eq!(original.key(), repeat.key());
    assert_eq!(
        &*original,
        tone::prepare(&metadata, &mode(), Default::default()).unwrap()
    );
    assert_eq!(Arc::strong_count(&metadata), 1);
    for controls in [
        tone::Controls {
            contrast: 0.2,
            ..Default::default()
        },
        tone::Controls {
            shadows: 0.2,
            ..Default::default()
        },
        tone::Controls {
            highlights: 0.2,
            ..Default::default()
        },
    ] {
        let changed = merrill_tone(&mut cache, &metadata, &mode(), controls, false).unwrap();
        assert!(!original.shares_storage(&changed));
        assert_eq!(
            &*changed,
            tone::prepare(&metadata, &mode(), controls).unwrap()
        );
        assert!(cache.bytes() <= RECENT_PER_PHOTO * (65536 * 4 + 1024));
    }
    let mut selected = mode();
    selected.contrast = 0.1;
    let changed_mode =
        merrill_tone(&mut cache, &metadata, &selected, Default::default(), false).unwrap();
    assert_eq!(
        &*changed_mode,
        tone::prepare(&metadata, &selected, Default::default()).unwrap()
    );
    selected.compensation = Some([1.; 9]);
    assert!(changed_mode.shares_storage(
        &merrill_tone(&mut cache, &metadata, &selected, Default::default(), false).unwrap()
    ));
    let monochrome =
        merrill_tone(&mut cache, &metadata, &selected, Default::default(), true).unwrap();
    assert_eq!(
        &*monochrome,
        tone::prepare_monochrome(&metadata, Default::default()).unwrap()
    );
}
#[test]
fn immutable_metadata_identity_separates_sources_without_retaining_them() {
    let first = metadata();
    let second = Arc::new((*first).clone());
    let mut cache = Cache::default();
    let a = merrill_tone(&mut cache, &first, &mode(), Default::default(), false).unwrap();
    let b = merrill_tone(&mut cache, &second, &mode(), Default::default(), false).unwrap();
    assert!(!a.shares_storage(&b));
    assert_eq!(a, b);
    assert_eq!(cache.prepared.len(), 2);
    assert_eq!(Arc::strong_count(&first), 1);
    assert_eq!(Arc::strong_count(&second), 1);
}
#[test]
fn highlight_thresholds_share_clipping_evidence_and_remain_exact() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let original = cache.highlights(&metadata, None).unwrap();
    let repeated = cache.highlights(&metadata, None).unwrap();
    assert!(original
        .flags
        .as_ref()
        .unwrap()
        .shares_storage(repeated.flags.as_ref().unwrap()));
    let changed = cache.highlights(&metadata, Some(-1.)).unwrap();
    assert!(!Arc::ptr_eq(&original, &changed));
    assert!(original
        .flags
        .as_ref()
        .unwrap()
        .shares_storage(changed.flags.as_ref().unwrap()));
    assert_ne!(original.key(), changed.key());
    assert_eq!(
        changed.key(),
        highlight::prepare(&metadata, Some(-1.)).unwrap().key()
    );
    // The flags plus the store's small entry and key.
    let flags = highlight::clipping_bytes((metadata.width * metadata.height) as u64) as usize;
    assert!(cache.bytes() >= flags && cache.bytes() < flags + 1024);
    assert!(cache.highlights(&metadata, Some(f32::NAN)).is_err());
    assert!(changed.flags.as_ref().unwrap().shares_storage(
        cache
            .highlights(&metadata, Some(-1.))
            .unwrap()
            .flags
            .as_ref()
            .unwrap()
    ));
    let other = Arc::new((*metadata).clone());
    let changed_source = cache.highlights(&other, Some(-1.)).unwrap();
    assert!(!changed_source
        .flags
        .as_ref()
        .unwrap()
        .shares_storage(changed.flags.as_ref().unwrap()));
}

#[test]
fn preparation_inventory_deduplicates_payloads_retained_by_graph_keys() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let curve = merrill_tone(&mut cache, &metadata, &mode(), Default::default(), false).unwrap();
    let highlights = cache.highlights(&metadata, None).unwrap();
    let curve_key = curve.key();
    let highlight_key = highlights.key();
    let mut retained = RetainedBytes::default();
    cache.account(&mut retained);
    let before = retained.bytes();
    curve.account(&mut retained);
    highlights.flags.as_ref().unwrap().account(&mut retained);
    assert_eq!(retained.bytes(), before);
    curve_key.account(&mut retained);
    highlight_key.account(&mut retained);
    // Additional graph-owned key vectors and scalar parameters remain small.
    assert!(retained.bytes() - before < 1024);
}

#[test]
fn setting_dependent_entries_turn_over_without_displacing_photo_constants() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let stage = ordered_blue_repair::Stage::General;
    let constant = cache
        .prepared(&metadata, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
            Ok(blue(stage))
        })
        .unwrap();
    let curve = |cache: &mut Cache, contrast: f64, keep: Keep| {
        let controls = tone::Controls {
            contrast,
            ..Default::default()
        };
        kept_tone(cache, &metadata, &mode(), controls, false, keep).unwrap()
    };
    // An unedited render stores the response the Adaptive basis also uses.
    let basis = curve(&mut cache, 0., Keep::Recent);
    let recent_repair = |cache: &mut Cache, step: u32| {
        cache
            .prepared(&metadata, Key::pod(&step), Keep::Recent, || Ok(blue(stage)))
            .unwrap()
    };
    let repair = recent_repair(&mut cache, 0);
    // A drag asks for the basis and then a new response on every step.
    for step in 1..=5_usize {
        assert!(basis.shares_storage(&curve(&mut cache, 0., Keep::ForPhoto)));
        curve(&mut cache, step as f64 * 0.05, Keep::Recent);
        // The constant, the basis, one recent repair and the recent responses.
        assert_eq!(cache.prepared.len(), 3 + step.min(RECENT_PER_PHOTO));
    }
    // Responses turned over without displacing the other recent type.
    assert!(Arc::ptr_eq(&repair, &recent_repair(&mut cache, 0)));
    let same_constant = cache
        .prepared::<ordered_blue_repair::Prepared>(
            &metadata,
            Key::pod(&(stage as u32)),
            Keep::ForPhoto,
            || panic!("a photo constant was displaced by responses"),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&constant, &same_constant));
    // One key holds one type: another type under the same key is its own entry.
    let table: Arc<Shared<f32>> = cache
        .prepared(&metadata, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
            Ok(vec![1.].into())
        })
        .unwrap();
    assert_eq!(**table, [1.]);
    assert!(Arc::ptr_eq(
        &constant,
        &cache
            .prepared::<ordered_blue_repair::Prepared>(
                &metadata,
                Key::pod(&(stage as u32)),
                Keep::ForPhoto,
                || panic!("another type replaced the entry under its key"),
            )
            .unwrap()
    ));
}

#[test]
fn a_failed_build_stores_nothing() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let key = Key::default();
    let failed: Result<Arc<ordered_blue_repair::Prepared>> =
        cache.prepared(&metadata, key.clone(), Keep::Recent, || {
            Err("invalid input".into())
        });
    assert!(failed.is_err());
    assert!(cache.prepared.is_empty());
    let stage = ordered_blue_repair::Stage::General;
    cache
        .prepared(&metadata, key, Keep::Recent, || Ok(blue(stage)))
        .unwrap();
}

#[test]
fn a_build_that_finishes_second_returns_the_first_stored() {
    let metadata = metadata();
    let mut cache = Cache::default();
    let stage = ordered_blue_repair::Stage::General;
    let key = Key::pod(&(stage as u32));
    // Two renders found nothing and built the same inputs unlocked.
    let first = cache.insert(&metadata, key.clone(), Keep::ForPhoto, blue(stage));
    let second = cache.insert(&metadata, key, Keep::ForPhoto, blue(stage));
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(cache.prepared.len(), 1);
}

#[test]
fn one_photograph_too_many_evicts_only_the_least_recent_photograph() {
    let photos: Vec<_> = (0..PREPARED_SOURCES).map(|_| metadata()).collect();
    let mut cache = Cache::default();
    let stage = ordered_blue_repair::Stage::General;
    let constant = |cache: &mut Cache, photo: &Arc<Metadata>| {
        cache
            .prepared(photo, Key::pod(&(stage as u32)), Keep::ForPhoto, || {
                Ok(blue(stage))
            })
            .unwrap()
    };
    for photo in &photos {
        merrill_tone(&mut cache, photo, &mode(), Default::default(), false).unwrap();
        constant(&mut cache, photo);
    }
    // Renders that stop before the response leave every response older than
    // every constant. The first photograph is used last.
    for photo in photos.iter().rev() {
        constant(&mut cache, photo);
    }
    let extra = metadata();
    constant(&mut cache, &extra);
    assert_eq!(cache.prepared.len(), 2 * (PREPARED_SOURCES - 1) + 1);
    assert!(
        !cache
            .prepared
            .iter()
            .any(|entry| same_metadata(&entry.metadata, photos.last().unwrap())),
        "the least recently used photograph leaves whole"
    );
    for photo in &photos[..PREPARED_SOURCES - 1] {
        assert_eq!(
            cache
                .prepared
                .iter()
                .filter(|entry| same_metadata(&entry.metadata, photo))
                .count(),
            2
        );
    }
}

#[test]
fn alternating_photos_reuse_both_curves_with_bounded_weak_ownership() {
    let photos: Vec<_> = (0..8).map(|_| metadata()).collect();
    let mut cache = Cache::default();
    let adjusted = tone::Controls {
        contrast: 0.25,
        ..Default::default()
    };
    let mut curves = Vec::new();
    for photo in &photos {
        curves.push([
            merrill_tone(&mut cache, photo, &mode(), Default::default(), false).unwrap(),
            merrill_tone(&mut cache, photo, &mode(), adjusted, false).unwrap(),
        ]);
    }
    assert_eq!(cache.prepared.len(), PREPARED_SOURCES * RECENT_PER_PHOTO);
    for (photo, previous) in photos.iter().zip(curves) {
        assert!(previous[0].shares_storage(
            &merrill_tone(&mut cache, photo, &mode(), Default::default(), false).unwrap()
        ));
        assert!(previous[1]
            .shares_storage(&merrill_tone(&mut cache, photo, &mode(), adjusted, false).unwrap()));
        assert_eq!(Arc::strong_count(photo), 1);
    }
    let extra = metadata();
    merrill_tone(&mut cache, &extra, &mode(), Default::default(), false).unwrap();
    // A ninth photograph displaces everything the least recent one held.
    assert_eq!(
        cache.prepared.len(),
        (PREPARED_SOURCES - 1) * RECENT_PER_PHOTO + 1
    );
    assert!(cache.bytes() <= PREPARED_SOURCES * RECENT_PER_PHOTO * (65536 * 4 + 1024));
    drop(photos);
    merrill_tone(&mut cache, &extra, &mode(), adjusted, false).unwrap();
    assert_eq!(cache.prepared.len(), RECENT_PER_PHOTO);
}

#[test]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR with original Merrill files"]
fn gpu_preparation_invalidation_and_native_release_match_fresh_pixels() {
    use crate::{
        image::RenderedImage,
        inspection::Content,
        profile::Profile,
        render::{BaseResponse, NativePhoto, PhotographicMethod, Scale, Settings},
        source::Source,
    };

    fn cached(engine: &Engine, session: &mut NativePhoto, settings: &Settings) -> RenderedImage {
        let mut artifacts = engine
            .render_native_photo(
                session,
                settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let Content::Image(image) = artifacts.remove(0).content else {
            panic!("expected final image");
        };
        *image
    }
    fn compare(
        engine: &Engine,
        session: &mut NativePhoto,
        settings: &Settings,
        label: &str,
    ) -> RenderedImage {
        let image = cached(engine, session, settings);
        let verifier = engine.executor();
        let fresh = verifier
            .render(session.source(), settings, &mut Profile::default())
            .unwrap();
        assert_eq!(image.description(), fresh.description(), "{label}: extent");
        assert_eq!(image.view(), fresh.view(), "{label}: view");
        assert!(
            engine.readback_image(&image).unwrap() == verifier.readback_image(&fresh).unwrap(),
            "{label}: exact pixels"
        );
        image
    }

    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let first = Arc::new(Source::open(root.join("blue-parking-sign.x3f")).unwrap());
    let second = Arc::new(Source::open(root.join("merrill-hazy-coast.x3f")).unwrap());
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(first.clone());
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(8).unwrap();
    settings.reconstruction = Some(Default::default());
    let retained = compare(&engine, &mut session, &settings, "initial");
    let stored_calibration = |white_balance: &str| {
        engine
            .prepared::<calibration::Calibration>(
                &first.metadata,
                calibration::key(white_balance),
                Keep::Recent,
                || panic!("the render stored its calibration"),
            )
            .unwrap()
    };
    let sunlight = stored_calibration("Sunlight");
    let retained_bytes = engine.readback_image(&retained).unwrap();
    settings.exposure = 0.25;
    compare(&engine, &mut session, &settings, "exposure");
    assert!(
        Arc::ptr_eq(&sunlight, &stored_calibration("Sunlight")),
        "an exposure edit reuses the calibration"
    );
    settings.white_balance = first.metadata.lists["WhiteBalanceGains"]
        .names()
        .find(|name| *name != "Sunlight")
        .unwrap()
        .into();
    compare(&engine, &mut session, &settings, "white balance");
    settings.highlight_threshold_ev = Some(-1.);
    compare(&engine, &mut session, &settings, "highlight threshold");
    settings.highlight_restoration = false;
    compare(&engine, &mut session, &settings, "highlights disabled");
    settings.highlight_restoration = true;
    settings.reconstruction.as_mut().unwrap().chroma = 2;
    compare(&engine, &mut session, &settings, "noise");
    settings.tone.contrast = 0.25;
    settings.tone.shadows = 0.2;
    settings.tone.highlights = -0.2;
    compare(&engine, &mut session, &settings, "tone controls");
    settings.color_mode = first.metadata.lists["ColorModeContrastCompensations"]
        .names()
        .find(|name| *name != "Standard")
        .unwrap()
        .into();
    compare(&engine, &mut session, &settings, "color mode");
    settings.photographic.tone_method = PhotographicMethod::Universal;
    settings.photographic.base_response = BaseResponse::Natural;
    compare(&engine, &mut session, &settings, "shared adaptive curve");
    settings.tone.contrast = -0.25;
    compare(
        &engine,
        &mut session,
        &settings,
        "adaptive and changed tone curves",
    );
    // Reduced rendering need not materialize native clipping. Request it
    // explicitly so this release check owns a real native payload.
    let native = engine.clipping_flags(&first.metadata, None).unwrap();
    let native_bytes = native.len() * std::mem::size_of::<u32>();
    assert_eq!(
        native_bytes as u64,
        highlight::clipping_bytes((first.metadata.width * first.metadata.height) as u64)
    );
    let before = engine.cached_preparation_bytes();
    assert!(before >= native_bytes);
    engine.release_native_preparation(&second.metadata);
    assert_eq!(
        engine.cached_preparation_bytes(),
        before,
        "other source release"
    );
    let repair = engine
        .prepared::<camera_repair::Prepared>(
            &first.metadata,
            camera_repair::key(settings.repair.unwrap()),
            Keep::Recent,
            || panic!("the render stored its repair"),
        )
        .unwrap();
    let mut repair_bytes = RetainedBytes::default();
    repair.account(&mut repair_bytes);
    drop(repair);
    engine.release_native_preparation(&first.metadata);
    // The flags leave, and so does the photo's camera repair, which runs
    // before reduction.
    let released = before - engine.cached_preparation_bytes();
    assert!(released >= native_bytes + repair_bytes.bytes());
    compare(
        &engine,
        &mut session,
        &settings,
        "recreated native preparation",
    );
    let selected = color_mode::prepare(&first.metadata, &settings.color_mode).unwrap();
    // Universal tone applies all three controls after the camera curve, so the
    // render asked for the neutral one.
    let rendered_tone = tone::Controls::default();
    let previous_curve = engine
        .prepared::<Shared<f32>>(
            &first.metadata,
            tone::key(&selected, rendered_tone, false),
            Keep::Recent,
            || panic!("the render already prepared this curve"),
        )
        .unwrap();
    let mut other = NativePhoto::new(second);
    compare(
        &engine,
        &mut other,
        &Settings {
            parameters: crate::render::RenderParameters {
                working_scale: Scale::new(8).unwrap(),
                ..Default::default()
            },
            ..Settings::new("Sunlight", "Standard")
        },
        "second source",
    );
    compare(&engine, &mut session, &settings, "return to first source");
    assert!(
        previous_curve.shares_storage(
            &engine
                .prepared::<Shared<f32>>(
                    &first.metadata,
                    tone::key(&selected, rendered_tone, false),
                    Keep::Recent,
                    || panic!("the render already prepared this curve"),
                )
                .unwrap()
        ),
        "alternating Engine reuses first photo's curve"
    );
    engine.clear_preparation();
    assert_eq!(engine.cached_preparation_bytes(), 0);
    compare(
        &engine,
        &mut session,
        &settings,
        "released engine preparation",
    );
    assert!(
        engine.readback_image(&retained).unwrap() == retained_bytes,
        "retained image"
    );
}

#[test]
fn deferred_highlights_keep_small_keys_and_materialize_only_when_needed() {
    let metadata = metadata();
    let description = highlight::deferred(&metadata, Some(-1.)).unwrap();
    assert!(description.flags.is_none());
    let mut retained = RetainedBytes::default();
    description.key().account(&mut retained);
    assert!(retained.bytes() < 1024);
    let mut cache = Cache::default();
    let first = cache
        .materialize_highlights(&metadata, &description)
        .unwrap();
    assert_eq!(
        bytemuck::bytes_of(&first.params),
        bytemuck::bytes_of(&description.params)
    );
    assert!(first.flags.is_some());
    assert!(first.flags.as_ref().unwrap().shares_storage(
        cache
            .materialize_highlights(&metadata, &description)
            .unwrap()
            .flags
            .as_ref()
            .unwrap()
    ));
    let warm = highlight::deferred(&metadata, Some(-1.)).unwrap();
    assert_eq!(description.key(), warm.key());
    assert!(warm.flags.is_none());
    let changed = highlight::deferred(&metadata, Some(-0.5)).unwrap();
    assert_ne!(description.key(), changed.key());
    let next = cache.materialize_highlights(&metadata, &changed).unwrap();
    assert!(first
        .flags
        .as_ref()
        .unwrap()
        .shares_storage(next.flags.as_ref().unwrap()));
    assert_eq!(
        bytemuck::bytes_of(&next.params),
        bytemuck::bytes_of(&highlight::prepare(&metadata, Some(-0.5)).unwrap().params)
    );
}

#[test]
fn clipping_cache_shares_consumers_and_separates_native_and_working_grids() {
    use crate::render::{Scale, WorkingGrid};
    let metadata = metadata();
    let mut cache = Cache::default();
    let native = cache.clipping_flags(&metadata, None).unwrap();
    let grid = WorkingGrid::new(
        [metadata.width as u32, metadata.height as u32],
        Scale::new(4).unwrap(),
        8,
    )
    .unwrap()
    .with_halo(4)
    .unwrap();
    let reduced = cache.clipping_flags(&metadata, Some(grid)).unwrap();
    assert!(!native.shares_storage(&reduced));
    assert_eq!(
        reduced.len() as u64 * 4,
        highlight::clipping_bytes(u64::from(grid.extent[0] * grid.extent[1]))
    );
    let description = highlight::deferred(&metadata, Some(-1.))
        .unwrap()
        .on_grid(Some(grid));
    let restoration = cache
        .materialize_highlights(&metadata, &description)
        .unwrap();
    assert!(reduced.shares_storage(restoration.flags.as_ref().unwrap()));
    // Both grids stay, so moving between detail and overview rebuilds neither.
    let native_again = cache.clipping_flags(&metadata, None).unwrap();
    assert!(native.shares_storage(&native_again));
    // Releasing the native flags leaves the working grid's.
    cache.release::<Shared<u32>>(&metadata, Some(&highlight::clipping_key(None)));
    let stored = cache
        .prepared
        .iter()
        .map(|entry| entry.bytes)
        .collect::<Vec<_>>();
    assert_eq!(stored.len(), 1);
    assert!(stored[0] >= reduced.len() * 4 && stored[0] < reduced.len() * 4 + 1024);
}
