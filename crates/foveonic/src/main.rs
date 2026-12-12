//! Inspects supported X3Fs and exports photographs or linear DNG through shared rendering settings.

mod options;
use foveonic::export;
use foveonic::importing::ConflictPolicy;
use foveonic::output::Format;
use foveonic::profile::{self, Mode, Profile};
use foveonic::render::Engine;
#[cfg(test)]
use foveonic::render::RepairThreshold;
use foveonic::source::{Result, Source};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: foveonic inspect INPUT.x3f
       foveonic render INPUT.x3f OUTPUT.{tiff,jpg,png,jxl,dng} [--wb NAME] [--mode NAME] [OPTIONS]
       foveonic batch OUTPUT_DIR INPUT_OR_DIR... [--wb NAME] [--mode NAME] [OPTIONS]

render takes the format from the output's extension and refuses an existing output
unless --conflict overwrite is given. Batch directories are scanned nonrecursively for
.x3f files. Outputs use each input's stem with the chosen extension (TIFF by default).
A name already taken gets a -1, -2 suffix, unless --conflict overwrite replaces it.
A batch continues past a photo that fails and reports each failure. Outputs are
published only once complete.

Each photograph starts from its camera's defaults, as in the app, and the
options below change them. Classic uses its camera mixture for monochrome.

Output options:
  --format FORMAT           Batch format: tiff (default), jpeg, png, jxl or dng
  --conflict POLICY         rename (default) or overwrite existing outputs
  --jpeg-quality N          1..100, default 95
  --png-depth N             8 or 16, default 16
  --jxl-lossless            Preserve exact RGB16 samples (default)
  --jxl-lossy               Use perceptual lossy JPEG XL compression
  --jxl-quality N           Lossy quality 1..100, default 90
  --jxl-effort N            Compression effort 1..11, default 7. 11 is extremely slow
  --tiff-compression NAME   none (default), lzw or zip. All preserve RGB16
  --profile MODE            off (default), wall, or synchronized gpu diagnostics
  --help                    Show this help

Editing options:";

fn print_help() {
    println!("{USAGE}\n{}", foveonic::render::controls::help());
}

/// Batch directories are scanned one level deep for originals, in name order.
fn batch_inputs(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for input in inputs {
        if input.is_dir() {
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(input)? {
                let entry = entry?;
                if entry.file_type()?.is_file() && foveonic::source::is_x3f(&entry.path()) {
                    entries.push(entry.path());
                }
            }
            entries.sort();
            files.extend(entries);
        } else if input.is_file() {
            files.push(input.clone());
        } else {
            return Err(format!("input does not exist: {}", input.display()).into());
        }
    }
    if files.is_empty() {
        return Err("batch has no input files".into());
    }
    Ok(files)
}

/// Output choices are job preferences, separate from the shared photographic settings parser.
#[derive(Clone, Copy)]
struct ExportOptions {
    format: Option<Format>,
    output: export::OutputOptions,
}

fn parse_export_options(
    args: impl Iterator<Item = OsString>,
) -> Result<(ExportOptions, Vec<OsString>)> {
    use foveonic::output::{BitDepth, TiffCompression};
    let mut options = ExportOptions {
        format: None,
        output: export::OutputOptions {
            conflict: ConflictPolicy::Rename,
            ..Default::default()
        },
    };
    let mut rest = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        let flag = arg.to_str().unwrap_or("");
        let mut next_value = || -> Result<String> {
            args.next()
                .ok_or_else(|| format!("missing value for {flag}"))?
                .into_string()
                .map_err(|_| "export option must be text".into())
        };
        match flag {
            "--jxl-lossless" => options.output.encoding.jxl_lossless = true,
            "--jxl-lossy" => options.output.encoding.jxl_lossless = false,
            "--format" => options.format = Some(Format::from_name(&next_value()?)?),
            "--conflict" => {
                options.output.conflict = match next_value()?.as_str() {
                    "rename" => ConflictPolicy::Rename,
                    "overwrite" => ConflictPolicy::Overwrite,
                    _ => return Err("conflict must be rename or overwrite".into()),
                }
            }
            "--jpeg-quality" => options.output.encoding.jpeg_quality = next_value()?.parse()?,
            "--png-depth" => {
                options.output.encoding.png_depth = match next_value()?.as_str() {
                    "8" => BitDepth::Eight,
                    "16" => BitDepth::Sixteen,
                    _ => return Err("PNG depth must be 8 or 16".into()),
                }
            }
            "--jxl-quality" => options.output.encoding.jxl_quality = next_value()?.parse()?,
            "--jxl-effort" => options.output.encoding.jxl_effort = next_value()?.parse()?,
            "--tiff-compression" => {
                options.output.encoding.tiff_compression = match next_value()?.as_str() {
                    "none" => TiffCompression::None,
                    "lzw" => TiffCompression::Lzw,
                    "zip" | "deflate" => TiffCompression::Zip,
                    _ => return Err("TIFF compression must be none, lzw or zip".into()),
                }
            }
            _ => rest.push(arg),
        }
    }
    Ok((options, rest))
}

