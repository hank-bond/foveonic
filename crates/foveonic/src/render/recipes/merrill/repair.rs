//! Selects camera-derived cutoffs and preserves ordered camera records for masked GPU correction.
//!
//! Record decoding and single-exposure cutoff selection follow Foveonic repair_setup.rs at e47af35,
//! adapted with owner permission. GPU arithmetic follows its repair.rs, including prior-write reads.

use crate::{
    nodes::sensor::camera_repair,
    source::{MatrixEncoding, Metadata, Result},
};

#[cfg(test)]
#[path = "repair_test.rs"]
mod ordered_tests;

/// Enabled repair follows the current source's camera cutoff unless explicitly overridden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Threshold {
    #[default]
    Camera,
    Manual(u32),
}
impl Threshold {
    pub fn validate(self) -> Result<()> {
        if matches!(self, Self::Manual(value) if value > 15) {
            return Err("repair badness must be in 0..15".into());
        }
        Ok(())
    }
    /// A manual cutoff needs no threshold table. Resolve camera metadata only
    /// for automatic selection.
    pub fn resolve(self, metadata: &Metadata) -> Result<u32> {
        Ok(self.selection(metadata)?.0)
    }

    // The same camera class selects clusters with a different offset.
    fn selection(self, metadata: &Metadata) -> Result<(u32, Option<u32>)> {
        self.validate()?;
        match self {
            Self::Manual(value) => Ok((value, None)),
            Self::Camera => {
                let class = camera_class(metadata)?;
                let offset = camera_integer(metadata, "BPBadnessOffset", 1)?;
                let cutoff = if class == 0 {
                    0
                } else {
                    class
                        .checked_sub(offset)
                        .ok_or("invalid camera repair cutoff")?
                };
                Ok((cutoff, Some(class)))
            }
        }
    }
}

fn camera_float(metadata: &Metadata, name: &str) -> Result<f32> {
    let Some(m) = metadata
        .matrix(name)
        .filter(|m| m.encoding == MatrixEncoding::Float32 && m.dimensions == [1])
    else {
        return Ok(0.);
    };
    if m.values.len() != 1 || !m.values[0].is_finite() {
        return Err(format!("invalid repair camera key {name}").into());
    }
    Ok(m.values[0] as f32)
}
fn camera_class(metadata: &Metadata) -> Result<u32> {
    let m = metadata
        .matrix("BadnessTable")
        .ok_or("missing repair badness table")?;
    if m.encoding != MatrixEncoding::Float32 || m.dimensions != [4, 3] || m.values.len() != 12 {
        return Err("invalid repair badness table".into());
    }
    let table: [[f32; 3]; 4] =
        std::array::from_fn(|r| std::array::from_fn(|c| m.values[r * 3 + c] as f32));
    let shutter = camera_float(metadata, "CaptureShutter")?;
    let temperature = camera_float(metadata, "SensorTemperature")?;
    if !shutter.is_finite()
        || shutter < 0.
        || !temperature.is_finite()
        || table.iter().flatten().any(|v| !v.is_finite())
        || table
            .iter()
            .any(|r| r[1] <= 0. || r[2] < 0. || r[2].fract() != 0. || r[2] > 15.)
    {
        return Err("invalid repair selection inputs".into());
    }
    // Preserve the reference's float32 exp and rounded products.
    let exponent = f32::from_bits(0x3db17218);
    let thresholds = table.map(|r| r[1] * (r[0] * exponent).exp());
    if thresholds.iter().any(|v| !v.is_finite()) || thresholds.windows(2).any(|r| r[0] <= r[1]) {
        return Err("unordered repair temperature thresholds".into());
    }
    let score = (shutter / 1000.) * (temperature * exponent).exp();
    if !score.is_finite() {
        return Err("nonfinite repair exposure score".into());
    }
    let index = if score <= thresholds[3] {
        3
    } else if score >= thresholds[0] {
        0
    } else {
        (0..4).rev().find(|&i| score <= thresholds[i]).unwrap()
    };
    Ok(table[index][2] as u32)
}

fn camera_integer(metadata: &Metadata, name: &str, default: u32) -> Result<u32> {
    match metadata
        .matrix(name)
        .filter(|m| m.encoding != MatrixEncoding::Int16 && m.dimensions == [1])
    {
        None => Ok(default),
        Some(m)
            if m.values.len() == 1
                && m.values[0].is_finite()
                && (0. ..=u32::MAX as f64).contains(&m.values[0])
                && m.values[0].fract() == 0. =>
        {
            Ok(m.values[0] as u32)
        }
        Some(_) => Err(format!("invalid repair integer key {name}").into()),
    }
}

