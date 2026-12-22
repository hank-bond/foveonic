//! Filters camera noise, conditions brightness, and projects processing tiles on GPU.

mod stitch_shader {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_stitch);
}
mod base_shader {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_base);
}
#[cfg(test)]
use crate::gpu::ReadGuard;
use crate::graph::{
    contract::{
        Builder, CalibratedLayers, ConditionedTiles, EdgeTiles, FilteredTiles, Image, In,
        InitialContents::Zeroed, Kind, LuminanceRatio, NodeIdentity, Out, PatternSeedTiles,
        PreparedNode, RatioTiles, ReadBinding, Returned, Run, ScalarField, Scratch, Slot,
        TableSlot, WriteBinding,
    },
    SupportRule::{Fixed, Global},
    Window::{Reads, Whole},
};
use crate::render::allocation::uploaded_bytes;
use foveonic_engine::Geometry;

#[cfg(test)]
#[path = "reconstruction_test.rs"]
mod tests;

#[cfg(test)]
use crate::gpu::Context;
use crate::{nodes::finish::resample, noise::Parameters, source::Result};

mod column_shader {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_column);
}
mod luminance {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_luminance);
}

const BILATERAL_ENTRIES: usize = 2048;
pub(super) const TABLE_ENTRIES: usize = BILATERAL_ENTRIES * 2;

pub(super) fn tables(params: Parameters) -> Vec<f32> {
    let normalization = 1. / (1. - params.filtering[2] as f64);
    (0..TABLE_ENTRIES)
        .map(|i| {
            if i < BILATERAL_ENTRIES {
                (i as f32 * f32::from_bits(0xbb801002)).exp()
            } else {
                let value = (((i - BILATERAL_ENTRIES) as f32 * f32::from_bits(0xbb001002)).tanh()
                    + 1.)
                    - params.filtering[2];
                params.filtering[3] * (normalization * value as f64).max(0.) as f32
            }
        })
        .collect()
}
#[cfg(test)]
fn groups(params: Parameters) -> [u32; 2] {
    params.atlas_extent().map(|v| v.div_ceil(8))
}
/// Rows of the atlas one dispatch of a neighborhood filter covers. The
/// bilateral reads up to 190 neighbors per pixel, and a slow GPU that spends
/// two seconds in one dispatch is reset by Windows. A full Merrill atlas takes
/// about a dozen bands.
const BAND_ROWS: u32 = 1024;

/// Run a kernel over the atlas one band of rows at a time. `dispatch` gets
/// each band's parameters and its extent in cells.
fn in_bands(
    params: Parameters,
    mut dispatch: impl FnMut(&Parameters, [u32; 2]) -> Result<()>,
) -> Result<()> {
    let [width, height] = params.atlas_extent();
    for first in (0..height).step_by(BAND_ROWS as usize) {
        let mut band = params;
        band.sampling[2] = first;
        let rows = BAND_ROWS.min(height - first);
        dispatch(&band, [width, rows])?;
    }
    Ok(())
}
/// Filter the atlas into `filtered`.
fn filter_bilateral(
    ctx: &mut Run<impl Sized>,
    params: Parameters,
    input_pixels: ReadBinding<f32>,
    filtered: &mut impl FilterTarget,
    table: ReadBinding<f32>,
    radii: ReadBinding<u32>,
) -> Result<()> {
    in_bands(params, |band, extent| {
        base_shader::Bilateral {
            input_pixels,
            params: &ctx.uniform(band)?,
            output_pixels: filtered.write(),
            table,
            radii,
        }
        .dispatch_over(ctx.gpu, extent);
        Ok(())
    })
}

pub(crate) fn whole_atlas_extent(params: Parameters) -> Option<[u32; 2]> {
    if params.window != [0, 0, params.source[2], params.source[3]] {
        return None;
    }
    checked_atlas_extent(params)
}

/// The ordinary atlas helpers assume validated camera parameters.
pub(super) fn checked_atlas_extent(params: Parameters) -> Option<[u32; 2]> {
    let [x, y, width, height] = params.window;
    if params.source.contains(&0)
        || params.tile[..2].contains(&0)
        || width == 0
        || height == 0
        || x.checked_add(width)? > params.source[2]
        || y.checked_add(height)? > params.source[3]
        || params.region[0] >= params.region[2]
        || params.region[1] >= params.region[3]
        || params.region[2] > params.source[0]
        || params.region[3] > params.source[1]
    {
        return None;
    }
    let count = width.checked_mul(height)?;
    Some([params.tile[0], params.tile[1].checked_mul(count)?])
}

pub(crate) trait TilePlane: Kind<Element = f32> + Copy {
    type Projected: Kind<Element = f32>;
    const IMAGE: Self::Projected;
    const COMPONENTS: u32;
    const STITCH_LABEL: &'static str;
}

