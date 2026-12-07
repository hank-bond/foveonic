//! Checks source camera selection, metadata identity, and optional original-file decoding.

use super::*;

#[test]
fn planar_samples_preserve_rgb_order_and_account_for_capacity() {
    let mut first = Vec::with_capacity(10);
    first.extend([1, 4]);
    let mut source = Source {
        origin: Default::default(),
        metadata: std::sync::Arc::new(Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [2464, 1632],
            [
                ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
                ("RESOLUTION".into(), "LOW".into()),
            ]
            .into(),
        )),
        pixels: SensorSamples::UnsignedPlanes([first, vec![2, 5], vec![3, 6]]),
        storage: SourceStorage::InterleavedRgb,
        camf: vec![],
        timings: vec![],
    };
    assert_eq!(source.samples().as_ref(), &[1., 2., 3., 4., 5., 6.]);
    let SensorSamples::UnsignedPlanes(planes) = &source.pixels else {
        unreachable!()
    };
    let expected =
        std::mem::size_of::<Source>() + planes.iter().map(|p| p.capacity() * 2).sum::<usize>();
    assert_eq!(source.retained_source_bytes(), expected as u64);
    let SensorSamples::UnsignedPlanes(planes) = &mut source.pixels else {
        unreachable!()
    };
    planes[1].push(7);
    assert!(source
        .validate()
        .unwrap_err()
        .to_string()
        .contains("plane geometry"));
}

#[test]
fn accepts_merrill_models() {
    for model in [
        "SIGMA DP1 Merrill",
        "SIGMA DP2 Merrill",
        "SIGMA DP3 Merrill",
        "SIGMA SD1 Merrill",
    ] {
        assert!(is_merrill(Some(model)));
    }
    assert!(!is_merrill(Some("SIGMA sd Quattro")));
    assert!(!is_merrill(None));
}

#[test]
fn classic_reduced_modes_require_slr_identity_and_declared_photograph_geometry() {
    let mut metadata =
        Metadata::synthetic(ProcessingFamily::Classic, [1344, 896], Default::default());
    for model in ["SIGMA SD9", "SIGMA SD10", "SIGMA SD14", "SIGMA SD15"] {
        metadata
            .record
            .properties
            .insert("CAMMODEL".into(), model.into());
        let early = matches!(model, "SIGMA SD9" | "SIGMA SD10");
        metadata.record.extent.stored[0] = if early { 1152 } else { 1344 };
        metadata.record.extent.stored[1] = if early { 766 } else { 896 };
        for (resolution, photo) in [
            ("LOW", if early { [1134, 756] } else { [1296, 864] }),
            ("MED", if early { [1512, 1008] } else { [1776, 1184] }),
        ] {
            metadata
                .record
                .properties
                .insert("RESOLUTION".into(), resolution.into());
            metadata.record.extent.size = photo;
            assert!(classic_extent_supported(&metadata));
            metadata.record.extent.size = [1, photo[1]];
            assert!(!classic_extent_supported(&metadata));
        }
    }
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA DP1".into());
    assert!(!classic_extent_supported(&metadata));
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA SD14".into());
    metadata.record.extent.size = [1776, 1184];
    metadata.record.extent.stored[0] = 3000;
    assert!(!classic_extent_supported(&metadata));
    metadata.record.extent.stored[0] = 0;
    assert!(!classic_extent_supported(&metadata));
}

#[test]
fn metadata_preserves_matrix_encoding_and_property_order() {
    for code in [0, 1, 2, 3, 5, 6] {
        let encoding = MatrixEncoding::try_from(code).unwrap();
        assert_eq!(serde_json::to_string(&encoding).unwrap(), code.to_string());
    }
    assert!(MatrixEncoding::try_from(4).is_err());
    let list = PropertyList::new(vec![
        ("Vivid".into(), "v".into()),
        ("Standard".into(), "s".into()),
    ])
    .unwrap();
    assert_eq!(list.index("Standard"), Some(1));
    assert_eq!(list.get("Vivid").map(String::as_str), Some("v"));
    assert_eq!(
        serde_json::to_string(&list).unwrap(),
        r#"[["Vivid","v"],["Standard","s"]]"#
    );
    assert!(PropertyList::new(vec![("A".into(), "1".into()), ("A".into(), "2".into())]).is_err());
}

