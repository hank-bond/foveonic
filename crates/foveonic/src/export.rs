//! Plans, schedules, encodes and writes one photo's photographic or DNG output for the app and the command line, names batch outputs and plans conversions from a recipe source.

use crate::diagnostics as trace;
use crate::support::{self, Level, OperationContext};
use crate::{
    importing::{ConflictPolicy, Reserved},
    inspection::{Artifact, Content},
    output::{EncodingOptions, Format},
    profile::{Mode, Profile},
    render::{
        self,
        controls::{Entries, Skipped},
        EncodedImage, Engine, ImageCache, NativePhoto, Outcome, Outputs, PhotoKey,
        ProcessingSections, Purpose, Render, RenderParameters, Resolution, Scheduler, Settings,
        Start, TiffColorSpace, WorkingSet,
    },
    shared_settings::{Library, RecipeSource},
    source::{Metadata, MetadataSummary, Result, Source},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

/// One file to write.
#[derive(Clone)]
pub struct Output {
    pub path: PathBuf,
    pub format: Format,
    pub options: OutputOptions,
}

/// How a batch writes its files. These are output preferences: they apply
/// to the files only and never edit the recipe.
#[derive(Clone, Copy, Debug, Default)]
pub struct OutputOptions {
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

/// Where a conversion writes each photo's file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// In each original's own folder.
    BesideOriginals,
    /// In one folder.
    Folder(PathBuf),
    /// To exactly this file. It names one photo's output.
    File(PathBuf),
}
impl Destination {
    /// The output path for the photo at `input`, by the one batch naming
    /// rule unless the destination is a file.
    pub fn path(
        &self,
        input: &Path,
        format: Format,
        conflict: ConflictPolicy,
        reserved: &Reserved,
    ) -> Result<PathBuf> {
        let directory = match self {
            Self::File(path) => return Ok(path.clone()),
            Self::Folder(directory) => directory,
            Self::BesideOriginals => input.parent().ok_or("original has no folder")?,
        };
        output_path(input, directory, format, conflict, reserved)
    }
}

/// What a conversion makes of each photo: its recipe and the edits over
/// it, how it renders, and where and how its file is written.
#[derive(Clone, Debug)]
pub struct Conversion {
    pub recipe: RecipeSource,
    /// Entries over the recipe's own, such as the command line's flags.
    /// A refused override leaves the photo's previous value intact.
    pub entries: Entries,
    pub parameters: RenderParameters,
    pub destination: Destination,
    pub format: Format,
    pub options: OutputOptions,
}

impl Conversion {
    /// Start with the photo's recipe so a refused override leaves the
    /// original choice available. Rendering determines the camera defaults.
    fn settings_for(
        &self,
        library: &Library,
        record: &MetadataSummary,
        saved: Option<&Settings>,
    ) -> Result<(Settings, Vec<Skipped>)> {
        let mut entries = library.entries(&self.recipe, record.family, saved)?;
        if entries.is_empty() {
            return render::camera_settings_with(&self.entries, record);
        }
        if let Some(rendering) = self.entries.get("/rendering") {
            entries
                .to_mut()
                .insert("/rendering".into(), rendering.clone());
        }
        let (base, mut skipped) = render::camera_settings_with(&entries, record)?;
        if self.entries.is_empty() {
            return Ok((base, skipped));
        }
        skipped.retain(|skip| !self.entries.contains_key(&skip.id));
        let (settings, refused) = render::controls::apply(&self.entries, &base, record);
        skipped.extend(refused);
        Ok((settings, skipped))
    }
}

/// A photo's planned export, with the entries its camera did not take.
pub type Planned = (Export, Vec<Skipped>);

/// Plan converting each of `inputs`, with presets and defaults from
/// `library`, the app's. Output names are reserved as each photo is
/// planned, so photos sharing a stem get distinct files. Fails before any
/// photo when the encoding, the preset or the destination cannot serve any
/// photo. Otherwise returns each input's plan or why it cannot be converted.
pub fn plan_conversion(
    inputs: &[PathBuf],
    conversion: &Conversion,
    library: &Library,
) -> Result<Vec<Result<Planned>>> {
    conversion.options.encoding.validate(conversion.format)?;
    // Each photo looks its preset up again. This only fails early.
    if let RecipeSource::Preset(name) = &conversion.recipe {
        library.existing_preset(name)?;
    }
    if matches!(conversion.destination, Destination::File(_)) && inputs.len() != 1 {
        return Err("an output file names one photo's output".into());
    }
    let mut reserved = Reserved::default();
    Ok(inputs
        .iter()
        .map(|input| {
            let planned = plan_photo(input, conversion, library, &reserved);
            if let Ok((export, _)) = &planned {
                // A photo that failed planning writes nothing, so its name stays free.
                reserved.insert(&export.output().path);
            }
            planned
        })
        .collect())
}

fn plan_photo(
    input: &Path,
    conversion: &Conversion,
    library: &Library,
    reserved: &Reserved,
) -> Result<Planned> {
    let Conversion {
        format, options, ..
    } = *conversion;
    let path = conversion
        .destination
        .path(input, format, options.conflict, reserved)?;
    let metadata = render::read_metadata(input)?;
    let saved = match conversion.recipe {
        RecipeSource::Sidecar => saved_recipe(input)?,
        _ => None,
    };
    let (mut settings, skipped) =
        conversion.settings_for(library, &metadata.record, saved.as_ref())?;
    settings.parameters = conversion.parameters.clone();
    let output = Output {
        path,
        format,
        options,
    };
    Ok((Export::plan(&settings, &metadata, input, &output)?, skipped))
}

/// The photo's saved recipe, or None when it has none. A recipe that
/// cannot be read or used is an error: the app would open the photo with
/// its defaults, which a conversion must not pass off as the photo's edits.
fn saved_recipe(input: &Path) -> Result<Option<Settings>> {
    match crate::sidecar::load(input)? {
        crate::sidecar::Saved::Malformed(error) => Err(error),
        saved => Ok(saved.settings()),
    }
}

/// An export whose recipe and output were checked, for the scheduler to
/// render, the rendering engine to encode, and `publish` to write.
pub struct Export {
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
    /// Check `recipe` against `metadata`, the camera of the photo at
    /// `photo`, and `output`, and report that the export started. A refused
    /// export is reported here. Planning needs no sensor samples, so a batch
    /// can plan every photo before it renders any.
    pub fn plan(
        recipe: &Settings,
        metadata: &Metadata,
        photo: &Path,
        output: &Output,
    ) -> Result<Self> {
        static NEXT_EXPORT: AtomicU64 = AtomicU64::new(1);
        let operation_id = format!("export-{}", NEXT_EXPORT.fetch_add(1, Ordering::Relaxed));
        let requested = support::settings_snapshot(recipe);
        let mut settings = recipe.for_export();
        let options = output.options;
        settings.parameters.processing_sections = options.sections;
        settings.parameters.tiff_color_space = options.tiff_color_space;
        let checked = settings.validate_for_camera(metadata).and_then(|()| {
            options.encoding.validate(output.format)?;
            // Rename never replaces a file, so an existing destination fails before the render.
            if options.conflict == ConflictPolicy::Rename && output.path.exists() {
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
                "format":output.format.extension(),"encoding":options.encoding,"conflict":options.conflict,
                "sections":options.sections,"tiff_color_space":options.tiff_color_space,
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
                output: output.clone(),
                settings,
                context,
            }),
            Err(error) => Err(support::reported_error("export.write", error, context)),
        }
    }

    pub fn photo(&self) -> &Path {
        &self.photo
    }

    pub fn output(&self) -> &Output {
        &self.output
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

    /// Convert what `render` produced from `source` to the output's colors
    /// and samples, on the engine that rendered it.
    fn encode(
        &self,
        engine: &Engine,
        source: &Source,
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
                source,
                &self.settings,
                &image,
                profile,
            )?)),
            format => EncodedOutput::Image {
                image: engine.encode(
                    &image,
                    self.output.options.encoding.native_jxl(format),
                    profile,
                )?,
                metadata: image.metadata.clone(),
            },
        }))
    }

    /// Encode what a render of `source` for this export ended with, adding
    /// the render's profile to `profile`. None when the render needs its
    /// original loaded again and should be submitted again.
    pub fn finish(
        &self,
        engine: &Engine,
        source: &Source,
        outcome: Outcome,
        profile: &mut Profile,
    ) -> Option<Result<Encoded>> {
        Some(match outcome {
            Outcome::Rendered(artifacts, rendered) => {
                profile.append(rendered);
                self.encode(engine, source, artifacts, profile)
            }
            Outcome::NeedsOriginal => return None,
            Outcome::Cancelled => Err("export cancelled".into()),
            Outcome::Failed(error) => Err(error),
        })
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
            crate::importing::write_output(&output.path, output.options.conflict, |temporary| {
                match &encoded.0 {
                    EncodedOutput::Dng(dng) => dng.write(temporary, profile),
                    EncodedOutput::Image { image, metadata } => {
                        let mut file =
                            std::io::BufWriter::new(crate::platform::files::create_new(temporary)?);
                        crate::output::write(
                            &mut file,
                            image,
                            output.format,
                            output.options.encoding,
                            metadata,
                            profile,
                        )?;
                        Ok(crate::platform::files::finish(
                            file.into_inner().map_err(|error| error.into_error())?,
                        )?)
                    }
                }
            })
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

/// Runs a batch of exports on a scheduler of its own, for the command line.
/// Admission, freeing and the out-of-memory retry are the scheduler's, as
/// for the app's exports.
pub struct Exporter {
    scheduler: Scheduler<Job>,
}

/// One export, named by its index in the batch.
struct Job {
    index: u64,
    /// The original, loaded when the job starts and kept for encoding.
    source: Option<Arc<Source>>,
    profile: Profile,
}

impl render::Job for Job {
    type Target = u64;
    fn target(&self) -> &u64 {
        &self.index
    }
    fn purpose(&self) -> Purpose {
        Purpose::Export
    }
    /// One export runs at a time, so each loads its photo alone.
    fn exclusive(&self) -> bool {
        true
    }
}

/// Loads each job's original and encodes what it rendered.
struct Host<'a> {
    exports: &'a [Export],
    open: &'a mut dyn FnMut(&Export) -> Result<Arc<Source>>,
    mode: Mode,
    /// Exports encoded or failed since the last tick, by index, with their profiles.
    done: Vec<(u64, Result<Encoded>, Profile)>,
}