/// Read one original's metadata, start from its camera defaults plus the
/// options, and plan its export to `path`.
fn plan_export(
    input: &Path,
    control_args: &[OsString],
    (path, format): (&Path, Format),
    options: ExportOptions,
) -> Result<export::Export> {
    let metadata = foveonic::render::read_metadata(input)?;
    let (settings, _, _) = options::parse_settings_for_camera(control_args, &metadata)?;
    let output = export::Output {
        path: path.to_owned(),
        format,
        options: export::OutputOptions {
            // The TIFF space is an output preference, as in the app.
            tiff_color_space: settings.parameters.tiff_color_space,
            ..options.output
        },
    };
    export::Export::plan(&settings, &metadata, input, &output)
}

/// Export every input to the path `output` chooses for it, as one batch,
/// and report each input's result by its index as it finishes. Every
/// output name is reserved before any photo renders, so photos that share
/// a stem get distinct outputs whatever order they finish in. Returns the
/// GPU's name.
fn export_all(
    inputs: &[PathBuf],
    output: impl Fn(&Path, &foveonic::importing::Reserved) -> Result<PathBuf>,
    (format, options): (Format, ExportOptions),
    control_args: &[OsString],
    profiling: Mode,
    mut report: impl FnMut(usize, Result<PathBuf>),
) -> Result<String> {
    // Fail on bad encoder choices once, before any photo opens.
    options.output.encoding.validate(format)?;
    let mut exporter = export::Exporter::new(session_engine(profiling)?);
    let mut reserved = foveonic::importing::Reserved::default();
    let mut planned = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        let export = output(input, &reserved)
            .and_then(|path| plan_export(input, control_args, (&path, format), options));
        match export {
            Ok(export) => {
                // A photo that failed planning writes nothing, so its name stays free.
                reserved.insert(&export.output().path);
                planned.push((index, export));
            }
            Err(error) => report(index, Err(error)),
        }
    }
    let (indices, exports): (Vec<_>, Vec<_>) = planned.into_iter().unzip();
    exporter.run(&exports, profiling, open_original, |planned, result, profile| {
        let (index, export) = (indices[planned], &exports[planned]);
        if profiling.enabled() {
            eprintln!(
                "{}",
                profile::report(
                    "export",
                    profiling,
                    serde_json::json!({"source":inputs[index],"destination":export.output().path,"profile":profile})
                )
            );
        }
        report(index, result.map(|()| export.output().path.clone()));
    });
    Ok(exporter.engine().adapter_name().to_owned())
}

/// Open the original an export names, as its job starts.
fn open_original(export: &export::Export) -> Result<std::sync::Arc<Source>> {
    open_source(export.photo()).map(std::sync::Arc::new)
}

fn open_source(input: &Path) -> Result<Source> {
    let _context = tracing::info_span!("cli_source",source=%input.display()).entered();
    Source::open(input).map_err(|error| {
        foveonic::support::reported_error(
            "cli.source",
            error,
            foveonic::support::OperationContext {
                component: Some("CLI".into()),
                source: Some(input.to_string_lossy().into_owned()),
                phase: Some("open and decode".into()),
                ..Default::default()
            },
        )
    })
}