#[test]
fn recorded_camera_choices_resolve_aliases_and_reject_unknown_presets() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        [
            ("WB_DESC".into(), " Daylight ".into()),
            ("CM_DESC".into(), "vivid".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration {
        lists: [
            (
                "WhiteBalanceGains".into(),
                PropertyList::new(vec![
                    ("Sunlight".into(), "s".into()),
                    ("Auto".into(), "a".into()),
                    ("Custom".into(), "c".into()),
                ])
                .unwrap(),
            ),
            (
                "ColorModeCompensations".into(),
                PropertyList::new(vec![
                    ("Standard".into(), "s".into()),
                    ("Vivid".into(), "v".into()),
                ])
                .unwrap(),
            ),
        ]
        .into(),
        ..Default::default()
    });
    let choices = &metadata.record.choices;
    assert_eq!(choices.white_balance.value.as_deref(), Ok("Sunlight"));
    assert_eq!(choices.color_mode.value.as_deref(), Ok("Vivid"));
    assert_eq!(choices.monochrome, Ok(false));
    let merrill = ProcessingFamily::Merrill;
    for name in ["Auto", "Custom"] {
        assert_eq!(
            metadata
                .recorded_white_balance(merrill, Some(name))
                .value
                .unwrap(),
            name
        );
    }
    assert!(metadata
        .recorded_white_balance(merrill, Some("Unknown"))
        .value
        .is_err());
    assert!(metadata
        .recorded_white_balance(merrill, None)
        .value
        .is_err());
    assert!(metadata.recorded_color_mode(merrill, None).value.is_err());
}

#[test]
fn matrix_lookup_preserves_names_and_ignores_ascii_case() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [0, 0],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [(
            "SensorISO".into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "f64",
                dimensions: vec![1],
                values: vec![100.],
            },
        )]
        .into(),
        ..Default::default()
    });
    assert_eq!(metadata.scalar("sensoriso").unwrap(), 100.);
    assert!(metadata.matrices.contains_key("SensorISO"));
    assert!(metadata.fixed::<3>("SensorISO").is_err());
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR pointing to original Merrill X3Fs"]
fn decode_original_merrill_files() {
    let directory = std::env::var_os("FOVEONIC_FIXTURE_DIR").expect("set FOVEONIC_FIXTURE_DIR");
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("x3f"))
        })
        .collect();
    files.sort();
    assert!(!files.is_empty(), "fixture directory contains no X3Fs");
    for path in files {
        let started = web_time::Instant::now();
        let source = Source::open(&path).unwrap();
        let opened_ms = started.elapsed().as_secs_f64() * 1000.;
        assert_eq!(
            crate::render::read_summary(&path).unwrap(),
            source.metadata.record
        );
        let timings = source.load_timings();
        assert_eq!(timings[0].stage, "file read");
        assert_eq!(timings[1].stage, "X3F decode wall");
        assert!(timings[0].milliseconds + timings[1].milliseconds <= opened_ms);
        let planes = timings
            .iter()
            .find(|timing| timing.stage == "sensor planes wall")
            .unwrap();
        assert!(planes.milliseconds <= timings[1].milliseconds);
        eprintln!(
            "SOURCE-LOAD file_read_ms={:.3} decode_ms={:.3} source_open_ms={opened_ms:.3} cache_state=uncontrolled path={}",
            timings[0].milliseconds,
            timings[1].milliseconds,
            path.display()
        );
        assert_eq!(source.pixels.len(), SENSOR_WIDTH * SENSOR_HEIGHT * 3);
        assert!(source
            .samples()
            .iter()
            .all(|value| value.is_finite() && (0.0..=4095.0).contains(value)));
        assert!(!source.camf.is_empty());
        assert!(!source.metadata.matrices.is_empty());
        assert!(!source.metadata.lists.is_empty());
        assert_eq!(
            source.metadata.fixed::<4>("ActiveImageArea").unwrap().len(),
            4
        );
        println!(
            "decoded {}: {} samples, {} matrices, {} lists",
            path.display(),
            source.pixels.len(),
            source.metadata.matrices.len(),
            source.metadata.lists.len()
        );
    }
}

