//! Restores linear detail or applies photographic response to signed root-domain samples.
//!
//! Equations are independently recovered in the reference implementation research.
//! The operation contract uses signed 16-bit code values, not normalized linear RGB.

use crate::{
    color_space::ColorSpace::ProPhotoRgb,
    graph::{
        contract::{
            Builder, Detail, Image, In, Kind, Linear, LinearCodeRgb, Mapped, Out, PreparedNode,
            Read, Run, SignedCodeRgb,
        },
        SupportRule, Window,
    },
    recipe::{RetainedBytes, Shared},
};
use foveonic_engine::Geometry::Inherited;
use std::sync::Arc;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::signed_response);
}

// Signed codes address tables through their low 16 bits, including negatives.
const LUT_LEN: usize = 65536;
const LUT_MASK: i32 = 65535;
// Root, linear and tone code domains use 4096 codes per unit of signal (Q12).
// This is distinct from the final encoded 16-bit range, whose white is 65535.
pub(crate) const SIGNAL_CODE_UNIT: f64 = 4096.;
const ENCODED_WHITE: f64 = 65535.;
const SATURATION_Q12_UNIT: f64 = 4096.;
const DETAIL_Q14_UNIT: f64 = 16384.;
// Keep the recovered literal, rather than rounding the cubic/root offset.
const ROOT_OFFSET: f64 = 0.008000000000000002;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Controls {
    pub exposure: f64,
    pub shadows: f64,
    pub contrast: f64,
    pub highlights: f64,
    pub saturation: f64,
}

/// Functional tone adjustments selected by the recipe, independent of camera identity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ToneAdjustments {
    pub exposure: f64,
    pub shadows: f64,
    pub contrast: f64,
    pub highlights: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Prepared {
    /// Exponential, root, three tone channels, linear response tables.
    /// The response stores f32 bits. Other tables contain integer code values.
    tables: Shared<i32>,
    saturation: [i32; 9],
    guard_white: f32,
}

impl Prepared {
    fn response_key(&self, detail: Option<&LinearDetail>) -> crate::recipe::Key {
        let mut key = self.tables.key().slice(&self.saturation);
        if let Some(detail) = detail {
            key = key.with(&detail.detail_q14);
        }
        key.with(&self.guard_white)
    }
    pub(crate) fn account(&self, retained: &mut RetainedBytes) {
        self.tables.account(retained);
    }

    pub(crate) fn with_clipping_protection(mut self, enabled: bool) -> Self {
        self.guard_white = if enabled && self.saturation[0] > 4096 {
            gamma()
                .iter()
                .take(32768)
                .position(|v| *v == 65535)
                .expect("response white") as f32
        } else {
            0.
        };
        self
    }
}

/// Root-domain detail strength without photographic tone or encoding.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinearDetail {
    detail_q14: i32,
}

fn detail_strength(detail: f64) -> f64 {
    (detail + 1.) * DETAIL_Q14_UNIT
}

pub(crate) fn prepare_linear_detail(detail: f64) -> Result<LinearDetail, String> {
    let strength = detail_strength(detail);
    if !strength.is_finite() || strength < i32::MIN as f64 || strength > i32::MAX as f64 {
        return Err("invalid signed linear detail strength".into());
    }
    Ok(LinearDetail {
        detail_q14: strength as i32,
    })
}

impl Prepared {
    /// Samples the pointwise photographic response for profile fitting.
    /// Input is normalized linear signal after spatial detail. Root conversion
    /// precedes tone here, while detail is already baked into the DNG samples.
    pub(crate) fn evaluate_linear(&self, linear: [f64; 3]) -> [f64; 3] {
        let index = |value: i32| (value & LUT_MASK) as usize;
        let rgb: [i32; 3] = std::array::from_fn(|c| {
            let code = (linear[c] * SIGNAL_CODE_UNIT).round().clamp(-4096., 32767.) as i32;
            let root = self.tables[LUT_LEN + index(code)];
            self.tables[(2 + c) * LUT_LEN + index(root)]
        });
        let candidate: [i32; 3] = std::array::from_fn(|c| {
            self.saturation[c * 3..c * 3 + 3]
                .iter()
                .zip(rgb)
                .fold(2048_i32, |sum, (m, v)| sum.wrapping_add(m.wrapping_mul(v)))
                >> 12
        });
        let candidate = if self.guard_white > 0. {
            let input = rgb.map(f64::from);
            super::saturation_guard::protect(
                input,
                candidate.map(f64::from),
                input.iter().sum::<f64>() / 3.,
                f64::from(self.guard_white),
            )
            .map(|v| v.round() as i32)
        } else {
            candidate
        };
        candidate.map(|code| {
            f64::from(f32::from_bits(
                self.tables[5 * LUT_LEN + index(code)] as u32,
            ))
        })
    }
}