fn append_records(metadata: &Metadata, name: &str, records: &mut Vec<[u32; 2]>) -> Result<()> {
    let matrix = metadata
        .matrix(name)
        .ok_or_else(|| format!("missing {name} metadata"))?;
    if matrix.dimensions.len() != 2
        || matrix.dimensions[0] != 3
        || matrix.dimensions[1].checked_mul(3) != Some(matrix.values.len())
    {
        return Err("invalid BadPixelsF20 records".into());
    }
    let pixels = metadata
        .width()
        .checked_mul(metadata.height())
        .ok_or("repair dimensions overflow")?;
    if metadata.width() < 3 || metadata.height() < 3 || pixels > u32::MAX as usize / 3 {
        return Err("unsupported repair geometry".into());
    }
    records.reserve(matrix.dimensions[1]);
    for record in matrix.values.as_chunks::<3>().0 {
        if record
            .iter()
            .any(|v| *v < 0. || v.fract() != 0. || *v > u16::MAX as f64)
        {
            return Err("invalid bad-pixel record".into());
        }
        let [y, x, bits] = record.map(|v| v as u32);
        if x >= metadata.width() as u32 || y >= metadata.height() as u32 {
            return Err("bad-pixel record outside sensor".into());
        }
        records.push([y * metadata.width() as u32 + x, bits]);
    }
    Ok(())
}

/// Names the one input of `prepare` besides the photograph.
pub(in crate::render) fn key(threshold: Threshold) -> crate::recipe::Key {
    match threshold {
        Threshold::Camera => crate::recipe::Key::pod(&[0_u32, 0]),
        Threshold::Manual(value) => crate::recipe::Key::pod(&[1, value]),
    }
}

pub(crate) fn prepare(
    metadata: &Metadata,
    threshold: Threshold,
) -> Result<camera_repair::Prepared> {
    let (cutoff, class) = threshold.selection(metadata)?;
    let extent = metadata.record.extent.stored;
    let mut records = Vec::new();
    append_records(metadata, "BadPixelsF20", &mut records)?;
    let main_count = u32::try_from(records.len()).map_err(|_| "too many repair records")?;
    if metadata.matrix("Jpeg_BadClusters").is_some() {
        append_records(metadata, "Jpeg_BadClusters", &mut records)?;
    }
    let model = metadata
        .matrix("ColorNoiseModel")
        .ok_or("missing bad-red noise model")?;
    if model.encoding != MatrixEncoding::Float32
        || model.dimensions != [3, 3]
        || model.values.len() != 9
        || model.values.iter().any(|v| !v.is_finite())
    {
        return Err("invalid bad-red noise model".into());
    }
    if metadata.width() > u16::MAX as usize
        || metadata.height() > u16::MAX as usize
        || model.values.iter().any(|v| !(*v as f32).is_finite())
    {
        return Err("unsupported bad-red geometry or noise model".into());
    }
    let cluster_class = match class {
        None => cutoff,
        Some(0) => 0,
        Some(class) => class
            .checked_sub(camera_integer(metadata, "BCBadnessOffset", 1)?)
            .ok_or("invalid cluster repair cutoff")?,
    };
    let margin = camera_integer(metadata, "BadClusterMargin", 25)?;
    let mut clusters = camera_repair::PackedClusters::default();
    if let Some(matrix) = metadata.matrix("BadClustersF20") {
        read_clusters(&mut clusters, extent, &matrix.values, cluster_class, margin)?;
    }
    camera_repair::prepare(camera_repair::Input {
        extent,
        records,
        main_count,
        cutoff,
        model: std::array::from_fn(|i| model.values[i] as f32),
        clusters,
    })
}

fn read_clusters(
    clusters: &mut camera_repair::PackedClusters,
    [w, h]: [u32; 2],
    values: &[f64],
    badness: u32,
    maximum_margin: u32,
) -> Result<()> {
    if values
        .iter()
        .any(|v| !v.is_finite() || v.fract() != 0. || !(0. ..=65535.).contains(v))
    {
        return Err("invalid packed camera clusters".into());
    }
    let mut remaining = values;
    while !remaining.is_empty() {
        let (header, rest) = remaining
            .split_first_chunk::<4>()
            .ok_or("truncated camera cluster header")?;
        let header = header.map(|v| v as u16);
        let count = usize::from(header[3] & 255);
        let (members, rest) = rest
            .split_at_checked(count)
            .ok_or("truncated camera cluster members")?;
        remaining = rest;
        if u32::from(header[0] >> 14) != badness {
            continue;
        }
        let columns = u32::from(header[0] & 127);
        let rows = u32::from((header[0] >> 7) & 127);
        let y = u32::from(header[1]);
        let x = u32::from(header[2]);
        if columns > 25 || rows > 25 {
            return Err("unsupported camera cluster extent".into());
        }
        if y >= h || x >= w {
            break;
        }
        if count == 0 {
            continue;
        }
        let margin = u32::from(header[3] >> 8).min(maximum_margin);
        let points = members.iter().map(|&member| {
            let member = member as u16;
            let dx = u32::from((member >> 4) & 63);
            let dy = u32::from(member >> 10);
            let layers = u32::from(member & 15);
            [dx, dy, layers]
        });
        clusters.append([w, h], [x, y, columns, rows], margin, points)?;
    }
    Ok(())
}

#[cfg(test)]
struct SelectedRecords {
    params: [u32; 4],
    records: Vec<[u32; 2]>,
}

