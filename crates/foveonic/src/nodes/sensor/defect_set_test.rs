//! Checks defect-set ordering, duplicate marks, state range, packed-map sizing and GPU expansion.

use super::*;
use crate::{
    gpu::Context,
    graph::contract::{run_for_test, Builder, DefectMap, Image, Out, PreparedNode},
};

pub(crate) struct Ports {
    output: Out<Self, DefectMap>,
    expansion: Option<Expansion<Self>>,
}
impl PreparedNode for DefectSet {
    type Ports = Ports;
    type Output = Image<DefectMap>;
    fn node_label(&self) -> &'static str {
        "expand defects"
    }
    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports {
            expansion: self.expansion(b),
            output: b.output("test.map", DefectMap, foveonic_engine::Geometry::Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let mut map = ctx.zeroed(ports.output, "Packed map")?;
        self.expand_into(ctx, ports.expansion, map.binding())?;
        Ok(map)
    }
}

#[test]
fn last_mark_for_a_pixel_wins_and_clear_marks_are_dropped() {
    let set = DefectSet::new(
        [10, 10],
        [(42, 2), (7, 1), (42, 1), (9, 2), (9, 0), (3, 0), (7, 3)],
    )
    .unwrap();
    assert_eq!(&*set.entries, &[[7, 3], [42, 1]]);
    assert_eq!(set.len(), 2);
}

#[test]
fn rejects_marks_outside_the_image_or_three_bits() {
    assert!(DefectSet::new([10, 10], [(100, 1)]).is_err());
    assert!(DefectSet::new([10, 10], [(99, 8)]).is_err());
    assert!(DefectSet::new([0, 10], []).is_err());
    assert!(DefectSet::new([10, 10], [(99, 7)]).is_ok());
}

#[test]
fn packed_rows_start_on_a_new_word() {
    assert_eq!(map_bytes([16, 3]), 12);
    assert_eq!(map_bytes([17, 3]), 24);
    assert_eq!(map_bytes([5888, 3672]), 5888 / 16 * 3672 * 4);
}

#[test]
#[ignore = "gpu"]
fn expansion_packs_every_state_into_its_row_word() {
    let gpu = Context::test();
    let extent = [37, 9];
    let marks: Vec<_> = (0..extent[0] * extent[1])
        .filter(|i| i % 3 != 0)
        .map(|i| (i, 1 + i % 3))
        .collect();
    let set = DefectSet::new(extent, marks.iter().copied()).unwrap();
    let mut expected = vec![0_u32; (map_bytes(extent) / 4) as usize];
    let words = extent[0].div_ceil(PIXELS_PER_WORD);
    for &(index, state) in &marks {
        let [x, y] = [index % extent[0], index / extent[0]];
        expected[(y * words + x / PIXELS_PER_WORD) as usize] |= state << ((x % 16) * 2);
    }
    let expand = |set: &DefectSet| {
        run_for_test(
            gpu.executor(),
            "ExpandDefects",
            set,
            extent,
            &[],
            &mut Default::default(),
        )
    };
    let map = expand(&set).unwrap();
    assert_eq!(
        gpu.readback(map.buffer()).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&expected)
    );
    // A channel mask's third bit would spill into the next pixel.
    let channels = DefectSet::new(extent, [(5, 4)]).unwrap();
    assert!(expand(&channels).is_err());
}
