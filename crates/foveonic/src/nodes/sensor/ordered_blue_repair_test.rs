//! Checks ordering-preserving blue-record repair batches against a serial dependency oracle.
use super::*;
use crate::{
    gpu::Context,
    graph::contract::{
        check_allocation, run_for_test, run_for_test_outputs, test_outputs, InputGrid,
    },
    profile::Profile,
};

#[test]
fn dependencies_separate_overlapping_searches_and_keep_distant_jobs_parallel() {
    let records = vec![
        [20, 20, 0x03ff],
        [20, 21, 0x03ff],
        [50, 50, 0x03ff],
        [21, 20, 0x03ff],
    ];
    let p = Directional::new([80, 80], records, 0, 1.).unwrap();
    assert_eq!(&*p.batches, &[[0, 2], [2, 1], [3, 1]]);
    assert_eq!(
        p.jobs.iter().map(|r| [r[0], r[1]]).collect::<Vec<_>>(),
        [[20, 20], [50, 50], [20, 21], [21, 20]]
    );
}
#[test]
fn spatial_batches_match_serial_dependency_oracle() {
    check::<DIRECTIONAL>(0x03ff, 11);
    check::<DARK_OFFSETS>(0x4001, 1);
    check::<GENERAL>(0x0301, 11);
    fn check<const STAGE: u32>(flags: u32, radius: u32) {
        // Cross cell boundaries, revisit coordinates, and reverse traversal.
        let mut records: Vec<_> = (0..400_u32)
            .map(|i| [12 + (i * 17) % 55, 12 + (i * 29) % 55, flags])
            .collect();
        records.extend([[23, 23, flags], [23, 24, flags], [23, 23, flags]]);
        for reverse in [false, true] {
            if reverse {
                records.reverse();
            }
            let mut prior: Vec<([u32; 3], usize)> = Vec::new();
            let mut levels: Vec<Vec<[u32; 4]>> = Vec::new();
            for &record in &records {
                let level = prior
                    .iter()
                    .filter(|(r, _)| {
                        r[0].abs_diff(record[0]) <= radius && r[1].abs_diff(record[1]) <= radius
                    })
                    .map(|(_, level)| level + 1)
                    .max()
                    .unwrap_or(0);
                levels.resize_with(levels.len().max(level + 1), Vec::new);
                levels[level].push([record[0], record[1], record[2], 0]);
                prior.push((record, level));
            }
            let p = Prepared::<STAGE>::new([80, 80], records.clone(), 0, 1.).unwrap();
            let mut jobs = Vec::new();
            let mut batches = Vec::new();
            for level in levels {
                batches.push([jobs.len() as u32, level.len() as u32]);
                jobs.extend(level);
            }
            assert_eq!(&*p.jobs, &jobs[..], "{STAGE:?} reverse={reverse}");
            assert_eq!(&*p.batches, &batches[..], "{STAGE:?} reverse={reverse}");
        }
    }
}

/// Jobs 13 pixels apart on a row run in one batch and share packed map words,
/// so their atomic state writes must match one job per batch.
#[test]
#[ignore = "gpu"]
fn batched_jobs_sharing_map_words_match_serial_repair() {
    let gpu = Context::test();
    let extent = [96_u32, 64];
    let values: Vec<f32> = (0..extent[0] * extent[1])
        .map(|i| 100. + ((i * 73 + i * i * 7) % 4093) as f32 * 0.125)
        .collect();
    let input = gpu.upload("Blue repair fixture", &values).unwrap();
    let sites = [
        [20, 20],
        [20, 33],
        [20, 46],
        [20, 59],
        [21, 72],
        [40, 25],
        [40, 38],
        [52, 30],
    ];
    // Severity 255 selects directional jobs and 1 general ones, three rows
    // below, beside the pixels directional repair marked.
    let records = |flags, dy| sites.map(|[y, x]| [y + dy, x, flags]).to_vec();
    fn serial<const STAGE: u32>(mut prepared: Prepared<STAGE>) -> Prepared<STAGE> {
        prepared.batches = (0..prepared.jobs.len() as u32)
            .map(|i| [i, 1])
            .collect::<Vec<_>>()
            .into();
        prepared
    }
    let directional = Directional::new(extent, records(0x07ff, 0), 0, 1.).unwrap();
    let first_batch = &directional.jobs[..directional.batches[0][1] as usize];
    for x in [33, 46] {
        assert!(first_batch.iter().any(|job| job[0] == 20 && job[1] == x));
    }
    let general = General::new(extent, records(0x0701, 3), 0, 1.).unwrap();
    let run = |directional: Directional, general: General, required: [bool; 2]| {
        let (first, map) = check_allocation(
            gpu.executor(),
            "DirectionalBlueRepair",
            &Arc::new(directional),
            extent,
            &[(&input, extent)],
            &required,
        );
        let map = map.unwrap();
        let original = gpu.readback(map.buffer()).unwrap();
        let blue = check_allocation(
            gpu.executor(),
            "GeneralBlueRepair",
            &Arc::new(general),
            extent,
            &[(first.buffer(), extent), (map.buffer(), extent)],
            &[true],
        );
        assert_eq!(gpu.readback(map.buffer()).unwrap(), original);
        (
            gpu.readback(first.buffer()).unwrap(),
            original,
            gpu.readback(blue.buffer()).unwrap(),
        )
    };
    let batched = run(directional.clone(), general.clone(), [true, true]);
    assert_ne!(batched.0, bytemuck::cast_slice::<f32, u8>(&values));
    assert_ne!(batched.0, batched.2);
    for required in [[false, true], [true, false]] {
        assert_eq!(batched, run(directional.clone(), general.clone(), required));
    }
    assert_eq!(
        batched,
        run(serial(directional), serial(general), [true, true])
    );
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&values)
    );
}