#[test]
fn classic_selection_stays_at_input_boundary() {
    for model in [
        "SIGMA SD9",
        "SIGMA SD10",
        "SIGMA SD14",
        "SIGMA SD15",
        "SIGMA DP1",
        "SIGMA DP1s",
        "SIGMA DP1x",
        "SIGMA DP2",
        "SIGMA DP2s",
        "SIGMA DP2x",
    ] {
        assert_eq!(family(Some(model)), Some(ProcessingFamily::Classic));
    }
    assert_eq!(
        family(Some("SIGMA DP2 Merrill")),
        Some(ProcessingFamily::Merrill)
    );
    assert_eq!(
        family(Some("SIGMA dp2 Quattro")),
        Some(ProcessingFamily::Quattro)
    );
    let classic = crate::source::ProcessingFamily::Classic;
    let metadata = Metadata::synthetic(
        classic,
        [2688, 1792],
        [("CAMMODEL".into(), "SIGMA DP1S".into())].into(),
    );
    assert_eq!(
        metadata.record.choices.color_mode.value.as_deref(),
        Ok("Standard")
    );
    let metadata = Metadata::synthetic(
        classic,
        [2688, 1792],
        [
            ("CAMMODEL".into(), "SIGMA DP1S".into()),
            ("WB_DESC".into(), "Daylight".into()),
            ("CM_DESC".into(), "Vivid ".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration {
        lists: [
            (
                "DP1_WhiteBalanceGains".into(),
                PropertyList::new(vec![("Sunlight".into(), "DayGain".into())]).unwrap(),
            ),
            (
                "ColorModeCompensations".into(),
                PropertyList::new(vec![("Vivid ".into(), "VividMatrix".into())]).unwrap(),
            ),
        ]
        .into(),
        ..Default::default()
    });
    let choices = &metadata.record.choices;
    assert_eq!(choices.white_balance.value.as_deref(), Ok("Sunlight"));
    assert_eq!(choices.color_mode.value.as_deref(), Ok("Vivid "));
}

#[test]
fn legacy_white_balance_catalogue_resolves_recorded_preset() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [2304, 1531],
        [
            ("CAMMODEL".into(), "SIGMA SD9".into()),
            ("WB_DESC".into(), "Daylight".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration {
        lists: [(
            "WhiteBalanceCorrections".into(),
            PropertyList::new(vec![("Sunlight".into(), "CorrectionDaylight".into())]).unwrap(),
        )]
        .into(),
        ..Default::default()
    });
    assert_eq!(metadata.white_balance_presets(), ["Sunlight"]);
    assert_eq!(
        metadata.record.choices.white_balance.value.as_deref(),
        Ok("Sunlight")
    );
}

#[test]
fn classic_white_balance_choices_exclude_monochrome_rendering() {
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        lists: [(
            "WhiteBalanceGains".into(),
            PropertyList::new(vec![
                ("Sunlight".into(), "sun".into()),
                ("Monochrome".into(), "mono".into()),
                ("Shade".into(), "shade".into()),
            ])
            .unwrap(),
        )]
        .into(),
        ..Default::default()
    });
    assert_eq!(metadata.white_balance_presets(), ["Sunlight", "Shade"]);
    metadata.record.family = ProcessingFamily::Merrill;
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA DP2 Merrill".into());
    assert_eq!(
        metadata.white_balance_presets(),
        ["Sunlight", "Monochrome", "Shade"]
    );
}