impl TilePlane for FilteredTiles {
    type Projected = CalibratedLayers;
    const IMAGE: CalibratedLayers = CalibratedLayers;
    const COMPONENTS: u32 = 3;
    const STITCH_LABEL: &'static str = "submit layer tile stitch";
}

impl TilePlane for ConditionedTiles {
    type Projected = CalibratedLayers;
    const IMAGE: CalibratedLayers = CalibratedLayers;
    const COMPONENTS: u32 = 3;
    const STITCH_LABEL: &'static str = "submit column tile stitch";
}

impl TilePlane for RatioTiles {
    type Projected = LuminanceRatio;
    const IMAGE: LuminanceRatio = LuminanceRatio;
    const COMPONENTS: u32 = 1;
    const STITCH_LABEL: &'static str = "submit ratio tile stitch";
}

impl TilePlane for EdgeTiles {
    type Projected = ScalarField;
    const IMAGE: ScalarField = ScalarField;
    const COMPONENTS: u32 = 1;
    const STITCH_LABEL: &'static str = "submit edge tile stitch";
}

#[derive(Clone, Copy)]
pub(crate) struct Stitch<T> {
    params: Parameters,
    tiles: T,
    name: &'static str,
}

impl<T: TilePlane> Stitch<T> {
    pub(crate) fn new(params: Parameters, tiles: T, name: &'static str) -> Self {
        Self {
            params,
            tiles,
            name,
        }
    }

    pub(crate) fn allocation(
        &self,
        output_bytes: u64,
    ) -> Option<crate::render::allocation::GpuAllocation> {
        use crate::render::allocation::{uploaded_bytes, GpuAllocation};
        whole_atlas_extent(self.params)?;
        GpuAllocation::new(output_bytes, uploaded_bytes::<Parameters>(1)?)
    }
}

pub(crate) struct StitchPorts<T: TilePlane> {
    pub input: In<Self, T>,
    pub output: Out<Self, T::Projected>,
}

impl<T> NodeIdentity for Stitch<T> {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.params
            .key(crate::noise::RecipeStage::Geometry)
            .with(&self.params.region)
    }

    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

impl<T: TilePlane> PreparedNode for Stitch<T> {
    type Ports = StitchPorts<T>;
    type Output = Image<T::Projected>;

    fn node_label(&self) -> &'static str {
        T::STITCH_LABEL
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        b.require_extent(self.params.atlas_extent());
        StitchPorts {
            input: b.input(self.tiles, Global, Whole),
            output: b.output(
                self.name,
                T::IMAGE,
                Geometry::Fixed(self.params.output_extent()),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let mut output = ctx.output(ports.output)?;
        project_into(
            ctx,
            ctx.read(ports.input).binding(),
            self.params,
            T::COMPONENTS,
            output.binding(),
        )?;
        Ok(output)
    }
}

#[cfg(test)]
pub(crate) fn project(
    gpu: &Context,
    tiles: &crate::gpu::ReadGuard,
    params: Parameters,
    components: u32,
) -> Result<crate::gpu::ReadGuard> {
    let mut copies = vec![];
    let ctx = &mut Run::kernel_test(gpu, params.output_extent(), &mut copies);
    let [w, h] = params.output_extent();
    let mut output = ctx.scratch_plane_over(
        "Projected processing tiles",
        crate::graph::contract::InitialContents::Unspecified,
        [w * components, h],
    )?;
    project_into(
        ctx,
        ReadBinding::new(tiles),
        params,
        components,
        output.write(),
    )?;
    Ok(output.buffer().clone())
}
pub(super) fn project_into(
    ctx: &mut Run<impl Sized>,
    tiles: ReadBinding<f32>,
    mut params: Parameters,
    components: u32,
    output_pixels: WriteBinding<f32>,
) -> Result<()> {
    params.weights[3] = components as f32;
    stitch_shader::Stitch {
        tiles,
        params: &ctx.uniform(&params)?,
        output_pixels,
    }
    .dispatch_over(ctx.gpu, params.output_extent());
    Ok(())
}
#[derive(Clone, Copy)]
pub(crate) struct NoiseBase(pub Parameters);

struct LocalFilter<P> {
    raw: Slot<P, [f32; 3]>,
    down: Option<(resample::Prepared, Slot<P, [f32; 3]>)>,
    passes: Filter<P>,
}

struct Filter<P> {
    params: Parameters,
    grid: [u32; 2],
    block_mean: Slot<P, f32>,
    radii: Slot<P, u32>,
    table: TableSlot<P, f32>,
    horizontal: Slot<P, [f32; 3]>,
    mean: Option<(Slot<P, f32>, Slot<P, f32>)>,
}

impl<P> LocalFilter<P> {
    fn declare(
        b: &mut Builder<P>,
        native: Parameters,
        params: Parameters,
        need_tiles: bool,
    ) -> Result<Self> {
        let extent = Geometry::Fixed(params.atlas_extent());
        let grid = [
            params.tile[0].div_ceil(params.sampling[1].max(1)),
            params.tile[1].div_ceil(params.sampling[1].max(1)) * params.tile_count(),
        ];
        let raw = b.plane(
            "Noise input tiles",
            Zeroed,
            Geometry::Fixed(native.atlas_extent()),
        );
        let down = if native.reduction[0] == 1. {
            None
        } else {
            let down = resample::Prepared::new(
                [native.tile[0], native.tile[1]],
                [params.tile[0], params.tile[1]],
                native.tile_count(),
                native.reduction[0],
            )?;
            b.charge(down.upload_bytes());
            Some((down, b.plane("Native polyphase image", Zeroed, extent)))
        };
        // Packing, filtering, one bilateral uniform per band, and two directional passes.
        let bands = params.atlas_extent()[1].div_ceil(BAND_ROWS);
        b.charge(uploaded_bytes::<Parameters>(
            (2 + bands + 2 * u32::from(need_tiles)) as usize,
        ));
        let passes = Filter {
            params,
            grid,
            block_mean: b.plane("Noise block means", Zeroed, Geometry::Fixed(grid)),
            radii: b.plane("Adaptive noise radii", Zeroed, Geometry::Fixed(grid)),
            table: b.table_slot("Reference noise lookup tables", TABLE_ENTRIES),
            horizontal: b.plane("Cross-median / directional-mean workspace", Zeroed, extent),
            mean: need_tiles.then(|| {
                (
                    b.plane("Directional accumulated weights", Zeroed, extent),
                    b.plane("Transposed recursive weights", Zeroed, extent),
                )
            }),
        };
        Ok(Self { raw, down, passes })
    }