pub(crate) fn prepare(
    c: Controls,
    gains: [f64; 3],
    a: ToneAdjustments,
    response_transfer: crate::color_space::TransferFunction,
) -> Result<Prepared, String> {
    if [
        c.exposure,
        c.shadows,
        c.contrast,
        c.highlights,
        c.saturation,
        a.exposure,
        a.shadows,
        a.contrast,
        a.highlights,
    ]
    .iter()
    .any(|x| !x.is_finite())
        || gains.iter().any(|x| !x.is_finite() || *x <= 0.)
        || matches!(response_transfer, crate::color_space::TransferFunction::Power(gamma)
            if !gamma.is_finite() || gamma <= 0.)
    {
        return Err("invalid signed photographic response parameters".into());
    }
    let exp = exponential();
    let mut tables = exp.clone();
    tables.extend(root());
    tables.extend(tone(c, gains, a, &exp));
    // Preserve the photographic toe and shoulder in this response. Only undo
    // the selected profile encoding, leaving output conversion to the consumer.
    tables.extend(gamma().into_iter().map(|code| {
        (response_transfer.decode(f64::from(code) / ENCODED_WHITE) as f32).to_bits() as i32
    }));
    let off = -c.saturation / 6.;
    let saturation = std::array::from_fn(|i| {
        let value = if i / 3 == i % 3 { 1. - 2. * off } else { off };
        (value * SATURATION_Q12_UNIT + 0.5) as i32
    });
    Ok(Prepared {
        tables: tables.into(),
        saturation,
        guard_white: 0.,
    })
}

// Inverse root mapping: cubic above the join and the reference linear extension
// below it. The join codes and signed clamps are recovered rendering boundaries.
pub(crate) fn exponential() -> Vec<i32> {
    static TABLE: crate::platform::sync::OnceLock<Vec<i32>> =
        crate::platform::sync::OnceLock::new();
    TABLE.get_or_init(build_exponential).clone()
}

fn build_exponential() -> Vec<i32> {
    let mut out = vec![0; LUT_LEN];
    for (i, value) in out.iter_mut().enumerate().take(816) {
        *value = ((i as f64 / SIGNAL_CODE_UNIT - 0.2) * 0.12000000000000002 * SIGNAL_CODE_UNIT)
            .round() as i32;
    }
    for (i, value) in out.iter_mut().enumerate().take(65531).skip(819) {
        let x = i as f64 / SIGNAL_CODE_UNIT;
        *value = (x.mul_add(x * x, -ROOT_OFFSET) * SIGNAL_CODE_UNIT)
            .round()
            .min(32767.) as i32;
    }
    out[65531..].fill(32767);
    for i in -4096_i32..0 {
        out[(i & LUT_MASK) as usize] =
            ((f64::from(i) / SIGNAL_CODE_UNIT - 0.2) * 0.12000000000000002 * SIGNAL_CODE_UNIT)
                .round()
                .max(-288.) as i32;
    }
    out
}

// The negative-code extension is a recovered quadratic continuation. Its 819.2
// constants correspond to 0.2 in Q12. Preserve these literals and evaluation order.
pub(crate) fn root() -> Vec<i32> {
    static TABLE: crate::platform::sync::OnceLock<Vec<i32>> =
        crate::platform::sync::OnceLock::new();
    TABLE.get_or_init(build_root).clone()
}

