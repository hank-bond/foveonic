//! Filters camera noise, conditions brightness, and projects processing tiles on GPU.

mod stitch_shader {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_stitch);
}
use crate::graph::contract::{InitialContents::Zeroed, ReadBinding, Scratch, WriteBinding};
mod base_shader {
    use super::Parameters as NoiseParams;
    crate::gpu::bindings!(color::noise_base);
}
#[cfg(test)]
use crate::gpu::ReadGuard;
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
        InitialContents::Unspecified,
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
        let scale = p.reduction[0];
        let size = p.reduced_tile_extent()?;
        if scale == 1. {
            let raw = raw_tiles(ctx, input.binding(), p)?;
            // The edge map reads bilateral RGB even on an edge-only request.
            let mut tiles = ctx.zeroed(ports.tiles, "Bilateral base tiles")?;
            let mut edges = ctx.zeroed(ports.edges, "Noise edge weights")?;
            filter(ctx, raw, p, &mut tiles, &mut edges, need_tiles)?;
            result.tiles = need_tiles.then_some(tiles);
            if need_seed {
                result.seed = Some(seed(ctx, ports.seed, edges.read(), p)?);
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
            let context_edges = edges.binding();
            reduced.source[..2].copy_from_slice(&extent);
            reduced.geometry[3] = 1;
            if need_tiles {
                let tiles = global_tiles::<FilteredTiles>(ctx, input.binding(), reduced)?;
                result.tiles = Some(restore(ctx, ports.tiles, tiles.read(), &up)?);
            }
            if need_edges {
                let edges = global_tiles::<EdgeTiles>(ctx, context_edges, reduced)?;
                result.edges = Some(restore(ctx, ports.edges, edges.read(), &up)?);
            }
            if need_seed {
                let mut seed_params = p;
                seed_params.geometry[3] = 1;
                result.seed = Some(seed(ctx, ports.seed, context_edges, seed_params)?);
            }
        } else {
            let raw = raw_tiles(ctx, input.binding(), p)?;
            let down = resample::Prepared::new(native, size, p.tile_count(), scale)?;
            let raw = resample::apply(ctx, raw, &down, 3)?;
            let mut tiles = ctx
                .scratch_plane_over::<[f32; 3]>(
                    "Bilateral base tiles",
                    Zeroed,
                    reduced.atlas_extent(),
                )?
                .flatten();
            let mut edges =
                ctx.scratch_plane_over("Noise edge weights", Zeroed, reduced.atlas_extent())?;
            filter(ctx, raw, reduced, &mut tiles, &mut edges, need_tiles)?;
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
) -> Result<Scratch<f32>> {
    let [w, h] = p.atlas_extent();
    let mut out = ctx.scratch_plane_over(
        "Global reduced context tiles",
        Zeroed,
        [w * T::COMPONENTS, h],
    )?;
    let params = &ctx.uniform(&p)?;
    if T::COMPONENTS == 1 {
        base_shader::GlobalTileScalar {
            input_pixels,
            params,
            scalar_work: out.write(),
        }
        .dispatch_over(ctx.gpu, [w, h]);
    } else {
        base_shader::GlobalTile {
            input_pixels,
            params,
            output_pixels: out.write(),
        }
        .dispatch_over(ctx.gpu, [w, h]);
    }
    Ok(out)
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
        b.require_extent([self.0.source[0], self.0.source[1]]);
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
        let raw = raw_tiles(ctx, input.binding(), whole)?;
        let down = resample::Prepared::new(native, size, 1, whole.reduction[0])?;
        let raw = resample::apply(ctx, raw, &down, 3)?;
        whole.source[..2].copy_from_slice(&size);
        whole.tile[..2].copy_from_slice(&size);
        let need_layers = ctx.needed(&ports.layers);
        let need_edges = ctx.needed(&ports.edges);
        let mut layers = ctx.zeroed(ports.layers, "Bilateral base tiles")?;
        let mut edges = ctx.zeroed(ports.edges, "Noise edge weights")?;
        filter(ctx, raw, whole, &mut layers, &mut edges, need_layers)?;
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
fn filter(
    ctx: &mut Run<impl Sized>,
    mut raw: Scratch<f32>,
    params: Parameters,
    filtered: &mut impl FilterTarget,
    edges: &mut impl FilterTarget,
    need_tiles: bool,
) -> Result<()> {
    let extent = params.atlas_extent();
    let grid = [
        params.tile[0].div_ceil(params.sampling[1].max(1)),
        params.tile[1].div_ceil(params.sampling[1].max(1)) * params.tile_count(),
    ];
    let mut block_mean = ctx.scratch_plane_over("Noise block means", Zeroed, grid)?;
    let mut radii = ctx.scratch_plane_over("Adaptive noise radii", Zeroed, grid)?;
    let table = ctx.upload_table("Reference noise lookup tables", &tables(params))?;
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
    let mut horizontal = ctx
        .scratch_plane_over::<[f32; 3]>(
            "Cross-median / directional-mean workspace",
            Zeroed,
            extent,
        )?
        .flatten();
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
    if !need_tiles {
        return Ok(());
    }
    let mut weights = ctx.scratch_plane_over("Directional accumulated weights", Zeroed, extent)?;
    let mut transposed_edges =
        ctx.scratch_plane_over("Transposed recursive weights", Zeroed, extent)?;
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
        b.require_extent(self.params.input_extent());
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
        let input = ctx.read(ports.input);
        self.params.with_input_bounds(self.params.input_bounds)?;
        let keep = ctx.needed(&ports.tiles);
        let mut tiles = ctx.zeroed(ports.tiles, "Column tiles")?;
        if self.enabled {
            correct_columns(ctx, input.binding(), self.params, &mut tiles)?;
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
) -> Result<()> {
    let mut raw = ctx
        .scratch_plane_over::<[f32; 3]>(
            "Immutable column input tiles",
            InitialContents::Zeroed,
            params.atlas_extent(),
        )?
        .flatten();
    let block_height = params.column[2] as u32;
    if block_height == 0 {
        return Err("invalid column block height".into());
    }
    let blocks = params.tile[1] / block_height;
    if blocks == 0 {
        return Err("unsupported column tile height".into());
    }
    let block_grid = [params.tile[0], blocks * params.tile_count()];
    let mut deltas = ctx
        .scratch_plane_over::<[f32; 3]>("Column block deltas", InitialContents::Zeroed, block_grid)?
        .flatten();
    let uniform = &ctx.uniform(&params)?;
    let table = ctx.upload_table("Column bilateral lookup", &tables(params)[..2048])?;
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
    pub conditioned: In<Self, ConditionedTiles>,
    pub base: In<Self, FilteredTiles>,
    pub tiles: Out<Self, RatioTiles>,
    pub ratio: Out<Self, LuminanceRatio>,
}

impl PreparedNode for Ratio {
    type Ports = RatioPorts;
    type Output = (Option<Image<RatioTiles>>, Option<Image<LuminanceRatio>>);

    fn node_label(&self) -> &'static str {
        "submit reference luminance ratio"
    }

    fn describe_ports(&self, b: &mut Builder<RatioPorts>) -> RatioPorts {
        b.require_extent(self.0.atlas_extent());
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
