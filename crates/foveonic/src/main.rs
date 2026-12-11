//! Inspects supported X3Fs and exports photographs or linear DNG through shared rendering settings.

mod options;
use foveonic::export;
use foveonic::importing::ConflictPolicy;
use foveonic::output::Format;
use foveonic::profile::{self, Mode, Profile};
#[cfg(test)]
use foveonic::render::RepairThreshold;
use foveonic::render::{Engine, NativePhoto};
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
Each photograph starts from its camera defaults, as in the app. --wb and --mode
default to As Shot, the choices recorded in the file. Classic monochrome ignores
--wb. Merrill --mono-* options select monochrome automatically. Classic uses its camera mixture and rejects overrides.
Quattro supports white balance, camera color modes, tone, saturation,
chroma and luminance noise, native Smooth/Crisp detail and sharpening, with camera-derived ISO controls.

Options (also available for batch):
  --tone-method METHOD      reference (default) or universal tone
  --base-response RESPONSE  camera (default), natural or strong (Merrill Universal tone)
  --adaptive-black-limit AMOUNT   Override both profile caps, 0..1
  --adaptive-shadow-limit AMOUNT  Override both profile caps, 0..1
  --adaptive-highlight-limit AMOUNT  Override both profile caps, 0..1
  --adaptive-white-limit AMOUNT  Override both profile caps, 0..1
  --blacks VALUE            Shared HDR -1..1, default 0
  --hdr-shadows VALUE       Shared HDR -1..1, default 0
  --hdr-highlights VALUE    Shared HDR -1..1, default 0
  --whites VALUE            Shared HDR -1..1, default 0
  --local-contrast VALUE    -1..1, default 0. Shared multiscale contrast
  --dehaze VALUE            -100..100, default 0. Remove or add haze
  --haze-color VALUE        auto or R,G,B in normalized linear sRGB
                            HDR, Local Contrast and Universal sharpening bake into DNG
  --color-sensitivity VALUES Eight amounts -1..1: Red,Orange,Yellow,Green,Cyan,Blue,Purple,Magenta\n                            Color/mono sensitivity is baked into DNG
  --sharpen-method METHOD   reference (default) or universal
  --universal-sharpen VALUE 0..4, default 0
  --sharpen-radius PIXELS   Universal Gaussian sigma 0.3..4, default 0.8
  --sharpen-threshold VALUE Universal threshold 0..0.2, default 0.01
  --halo-suppression VALUE  Universal halo suppression 0..1, default 0.5
                            Universal sharpening runs before camera tone
  --exposure STOPS           Default 0
  --auto-exposure            Use inverse capture exposure compensation per photo
  --auto-exposure-compensation MODE  bracket, dial or both (default both)
  --contrast VALUE          -2..2, default 0
  --shadows VALUE           -2..2, default 0
  --highlights VALUE        -2..2, default 0
  --rendering MODE          color (default) or monochrome
  --mono-mix R,G,B          Nonnegative sensor-layer amounts, normalized to one
  --mono-noise N            Mono histogram-noise preset 0..4 (default 2, 0 skips)
  --mono-banding N          Mono column-correction preset 0..4 (default 2)
  --saturation FACTOR       Reference amount, nonnegative, default 1
  --saturation-method METHOD reference (default) or universal, independent of tone
  --universal-saturation N   Processing amount, -1..2 (GUI +1 maps to +2), default 0
  --saturation-contrast N    Universal colorfulness contrast, -1..1, default 0
  --saturation-shadows N     Universal shadow amount, -1..2, default 0
  --saturation-midtones N    Universal midtone amount, -1..2, default 0
  --saturation-highlights N  Universal highlight amount, -1..2, default 0
  --prevent-color-clipping  Protect Universal/Color Range saturation (default)
  --no-prevent-color-clipping Unlock saturation while retaining the shoulder
  --color-dq-gain FACTOR     Override native ColorDQ gain (0 off). Reconstruction defaults to auto
  --repair                  Camera-derived ordered repair (default on)
  --no-repair               Disable camera-record repair
  --despeckle               Detect and correct remaining speckles (default on)
  --no-despeckle            Disable dynamic speckle correction
  --highlight-restoration   Restore original clipped-layer color (default on)
  --no-highlight-restoration Disable clipped-layer restoration and neutralization
  --highlight-threshold EV  Merrill classic method: -2..2 relative to camera threshold, or auto
  --highlight-mode MODE     classic (default), color-field-local, or color-field-global
  --color-field-selectivity N 0..1 selection strength (default 0: original behavior)
                            Higher rejects more inconsistent evidence
  --row-correction          Reduce additive per-row sensor banding (default on)
  --no-row-correction       Disable per-row banding correction
  --repair-badness MIN       Enable ordered repair with a manual cutoff in 0..15
  --reconstruction          Enable noise/detail processing (on by default)
  --fine-detail FACTOR      Fine texture restoration 0..2, default 1
  --coarse-detail FACTOR    Coarse texture restoration 0..2, default 1
  --fine-size FACTOR        Fine boundary size 0.5..2, default 1
  --coarse-size FACTOR      Coarse boundary size 0.5..2, default 1
  --chroma-noise CHOICE      Chroma cleanup 0..4, default 2. Enables reconstruction
  --merrill-banding-method NAME  reference (default) or directional
  --merrill-noise-method NAME  reference (default), rows, or rows-columns. Enables reconstruction
  --luma-noise CHOICE        Luma cleanup 0..4, default 2. Enables reconstruction
  --banding-noise CHOICE     Column-noise preset 0..4, default 2. Enables reconstruction
  --mono-smoothness VALUE    Quattro monochrome Smooth/Crisp 0..1, default from file or 0.5
  --smooth-crisp FACTOR     Quattro Smooth/Crisp 0..1 (default from file or 0.5)
  --sharpen AMOUNT           auto, off, or manual amount (Quattro -2..2, default from file)
  --highlight-amount VALUE  Quattro highlight recovery 0..1, default from file or 1
  --format FORMAT           Batch format: tiff (default), jpeg, png, jxl or dng
  --conflict POLICY         rename (default) or overwrite existing outputs
  --jpeg-quality N          1..100, default 95
  --png-depth N             8 or 16, default 16
  --jxl-lossless            Preserve exact RGB16 samples (default)
  --jxl-lossy               Use perceptual lossy JPEG XL compression
  --jxl-quality N           Lossy quality 1..100, default 90
  --jxl-effort N            Compression effort 1..11, default 7. 11 is extremely slow
  --tiff-compression NAME   none (default), lzw or zip. All preserve RGB16
  --tiff-color-space SPACE   camera (default), srgb, adobe-rgb, or prophoto-rgb
  --size WIDTHxHEIGHT       Exact final oriented photographic dimensions, reference photographic resampling
  --profile MODE            off (default), wall, or synchronized gpu diagnostics
  --help                    Show this help";

