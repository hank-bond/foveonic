//! Runs the command-line binary on an example X3F to check output naming, conflicts, failures and publication.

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
    let path = std::env::var_os("FOVEONIC_FIXTURE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/example-photographs")
        })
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

fn foveonic(args: &[&Path], options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_foveonic"))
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
#[ignore = "requires a GPU and the example photographs"]
fn batch_suffixes_conflicts_and_continues_past_failures() {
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

    let batch = |inputs: &[PathBuf], options: &[&str]| {
        let mut args = vec![Path::new("batch"), out.as_path()];
        args.extend(inputs.iter().map(PathBuf::as_path));
        foveonic(&args, options)
    };
    let result = batch(&inputs, &[]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(stderr.contains("1 of 3 photos failed"), "{stderr}");
    assert_eq!(fs::read(out.join("photo.tiff")).unwrap(), b"keep");
    assert_eq!(names(&out), ["photo-1.tiff", "photo-2.tiff", "photo.tiff"]);

    inputs.remove(1);
    let result = batch(&inputs, &["--conflict", "overwrite"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    // Overwrite replaces the old outputs, and the second photo still gets its own name.
    assert_ne!(fs::read(out.join("photo.tiff")).unwrap(), b"keep");
    assert_eq!(names(&out), ["photo-1.tiff", "photo-2.tiff", "photo.tiff"]);
}

#[test]
#[ignore = "requires a GPU and the example photographs"]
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
#[ignore = "requires a GPU and the example photographs"]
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
