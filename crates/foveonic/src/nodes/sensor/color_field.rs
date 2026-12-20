//! Owns original evidence and working-grid GPU brightness/color recovery.
//!
//! N2 equations are adapted from the pinned CPU recovery implementation at 2b0dd443.
//! Copyright 2026 Sang Lee and contributors. Apache-2.0. See color_field/NOTICE.

use crate::gpu::shader::sensor::{color_field as field, color_field_solver as solver};
use crate::render::WorkingGrid;
use crate::{
    gpu::{Context, Kernel, ReadGuard},
    graph::{
        contract::{
            BlackLevels, Builder, CalibratedLayers, Image, In, NodeIdentity, Out, PreparedNode,
            Run, SensorLayers,
        },
        SupportRule::Global,
        Window::Whole,
    },
    source::Result,
};

#[cfg(test)]
#[path = "color_field_boundary_test.rs"]
mod boundary_tests;

const SOLVER_GROUP_SIZE: u32 = 256;
const STRICT_COLOR_CUTOFF: f32 = 0.005;

#[cfg(test)]
#[path = "color_field_integration_test.rs"]
mod integration_tests;
#[cfg(test)]
#[path = "color_field_reliability_test.rs"]
mod reliability_tests;
#[cfg(test)]
#[path = "color_field_test.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
/// Recovery family. Color-field choices share this operation and select a brightness solver.
pub enum HighlightMode {
    #[default]
    Classic,
    ColorField,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
/// Brightness solving only. Both choices share the same color reconstruction.
pub enum Approach {
    #[default]
    Faithful,
    LocalGradient,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    /// Selection strength, 0..1. Zero keeps the original behavior.
    pub selectivity: f32,
    pub approach: Approach,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            selectivity: 0.,
            approach: Approach::Faithful,
        }
    }
}

impl Controls {
    pub fn validate(self) -> Result<()> {
        if !(0. ..=1.).contains(&self.selectivity) {
            return Err("color-field selectivity must be 0..1".into());
        }
        Ok(())
    }

