//! Prepares reference photographic resize kernels and samples owned floating RGB on the GPU.

// Kernel preparation and 16.16 crop mapping are adapted with owner permission
// from the reference implementation's resizing.rs at e47af35.
use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    graph::{
        contract::{
            Builder, Image, In, InitialContents::Unspecified, Kind, Mapped, Out, PreparedNode,
            ReadBinding, Run, Scratch, Slot, TableSlot, UniformSlot,
        },
        DataType, SupportRule, Window,
    },
    nodes::sensor::calibration::EncodeParams,
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use bytemuck::{Pod, Zeroable};

#[cfg(test)]
#[path = "resize_test.rs"]
mod tests;

const PHASES: usize = 16;
const TAPS: usize = 4;
const COEFFICIENTS: usize = PHASES * PHASES * TAPS * TAPS;
const ANGLE: f64 = f64::from_bits(0x4009_21f9_f01b_866e);
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Mapping {
    origin: [i32; 4],
    increments: [i32; 4],
}

struct Prepared {
    mapping: Mapping,
    scales: Option<[f64; 2]>,
}

fn validate_scales(sx: f64, sy: f64) -> Result<()> {
    if [sx, sy].iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid photographic resize scales".into());
    }
    Ok(())
}

// These are geometric tables only. Photographic samples never leave the GPU.
fn coefficients(sx: f64, sy: f64) -> Result<Vec<f32>> {
    validate_scales(sx, sy)?;
    let radial = (sx / sy) > 0.9 && (sx / sy) < 1.1;
    let mut values = vec![0.; COEFFICIENTS];
    if radial {
        let scale = (sx + sy) * 0.5;
        let frequency = scale.mul_add(0.43, 0.43).min(0.88).min(scale * 0.86);
        let root = scale.sqrt().sqrt();
        let window = if root > 0.88 { 0.22 } else { root * 0.25 };
        let exponent = (scale * 1.6).clamp(0.7, 1.6);
        for py in 0..PHASES {
            let fy = (15.5 - py as f64) * 0.0625;
            for px in 0..PHASES {
                let fx = (15.5 - px as f64) * 0.0625;
                let mut row = [0.; TAPS * TAPS];
                let mut sum = 0.;
                for y in 0..TAPS {
                    let dy = fy + (y as f64 - 2.);
                    for x in 0..TAPS {
                        let dx = fx + (x as f64 - 2.);
                        let angle = dx.mul_add(dx, dy * dy).sqrt() * ANGLE;
                        let argument = frequency * angle;
                        let wave = argument.sin() / argument;
                        let envelope = (window * angle).cos().max(0.).powf(exponent);
                        row[y * TAPS + x] = wave * envelope;
                        sum = wave.mul_add(envelope, sum);
                    }
                }
                let reciprocal = 1. / sum;
                let start = (py * PHASES + px) * TAPS * TAPS;
                for (out, value) in values[start..start + TAPS * TAPS].iter_mut().zip(row) {
                    *out = (value * reciprocal) as f32;
                }
            }
        }
    } else {
        let (sx, sy) = if sx >= sy {
            (sx.min(1.1), sy.min(0.8))
        } else {
            (sx.min(0.8), sy.min(1.1))
        };
        let axis = |scale: f64, phase: usize| {
            let frequency = (scale * 0.94).min(1.) * ANGLE;
            let root = scale.sqrt().sqrt();
            let window = if root > 0.9 {
                f64::from_bits(0x3fe6_9e94_24e5_9296)
            } else {
                (root * ANGLE) * 0.25
            };
            let exponent = (scale + scale).min(2.);
            let fraction = (15.5 - phase as f64) * 0.0625;
            std::array::from_fn::<_, TAPS, _>(|tap| {
                let distance = fraction + (tap as f64 - 2.);
                let argument = frequency * distance;
                let wave = argument.sin() / argument;
                wave * (window * distance).cos().max(0.).powf(exponent)
            })
        };
        for py in 0..PHASES {
            let y = axis(sy, py);
            for px in 0..PHASES {
                let x = axis(sx, px);
                let mut sum = 0.;
                for &row in &y {
                    for &column in &x {
                        sum = column.mul_add(row, sum);
                    }
                }
                let reciprocal = 1. / sum;
                let start = (py * PHASES + px) * TAPS * TAPS;
                for row in 0..TAPS {
                    for column in 0..TAPS {
                        values[start + row * TAPS + column] =
                            ((y[row] * x[column]) * reciprocal) as f32;
                    }
                }
            }
        }
    }
    if values.iter().any(|v| !v.is_finite()) {
        return Err("nonfinite photographic resize kernel".into());
    }
    Ok(values)
}

