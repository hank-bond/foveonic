//! Checks batch output naming under both conflict policies and the checks an export plan makes before rendering.

use super::*;

#[test]
fn repeated_processing_uses_free_output_names() {
    let folder = tempfile::tempdir().unwrap();
    let source = Path::new("card/photo.x3f");
    for name in ["photo.dng", "photo-1.dng"] {
        let output = output_path(
            source,
            folder.path(),
            Format::Dng,
            ConflictPolicy::Rename,
            &Reserved::default(),
        )
        .unwrap();
        assert_eq!(output, folder.path().join(name));
        std::fs::write(output, b"existing output").unwrap();
    }
    assert_eq!(
        output_path(
            source,
            folder.path(),
            Format::Tiff,
            ConflictPolicy::Rename,
            &Reserved::default()
        )
        .unwrap(),
        folder.path().join("photo.tiff")
    );
    assert_eq!(
        std::fs::read(folder.path().join("photo.dng")).unwrap(),
        b"existing output"
    );
}

#[test]
fn overwrite_reuses_existing_names_but_never_collides_with_another_photo_in_the_batch() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("photo.dng");
    std::fs::write(&path, b"previous render").unwrap();
    let source = Path::new("folder/photo.x3f");
    assert_eq!(
        output_path(
            source,
            folder.path(),
            Format::Dng,
            ConflictPolicy::Overwrite,
            &Reserved::default()
        )
        .unwrap(),
        path
    );
    let reserved = [&path].into_iter().collect();
    assert_eq!(
        output_path(
            source,
            folder.path(),
            Format::Dng,
            ConflictPolicy::Overwrite,
            &reserved
        )
        .unwrap(),
        folder.path().join("photo-1.dng")
    );
}

#[test]
fn sources_that_differ_only_by_case_get_distinct_names() {
    let folder = tempfile::tempdir().unwrap();
    let first = output_path(
        Path::new("one/IMG.X3F"),
        folder.path(),
        Format::Tiff,
        ConflictPolicy::Overwrite,
        &Reserved::default(),
    )
    .unwrap();
    let second = output_path(
        Path::new("two/img.x3f"),
        folder.path(),
        Format::Tiff,
        ConflictPolicy::Overwrite,
        &[&first].into_iter().collect(),
    )
    .unwrap();
    assert_eq!(first, folder.path().join("IMG.tiff"));
    assert_eq!(second, folder.path().join("img-1.tiff"));
}

/// A choice the camera does not offer would fail partway through the render,
/// so planning refuses it, naming the field and camera. The app and the
/// command line both plan before rendering.
#[test]
fn a_choice_the_camera_does_not_offer_is_refused_before_rendering() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight", "Shade"],
        &["Standard", "Vivid"],
    ));
    let folder = tempfile::tempdir().unwrap();
    let output = Output {
        path: folder.path().join("photo.jpg"),
        format: Format::Jpeg,
        options: OutputOptions {
            encoding: Default::default(),
            conflict: ConflictPolicy::Rename,
        },
    };
    let plan = |white_balance: &str| {
        let recipe = render::Recipe::new(white_balance, "Standard");
        Export::plan(
            &recipe,
            &RenderParameters::default(),
            &metadata,
            Path::new("photo.x3f"),
            &output,
        )
    };
    assert_eq!(
        plan("AutoLSP").err().unwrap().to_string(),
        "white balance AutoLSP is not available on the SIGMA DP2 Merrill"
    );
    plan("Shade").unwrap();
}

