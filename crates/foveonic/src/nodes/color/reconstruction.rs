//! Filters camera noise, conditions brightness, and projects processing tiles on GPU.

use crate::gpu::shader::color::{noise_base, noise_column, noise_stitch};
use crate::gpu::Binding::{Read, Write};
use crate::gpu::{ReadGuard, WriteGuard};
use crate::graph::{
    contract::{
        Builder, CalibratedLayers, ConditionedTiles, EdgeTiles, FilteredTiles, Image, In,
        InitialContents, Kind, LuminanceRatio, NodeIdentity, Out, PatternSeedTiles, PreparedNode,
        RatioTiles, Returned, Run, ScalarField,
    },
    SupportRule::{Fixed, Global},
    Window::{Reads, Whole},
};
use foveonic_engine::Geometry;

#[cfg(test)]
#[path = "reconstruction_test.rs"]
mod tests;

use crate::{
    gpu::Context, nodes::finish::resample, noise::Parameters, profile::Profile, source::Result,
};

mod luminance {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_luminance);
}

pub(super) const TABLE_ENTRIES: usize = 4096;

pub(super) fn tables(params: Parameters) -> Vec<f32> {
    let normalization = 1. / (1. - params.filtering[2] as f64);
    (0..TABLE_ENTRIES)
        .map(|i| {
            if i < 2048 {
                (i as f32 * f32::from_bits(0xbb801002)).exp()
            } else {
                let value = (((i - 2048) as f32 * f32::from_bits(0xbb001002)).tanh() + 1.)
                    - params.filtering[2];
                params.filtering[3] * (normalization * value as f64).max(0.) as f32
            }
        })
        .collect()
}
fn groups(params: Parameters) -> [u32; 2] {
    params.atlas_extent().map(|v| v.div_ceil(8))
}
/// Rows of the atlas one dispatch of a neighborhood filter covers. The
/// bilateral reads up to 190 neighbors per pixel, and a slow GPU that spends
/// two seconds in one dispatch is reset by Windows. A full Merrill atlas takes
/// about a dozen bands.
const BAND_ROWS: u32 = 1024;
fn bands(params: Parameters) -> u32 {
    params.atlas_extent()[1].div_ceil(BAND_ROWS)
}
/// Run a kernel over the atlas one band of rows at a time. `dispatch` gets
/// each band's parameters and its groups for a workgroup `across` by eight.
fn in_bands(
    gpu: &Context,
    params: Parameters,
    across: u32,
    mut dispatch: impl FnMut(&crate::gpu::ReadGuard, [u32; 2]),
) -> Result<()> {
    let [width, height] = params.atlas_extent();
    for first in (0..height).step_by(BAND_ROWS as usize) {
        let mut band = params;
        band.sampling[2] = first;
        let rows = BAND_ROWS.min(height - first);
        dispatch(
            &gpu.uniform(&band)?,
            [width.div_ceil(across), rows.div_ceil(8)],
        );
    }
    Ok(())
}
/// Filter the atlas into `filtered`.
fn filter_bilateral(
    gpu: &Context,
    params: Parameters,
    raw: &crate::gpu::ReadGuard,
    filtered: &mut impl FilterTarget,
    tables: &crate::gpu::ReadGuard,
    radii: &crate::gpu::ReadGuard,
    trace: &mut crate::gpu::GpuTrace,
) -> Result<()> {
    in_bands(gpu, params, 32, |band, groups| {
        gpu.dispatch(
            noise_base::BILATERAL,
            &mut [
                (0, Read(raw)),
                (1, Read(band)),
                (2, Write(filtered.write())),
                (6, Read(tables)),
                (7, Read(radii)),
            ],
            groups,
            trace,
        );
    })?;
    Ok(())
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

pub(crate) trait TilePlane: Kind + Copy {
    type Projected: Kind;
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
            ctx.gpu,
            ctx.read(ports.input).buffer(),
            self.params,
            T::COMPONENTS,
            output.write(),
            ctx.profile,
        )?;
        Ok(output)
    }
}