fn build_root() -> Vec<i32> {
    let mut out: Vec<i32> = (0..LUT_LEN)
        .map(|i| {
            ((i as f64 / SIGNAL_CODE_UNIT + ROOT_OFFSET).powf(1. / 3.) * SIGNAL_CODE_UNIT + 0.5)
                as i32
        })
        .collect();
    for i in -4096_i32..0 {
        let x = ((f64::from(i) / SIGNAL_CODE_UNIT).mul_add(8.333333333333332, 0.2)
            * SIGNAL_CODE_UNIT
            + 819.2)
            .max(0.)
            * 0.5;
        out[(i & LUT_MASK) as usize] = (x * x / 819.2 + 0.5) as i32;
    }
    out
}

pub(crate) fn prepare_tone_table(c: Controls, gains: [f64; 3]) -> Vec<i32> {
    tone(c, gains, ToneAdjustments::default(), &exponential())
}

fn tone(c: Controls, gains: [f64; 3], a: ToneAdjustments, exp: &[i32]) -> Vec<i32> {
    let exposure = c.exposure + a.exposure;
    let shadows = c.shadows + a.shadows;
    // These contrast, shoulder and toe coefficients define the reference
    // photographic appearance. They are rendering constants, not RGB primaries
    // or the destination transfer function. Keep their recovered precision.
    let power = (c.contrast + a.contrast + 2.) * 0.25 * 1.29125 + 0.64375;
    let control = (c.highlights + a.highlights + 2.) * 0.25;
    // Normalize gains by the average of weighted arithmetic and harmonic means.
    // The reference uses green/red/blue weights of 0.5/0.3/0.2.
    let mean = (gains[1] * 0.5
        + gains[0] * 0.3
        + gains[2] * 0.2
        + 1. / (0.5 / gains[1] + 0.3 / gains[0] + 0.2 / gains[2]))
        * 0.5;
    let middle = 0.18_f64.powf(1. - power);
    let shoulder_power = 1.07_f64.powf((control * 1.5 + 1.).powi(4));
    let shoulder_scale = control * 0.44 + 0.66;
    let shoulder = |value: f64| {
        let p = middle * value.powf(power);
        let limit = shoulder_scale * p.powf(0.22);
        p * limit
            * (1. / (p.powf(shoulder_power) + limit.powf(shoulder_power))).powf(1. / shoulder_power)
    };
    let fraction = 1. - power / 2.4;
    let (mut offset, mut join, mut slope) = (0., 0., 0.);
    if fraction > 0. {
        offset = fraction * 0.06;
        join = 0.18_f64.powf((power - 1.) / 2.4);
        join = (((offset + 0.05213316845261357) * join) / (fraction * 1.0521331684526136))
            .powf(1. / (power / 2.4));
        let y = shoulder(join);
        let encoded = if y <= 0.00304 {
            y * 12.923054468333259
        } else {
            (y.powf(1. / 2.4) - 0.05213316845261357) / 0.9478668315473864
        };
        slope = (encoded - offset) / join;
    }
    let mut out = vec![0; 3 * LUT_LEN];
    for channel in 0..3 {
        let row = &mut out[channel * LUT_LEN..(channel + 1) * LUT_LEN];
        let (mut previous_knot, mut previous_value) = (0, 0.);
        for knot in (0..=8160).step_by(32) {
            let signal =
                f64::from(exp[knot]) / SIGNAL_CODE_UNIT - ((2. - shadows) * 0.25 * 2. - 1.) * 0.025;
            let value = signal * (gains[channel] / mean) * exposure.exp2() - 0.005;
            let y = if value >= join {
                shoulder(value)
            } else {
                let encoded = (offset + value * slope).max(0.);
                let linear = encoded / 12.923054468333259;
                if linear > 0.00304 {
                    (encoded * 0.9478668315473864 + 0.05213316845261357).powf(2.4)
                } else {
                    linear
                }
            };
            for (index, sample) in row
                .iter_mut()
                .enumerate()
                .take(knot)
                .skip(previous_knot + 1)
            {
                let weight = (index - previous_knot) as f64 / (knot - previous_knot) as f64;
                *sample = ((y * weight + previous_value * (1. - weight)) * SIGNAL_CODE_UNIT + 0.5)
                    .min(16384.) as i32;
            }
            row[knot] = (y * SIGNAL_CODE_UNIT + 0.5).min(16384.) as i32;
            previous_knot = knot;
            previous_value = y;
        }
        let tail = row[8160];
        row[8161..32768].fill(tail);
    }
    out
}