/// Batch directories are scanned one level deep for originals, in name order.
fn batch_inputs(inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for input in inputs {
        if input.is_dir() {
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(input)? {
                let entry = entry?;
                if entry.file_type()?.is_file()
                    && entry
                        .path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("x3f"))
                {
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
    encoding: foveonic::output::EncodingOptions,
    conflict: ConflictPolicy,
}

impl ExportOptions {
    /// Fail on bad encoder choices once, before any photo opens. The export
    /// path checks them again for every caller.
    fn validate(&self, format: Format) -> Result<()> {
        if format == Format::Dng {
            Ok(())
        } else {
            self.encoding.validate(format)
        }
    }
}

fn parse_export_options(
    args: impl Iterator<Item = OsString>,
) -> Result<(ExportOptions, Vec<OsString>)> {
    use foveonic::output::{BitDepth, TiffCompression};
    let mut options = ExportOptions {
        format: None,
        encoding: Default::default(),
        conflict: ConflictPolicy::Rename,
    };
    let mut rest = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        let flag = arg.to_str().unwrap_or("");
        if flag == "--jxl-lossless" {
            options.encoding.jxl_lossless = true;
            continue;
        }
        if flag == "--jxl-lossy" {
            options.encoding.jxl_lossless = false;
            continue;
        }
        if !matches!(
            flag,
            "--format"
                | "--conflict"
                | "--jpeg-quality"
                | "--png-depth"
                | "--jxl-quality"
                | "--jxl-effort"
                | "--tiff-compression"
        ) {
            rest.push(arg);
            continue;
        }
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {flag}"))?;
        let value = value.to_str().ok_or("export option must be text")?;
        match flag {
            "--format" => {
                options.format = Some(match value {
                    "tif" | "tiff" => Format::Tiff,
                    "jpg" | "jpeg" => Format::Jpeg,
                    "png" => Format::Png,
                    "jxl" => Format::Jxl,
                    "dng" => Format::Dng,
                    _ => return Err("format must be tiff, jpeg, png, jxl or dng".into()),
                });
            }
            "--conflict" => {
                options.conflict = match value {
                    "rename" => ConflictPolicy::Rename,
                    "overwrite" => ConflictPolicy::Overwrite,
                    _ => return Err("conflict must be rename or overwrite".into()),
                }
            }
            "--jpeg-quality" => options.encoding.jpeg_quality = value.parse()?,
            "--png-depth" => {
                options.encoding.png_depth = match value {
                    "8" => BitDepth::Eight,
                    "16" => BitDepth::Sixteen,
                    _ => return Err("PNG depth must be 8 or 16".into()),
                }
            }
            "--jxl-quality" => options.encoding.jxl_quality = value.parse()?,
            "--jxl-effort" => options.encoding.jxl_effort = value.parse()?,
            "--tiff-compression" => {
                options.encoding.tiff_compression = match value {
                    "none" => TiffCompression::None,
                    "lzw" => TiffCompression::Lzw,
                    "zip" | "deflate" => TiffCompression::Zip,
                    _ => return Err("TIFF compression must be none, lzw or zip".into()),
                }
            }
            _ => unreachable!(),
        }
    }
    Ok((options, rest))
}

/// Open one original, start from its camera defaults plus the options, and
/// write it through the app's export path.
fn export_photo(
    engine: &Engine,
    input: &Path,
    control_args: &[OsString],
    (path, format): (&Path, Format),
    options: ExportOptions,
    mode: Mode,
) -> Result<()> {
    let source = open_source(input)?;
    if mode.enabled() {
        eprintln!(
            "{}",
            profile::report(
                "source_load",
                mode,
                serde_json::json!({"source":input,"timings":source.load_timings(),"read_cache_state":"uncontrolled"})
            )
        );
    }
    let (settings, _, _) = options::parse_settings_for_camera(control_args, &source.metadata)?;
    let output = export::Output {
        path: path.to_owned(),
        format,
        encoding: options.encoding,
        // The TIFF space is an output preference, as in the app.
        tiff_color_space: settings.parameters.tiff_color_space,
        conflict: options.conflict,
        sections: Default::default(),
    };
    let mut profile = Profile::new(mode);
    let before = engine.gpu_activity();
    let start = web_time::Instant::now();
    export::write(
        engine,
        &mut NativePhoto::new(source),
        &settings,
        input,
        &output,
        &mut profile,
        |_| {},
    )?;
    if mode.enabled() {
        eprintln!(
            "{}",
            profile::report(
                "export",
                mode,
                serde_json::json!({"source":input,"destination":output.path,"settings":settings,"completed_ms":start.elapsed().as_secs_f64()*1000.,"profile":profile,"activity":engine.gpu_activity().since(before)})
            )
        );
    }
    Ok(())
}

fn cli_operation(input: &Path, phase: &str) -> foveonic::support::OperationContext {
    foveonic::support::OperationContext {
        component: Some("CLI".into()),
        source: Some(input.to_string_lossy().into_owned()),
        phase: Some(phase.into()),
        ..Default::default()
    }
}

fn open_source(input: &Path) -> Result<Source> {
    let _context = tracing::info_span!("cli_source",source=%input.display()).entered();
    Source::open(input).map_err(|error| {
        foveonic::support::reported_error(
            "cli.source",
            error,
            cli_operation(input, "open and decode"),
        )
    })
}

fn configured_engine() -> Result<Engine> {
    let engine = Engine::new()?;
    if let Some(directory) = std::env::var_os("FOVEONIC_CALIBRATION_RESOURCES") {
        engine.with_calibration_resources(directory)
    } else {
        Ok(engine)
    }
}

/// Start the engine, reporting the session when profiling.
fn session_engine(profiling: Mode) -> Result<Engine> {
    let mut setup = Profile::new(profiling);
    let engine = setup.measure("GPU init", configured_engine)?;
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
        println!("{USAGE}");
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
            export_options.validate(format)?;
            let (_settings, extra, profiling) = options::parse_args(control_args.iter().cloned())?;
            if !extra.is_empty() {
                return Err(USAGE.into());
            }
            foveonic::support::update_context(
                "command",
                serde_json::json!({"command":"render","source":Path::new(&path).to_string_lossy(),"destination":destination.to_string_lossy(),"format":format,"encoding":export_options.encoding,"conflict":export_options.conflict}),
            );
            let engine = session_engine(profiling)?;
            export_photo(
                &engine,
                Path::new(&path),
                &control_args,
                (&destination, format),
                export_options,
                profiling,
            )?;
            eprintln!(
                "Saved {} using {}: {}",
                format.label(),
                engine.adapter_name(),
                destination.display()
            );
        }
        Some("batch") => {
            let destination = PathBuf::from(path);
            let (export_options, control_args) = parse_export_options(args)?;
            let format = export_options.format.unwrap_or(Format::Tiff);
            export_options.validate(format)?;
            let (_settings, inputs, profiling) = options::parse_args(control_args.iter().cloned())?;
            if inputs.is_empty() {
                return Err(USAGE.into());
            }
            if destination.exists() && !destination.is_dir() {
                return Err("batch destination is not a directory".into());
            }
            let inputs = batch_inputs(&inputs)?;
            let engine = session_engine(profiling)?;
            std::fs::create_dir_all(&destination)?;
            let mut reserved = foveonic::importing::Reserved::default();
            let mut failed = 0;
            for (index, input) in inputs.iter().enumerate() {
                let count = format!("[{}/{}]", index + 1, inputs.len());
                let result = export::output_path(
                    input,
                    &destination,
                    format,
                    export_options.conflict,
                    &reserved,
                )
                .and_then(|output| {
                    reserved.insert(&output);
                    // Each photo is dropped before the next opens, so memory
                    // does not grow with the number of files.
                    export_photo(
                        &engine,
                        input,
                        &control_args,
                        (&output, format),
                        export_options,
                        profiling,
                    )
                    .map(|()| output)
                });
                match result {
                    Ok(output) => eprintln!("{count} {}", output.display()),
                    Err(error) => {
                        failed += 1;
                        eprintln!("{count} {}: {error}", input.display());
                    }
                }
            }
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
    let encoding = options.encoding;
    assert_eq!(options.format, Some(foveonic::output::Format::Jxl));
    assert_eq!(options.conflict, ConflictPolicy::Rename);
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
    assert_eq!(options.conflict, ConflictPolicy::Overwrite);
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
