//! Inspects supported X3Fs and exports photographs or linear DNG through shared rendering settings.

mod options;
use foveonic::export;
use foveonic::files::ConflictPolicy;
use foveonic::output::Format;
use foveonic::profile::{self, Mode, Profile};
use foveonic::render::{controls, Engine, RenderParameters};
use foveonic::shared_settings::{self, RecipeSource};
use foveonic::source::{Result, Source};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: foveonic inspect INPUT.x3f
       foveonic convert INPUT_OR_DIR... [--recipe RECIPE] [--output DIR] [OPTIONS]
       foveonic render INPUT.x3f OUTPUT.{tiff,jpg,png,jxl,dng} [--recipe RECIPE] [OPTIONS]

convert writes each photo beside its original, or into --output DIR, under the
input's stem with the chosen format's extension (TIFF by default). A name already
taken gets a -1, -2 suffix, unless --conflict overwrite replaces it. Directories are
scanned nonrecursively for .x3f files. A conversion continues past a photo that
fails and reports each failure. render writes one photo to exactly OUTPUT, takes
the format from its extension and refuses an existing output unless --conflict
overwrite is given. Outputs are published only once complete.

Each photograph starts from the recipe --recipe names, and the editing options
below change it:
  camera        the camera's defaults (default)
  defaults      the app's defaults for the photo's camera family
  preset:NAME   the app's preset NAME over the app's family defaults
  sidecar       the photo's saved edits as the app opens them, or the app's
                defaults when it has none. Saved edits that cannot be read
                fail that photo
Presets and defaults come from the app's settings. Without them, photos start
from the camera's defaults. A photo takes the options its camera offers. It
keeps its camera's value for a choice its camera lacks or a value out of its
range, and says so, and --verbose also lists options its camera architecture
does not have.

Output options:
  --recipe RECIPE           camera (default), defaults, preset:NAME or sidecar
  --output DIR              convert into DIR instead of beside each original
  --format FORMAT           convert's format: tiff (default), jpeg, png, jxl or dng
  --conflict POLICY         rename (default) or overwrite existing outputs
  --jpeg-quality N          1..100, default 95
  --png-depth N             8 or 16, default 16
  --jxl-lossless            Preserve exact RGB16 samples (default)
  --jxl-lossy               Use perceptual lossy JPEG XL compression
  --jxl-quality N           Lossy quality 1..100, default 90
  --jxl-effort N            Compression effort 1..11, default 7. 11 is extremely slow
  --tiff-compression NAME   none (default), lzw or zip. All preserve RGB16
  --tiff-color-space NAME   TIFF, PNG and JPEG colors: camera (default), srgb,
                            adobe-rgb or prophoto-rgb
  --size WIDTHxHEIGHT       Exact final dimensions
  --adaptive-black-limit N, --adaptive-shadow-limit N,
  --adaptive-highlight-limit N, --adaptive-white-limit N
                            Adaptive tone caps for both profiles, each 0..1
  --profile MODE            off (default), wall, or synchronized gpu diagnostics
  --verbose                 Also list options a photo's camera architecture lacks
  --help                    Show this help

Editing options:";

fn print_help() {
    println!("{USAGE}\n{}", foveonic::render::controls::help());
}

/// Directories are scanned one level deep for originals, in name order.
fn conversion_inputs(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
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
        return Err("no input files to convert".into());
    }
    Ok(files)
}

/// The command's options that are not editing controls: the recipe, where
/// and how outputs are written, how they render and what is reported.
struct ExportOptions {
    recipe: RecipeSource,
    output_folder: Option<PathBuf>,
    format: Option<Format>,
    output: export::OutputOptions,
    parameters: RenderParameters,
    profiling: Mode,
    verbose: bool,
}

fn parse_recipe(name: &str) -> Result<RecipeSource> {
    Ok(match name {
        "camera" => RecipeSource::Camera,
        "defaults" => RecipeSource::Defaults,
        "sidecar" => RecipeSource::Sidecar,
        _ => match name.strip_prefix("preset:") {
            Some(preset) if !preset.is_empty() => RecipeSource::Preset(preset.into()),
            _ => return Err("recipe must be camera, defaults, preset:NAME or sidecar".into()),
        },
    })
}