#[test]
fn export_uses_batch_parameters_and_discards_preview_state() {
    use crate::render::{ProcessingQuality, Scale, TiffColorSpace};
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [2400, 1600],
        Default::default(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight"],
        &["Standard"],
    ));
    let mut recipe = render::Recipe::new("Sunlight", "Standard");
    recipe.exposure = 0.75;
    let mut parameters = RenderParameters {
        working_scale: Scale::new(4).unwrap(),
        processing_quality: ProcessingQuality::Speed,
        tiff_color_space: Some(TiffColorSpace::AdobeRgb),
        output_size: Some([600, 400]),
        ..Default::default()
    };
    parameters.processing_sections.tone = false;
    let folder = tempfile::tempdir().unwrap();
    let output = Output {
        path: folder.path().join("photo.tiff"),
        format: Format::Tiff,
        options: Default::default(),
    };
    let export = Export::plan(
        &recipe,
        &parameters,
        &metadata,
        Path::new("photo.x3f"),
        &output,
    )
    .unwrap();
    assert_eq!(export.settings.recipe, recipe);
    let effective = export.settings.parameters;
    assert_eq!(effective.working_scale, Scale::NATIVE);
    assert_eq!(effective.processing_quality, ProcessingQuality::Quality);
    assert_eq!(effective.tiff_color_space, parameters.tiff_color_space);
    assert_eq!(effective.output_size, parameters.output_size);
    assert!(!effective.processing_sections.tone);
}

#[test]
fn a_conversion_writes_beside_each_original_into_a_folder_or_to_a_file() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("card").join("photo.x3f");
    let path = |destination: Destination| {
        destination
            .path(
                &input,
                Format::Jpeg,
                ConflictPolicy::Rename,
                &Reserved::default(),
            )
            .unwrap()
    };
    assert_eq!(
        path(Destination::BesideOriginals),
        root.path().join("card/photo.jpg")
    );
    assert_eq!(
        path(Destination::Folder(root.path().join("out"))),
        root.path().join("out/photo.jpg")
    );
    let file = root.path().join("named.jpg");
    assert_eq!(path(Destination::File(file.clone())), file);
    // A name taken beside the original gets the batch rule's suffix.
    std::fs::create_dir(root.path().join("card")).unwrap();
    std::fs::write(root.path().join("card/photo.jpg"), b"taken").unwrap();
    assert_eq!(
        path(Destination::BesideOriginals),
        root.path().join("card/photo-1.jpg")
    );
}

fn conversion(recipe: RecipeSource, destination: Destination) -> Conversion {
    Conversion {
        recipe,
        entries: Entries::new(),
        parameters: RenderParameters::default(),
        destination,
        format: Format::Tiff,
        options: OutputOptions::default(),
    }
}

/// A conversion that cannot serve any photo fails before reading one.
#[test]
fn a_missing_preset_or_one_file_for_two_photos_fails_before_any_photo() {
    let inputs = [PathBuf::from("a.x3f"), PathBuf::from("b.x3f")];
    let library = Library::default();
    let missing = plan_conversion(
        &inputs,
        &conversion(
            RecipeSource::Preset("Soft".into()),
            Destination::BesideOriginals,
        ),
        &library,
    );
    assert!(missing.err().unwrap().to_string().contains("Soft"));
    let file = Destination::File("out.tiff".into());
    assert!(plan_conversion(&inputs, &conversion(RecipeSource::Camera, file), &library).is_err());
    // Otherwise each photo fails on its own: these originals do not exist.
    let planned = plan_conversion(
        &inputs,
        &conversion(RecipeSource::Camera, Destination::BesideOriginals),
        &library,
    )
    .unwrap();
    assert!(planned.iter().all(Result::is_err));
}

/// No sidecar means the app's defaults. One that cannot be used fails the
/// photo rather than converting it as something it is not.
#[test]
fn a_photo_without_a_sidecar_has_no_saved_recipe_and_a_malformed_one_fails() {
    let folder = tempfile::tempdir().unwrap();
    let input = folder.path().join("photo.x3f");
    assert!(saved_recipe(&input).unwrap().is_none());
    let sidecar = crate::sidecar::path(&input);
    std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    std::fs::write(&sidecar, b"{not a recipe").unwrap();
    assert!(saved_recipe(&input).is_err());
    crate::sidecar::save(&input, &crate::render::Recipe::default()).unwrap();
    assert_eq!(
        saved_recipe(&input).unwrap(),
        Some(crate::render::Recipe::default())
    );
}