    fn prepare(
        self,
        ctx: &mut Run<P>,
        input: ReadBinding<f32>,
        native: Parameters,
    ) -> Result<(Scratch<f32>, Filter<P>)> {
        native.with_input_bounds(native.input_bounds)?;
        let mut raw = ctx.acquire(self.raw)?.flatten();
        pack_tiles(ctx, input, native, raw.write())?;
        if let Some((down, slot)) = self.down {
            let mut reduced = ctx.acquire(slot)?.flatten();
            resample::apply_into(ctx, raw.read(), &down, 3, reduced.write())?;
            raw = reduced;
        }
        Ok((raw, self.passes))
    }
}

enum BaseWork {
    Native(LocalFilter<Ports>),
    Reduced {
        filter: LocalFilter<Ports>,
        tiles: Slot<Ports, [f32; 3]>,
        edges: Slot<Ports, f32>,
        up: resample::Prepared,
    },
    Global {
        params: Parameters,
        tiles: Option<Slot<Ports, [f32; 3]>>,
        edges: Option<Slot<Ports, f32>>,
        up: resample::Prepared,
    },
}

pub(crate) struct Ports {
    work: Option<BaseWork>,
    pub input: In<Self, CalibratedLayers>,
    pub context_edges: Option<In<Self, ScalarField>>,
    pub tiles: Out<Self, FilteredTiles>,
    pub edges: Out<Self, EdgeTiles>,
    pub seed: Out<Self, PatternSeedTiles>,
}

#[derive(Default)]
pub(crate) struct Base {
    tiles: Option<Image<FilteredTiles>>,
    edges: Option<Image<EdgeTiles>>,
    seed: Option<Image<PatternSeedTiles>>,
}

impl Returned for Base {
    fn visit(self, mut f: impl FnMut(crate::graph::contract::Product)) {
        self.tiles.visit(&mut f);
        self.edges.visit(&mut f);
        self.seed.visit(f);
    }
}

impl NoiseBase {
    pub(crate) fn set_input_bounds(&mut self, bounds: [u32; 4]) -> Result<()> {
        self.0 = self.0.with_input_bounds(bounds)?;
        Ok(())
    }
}

impl NodeIdentity for NoiseBase {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.0.key(crate::noise::RecipeStage::Base)
    }

    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

impl PreparedNode for NoiseBase {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "submit reference noise base"
    }