// Reference photographic response: lifted toe, power segment and highlight
// shoulder. This is more than transfer encoding. prepare() removes only the
// recipe-selected profile encoding after constructing these quantized codes.
fn gamma() -> Vec<i32> {
    static TABLE: crate::platform::sync::OnceLock<Vec<i32>> =
        crate::platform::sync::OnceLock::new();
    TABLE.get_or_init(build_gamma).clone()
}

fn build_gamma() -> Vec<i32> {
    let transfer = |x: f64| {
        let mut value = if x <= 0.0018992897185657936 {
            0.013674885973673709 + x * 9.
        } else {
            x.powf(0.5555555555555556)
        };
        if value > 0.4 {
            value *= 1.5 * (1. / (value.powi(4) + 5.0625)).powf(0.25);
        }
        value
    };
    let mut out = vec![0; LUT_LEN];
    let (mut index, mut knot, mut step, mut previous, mut last) = (0, 0, 8, 0., 0);
    while last < 65535 {
        let value = transfer(knot as f64 / SIGNAL_CODE_UNIT);
        let origin = index as i32 - 1;
        let interval_start = index;
        for (position, sample) in out
            .iter_mut()
            .enumerate()
            .take(knot + 1)
            .skip(interval_start)
        {
            let fraction = (position as i32 - origin) as f64 / (knot as i32 - origin) as f64;
            last = ((previous * (1. - fraction) + fraction * value) * ENCODED_WHITE).round() as i32;
            if last >= 65535 {
                break;
            }
            *sample = last & LUT_MASK;
            index = position + 1;
        }
        knot += step;
        step += 1;
        previous = value;
    }
    out[index..32768].fill(65535);
    for position in (32769..65536).rev() {
        let value = transfer((position as i32 - 65536) as f64 / SIGNAL_CODE_UNIT);
        if value <= 0. {
            break;
        }
        out[position] = (value * ENCODED_WHITE).round() as i32 & LUT_MASK;
    }
    out
}

/// Keep these dispatch modes aligned with signed_response.wgsl.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum ResponseMode {
    Photographic = 0,
    LinearDetail = 1,
    LinearPhotographic = 2,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 4],
    row0: [i32; 4],
    row1: [i32; 4],
    row2: [i32; 4],
    detail_q14: [i32; 4],
}

pub(crate) struct Photographic {
    response: Arc<Prepared>,
    detail: LinearDetail,
}

impl Photographic {
    pub(crate) fn new(response: Arc<Prepared>, detail: f64) -> Result<Self, String> {
        if !detail.is_finite() {
            return Err("invalid signed photographic response parameters".into());
        }
        // The fused response saturates at the Q14 limits. Standalone detail rejects overflow.
        let detail = LinearDetail {
            detail_q14: detail_strength(detail) as i32,
        };
        Ok(Self { response, detail })
    }
}

struct Uploads<P> {
    params: crate::graph::contract::UniformSlot<P, Params>,
    table: crate::graph::contract::TableSlot<P, i32>,
}
impl<P> Uploads<P> {
    fn declare(b: &mut Builder<P>, len: usize) -> Self {
        Self {
            params: b.uniform(),
            table: b.table_slot("Signed response tables", len),
        }
    }
}
pub(crate) struct Ports<T> {
    uploads: Uploads<Self>,
    pub rgb: In<Self, SignedCodeRgb>,
    pub detail: In<Self, Detail>,
    pub output: Out<Self, T>,
}

pub(crate) struct LinearPorts {
    uploads: Uploads<Self>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, Mapped>,
}

impl<T: Kind> Ports<T> {
    fn new(b: &mut Builder<Self>, name: &'static str, kind: T, len: usize) -> Self {
        Self {
            uploads: Uploads::declare(b, len),
            rgb: b.input(SignedCodeRgb, SupportRule::Pointwise, Window::Whole),
            detail: b.input(Detail, SupportRule::Pointwise, Window::Whole),
            output: b.output(name, kind, Inherited),
        }
    }
}