    fn cutoff(self) -> f32 {
        if self.selectivity > 0. {
            // The reciprocal approaches an unfiltered solve smoothly at zero.
            // Keep twice the cutoff finite even for subnormal input amounts.
            (f64::from(STRICT_COLOR_CUTOFF) / f64::from(self.selectivity))
                .min(f64::from(f32::MAX) * 0.25) as f32
        } else {
            0.
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    pub size: [u32; 4],
    pub grid: [u32; 4],
    pub crop: [u32; 4],
    pub gain: [f32; 4],
    /// Raw white codes and a flag enabling original working-grid clipping evidence.
    pub white: [f32; 4],
    pub neutral: [f32; 4],
    pub luminance: [f32; 4],
    pub metric: [f32; 4],
    pub tuning: [f32; 4],
    pub options: [u32; 4],
}

pub(crate) struct Prepared {
    pub params: Params,
    pub repairs: Vec<u32>,
    pub grid: Option<WorkingGrid>,
}

impl Prepared {
    pub(crate) fn key(&self) -> crate::recipe::Key {
        crate::recipe::Key::pod(&self.params)
            .slice(&self.repairs)
            .join(super::highlight::clipping_key(self.grid))
    }
}

fn multiply(a: [f64; 9], b: [f64; 9]) -> [f64; 9] {
    std::array::from_fn(|i| (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum())
}

fn neutral(m: [f64; 9]) -> Result<[f64; 3]> {
    let [a, b, c, d, e, f, g, h, i] = m;
    let inverse = [
        e * i - f * h,
        c * h - b * i,
        b * f - c * e,
        f * g - d * i,
        a * i - c * g,
        c * d - a * f,
        d * h - e * g,
        b * g - a * h,
        a * e - b * d,
    ];
    let determinant = a * inverse[0] + b * inverse[3] + c * inverse[6];
    let p: [f64; 3] =
        std::array::from_fn(|r| inverse[r * 3..r * 3 + 3].iter().sum::<f64>() / determinant);
    let maximum = p.into_iter().fold(0_f64, f64::max);
    if p.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid color-field neutral calibration".into());
    }
    Ok(p.map(|v| v / maximum))
}

fn color_metric(p: [f64; 3], m: [f64; 9]) -> Result<[f32; 4]> {
    let rgb: [f64; 3] = std::array::from_fn(|r| (0..3).map(|c| m[3 * r + c] * p[c]).sum());
    if rgb.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid color-field rendered neutral".into());
    }
    let j: [[f64; 2]; 2] =
        [0, 2].map(|r| std::array::from_fn(|c| p[c] * (m[3 * r + c] / rgb[r] - m[3 + c] / rgb[1])));
    let a = j[0][0] * j[0][0] + j[1][0] * j[1][0];
    let b = j[0][1] * j[0][1] + j[1][1] * j[1][1];
    let c = j[0][0] * j[0][1] + j[1][0] * j[1][1];
    let minimum = 0.5 * (a + b - ((a - b) * (a - b) + 4. * c * c).sqrt());
    if !minimum.is_finite() || minimum <= 1e-9 {
        return Err("singular color-field neutral metric".into());
    }
    Ok([
        (a / minimum) as f32,
        (b / minimum) as f32,
        (c / minimum) as f32,
        0.,
    ])
}

pub(crate) struct Color {
    gains: [f32; 3],
    matrix: [f64; 9],
    neutral: [f64; 3],
    luminance: [f32; 4],
}

impl Color {
    pub(crate) fn new(cc: [f64; 9], gains: [f32; 3]) -> Result<Self> {
        let gain = gains.map(|v| f64::from(v) * 0.5);
        let matrix = std::array::from_fn(|i| cc[i] * gain[i % 3]);
        let p = neutral(matrix)?;
        // Match the reference's DNG luminance derivation, including its 1e-4 tag rounding.
        let xyz = multiply(
            [
                0.4124564, 0.3575761, 0.1804375, 0.2126729, 0.7151522, 0.0721750, 0.0193339,
                0.1191920, 0.9503041,
            ],
            cc,
        );
        let forward = multiply(
            [
                1.0478112, 0.0228866, -0.0501270, 0.0295424, 0.9904844, -0.0170491, -0.0092345,
                0.0150436, 0.7521316,
            ],
            xyz,
        );
        let row: [f64; 3] =
            std::array::from_fn(|c| ((forward[3 + c] as f32 as f64) * 10000.).round() / 10000.);
        let tags: [f64; 3] = std::array::from_fn(|c| (10000. / gain[c]).round().max(1.) / 10000.);
        let maximum = tags.into_iter().fold(0_f64, f64::max);
        let sum: f64 = row.iter().sum();
        let y: [f32; 4] = std::array::from_fn(|c| {
            if c < 3 {
                (row[c] / sum / (tags[c] / maximum)) as f32
            } else {
                0.
            }
        });
        if y.iter().any(|v| !v.is_finite()) {
            return Err("invalid color-field luminance".into());
        }
        Ok(Self {
            gains,
            matrix,
            neutral: p,
            luminance: y,
        })
    }
}

pub(crate) fn prepare(
    color: Color,
    white: [f32; 3],
    native: [u32; 2],
    grid: Option<WorkingGrid>,
    recorded_pixels: Option<impl Iterator<Item = u32>>,
    controls: Controls,
) -> Result<Prepared> {
    let Color {
        gains,
        matrix,
        neutral: p,
        luminance,
    } = color;
    // Recovery uses the full sensor before the active-area crop.
    let native_bounds = [0, 0, native[0], native[1]];
    let [width, height] = grid.map_or(native, |g| g.extent);
    let crop = grid.map_or(native_bounds, |g| g.bounds(native_bounds));
    let repair = recorded_pixels.is_some();
    let mut repairs = Vec::new();
    if let Some(pixels) = recorded_pixels {
        if let Some(g) = grid {
            let divisor = g.scale.divisor();
            repairs.extend(pixels.map(|pixel| {
                let x = pixel % native[0] / divisor + g.origin[0];
                let y = pixel / native[0] / divisor + g.origin[1];
                y * width + x
            }));
        } else {
            repairs.extend(pixels);
        }
        repairs.sort_unstable();
        repairs.dedup();
    }
    // Solver cells retain enough working samples to classify donors.
    let step = 8;
    let cols = (crop[2] - crop[0]).div_ceil(step);
    let rows = (crop[3] - crop[1]).div_ceil(step);
    Ok(Prepared {
        params: Params {
            size: [width, height, width * height, repairs.len() as u32],
            grid: [cols, rows, cols * rows, step],
            crop,
            gain: [gains[0], gains[1], gains[2], 0.],
            white: [
                white[0],
                white[1],
                white[2],
                if grid.is_some() { 1. } else { 0. },
            ],
            neutral: [p[0] as f32, p[1] as f32, p[2] as f32, controls.cutoff()],
            luminance,
            metric: color_metric(p, matrix)?,
            tuning: [0.035, 0.75, 1., 1.],
            options: [
                match controls.approach {
                    Approach::Faithful => 1,
                    Approach::LocalGradient => 2,
                },
                1,
                u32::from(repair),
                grid.map_or(0, |g| (4. * g.scale.factor()).round().max(1.) as u32),
            ],
        },
        repairs,
        grid,
    })
}

fn dispatch(gpu: &Context, k: Kernel, buffers: &mut [(u32, ReadGuard)], count: u32) {
    let group = if matches!(k, field::COLLECT_GRID) {
        64
    } else {
        256
    };
    gpu.field_dispatch(k, buffers, count.div_ceil(group));
}

fn buffer(buffers: &[(u32, ReadGuard)], slot: u32) -> &ReadGuard {
    &buffers
        .iter()
        .find(|(s, _)| *s == slot)
        .expect("color-field resource")
        .1
}

fn replace(buffers: &mut [(u32, ReadGuard)], slot: u32, value: ReadGuard) {
    buffers
        .iter_mut()
        .find(|(s, _)| *s == slot)
        .expect("color-field resource")
        .1 = value;
}

fn words(gpu: &Context, b: &ReadGuard) -> Result<Vec<u32>> {
    let v = gpu.readback(b)?;
    Ok(bytemuck::cast_slice::<u8, u32>(&v).to_vec())
}

pub(crate) struct Inputs<'a> {
    pub input: &'a ReadGuard,
    pub original: &'a ReadGuard,
    pub black: &'a ReadGuard,
    pub unrepaired: &'a ReadGuard,
    /// Paired with `unrepaired` before later filtering changes the numerical input.
    pub repaired: &'a ReadGuard,
    pub clipping: Option<&'a crate::recipe::Shared<u32>>,
}

