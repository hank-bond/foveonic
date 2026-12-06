//! Summarizes a display ICC profile: its description, primaries and whether they are sRGB's.

use serde_json::{json, Value};

/// Largest colorant difference, in D50 XYZ, still read as the sRGB profile.
/// Real sRGB profiles differ from moxcms's own in the fourth decimal.
const SRGB_COLORANT_TOLERANCE: f64 = 0.002;

pub fn summary(bytes: &[u8]) -> Value {
    let profile = match moxcms::ColorProfile::new_from_slice(bytes) {
        Ok(profile) => profile,
        Err(error) => return json!({"bytes": bytes.len(), "error": format!("{error:?}")}),
    };
    let srgb = moxcms::ColorProfile::new_srgb();
    let colorants = |p: &moxcms::ColorProfile| [p.red_colorant, p.green_colorant, p.blue_colorant];
    let difference = colorants(&profile)
        .iter()
        .zip(colorants(&srgb))
        .flat_map(|(a, b)| [a.x - b.x, a.y - b.y, a.z - b.z])
        .fold(0.0_f64, |largest, d| largest.max(d.abs()));
    let xy = |c: moxcms::Xyzd| {
        let sum = c.x + c.y + c.z;
        if sum == 0.0 {
            [0.0, 0.0]
        } else {
            [c.x / sum, c.y / sum]
        }
    };
    let lut_based =
        profile.lut_b_to_a_colorimetric.is_some() || profile.lut_a_to_b_colorimetric.is_some();
    json!({
        "bytes": bytes.len(),
        "description": profile.description.as_ref().map(text),
        "class": format!("{:?}", profile.profile_class),
        "color_space": format!("{:?}", profile.color_space),
        "matrix_shaper": profile.red_trc.is_some(),
        "lut_based": lut_based,
        "primaries_xy_d50": colorants(&profile).map(xy),
        "srgb_primaries": difference <= SRGB_COLORANT_TOLERANCE,
    })
}

fn text(text: &moxcms::ProfileText) -> String {
    match text {
        moxcms::ProfileText::PlainString(value) => value.clone(),
        moxcms::ProfileText::Localizable(values) => {
            values.first().map(|v| v.value.clone()).unwrap_or_default()
        }
        moxcms::ProfileText::Description(value) => value.ascii_string.clone(),
    }
}
