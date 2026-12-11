//! Plans, schedules, encodes and writes one photo's photographic or DNG output for the app and the command line, and names batch outputs.

use crate::diagnostics as trace;
use crate::support::{self, Level, OperationContext};
use crate::{
    importing::{ConflictPolicy, Reserved},
    inspection::{Artifact, Content},
    output::{EncodingOptions, Format},
    profile::Profile,
    render::{
        self, EncodedImage, Engine, ImageCache, Interruption, MemoryReservation, NativePhoto,
        Outcome, Outputs, PhotoKey, ProcessingSections, Purpose, Render, RenderProgress,
        Resolution, Scheduler, Settings, Start, TiffColorSpace, WorkingSet,
    },
    source::{Metadata, Result, Source},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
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

/// An export whose recipe and output were checked, for the scheduler to
/// render, the rendering engine to encode, and `publish` to write.
pub struct Export {
    source: Arc<Source>,
    /// The photo's path, which names its working photo. An import renders
    /// its copy under the original's path.
    photo: PathBuf,
    output: Output,
    /// The recipe as rendered: at Quality, with the output's sections and
    /// TIFF space, and for a DNG with camera choices filled in.
    settings: Settings,
    context: OperationContext,
}

/// An export's pixels or DNG, ready to write without the GPU.
pub struct Encoded(EncodedOutput);
enum EncodedOutput {
    Image {
        image: EncodedImage,
        metadata: Arc<Metadata>,
    },
    Dng(Box<crate::dng::Encoded>),
}

impl Export {
    /// Check `recipe` against the camera of `source`, the photo at `photo`,
    /// and `output`, and report that the export started. A refused export is
    /// reported here.
    pub fn plan(
        recipe: &Settings,
        source: Arc<Source>,
        photo: &Path,
        output: &Output,
    ) -> Result<Self> {
        let metadata = &source.metadata;
        static NEXT_EXPORT: AtomicU64 = AtomicU64::new(1);
        let operation_id = format!("export-{}", NEXT_EXPORT.fetch_add(1, Ordering::Relaxed));
        let requested = support::settings_snapshot(recipe);
        let mut settings = recipe.for_export();
        settings.parameters.processing_sections = output.sections;
        settings.parameters.tiff_color_space = output.tiff_color_space;
        let checked = settings.validate_for_camera(metadata).and_then(|()| {
            output.encoding.validate(output.format)?;
            // Rename never replaces a file, so an existing destination fails before the render.
            if output.conflict == ConflictPolicy::Rename && output.path.exists() {
                return Err(format!("output already exists: {}", output.path.display()).into());
            }
            Ok(())
        });
        if output.format == Format::Dng {
            // The DNG profile and appearance need the color mode As Shot stands for.
            settings = settings.with_camera_choices(metadata).into_owned();
        }
        let context = OperationContext {
            operation_id: Some(operation_id),
            component: Some("export".into()),
            phase: Some(
                if checked.is_ok() {
                    "render"
                } else {
                    "validate-recipe"
                }
                .into(),
            ),
            source: Some(photo.to_string_lossy().into_owned()),
            destination: Some(output.path.to_string_lossy().into_owned()),
            settings: Some(
                serde_json::json!({"requested":requested,"effective":support::settings_snapshot(&settings),
                "format":output.format.extension(),"encoding":output.encoding,"conflict":output.conflict,
                "sections":output.sections,"tiff_color_space":output.tiff_color_space,
                "camera":metadata.record.properties.get("CAMMODEL"),
                "extent":[metadata.width(),metadata.height()]}),
            ),
            ..Default::default()
        };
        support::event(
            Level::Info,
            "operation.started",
            "Export started",
            serde_json::json!({"operation":context}),
        );
        match checked {
            Ok(()) => Ok(Self {
                photo: photo.to_owned(),
                source,
                output: output.clone(),
                settings,
                context,
            }),
            Err(error) => Err(support::reported_error("export.write", error, context)),
        }
    }

    pub fn source(&self) -> &Arc<Source> {
        &self.source
    }

    pub fn photo(&self) -> &Path {
        &self.photo
    }

    /// The render of the photo at `key` this export needs.
    pub fn render(&self, key: PhotoKey) -> Render {
        Render {
            key,
            settings: self.settings.clone(),
            outputs: match self.output.format {
                Format::Dng => Outputs::DngBase,
                _ => Outputs::Named(vec!["final".into()]),
            },
            profile: Profile::default(),
        }
    }

    /// Convert what `render` produced to the output's colors and samples, on
    /// the engine that rendered it.
    pub fn encode(
        &self,
        engine: &Engine,
        mut artifacts: Vec<Artifact>,
        profile: &mut Profile,
    ) -> Result<Encoded> {
        let artifact = artifacts.pop().ok_or("missing export image")?;
        let Content::Image(image) = artifact.content else {
            return Err("export output is not an image".into());
        };
        Ok(Encoded(match self.output.format {
            Format::Dng => EncodedOutput::Dng(Box::new(crate::dng::encode(
                engine,
                &self.source,
                &self.settings,
                &image,
                profile,
            )?)),
            format => EncodedOutput::Image {
                image: engine.encode(&image, self.output.encoding.native_jxl(format), profile)?,
                metadata: image.metadata.clone(),
            },
        }))
    }

    /// Write what the render and encoding produced, publishing only a
    /// complete file under the output's conflict policy, and report the result.
    pub fn publish(&self, encoded: Result<Encoded>, profile: &mut Profile) -> Result<()> {
        let output = &self.output;
        let mut context = self.context.clone();
        let _export = trace::scope_with(trace::Category::Cpu, "export.write", |fields| {
            fields
                .str("destination", &output.path.to_string_lossy())
                .str("format", output.format.extension());
        });
        let mut phase = "render";
        let result = encoded.and_then(|encoded| {
            phase = "write-output";
            crate::importing::write_output(
                &output.path,
                output.conflict,
                |temporary| match &encoded.0 {
                    EncodedOutput::Dng(dng) => dng.write(temporary, profile),
                    EncodedOutput::Image { image, metadata } => {
                        let mut file =
                            std::io::BufWriter::new(crate::platform::files::create_new(temporary)?);
                        crate::output::write(
                            &mut file,
                            image,
                            output.format,
                            output.encoding,
                            metadata,
                            profile,
                        )?;
                        Ok(crate::platform::files::finish(
                            file.into_inner().map_err(|error| error.into_error())?,
                        )?)
                    }
                },
            )
        });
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
}

/// Runs exports one at a time on a scheduler of its own, for the command
/// line. Admission, freeing and the out-of-memory retry are the scheduler's,
/// as for the app's exports.
pub struct Exporter {
    scheduler: Scheduler<Job>,
    next_photo: u64,
}

struct Job {
    photo: u64,
    export: Arc<Export>,
}

impl render::Job for Job {
    type Target = u64;
    fn target(&self) -> &u64 {
        &self.photo
    }
    fn purpose(&self) -> Purpose {
        Purpose::Export
    }
}

/// Opens each job's photo and encodes what it rendered.
struct Host {
    profile: Profile,
    encoded: Option<Result<Encoded>>,
}

impl render::Host<Job> for Host {
    fn ready(&self, _: &WorkingSet, _: &Job, waiting: bool) -> bool {
        !waiting
    }

    fn start(
        &mut self,
        engine: &mut Engine,
        working: &mut WorkingSet,
        job: &mut Job,
        _alone: bool,
    ) -> Start {
        // The only job is alone, so it may load its photo.
        let key = PhotoKey {
            photo: job.photo,
            resolution: Resolution::Native,
        };
        if !working.contains(key) {
            let photo = NativePhoto::new(job.export.source.clone());
            if let Err(error) = working.insert_native(job.photo, photo, engine, Purpose::Export) {
                self.encoded = Some(Err(error));
                return Start::Finished;
            }
        }
        // The render records into the caller's profile, which comes back
        // with its outputs for the encode.
        let mut render = job.export.render(key);
        render.profile = std::mem::take(&mut self.profile);
        Start::Render(Box::new(render))
    }

    fn interruption(&self, _: &Job) -> Interruption {
        Interruption::Continue
    }

    fn progress(&self, _: &Job, _: RenderProgress) {}

    fn yielded(&mut self, _: &Job) {}

    fn finish(&mut self, engine: &mut Engine, job: Job, outcome: Outcome) {
        self.encoded = Some(match outcome {
            Outcome::Rendered(artifacts, profile) => {
                self.profile = profile;
                job.export.encode(engine, artifacts, &mut self.profile)
            }
            Outcome::Failed(error) => Err(error),
            Outcome::Cancelled | Outcome::NeedsOriginal => {
                Err("export render did not complete".into())
            }
        });
    }

    fn retained(&mut self) -> MemoryReservation {
        MemoryReservation::default()
    }
}

impl Exporter {
    pub fn new(engine: Engine) -> Self {
        Self {
            scheduler: Scheduler::new(engine, None, ImageCache::default()),
            next_photo: 0,
        }
    }

    pub fn engine(&self) -> &Engine {
        self.scheduler.engine()
    }

    /// Render, encode and publish `export`. The photo leaves the working set
    /// afterwards, as nothing renders it again.
    pub fn write(&mut self, export: Export, profile: &mut Profile) -> Result<()> {
        let photo = self.next_photo;
        self.next_photo += 1;
        let mut host = Host {
            profile: std::mem::take(profile),
            encoded: None,
        };
        let export = Arc::new(export);
        self.scheduler.submit(Job {
            photo,
            export: export.clone(),
        });
        while self.scheduler.tick(&mut host) {}
        let (_, working) = self.scheduler.engine_and_working();
        let removed = working.remove(PhotoKey {
            photo,
            resolution: Resolution::Native,
        });
        // Every export that started reports its result, a failed release included.
        let encoded = removed.and(
            host.encoded
                .unwrap_or_else(|| Err("export render did not finish".into())),
        );
        *profile = host.profile;
        export.publish(encoded, profile)
    }
}

#[cfg(test)]
#[path = "export_test.rs"]
mod tests;
