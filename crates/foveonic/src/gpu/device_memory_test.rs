//! Checks the GPU limit's margin rule against reported device memory.

use super::*;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

#[test]
fn the_limit_keeps_a_tenth_of_the_budget_free() {
    let memory = DeviceMemory {
        size_bytes: Some(6 * GIB),
        budget_bytes: Some(4500 * MIB),
        usage_bytes: Some(GIB),
        pool: MemoryPool::Separate,
        fixed_limit_bytes: None,
    };
    assert_eq!(memory.limit_bytes(), Some(4500 * MIB - 450 * MIB));
    assert_eq!(memory.others_bytes(), Some(6 * GIB - 4500 * MIB));
}

#[test]
fn the_margin_is_at_least_256_mib() {
    let memory = DeviceMemory {
        budget_bytes: Some(GIB),
        ..Default::default()
    };
    assert_eq!(memory.limit_bytes(), Some(GIB - 256 * MIB));
    let tiny = DeviceMemory {
        budget_bytes: Some(200 * MIB),
        ..Default::default()
    };
    assert_eq!(tiny.limit_bytes(), Some(0));
}

#[test]
fn without_a_budget_the_limit_follows_the_device_size() {
    let memory = DeviceMemory {
        size_bytes: Some(8 * GIB),
        ..Default::default()
    };
    assert_eq!(memory.limit_bytes(), Some(8 * GIB - 858_993_450));
    assert_eq!(memory.others_bytes(), None);
    assert_eq!(DeviceMemory::default().limit_bytes(), None);
}

#[test]
fn a_browser_or_discrete_device_counts_two_totals_and_a_browser_gets_the_fixed_limit() {
    let browser = with_build(
        DeviceMemory::default(),
        wgpu::DeviceType::IntegratedGpu,
        &crate::platform::BROWSER,
    );
    assert_eq!(browser.limit_bytes(), Some(2 * GIB));
    assert_eq!(browser.pool, MemoryPool::Separate);
    let native = with_build(
        DeviceMemory::default(),
        wgpu::DeviceType::IntegratedGpu,
        &crate::platform::NATIVE,
    );
    assert_eq!(native.limit_bytes(), None);
    assert_eq!(native.pool, MemoryPool::Shared);
    let discrete = with_build(
        DeviceMemory::default(),
        wgpu::DeviceType::DiscreteGpu,
        &crate::platform::NATIVE,
    );
    assert_eq!(discrete.pool, MemoryPool::Separate);
}
