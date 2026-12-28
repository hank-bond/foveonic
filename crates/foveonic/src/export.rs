//! Plans one output per photo for batch and command-line exports and binds each completed render to its reserved destination.

use crate::diagnostics as trace;
use crate::support::{self, Level, OperationContext};
use crate::{
    acquisition::Photos,
    files::{ConflictPolicy, Reservations},
    inspection::{Artifact, Content},
    output::{EncodingOptions, Format},
    profile::{Mode, Profile},
    render::{
        self,
        controls::{Entries, Skipped},
        EncodedImage, Engine, ImageCache, Outcome, Outputs, PhotoKey, Purpose, Render,
        RenderParameters, RenderRequest, Resolution, Scheduler, Start, WorkingSet,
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

/// One planned file.
#[derive(Clone)]
#[non_exhaustive]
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
    pub conflict: ConflictPolicy,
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
    fn plan<T>(
        &self,
        input: &Path,
        format: Format,
        conflict: ConflictPolicy,
        reserved: &mut Reservations,
        prepare: impl FnOnce(PathBuf) -> Result<T>,
    ) -> Result<T> {
        let directory = match self {
            Self::File(path) => {
                reserved.exact(path)?;
                return prepare(path.clone());
            }
            Self::Folder(directory) => directory,
            Self::BesideOriginals => input.parent().ok_or("original has no folder")?,
        };
        reserved.plan(input, directory, Some(format), None, conflict, |files| {
            prepare(files.output.expect("one requested format").0)
        })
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
    fn recipe_for(
        &self,
        library: &Library,
        record: &MetadataSummary,
        saved: Option<&render::Recipe>,
    ) -> Result<(render::Recipe, Vec<Skipped>)> {
        library.recipe_for(&self.recipe, record, saved, &self.entries)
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
    let mut reserved = Reservations::new(inputs)?;
    Ok(inputs
        .iter()
        .map(|input| {
            conversion.destination.plan(
                input,
                conversion.format,
                conversion.options.conflict,
                &mut reserved,
                |path| {
                    prepare(
                        input,
                        input,
                        Edits::Selected(conversion, library),
                        &conversion.parameters,
                        Output {
                            path,
                            format: conversion.format,
                            options: conversion.options,
                        },
                    )
                },
            )
        })
        .collect())
}

/// One format for the whole batch. Only a copy-only import omits it.
pub struct BatchOutput {
    pub format: Option<Format>,
    pub parameters: RenderParameters,
    pub options: OutputOptions,
}

/// The files to make for one frozen photo, in copy then render order.
pub struct PhotoPlan {
    pub copy: Option<crate::files::CopyPaths>,
    pub render: Option<Planned>,
}

/// Reserve all sources before the first plan. An import protects the
/// entire card, including unpicked photos. Iterate one photo at a time so
/// the caller can stop between metadata reads.
pub fn plan_frozen<'a>(
    photos: impl Iterator<Item = (&'a Path, &'a render::Recipe)> + Clone + 'a,
    directory: &'a Path,
    import_sources: Option<&[PathBuf]>,
    output: &'a BatchOutput,
) -> Result<impl Iterator<Item = Result<PhotoPlan>> + 'a> {
    let selected = photos.clone().map(|(path, _)| path);
    let (mut reserved, originals) = match import_sources {
        Some(sources) => {
            // The browser includes the picks in its card inventory. Check each path once.
            let paths = selected
                .chain(sources.iter().map(PathBuf::as_path))
                .collect::<std::collections::HashSet<_>>();
            (
                Reservations::new(paths)?,
                Some(crate::importing::originals_folder(
                    directory,
                    output.format.is_some(),
                )),
            )
        }
        None if output.format.is_some() => (Reservations::new(selected)?, None),
        None => return Err("export needs an output format".into()),
    };
    Ok(photos.map(move |(input, recipe)| {
        reserved.plan(
            input,
            directory,
            output.format,
            originals.as_deref(),
            output.options.conflict,
            |files| {
                let photo = files
                    .copy
                    .as_ref()
                    .map_or(input, |copy| copy.original.as_path());
                let render = files
                    .output
                    .map(|(path, format)| {
                        prepare(
                            input,
                            photo,
                            Edits::Frozen(recipe),
                            &output.parameters,
                            Output {
                                path,
                                format,
                                options: output.options,
                            },
                        )
                    })
                    .transpose()?;
                Ok(PhotoPlan {
                    copy: files.copy,
                    render,
                })
            },
        )
    }))
}

enum Edits<'a> {
    Frozen(&'a render::Recipe),
    Selected(&'a Conversion, &'a Library),
}

/// Read the card's metadata before an import creates its local working copy.
fn prepare(
    input: &Path,
    photo: &Path,
    edits: Edits<'_>,
    parameters: &RenderParameters,
    output: Output,
) -> Result<Planned> {
    let metadata = render::read_metadata(input)?;
    let (recipe, skipped) = match edits {
        Edits::Frozen(recipe) => {
            render::RecipeDefaults::default().open(Some(recipe), &metadata.record)?
        }
        Edits::Selected(conversion, library) => {
            let saved = match conversion.recipe {
                RecipeSource::Sidecar => {
                    saved_recipe(crate::sidecar::load_with_summary(input, || {
                        Ok(&metadata.record)
                    })?)?
                }
                _ => None,
            };
            conversion.recipe_for(library, &metadata.record, saved.as_ref())?
        }
    };
    Ok((
        Export::plan(&recipe, parameters, &metadata, photo, &output)?,
        skipped,
    ))
}

/// The photo's saved recipe, or None when it has none. A recipe that
/// cannot be read or used is an error: the app would open the photo with
/// its defaults, which a conversion must not pass off as the photo's edits.
fn saved_recipe(saved: crate::sidecar::Saved) -> Result<Option<render::Recipe>> {
    match saved {
        crate::sidecar::Saved::Malformed(error) => Err(error),
        saved => Ok(saved.recipe()),
    }
}

/// An export whose recipe and output were checked, for the scheduler to
/// render, the rendering engine to encode, and `publish` to write.
pub struct Export {
    /// The working photo, which for an import is the completed local copy.
    photo: PathBuf,
    output: Output,
    /// The recipe as rendered: at Quality, with the output's sections and
    /// TIFF space, and for a DNG with camera choices filled in.
    settings: RenderRequest,
    context: OperationContext,
}

/// The result can cross threads without exposing the encoded bytes or
/// letting the receiver choose a different destination.
pub struct Completion {
    output: Output,
    context: OperationContext,
    result: Result<Encoded>,
}

enum Encoded {
    Image {
        image: EncodedImage,
        metadata: Arc<Metadata>,
    },
    Dng(Box<crate::dng::Encoded>),
}

impl Export {
    /// An already-open capture may outlive its path. Without a batch's
    /// source inventory, this operation can only create a new file.
    pub fn from_opened(
        photo: &Path,
        source: &Source,
        settings: &RenderRequest,
        destination: &Path,
        encoding: EncodingOptions,
    ) -> Result<Self> {
        Reservations::new([photo])?.exact(destination)?;
        let output = Output {
            path: destination.to_owned(),
            format: Format::from_extension(destination)?,
            options: OutputOptions {
                encoding,
                conflict: ConflictPolicy::Rename,
            },
        };
        Self::plan(
            &settings.recipe,
            &settings.parameters,
            &source.metadata,
            photo,
            &output,
        )
    }

    /// Check `recipe` against `metadata`, the camera of the photo at
    /// `photo`, and `output`, and report that the export started. A refused
    /// export is reported here. Planning needs no sensor samples, so a batch
    /// can plan every photo before it renders any.
    fn plan(
        recipe: &render::Recipe,
        parameters: &RenderParameters,
        metadata: &Metadata,
        photo: &Path,
        output: &Output,
    ) -> Result<Self> {
        static NEXT_EXPORT: AtomicU64 = AtomicU64::new(1);
        let operation_id = format!("export-{}", NEXT_EXPORT.fetch_add(1, Ordering::Relaxed));
        let requested = support::settings_snapshot_from_parts(recipe, parameters);
        let mut settings = RenderRequest {
            recipe: recipe.clone(),
            parameters: parameters.for_export(),
        };
        let options = output.options;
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
            settings.recipe = settings.recipe.with_camera_choices(metadata).into_owned();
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
                "sections":parameters.processing_sections,"tiff_color_space":parameters.tiff_color_space,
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
        Ok(match self.output.format {
            Format::Dng => Encoded::Dng(Box::new(crate::dng::encode(
                engine,
                source,
                &self.settings,
                &image,
                profile,
            )?)),
            format => Encoded::Image {
                image: engine.encode(
                    &image,
                    self.output.options.encoding.native_jxl(format),
                    profile,
                )?,
                metadata: image.metadata.clone(),
            },
        })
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
    ) -> Option<Completion> {
        let result = match outcome {
            Outcome::Rendered(artifacts, rendered) => {
                profile.append(rendered);
                self.encode(engine, source, artifacts, profile)
            }
            Outcome::NeedsOriginal => return None,
            Outcome::Cancelled => Err("export cancelled".into()),
            Outcome::Failed(error) => Err(error),
        };
        Some(self.completion(result))
    }

    fn completion(&self, result: Result<Encoded>) -> Completion {
        Completion {
            output: self.output.clone(),
            context: self.context.clone(),
            result,
        }
    }

    /// Complete an export that could not reach the renderer.
    pub fn failed(&self, error: Box<dyn std::error::Error + Send + Sync>) -> Completion {
        self.completion(Err(error))
    }
}

impl Completion {
    /// Publish at most once, on the caller's thread, after rendering.
    pub fn publish(self, profile: &mut Profile) -> Result<()> {
        let Self {
            output,
            mut context,
            result: encoded,
        } = self;
        let _export = trace::scope_with(trace::Category::Cpu, "export.write", |fields| {
            fields
                .str("destination", &output.path.to_string_lossy())
                .str("format", output.format.extension());
        });
        let mut phase = "render";
        let result = encoded.and_then(|encoded| {
            phase = "write-output";
            crate::files::write_output(&output.path, output.options.conflict, |temporary| {
                match &encoded {
                    Encoded::Dng(dng) => dng.write(temporary, profile),
                    Encoded::Image { image, metadata } => {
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
    photos: Photos,
    exports: &'a [Export],
    open: &'a mut dyn FnMut(&Export) -> Result<Arc<Source>>,
    mode: Mode,
    /// Exports encoded or failed since the last tick, by index, with their profiles.
    done: Vec<(u64, Completion, Profile)>,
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
        let prepared = (|| {
            let source = match &job.source {
                Some(source) => source.clone(),
                None => {
                    let source = (self.open)(export)?;
                    job.profile.host.extend_from_slice(source.load_timings());
                    job.source = Some(source.clone());
                    source
                }
            };
            self.photos
                .bind_native(working, export.photo(), source, engine, Purpose::Export)
        })();
        let mut render = match prepared {
            Ok(binding) => export.render(binding.key),
            Err(error) => {
                self.done.push((
                    job.index,
                    export.failed(error),
                    std::mem::take(&mut job.profile),
                ));
                return Start::Finished;
            }
        };
        render.profile = Profile::new(self.mode);
        Start::Render(Box::new(render))
    }

    fn finish(&mut self, engine: &mut Engine, _: &mut WorkingSet, mut job: Job, outcome: Outcome) {
        let source = job
            .source
            .take()
            .expect("a started export loaded its original");
        let export = &self.exports[job.index as usize];
        let completion = export
            .finish(engine, &source, outcome, &mut job.profile)
            // Nothing releases a command-line export's photo while it runs.
            .unwrap_or_else(|| export.failed("export render did not complete".into()));
        self.done.push((job.index, completion, job.profile));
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
            photos: Photos::default(),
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
            for (index, mut completion, mut profile) in done {
                let index = index as usize;
                let export = &exports[index];
                let removed = host
                    .photos
                    .key(export.photo(), Resolution::Native)
                    .map(|key| working.remove(key))
                    .transpose();
                host.photos.prune(working);
                completion.result = removed.and(completion.result);
                let result = completion.publish(&mut profile);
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
    settings: &RenderRequest,
    destination: &Path,
) -> Result<()> {
    let output = Output {
        path: destination.to_owned(),
        format: Format::from_extension(destination)?,
        options: OutputOptions::default(),
    };
    let export = Export::plan(
        &settings.recipe,
        &settings.parameters,
        &source.metadata,
        destination,
        &output,
    )?;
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