impl NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.key()
    }

    fn account_node(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        retained.add_bytes(self.repairs.capacity() * size_of::<u32>());
        Some(())
    }
}

pub(crate) struct Ports {
    pub layers: In<Self, CalibratedLayers>,
    pub original: In<Self, SensorLayers>,
    pub black: In<Self, BlackLevels>,
    pub unrepaired: In<Self, CalibratedLayers>,
    pub repaired: In<Self, CalibratedLayers>,
    pub output: Out<Self, CalibratedLayers>,
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;
    fn node_label(&self) -> &'static str {
        "complete color-field highlights"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent([self.params.size[0], self.params.size[1]]);
        Ports {
            layers: b.input(CalibratedLayers, Global, Whole),
            original: b.input(SensorLayers, Global, Whole),
            black: b.input_grid(BlackLevels, super::calibration::BLACK_GRID, Global, Whole),
            unrepaired: b.input(CalibratedLayers, Global, Whole),
            repaired: b.input(CalibratedLayers, Global, Whole),
            output: b.output(
                "highlight.layers",
                CalibratedLayers,
                foveonic_engine::Geometry::Inherited,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, p: Ports) -> Result<Self::Output> {
        let clipping = self
            .grid
            .map(|grid| super::highlight::clipping_flags(ctx, Some(grid)))
            .transpose()?;
        let inputs = Inputs {
            input: ctx.read(p.layers).buffer(),
            original: ctx.read(p.original).buffer(),
            black: ctx.read(p.black).buffer(),
            unrepaired: ctx.read(p.unrepaired).buffer(),
            repaired: ctx.read(p.repaired).buffer(),
            clipping: clipping.as_ref(),
        };
        let buffer = recover(ctx.gpu, inputs, self, ctx.check, || {
            ctx.gpu
                .zeroed_output(p.output.slot(), "Color-field restored layers")
        })?;
        ctx.publish(p.output, buffer)
    }
}

#[cfg(test)]
use crate::interactive::Execution;
#[cfg(test)]
fn apply(
    gpu: &Context,
    inputs: Inputs<'_>,
    p: &Prepared,
    execution: &Execution<'_>,
) -> Result<ReadGuard> {
    recover(gpu, inputs, p, &|| execution.check(), || {
        gpu.storage(
            "Color-field restored layers",
            u64::from(p.params.size[2]) * 12,
        )
    })
}

fn recover(
    gpu: &Context,
    inputs: Inputs<'_>,
    p: &Prepared,
    check: &dyn Fn() -> Result<()>,
    output: impl FnOnce() -> Result<ReadGuard>,
) -> Result<ReadGuard> {
    check()?;
    let Inputs {
        input,
        original,
        black,
        unrepaired,
        repaired,
        clipping,
    } = inputs;
    gpu.prepare_color_field()?;
    let n = p.params.size[2];
    if [input, original, unrepaired, repaired]
        .iter()
        .any(|buffer| buffer.size() != u64::from(n) * 12)
        || black.size() != 12
    {
        return Err("color-field inputs and repair evidence must share one working grid".into());
    }
    if clipping.is_some() != p.grid.is_some()
        || clipping.is_some_and(|flags| flags.len() != super::highlight::clipping_words(n as usize))
    {
        return Err("color-field clipping evidence does not match its working grid".into());
    }

    let g = p.params.grid[2];
    let mut resources = vec![
        (0, gpu.uniform(&p.params)?),
        (1, input.clone()),
        (2, original.clone()),
        (3, black.clone()),
        (
            4,
            gpu.storage("Color-field original reliability", u64::from(n) * 4)?,
        ),
        (
            5,
            gpu.storage("Color-field active positions", u64::from(n) * 4)?,
        ),
        (
            6,
            gpu.storage("Color-field active indices", u64::from(n) * 4)?,
        ),
        (
            7,
            gpu.storage("Color-field log brightness", u64::from(n) * 4)?,
        ),
        (8, gpu.storage("Color-field counts", 16)?),
        (
            9,
            gpu.upload(
                "Color-field marked repair sites",
                if p.repairs.is_empty() {
                    &[0]
                } else {
                    &p.repairs
                },
            )?,
        ),
        (18, unrepaired.clone()),
        (22, repaired.clone()),
        (
            21,
            gpu.upload(
                "Color-field original clipping flags",
                clipping.map_or(&[0][..], |flags| &flags[..]),
            )?,
        ),
        (
            19,
            gpu.storage(
                "Color-field row block totals",
                u64::from(n.max(g).div_ceil(256)) * 4,
            )?,
        ),
        (20, gpu.uniform(&[n, 0_u32, 0, 0])?),
    ];
    gpu.field_batch(
        &[
            (field::PREPARE_SOURCE, n.div_ceil(256)),
            (field::COMPACT_RANK, n.div_ceil(256)),
            (field::COMPACT_PREFIX, 1),
            (field::COMPACT_SCATTER, n.div_ceil(256)),
        ],
        &mut resources,
    );
    let count = words(gpu, buffer(&resources, 8))?[0];
    if count == 0 {
        return Ok(input.clone());
    }
    if p.params.size[3] > 0 {
        dispatch(gpu, field::MARK_REPAIRS, &mut resources, p.params.size[3]);
    }
    resources.push((
        10,
        gpu.storage("Color-field native equations", u64::from(count) * 48)?,
    ));
    resources.push((
        11,
        gpu.storage("Color-field native solution", u64::from(count) * 4)?,
    ));
    dispatch(gpu, field::NATIVE_EQUATIONS, &mut resources, count);
    let equations = buffer(&resources, 10).clone();
    let solution = resources
        .iter_mut()
        .find(|(s, _)| *s == 11)
        .map(|(_, b)| b)
        .unwrap();
    if p.params.options[0] == 2 {
        relax(gpu, &equations, solution, count, check)?;
    } else {
        solve(
            gpu,
            &equations,
            solution,
            Solve {
                count,
                metric: [1., 0., 0., 0.],
                domain: Domain::Brightness,
                fixed_rhs_max: 0.,
            },
            check,
        )?;
    }
    drop(equations);
    dispatch(gpu, field::COMMIT_TONE, &mut resources, count);
    resources.retain(|(s, _)| *s != 10 && *s != 11);
    resources.extend([
        (
            12,
            gpu.storage("Color-field grid evidence", u64::from(g) * 64)?,
        ),
        (
            13,
            gpu.storage("Color-field graph edges", u64::from(g) * 8)?,
        ),
        (
            14,
            gpu.storage("Color-field region roots", u64::from(g) * 4)?,
        ),
        (
            15,
            gpu.storage("Color-field region peaks", u64::from(g) * 8)?,
        ),
        (
            16,
            gpu.storage("Color-field donor distances", u64::from(g) * 4)?,
        ),
    ]);
    replace(&mut resources, 20, gpu.uniform(&[g, 2_u32, 0, 0])?);
    gpu.field_batch(
        &[
            (field::COLLECT_GRID, g.div_ceil(64)),
            (field::COMPACT_RANK, g.div_ceil(256)),
            (field::COMPACT_PREFIX, 1),
            (field::COMPACT_SCATTER, g.div_ceil(256)),
            (field::CONNECT_GRID, g.div_ceil(256)),
        ],
        &mut resources,
    );
    let color_counts = words(gpu, buffer(&resources, 8))?;
    let color_count = color_counts[2];
    // Fixed rows no longer occupy solver storage, but still set the original
    // RHS-relative stopping bound. Preserve that norm through graph checks.
    let graph_counts = [count, 0, color_count, color_counts[3]];
    for batch in 0..128 {
        check()?;
        replace(
            &mut resources,
            8,
            gpu.upload("Color-field graph convergence", &graph_counts)?,
        );
        gpu.field_batch(&[(field::UNION_GRID, g.div_ceil(256)); 8], &mut resources);
        if words(gpu, buffer(&resources, 8))?[1] == 0 {
            break;
        }
        if batch == 127 {
            return Err("color-field region union did not converge".into());
        }
    }
    gpu.field_batch(
        &[
            field::REGION_PEAKS,
            field::PEAK_INDICES,
            field::CONDITION_GRID,
        ]
        .map(|k| (k, g.div_ceil(256))),
        &mut resources,
    );
    for batch in 0..128 {
        check()?;
        replace(
            &mut resources,
            8,
            gpu.upload("Color-field distance convergence", &graph_counts)?,
        );
        gpu.field_batch(
            &[(field::PROPAGATE_DISTANCE, g.div_ceil(256)); 32],
            &mut resources,
        );
        if words(gpu, buffer(&resources, 8))?[1] == 0 {
            break;
        }
        if batch == 127 {
            return Err("color-field donor distance did not converge".into());
        }
    }
    resources.push((
        10,
        gpu.storage(
            "Color-field color equations",
            u64::from(color_count.max(1)) * 80,
        )?,
    ));
    resources.push((
        11,
        gpu.storage(
            "Color-field color solution",
            u64::from(color_count.max(1)) * 16,
        )?,
    ));
    if color_count > 0 {
        dispatch(gpu, field::COLOR_EQUATIONS, &mut resources, color_count);
        let equations = buffer(&resources, 10).clone();
        solve(
            gpu,
            &equations,
            resources
                .iter_mut()
                .find(|(s, _)| *s == 11)
                .map(|(_, b)| b)
                .unwrap(),
            Solve {
                count: color_count,
                metric: [
                    p.params.metric[0],
                    p.params.metric[1],
                    p.params.metric[2],
                    p.params.tuning[3],
                ],
                domain: Domain::Color,
                fixed_rhs_max: f32::from_bits(color_counts[3]),
            },
            check,
        )?;
    }
    dispatch(gpu, field::COMMIT_COLOR, &mut resources, g);
    resources.retain(|(s, _)| *s != 10 && *s != 11);
    resources.push((17, output()?));
    dispatch(gpu, field::APPLY_FIELD, &mut resources, n);
    Ok(resources
        .swap_remove(resources.iter().position(|(s, _)| *s == 17).unwrap())
        .1)
}

fn relax(
    gpu: &Context,
    equations: &ReadGuard,
    x: &mut ReadGuard,
    count: u32,
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    check()?;
    let owned = std::mem::replace(x, gpu.storage("Local gradient placeholder", 16)?);
    let mut resources = vec![
        (
            0,
            gpu.uniform(&SolverParams {
                size: [count, count.div_ceil(SOLVER_GROUP_SIZE), 0, 0],
                metric: [1., 0., 0., 0.],
                tolerance: [0.; 4],
            })?,
        ),
        (1, equations.clone()),
        (2, owned),
        (
            5,
            gpu.storage("Local gradient ping-pong", u64::from(count) * 4)?,
        ),
    ];
    let tasks: Vec<_> = (0..32)
        .flat_map(|_| {
            [
                (solver::LOCAL_FORWARD, count.div_ceil(SOLVER_GROUP_SIZE)),
                (solver::LOCAL_BACKWARD, count.div_ceil(SOLVER_GROUP_SIZE)),
            ]
        })
        .collect();
    gpu.field_batch(&tasks, &mut resources);
    *x = resources
        .swap_remove(resources.iter().position(|(s, _)| *s == 2).unwrap())
        .1;
    Ok(())
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SolverParams {
    size: [u32; 4],
    metric: [f32; 4],
    // Relative tolerance, prior RHS scale, runtime rounding identity, and padding.
    tolerance: [f32; 4],
}
#[derive(Clone, Copy)]
enum Domain {
    Brightness,
    Color,
}

impl Domain {
    fn stage(self, kernel: Kernel) -> &'static str {
        let (gradient, color) = match kernel {
            solver::INITIALIZE => ("gradient CG true residual", "color CG true residual"),
            solver::INITIALIZE_STATE => (
                "gradient CG initial reduction",
                "color CG initial reduction",
            ),
            solver::MAP_DIRECTION => ("gradient CG matrix product", "color CG matrix product"),
            solver::ALPHA => ("gradient CG alpha reduction", "color CG alpha reduction"),
            solver::STEP => ("gradient CG update", "color CG update"),
            solver::BETA => ("gradient CG beta reduction", "color CG beta reduction"),
            solver::UPDATE_DIRECTION => ("gradient CG direction", "color CG direction"),
            _ => return kernel.label(),
        };
        match self {
            Self::Brightness => gradient,
            Self::Color => color,
        }
    }
}

struct Solve {
    count: u32,
    metric: [f32; 4],
    domain: Domain,
    fixed_rhs_max: f32,
}

fn solve(
    gpu: &Context,
    equations: &ReadGuard,
    x: &mut ReadGuard,
    spec: Solve,
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let Solve {
        count,
        metric,
        domain,
        fixed_rhs_max,
    } = spec;
    let (maximum, label, tolerance) = match domain {
        Domain::Brightness => (1000, "color-field gradient solve", 5e-7),
        // Tighter color residuals hit float32 matrix-product precision on
        // high-chroma scenes. Brightness needs the tighter bound; full-raster
        // reference tests independently check the combined output error.
        Domain::Color => (4000, "color-field color solve", 2e-6),
    };
    let vector_bytes = if matches!(domain, Domain::Color) {
        8
    } else {
        4
    };
    let owned = std::mem::replace(x, gpu.storage("Color-field solution placeholder", 16)?);
    let mut b = vec![
        (
            0,
            gpu.uniform(&SolverParams {
                size: [
                    count,
                    count.div_ceil(SOLVER_GROUP_SIZE),
                    u32::from(matches!(domain, Domain::Color)),
                    0,
                ],
                metric,
                tolerance: [tolerance, fixed_rhs_max, 1., 0.],
            })?,
        ),
        (1, equations.clone()),
        (2, owned),
        (
            3,
            gpu.storage(
                "Color-field solver residual",
                u64::from(count) * vector_bytes * 2,
            )?,
        ),
        (
            4,
            gpu.storage(
                "Color-field solver direction",
                u64::from(count) * vector_bytes,
            )?,
        ),
        (
            5,
            gpu.storage(
                "Color-field solver product",
                u64::from(count) * vector_bytes,
            )?,
        ),
        (
            6,
            gpu.storage(
                "Color-field solver reductions",
                u64::from(count.div_ceil(SOLVER_GROUP_SIZE)) * 16,
            )?,
        ),
        (7, gpu.storage("Color-field solver state", 32)?),
    ];
    let checkpoint = [
        (solver::INITIALIZE, count.div_ceil(SOLVER_GROUP_SIZE)),
        (solver::INITIALIZE_STATE, 1),
    ];
    check()?;
    let stage = |kernel| domain.stage(kernel);
    gpu.field_batch_as(&checkpoint, &mut b, stage);
    let mut iterations = 0;
    loop {
        check()?;
        let state = gpu.readback(buffer(&b, 7))?;
        let state = bytemuck::cast_slice::<u8, f32>(&state);
        if state[6] != 0. || !state[4].is_finite() {
            return Err(format!("{label}: invalid preconditioner or nonfinite residual").into());
        }
        if state[3] != 0. {
            break;
        }
        if iterations >= maximum {
            return Err(format!("{label}: failed to converge after {iterations} iterations, residual {} tolerance {}",state[4],state[5]).into());
        }
        let steps = 16.min(maximum - iterations);
        let tasks: Vec<_> = (0..steps)
            .flat_map(|_| {
                [
                    (solver::MAP_DIRECTION, count.div_ceil(SOLVER_GROUP_SIZE)),
                    (solver::ALPHA, 1),
                    (solver::STEP, count.div_ceil(SOLVER_GROUP_SIZE)),
                    (solver::BETA, 1),
                    (solver::UPDATE_DIRECTION, count.div_ceil(SOLVER_GROUP_SIZE)),
                ]
            })
            .chain(checkpoint)
            .collect();
        gpu.field_batch_as(&tasks, &mut b, stage);
        iterations += steps;
    }
    *x = b
        .swap_remove(b.iter().position(|(s, _)| *s == 2).unwrap())
        .1;
    Ok(())
}