    type Ports = Ports;
    type Output = Base;

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let p = self.0;
        let (input, context_edges) = if p.uses_global_context() {
            b.require_extent(context_extent(p));
            (
                b.input(CalibratedLayers, Global, Whole),
                Some(b.input(ScalarField, Global, Whole)),
            )
        } else {
            b.require_extent(p.input_extent());
            (
                b.input(CalibratedLayers, Fixed(p.required_sensor_bounds()), Reads),
                None,
            )
        };
        let atlas = Geometry::Fixed(p.atlas_extent());
        let tiles = b.output("noise.tiles", FilteredTiles, atlas);
        let edges = b.output_with_support_rule("noise.edge-tiles", EdgeTiles, atlas, Global);
        let seed =
            b.output_with_support_rule("noise.pattern-seed-tiles", PatternSeedTiles, atlas, Global);
        let work = b.over_grid(|b, _| {
            let size = p.reduced_tile_extent()?;
            let scale = p.reduction[0];
            let need_tiles = b.needed(&tiles);
            if b.needed(&seed) {
                b.charge(uploaded_bytes::<Parameters>(1));
            }
            if scale == 1. {
                // Even the edge map needs bilateral RGB.
                b.always_written(&tiles);
                b.always_written(&edges);
                return Ok(BaseWork::Native(LocalFilter::declare(b, p, p, need_tiles)?));
            }
            let mut reduced = p;
            reduced.tile[..2].copy_from_slice(&size);
            reduced.tile[2] = (p.tile[2] as f32 * scale) as u32;
            let up =
                resample::Prepared::new(size, [p.tile[0], p.tile[1]], p.tile_count(), 1. / scale)?;
            let need_edges = b.needed(&edges);
            for _ in 0..usize::from(need_tiles) + usize::from(need_edges) {
                b.charge(up.upload_bytes());
                if context_edges.is_some() {
                    b.charge(uploaded_bytes::<Parameters>(1));
                }
            }
            let grid = Geometry::Fixed(reduced.atlas_extent());
            if context_edges.is_some() {
                reduced.source[..2].copy_from_slice(&context_extent(p));
                reduced.geometry[3] = 1;
                Ok(BaseWork::Global {
                    params: reduced,
                    tiles: need_tiles
                        .then(|| b.plane("Global reduced context tiles", Zeroed, grid)),
                    edges: need_edges
                        .then(|| b.plane("Global reduced context tiles", Zeroed, grid)),
                    up,
                })
            } else {
                Ok(BaseWork::Reduced {
                    filter: LocalFilter::declare(b, p, reduced, need_tiles)?,
                    tiles: b.plane("Bilateral base tiles", Zeroed, grid),
                    edges: b.plane("Noise edge weights", Zeroed, grid),
                    up,
                })
            }
        });
        Ports {
            input,
            context_edges,
            tiles,
            edges,
            seed,
            work,
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Base> {
        let p = self.0;
        let input = ctx.read(ports.input);
        let need_tiles = ctx.needed(&ports.tiles);
        let need_edges = ctx.needed(&ports.edges);
        let need_seed = ctx.needed(&ports.seed);
        let mut result = Base::default();
        match ports.work.unwrap() {
            BaseWork::Native(local) => {
                let (raw, passes) = local.prepare(ctx, input.binding(), p)?;
                let mut tiles = ctx.zeroed(ports.tiles, "Bilateral base tiles")?;
                let mut edges = ctx.zeroed(ports.edges, "Noise edge weights")?;
                filter(ctx, raw, passes, &mut tiles, &mut edges)?;
                result.tiles = need_tiles.then_some(tiles);
                if need_seed {
                    result.seed = Some(seed(ctx, ports.seed, edges.read(), p)?);
                }
                result.edges = need_edges.then_some(edges);
            }
            BaseWork::Global {
                params,
                tiles,
                edges,
                up,
            } => {
                let context = ctx.read(ports.context_edges.unwrap());
                if let Some(slot) = tiles {
                    let mut tiles = ctx.acquire(slot)?.flatten();
                    global_tiles::<FilteredTiles>(ctx, input.binding(), params, tiles.write())?;
                    result.tiles = Some(restore(ctx, ports.tiles, tiles.read(), &up)?);
                }
                if let Some(slot) = edges {
                    let mut edges = ctx.acquire(slot)?;
                    global_tiles::<EdgeTiles>(ctx, context.binding(), params, edges.write())?;
                    result.edges = Some(restore(ctx, ports.edges, edges.read(), &up)?);
                }
                if need_seed {
                    let mut seed_params = p;
                    seed_params.geometry[3] = 1;
                    result.seed = Some(seed(ctx, ports.seed, context.binding(), seed_params)?);
                }
            }
            BaseWork::Reduced {
                filter: local,
                tiles,
                edges,
                up,
            } => {
                let (raw, passes) = local.prepare(ctx, input.binding(), p)?;
                let mut tiles = ctx.acquire(tiles)?.flatten();
                let mut edges = ctx.acquire(edges)?;
                filter(ctx, raw, passes, &mut tiles, &mut edges)?;
                let tiles = need_tiles.then_some(tiles);
                if need_seed {
                    result.seed = Some(seed(ctx, ports.seed, edges.read(), p)?);
                }
                let edges = need_edges.then_some(edges);
                if let Some(tiles) = tiles {
                    result.tiles = Some(restore(ctx, ports.tiles, tiles.read(), &up)?);
                }
                if let Some(edges) = edges {
                    result.edges = Some(restore(ctx, ports.edges, edges.read(), &up)?);
                }
            }
        }
        Ok(result)
    }
}

fn restore<T: TilePlane>(
    ctx: &mut Run<Ports>,
    port: Out<Ports, T>,
    tiles: ReadBinding<f32>,
    up: &resample::Prepared,
) -> Result<Image<T>> {
    let mut out = ctx.zeroed(port, "Native polyphase image")?;
    resample::apply_into(ctx, tiles, up, T::COMPONENTS, out.binding())?;
    Ok(out)
}

fn seed(
    ctx: &mut Run<Ports>,
    port: Out<Ports, PatternSeedTiles>,
    edges: ReadBinding<f32>,
    p: Parameters,
) -> Result<Image<PatternSeedTiles>> {
    let mut out = ctx.zeroed(port, "Native transposed pattern seed")?;
    pattern_seed(ctx, edges, p, out.binding())?;
    Ok(out)
}
#[cfg(test)]
pub(crate) fn raw_tiles(
    ctx: &mut Run<impl Sized>,
    input: ReadBinding<f32>,
    p: Parameters,
) -> Result<Scratch<f32>> {
    p.with_input_bounds(p.input_bounds)?;
    let mut raw = ctx
        .scratch_plane_over::<[f32; 3]>("Noise input tiles", Zeroed, p.atlas_extent())?
        .flatten();
    pack_tiles(ctx, input, p, raw.write())?;
    Ok(raw)
}
pub(super) fn pack_tiles(
    ctx: &mut Run<impl Sized>,
    input_pixels: ReadBinding<f32>,
    p: Parameters,
    output_pixels: WriteBinding<f32>,
) -> Result<()> {
    base_shader::TileInput {
        input_pixels,
        params: &ctx.uniform(&p)?,
        output_pixels,
    }
    .dispatch_over(ctx.gpu, p.atlas_extent());
    Ok(())
}
fn global_tiles<T: TilePlane>(
    ctx: &mut Run<impl Sized>,
    input_pixels: ReadBinding<f32>,
    p: Parameters,
    out: WriteBinding<f32>,
) -> Result<()> {
    let [w, h] = p.atlas_extent();
    let params = &ctx.uniform(&p)?;
    if T::COMPONENTS == 1 {
        base_shader::GlobalTileScalar {
            input_pixels,
            params,
            scalar_work: out,
        }
        .dispatch_over(ctx.gpu, [w, h]);
    } else {
        base_shader::GlobalTile {
            input_pixels,
            params,
            output_pixels: out,
        }
        .dispatch_over(ctx.gpu, [w, h]);
    }
    Ok(())
}
pub(crate) fn pattern_seed(
    ctx: &mut Run<impl Sized>,
    input_pixels: ReadBinding<f32>,
    p: Parameters,
    scalar_work: WriteBinding<f32>,
) -> Result<()> {
    base_shader::PatternSeed {
        input_pixels,
        params: &ctx.uniform(&p)?,
        scalar_work,
    }
    .dispatch_over(ctx.gpu, p.atlas_extent());
    Ok(())
}
/// Whole-sensor filtering is independent of the tile window used by later requests.
#[derive(Clone, Copy)]
pub(crate) struct NoiseContext(Parameters);

impl NoiseContext {
    pub(crate) fn new(mut p: Parameters) -> Result<Self> {
        p.reduced_tile_extent()?;
        // The context is one sensor-wide tile, even when its consumers use a patch.
        p.source[2..].fill(1);
        p.tile = [p.source[0], p.source[1], 0, p.geometry[2]];
        p.geometry = [4, 0, p.geometry[2], 1];
        Ok(Self(p.full_frame()))
    }
}

pub(crate) struct ContextPorts {
    filter: Option<LocalFilter<Self>>,
    pub input: In<Self, CalibratedLayers>,
    pub layers: Out<Self, CalibratedLayers>,
    pub edges: Out<Self, ScalarField>,
}

impl NodeIdentity for NoiseContext {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.0.key(crate::noise::RecipeStage::Base)
    }
    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

impl PreparedNode for NoiseContext {
    const DECLARES_SCRATCH: bool = true;
    type Ports = ContextPorts;
    type Output = (Option<Image<CalibratedLayers>>, Option<Image<ScalarField>>);

