//! Runs the command-line binary on an example X3F to check output naming, conflicts, failures, publication and recipes.

use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const PHOTO: &str = "blue-parking-sign.x3f";
/// A small output keeps encoding and writing quick. The render itself is full size.
const RECIPE: [&str; 6] = ["--wb", "Sunlight", "--mode", "Standard", "--size", "96x64"];

/// The example photograph, checked against its maintained identity.
fn photo() -> PathBuf {
    // The library's test helper is not built for this crate's own integration tests.
    let path = PathBuf::from(
        std::env::var_os("FOVEONIC_FIXTURE_DIR")
            .expect("set FOVEONIC_FIXTURE_DIR to the tracked originals, as the test planner does"),
    )
    .join(PHOTO);
    let definitions: serde_json::Value =
        serde_json::from_str(include_str!("../../../scripts/profiling/test_inputs.json")).unwrap();
    let bytes = fs::read(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; see docs/testing-coverage.md", path.display()));
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        definitions["sample_hashes"][PHOTO].as_str().unwrap(),
        "fixture identity: {PHOTO}"
    );
    path
}

/// A home folder of the tests' own, so the binary never reads the
/// person's app settings. Created once and left for the system to clear.
fn home() -> &'static Path {
    static HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    HOME.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

/// Where the app's settings file sits under `home()`, by the platform rule
/// the binary is given through these variables.
fn app_settings() -> PathBuf {
    let folder = if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else if cfg!(windows) {
        home().join("appdata")
    } else {
        home().join("data")
    };
    let id = foveonic::shared_settings::APP_ID;
    let folder = if cfg!(windows) {
        folder.join(id).join("data")
    } else {
        folder.join(id)
    };
    folder.join(foveonic::shared_settings::FILE)
}