#[test]
fn quattro_camera_labels_do_not_determine_processing_version() {
    for model in [
        "SIGMA dp0 Quattro",
        "SIGMA dp1 Quattro",
        "SIGMA dp2 Quattro",
        "SIGMA dp3 Quattro",
        "sd Quattro",
        "sd Quattro H",
    ] {
        assert_eq!(
            ProcessingFamily::from_camera_model(model),
            Some(ProcessingFamily::Quattro)
        );
    }
}

#[test]
#[ignore = "requires QUATTRO_FIXTURE_DIR pointing to original Quattro X3Fs"]
fn decode_quattro_files_preserves_storage_and_capture_contracts() {
    let directory = std::env::var_os("QUATTRO_FIXTURE_DIR").expect("set QUATTRO_FIXTURE_DIR");
    let mut checked = 0;
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("quattro")
            || path
                .extension()
                .is_none_or(|e| !e.eq_ignore_ascii_case("x3f"))
        {
            continue;
        }
        let source = Source::open(&path).unwrap();
        assert_eq!(source.metadata.record.family, ProcessingFamily::Quattro);
        assert_eq!(source.storage(), SourceStorage::PackedRgbBluePhases);
        assert_eq!(
            source.storage_extent(),
            [source.metadata.width() / 2, source.metadata.height() / 2]
        );
        assert_eq!(
            source.samples().len(),
            source.metadata.width() * source.metadata.height() / 4 * 6
        );
        assert!(source
            .samples()
            .iter()
            .all(|v| v.is_finite() && (0.0..=16383.0).contains(v)));
        assert!(source.metadata.processing_version.is_some());
        assert_eq!(
            crate::render::read_summary(&path).unwrap(),
            source.metadata.record
        );
        assert!(!source.metadata.record.properties["WB_DESC"].is_empty());
        assert!(!source.metadata.record.properties["CM_DESC"].is_empty());
        assert!(!source.metadata.matrices.is_empty());
        let preview = crate::preview::read(&path).unwrap();
        assert_eq!(
            preview.rgb.len(),
            preview.extent[0] as usize * preview.extent[1] as usize * 3
        );
        eprintln!(
            "{} {:?} {:?} {:?}",
            path.display(),
            source.storage_extent(),
            source.metadata.processing_version,
            source.metadata.record.properties
        );
        checked += 1;
    }
    assert!(checked > 0);
}

/// A native render shows the photograph's size. A reduced one holds the whole
/// stored cells of the photograph, so Medium keeps its stored shape and the
/// display scales it.
fn expected_extent(extent: &super::Extent, scale: crate::render::Scale) -> [u32; 2] {
    if scale.is_native() {
        return extent.shown();
    }
    let window = scale.snap(extent.window);
    let divisor = scale.divisor();
    let cells = [
        (window[2] - window[0]) / divisor,
        (window[3] - window[1]) / divisor,
    ];
    if matches!(extent.orientation, 90 | 270) {
        [cells[1], cells[0]]
    } else {
        cells
    }
}