#[test]
fn general_checks_both_grids_before_rewriting_either() {
    let extent = [32, 48];
    let repair = Arc::new(General::new(extent, vec![[20, 20, 0x0701]], 0, 1.).unwrap());
    for wrong in [0, 1] {
        assert!(repair
            .bind(extent, &|_| true, &|slot| InputGrid {
                planned: extent,
                stored: if slot == wrong { [48, 32] } else { extent },
                bytes: if slot == 0 { 32 * 48 * 4 } else { 2 * 48 * 4 }
            })
            .is_err());
    }
}

#[test]
#[ignore = "gpu"]
fn empty_stages_forward_blue_but_publish_marks_for_later_repairs() {
    let gpu = Context::test();
    let extent = [33, 32];
    let input = gpu.upload("Blue fixture", &[5_f32; 33 * 32]).unwrap();
    let mut profile = Profile::default();
    let first = Arc::new(Directional::new(extent, vec![[12, 17, 1]], 0, 1.).unwrap());
    let outputs = test_outputs(&first, extent);
    assert_eq!(
        first.declared_scratch_bytes(extent, &[true, false], &outputs),
        Some(0)
    );
    let before = gpu.executor().activity();
    let (blue, map) = run_for_test_outputs(
        gpu.executor(),
        "DirectionalBlueRepair",
        &first,
        extent,
        &[(&input, extent)],
        &|slot| slot == 0,
        &mut profile,
    )
    .unwrap();
    assert!(blue.buffer().shares_storage(&input));
    assert!(map.is_none());
    let work = gpu.executor().activity().since(before);
    assert_eq!(
        work.storage_bytes + work.uniform_bytes + work.upload_bytes,
        0
    );
    let map_only = |node: &Arc<Directional>| {
        let (blue, map) = check_allocation(
            gpu.executor(),
            "DirectionalBlueRepair",
            node,
            extent,
            &[(&input, extent)],
            &[false, true],
        );
        assert!(blue.buffer().shares_storage(&input));
        map.unwrap()
    };
    let map = map_only(&first);
    let mut expected = [0u32; 3 * 32];
    expected[12 * 3 + 1] = 2 << 2;
    assert_eq!(
        gpu.readback(map.buffer()).unwrap(),
        bytemuck::cast_slice::<_, u8>(&expected)
    );
    let empty = map_only(&Arc::new(Directional::new(extent, vec![], 0, 1.).unwrap()));
    assert_eq!(gpu.readback(empty.buffer()).unwrap(), [0; 3 * 32 * 4]);
    let dark = Arc::new(DarkOffsets::new(extent, vec![], 0, 1.).unwrap());
    let general = Arc::new(General::new(extent, vec![], 0, 1.).unwrap());
    assert_eq!(
        dark.declared_scratch_bytes(extent, &[true], &test_outputs(&dark, extent)),
        Some(0)
    );
    assert_eq!(
        general.declared_scratch_bytes(extent, &[true], &test_outputs(&general, extent)),
        Some(0)
    );
    let before = gpu.executor().activity();
    let dark = run_for_test(
        gpu.executor(),
        "DarkOffsetBlueRepair",
        &dark,
        extent,
        &[&input],
        &mut profile,
    )
    .unwrap();
    let general = run_for_test(
        gpu.executor(),
        "GeneralBlueRepair",
        &general,
        extent,
        &[&input, map.buffer()],
        &mut profile,
    )
    .unwrap();
    assert!(dark.buffer().shares_storage(&input));
    assert!(general.buffer().shares_storage(&input));
    let activity = gpu.executor().activity().since(before);
    assert_eq!((activity.device_copy_bytes, activity.dispatches), (0, 0));
    assert_eq!(
        activity.storage_bytes + activity.uniform_bytes + activity.upload_bytes,
        0
    );
}

#[test]
#[ignore = "gpu"]
fn adjacent_dark_offsets_observe_earlier_jobs_with_no_excluded_neighbors() {
    let gpu = Context::test();
    let extent = [33, 32];
    let mut values = [5_f32; 33 * 32];
    let center = 12 * 33 + 17;
    values[center - 1] = 25.;
    let input = gpu.upload("Blue fixture", &values).unwrap();
    let mut expected = values;
    expected[center] = 11.;
    expected[center + 1] = 7.;
    let jobs = vec![[12, 17, 0x4003], [12, 18, 0x4001]];
    let mut marked = jobs.clone();
    marked.extend([[20, 17, 1], [20, 18, 1]]);
    for records in [jobs, marked] {
        let dark = Arc::new(DarkOffsets::new(extent, records, 0, 2.).unwrap());
        let result = check_allocation(
            gpu.executor(),
            "DarkOffsetBlueRepair",
            &dark,
            extent,
            &[(&input, extent)],
            &[true],
        );
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<_, u8>(&values)
        );
        assert_eq!(
            gpu.readback(result.buffer()).unwrap(),
            bytemuck::cast_slice::<_, u8>(&expected)
        );
    }
}