/// The conversion's own entries, such as command-line flags, replace the
/// recipe's for the same control and leave its others.
#[test]
fn a_conversions_entries_replace_the_recipes_for_the_same_control() {
    use serde_json::json;
    let mut library = Library::default();
    let preset = [
        ("/saturation".to_owned(), json!(0.7)),
        ("/exposure".to_owned(), json!(5.0)),
        ("/exposure_auto".to_owned(), json!(true)),
    ];
    library.save("Muted", |_| true, preset.into()).unwrap();
    let mut conversion = conversion(
        RecipeSource::Preset("Muted".into()),
        Destination::BesideOriginals,
    );
    conversion.entries = [
        ("/exposure_auto".to_owned(), json!(false)),
        ("/exposure".to_owned(), json!(0.4)),
    ]
    .into();
    let record = MetadataSummary::new(
        [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
        Default::default(),
    )
    .unwrap();
    let (settings, skipped) = conversion.recipe_for(&library, &record, None).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(settings.saturation, 0.7);
    assert_eq!(settings.exposure, 0.4);
    assert!(!settings.exposure_auto);
}

#[test]
fn leaving_auto_keeps_each_photos_exposure_before_changing_the_source() {
    use crate::source::AutoExposureCompensation::{Both, Dial};
    let mut job = conversion(RecipeSource::Sidecar, Destination::BesideOriginals);
    let library = Library::default();
    for (model, dial, net, expected) in [
        ("SIGMA DP2 Merrill", "0", "-2", 2.),
        ("SIGMA DP2 Merrill", "0", "2", -2.),
        ("SIGMA DP2 Merrill", "", "", 0.),
        ("SIGMA dp2 Quattro", "0", "-3", 3.),
        ("SIGMA dp2 Quattro", "0", "4", -4.),
    ] {
        let record = MetadataSummary::new(
            [
                ("CAMMODEL".into(), model.into()),
                ("EXPCOMP".into(), dial.into()),
                ("EXPNET".into(), net.into()),
            ]
            .into(),
            Default::default(),
        )
        .unwrap();
        let mut saved = render::camera_settings(&record, None).unwrap();
        saved.exposure = 1.75;
        for (auto, old, new, amount) in [
            (true, Both, Both, expected),
            (true, Both, Dial, expected),
            (true, Dial, Both, 0.),
            (false, Both, Both, saved.exposure),
        ] {
            saved.exposure_auto = auto;
            saved.exposure_auto_compensation = old;
            job.entries = [("/exposure_auto".into(), false.into())].into();
            if old != new {
                job.entries
                    .insert("/exposure_auto_compensation".into(), serde_json::json!(new));
            }
            let (manual, skipped) = job.recipe_for(&library, &record, Some(&saved)).unwrap();
            assert!(skipped.is_empty(), "{skipped:?}");
            assert!(!manual.exposure_auto);
            assert_eq!(manual.exposure, amount);
            assert_eq!(manual.exposure_auto_compensation, new);
        }
    }
}

#[test]
fn a_refused_manual_override_keeps_auto_and_accepts_shadows() {
    let record = MetadataSummary::new(
        [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
        Default::default(),
    )
    .unwrap();
    let mut saved = render::camera_settings(&record, None).unwrap();
    saved.exposure_auto = true;
    saved.exposure = 0.25;
    let mut job = conversion(RecipeSource::Sidecar, Destination::BesideOriginals);
    for (flag, value) in [("--exposure", "5"), ("--shadows", "0.25")] {
        for (id, value) in render::controls::lookup(flag)
            .unwrap()
            .entries(Some(value))
            .unwrap()
        {
            job.entries.insert(id.into(), value);
        }
    }
    let (settings, skipped) = job
        .recipe_for(&Library::default(), &record, Some(&saved))
        .unwrap();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].id, "/exposure");
    assert_eq!(skipped[0].value, 5.);
    assert_eq!(settings.tone.shadows, 0.25);
    assert!(settings.exposure_auto);
    assert_eq!(settings.exposure, 0.25);
}