#[test]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR with Merrill HI, MED and LOW originals"]
fn original_merrill_resolutions_render_color_and_monochrome() {
    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = crate::render::Engine::new().unwrap();
    for (file, model, resolution, extent) in [
        (
            "merrill-hazy-coast.x3f",
            "SIGMA DP2 Merrill",
            "HI",
            [4928, 3264],
        ),
        (
            "dp3-merrill-low.x3f",
            "SIGMA DP3 Merrill",
            "LOW",
            [2464, 1632],
        ),
        (
            "dp3-merrill-medium.x3f",
            "SIGMA DP3 Merrill",
            "MED",
            [4928, 1632],
        ),
    ] {
        let source = std::sync::Arc::new(Source::open(root.join(file)).unwrap());
        assert_eq!(source.metadata.record.properties["CAMMODEL"], model);
        assert_eq!(source.metadata.record.properties["RESOLUTION"], resolution);
        assert_eq!(source.storage_extent(), extent);
        assert_eq!(source.samples().len(), extent[0] * extent[1] * 3);
        assert!(source.samples().iter().all(|v| (0. ..=4095.).contains(v)));
        assert!(!source.camf.is_empty());
        let mut session = crate::render::NativePhoto::new(source.clone());
        for (rendering, method) in [
            (
                crate::render::Rendering::Color,
                crate::render::MerrillNoiseMethod::Reference,
            ),
            (
                crate::render::Rendering::Color,
                crate::render::MerrillNoiseMethod::MultiscaleRows,
            ),
            (
                crate::render::Rendering::Color,
                crate::render::MerrillNoiseMethod::MultiscaleRowsAndColumns,
            ),
            (
                crate::render::Rendering::Monochrome,
                crate::render::MerrillNoiseMethod::Reference,
            ),
        ] {
            for working_scale in [
                crate::render::Scale::NATIVE,
                crate::render::Scale::new(2).unwrap(),
            ] {
                let mut settings = crate::render::Settings::new("Auto", "Standard");
                settings.parameters.working_scale = working_scale;
                settings.rendering = rendering;
                settings.merrill_noise_method = method;
                settings.reconstruction = Some(crate::noise::Controls::default());
                let result = engine.render_native_photo(
                    &mut session,
                    &settings,
                    &["final"],
                    || false,
                    &mut crate::profile::Profile::default(),
                );
                if extent[0] == 2464
                    && method == crate::render::MerrillNoiseMethod::MultiscaleRowsAndColumns
                {
                    assert!(result
                        .err()
                        .unwrap()
                        .to_string()
                        .contains("requires a full-resolution"));
                    continue;
                }
                let artifacts = result.unwrap().unwrap();
                let image = artifacts[0].content.image().expect("image");
                assert_eq!(
                    image.view().extent,
                    expected_extent(&source.metadata.record.extent, working_scale),
                    "{file}: {rendering:?}, {method:?}, {working_scale:?}"
                );
                let bytes = engine.readback_image(image).unwrap();
                if extent == [4928, 1632]
                    && working_scale == crate::render::Scale::NATIVE
                    && rendering == crate::render::Rendering::Color
                    && method == crate::render::MerrillNoiseMethod::Reference
                {
                    let mut detail = settings.clone();
                    detail.parameters.preview_region = Some([32, 32, 160, 160]);
                    assert!(detail.regional_preview_available(&source.metadata));
                    // An export size needs the whole composition, so a requested
                    // region falls back to the complete image.
                    detail.crop.bounds = [0.1, 0.2, 0.9, 0.8];
                    detail.rotation.degrees = 17.;
                    detail.parameters.output_size = Some([700, 1050]);
                    assert!(!detail.regional_preview_available(&source.metadata));
                    let mut composed = detail.clone();
                    composed.parameters.preview_region = None;
                    let baseline = engine
                        .render(&source, &composed, &mut Default::default())
                        .unwrap();
                    let whole = engine
                        .render_samples(&source, &detail, &mut Default::default())
                        .unwrap();
                    assert_eq!(whole.view(), baseline.view());
                    assert_eq!(whole.params().mapping, baseline.params().mapping);
                    assert_eq!(whole.settings().parameters.preview_region, None);
                    assert_eq!(
                        engine.readback_image(&whole).unwrap(),
                        engine.readback_image(&baseline).unwrap()
                    );
                }

                assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                    .iter()
                    .all(|v| v.is_finite()));
            }
        }
    }
}

#[test]
fn memory_source_origins_are_unique_but_clones_keep_the_same_input_lifetime() {
    let first = super::SourceOrigin::default();
    let same = first.clone();
    let second = super::SourceOrigin::default();
    assert_eq!(first, same);
    assert_ne!(first, second);
}