impl crate::graph::contract::NodeIdentity for Photographic {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.response.response_key(Some(&self.detail))
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(&self.response, Prepared::account);
        Some(())
    }
}

impl PreparedNode for Photographic {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "submit signed photographic response"
    }
    type Ports = Ports<Mapped>;
    type Output = Image<Mapped>;

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports::new(
            b,
            "tone.rgb",
            Mapped(ProPhotoRgb),
            self.response.tables.len(),
        )
    }

    fn execute(
        &self,
        ctx: &mut Run<Self::Ports>,
        ports: Self::Ports,
    ) -> crate::source::Result<Self::Output> {
        let params = Params::new(
            ctx.extent,
            ResponseMode::Photographic,
            self.response.saturation,
            self.detail.detail_q14,
            self.response.guard_white,
        );
        dispatch(
            ctx,
            ports.uploads,
            ports.output,
            ctx.read(ports.rgb),
            Some(ctx.read(ports.detail)),
            params,
            &self.response.tables,
        )
    }
}

impl crate::recipe::NodeParameters for LinearDetail {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.detail_q14);
    }
}

impl PreparedNode for LinearDetail {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "submit signed linear detail"
    }
    type Ports = Ports<LinearCodeRgb>;
    type Output = Image<LinearCodeRgb>;

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports::new(b, "detail.linear-codes", LinearCodeRgb, LUT_LEN)
    }

    fn execute(
        &self,
        ctx: &mut Run<Self::Ports>,
        ports: Self::Ports,
    ) -> crate::source::Result<Self::Output> {
        let params = Params::new(
            ctx.extent,
            ResponseMode::LinearDetail,
            [0; 9],
            self.detail_q14,
            0.,
        );
        dispatch(
            ctx,
            ports.uploads,
            ports.output,
            ctx.read(ports.rgb),
            Some(ctx.read(ports.detail)),
            params,
            &exponential(),
        )
    }
}

impl crate::graph::contract::NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.response_key(None)
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, Prepared::account);
        Some(())
    }
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "linear signed photographic response"
    }
    type Ports = LinearPorts;
    type Output = Image<Mapped>;

    fn describe_ports(&self, b: &mut Builder<LinearPorts>) -> LinearPorts {
        LinearPorts {
            uploads: Uploads::declare(b, self.tables.len()),
            input: b.input(Linear(ProPhotoRgb), SupportRule::Pointwise, Window::Whole),
            output: b.output("tone.rgb", Mapped(ProPhotoRgb), Inherited),
        }
    }

    fn execute(
        &self,
        ctx: &mut Run<LinearPorts>,
        ports: LinearPorts,
    ) -> crate::source::Result<Self::Output> {
        let params = Params::new(
            ctx.extent,
            ResponseMode::LinearPhotographic,
            self.saturation,
            0,
            self.guard_white,
        );
        dispatch(
            ctx,
            ports.uploads,
            ports.output,
            ctx.read(ports.input),
            None,
            params,
            &self.tables,
        )
    }
}

impl Params {
    fn new(
        [w, h]: [u32; 2],
        mode: ResponseMode,
        saturation: [i32; 9],
        detail_q14: i32,
        guard_white: f32,
    ) -> Self {
        let [rr, rg, rb, gr, gg, gb, br, bg, bb] = saturation;
        Self {
            size: [w, h, mode as u32, 0],
            row0: [rr, rg, rb, 0],
            row1: [gr, gg, gb, 0],
            row2: [br, bg, bb, 0],
            detail_q14: [detail_q14, guard_white.to_bits() as i32, 0, 0],
        }
    }
}