    fn node_label(&self) -> &'static str {
        "prepare reduced whole-image noise context"
    }

    fn describe_ports(&self, b: &mut Builder<ContextPorts>) -> ContextPorts {
        b.require_extent([self.0.source[0], self.0.source[1]]);
        let size = context_extent(self.0);
        let grid = Geometry::Fixed(size);
        let layers = b.output("noise.global-context", CalibratedLayers, grid);
        let edges = b.output("noise.global-edges", ScalarField, grid);
        b.always_written(&layers);
        b.always_written(&edges);
        let filter = b.over_grid(|b, _| {
            let mut whole = self.0;
            whole.source[..2].copy_from_slice(&size);
            whole.tile[..2].copy_from_slice(&size);
            LocalFilter::declare(b, self.0, whole, b.needed(&layers))
        });
        ContextPorts {
            input: b.input(CalibratedLayers, Global, Whole),
            layers,
            edges,
            filter,
        }
    }

    fn execute(&self, ctx: &mut Run<ContextPorts>, ports: ContextPorts) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let (raw, passes) = ports
            .filter
            .unwrap()
            .prepare(ctx, input.binding(), self.0)?;
        let need_layers = ctx.needed(&ports.layers);
        let need_edges = ctx.needed(&ports.edges);
        let mut layers = ctx.zeroed(ports.layers, "Bilateral base tiles")?;
        let mut edges = ctx.zeroed(ports.edges, "Noise edge weights")?;
        filter(ctx, raw, passes, &mut layers, &mut edges)?;
        Ok((need_layers.then_some(layers), need_edges.then_some(edges)))
    }
}