pub(crate) fn project(
    gpu: &Context,
    tiles: &crate::gpu::ReadGuard,
    params: Parameters,
    components: u32,
    profile: &mut Profile,
) -> Result<crate::gpu::ReadGuard> {
    let size = u64::from(params.output_extent()[0])
        * u64::from(params.output_extent()[1])
        * u64::from(components)
        * 4;
    let mut output = gpu.output_storage("Projected processing tiles", size)?;
    project_into(gpu, tiles, params, components, output.write(), profile)?;
    Ok(output)
}

pub(super) fn project_into(
    gpu: &Context,
    tiles: &ReadGuard,
    mut params: Parameters,
    components: u32,
    output: WriteGuard<'_>,
    profile: &mut Profile,
) -> Result<()> {
    params.weights[3] = components as f32;
    let uniform = gpu.uniform(&params)?;
    gpu.dispatch_unary_image(
        noise_stitch::STITCH,
        tiles,
        &uniform,
        output,
        params.output_extent(),
        profile,
    )
}

#[derive(Clone, Copy)]
pub(crate) struct NoiseBase(pub Parameters);

pub(crate) struct Ports {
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
    fn node_label(&self) -> &'static str {
        "submit reference noise base"
    }

    type Ports = Ports;
    type Output = Base;

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let p = self.0;
        let (input, context_edges) = if p.uses_global_context() {
            (
                b.input(CalibratedLayers, Global, Whole),
                Some(b.input(ScalarField, Global, Whole)),
            )
        } else {
            (
                b.input(CalibratedLayers, Fixed(p.required_sensor_bounds()), Reads),
                None,
            )
        };
        let atlas = Geometry::Fixed(p.atlas_extent());
        Ports {
            input,
            context_edges,
            tiles: b.output("noise.tiles", FilteredTiles, atlas),
            edges: b.output_with_support_rule("noise.edge-tiles", EdgeTiles, atlas, Global),
            seed: b.output_with_support_rule(
                "noise.pattern-seed-tiles",
                PatternSeedTiles,
                atlas,
                Global,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Base> {
        let p = self.0;
        let input = ctx.read(ports.input);
        let need_tiles = ctx.needed(&ports.tiles);
        let need_edges = ctx.needed(&ports.edges);
        let need_seed = ctx.needed(&ports.seed);
        let mut result = Base::default();
        let gpu = ctx.gpu;
        let scale = p.reduction[0];
        let size = p.reduced_tile_extent()?;
        if scale == 1. {
            let raw = raw_tiles(gpu, input.buffer(), p, ctx.profile)?;
            // The edge map reads bilateral RGB even on an edge-only request.
            let mut tiles = ctx.zeroed(ports.tiles, "Bilateral base tiles")?;
            let mut edges = ctx.zeroed(ports.edges, "Noise edge weights")?;
            filter(gpu, raw, p, &mut tiles, &mut edges, need_tiles, ctx.profile)?;
            result.tiles = need_tiles.then_some(tiles);
            if need_seed {
                result.seed = Some(seed(ctx, ports.seed, edges.buffer(), p)?);
            }
            result.edges = need_edges.then_some(edges);
            return Ok(result);
        }

        let native = [p.tile[0], p.tile[1]];
        let mut reduced = p;
        reduced.tile[..2].copy_from_slice(&size);
        reduced.tile[2] = (p.tile[2] as f32 * scale) as u32;
        let up = resample::Prepared::new(size, native, p.tile_count(), 1. / scale)?;
        if let Some(context_edges) = ports.context_edges {
            let edges = ctx.read(context_edges);
            let extent = context_extent(p);
            if !input.matches_grid(CalibratedLayers, extent)
                || !edges.matches_grid(ScalarField, extent)
            {
                return Err("noise context inputs require the reduced sensor grid".into());
            }
            let context_edges = edges.buffer();
            reduced.source[..2].copy_from_slice(&extent);
            reduced.geometry[3] = 1;
            if need_tiles {
                let tiles =
                    global_tiles::<FilteredTiles>(gpu, input.buffer(), reduced, ctx.profile)?;
                result.tiles = Some(restore(ctx, ports.tiles, &tiles, &up)?);
            }
            if need_edges {
                let edges = global_tiles::<EdgeTiles>(gpu, context_edges, reduced, ctx.profile)?;
                result.edges = Some(restore(ctx, ports.edges, &edges, &up)?);
            }
            if need_seed {
                let mut seed_params = p;
                seed_params.geometry[3] = 1;
                result.seed = Some(seed(ctx, ports.seed, context_edges, seed_params)?);
            }
        } else {
            let raw = raw_tiles(gpu, input.buffer(), p, ctx.profile)?;
            let down = resample::Prepared::new(native, size, p.tile_count(), scale)?;
            let raw = resample::apply(gpu, raw, &down, ctx.profile)?;
            let mut tiles = gpu.storage("Bilateral base tiles", reduced.atlas_pixels() * 12)?;
            let mut edges = gpu.storage("Noise edge weights", reduced.atlas_pixels() * 4)?;
            filter(
                gpu,
                raw,
                reduced,
                &mut tiles,
                &mut edges,
                need_tiles,
                ctx.profile,
            )?;
            let tiles = need_tiles.then_some(tiles);
            if need_seed {
                result.seed = Some(seed(ctx, ports.seed, &edges, p)?);
            }
            let edges = need_edges.then_some(edges);
            if let Some(tiles) = tiles {
                result.tiles = Some(restore(ctx, ports.tiles, &tiles, &up)?);
            }
            if let Some(edges) = edges {
                result.edges = Some(restore(ctx, ports.edges, &edges, &up)?);
            }
        }
        Ok(result)
    }
}

fn restore<T: TilePlane>(
    ctx: &mut Run<Ports>,
    port: Out<Ports, T>,
    tiles: &ReadGuard,
    up: &resample::Prepared,
) -> Result<Image<T>> {
    let mut out = ctx.zeroed(port, "Native polyphase image")?;
    resample::apply_into(ctx.gpu, tiles, up, T::COMPONENTS, out.write(), ctx.profile)?;
    Ok(out)
}

fn seed(
    ctx: &mut Run<Ports>,
    port: Out<Ports, PatternSeedTiles>,
    edges: &ReadGuard,
    p: Parameters,
) -> Result<Image<PatternSeedTiles>> {
    let mut out = ctx.zeroed(port, "Native transposed pattern seed")?;
    pattern_seed(ctx.gpu, edges, p, out.write(), ctx.profile)?;
    Ok(out)
}

pub(crate) fn raw_tiles(
    gpu: &Context,
    input: &crate::gpu::ReadGuard,
    p: Parameters,
    profile: &mut Profile,
) -> Result<crate::gpu::ReadGuard> {
    p.validate_input(input.size())?;
    let mut raw = gpu.storage("Noise input tiles", p.atlas_pixels() * 12)?;
    pack_tiles(gpu, input, p, raw.write(), profile)?;
    Ok(raw)
}

fn pack_tiles(
    gpu: &Context,
    input: &ReadGuard,
    p: Parameters,
    output: WriteGuard<'_>,
    profile: &mut Profile,
) -> Result<()> {
    let uniform = gpu.uniform(&p)?;
    gpu.dispatch_unary_image(
        noise_base::TILE_INPUT,
        input,
        &uniform,
        output,
        p.atlas_extent(),
        profile,
    )
}
fn global_tiles<T: TilePlane>(
    gpu: &Context,
    input: &ReadGuard,
    p: Parameters,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let (kernel, slot) = if T::COMPONENTS == 1 {
        (noise_base::GLOBAL_TILE_SCALAR, 4)
    } else {
        (noise_base::GLOBAL_TILE, 2)
    };
    let mut out = gpu.storage(
        "Global reduced context tiles",
        p.atlas_pixels() * u64::from(T::COMPONENTS) * 4,
    )?;
    let uniform = gpu.uniform(&p)?;
    gpu.dispatch_profiled(
        kernel,
        &mut [
            (0, Read(input)),
            (1, Read(&uniform)),
            (slot, Write(out.write())),
        ],
        groups(p),
        profile,
    )?;
    Ok(out)
}

pub(crate) fn pattern_seed(
    gpu: &Context,
    edges: &crate::gpu::ReadGuard,
    p: Parameters,
    out: WriteGuard<'_>,
    profile: &mut Profile,
) -> Result<()> {
    let uniform = gpu.uniform(&p)?;
    gpu.dispatch_profiled(
        noise_base::PATTERN_SEED,
        &mut [(0, Read(edges)), (1, Read(&uniform)), (4, Write(out))],
        groups(p),
        profile,
    )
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
    type Ports = ContextPorts;
    type Output = (Option<Image<CalibratedLayers>>, Option<Image<ScalarField>>);

    fn node_label(&self) -> &'static str {
        "prepare reduced whole-image noise context"
    }

    fn describe_ports(&self, b: &mut Builder<ContextPorts>) -> ContextPorts {
        let grid = Geometry::Fixed(context_extent(self.0));
        ContextPorts {
            input: b.input(CalibratedLayers, Global, Whole),
            layers: b.output("noise.global-context", CalibratedLayers, grid),
            edges: b.output("noise.global-edges", ScalarField, grid),
        }
    }

    fn execute(&self, ctx: &mut Run<ContextPorts>, ports: ContextPorts) -> Result<Self::Output> {
        let mut whole = self.0;
        let native = [whole.source[0], whole.source[1]];
        let size = context_extent(whole);
        let input = ctx.read(ports.input);
        if !input.matches_grid(CalibratedLayers, native) {
            return Err("noise context requires the whole sensor grid".into());
        }
        let raw = raw_tiles(ctx.gpu, input.buffer(), whole, ctx.profile)?;
        let down = resample::Prepared::new(native, size, 1, whole.reduction[0])?;
        let raw = resample::apply(ctx.gpu, raw, &down, ctx.profile)?;
        whole.source[..2].copy_from_slice(&size);
        whole.tile[..2].copy_from_slice(&size);
        let need_layers = ctx.needed(&ports.layers);
        let need_edges = ctx.needed(&ports.edges);
        let mut layers = ctx.zeroed(ports.layers, "Bilateral base tiles")?;
        let mut edges = ctx.zeroed(ports.edges, "Noise edge weights")?;
        filter(
            ctx.gpu,
            raw,
            whole,
            &mut layers,
            &mut edges,
            need_layers,
            ctx.profile,
        )?;
        Ok((need_layers.then_some(layers), need_edges.then_some(edges)))
    }
}