fn dispatch<P, K: Kind<Element = f32>, T: Kind<Element = f32>>(
    ctx: &mut Run<P>,
    uploads: Uploads<P>,
    output: Out<P, T>,
    source: Read<K>,
    detail: Option<Read<Detail>>,
    params: Params,
    tables: &[i32],
) -> crate::source::Result<Image<T>> {
    let [w, h] = ctx.extent;
    let count = if params.size[2] == ResponseMode::LinearDetail as u32 {
        1
    } else {
        6
    };
    if w == 0 || h == 0 || tables.len() != count * LUT_LEN {
        return Err("invalid signed response geometry or tables".into());
    }
    if shader::Main::groups([w, h])
        .iter()
        .any(|&groups| groups > ctx.gpu.limits().max_compute_workgroups_per_dimension)
    {
        return Err("signed response exceeds GPU dispatch limits".into());
    }
    let mut output = ctx.output(output)?;
    shader::Main {
        params: &ctx.upload_uniform(uploads.params, &params)?,
        source: source.binding(),
        // Linear input already includes detail. The shader still requires a bound buffer.
        detail: detail.map_or_else(|| source.binding(), |p| p.binding()),
        tables: &ctx.upload_declared(uploads.table, tables)?,
        output_rgb: output.binding(),
    }
    .dispatch(ctx);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fingerprint(values: &[i32]) -> u64 {
        values
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .fold(14695981039346656037, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(1099511628211)
            })
    }
    #[test]
    fn full_tables_match_independent_recovered_equations() {
        // Complete-table fingerprints generated with the independent research
        // scalars, including signed extensions, tone joins and variable knots.
        let exp = exponential();
        assert_eq!(fingerprint(&exp), 0x1f07cd9cda2ac7e0);
        assert_eq!(fingerprint(&root()), 0x386f328e77bef66e);
        assert_eq!(fingerprint(&gamma()), 0x3da97a3391d5a76f);
        assert_eq!(
            fingerprint(&tone(
                Controls::default(),
                [1.; 3],
                ToneAdjustments::default(),
                &exp
            )),
            0xbbb4bd4357af67a0
        );
        assert_eq!(
            fingerprint(&tone(
                Controls::default(),
                [1.; 3],
                ToneAdjustments {
                    exposure: 0.6,
                    shadows: -0.2,
                    contrast: 0.4,
                    highlights: 0.2
                },
                &exp
            )),
            0xae8f7b1f1601677f
        );
        for (controls, gains, expected) in [
            ([0.7, -0.4, 0.3, -0.2], [0.9, 1.1, 0.8], 0x5a7b9c388b812522),
            ([-0.8, 0.6, -0.5, 0.4], [1.; 3], 0x8966547060b31cdc),
        ] {
            let c = Controls {
                exposure: controls[0],
                shadows: controls[1],
                contrast: controls[2],
                highlights: controls[3],
                ..Controls::default()
            };
            assert_eq!(
                fingerprint(&tone(c, gains, ToneAdjustments::default(), &exp)),
                expected
            );
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "gpu"]
fn signed_response_keeps_srgb16_output_for_signed_root_pixels() {
    use crate::test_fixtures::{self, fixture};
    use crate::{gpu::Context, profile::Profile};
    let fixture = fixture!("signed-response.json");
    let values = |name: &str| -> Vec<f32> {
        fixture[name]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap() as f32)
            .collect()
    };
    let gpu = Context::test();
    let source = gpu.upload("Signed root RGB", &values("source")).unwrap();
    let detail = gpu.upload("Signed root detail", &values("detail")).unwrap();
    let prepared = prepare(
        Controls::default(),
        [1.; 3],
        ToneAdjustments {
            exposure: 0.6,
            shadows: -0.2,
            contrast: 0.4,
            highlights: 0.2,
        },
        crate::color_space::TransferFunction::Power(461. / 256.),
    )
    .unwrap();
    let output = crate::graph::contract::run_for_test(
        gpu.executor(),
        "SignedPhotographic",
        &Photographic::new(Arc::new(prepared.clone()), 0.).unwrap(),
        [64, 8],
        &[&source, &detail],
        &mut Profile::default(),
    )
    .unwrap();
    let bytes = gpu.readback(output.buffer()).unwrap();
    let transform =
        crate::color_space::TiffColorSpace::Srgb.transform(crate::image::ColorSpace::ProPhotoRgb);
    let codes = bytemuck::cast_slice::<u8, f32>(&bytes)
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|rgb| {
            std::array::from_fn::<f32, 3, _>(|c| {
                let linear = (0..3)
                    .map(|j| transform[c][j] * rgb[j])
                    .sum::<f32>()
                    .clamp(0., 1.);
                let encoded = if linear <= 0.0031308 {
                    linear * 12.92
                } else {
                    1.055 * linear.powf(1. / 2.4) - 0.055
                };
                (encoded * 65535. + 0.5).floor()
            })
        })
        .collect::<Vec<_>>();
    if test_fixtures::updating() {
        return test_fixtures::update("signed-response.json", |f| {
            f["expected"] = serde_json::json!(codes);
        });
    }
    // Adapters may round a code differently.
    test_fixtures::assert_near("sRGB16 code", &codes, &fixture["expected"], 1.);
}