fn parse_export_options(
    args: impl Iterator<Item = OsString>,
) -> Result<(ExportOptions, Vec<OsString>)> {
    use foveonic::output::{BitDepth, TiffCompression};
    use foveonic::render::TiffColorSpace;
    let mut options = ExportOptions {
        recipe: RecipeSource::Camera,
        output_folder: None,
        format: None,
        output: export::OutputOptions {
            conflict: ConflictPolicy::Rename,
            ..Default::default()
        },
        parameters: RenderParameters::default(),
        profiling: Mode::Off,
        verbose: false,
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
        let tuning = &mut options.parameters.adaptive_tone_tuning;
        let limit: Option<fn(&mut foveonic::render::AdaptiveToneLimits) -> &mut f32> = match flag {
            "--adaptive-black-limit" => Some(|limits| &mut limits.blacks),
            "--adaptive-shadow-limit" => Some(|limits| &mut limits.shadows),
            "--adaptive-highlight-limit" => Some(|limits| &mut limits.highlights),
            "--adaptive-white-limit" => Some(|limits| &mut limits.whites),
            _ => None,
        };
        if let Some(limit) = limit {
            let amount: f32 = next_value()?.parse()?;
            *limit(&mut tuning.natural) = amount;
            *limit(&mut tuning.strong) = amount;
            tuning
                .validate()
                .map_err(|error| format!("{flag}: {error}"))?;
            continue;
        }
        match flag {
            "--jxl-lossless" => options.output.encoding.jxl_lossless = true,
            "--jxl-lossy" => options.output.encoding.jxl_lossless = false,
            "--verbose" => options.verbose = true,
            "--profile" => options.profiling = next_value()?.parse()?,
            "--recipe" => options.recipe = parse_recipe(&next_value()?)?,
            "--output" => options.output_folder = Some(next_value()?.into()),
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
            "--tiff-color-space" => {
                options.parameters.tiff_color_space = match next_value()?.as_str() {
                    "camera" => None,
                    "srgb" => Some(TiffColorSpace::Srgb),
                    "adobe-rgb" => Some(TiffColorSpace::AdobeRgb),
                    "prophoto-rgb" => Some(TiffColorSpace::ProPhotoRgb),
                    _ => {
                        return Err(
                            "TIFF color space must be camera, srgb, adobe-rgb or prophoto-rgb"
                                .into(),
                        )
                    }
                }
            }
            "--size" => {
                let size = next_value()?;
                let (width, height) = size.split_once('x').ok_or("--size needs WIDTHxHEIGHT")?;
                let size = [width.parse()?, height.parse()?];
                if size.contains(&0) {
                    return Err("output dimensions must be nonzero".into());
                }
                options.parameters.output_size = Some(size);
            }
            _ => rest.push(arg),
        }
    }
    Ok((options, rest))
}

/// Say which entries a photo did not take: those the person needs to know
/// about always, and with `verbose` every one.
fn report_skipped(input: &Path, skipped: &[controls::Skipped], verbose: bool) {
    for entry in skipped
        .iter()
        .filter(|entry| verbose || entry.why.reported())
    {
        eprintln!("{}: kept the camera's {entry}", input.display());
    }
}

/// The app's presets and defaults. Without its settings file there are none.
fn app_library() -> shared_settings::Library {
    shared_settings::storage_directory()
        .map(|directory| {
            shared_settings::SharedSettings::load(&directory.join(shared_settings::FILE))
        })
        .unwrap_or_default()
        .editor
}

