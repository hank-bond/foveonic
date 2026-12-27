//! Compares completed Smart transitions and regional-first feedback in matched sessions.

#[path = "../src/options.rs"]
#[allow(dead_code)]
mod options;

use foveonic::{
    image::{ImageTexture, RenderedImage},
    inspection::Content,
    profile::{GpuActivity, Mode, Profile},
    render::{Engine, NativePhoto, RenderRequest, Scale},
    source::{Result, Source},
};
use serde::Serialize;
use std::{path::PathBuf, sync::Arc};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

fn epoch_millis() -> Result<u128> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())
}

#[derive(Serialize)]
struct Completed {
    milliseconds: f64,
    extent: [u32; 2],
    actual_region: Option<[u32; 4]>,
    session_checkpoint_gpu_bytes: u64,
    image_reference_bytes: u64,
    texture_reference_bytes: u64,
    activity: GpuActivity,
    profile: Profile,
}

/// Camera defaults with the fixed choices the measurements compare across photographs.
fn fixed_choice_settings(source: &Source) -> Result<RenderRequest> {
    let mut settings = foveonic::render::camera_settings(&source.metadata.record, None)?;
    settings.white_balance = "Sunlight".into();
    settings.color_mode = "Standard".into();
    Ok(settings.into_request())
}
fn completed(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    mode: Mode,
) -> Result<(Completed, ImageTexture)> {
    let (measurement, texture, _) = completed_image(engine, session, settings, mode)?;
    Ok((measurement, texture))
}
fn route(
    engine: &Engine,
    source: Arc<Source>,
    initial_settings: &RenderRequest,
    progressive: bool,
    separate_overview_session: bool,
    mode: Mode,
) -> Result<serde_json::Value> {
    let mut settings = initial_settings.clone();
    let mut overview_session = NativePhoto::new(source.clone());
    settings.parameters.working_scale = Scale::new(2).unwrap();
    let (overview, _overview_texture, _overview_image) =
        completed_image(engine, &mut overview_session, &settings, Mode::Off)?;
    // Keep the reduced owner alive while native detail uses an independent cache,
    // matching the app's split owners without reopening or decoding the source.
    let mut native_session = separate_overview_session.then(|| NativePhoto::new(source));
    let session = native_session.as_mut().unwrap_or(&mut overview_session);
    let [width, height] = overview.extent.map(|v| v * 2);
    // Match the central 200% viewport in the native landscape smoke, including overscan.
    let tile = [992.min(width), 1002.min(height)];
    settings.parameters.working_scale = Scale::NATIVE;
    if progressive {
        let x = (width - tile[0]) / 2;
        let y = (height - tile[1]) / 2;
        settings.parameters.preview_region = Some([x, y, x + tile[0], y + tile[1]]);
        let (detail, _detail_texture, _detail_image) =
            completed_image(engine, session, &settings, mode)?;
        settings.parameters.preview_region = None;
        let (full, _full_texture, _full_image) = completed_image(engine, session, &settings, mode)?;
        Ok(
            serde_json::json!({"route":"detail-first", "overview":overview, "first_detail":detail, "full_continuation":full, "total_full_ms":detail.milliseconds + full.milliseconds}),
        )
    } else {
        let (full, _full_texture, _full_image) = completed_image(engine, session, &settings, mode)?;
        Ok(serde_json::json!({"route":"direct-full", "overview":overview, "full":full}))
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let source_path = PathBuf::from(
        args.next()
            .ok_or("usage: profile_smart_preview ORIGINAL.x3f REPORT.json [--region-first [fresh|exposure|noise] | --direct-only | --full-edit exposure|noise | --warm-edits] [--region-only (with --warm-edits)] [--separate-overview-session] [--settings-snapshot FILE] [--fractions LIST] [--repeats N] [--benchmark-off] [--diagnostic wall|gpu | --diagnostic-only wall|gpu] [-- RENDER_OPTIONS]")?,
    );
    let destination = PathBuf::from(args.next().ok_or("missing report destination")?);
    if destination.exists() {
        return Err("report destination must be new".into());
    }
    let rest: Vec<_> = args.collect();
    let split = rest
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(rest.len());
    let (runner, controls) = rest.split_at(split);
    let controls = if split < rest.len() {
        &controls[1..]
    } else {
        controls
    };
    let mut diagnostic = None;
    let mut diagnostic_only = false;
    let mut benchmark_off = false;
    let mut full_edit: Option<String> = None;
    let mut region_mode = false;
    let mut direct_only = false;
    let mut separate_overview_session = false;
    let mut warm_edits = false;
    let mut region_only = false;
    let mut settings_snapshot = None;
    let mut scenario = "fresh";
    let mut repeats = 5usize;
    let mut repeats_set = false;
    let mut fractions = vec![0.25, 0.5, 0.75];
    let mut fractions_set = false;
    let mut runner = runner.iter().peekable();
    while let Some(arg) = runner.next() {
        match arg.to_str() {
            Some("--direct-only") => direct_only = true,
            Some("--separate-overview-session") => separate_overview_session = true,
            Some("--warm-edits") => warm_edits = true,
            Some("--region-only") => region_only = true,
            Some("--settings-snapshot") => {
                settings_snapshot = Some(PathBuf::from(
                    runner.next().ok_or("missing settings snapshot")?,
                ))
            }
            Some("--benchmark-off") => benchmark_off = true,
            Some("--full-edit") => {
                if full_edit.is_some() {
                    return Err("specify only one Full edit".into());
                }
                let edit = runner
                    .next()
                    .and_then(|v| v.to_str())
                    .ok_or("missing Full edit")?;
                if !["exposure", "noise"].contains(&edit) {
                    return Err("Full edit must be exposure or noise".into());
                }
                full_edit = Some(edit.to_owned());
            }
            Some("--diagnostic" | "--diagnostic-only") => {
                if diagnostic.is_some() {
                    return Err("specify only one diagnostic mode".into());
                }
                diagnostic_only = arg == "--diagnostic-only";
                let mode = runner
                    .next()
                    .and_then(|v| v.to_str())
                    .ok_or("missing diagnostic mode")?
                    .parse::<Mode>()?;
                if mode == Mode::Off {
                    return Err("diagnostic mode must be wall or gpu".into());
                }
                diagnostic = Some(mode);
            }
            Some("--region-first") => {
                region_mode = true;
                if let Some(value) = runner.peek().and_then(|v| v.to_str()) {
                    if ["fresh", "exposure", "noise"].contains(&value) {
                        scenario = value;
                        runner.next();
                    }
                }
            }
            Some("--repeats") => {
                repeats_set = true;
                repeats = runner
                    .next()
                    .and_then(|v| v.to_str())
                    .ok_or("missing repeats")?
                    .parse()?;
                if repeats == 0 {
                    return Err("repeats must be positive".into());
                }
            }
            Some("--fractions") => {
                fractions_set = true;
                fractions = runner
                    .next()
                    .and_then(|v| v.to_str())
                    .ok_or("missing fractions")?
                    .split(',')
                    .map(str::parse)
                    .collect::<std::result::Result<Vec<f64>, _>>()?;
                if fractions.is_empty()
                    || fractions
                        .iter()
                        .any(|v| !v.is_finite() || *v <= 0. || *v > 1.)
                {
                    return Err("fractions must be within (0, 1]".into());
                }
            }
            _ => return Err("invalid Smart profiler arguments".into()),
        }
    }
    if full_edit.is_some()
        && (region_mode || direct_only || fractions_set || (repeats_set && !benchmark_off))
    {
        return Err(
            "Full edit cannot be combined with region-first, direct-only, fractions, or repeats"
                .into(),
        );
    }
    if benchmark_off && (full_edit.as_deref() != Some("exposure") || diagnostic_only) {
        return Err(
            "benchmark-off requires Full exposure edit and cannot be diagnostic-only".into(),
        );
    }
    if full_edit.is_some() && !benchmark_off && (!diagnostic_only || diagnostic.is_none()) {
        return Err("Full edit requires diagnostic-only wall or gpu, or benchmark-off".into());
    }
    if diagnostic.is_some() && !region_mode && full_edit.is_none() {
        return Err("diagnostic requires region-first or Full edit".into());
    }
    if fractions_set && !region_mode {
        return Err("fractions require region-first".into());
    }
    if direct_only && region_mode {
        return Err("direct-only cannot be combined with region-first".into());
    }
    if warm_edits
        && (direct_only
            || region_mode
            || fractions_set
            || full_edit.is_some()
            || benchmark_off
            || diagnostic.is_some())
    {
        return Err(
            "warm-edits cannot be combined with other routes, fractions, or diagnostic options"
                .into(),
        );
    }
    if region_only && !warm_edits {
        return Err("region-only requires warm-edits".into());
    }
    if separate_overview_session && (warm_edits || region_mode || full_edit.is_some()) {
        return Err(
            "separate-overview-session requires the Fast-to-native transition route".into(),
        );
    }
    let source = Arc::new(Source::open(&source_path)?);
    let settings = if let Some(path) = settings_snapshot {
        if !controls.is_empty() {
            return Err("settings snapshot cannot be combined with render options".into());
        }
        let snapshot: foveonic::profile::RenderSettingsSnapshot =
            serde_json::from_slice(&std::fs::read(path)?)?;
        snapshot.into_settings()
    } else if controls.is_empty() {
        fixed_choice_settings(&source)?
    } else {
        let controls = options::parse(controls)?;
        if !controls.paths.is_empty() {
            return Err("Smart controls must not include paths".into());
        }
        let base = fixed_choice_settings(&source)?;
        let (settings, skipped) = foveonic::render::controls::apply(
            &controls.entries,
            &base.recipe,
            &source.metadata.record,
        );
        // A case must measure the recipe it names.
        if let Some(kept) = skipped.iter().find(|skipped| skipped.why.reported()) {
            return Err(format!("the photo did not take {kept}").into());
        }
        settings.into_request()
    };
    if full_edit.is_none() && !direct_only && !settings.regional_preview_available(&source.metadata)
    {
        return Err("this camera recipe does not support regional Smart preview".into());
    }
    let engine = Engine::new()?;
    diagnostic
        .unwrap_or(Mode::Off)
        .check_gpu_features(engine.device().features())?;
    if warm_edits {
        return warm_edit_benchmark(
            &engine,
            source,
            source_path,
            destination,
            settings,
            repeats,
            region_only,
        );
    }
    if let Some(edit) = full_edit {
        if benchmark_off {
            let off = full_edit_sequence(&engine, source.clone(), &settings, repeats, Mode::Off)?;
            let diagnostic_runs = if let Some(mode) = diagnostic {
                Some(full_edit_sequence(
                    &engine, source, &settings, repeats, mode,
                )?)
            } else {
                None
            };
            let report = serde_json::json!({"source":source_path,"adapter":engine.adapter_name(),"scenario":edit,"initial_settings":settings.recipe,"timing":"completed Full-to-Full render and view; source decode excluded; profiling off","warmup_edits":2,"runs":off,"diagnostic_mode":diagnostic,"diagnostic_runs":diagnostic_runs,"diagnostic_note":"separate instrumented session; durations are not baseline timings"});
            std::fs::write(destination, serde_json::to_vec_pretty(&report)?)?;
            return Ok(());
        }
        let mut session = NativePhoto::new(source);
        let mut edited_settings = settings.clone();
        edited_settings.parameters.working_scale = Scale::NATIVE;
        edited_settings.parameters.preview_region = None;
        let (initial, _initial_texture) =
            completed(&engine, &mut session, &edited_settings, Mode::Off)?;
        apply_edit(&mut edited_settings, &edit);
        let (edited, _edited_texture) =
            completed(&engine, &mut session, &edited_settings, diagnostic.unwrap())?;
        let report = serde_json::json!({"source":source_path, "adapter":engine.adapter_name(), "scenario":edit, "initial_settings":settings.recipe, "requested_settings":edited_settings.recipe, "diagnostic_only":true, "diagnostic_note":"Full-to-Full session edit; instrumented durations are not baseline timings", "initial":initial, "edited":edited});
        std::fs::write(destination, serde_json::to_vec_pretty(&report)?)?;
        return Ok(());
    }
    if region_mode {
        return region_benchmark(
            &engine,
            source,
            source_path,
            destination,
            scenario,
            &settings,
            repeats,
            &fractions,
            diagnostic,
            diagnostic_only,
        );
    }
    let mut runs = Vec::new();
    // Discard one warmup pair. Alternate route order to reduce ordering bias.
    for round in 0..=repeats {
        let routes: &[bool] = if direct_only {
            &[false]
        } else if round % 2 == 0 {
            &[false, true]
        } else {
            &[true, false]
        };
        for &progressive in routes {
            let start_epoch_ms = epoch_millis()?;
            let result = route(
                &engine,
                source.clone(),
                &settings,
                progressive,
                separate_overview_session,
                Mode::Off,
            )?;
            let end_epoch_ms = epoch_millis()?;
            eprintln!("round {round}: {}", result);
            runs.push(serde_json::json!({"warmup":round == 0, "round":round, "start_epoch_ms":start_epoch_ms, "end_epoch_ms":end_epoch_ms, "result":result}));
        }
    }
    let mut diagnostics = vec![route(
        &engine,
        source.clone(),
        &settings,
        false,
        separate_overview_session,
        Mode::Gpu,
    )?];
    if !direct_only {
        diagnostics.push(route(
            &engine,
            source,
            &settings,
            true,
            separate_overview_session,
            Mode::Gpu,
        )?);
    }
    let report = serde_json::json!({"source":source_path, "adapter":engine.adapter_name(), "settings":settings.recipe,"processing_quality":settings.parameters.processing_quality, "separate_overview_session":separate_overview_session, "timing":if direct_only { "completed render and view preparation, source decode excluded, one warmup trial" } else { "completed render and view preparation, source decode excluded, alternating matched-session trials, one warmup pair" }, "timestamp_scope":"whole route, including prior overview and any verification", "runs":runs, "gpu_diagnostics":diagnostics});
    std::fs::write(destination, serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn warm_edit_benchmark(
    engine: &Engine,
    source: Arc<Source>,
    source_path: PathBuf,
    destination: PathBuf,
    mut settings: RenderRequest,
    repeats: usize,
    region_only: bool,
) -> Result<()> {
    let initial = settings.clone();
    let native_extent = source.metadata.record.extent.shown();
    let mut session = NativePhoto::new(source);
    settings.parameters.working_scale = Scale::new(2).unwrap();
    let overview = region_completed(engine, &mut session, &settings, Mode::Off)?;
    let window = initial
        .recipe
        .crop
        .pixels(initial.recipe.rotation.extent(native_extent));
    let extent = [window[2] - window[0], window[3] - window[1]];
    let size = [992.min(extent[0]), 1002.min(extent[1])];
    let origin = [
        window[0] + (extent[0] - size[0]) / 2,
        window[1] + (extent[1] - size[1]) / 2,
    ];
    let region = Some([
        origin[0],
        origin[1],
        origin[0] + size[0],
        origin[1] + size[1],
    ]);
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.preview_region = region;
    let mut detail = region_completed(engine, &mut session, &settings, Mode::Off)?;
    if detail.0.actual_region != region {
        return Err("warm regional benchmark fell back to Whole processing".into());
    }
    settings.parameters.preview_region = None;
    let mut full = if region_only {
        None
    } else {
        Some(region_completed(
            engine,
            &mut session,
            &settings,
            Mode::Off,
        )?)
    };
    let mut runs = Vec::new();
    for round in 0..repeats + if region_only { 2 } else { 0 } {
        settings.recipe.exposure = initial.recipe.exposure
            + if region_only {
                if round % 2 == 0 {
                    0.5
                } else {
                    0.
                }
            } else {
                (round + 1) as f32 * 0.1
            };
        let started = Instant::now();
        settings.parameters.preview_region = region;
        detail = region_completed(engine, &mut session, &settings, Mode::Off)?;
        settings.parameters.preview_region = None;
        full = if region_only {
            None
        } else {
            Some(region_completed(
                engine,
                &mut session,
                &settings,
                Mode::Off,
            )?)
        };
        let total_ms = started.elapsed().as_secs_f64() * 1000.;
        eprintln!(
            "warm edit {round}: slice {:.1} ms, Full {:.1} ms, total {total_ms:.1} ms",
            detail.0.milliseconds,
            full.as_ref().map_or(0., |full| full.0.milliseconds)
        );
        runs.push(serde_json::json!({"round":round, "warmup":region_only && round < 2, "exposure":settings.recipe.exposure, "slice":detail.0, "full":full.as_ref().map(|full| &full.0), "total_ms":total_ms, "cached_bytes":session.cached_bytes()}));
    }
    settings.recipe.exposure += 0.1;
    settings.parameters.preview_region = region;
    let diagnostic_slice = completed(engine, &mut session, &settings, Mode::Wall)?;
    settings.parameters.preview_region = None;
    let diagnostic_full = if region_only {
        None
    } else {
        Some(completed(engine, &mut session, &settings, Mode::Wall)?)
    };
    // Retain both displayed artifacts through the complete handoff.
    drop((overview, detail, full));
    let report = serde_json::json!({"source":source_path, "adapter":engine.adapter_name(), "settings":initial.recipe, "region":region, "whole_continuation":!region_only, "timing":"completed warm regional edits with optional Full continuation and view preparation; source decode and priming excluded; previous displayed artifacts retained; no scopes or physical presentation", "runs":runs, "wall_diagnostics":{"slice":diagnostic_slice.0,"full":diagnostic_full.as_ref().map(|full| &full.0)}});
    std::fs::write(destination, serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}

// Keep the previous image and view alive until the next edit completes.
fn full_edit_sequence(
    engine: &Engine,
    source: Arc<Source>,
    settings: &RenderRequest,
    repeats: usize,
    mode: Mode,
) -> Result<Vec<serde_json::Value>> {
    let mut session = NativePhoto::new(source);
    let mut current = settings.clone();
    current.parameters.working_scale = Scale::NATIVE;
    current.parameters.preview_region = None;
    let base_exposure = current.recipe.exposure;
    let (_, mut texture, mut image) = region_completed(engine, &mut session, &current, Mode::Off)?;
    let mut runs = Vec::new();
    for index in 0..repeats + 2 {
        current.recipe.exposure = base_exposure + if index % 2 == 0 { 0.5 } else { 0. };
        let start_epoch_ms = epoch_millis()?;
        let (result, next_texture, next_image) =
            region_completed(engine, &mut session, &current, mode)?;
        let end_epoch_ms = epoch_millis()?;
        runs.push(serde_json::json!({"warmup":index < 2,"index":index,"exposure":current.recipe.exposure,"start_epoch_ms":start_epoch_ms,"end_epoch_ms":end_epoch_ms,"result":result}));
        (texture, image) = (next_texture, next_image);
    }
    drop((texture, image));
    Ok(runs)
}

// The image and texture stay alive through continuation, matching foreground ownership.
fn region_completed(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    mode: Mode,
) -> Result<(Completed, ImageTexture, RenderedImage)> {
    completed_image(engine, session, settings, mode)
}

fn completed_image(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    mode: Mode,
) -> Result<(Completed, ImageTexture, RenderedImage)> {
    let started = Instant::now();
    let before = engine.gpu_activity();
    let mut profile = Profile::new(mode);
    let mut artifacts = engine
        .render_native_photo(session, settings, &["final"], || false, &mut profile)?
        .ok_or("render superseded")?;
    let Content::Image(image) = artifacts.pop().ok_or("missing image")?.content else {
        return Err("image expected".into());
    };
    let texture = engine.display_texture(&image, None, &mut profile)?;
    engine
        .device()
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    let milliseconds = started.elapsed().as_secs_f64() * 1000.;
    // Logical retained/reference bytes, not peak residency. The image may also
    // be a cached checkpoint, so these owners must not simply be added together.
    Ok((
        Completed {
            milliseconds,
            session_checkpoint_gpu_bytes: session.cached_bytes(),
            image_reference_bytes: image.description().byte_len(),
            texture_reference_bytes: texture.description().byte_len(),
            extent: texture.description().extent,
            actual_region: image.settings().parameters.preview_region,
            activity: engine.gpu_activity().since(before),
            profile,
        },
        texture,
        *image,
    ))
}

#[allow(clippy::too_many_arguments)]
fn region_route(
    engine: &Engine,
    source: Arc<Source>,
    fraction: f64,
    extent: [u32; 2],
    region_first: bool,
    verify: bool,
    full_baseline: &[u8],
    scenario: &str,
    initial_settings: &RenderRequest,
    mode: Mode,
) -> Result<serde_json::Value> {
    let mut settings = initial_settings.clone();
    let size = extent.map(|v| ((f64::from(v) * fraction).round() as u32).max(1));
    let origin = [(extent[0] - size[0]) / 2, (extent[1] - size[1]) / 2];
    let rect = [
        origin[0],
        origin[1],
        origin[0] + size[0],
        origin[1] + size[1],
    ];
    let mut session = NativePhoto::new(source);
    let _previous = if scenario == "fresh" {
        None
    } else {
        Some(region_completed(
            engine,
            &mut session,
            &settings,
            Mode::Off,
        )?)
    };
    apply_edit(&mut settings, scenario);
    settings.parameters.working_scale = if region_first {
        Scale::NATIVE
    } else {
        Scale::new(2).unwrap()
    };
    settings.parameters.preview_region = region_first.then_some(rect);
    let (first, _first_texture, first_image) =
        region_completed(engine, &mut session, &settings, mode)?;
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.preview_region = Some(rect);
    let detail = if region_first {
        None
    } else {
        Some(region_completed(engine, &mut session, &settings, mode)?)
    };
    settings.parameters.preview_region = None;
    let (full, _full_texture, full_image) =
        region_completed(engine, &mut session, &settings, mode)?;
    if verify {
        if engine.readback_image(&full_image)? != full_baseline {
            return Err("Full continuation differs from independent Full".into());
        }
        let detail_image = detail.as_ref().map_or(&first_image, |(_, _, image)| image);
        verify_region(engine, detail_image, &full_image, rect)?;
    }
    let detail_ms = detail
        .as_ref()
        .map_or(0., |(completed, _, _)| completed.milliseconds);
    let total_full_ms = first.milliseconds + detail_ms + full.milliseconds;
    let first_full_detail_ms = first.milliseconds + detail_ms;
    Ok(
        serde_json::json!({"route": if region_first {"region-first"} else {"fast-first"}, "viewport_fraction_per_axis":fraction, "rect":rect, "first_full_detail_ms":first_full_detail_ms, "first":first, "detail":detail.as_ref().map(|(completed, _, _)| completed), "full_continuation":full, "total_full_ms":total_full_ms, "exact_checked":verify}),
    )
}

fn verify_region(
    engine: &Engine,
    region: &RenderedImage,
    full: &RenderedImage,
    rect: [u32; 4],
) -> Result<()> {
    let cv = region.view();
    let fv = full.uncropped_view();
    let [cl, ct, cr, cb] = cv.crop;
    let [l, t, r, b] = fv.crop;
    let [x0, y0, x1, y1] = rect;
    // The same oriented-to-physical mapping used by the crop and regional recipes.
    let [fl, ft, fr, fb] = match fv.rotation {
        0 => [l + x0, t + y0, l + x1, t + y1],
        90 => [l + y0, b - x1, l + y1, b - x0],
        180 => [r - x1, b - y1, r - x0, b - y0],
        270 => [r - y1, t + x0, r - y0, t + x1],
        _ => return Err("unexpected rotation".into()),
    };
    if cv.rotation != fv.rotation
        || cv.extent != [x1 - x0, y1 - y0]
        || [cr - cl, cb - ct] != [fr - fl, fb - ft]
    {
        return Err(format!("region geometry mismatch: {cv:?}, {fv:?}, rect {rect:?}").into());
    }
    let c = engine.readback_image(region)?;
    let f = engine.readback_image(full)?;
    let cw = region.description().extent[0] as usize;
    let fw = full.description().extent[0] as usize;
    for y in 0..(cb - ct) as usize {
        let ci = ((ct as usize + y) * cw + cl as usize) * 12;
        let fi = ((ft as usize + y) * fw + fl as usize) * 12;
        let n = (cr - cl) as usize * 12;
        if c[ci..ci + n] != f[fi..fi + n] {
            return Err(format!("region differs from Full at physical row {y}").into());
        }
    }
    Ok(())
}

fn apply_edit(settings: &mut RenderRequest, scenario: &str) {
    match scenario {
        "exposure" => settings.recipe.exposure += 0.5,
        "noise" => {
            settings.recipe.reconstruction = if settings.recipe.reconstruction.is_some() {
                None
            } else {
                Some(Default::default())
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn region_benchmark(
    engine: &Engine,
    source: Arc<Source>,
    source_path: PathBuf,
    destination: PathBuf,
    scenario: &str,
    initial_settings: &RenderRequest,
    repeats: usize,
    fractions: &[f64],
    diagnostic: Option<Mode>,
    diagnostic_only: bool,
) -> Result<()> {
    let mut settings = initial_settings.clone();
    apply_edit(&mut settings, scenario);
    settings.parameters.working_scale = Scale::NATIVE;
    let mut session = NativePhoto::new(source.clone());
    let (_, _, whole) = region_completed(engine, &mut session, &settings, Mode::Off)?;
    let extent = whole.uncropped_view().extent;
    let full_baseline = if diagnostic_only {
        Vec::new()
    } else {
        engine.readback_image(&whole)?
    };
    drop((whole, session));
    let mut runs = Vec::new();
    for &fraction in if diagnostic_only { &[][..] } else { fractions } {
        for round in 0..=repeats {
            for region_first in if round % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            } {
                let start_epoch_ms = epoch_millis()?;
                let result = region_route(
                    engine,
                    source.clone(),
                    fraction,
                    extent,
                    region_first,
                    round == 0,
                    &full_baseline,
                    scenario,
                    initial_settings,
                    Mode::Off,
                )?;
                let end_epoch_ms = epoch_millis()?;
                eprintln!("viewport fraction {fraction}, round {round}: {result}");
                runs.push(serde_json::json!({"warmup":round == 0, "round":round, "start_epoch_ms":start_epoch_ms, "end_epoch_ms":end_epoch_ms, "result":result}));
            }
        }
    }
    let diagnostic = if let Some(mode) = diagnostic {
        Some(region_route(
            engine,
            source,
            fractions[0],
            extent,
            true,
            false,
            &full_baseline,
            scenario,
            initial_settings,
            mode,
        )?)
    } else {
        None
    };
    let report = serde_json::json!({"source":source_path, "adapter":engine.adapter_name(), "extent":extent, "scenario":scenario, "initial_settings":initial_settings.recipe, "requested_settings":settings.recipe, "output":"final", "timing":"completed render and view preparation, source decode and previous image excluded, alternating pairs per viewport, one warmup pair; off mode", "timestamp_scope":"whole route, including prior image and any verification", "runs":runs, "diagnostic_only":diagnostic_only, "diagnostic":diagnostic, "diagnostic_note":"separate instrumented region-first route; its durations are not baseline timings"});
    std::fs::write(destination, serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}