#[cfg(test)]
#[path = "signed_response_test.rs"]
mod response_tests;

#[cfg(test)]
#[test]
#[ignore = "gpu"]
fn linear_detail_preserves_signed_codes_and_headroom_without_photographic_tone() {
    use crate::{gpu::Context, profile::Profile};
    let gpu = Context::test();
    let source = gpu
        .upload("Root samples", &[4096_f32, 0., -4096., 8192., 4096., 0.])
        .unwrap();
    let detail = gpu.upload("Signed spatial detail", &[0_f32, 32.]).unwrap();
    let prepared = prepare_linear_detail(0.).unwrap();
    let output = crate::graph::contract::run_for_test(
        gpu.executor(),
        "SignedLinearDetail",
        &prepared,
        [2, 1],
        &[&source, &detail],
        &mut Profile::default(),
    )
    .unwrap();
    let bytes = gpu.readback(output.buffer()).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    let expected: Vec<f32> = [4096_i32, 0, -4096, 8224, 4128, 32]
        .map(|root| {
            let x = f64::from(root) / 4096.;
            let code = if root < 819 {
                ((x - 0.2) * 0.12000000000000002 * 4096.).round().max(-288.)
            } else {
                (x.mul_add(x * x, -0.008000000000000002) * 4096.)
                    .round()
                    .min(32767.)
            };
            code as f32
        })
        .to_vec();
    assert_eq!(actual, expected);
    assert!(actual[0] > 4096. * 0.9);
    assert!(actual[2] < 0.);
    assert!(actual[3] > 7. * 4096.);
}

#[cfg(test)]
#[test]
#[ignore = "gpu"]
fn pointwise_profile_response_matches_gpu_without_spatial_detail() {
    use crate::{gpu::Context, profile::Profile};
    let gpu = Context::test();
    let prepared = prepare(
        Controls {
            exposure: 0.3,
            saturation: 0.7,
            ..Controls::default()
        },
        [1.; 3],
        ToneAdjustments::default(),
        crate::color_space::TransferFunction::Power(461. / 256.),
    )
    .unwrap();
    let inputs = [[-0.02, 0.01, 0.1], [0.12, 0.5, 1.3], [3., 0.8, 0.01]];
    let root = root();
    let source: Vec<f32> = inputs
        .iter()
        .flat_map(|rgb| {
            rgb.iter().map(|value| {
                let code = (value * 4096_f64).round() as i32;
                root[(code & LUT_MASK) as usize] as f32
            })
        })
        .collect();
    let source = gpu.upload("Profile root samples", &source).unwrap();
    let detail = gpu.upload("No spatial detail", &[0_f32; 3]).unwrap();
    let output = crate::graph::contract::run_for_test(
        gpu.executor(),
        "SignedPhotographic",
        &Photographic::new(Arc::new(prepared.clone()), 0.).unwrap(),
        [3, 1],
        &[&source, &detail],
        &mut Profile::default(),
    )
    .unwrap();
    let bytes = gpu.readback(output.buffer()).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    let technical = crate::graph::contract::run_for_test(
        gpu.executor(),
        "SignedLinearDetail",
        &prepare_linear_detail(0.).unwrap(),
        [3, 1],
        &[&source, &detail],
        &mut Profile::default(),
    )
    .unwrap();
    let technical = gpu.readback(technical.buffer()).unwrap();
    // The profile consumes the actual technical GPU output. It must not repeat
    // the root expansion and its quantization before applying channel tone.
    let expected: Vec<f32> = bytemuck::cast_slice::<u8, f32>(&technical)
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|rgb| {
            prepared
                .evaluate_linear(rgb.map(|v| f64::from(v) / SIGNAL_CODE_UNIT))
                .map(|x| x as f32)
        })
        .collect();
    assert_eq!(actual, expected);
}