impl Prepared {
    fn new(params: &EncodeParams) -> Result<Option<Self>> {
        let [w, h, rotation, _] = params.source;
        let [left, top, right, bottom] = params.crop;
        let [ow, oh, _, _] = params.output;
        if w == 0
            || h == 0
            || left >= right
            || top >= bottom
            || right > w
            || bottom > h
            || ow == 0
            || oh == 0
            || !matches!(rotation, 0 | 90 | 180 | 270)
        {
            return Err("invalid photographic resize geometry".into());
        }
        if params.mapping[0][3] != 0. && (w > i16::MAX as u32 || h > i16::MAX as u32) {
            return Err("photographic resize exceeds signed 16.16 coordinates".into());
        }
        if params.mapping[0][3] != 0. {
            let mut rows = params.mapping;
            for row in &mut rows {
                row[0] /= params.output[0] as f32;
                row[1] /= params.output[1] as f32;
                row[2] += (row[0] + row[1]) * 0.5;
            }
            let scale = |axis: usize| 1. / f64::from(rows[0][axis].hypot(rows[1][axis]));
            let fixed = |v: f32| (f64::from(v) * 65536.).round() as i32;
            let scales = [scale(0), scale(1)];
            validate_scales(scales[0], scales[1])?;
            return Ok(Some(Self {
                mapping: Mapping {
                    origin: [fixed(rows[0][2]), fixed(rows[1][2]), 0, 0],
                    increments: [
                        fixed(rows[0][0]),
                        fixed(rows[1][0]),
                        fixed(rows[0][1]),
                        fixed(rows[1][1]),
                    ],
                },
                scales: Some(scales),
            }));
        }
        let crop = [right - left, bottom - top];
        if native_encoding(params) {
            return Ok(None);
        }
        if w > i16::MAX as u32 || h > i16::MAX as u32 {
            return Err("photographic resize exceeds signed 16.16 coordinates".into());
        }
        let logical = if rotation.is_multiple_of(180) {
            [ow, oh]
        } else {
            [oh, ow]
        };
        let scales = std::array::from_fn::<_, 2, _>(|i| {
            f64::from(logical[i]) / f64::from(crop[i].saturating_sub(1).max(1))
        });
        let steps = std::array::from_fn::<_, 2, _>(|i| {
            if crop[i] == 1 {
                0
            } else {
                (65536. / scales[i]) as i32
            }
        });
        let start = |n: u32| ((n as i32) << 16) + 32768;
        // A singleton crop axis has no coordinate advance.
        let end = |n: u32, size: u32| start(n - 1) - if size == 1 { 0 } else { 65536 };
        let [dx, dy] = steps;
        let (x, y, increments) = match rotation {
            0 => (start(left), start(top), [dx, 0, 0, dy]),
            90 => (start(left), end(bottom, crop[1]), [0, -dy, dx, 0]),
            180 => (end(right, crop[0]), end(bottom, crop[1]), [-dx, 0, 0, -dy]),
            270 => (end(right, crop[0]), start(top), [0, dy, -dx, 0]),
            _ => unreachable!(),
        };
        let direct = scales == [1., 1.];
        if !direct {
            validate_scales(scales[0], scales[1])?;
        }
        Ok(Some(Self {
            mapping: Mapping {
                origin: [x, y, i32::from(direct), 0],
                increments,
            },
            scales: (!direct).then_some(scales),
        }))
    }