#[test]
fn an_extent_takes_the_declared_size_or_the_windows_and_rejects_odd_orientations() {
    let parts = |rotation, declared| MetadataParts {
        stored: [10, 8],
        rotation,
        declared,
        properties: [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
        calibration: crate::source::Calibration {
            matrices: [(
                "ActiveImageArea".into(),
                Matrix {
                    encoding: MatrixEncoding::Uint32,
                    representation: "native",
                    dimensions: vec![4],
                    values: vec![1., 2., 8., 6.],
                },
            )]
            .into(),
            ..Default::default()
        },
    };
    let extent = Metadata::new(parts(450, None)).unwrap().record.extent;
    assert_eq!((extent.orientation, extent.size), (90, [8, 5]));
    assert_eq!((extent.stored, extent.window), ([10, 8], [1, 2, 9, 7]));
    let declared = Metadata::new(parts(450, Some([4, 3]))).unwrap();
    assert_eq!(declared.record.extent.size, [4, 3]);
    assert!(Metadata::new(parts(45, None)).is_err());
}

#[test]
fn an_extent_turns_its_size_by_the_file_orientation() {
    let shown = |orientation| {
        Extent {
            size: [4704, 3136],
            orientation,
            ..Default::default()
        }
        .shown()
    };
    assert_eq!(shown(0), [4704, 3136]);
    assert_eq!(shown(180), [4704, 3136]);
    assert_eq!(shown(90), [3136, 4704]);
    assert_eq!(shown(270), [3136, 4704]);
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR pointing to original X3Fs of each family"]
fn the_summary_read_describes_every_fixture_as_full_decoding_does() {
    let directory = std::env::var_os("FOVEONIC_FIXTURE_DIR").expect("set FOVEONIC_FIXTURE_DIR");
    let mut checked = 0;
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("x3f"))
        {
            continue;
        }
        let source = Source::open(path.clone()).unwrap();
        let summary = crate::render::read_summary(&path).unwrap();
        assert_eq!(summary, source.metadata.record, "{}", path.display());
        checked += 1;
    }
    assert!(checked > 0, "no fixtures found");
}

#[test]
fn a_summary_needs_a_supported_camera_family() {
    let summary = |model: &str| {
        MetadataSummary::new(
            [("CAMMODEL".into(), model.into())].into(),
            Default::default(),
        )
    };
    assert_eq!(
        summary("SIGMA DP2 Merrill").unwrap().family,
        ProcessingFamily::Merrill
    );
    assert!(summary("Unknown camera").is_err());
    assert!(MetadataSummary::new(Default::default(), Default::default()).is_err());
}

#[test]
fn a_file_with_an_unnamed_white_balance_is_readable_and_as_shot_gives_the_reason() {
    let metadata = Metadata::new(MetadataParts {
        stored: [10, 8],
        rotation: 0,
        declared: None,
        properties: [
            ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
            ("WB_DESC".into(), " Mystery ".into()),
        ]
        .into(),
        calibration: crate::source::Calibration {
            matrices: [(
                "ActiveImageArea".into(),
                Matrix {
                    encoding: MatrixEncoding::Uint32,
                    representation: "native",
                    dimensions: vec![4],
                    values: vec![1., 2., 8., 6.],
                },
            )]
            .into(),
            lists: [(
                "WhiteBalanceGains".into(),
                PropertyList::new(vec![("Sunlight".into(), "sun".into())]).unwrap(),
            )]
            .into(),
            ..Default::default()
        },
    })
    .unwrap();
    let reason = "unavailable recorded white balance: Mystery";
    let as_shot = crate::render::family_of(&metadata)
        .unwrap()
        .default_white_balance(&metadata);
    assert_eq!(as_shot.unwrap_err().to_string(), reason);
    // Both cache files keep the record as JSON.
    let kept: crate::source::MetadataSummary =
        serde_json::from_slice(&serde_json::to_vec(&metadata.record).unwrap()).unwrap();
    assert_eq!(kept, metadata.record);
    assert_eq!(
        kept.choices.white_balance.recorded.as_deref(),
        Some("Mystery")
    );
    assert_eq!(kept.choices.white_balance.value, Err(reason.to_owned()));
}

#[test]
fn a_file_modified_before_1970_has_no_identity() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file()
        .set_modified(std::time::UNIX_EPOCH - std::time::Duration::from_secs(1))
        .unwrap();
    let error = FileIdentity::read(file.path()).unwrap_err();
    assert_eq!(error.to_string(), NO_MODIFICATION_TIME);
}