/// Convert every input as one batch of export jobs, and report each
/// input's result by its index as it finishes. Every output name is
/// reserved before any photo renders, so photos that share a stem get
/// distinct outputs whatever order they finish in. Returns the GPU's name.
fn convert(
    inputs: &[PathBuf],
    conversion: &export::Conversion,
    (profiling, verbose): (Mode, bool),
    mut report: impl FnMut(usize, Result<PathBuf>),
) -> Result<String> {
    let plans = export::plan_conversion(inputs, conversion, &app_library())?;
    if let export::Destination::Folder(folder) = &conversion.destination {
        std::fs::create_dir_all(folder)?;
    }
    let mut exporter = export::Exporter::new(session_engine(profiling)?);
    let mut planned = Vec::new();
    for (index, plan) in plans.into_iter().enumerate() {
        match plan {
            Ok((export, skipped)) => {
                report_skipped(&inputs[index], &skipped, verbose);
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
    if command == "inspect" {
        let path = args.next().ok_or(USAGE)?;
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        let source = open_source(Path::new(&path))?;
        let mut output = std::io::stdout().lock();
        serde_json::to_writer_pretty(&mut output, source.metadata.as_ref())?;
        writeln!(output)?;
        return Ok(());
    }
    let (options, control_args) = parse_export_options(args)?;
    let editing = options::parse(&control_args)?;
    let conversion = |destination, format| export::Conversion {
        recipe: options.recipe.clone(),
        entries: editing.entries.clone(),
        parameters: options.parameters.clone(),
        destination,
        format,
        options: options.output,
    };
    let reporting = (options.profiling, options.verbose);
    match command.to_str() {
        Some("render") => {
            let [input, destination] =
                <[PathBuf; 2]>::try_from(editing.paths).map_err(|_| USAGE)?;
            let format = Format::from_extension(&destination)?;
            if options.format.is_some_and(|requested| requested != format) {
                return Err("format does not match output extension".into());
            }
            if options.output_folder.is_some() {
                return Err("render writes to its OUTPUT; --output is for convert".into());
            }
            foveonic::support::update_context(
                "command",
                serde_json::json!({"command":"render","source":input.to_string_lossy(),"destination":destination.to_string_lossy(),"format":format,"encoding":options.output.encoding,"conflict":options.output.conflict}),
            );
            let mut result = Ok(());
            let adapter = convert(
                &[input],
                &conversion(export::Destination::File(destination.clone()), format),
                reporting,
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
        Some("convert") => {
            let inputs = conversion_inputs(&editing.paths)?;
            let destination = match &options.output_folder {
                Some(folder) => {
                    if folder.exists() && !folder.is_dir() {
                        return Err("--output is not a directory".into());
                    }
                    export::Destination::Folder(folder.clone())
                }
                None => export::Destination::BesideOriginals,
            };
            let format = options.format.unwrap_or(Format::Tiff);
            let count = |index: usize| format!("[{}/{}]", index + 1, inputs.len());
            let mut failed = 0;
            convert(
                &inputs,
                &conversion(destination, format),
                reporting,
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
    fn directories_are_scanned_one_level_in_name_order() {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        std::fs::create_dir(&input).unwrap();
        std::fs::write(input.join("b.X3F"), b"").unwrap();
        std::fs::write(input.join("a.x3f"), b"").unwrap();
        std::fs::write(input.join("ignore.jpg"), b"").unwrap();
        std::fs::create_dir(input.join("nested")).unwrap();
        std::fs::write(input.join("nested/c.x3f"), b"").unwrap();
        assert_eq!(
            conversion_inputs(std::slice::from_ref(&input)).unwrap(),
            [input.join("a.x3f"), input.join("b.X3F")]
        );
        assert!(conversion_inputs(&[root.path().join("missing")]).is_err());
        assert!(conversion_inputs(&[input.join("nested").join("none")]).is_err());
    }

    #[test]
    fn sidecar_white_balance_override_replaces_only_the_pick_when_accepted() {
        use foveonic::{
            render::{camera_settings, WhiteBalanceBias},
            sidecar,
            source::{Metadata, ProcessingFamily},
        };
        let mut record = Metadata::synthetic(
            ProcessingFamily::Merrill,
            [1, 1],
            [
                ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
                ("WB_DESC".into(), "Sunlight".into()),
                ("CM_DESC".into(), "Standard".into()),
            ]
            .into(),
        )
        .record;
        record.offers.white_balances = vec!["Sunlight".into(), "Shade".into()];
        let mut saved = camera_settings(&record, None).unwrap();
        saved.white_balance = "Sunlight".into();
        saved.white_balance_bias = WhiteBalanceBias {
            neutral: Some([1.1, 1., 0.7]),
            warmth: 0.3,
            tint: -0.2,
        };
        let reopened = sidecar::decode(&sidecar::encode(&saved).unwrap()).unwrap();
        let open = |args: &[&str]| {
            let (export, rest) = parse_export_options(args.iter().map(OsString::from)).unwrap();
            let editing = options::parse(&rest).unwrap();
            shared_settings::Library::default()
                .recipe_for(&export.recipe, &record, Some(&reopened), &editing.entries)
                .unwrap()
        };
        let (untouched, skipped) = open(&["--recipe", "sidecar"]);
        assert!(skipped.is_empty());
        assert_eq!(untouched, saved);
        let (rejected, skipped) = open(&["--recipe", "sidecar", "--wb", "Underwater"]);
        assert_eq!(skipped.len(), 1);
        assert_eq!(rejected, saved);
        for option in ["Sunlight", "Shade"] {
            let (edited, skipped) = open(&["--recipe", "sidecar", "--wb", option]);
            assert!(skipped.is_empty());
            let mut expected = saved.clone();
            expected.white_balance = option.into();
            expected.white_balance_bias.neutral = None;
            assert_eq!(edited, expected);
        }
    }

    #[test]
    fn output_and_render_options_leave_editing_options_and_inputs_intact() {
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
            "--tiff-color-space",
            "adobe-rgb",
            "--size",
            "600x400",
            "--adaptive-white-limit",
            "0.4",
            "--verbose",
            "--profile",
            "wall",
        ];
        let (options, rest) = parse_export_options(args.into_iter().map(OsString::from)).unwrap();
        let encoding = options.output.encoding;
        assert_eq!(options.format, Some(foveonic::output::Format::Jxl));
        assert_eq!(options.output.conflict, ConflictPolicy::Rename);
        assert_eq!(encoding.jxl_quality, 92);
        assert_eq!(encoding.jxl_effort, 9);
        assert!(!encoding.jxl_lossless);
        assert_eq!(
            options.parameters.tiff_color_space,
            Some(foveonic::render::TiffColorSpace::AdobeRgb)
        );
        assert_eq!(options.parameters.output_size, Some([600, 400]));
        let tuning = options.parameters.adaptive_tone_tuning;
        assert_eq!((tuning.natural.whites, tuning.strong.whites), (0.4, 0.4));
        assert!(options.verbose);
        assert_eq!(options.profiling, Mode::Wall);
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
        assert_eq!(options.recipe, RecipeSource::Camera);
        let (options, _) = parse_export_options(
            ["--recipe", "preset:Soft light", "--output", "out"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        assert_eq!(options.recipe, RecipeSource::Preset("Soft light".into()));
        assert_eq!(options.output_folder, Some(PathBuf::from("out")));
        for (name, recipe) in [
            ("camera", RecipeSource::Camera),
            ("defaults", RecipeSource::Defaults),
            ("sidecar", RecipeSource::Sidecar),
        ] {
            assert_eq!(parse_recipe(name).unwrap(), recipe);
        }
        for args in [
            vec!["--format", "avif"],
            vec!["--png-depth", "10"],
            vec!["--jpeg-quality"],
            vec!["--tiff-compression", "jpeg"],
            vec!["--conflict", "keep"],
            vec!["--tiff-color-space", "invalid"],
            vec!["--size", "0x400"],
            vec!["--size", "600"],
            vec!["--adaptive-black-limit", "NaN"],
            vec!["--recipe", "preset:"],
            vec!["--recipe", "app"],
            vec!["--output"],
        ] {
            assert!(
                parse_export_options(args.iter().map(OsString::from)).is_err(),
                "{args:?}"
            );
        }
    }
}

#[cfg(test)]
mod script_command_lines {
    //! The command lines the profiling cases and help examples pass. They are
    //! the parsers' acceptance tests: a build comparison runs main's cases
    //! against both builds, so a flag they use must keep its name and meaning.

    /// Every case and example file that holds command-line options.
    const SOURCES: &[(&str, &str)] = &[
        (
            "test_inputs.json",
            include_str!("../../../scripts/profiling/test_inputs.json"),
        ),
        (
            "dehaze.json",
            include_str!("../../../scripts/help-examples/dehaze.json"),
        ),
        (
            "saturation-clipping.json",
            include_str!("../../../scripts/help-examples/saturation-clipping.json"),
        ),
        (
            "adaptive-exposure.json",
            include_str!("../../../scripts/help-examples/adaptive-exposure.json"),
        ),
        (
            "row-banding",
            include_str!("../../foveonic-gui/assets/help/row-banding/comparison.json"),
        ),
        (
            "speckles",
            include_str!("../../foveonic-gui/assets/help/speckles/comparison.json"),
        ),
        (
            "highlight-correction",
            include_str!("../../foveonic-gui/assets/help/highlight-correction/comparison.json"),
        ),
    ];

    fn strings(value: &serde_json::Value) -> Vec<String> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Each case's `options`, and each example's `base_args` followed by each
    /// variant's `args`, labelled by where they came from.
    fn all() -> Vec<(String, Vec<String>)> {
        fn walk(label: &str, value: &serde_json::Value, found: &mut Vec<(String, Vec<String>)>) {
            match value {
                serde_json::Value::Object(object) => {
                    if let Some(options) = object.get("options") {
                        found.push((label.into(), strings(options)));
                    }
                    if let Some(base) = object.get("base_args") {
                        let base = strings(base);
                        found.push((label.into(), base.clone()));
                        for variant in object
                            .get("variants")
                            .and_then(|variants| variants.as_array())
                            .into_iter()
                            .flatten()
                        {
                            let mut args = base.clone();
                            args.extend(strings(&variant["args"]));
                            found.push((label.into(), args));
                        }
                    }
                    for child in object.values() {
                        walk(label, child, found);
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        walk(label, item, found);
                    }
                }
                _ => (),
            }
        }
        let mut found = Vec::new();
        for &(label, text) in SOURCES {
            walk(label, &serde_json::from_str(text).unwrap(), &mut found);
        }
        found
    }

    /// Sample command lines for photographic controls and export options.
    const EVERY_FLAG: &[&[&str]] = &[
        &["--auto-exposure"],
        &["--prevent-color-clipping"],
        &["--no-prevent-color-clipping"],
        &["--noise"],
        &["--no-noise"],
        &["--detail-restoration"],
        &["--no-detail-restoration"],
        &["--despeckle"],
        &["--no-despeckle"],
        &["--highlight-restoration"],
        &["--no-highlight-restoration"],
        &["--row-correction"],
        &["--no-row-correction"],
        &["--wb", "Shade"],
        &["--mode", "Vivid"],
        &["--rendering", "monochrome"],
        &["--mono-mix", "1,1,2"],
        &["--mono-noise", "3"],
        &["--mono-banding", "1"],
        &["--exposure", "0.5"],
        &["--auto-exposure-compensation", "dial"],
        &["--blacks", "0.2"],
        &["--hdr-shadows", "0.3"],
        &["--hdr-highlights", "-0.3"],
        &["--whites", "-0.2"],
        &["--tone-method", "universal"],
        &["--base-response", "natural"],
        &["--saturation-method", "universal"],
        &["--universal-saturation", "1.5"],
        &["--saturation-contrast", "0.5"],
        &["--saturation-shadows", "0.5"],
        &["--saturation-midtones", "-0.5"],
        &["--saturation-highlights", "1"],
        &["--adaptive-black-limit", "0.4"],
        &["--adaptive-shadow-limit", "0.4"],
        &["--adaptive-highlight-limit", "0.4"],
        &["--adaptive-white-limit", "0.4"],
        &["--sharpen-method", "universal"],
        &["--universal-sharpen", "2"],
        &["--sharpen-radius", "1.5"],
        &["--sharpen-threshold", "0.05"],
        &["--halo-suppression", "0.7"],
        &["--local-contrast", "0.4"],
        &["--dehaze", "40"],
        &["--haze-color", "auto"],
        &["--haze-color", "0.1,0.2,0.3"],
        &["--color-sensitivity", "0.2,0.1,0,-0.3,0,0,0.05,0.1"],
        &["--contrast", "0.5"],
        &["--shadows", "-1"],
        &["--highlights", "1"],
        &["--highlight-threshold", "1"],
        &["--highlight-threshold", "auto"],
        &["--highlight-mode", "classic"],
        &["--highlight-mode", "color-field-local"],
        &["--highlight-mode", "color-field-global"],
        &["--color-field-selectivity", "0.5"],
        &["--saturation", "1.2"],
        &["--fine-detail", "3"],
        &["--coarse-detail", "0.5"],
        &["--fine-size", "1.5"],
        &["--coarse-size", "0.5"],
        &["--merrill-banding-method", "directional"],
        &["--merrill-noise-method", "rows-columns"],
        &["--chroma-noise", "1"],
        &["--luma-noise", "4"],
        &["--banding-noise", "3"],
        &["--mono-smoothness", "0.25"],
        &["--smooth-crisp", "0.75"],
        &["--sharpen", "auto"],
        &["--sharpen", "off"],
        &["--sharpen", "0.75"],
        &["--tiff-color-space", "adobe-rgb"],
        &["--size", "600x400"],
    ];

    #[test]
    fn every_script_command_line_parses() {
        let lines = all();
        assert!(lines.len() > 40, "found {} command lines", lines.len());
        let flags = EVERY_FLAG.iter().map(|flag| {
            (
                "flag".to_string(),
                flag.iter().map(|s| s.to_string()).collect(),
            )
        });
        for (label, args) in lines.into_iter().chain(flags) {
            let args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
            // The profiling examples parse their cases' options alone, so
            // those cannot hold the command line's output options.
            let parsed = if label == "test_inputs.json" {
                super::options::parse(&args)
            } else {
                super::parse_export_options(args.iter().cloned())
                    .and_then(|(_, editing)| super::options::parse(&editing))
            };
            parsed.unwrap_or_else(|error| panic!("{label} {args:?}: {error}"));
        }
    }
}
