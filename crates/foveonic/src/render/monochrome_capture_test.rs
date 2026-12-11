//! Checks captures shot in the camera's monochrome mode, made from tracked
//! colour originals by the test-only read override, through opening, rendering
//! changes, saved recipes, paste, defaults and export.

use super::*;
use crate::source::{ProcessingFamily, Source};
use std::path::PathBuf;

/// Each family that records a monochrome capture: the original read as shot
/// in monochrome, and another of the family read as recorded.
const FAMILIES: [(&str, &str); 2] = [
    ("blue-parking-sign", "merrill-hazy-coast"),
    ("sd-quattro", "dp2-quattro"),
];

fn original(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap()).join(format!("{name}.x3f"))
}

/// A disposable copy of a tracked original, read as a monochrome capture. The
/// copy keeps the override away from other checks reading the original itself.
fn monochrome_capture(directory: &tempfile::TempDir, name: &str) -> PathBuf {
    let alias = directory.path().join(format!("{name}-monochrome.x3f"));
    std::fs::copy(original(name), &alias).unwrap();
    crate::source::read_as_monochrome_captures(std::slice::from_ref(&alias));
    alias
}

fn preview(settings: &Settings) -> Settings {
    let mut settings = settings.clone();
    settings.parameters.working_scale = Scale::new(8).unwrap();
    settings
}

/// Render as the command line does, which checks the recipe for the camera first.
fn renders(engine: &Engine, source: &Source, settings: &Settings, case: &str) {
    if let Err(error) = engine.render(source, &preview(settings), &mut Profile::default()) {
        panic!("{case}: {error}");
    }
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn the_override_marks_both_reads_of_a_capture_as_monochrome() {
    let directory = tempfile::tempdir().unwrap();
    for (name, _) in FAMILIES {
        let path = monochrome_capture(&directory, name);
        let summary = read_summary(&path).unwrap();
        let source = Source::open(&path).unwrap();
        for record in [&summary, &source.metadata.record] {
            assert_eq!(record.choices.monochrome, Ok(true), "{name}");
            assert_eq!(
                family(record.family).default_rendering(record).unwrap(),
                Rendering::Monochrome,
                "{name}"
            );
        }
        assert_eq!(
            read_summary(original(name)).unwrap().choices.monochrome,
            Ok(false),
            "{name} itself is read as recorded"
        );
    }
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn monochrome_captures_open_switch_reload_paste_and_export() {
    let engine = Engine::test_executor();
    let directory = tempfile::tempdir().unwrap();
    for (mono_name, color_name) in FAMILIES {
        let mono_path = monochrome_capture(&directory, mono_name);
        let mono = Source::open(&mono_path).unwrap();
        let color = Source::open(original(color_name)).unwrap();
        let family_id = mono.metadata.record.family;
        assert_ne!(family_id, ProcessingFamily::Classic);
        let family = family(family_id);

        // Opening: Monochrome, with As Shot choices.
        let opened = fitted_settings(&mono.metadata.record, |_, _| {}).unwrap().0;
        assert_eq!(opened.rendering, Rendering::Monochrome, "{mono_name}");
        assert_eq!(opened.color_mode, AS_SHOT, "{mono_name}");
        renders(&engine, &mono, &opened, &format!("{mono_name} opened"));

        // Switching to Color keeps As Shot, which names the normal look.
        let switched = Settings {
            rendering: Rendering::Color,
            ..opened.clone()
        };
        assert_eq!(
            switched.with_camera_choices(&mono.metadata).color_mode,
            "Standard",
            "{mono_name}"
        );
        renders(&engine, &mono, &switched, &format!("{mono_name} Color"));
        let back = Settings {
            rendering: Rendering::Monochrome,
            ..switched.clone()
        };
        renders(&engine, &mono, &back, &format!("{mono_name} back"));

        // Each state survives a saved recipe and still renders.
        for (state, settings) in [("Monochrome", &opened), ("Color", &switched)] {
            crate::sidecar::save(&mono_path, settings).unwrap();
            let mut reloaded = crate::sidecar::load(&mono_path)
                .unwrap()
                .settings()
                .unwrap();
            family.normalize(&mut reloaded);
            assert_eq!(&reloaded, settings, "{mono_name} {state} reload");
            renders(
                &engine,
                &mono,
                &reloaded,
                &format!("{mono_name} {state} reloaded"),
            );
        }

        // Paste and family defaults between monochrome- and colour-shot photos.
        let color_opened = fitted_settings(&color.metadata.record, |_, _| {})
            .unwrap()
            .0;
        let mono_on_color = {
            let mut pasted = color_opened.clone();
            EditScope::All.apply(&switched, &mut pasted, family_id);
            family.normalize(&mut pasted);
            pasted
        };
        renders(
            &engine,
            &color,
            &mono_on_color,
            &format!("{mono_name} pasted to {color_name}"),
        );
        let color_on_mono = {
            let mut pasted = opened.clone();
            EditScope::All.apply(&color_opened, &mut pasted, family_id);
            family.normalize(&mut pasted);
            pasted
        };
        assert_eq!(color_on_mono.rendering, Rendering::Color);
        renders(
            &engine,
            &mono,
            &color_on_mono,
            &format!("{color_name} pasted to {mono_name}"),
        );
        for (recipe, from) in [(&switched, mono_name), (&color_opened, color_name)] {
            let mut defaults = RecipeDefaults::default();
            defaults.set(family_id, EditScope::All, recipe);
            for (target, to) in [(&mono, mono_name), (&color, color_name)] {
                let applied = defaults.for_record(&target.metadata.record).unwrap();
                renders(
                    &engine,
                    target,
                    &applied,
                    &format!("{from} defaults on {to}"),
                );
            }
        }

        // Export: a DNG of each rendering.
        for (state, settings) in [("Monochrome", &opened), ("Color", &switched)] {
            let destination = directory.path().join(format!("{mono_name}-{state}.dng"));
            crate::dng::write_source(
                &engine,
                &mono,
                settings,
                &destination,
                &mut Profile::default(),
            )
            .unwrap_or_else(|error| panic!("{mono_name} {state} DNG: {error}"));
        }
    }
}