fn context_extent(p: Parameters) -> [u32; 2] {
    [p.source[0], p.source[1]].map(|v| (v as f32 * p.reduction[0]) as u32)
}

// Full-size filtering updates the declared output directly. Reduced filtering
// uses the same passes on temporary tiles before restoring the native grid.
trait FilterTarget {
    fn buffer(&self) -> &ReadGuard;
    fn write(&mut self) -> WriteGuard<'_>;
}

impl FilterTarget for ReadGuard {
    fn buffer(&self) -> &ReadGuard {
        self
    }
    fn write(&mut self) -> WriteGuard<'_> {
        self.write()
    }
}

impl<T> FilterTarget for Image<T> {
    fn buffer(&self) -> &ReadGuard {
        self.buffer()
    }
    fn write(&mut self) -> WriteGuard<'_> {
        self.write()
    }
}

fn filter(
    gpu: &Context,
    raw: crate::gpu::ReadGuard,
    params: Parameters,
    filtered: &mut impl FilterTarget,
    edges: &mut impl FilterTarget,
    need_tiles: bool,
    profile: &mut Profile,
) -> Result<()> {
    let n = params.atlas_pixels();
    let grid = [
        params.tile[0].div_ceil(params.sampling[1].max(1)),
        params.tile[1].div_ceil(params.sampling[1].max(1)) * params.tile_count(),
    ];
    let mut block_mean = gpu.storage(
        "Noise block means",
        u64::from(grid[0]) * u64::from(grid[1]) * 4,
    )?;
    let mut radii = gpu.storage("Adaptive noise radii", block_mean.size())?;
    let tables = gpu.upload("Reference noise lookup tables", &tables(params))?;
    let uniform = gpu.uniform(&params)?;
    let mut trace = gpu.trace(profile.mode.gpu(), 8 + bands(params));
    if params.geometry[3] == 0 {
        gpu.dispatch(
            noise_base::BLOCK_MEAN,
            &mut [
                (0, Read(&raw)),
                (1, Read(&uniform)),
                (4, Write(block_mean.write())),
            ],
            grid.map(|v| v.div_ceil(8)),
            &mut trace,
        );
        gpu.dispatch(
            noise_base::RADIUS_MAP,
            &mut [
                (1, Read(&uniform)),
                (4, Read(&block_mean)),
                (7, Write(radii.write())),
            ],
            grid.map(|v| v.div_ceil(8)),
            &mut trace,
        );
    }
    filter_bilateral(gpu, params, &raw, filtered, &tables, &radii, &mut trace)?;
    // Median values are reused across neighboring gradients, then this buffer
    // is fully overwritten by the horizontal directional-mean pass.
    let mut horizontal = gpu.storage("Cross-median / directional-mean workspace", n * 12)?;
    gpu.dispatch(
        noise_base::CROSS_MEDIANS,
        &mut [
            (0, Read(filtered.buffer())),
            (1, Read(&uniform)),
            (2, Write(horizontal.write())),
        ],
        groups(params),
        &mut trace,
    );
    gpu.dispatch(
        noise_base::EDGE_MAP,
        &mut [
            (0, Read(&horizontal)),
            (1, Read(&uniform)),
            (4, Write(edges.write())),
            (6, Read(&tables)),
        ],
        groups(params),
        &mut trace,
    );
    if !need_tiles {
        gpu.finish_trace(&trace, profile)?;
        return Ok(());
    }
    // The bilateral pass was the last reader of the raw tiles.
    let mut prefix = raw;
    let mut weights = gpu.storage("Directional accumulated weights", n * 4)?;
    // Transpose into existing workspaces, rather than changing the recurrence
    // or keeping another RGB allocation. Adjacent lanes then access adjacent
    // samples for both scan directions.
    let mut transposed_edges = gpu.storage("Transposed recursive weights", n * 4)?;
    gpu.dispatch(
        noise_base::TRANSPOSE_MEAN_INPUT,
        &mut [
            (0, Read(filtered.buffer())),
            (1, Read(&uniform)),
            (2, Write(horizontal.write())),
            (3, Read(edges.buffer())),
            (4, Write(transposed_edges.write())),
        ],
        groups(params),
        &mut trace,
    );
    let mut transposed = params;
    transposed.tile.swap(0, 1);
    transposed.diffusion[3] = 1.;
    let transposed_uniform = gpu.uniform(&transposed)?;
    gpu.dispatch(
        noise_base::LOCAL_MEAN,
        &mut [
            (0, Read(&horizontal)),
            (1, Read(&transposed_uniform)),
            (2, Write(filtered.write())),
            (3, Read(&transposed_edges)),
            (4, Write(weights.write())),
            (5, Write(prefix.write())),
        ],
        [(params.tile[1] * params.tile_count()).div_ceil(64), 1],
        &mut trace,
    );
    gpu.dispatch(
        noise_base::TRANSPOSE_MEAN_OUTPUT,
        &mut [
            (0, Read(filtered.buffer())),
            (1, Read(&transposed_uniform)),
            (2, Write(horizontal.write())),
        ],
        groups(transposed),
        &mut trace,
    );
    let mut vertical = params;
    vertical.diffusion[3] = 1.;
    let uniform = gpu.uniform(&vertical)?;
    gpu.dispatch(
        noise_base::LOCAL_MEAN,
        &mut [
            (0, Read(&horizontal)),
            (1, Read(&uniform)),
            (2, Write(filtered.write())),
            (3, Read(edges.buffer())),
            (4, Write(weights.write())),
            (5, Write(prefix.write())),
        ],
        [(params.tile[0] * params.tile_count()).div_ceil(64), 1],
        &mut trace,
    );
    gpu.finish_trace(&trace, profile)?;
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

pub(crate) struct ColumnPorts {
    pub input: In<Self, CalibratedLayers>,
    pub tiles: Out<Self, ConditionedTiles>,
    pub layers: Out<Self, CalibratedLayers>,
}

impl PreparedNode for Column {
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
        let p = self.params;
        ColumnPorts {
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
        }
    }

    fn execute(&self, ctx: &mut Run<ColumnPorts>, ports: ColumnPorts) -> Result<Self::Output> {
        let input = ctx.read(ports.input).buffer();
        self.params.validate_input(input.size())?;
        let keep = ctx.needed(&ports.tiles);
        let mut tiles = ctx.zeroed(ports.tiles, "Column tiles")?;
        if self.enabled {
            correct_columns(ctx.gpu, input, self.params, &mut tiles, ctx.profile)?;
        } else {
            pack_tiles(ctx.gpu, input, self.params, tiles.write(), ctx.profile)?;
        }
        let layers = project_requested(ctx, ports.layers, &tiles, self.params)?;
        Ok((keep.then_some(tiles), layers))
    }
}

