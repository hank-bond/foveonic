//! Writes one photo's photographic or DNG outputs for the app and the command line, and names batch outputs.

use crate::diagnostics as trace;
use crate::support::{self, Level, OperationContext};
use crate::{
    importing::{ConflictPolicy, Reserved},
    inspection::Content,
    output::{EncodingOptions, Format},
    profile::Profile,
    render::{Engine, NativePhoto, ProcessingSections, RenderProgress, Settings, TiffColorSpace},
    source::Result,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// One file to write. The encoding, TIFF space and sections are output
/// preferences: they apply to this file only and never edit the recipe.
#[derive(Clone)]
pub struct Output {
    pub path: PathBuf,
    pub format: Format,
    pub encoding: EncodingOptions,
    pub tiff_color_space: Option<TiffColorSpace>,
    pub conflict: ConflictPolicy,
    pub sections: ProcessingSections,
}

/// The one batch naming rule: the source's stem, then `-1`, `-2` and so on
/// until the name is free under `conflict` and not reserved by an earlier
/// photo of the batch. Reprocessing may replace old outputs under Overwrite,
/// while different photos in one batch always keep distinct names.
pub fn output_path(
    source: &Path,
    directory: &Path,
    format: Format,
    conflict: ConflictPolicy,
    reserved: &Reserved,
) -> Result<PathBuf> {
    let stem = source.file_stem().ok_or("source has no filename")?;
    for suffix in 0..u32::MAX {
        let mut name = stem.to_os_string();
        if suffix != 0 {
            name.push(format!("-{suffix}"));
        }
        name.push(format!(".{}", format.extension()));
        let path = directory.join(name);
        if !reserved.contains(&path) && (conflict == ConflictPolicy::Overwrite || !path.exists()) {
            return Ok(path);
        }
    }
    Err("no free output filename".into())
}

/// Fill camera choices, render at Quality from the original, encode or build
/// the DNG, and publish only a complete file under `output.conflict`.
pub fn write(
    engine: &Engine,
    photo: &mut NativePhoto,
    recipe: &Settings,
    source_path: &Path,
    output: &Output,
    profile: &mut Profile,
    progress: impl Fn(RenderProgress),
) -> Result<()> {
    let _export = trace::scope_with(trace::Category::Cpu, "export.write", |fields| {
        fields
            .str("destination", &output.path.to_string_lossy())
            .str("format", output.format.extension());
    });
    static NEXT_EXPORT: AtomicU64 = AtomicU64::new(1);
    let operation_id = format!("export-{}", NEXT_EXPORT.fetch_add(1, Ordering::Relaxed));
    let requested = support::settings_snapshot(recipe);
    let mut settings = recipe.for_export();
    settings.parameters.processing_sections = output.sections;
    settings.parameters.tiff_color_space = output.tiff_color_space;
    let checked = settings
        .validate_for_camera(photo.metadata())
        .and_then(|()| {
            if output.format != Format::Dng {
                output.encoding.validate(output.format)?;
            }
            // Rename never replaces a file, so an existing destination fails before the render.
            if output.conflict == ConflictPolicy::Rename && output.path.exists() {
                return Err(format!("output already exists: {}", output.path.display()).into());
            }
            Ok(())
        });
    let mut phase = "validate-recipe";
    let mut context = OperationContext {
        operation_id: Some(operation_id.clone()),
        component: Some("export".into()),
        phase: Some(
            if checked.is_ok() {
                "prepare-output"
            } else {
                "validate-recipe"
            }
            .into(),
        ),
        source: Some(source_path.to_string_lossy().into_owned()),
        destination: Some(output.path.to_string_lossy().into_owned()),
        settings: Some(
            serde_json::json!({"requested":requested,"effective":support::settings_snapshot(&settings),
            "format":output.format.extension(),"encoding":output.encoding,"conflict":output.conflict,
            "sections":output.sections,"tiff_color_space":output.tiff_color_space,
            "camera":photo.metadata().record.properties.get("CAMMODEL"),
            "extent":[photo.metadata().width(),photo.metadata().height()]}),
        ),
        ..Default::default()
    };
    support::event(
        Level::Info,
        "operation.started",
        "Export started",
        serde_json::json!({"operation":context}),
    );
    let result = if let Err(error) = checked {
        Err(error)
    } else {
        phase = "prepare-output";
        crate::importing::write_output(&output.path, output.conflict, |temporary| {
            match output.format {
                Format::Dng => {
                    phase = "write-dng";
                    crate::dng::write_source(
                        engine,
                        photo.source(),
                        &settings,
                        temporary,
                        profile,
                    )?;
                }
                _ => {
                    phase = "render-image";
                    let mut artifacts = engine
                        .render_native_photo_with_progress(
                            photo,
                            &settings,
                            &["final"],
                            || false,
                            profile,
                            progress,
                        )?
                        .ok_or("export render was superseded")?;
                    let artifact = artifacts.pop().ok_or("missing final export image")?;
                    let Content::Image(image) = artifact.content else {
                        return Err("final export output is not an image".into());
                    };
                    phase = "encode-image";
                    engine.write_image(
                        &image,
                        temporary,
                        output.format,
                        output.encoding,
                        profile,
                    )?;
                }
            }
            phase = "publish-output";
            Ok(())
        })
    };
    context.phase = Some(phase.into());
    trace::event(trace::Category::Io, "export.result", |fields| {
        fields.bool("success", result.is_ok());
    });
    match result {
        Ok(()) => {
            support::event(
                Level::Info,
                "artifact.published",
                "Export saved",
                serde_json::json!({"operation":context}),
            );
            Ok(())
        }
        Err(error) => Err(support::reported_error("export.write", error, context)),
    }
}

#[cfg(test)]
#[path = "export_test.rs"]
mod tests;