fn context_extent(p: Parameters) -> [u32; 2] {
    [p.source[0], p.source[1]].map(|v| (v as f32 * p.reduction[0]) as u32)
}

// Full-size filtering updates the declared output directly. Reduced filtering
// uses the same passes on temporary tiles before restoring the native grid.
trait FilterTarget {
    fn read(&self) -> ReadBinding<'_, f32>;
    fn write(&mut self) -> WriteBinding<'_, f32>;
}
impl FilterTarget for Scratch<f32> {
    fn read(&self) -> ReadBinding<'_, f32> {
        self.read()
    }
    fn write(&mut self) -> WriteBinding<'_, f32> {
        self.write()
    }
}
impl<T: Kind<Element = f32>> FilterTarget for Image<T> {
    fn read(&self) -> ReadBinding<'_, f32> {
        self.read()
    }
    fn write(&mut self) -> WriteBinding<'_, f32> {
        self.binding()
    }
}
fn filter<P>(
    ctx: &mut Run<P>,
    mut raw: Scratch<f32>,
    passes: Filter<P>,
    filtered: &mut impl FilterTarget,
    edges: &mut impl FilterTarget,
) -> Result<()> {
    let params = passes.params;
    let extent = params.atlas_extent();
    let grid = passes.grid;
    let mut block_mean = ctx.acquire(passes.block_mean)?;
    let mut radii = ctx.acquire(passes.radii)?;
    let table = ctx.upload_declared(passes.table, &tables(params))?;
    let uniform = &ctx.uniform(&params)?;
    if params.geometry[3] == 0 {
        base_shader::BlockMean {
            input_pixels: raw.read(),
            params: uniform,
            scalar_work: block_mean.write(),
        }
        .dispatch_over(ctx.gpu, grid);
        base_shader::RadiusMap {
            params: uniform,
            scalar_work: block_mean.read(),
            radii: radii.write(),
        }
        .dispatch_over(ctx.gpu, grid);
    }
    filter_bilateral(
        ctx,
        params,
        raw.read(),
        filtered,
        table.binding(),
        radii.read(),
    )?;
    let mut horizontal = ctx.acquire(passes.horizontal)?.flatten();
    base_shader::CrossMedians {
        input_pixels: filtered.read(),
        params: uniform,
        output_pixels: horizontal.write(),
    }
    .dispatch_over(ctx.gpu, extent);
    base_shader::EdgeMap {
        input_pixels: horizontal.read(),
        params: uniform,
        scalar_work: edges.write(),
        table: table.binding(),
    }
    .dispatch_over(ctx.gpu, extent);
    let Some((weights, transposed_edges)) = passes.mean else {
        return Ok(());
    };
    let mut weights = ctx.acquire(weights)?;
    let mut transposed_edges = ctx.acquire(transposed_edges)?;
    base_shader::TransposeMeanInput {
        input_pixels: filtered.read(),
        params: uniform,
        output_pixels: horizontal.write(),
        edges: edges.read(),
        scalar_work: transposed_edges.write(),
    }
    .dispatch_over(ctx.gpu, extent);
    let mut transposed = params;
    transposed.tile.swap(0, 1);
    transposed.diffusion[3] = 1.;
    let transposed_uniform = &ctx.uniform(&transposed)?;
    // The bilateral pass was the last reader of the raw tiles.
    base_shader::LocalMean {
        input_pixels: horizontal.read(),
        params: transposed_uniform,
        output_pixels: filtered.write(),
        edges: transposed_edges.read(),
        scalar_work: weights.write(),
        prefix: raw.write(),
    }
    .dispatch_over(ctx.gpu, [params.tile[1] * params.tile_count(), 1]);
    base_shader::TransposeMeanOutput {
        input_pixels: filtered.read(),
        params: transposed_uniform,
        output_pixels: horizontal.write(),
    }
    .dispatch_over(ctx.gpu, transposed.atlas_extent());
    let mut vertical = params;
    vertical.diffusion[3] = 1.;
    base_shader::LocalMean {
        input_pixels: horizontal.read(),
        params: &ctx.uniform(&vertical)?,
        output_pixels: filtered.write(),
        edges: edges.read(),
        scalar_work: weights.write(),
        prefix: raw.write(),
    }
    .dispatch_over(ctx.gpu, [params.tile[0] * params.tile_count(), 1]);
    Ok(())
}
#[derive(Clone, Copy)]
pub(crate) struct Column {
    pub params: Parameters,
    pub enabled: bool,
}