impl render::Host<Job> for Host<'_> {
    fn start(
        &mut self,
        engine: &mut Engine,
        working: &mut WorkingSet,
        job: &mut Job,
        _alone: bool,
    ) -> Start {
        let export = &self.exports[job.index as usize];
        let key = PhotoKey {
            photo: job.index,
            resolution: Resolution::Native,
        };
        if !working.contains(key) {
            let source = match (self.open)(export) {
                Ok(source) => source,
                Err(error) => {
                    let profile = std::mem::take(&mut job.profile);
                    self.done.push((job.index, Err(error), profile));
                    return Start::Finished;
                }
            };
            job.profile.host.extend_from_slice(source.load_timings());
            let photo = NativePhoto::new(source.clone());
            if let Err(error) = working.insert_native(job.index, photo, engine, Purpose::Export) {
                let profile = std::mem::take(&mut job.profile);
                self.done.push((job.index, Err(error), profile));
                return Start::Finished;
            }
            job.source = Some(source);
        }
        let mut render = export.render(key);
        render.profile = Profile::new(self.mode);
        Start::Render(Box::new(render))
    }

    fn finish(&mut self, engine: &mut Engine, _: &mut WorkingSet, mut job: Job, outcome: Outcome) {
        let source = job
            .source
            .take()
            .expect("a started export loaded its original");
        let encoded = self.exports[job.index as usize]
            .finish(engine, &source, outcome, &mut job.profile)
            // Nothing releases a command-line export's photo while it runs.
            .unwrap_or_else(|| Err("export render did not complete".into()));
        self.done.push((job.index, encoded, job.profile));
    }
}