fn correct_columns(
    gpu: &Context,
    input: &ReadGuard,
    params: Parameters,
    smoothed: &mut Image<ConditionedTiles>,
    profile: &mut Profile,
) -> Result<()> {
    let mut raw = gpu.storage("Immutable column input tiles", params.atlas_pixels() * 12)?;
    let block_height = params.column[2] as u32;
    if block_height == 0 {
        return Err("invalid column block height".into());
    }
    let blocks = params.tile[1] / block_height;
    if blocks == 0 {
        return Err("unsupported column tile height".into());
    }
    let mut deltas = gpu.storage(
        "Column block deltas",
        u64::from(params.tile[0]) * u64::from(blocks) * u64::from(params.tile_count()) * 12,
    )?;
    let uniform = gpu.uniform(&params)?;
    let table = gpu.upload("Column bilateral lookup", &tables(params)[..2048])?;
    let mut trace = gpu.trace(profile.mode.gpu(), 3 + bands(params));
    gpu.dispatch(
        noise_base::TILE_INPUT,
        &mut [
            (0, Read(input)),
            (1, Read(&uniform)),
            (2, Write(raw.write())),
        ],
        groups(params),
        &mut trace,
    );
    in_bands(gpu, params, 8, |band, groups| {
        gpu.dispatch(
            noise_column::HORIZONTAL,
            &mut [
                (0, Read(&raw)),
                (1, Read(band)),
                (2, Write(smoothed.write())),
                (5, Read(&table)),
            ],
            groups,
            &mut trace,
        );
    })?;
    gpu.dispatch(
        noise_column::BLOCK_DELTAS,
        &mut [
            (0, Read(&raw)),
            (1, Read(&uniform)),
            (2, Read(smoothed.buffer())),
            (3, Write(deltas.write())),
        ],
        [params.tile[0].div_ceil(64), blocks * params.tile_count()],
        &mut trace,
    );
    gpu.dispatch(
        noise_column::CORRECT,
        &mut [
            (0, Read(&raw)),
            (1, Read(&uniform)),
            (3, Read(&deltas)),
            (4, Write(smoothed.write())),
        ],
        groups(params),
        &mut trace,
    );
    gpu.finish_trace(&trace, profile)?;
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
    pub conditioned: In<Self, ConditionedTiles>,
    pub base: In<Self, FilteredTiles>,
    pub tiles: Out<Self, RatioTiles>,
    pub ratio: Out<Self, LuminanceRatio>,
}

impl PreparedNode for Ratio {
    type Ports = RatioPorts;
    type Output = (Option<Image<RatioTiles>>, Option<Image<LuminanceRatio>>);
    const LOCAL_TRACE_PASSES: Option<u32> = Some(5);

    fn node_label(&self) -> &'static str {
        "submit reference luminance ratio"
    }

    fn describe_ports(&self, b: &mut Builder<RatioPorts>) -> RatioPorts {
        RatioPorts {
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
        }
    }

    fn execute(&self, ctx: &mut Run<RatioPorts>, ports: RatioPorts) -> Result<Self::Output> {
        if ctx.extent != self.0.atlas_extent() {
            return Err("luminance input does not match the tile grid".into());
        }
        let keep = ctx.needed(&ports.tiles);
        let mut tiles = ctx.zeroed(ports.tiles, "Conditioned luminance")?;
        {
            let mut scratch = ctx.scratch_plane("Luminance diffusion", InitialContents::Zeroed)?;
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
        ctx.finish_local_trace()?;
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
    project_into(
        ctx.gpu,
        tiles.buffer(),
        params,
        T::COMPONENTS,
        image.write(),
        ctx.profile,
    )?;
    Ok(Some(image))
}