impl Column {
    const LAYERS: &'static str = "column.layers";

    pub(crate) fn set_input_bounds(&mut self, bounds: [u32; 4]) -> Result<()> {
        self.params = self.params.with_input_bounds(bounds)?;
        Ok(())
    }
}

impl NodeIdentity for Column {
    fn node_key(&self, output: &str) -> crate::recipe::Key {
        let key = self
            .params
            .key(crate::noise::RecipeStage::Column)
            .with(&u32::from(self.enabled));
        if output == Self::LAYERS {
            key.with(&self.params.region)
        } else {
            key
        }
    }

    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

struct Correction {
    table: TableSlot<ColumnPorts, f32>,
    raw: Slot<ColumnPorts, [f32; 3]>,
    deltas: Slot<ColumnPorts, [f32; 3]>,
    block_grid: [u32; 2],
}

pub(crate) struct ColumnPorts {
    correction: Option<Correction>,
    pub input: In<Self, CalibratedLayers>,
    pub tiles: Out<Self, ConditionedTiles>,
    pub layers: Out<Self, CalibratedLayers>,
}

impl PreparedNode for Column {
    const DECLARES_SCRATCH: bool = true;
    type Ports = ColumnPorts;
    type Output = (
        Option<Image<ConditionedTiles>>,
        Option<Image<CalibratedLayers>>,
    );

    fn node_label(&self) -> &'static str {
        if self.enabled {
            "submit reference column conditioning"
        } else {
            "pack sensor tiles"
        }
    }

    fn describe_ports(&self, b: &mut Builder<ColumnPorts>) -> ColumnPorts {
        b.require_extent(self.params.input_extent());
        let p = self.params;
        let correction = if self.enabled {
            b.over_grid(|b, _| {
                let blocks = p.tile[1]
                    .checked_div(p.column[2] as u32)
                    .ok_or("invalid column block height")?;
                if blocks == 0 {
                    return Err("unsupported column tile height".into());
                }
                let grid = [p.tile[0], blocks * p.tile_count()];
                let bands = p.atlas_extent()[1].div_ceil(BAND_ROWS);
                b.charge(uploaded_bytes::<Parameters>(bands as usize));
                Ok(Correction {
                    table: b.table_slot("Column bilateral lookup", BILATERAL_ENTRIES),
                    raw: b.plane(
                        "Immutable column input tiles",
                        Zeroed,
                        Geometry::Fixed(p.atlas_extent()),
                    ),
                    deltas: b.plane("Column block deltas", Zeroed, Geometry::Fixed(grid)),
                    block_grid: grid,
                })
            })
        } else {
            None
        };
        let ports = ColumnPorts {
            correction,
            input: b.input(CalibratedLayers, Fixed(p.required_sensor_bounds()), Reads),
            tiles: b.output(
                "column.tiles",
                ConditionedTiles,
                Geometry::Fixed(p.atlas_extent()),
            ),
            layers: b.output_with_support_rule(
                Self::LAYERS,
                CalibratedLayers,
                Geometry::Fixed(p.output_extent()),
                Global,
            ),
        };
        b.always_written(&ports.tiles);
        b.charge(uploaded_bytes::<Parameters>(
            1 + usize::from(b.needed(&ports.layers)),
        ));
        ports
    }

    fn execute(&self, ctx: &mut Run<ColumnPorts>, ports: ColumnPorts) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        self.params.with_input_bounds(self.params.input_bounds)?;
        let keep = ctx.needed(&ports.tiles);
        let mut tiles = ctx.zeroed(ports.tiles, "Column tiles")?;
        if let Some(correction) = ports.correction {
            correct_columns(ctx, input.binding(), self.params, &mut tiles, correction)?;
        } else {
            pack_tiles(ctx, input.binding(), self.params, tiles.binding())?;
        }
        let layers = project_requested(ctx, ports.layers, &tiles, self.params)?;
        Ok((keep.then_some(tiles), layers))
    }
}

