// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A foreign Vulkan buffer adopted over a real surface-share service. An
//! unnamed file stands in for the memory: registering it never maps it.

use std::os::windows::io::AsHandle as _;

use streamlib::sdk::rhi::PixelFormat;

use super::windows_foreign_opaque_handle::ForeignVulkanBufferBehindAnOpaqueHandle;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

fn an_nv12_buffer_of_64_by_16() -> ForeignVulkanBufferBehindAnOpaqueHandle {
    ForeignVulkanBufferBehindAnOpaqueHandle {
        width: 64,
        height: 16,
        pixel_format: PixelFormat::Nv12VideoRange,
        allocation_byte_size: 4_096,
        memory_type_index: 3,
        plane_offsets_bytes: vec![0, 1_024],
        plane_strides_bytes: vec![64, 64],
    }
}

#[test]
fn an_adopted_buffer_resolves_with_its_memory_type_and_planes_until_it_is_unregistered() {
    let share = SurfaceShareUnderTest::start("opaque-handle-adoption");
    let exchange_client = share.exchange_client_labeled("opaque-handle-adoption");
    let foreign_memory = tempfile::tempfile().expect("an unnamed file");

    let surface_id = exchange_client
        .register_a_foreign_vulkan_buffer(foreign_memory.as_handle(), &an_nv12_buffer_of_64_by_16())
        .expect("the service adopts the buffer");
    drop(foreign_memory);

    let (checked_out, handles) = exchange_client
        .check_out_surface(&surface_id)
        .expect("the adopted buffer checks out");
    assert!(checked_out.get("error").is_none(), "{checked_out}");
    assert_eq!(checked_out["handle_type"], "opaque_fd");
    assert_eq!(checked_out["vk_memory_type_index"], 3);
    assert_eq!(checked_out["plane_sizes"], serde_json::json!([4_096]));
    assert_eq!(handles.len(), 1);
    drop(handles);
    let _ = exchange_client.release_check_out(&surface_id);

    exchange_client
        .unregister_foreign_surface(&surface_id)
        .expect("the adoption unregisters");
    let (after_release, _) = exchange_client
        .check_out_surface(&surface_id)
        .expect("the round trip completes");
    assert!(after_release.get("error").is_some(), "{after_release}");
}

#[test]
fn planes_outside_the_buffers_allocation_are_refused_before_the_service_hears_of_it() {
    let share = SurfaceShareUnderTest::start("opaque-handle-planes");
    let exchange_client = share.exchange_client_labeled("opaque-handle-planes");
    let foreign_memory = tempfile::tempfile().expect("an unnamed file");

    let refusal = exchange_client
        .register_a_foreign_vulkan_buffer(
            foreign_memory.as_handle(),
            &ForeignVulkanBufferBehindAnOpaqueHandle {
                plane_offsets_bytes: vec![0, 4_000],
                ..an_nv12_buffer_of_64_by_16()
            },
        )
        .expect_err("a plane past the allocation is refused")
        .to_string();
    assert!(refusal.contains("planes were refused"), "{refusal}");
}