    fn build_coefficients(&self) -> Result<Vec<f32>> {
        match self.scales {
            Some([sx, sy]) => coefficients(sx, sy),
            None => Ok(vec![0.]),
        }
    }
}

/// The source rectangle whose samples reach `output`: each output sample
/// reads a 4x4 block around its mapped position, clamped to the source. None
/// means the whole source: no rectangle was asked for, or the resize reads
/// its input unchanged.
pub(crate) fn input_bounds(
    params: &EncodeParams,
    output: Option<[u32; 4]>,
) -> Result<Option<[u32; 4]>> {
    let (Some([x0, y0, x1, y1]), Some(prepared)) = (output, Prepared::new(params)?) else {
        return Ok(None);
    };
    if x0 >= x1 || y0 >= y1 {
        return Err("invalid photographic resize region".into());
    }
    let Mapping { origin, increments } = prepared.mapping;
    let direct = origin[2] != 0;
    let mut bounds = [u32::MAX, u32::MAX, 0, 0];
    for (x, y) in [(x0, y0), (x1 - 1, y0), (x0, y1 - 1), (x1 - 1, y1 - 1)] {
        for axis in 0..2 {
            let fixed = i64::from(origin[axis])
                + i64::from(x) * i64::from(increments[axis])
                + i64::from(y) * i64::from(increments[axis + 2]);
            let sample = fixed >> 16;
            let (first, end) = if direct {
                (sample, sample + 1)
            } else {
                (sample - 1, sample + TAPS as i64 - 1)
            };
            let size = i64::from(params.source[axis]);
            bounds[axis] = bounds[axis].min(first.clamp(0, size - 1) as u32);
            bounds[axis + 2] = bounds[axis + 2].max(end.clamp(1, size) as u32);
        }
    }
    Ok(Some(bounds))
}

/// Only resized exports need a floating-point intermediate.
struct Resize<P> {
    prepared: Prepared,
    rgb: Slot<P, [f32; 3]>,
    params: UniformSlot<P, EncodeParams>,
    mapping: UniformSlot<P, Mapping>,
    weights: TableSlot<P, f32>,
}

fn declare_resize<P>(b: &mut Builder<P>, params: &EncodeParams) -> Result<Option<Resize<P>>> {
    let Some(prepared) = Prepared::new(params)? else {
        return Ok(None);
    };
    let [w, h, ..] = params.output;
    let count = if prepared.scales.is_some() {
        COEFFICIENTS
    } else {
        1
    };
    Ok(Some(Resize {
        prepared,
        rgb: b.plane(
            "Resized photographic RGB",
            Unspecified,
            foveonic_engine::Geometry::Fixed([w, h]),
        ),
        params: b.uniform(),
        mapping: b.uniform(),
        weights: b.table_slot("Photographic resize phases", count),
    }))
}

fn resize<P>(
    ctx: &Run<P>,
    input: ReadBinding<f32>,
    params: &EncodeParams,
    work: Option<Resize<P>>,
) -> Result<(Option<Scratch<f32>>, EncodeParams)> {
    let Some(work) = work else {
        return Ok((None, *params));
    };
    let prepared = work.prepared;
    let gpu = ctx.gpu;
    if params.source[3] != 0 {
        return Err("photographic resize requires packed floating RGB".into());
    }
    let [ow, oh, ..] = params.output;
    let groups = shader::Main::groups([ow, oh]);
    if groups
        .iter()
        .any(|&n| n > gpu.limits().max_compute_workgroups_per_dimension)
    {
        return Err("photographic resize exceeds GPU dispatch limits".into());
    }
    let mut output = ctx.acquire(work.rgb)?.flatten();
    let uniform = ctx.upload_uniform(work.params, params)?;
    let mapping = ctx.upload_uniform(work.mapping, &prepared.mapping)?;
    let key = prepared
        .scales
        .map_or([0, 0], |[sx, sy]| [sx.to_bits(), sy.to_bits()]);
    let weights = ctx.cached_table(work.weights, key, || prepared.build_coefficients())?;
    shader::Main {
        input_pixels: input,
        params: &uniform,
        resized_pixels: output.write(),
        resize_coefficients: weights.binding(),
        resize_mapping: &mapping,
    }
    .dispatch_groups(gpu, groups);
    Ok((
        Some(output),
        EncodeParams {
            mapping: [[0.; 4]; 2],
            source: [ow, oh, 0, 0],
            crop: [0, 0, ow, oh],
            output: params.output,
        },
    ))
}