impl Exporter {
    pub fn new(engine: Engine) -> Self {
        Self {
            scheduler: Scheduler::new(engine, None, ImageCache::default()),
        }
    }

    pub fn engine(&self) -> &Engine {
        self.scheduler.engine()
    }

    /// Submit every export as a job, and publish each as it finishes,
    /// calling `finished` with its index, result and profile. A job opens
    /// its original with `open` when it starts, and the photo leaves the
    /// working set once rendered, so memory does not grow with the number
    /// of exports.
    pub fn run(
        &mut self,
        exports: &[Export],
        mode: Mode,
        mut open: impl FnMut(&Export) -> Result<Arc<Source>>,
        mut finished: impl FnMut(usize, Result<()>, Profile),
    ) {
        for index in 0..exports.len() as u64 {
            self.scheduler.submit(Job {
                index,
                source: None,
                profile: Profile::new(mode),
            });
        }
        let mut host = Host {
            exports,
            open: &mut open,
            mode,
            done: Vec::new(),
        };
        loop {
            let progressed = self.scheduler.tick(&mut host);
            let done = std::mem::take(&mut host.done);
            if !progressed && done.is_empty() {
                break;
            }
            let (_, working) = self.scheduler.engine_and_working();
            for (index, encoded, mut profile) in done {
                let removed = working.remove(PhotoKey {
                    photo: index,
                    resolution: Resolution::Native,
                });
                // A failed release is reported as the export's result.
                let index = index as usize;
                let result = exports[index].publish(removed.and(encoded), &mut profile);
                finished(index, result, profile);
            }
        }
        // Exclusive jobs always start alone, so every queued job ran.
        debug_assert!(self.scheduler.queued().next().is_none());
    }
}

/// Write `source` with `settings` to `destination`, in the format its
/// extension names, as a batch of one on an exporter of its own, for tests
/// of a file's contents. The export names its photo by `destination`, since
/// a test's source may be built in memory with no file of its own.
#[cfg(test)]
pub(crate) fn write_for_test(
    engine: &Engine,
    source: &Arc<Source>,
    settings: &Settings,
    destination: &Path,
) -> Result<()> {
    let output = Output {
        path: destination.to_owned(),
        format: Format::from_extension(destination)?,
        options: OutputOptions::default(),
    };
    let export = Export::plan(settings, &source.metadata, destination, &output)?;
    let mut written = None;
    Exporter::new(engine.executor(crate::priority::Priority::Viewport)).run(
        &[export],
        Mode::Off,
        |_| Ok(source.clone()),
        |_, result, _| written = Some(result),
    );
    written.expect("a batch of one reports its export")
}

#[cfg(test)]
#[path = "export_test.rs"]
mod tests;