// The ordered repair shader fixture uses a prefiltered main list.
#[cfg(test)]
fn selected_records(metadata: &Metadata, minimum_badness: u32) -> Result<SelectedRecords> {
    Threshold::Manual(minimum_badness).validate()?;
    let mut records = Vec::new();
    append_records(metadata, "BadPixelsF20", &mut records)?;
    records.retain(|[_, bits]| ((bits >> 8) & 15) >= minimum_badness);
    let [w, h] = metadata.record.extent.stored;
    Ok(SelectedRecords {
        params: [w, h, records.len() as u32, 0],
        records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{Matrix, MatrixEncoding};
    #[test]
    fn invalid_member_is_reported_before_a_truncated_next_cluster() {
        let mut clusters = camera_repair::PackedClusters::default();
        let words = [32897., 20., 20., 2., 1., 1., 7.];
        let err = read_clusters(&mut clusters, [64, 64], &words, 2, 25).unwrap_err();
        assert_eq!(err.to_string(), "invalid camera cluster member or context");
    }

    #[test]
    fn camera_cutoff_tracks_source_and_manual_selection_bypasses_camera_tables() {
        let mut metadata = Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [3, 3],
            Default::default(),
        );
        assert_eq!(Threshold::Manual(3).resolve(&metadata).unwrap(), 3);
        assert!(Threshold::Camera.resolve(&metadata).is_err());
        let matrix = |dimensions, values| Matrix {
            encoding: MatrixEncoding::Float32,
            representation: "f32",
            dimensions,
            values,
        };
        metadata.calibration.matrices.insert(
            "BadnessTable".into(),
            matrix(
                vec![4, 3],
                vec![0., 1000., 0., 0., 100., 1., 0., 10., 2., 0., 1., 3.],
            ),
        );
        assert_eq!(Threshold::Camera.resolve(&metadata).unwrap(), 2);
        metadata
            .calibration
            .matrices
            .insert("CaptureShutter".into(), matrix(vec![1], vec![9000.]));
        assert_eq!(Threshold::Camera.resolve(&metadata).unwrap(), 1);
        metadata
            .calibration
            .matrices
            .insert("SensorTemperature".into(), matrix(vec![1], vec![8.]));
        assert_eq!(Threshold::Camera.resolve(&metadata).unwrap(), 0);
        assert_eq!(Threshold::Manual(3).resolve(&metadata).unwrap(), 3);
        metadata
            .calibration
            .matrices
            .get_mut("SensorTemperature")
            .unwrap()
            .values[0] = f64::NAN;
        assert!(Threshold::Camera.resolve(&metadata).is_err());
        assert!(Threshold::Manual(16).resolve(&metadata).is_err());
    }

    #[test]
    #[ignore = "originals"]
    fn originals_have_valid_camera_cutoffs_and_blue_sign_selects_two() {
        let dir = crate::test_originals();
        for file in [
            "blue-parking-sign",
            "glossy-leaves-and-buds",
            "rocks-and-tree-shadows",
            "sunlit-red-flower",
            "turquoise-still-life",
            "yellow-flowers-and-stroller",
        ] {
            let source = crate::source::Source::open(dir.join(format!("{file}.x3f"))).unwrap();
            let cutoff = Threshold::Camera.resolve(&source.metadata).unwrap();
            assert!(cutoff <= 15);
            if file == "blue-parking-sign" {
                assert_eq!(cutoff, 2);
            }
            assert!(!selected_records(&source.metadata, cutoff)
                .unwrap()
                .records
                .is_empty());
        }
    }

    #[test]
    #[ignore = "originals"]
    fn camera_records_do_not_select_the_two_unlisted_red_speckles() {
        let path = crate::test_originals().join("blue-parking-sign.x3f");
        let source = crate::source::Source::open(path).unwrap();
        // Sensor positions and raw layers of a bolt and a white edge that despeckling corrects.
        let points = [
            ([220, 705], [278., 144., 236.]),
            ([3624, 2264], [159., 106., 287.]),
        ];
        let samples = source.samples();
        for cutoff in 0..=3 {
            let selected = selected_records(&source.metadata, cutoff).unwrap();
            for ([x, y], layers) in points {
                let pixel = y * source.metadata.width() + x;
                assert!(!selected.records.iter().any(|r| r[0] == pixel as u32));
                assert_eq!(samples[pixel * 3..pixel * 3 + 3], layers);
            }
        }
    }

    #[test]
    fn selection_keeps_layer_flags_and_camera_neighbors() {
        let metadata = Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [3, 3],
            Default::default(),
        )
        .calibrated(crate::source::Calibration {
            matrices: [(
                "BadPixelsF20".into(),
                Matrix {
                    encoding: MatrixEncoding::Uint32,
                    representation: "u32",
                    dimensions: vec![3, 2],
                    values: vec![1., 1., 0x43ff as f64, 0., 0., 0x72ff as f64],
                },
            )]
            .into(),
            ..Default::default()
        });
        let prepared = selected_records(&metadata, 3).unwrap();
        assert_eq!(prepared.records, [[4, 0x43ff]]);
        assert_eq!(prepared.params, [3, 3, 1, 0]);
        assert!(selected_records(&metadata, 16).is_err());
    }
}