/// Native encoding reads only its crop, so it can run on a rectangle holding
/// it. Resizing and affine sampling declare how far they read but still take
/// their whole input.
fn native_encoding(params: &EncodeParams) -> bool {
    let [l, t, r, b] = params.crop;
    if l >= r || t >= b || params.mapping[0][3] != 0. {
        return false;
    }
    let extent = if params.source[2].is_multiple_of(180) {
        [r - l, b - t]
    } else {
        [b - t, r - l]
    };
    params.output[..2] == extent
}

mod encode {
    use super::{EncodeParams as Params, Transform};
    crate::gpu::bindings!(finish::encode);
}
mod shader {
    use super::{EncodeParams as Params, Mapping as ResizeMapping};
    crate::gpu::bindings!(finish::resize);
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Transform {
    rows: [[f32; 4]; 3],
}

#[derive(Clone, Copy)]
pub(crate) struct Encoded(TiffColorSpace);
impl Kind for Encoded {
    type Element = u32;
    fn data(self) -> DataType {
        DataType::EncodedRgb16(self.0)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Encode {
    pub params: EncodeParams,
    pub space: ColorSpace,
    pub destination: TiffColorSpace,
}
impl Encode {
    pub(crate) fn set_input_bounds(&mut self, bounds: [u32; 4]) -> Result<()> {
        let params = &mut self.params;
        if params.crop[0] < bounds[0]
            || params.crop[1] < bounds[1]
            || params.crop[2] > bounds[2]
            || params.crop[3] > bounds[3]
        {
            return Err("encoding crop exceeds its available RGB input".into());
        }
        params.source[..2].copy_from_slice(&[bounds[2] - bounds[0], bounds[3] - bounds[1]]);
        params.crop = std::array::from_fn(|i| params.crop[i] - bounds[i % 2]);
        Ok(())
    }
}
impl NodeParameters for Encode {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.params);
        v.scalar(&(self.destination as u32));
    }
}
pub(crate) struct Ports {
    pub input: In<Self, Mapped>,
    pub output: Out<Self, Encoded>,
    resize: Option<Resize<Self>>,
    params: UniformSlot<Self, EncodeParams>,
    transform: UniformSlot<Self, Transform>,
}
impl PreparedNode for Encode {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Encoded>;
    fn node_label(&self) -> &'static str {
        "submit encode"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let [w, h, ..] = self.params.source;
        b.require_extent([w, h]);
        let [ow, oh, ..] = self.params.output;
        let (rule, window) = if native_encoding(&self.params) {
            (SupportRule::Fixed(self.params.crop), Window::Reads)
        } else {
            (SupportRule::Resample(self.params), Window::Whole)
        };
        Ports {
            resize: b
                .over_grid(|b, _| declare_resize(b, &self.params))
                .flatten(),
            params: b.uniform(),
            transform: b.uniform(),
            input: b.input(Mapped(self.space), rule, window),
            output: b.output(
                "export.rgb16",
                Encoded(self.destination),
                foveonic_engine::Geometry::Fixed([ow, oh]),
            ),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let (resized, params) = resize(ctx, input.binding(), &self.params, ports.resize)?;
        let transform = &ctx.upload_uniform(
            ports.transform,
            &Transform {
                rows: self.destination.transform(self.space),
            },
        )?;
        let mut output = ctx.zeroed(ports.output, "Encoded packed RGB16")?;
        let [w, h, ..] = params.output;
        encode::Main {
            input_pixels: resized.as_ref().map_or(input.binding(), Scratch::read),
            params: &ctx.upload_uniform(ports.params, &params)?,
            output_pixels: output.binding(),
            transform,
        }
        .dispatch_over(ctx.gpu, [w, h]);
        Ok(output)
    }
}
