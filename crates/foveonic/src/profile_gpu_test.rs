//! Verifies wall collection performs no timestamp resolutions, omits historical loading and preserves exact original pixels.

use super::*;
use crate::{
    render::{Engine, RenderRequest},
    source::Source,
};

#[test]
#[ignore = "gpu originals"]
fn wall_profile_keeps_original_output_without_timestamp_resolutions_or_historical_loading() {
    let directory = crate::test_originals();
    let source = Source::open(directory.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let settings = RenderRequest::new("Sunlight", "Standard");
    let original = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    let expected = engine.readback_image(&original).unwrap();
    let before = engine.gpu_activity();
    let mut profile = Profile::new(Mode::Wall);
    let measured = engine.render(&source, &settings, &mut profile).unwrap();
    let activity = engine.gpu_activity().since(before);
    assert_eq!(activity.timestamp_resolves, 0);
    assert_eq!(activity.readbacks, 0);
    assert!(profile.gpu.is_empty());
    assert!(profile.nodes.iter().any(|node| node.executed));
    assert!(profile
        .nodes
        .iter()
        .all(|node| node.gpu_start == node.gpu_end));
    assert!(profile
        .nodes
        .iter()
        .flat_map(|node| &node.outputs)
        .all(|output| !output.requested_for_execution
            || (output.required && !output.cached_available)));
    assert!(profile.host.iter().any(|t| t.stage == "prepare tone curve"));
    assert!(!profile
        .host
        .iter()
        .any(|t| t.stage == "file read" || t.stage == "X3F decode wall"));
    assert_eq!(engine.readback_image(&measured).unwrap(), expected);
    let before = engine.gpu_activity();
    let mut view_profile = Profile::new(Mode::Wall);
    let texture = engine
        .view_texture(&measured, Some([64, 96]), &mut view_profile)
        .unwrap();
    assert_eq!(texture.description().extent, [64, 96]);
    assert_eq!(engine.gpu_activity().since(before).timestamp_resolves, 0);
    assert!(view_profile.gpu.is_empty());
    assert!(view_profile
        .host
        .iter()
        .any(|t| t.stage == "submit view texture"));
}

#[test]
#[ignore = "gpu originals"]
fn node_observations_distinguish_executed_cached_and_pruned_outputs() {
    let directory = crate::test_originals();
    let source = Source::open(directory.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let settings = RenderRequest::new("Sunlight", "Standard");
    let mut session = crate::interactive::NativePhoto::new(source);
    let mut off = Profile::default();
    engine
        .render_native_photo(&mut session, &settings, &["final"], || false, &mut off)
        .unwrap()
        .unwrap();
    assert!(off.nodes.is_empty());
    assert!(off.graphs.is_empty());
    let readers: Vec<_> = session
        .cache
        .buffers()
        .map(|buffer| (buffer.identity(), buffer.readers()))
        .collect();
    let checkpoint = session.checkpoints();
    assert!(!checkpoint.entries.is_empty());
    let versions: std::collections::HashSet<_> = checkpoint
        .versions
        .iter()
        .map(|version| version.version)
        .collect();
    assert!(checkpoint
        .entries
        .iter()
        .all(|entry| versions.contains(&entry.version)));
    assert!(checkpoint.versions.iter().all(|version| version
        .parents
        .iter()
        .all(|parent| versions.contains(parent))));
    assert_eq!(
        readers,
        session
            .cache
            .buffers()
            .map(|buffer| (buffer.identity(), buffer.readers()))
            .collect::<Vec<_>>(),
        "checkpoint snapshots must not retain GPU readers"
    );
    let mut wall = Profile::new(Mode::Wall);
    engine
        .render_native_photo(&mut session, &settings, &["final"], || false, &mut wall)
        .unwrap()
        .unwrap();
    assert!(wall
        .nodes
        .iter()
        .flat_map(|node| &node.outputs)
        .any(|output| output.required
            && output.cached_available
            && !output.requested_for_execution));
    assert!(wall
        .nodes
        .iter()
        .flat_map(|node| &node.outputs)
        .any(|output| output.cached_available && output.resource.is_some()));
    assert!(!wall.graphs.is_empty());
    for node in &wall.nodes {
        let graph = wall
            .graphs
            .iter()
            .find(|graph| graph.id == node.graph_id)
            .unwrap();
        for output in &node.outputs {
            assert_eq!(graph.outputs[output.id].name, output.name);
        }
        for memory in [
            node.memory_before,
            node.memory_after_publication,
            node.memory_after_retirement,
        ] {
            assert!(memory.union_bytes >= memory.graph_bytes.max(memory.cache_bytes));
            assert!(memory.union_bytes <= memory.graph_bytes + memory.cache_bytes);
        }
    }
    assert!(wall
        .nodes
        .iter()
        .flat_map(|node| &node.outputs)
        .any(|output| !output.required && !output.requested_for_execution));
    assert!(wall
        .nodes
        .iter()
        .filter(|node| !node.executed)
        .all(|node| node.activity.is_none() && node.host_milliseconds.is_none()));
}

#[test]
#[ignore = "gpu originals"]
fn gpu_profile_attaches_dispatches_to_the_node_that_submitted_them() {
    let directory = crate::test_originals();
    let source = Source::open(directory.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    assert!(
        engine
            .device()
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY),
        "this ignored test requires GPU timestamp-query support"
    );
    let mut profile = Profile::new(Mode::Gpu);
    engine
        .render(
            &source,
            &RenderRequest::new("Sunlight", "Standard"),
            &mut profile,
        )
        .unwrap();
    let node = profile
        .nodes
        .iter()
        .find(|node| node.operation == "Color" && node.executed)
        .unwrap();
    let start = node.gpu_start;
    let end = node.gpu_end;
    assert_eq!(end - start, 1);
    assert_eq!(
        profile.gpu[start].stage,
        crate::gpu::shader::color::matrix::MAIN.label()
    );
    for node in &profile.nodes {
        assert!(node.gpu_start <= node.gpu_end && node.gpu_end <= profile.gpu.len());
        assert_eq!(
            (node.gpu_end - node.gpu_start) as u64,
            node.activity.map_or(0, |a| a.dispatches),
            "{}",
            node.operation
        );
    }
    assert!(profile.gpu.iter().all(|pass| pass.milliseconds.is_some()));
    let mut combined = Profile::new(Mode::Gpu);
    engine
        .render(
            &source,
            &RenderRequest::new("Sunlight", "Standard"),
            &mut combined,
        )
        .unwrap();
    let offset = combined.gpu.len();
    let first_node = combined.nodes.len();
    combined.append(profile);
    let color = combined.nodes[first_node..]
        .iter()
        .find(|node| node.operation == "Color" && node.executed)
        .unwrap();
    assert_eq!(color.gpu_start..color.gpu_end, start + offset..end + offset);
}

#[test]
#[ignore = "gpu originals"]
fn session_node_phases_preserve_work_and_exact_pixels() {
    let directory = crate::test_originals();
    let source =
        std::sync::Arc::new(Source::open(directory.join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::new().unwrap();
    let mut outputs = Vec::new();
    let mut activities = Vec::new();
    for mode in [Mode::Off, Mode::Wall, Mode::Gpu] {
        let engine = engine.executor(crate::priority::Priority::Viewport);
        let mut session = crate::interactive::NativePhoto::new(source.clone());
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.working_scale = crate::render::Scale::new(8).unwrap();
        engine
            .render_native_photo(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        settings.recipe.exposure = 0.25;
        let before = engine.gpu_activity();
        let mut profile = Profile::new(mode);
        let mut artifacts = engine
            .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
            .unwrap()
            .unwrap();
        let activity = engine.gpu_activity().since(before);
        activities.push((
            activity.dispatches,
            activity.submissions,
            activity.readbacks,
            activity.readback_bytes,
            activity.device_copy_bytes,
        ));
        let crate::inspection::Content::Image(image) = artifacts.pop().unwrap().content else {
            panic!("image expected")
        };
        outputs.push(engine.readback_image(&image).unwrap());
        if mode == Mode::Off {
            assert!(profile.nodes.is_empty() && profile.host.is_empty());
        } else {
            let executed: Vec<_> = profile.nodes.iter().filter(|n| n.executed).collect();
            assert!(!executed.is_empty());
            for node in &executed {
                let sum = node.host_milliseconds.unwrap()
                    + node.publication_ms.unwrap()
                    + node.completion_wait_ms.unwrap()
                    + node.retirement_ms.unwrap();
                assert!(node.total_ms.unwrap() >= sum, "{node:?}");
            }
            assert!(executed
                .windows(2)
                .all(|pair| pair[0].started_ms + pair[0].total_ms.unwrap() <= pair[1].started_ms));
            assert_eq!(
                executed.len(),
                profile
                    .host
                    .iter()
                    .filter(|t| t.stage == crate::render::execute::TICK_WAIT_STAGE)
                    .count()
            );
            assert!(profile
                .nodes
                .iter()
                .filter(|n| !n.executed)
                .all(|n| n.total_ms.is_none() && n.completion_wait_ms.is_none()));
        }
    }
    assert_eq!(activities[0], activities[1]);
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0], outputs[2]);
    assert_eq!(activities[0], activities[2]);
}

#[test]
#[ignore = "gpu originals"]
fn native_checkpoint_capture_preserves_warm_edit_work_and_pixels() {
    use crate::{diagnostics, inspection::Content, render::NativePhoto};
    use std::sync::Arc;
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let source = Arc::new(Source::open(&path).unwrap());
    let engine = Engine::new().unwrap();
    let mut base = RenderRequest::new("Sunlight", "Standard");
    base.recipe.photographic.tone_method = crate::render::PhotographicMethod::Universal;
    base.recipe.photographic.base_response = crate::render::BaseResponse::Natural;
    crate::render::family_of(&source.metadata)
        .unwrap()
        .apply_capture_defaults(&mut base.recipe, &source.metadata.record)
        .unwrap();
    let mut exposure = base.clone();
    exposure.recipe.exposure = 0.25;
    let mut detail = exposure.clone();
    detail.recipe.reconstruction.as_mut().unwrap().texture.fine = 1.3;
    let warm = || {
        let mut session = NativePhoto::new(source.clone());
        for settings in [&base, &exposure] {
            engine
                .render_native_photo(
                    &mut session,
                    settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
        }
        engine
            .device()
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        session
    };
    let mut baseline = warm();
    let before = engine.gpu_activity();
    let mut artifacts = engine
        .render_native_photo(
            &mut baseline,
            &detail,
            &["final"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    engine
        .device()
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    let expected_activity = engine.gpu_activity().since(before);
    let Content::Image(image) = artifacts.remove(0).content else {
        panic!("expected image")
    };
    let expected = engine.readback_image(&image).unwrap();
    drop(image);
    drop(baseline);

    let mut session = warm();
    let temporary = tempfile::tempdir().unwrap();
    let directory = std::env::var_os("FOVEONIC_CHECKPOINT_TRACE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary.path().join("capture"));
    let recorder = diagnostics::Recorder::new();
    recorder
        .start(diagnostics::CaptureConfig::default())
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    let _context = diagnostics::enter(diagnostics::Context {
        task: 77,
        revision: 3,
        photo: diagnostics::photo_id(&path),
        purpose: "current",
        node: None,
    });
    let before = engine.gpu_activity();
    let mut profile = Profile::default();
    let mut artifacts = engine
        .render_native_photo(&mut session, &detail, &["final"], || false, &mut profile)
        .unwrap()
        .unwrap();
    engine
        .device()
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    assert_eq!(
        serde_json::to_value(engine.gpu_activity().since(before)).unwrap(),
        serde_json::to_value(expected_activity).unwrap()
    );
    assert!(profile.nodes.is_empty() && profile.graphs.is_empty());
    let Content::Image(image) = artifacts.remove(0).content else {
        panic!("expected image")
    };
    let saved = recorder.stop_save(directory, serde_json::json!({"fixture":"blue-parking-sign.x3f","workload":"warm-exposure-to-detail"})).unwrap().recv().unwrap().unwrap();
    assert!(saved.trace_bytes > 0);
    assert_eq!(engine.readback_image(&image).unwrap(), expected);
}

#[test]
#[ignore = "gpu originals"]
fn recorded_color_field_batches_share_timings_with_the_headless_profile() {
    use crate::diagnostics::{self, CaptureConfig, Recorder};
    let path = crate::test_originals().join("sunlit-red-flower.x3f");
    let source = Source::open(&path).unwrap();
    let engine = Engine::new().unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.highlight_mode = crate::render::HighlightMode::ColorField;

    let recorder = Recorder::new();
    recorder
        .start(CaptureConfig {
            mode: Mode::Gpu,
            ..Default::default()
        })
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    let _context = diagnostics::enter(diagnostics::Context {
        task: 7,
        revision: 11,
        photo: diagnostics::photo_id(&path),
        purpose: "current",
        node: None,
    });
    let mut profile = Profile::new(Mode::Gpu);
    let before = engine.gpu_activity();
    engine
        .render_artifacts(&source, &settings, &["highlight.layers"], &mut profile)
        .unwrap();
    let activity = engine.gpu_activity().since(before);
    let temporary = tempfile::tempdir().unwrap();
    let directory = std::env::var_os("FOVEONIC_BATCH_TRACE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary.path().join("capture"));
    let saved = recorder
        .stop_save(
            directory,
            serde_json::json!({"fixture":"sunlit-red-flower.x3f","profile":profile.gpu}),
        )
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    assert!(saved.trace_bytes > 0);
    assert_eq!(profile.gpu.len() as u64, activity.dispatches);
    assert!(profile.gpu.iter().any(|pass| pass.dispatch > 0));
    assert!(profile.gpu.iter().all(|pass| pass.milliseconds.is_some()));
    for batch in profile.gpu.chunk_by(|a, b| a.submission == b.submission) {
        for (index, pass) in batch.iter().enumerate() {
            assert_eq!(pass.dispatch, index);
            assert!(pass.clock_id > 0 && pass.submission > 0);
        }
    }
    assert_eq!(
        profile
            .nodes
            .iter()
            .filter_map(|node| node.activity)
            .map(|a| a.timestamp_resolves)
            .sum::<u64>(),
        activity.timestamp_resolves
    );
}