/// Start the engine, reporting the session when profiling.
fn session_engine(profiling: Mode) -> Result<Engine> {
    let mut setup = Profile::new(profiling);
    let engine = setup.measure("GPU init", Engine::new)?;
    if profiling.enabled() {
        profiling.check_gpu_features(engine.device().features())?;
        eprintln!(
            "{}",
            profile::report(
                "session",
                profiling,
                serde_json::json!({"frontend":"cli","adapter":engine.adapter_name(),"profile":setup,"gpu_supported":engine.device().features().contains(wgpu::Features::TIMESTAMP_QUERY)})
            )
        );
    }
    Ok(engine)
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--help") {
        print_help();
        return Ok(());
    }
    let mut args = args.into_iter();
    let command = args.next().ok_or(USAGE)?;
    let path = args.next().ok_or(USAGE)?;
    match command.to_str() {
        Some("inspect") => {
            if args.next().is_some() {
                return Err(USAGE.into());
            }
            let source = open_source(Path::new(&path))?;
            let mut output = std::io::stdout().lock();
            serde_json::to_writer_pretty(&mut output, source.metadata.as_ref())?;
            writeln!(output)?;
        }
        Some("render") => {
            let destination = PathBuf::from(args.next().ok_or(USAGE)?);
            let (export_options, control_args) = parse_export_options(args)?;
            let format = Format::from_extension(&destination)?;
            if export_options
                .format
                .is_some_and(|requested| requested != format)
            {
                return Err("format does not match output extension".into());
            }
            let (_settings, extra, profiling) = options::parse_args(control_args.iter().cloned())?;
            if !extra.is_empty() {
                return Err(USAGE.into());
            }
            foveonic::support::update_context(
                "command",
                serde_json::json!({"command":"render","source":Path::new(&path).to_string_lossy(),"destination":destination.to_string_lossy(),"format":format,"encoding":export_options.output.encoding,"conflict":export_options.output.conflict}),
            );
            let mut result = Ok(());
            let adapter = export_all(
                &[PathBuf::from(&path)],
                |_, _| Ok(destination.clone()),
                (format, export_options),
                &control_args,
                profiling,
                |_, finished| result = finished.map(drop),
            )?;
            result?;
            eprintln!(
                "Saved {} using {}: {}",
                format.label(),
                adapter,
                destination.display()
            );
        }
        Some("batch") => {
            let destination = PathBuf::from(path);
            let (export_options, control_args) = parse_export_options(args)?;
            let format = export_options.format.unwrap_or(Format::Tiff);
            let (_settings, inputs, profiling) = options::parse_args(control_args.iter().cloned())?;
            if inputs.is_empty() {
                return Err(USAGE.into());
            }
            if destination.exists() && !destination.is_dir() {
                return Err("batch destination is not a directory".into());
            }
            let inputs = batch_inputs(&inputs)?;
            std::fs::create_dir_all(&destination)?;
            let count = |index: usize| format!("[{}/{}]", index + 1, inputs.len());
            let mut failed = 0;
            export_all(
                &inputs,
                |input, reserved| {
                    export::output_path(
                        input,
                        &destination,
                        format,
                        export_options.output.conflict,
                        reserved,
                    )
                },
                (format, export_options),
                &control_args,
                profiling,
                |index, result| match result {
                    Ok(output) => eprintln!("{} {}", count(index), output.display()),
                    Err(error) => {
                        failed += 1;
                        eprintln!("{} {}: {error}", count(index), inputs[index].display());
                    }
                },
            )?;
            if failed > 0 {
                return Err(format!("{failed} of {} photos failed", inputs.len()).into());
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let support = foveonic::support::start_application(foveonic::support::Config {
        directory: foveonic::support::default_directory(foveonic::shared_settings::APP_ID),
        application: option_env!("FOVEONIC_APP_NAME")
            .unwrap_or("Foveonic")
            .into(),
        version: foveonic::support::version_label(),
        initial_context: serde_json::json!({"application_kind":"cli","build":foveonic::support::build_identity(),
            "system":{"status":"pending","os_family":std::env::consts::OS,"architecture":std::env::consts::ARCH},
            "gpu":{"status":"not selected"}}),
    });
    let result = run();
    let success = result.is_ok();
    let status = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            foveonic::support::report_error("cli.run", error.as_ref(), Default::default());
            eprintln!("{error}");
            eprintln!("Support logs: {}", support.log_directory().display());
            ExitCode::FAILURE
        }
    };
    support.shutdown(success);
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_cli_resolves_actual_layer_proportions_without_a_color_mode() {
        let parse = |args: &str| options::parse_args(args.split_whitespace().map(Into::into));
        let s = parse("--wb Sunlight --mono-mix 0,0,1 --mono-noise 0 --mono-banding 4")
            .unwrap()
            .0;
        assert!(s.is_monochrome());
        assert_eq!(s.monochrome.mix, [0., 0., 1.]);
        assert_eq!(s.monochrome.noise, 0);
        assert_eq!(s.monochrome.banding, 4);
        assert_eq!(
            parse("--wb Sunlight --mono-mix 2,1,1")
                .unwrap()
                .0
                .monochrome
                .mix,
            [0.5, 0.25, 0.25]
        );
        for bad in [
            "--mono-mix 0,0,0",
            "--mono-mix 1,1",
            "--mono-mix -1,1,1",
            "--mono-mix NaN,1,1",
            "--mono-noise 5",
            "--mono-banding 5",
            "--rendering invalid",
        ] {
            assert!(parse(&format!("--wb Sunlight {bad}")).is_err(), "{bad}");
        }
        // An omitted color mode stays As Shot; the photograph supplies it at render.
        assert_eq!(
            parse("--wb Sunlight --rendering color")
                .unwrap()
                .0
                .color_mode,
            foveonic::render::AS_SHOT
        );
    }

    #[test]
    fn controls_are_shared_and_defaults_enable_independent_corrections() {
        let parse = |args: &str| options::parse_args(args.split_whitespace().map(OsString::from));
        let (neutral, paths, profiling) = parse("--wb Sunlight --mode Standard").unwrap();
        assert_eq!(profiling, Mode::Off);
        assert_eq!(
            parse("--profile wall --wb Sunlight --mode Standard")
                .unwrap()
                .2,
            Mode::Wall
        );
        assert_eq!(
            parse("--profile gpu --wb Sunlight --mode Standard")
                .unwrap()
                .2,
            Mode::Gpu
        );
        assert!(parse("--profile invalid --wb Sunlight --mode Standard").is_err());
        assert!(paths.is_empty());
        assert_eq!(neutral.exposure, 0.);
        assert_eq!(neutral.saturation, 1.);
        assert_eq!(neutral.color_dq_gain, None);
        assert_eq!(neutral.highlight_threshold_ev, None);
        assert_eq!(neutral.sharpen_amount, None);
        assert_eq!(neutral.repair, Some(RepairThreshold::Camera));
        assert!(neutral.despeckle && neutral.highlight_restoration && neutral.row_correction);
        let rows_off = parse("--wb Sunlight --mode Standard --no-row-correction")
            .unwrap()
            .0;
        assert!(
            !rows_off.row_correction
                && rows_off.despeckle
                && rows_off.highlight_restoration
                && rows_off.repair.is_some()
        );
        assert!(
            parse("--wb Sunlight --mode Standard --no-row-correction --row-correction")
                .unwrap()
                .0
                .row_correction
        );
        let off = parse("--wb Sunlight --mode Standard --no-highlight-restoration")
            .unwrap()
            .0;
        assert!(!off.highlight_restoration && off.repair.is_some() && off.despeckle);
        assert!(
            parse(
                "--wb Sunlight --mode Standard --no-highlight-restoration --highlight-restoration"
            )
            .unwrap()
            .0
            .highlight_restoration
        );
        for ev in [-2., -1., 0., 1., 2.] {
            let manual = parse(&format!(
                "--wb Sunlight --mode Standard --highlight-threshold {ev}"
            ))
            .unwrap()
            .0;
            assert_eq!(manual.highlight_threshold_ev, Some(ev));
            assert!(manual.highlight_restoration);
            assert_eq!(manual.tone, neutral.tone);
        }
        let off = parse(
            "--wb Sunlight --mode Standard --highlight-threshold 1 --no-highlight-restoration",
        )
        .unwrap()
        .0;
        assert_eq!(off.highlight_threshold_ev, Some(1.));
        assert!(!off.highlight_restoration);
        assert_eq!(
            parse(
                "--wb Sunlight --mode Standard --highlight-threshold 1 --highlight-threshold auto"
            )
            .unwrap()
            .0,
            neutral
        );
        assert!(parse("--wb Sunlight --mode Standard --highlight-threshold").is_err());
        let disabled = parse("--wb Sunlight --mode Standard --no-repair --no-despeckle")
            .unwrap()
            .0;
        assert!(disabled.repair.is_none() && !disabled.despeckle);
        let restored =
            parse("--wb Sunlight --mode Standard --no-repair --repair --no-despeckle --despeckle")
                .unwrap()
                .0;
        assert_eq!(restored.repair, Some(RepairThreshold::Camera));
        assert!(restored.despeckle);
        assert!(neutral.reconstruction.is_none());
        assert_eq!(
            parse("--wb Sunlight --mode Standard --repair")
                .unwrap()
                .0
                .repair,
            Some(RepairThreshold::Camera)
        );
        assert_eq!(
            parse("--wb Sunlight --mode Standard --repair-badness 2")
                .unwrap()
                .0
                .repair,
            Some(RepairThreshold::Manual(2))
        );
        assert_eq!(
            parse("--wb Sunlight --mode Standard --reconstruction")
                .unwrap()
                .0
                .reconstruction,
            Some(Default::default())
        );
        assert_eq!(
            parse(
                "--wb Sunlight --mode Standard --chroma-noise 1 --luma-noise 4 --smooth-crisp 0.75"
            )
            .unwrap()
            .0
            .reconstruction,
            Some(foveonic::noise::Controls {
                chroma: 1,
                luminance: 4,
                detail: 0.75,
                ..Default::default()
            })
        );
        for banding in 0..=4 {
            let settings = parse(&format!(
                "--wb Sunlight --mode Standard --banding-noise {banding}"
            ))
            .unwrap()
            .0;
            assert_eq!(settings.reconstruction.unwrap().banding, banding);
            assert!(settings.row_correction);
        }
        assert!(neutral.parameters.output_size.is_none());
        let (settings, paths, _) = parse("a.x3f --wb Auto --mode Vivid --contrast 0.5 --shadows -1 --highlights 1 --saturation 1.2 --color-dq-gain 1.5 --repair-badness 8 --sharpen 0.5 --size 600x400 b.x3f").unwrap();
        assert_eq!(paths, [PathBuf::from("a.x3f"), PathBuf::from("b.x3f")]);
        assert_eq!(settings.tone.contrast, 0.5);
        assert_eq!(settings.tone.shadows, -1.);
        assert_eq!(settings.tone.highlights, 1.);
        assert_eq!(settings.parameters.output_size, Some([600, 400]));
        assert_eq!(settings.color_dq_gain, Some(1.5));
        assert_eq!(
            parse("--wb Sunlight --mode Standard --color-dq-gain 0")
                .unwrap()
                .0
                .color_dq_gain,
            Some(0.)
        );
        for (option, amount) in [("auto", None), ("off", Some(0.)), ("0.75", Some(0.75))] {
            let settings = parse(&format!("--wb Sunlight --mode Standard --sharpen {option}"))
                .unwrap()
                .0;
            assert_eq!(settings.sharpen_amount, amount);
        }
        for (option, destination) in [
            ("camera", None),
            ("srgb", Some(foveonic::render::TiffColorSpace::Srgb)),
            (
                "adobe-rgb",
                Some(foveonic::render::TiffColorSpace::AdobeRgb),
            ),
            (
                "prophoto-rgb",
                Some(foveonic::render::TiffColorSpace::ProPhotoRgb),
            ),
        ] {
            let settings = parse(&format!(
                "--wb Sunlight --mode Standard --tiff-color-space {option}"
            ))
            .unwrap()
            .0;
            assert_eq!(settings.parameters.tiff_color_space, destination);
        }
        for invalid in [
            "--sharpen invalid",
            "--tiff-color-space invalid",
            "--highlight-threshold NaN",
            "--highlight-threshold inf",
            "--highlight-threshold -inf",
            "--highlight-threshold -2.01",
            "--highlight-threshold 2.01",
            "--highlight-threshold unknown",
            "--contrast NaN",
            "--shadows 3",
            "--channel-gains 1,1,1", // retired CLI option
            "--sensor-gain 1",
            "--processing-quality speed", // exports always render at Quality
            "--saturation -1",
            "--color-dq-gain -1",
            "--color-dq-gain NaN",
            "--color-dq-gain inf",
            "--repair-badness 16",
            "--banding-noise 5",
            "--banding-noise -1",
            "--banding-noise 1.5",
            "--sharpen NaN",
            "--size 0x400",
            "--chroma-noise 5",
            "--luma-noise 5",
            "--smooth-crisp -1",
            "--smooth-crisp NaN",
        ] {
            assert!(
                parse(&format!("--wb Sunlight --mode Standard {invalid}")).is_err(),
                "{invalid}"
            );
        }
        assert_eq!(
            parse("").unwrap().0.white_balance,
            foveonic::render::AS_SHOT
        );
    }

    #[test]
    fn batch_scans_one_level_in_name_order() {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        std::fs::create_dir(&input).unwrap();
        std::fs::write(input.join("b.X3F"), b"").unwrap();
        std::fs::write(input.join("a.x3f"), b"").unwrap();
        std::fs::write(input.join("ignore.jpg"), b"").unwrap();
        std::fs::create_dir(input.join("nested")).unwrap();
        std::fs::write(input.join("nested/c.x3f"), b"").unwrap();
        assert_eq!(
            batch_inputs(std::slice::from_ref(&input)).unwrap(),
            [input.join("a.x3f"), input.join("b.X3F")]
        );
        assert!(batch_inputs(&[root.path().join("missing")]).is_err());
        assert!(batch_inputs(&[input.join("nested").join("none")]).is_err());
    }
}