fn foveonic(args: &[&Path], options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_foveonic"))
        .env("HOME", home())
        .env("XDG_DATA_HOME", home().join("data"))
        .env("APPDATA", home().join("appdata"))
        .args(args)
        .args(options)
        .args(RECIPE)
        .output()
        .unwrap()
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
#[ignore = "gpu originals"]
fn convert_suffixes_conflicts_and_continues_past_failures() {
    let root = tempfile::tempdir().unwrap();
    let mut inputs = Vec::new();
    for folder in ["first", "second"] {
        let folder = root.path().join(folder);
        fs::create_dir(&folder).unwrap();
        let input = folder.join("photo.x3f");
        fs::copy(photo(), &input).unwrap();
        inputs.push(input);
    }
    let broken = root.path().join("broken.x3f");
    fs::write(&broken, b"not an original").unwrap();
    inputs.insert(1, broken);
    let out = root.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("photo.tiff"), b"keep").unwrap();

    let convert = |inputs: &[PathBuf], options: &[&str]| {
        let mut args = vec![Path::new("convert"), Path::new("--output"), out.as_path()];
        args.extend(inputs.iter().map(PathBuf::as_path));
        foveonic(&args, options)
    };
    let result = convert(&inputs, &[]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(stderr.contains("1 of 3 photos failed"), "{stderr}");
    assert_eq!(fs::read(out.join("photo.tiff")).unwrap(), b"keep");
    assert_eq!(names(&out), ["photo-1.tiff", "photo-2.tiff", "photo.tiff"]);

    inputs.remove(1);
    let result = convert(&inputs, &["--conflict", "overwrite"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    // Overwrite replaces the old outputs, and the second photo still gets its own name.
    assert_ne!(fs::read(out.join("photo.tiff")).unwrap(), b"keep");
    assert_eq!(names(&out), ["photo-1.tiff", "photo-2.tiff", "photo.tiff"]);
}

/// Mean difference between red and blue over a JPEG's pixels, which is
/// near zero for a monochrome photo.
fn color(jpeg: &Path) -> f64 {
    let image = image::open(jpeg).unwrap().into_rgb8();
    let pixels = image.pixels().len() as f64;
    image
        .pixels()
        .map(|pixel| f64::from(pixel[0].abs_diff(pixel[2])))
        .sum::<f64>()
        / pixels
}

#[test]
#[ignore = "gpu originals"]
fn convert_writes_beside_the_original_with_each_recipe() {
    let root = tempfile::tempdir().unwrap();
    let card = root.path().join("card");
    fs::create_dir(&card).unwrap();
    let input = card.join("photo.x3f");
    fs::copy(photo(), &input).unwrap();
    // Monochrome edits, saved as the app saves them.
    let metadata = foveonic::render::read_metadata(&input).unwrap();
    let edited = foveonic::render::camera_settings(
        &metadata.record,
        Some(foveonic::render::Rendering::Monochrome),
    )
    .unwrap();
    foveonic::sidecar::save(&input, &edited).unwrap();
    let convert = |recipe: &str| {
        let result = foveonic(
            &[Path::new("convert"), &input],
            &["--recipe", recipe, "--format", "jpeg"],
        );
        let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
        (result.status.success(), stderr)
    };

    let (converted, stderr) = convert("sidecar");
    assert!(converted, "{stderr}");
    let (converted, stderr) = convert("camera");
    assert!(converted, "{stderr}");
    assert_eq!(
        names(&card),
        ["foveonic", "photo-1.jpg", "photo.jpg", "photo.x3f"]
    );
    let (edited, camera) = (
        color(&card.join("photo.jpg")),
        color(&card.join("photo-1.jpg")),
    );
    assert!(edited < 2. && camera > 2. * edited, "{edited} {camera}");

    // A preset the app does not have fails before any photo is converted.
    let (converted, stderr) = convert("preset:Mono");
    assert!(!converted);
    assert!(stderr.contains("Mono"), "{stderr}");
    assert_eq!(names(&card).len(), 4);

    // Presets and family defaults come from the settings file the app writes.
    let settings = app_settings();
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let monochrome = serde_json::json!({"/rendering": "monochrome"});
    fs::write(
        &settings,
        serde_json::json!({"editor": {
            "presets": [{"name": "Mono", "entries": monochrome}],
            "defaults": {"Merrill": monochrome},
        }})
        .to_string(),
    )
    .unwrap();
    for recipe in ["preset:Mono", "defaults"] {
        let (converted, stderr) = convert(recipe);
        assert!(converted, "{recipe}: {stderr}");
    }
    for name in ["photo-2.jpg", "photo-3.jpg"] {
        let monochrome = color(&card.join(name));
        assert!(camera > 2. * monochrome, "{name}: {monochrome} {camera}");
    }
    fs::remove_file(settings).unwrap();
}

#[test]
#[ignore = "gpu originals"]
fn render_writes_dng_and_refuses_an_existing_output_unless_told_to_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let input = photo();
    let output = root.path().join("photo.dng");
    let render = |options: &[&str]| foveonic(&[Path::new("render"), &input, &output], options);

    let result = render(&[]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let first = fs::read(&output).unwrap();
    assert_eq!(&first[..2], b"II", "a DNG is a little-endian TIFF");

    fs::write(&output, b"keep").unwrap();
    assert!(!render(&[]).status.success());
    assert_eq!(fs::read(&output).unwrap(), b"keep");

    assert!(render(&["--conflict", "overwrite"]).status.success());
    assert_eq!(fs::read(&output).unwrap().len(), first.len());

    // An invalid encoding fails before anything is written.
    let jpeg = root.path().join("photo.jpg");
    let result = foveonic(
        &[Path::new("render"), &input, &jpeg],
        &["--jpeg-quality", "0"],
    );
    assert!(!result.status.success());
    assert_eq!(names(root.path()), ["photo.dng"]);
}

#[test]
#[ignore = "gpu originals"]
fn profiling_an_export_reports_its_render_and_encode_stages() {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("photo.jpg");
    let result = foveonic(
        &[Path::new("render"), &photo(), &output],
        &["--profile", "wall"],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let export = String::from_utf8_lossy(&result.stderr)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|report| report["event"] == "export")
        .expect("an export report");
    let stages: Vec<_> = export["data"]["profile"]["host"]
        .as_array()
        .unwrap()
        .iter()
        .map(|timing| timing["stage"].as_str().unwrap().to_owned())
        .collect();
    for stage in ["prepare render recipe", "JPEG"] {
        assert!(
            stages.iter().any(|name| name == stage),
            "{stage}: {stages:?}"
        );
    }
}