fn correct_columns(
    ctx: &mut Run<ColumnPorts>,
    input: crate::graph::contract::ReadBinding<'_, f32>,
    params: Parameters,
    smoothed: &mut Image<ConditionedTiles>,
    correction: Correction,
) -> Result<()> {
    let block_grid = correction.block_grid;
    let mut raw = ctx.acquire(correction.raw)?.flatten();
    let mut deltas = ctx.acquire(correction.deltas)?.flatten();
    let uniform = &ctx.uniform(&params)?;
    let table = ctx.upload_declared(correction.table, &tables(params)[..BILATERAL_ENTRIES])?;
    base_shader::TileInput {
        input_pixels: input,
        params: uniform,
        output_pixels: raw.write(),
    }
    .dispatch_over(ctx.gpu, params.atlas_extent());
    in_bands(params, |band, extent| {
        column_shader::Horizontal {
            input_pixels: raw.read(),
            params: &ctx.uniform(band)?,
            smoothed: smoothed.binding(),
            table: table.binding(),
        }
        .dispatch_over(ctx.gpu, extent);
        Ok(())
    })?;
    column_shader::BlockDeltas {
        input_pixels: raw.read(),
        params: uniform,
        smoothed: smoothed.read(),
        deltas: deltas.write(),
    }
    .dispatch_over(ctx.gpu, block_grid);
    column_shader::Correct {
        input_pixels: raw.read(),
        params: uniform,
        deltas: deltas.read(),
        output_pixels: smoothed.binding(),
    }
    .dispatch_over(ctx.gpu, params.atlas_extent());
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct Ratio(pub Parameters);

impl Ratio {
    const IMAGE: &'static str = "detail.raw-ratio";
}

impl NodeIdentity for Ratio {
    fn node_key(&self, output: &str) -> crate::recipe::Key {
        let key = self.0.key(crate::noise::RecipeStage::Ratio);
        if output == Self::IMAGE {
            key.with(&self.0.region)
        } else {
            key
        }
    }

    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

pub(crate) struct RatioPorts {
    diffusion: Slot<Self, f32>,
    pub conditioned: In<Self, ConditionedTiles>,
    pub base: In<Self, FilteredTiles>,
    pub tiles: Out<Self, RatioTiles>,
    pub ratio: Out<Self, LuminanceRatio>,
}

impl PreparedNode for Ratio {
    const DECLARES_SCRATCH: bool = true;
    type Ports = RatioPorts;
    type Output = (Option<Image<RatioTiles>>, Option<Image<LuminanceRatio>>);

    fn node_label(&self) -> &'static str {
        "submit reference luminance ratio"
    }

    fn describe_ports(&self, b: &mut Builder<RatioPorts>) -> RatioPorts {
        b.require_extent(self.0.atlas_extent());
        let ports = RatioPorts {
            diffusion: b.plane(
                "Luminance diffusion",
                Zeroed,
                Geometry::Fixed(self.0.atlas_extent()),
            ),
            conditioned: b.input(ConditionedTiles, Global, Whole),
            base: b.input(FilteredTiles, Global, Whole),
            tiles: b.output(
                "detail.raw-ratio-tiles",
                RatioTiles,
                Geometry::Fixed(self.0.atlas_extent()),
            ),
            ratio: b.output(
                Self::IMAGE,
                LuminanceRatio,
                Geometry::Fixed(self.0.output_extent()),
            ),
        };
        b.always_written(&ports.tiles);
        b.charge(uploaded_bytes::<Parameters>(
            2 + usize::from(b.needed(&ports.ratio)),
        ));
        ports
    }

    fn execute(&self, ctx: &mut Run<RatioPorts>, ports: RatioPorts) -> Result<Self::Output> {
        let keep = ctx.needed(&ports.tiles);
        let mut tiles = ctx.zeroed(ports.tiles, "Conditioned luminance")?;
        {
            let mut scratch = ctx.acquire(ports.diffusion)?;
            let params = &ctx.uniform(&self.0)?;
            luminance::Luminance {
                input_values: ctx.read(ports.conditioned).binding(),
                params,
                output_values: tiles.binding(),
            }
            .dispatch(ctx);
            luminance::Diffuse {
                input_values: tiles.read(),
                params,
                output_values: scratch.write(),
            }
            .dispatch(ctx);
            let mut fixed = self.0;
            fixed.diffusion[3] = 1.;
            luminance::Diffuse {
                input_values: scratch.read(),
                params: &ctx.uniform(&fixed)?,
                output_values: tiles.binding(),
            }
            .dispatch(ctx);
            luminance::Osf {
                input_values: tiles.read(),
                params,
                output_values: scratch.write(),
            }
            .dispatch(ctx);
            luminance::Ratio {
                input_values: scratch.read(),
                params,
                output_values: tiles.binding(),
                base: ctx.read(ports.base).binding(),
            }
            .dispatch(ctx);
        }
        let ratio = project_requested(ctx, ports.ratio, &tiles, self.0)?;
        Ok((keep.then_some(tiles), ratio))
    }
}

pub(super) fn project_requested<P, T: TilePlane>(
    ctx: &mut Run<P>,
    port: Out<P, T::Projected>,
    tiles: &Image<T>,
    params: Parameters,
) -> Result<Option<Image<T::Projected>>> {
    if !ctx.needed(&port) {
        return Ok(None);
    }
    let mut image = ctx.output(port)?;
    project_into(ctx, tiles.read(), params, T::COMPONENTS, image.binding())?;
    Ok(Some(image))
}