#[cfg(test)]
#[test]
fn color_sensitivity_cli_preserves_the_selected_rendering() {
    let args = [
        "--wb",
        "Sunlight",
        "--mode",
        "Standard",
        "--color-sensitivity",
        "0.2,0.1,0,-0.3,0,0,0.05,0.1",
    ]
    .into_iter()
    .map(OsString::from);
    let (settings, _, _) = options::parse_args(args).unwrap();
    assert_eq!(settings.rendering, foveonic::render::Rendering::Color);
    assert_eq!(
        settings.photographic.color_editor,
        foveonic::render::ColorEditorControls::from_lightness([
            0.2,
            (0.2 + 0.) * 0.5,
            0.,
            -0.3,
            0.,
            0.,
            (0. + 0.1) * 0.5,
            0.1
        ])
    );
}

#[cfg(test)]
#[test]
fn encoding_flags_leave_photographic_options_and_inputs_intact() {
    let args = [
        "--format",
        "jxl",
        "--wb",
        "Sunlight",
        "photo.x3f",
        "--jxl-lossy",
        "--jxl-quality",
        "92",
        "--jxl-effort",
        "9",
        "--exposure",
        "-0.5",
    ];
    let (options, rest) = parse_export_options(args.into_iter().map(OsString::from)).unwrap();
    let encoding = options.output.encoding;
    assert_eq!(options.format, Some(foveonic::output::Format::Jxl));
    assert_eq!(options.output.conflict, ConflictPolicy::Rename);
    assert_eq!(encoding.jxl_quality, 92);
    assert_eq!(encoding.jxl_effort, 9);
    assert!(!encoding.jxl_lossless);
    assert_eq!(
        rest,
        ["--wb", "Sunlight", "photo.x3f", "--exposure", "-0.5"].map(OsString::from)
    );
    encoding.validate(options.format.unwrap()).unwrap();
    let (options, _) = parse_export_options(
        ["--format", "dng", "--conflict", "overwrite"]
            .into_iter()
            .map(OsString::from),
    )
    .unwrap();
    assert_eq!(options.format, Some(foveonic::output::Format::Dng));
    assert_eq!(options.output.conflict, ConflictPolicy::Overwrite);
    for args in [
        vec!["--format", "avif"],
        vec!["--png-depth", "10"],
        vec!["--jpeg-quality"],
        vec!["--tiff-compression", "jpeg"],
        vec!["--conflict", "keep"],
    ] {
        assert!(parse_export_options(args.into_iter().map(OsString::from)).is_err());
    }
}
