// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A registered texture's pixels, read back with a copy of the test's own —
//! never the op under test — for the escalate ops' tests.

use crate::core::context::GpuContext;
use crate::core::rhi::VulkanLayout;
use crate::host_rhi::{VulkanAccess, VulkanStage};
use crate::vulkan::rhi::ImageCopyRegion;

/// Longest an escalate op's test waits for a texture readback, in nanoseconds. It bounds a readback
/// that never completes, not how long one takes: a readback here completes within a few
/// milliseconds, but under synchronization validation the sweep shares the GPU between every test
/// process and whatever else the machine runs on it, and a bound near the readback's own time
/// fails a test the GPU only reached late.
pub(super) const A_TEST_READBACK_WAITS_AT_MOST_NS: u64 = 30_000_000_000;

/// Every byte of the texture registered as `surface_id`, `bytes_per_texel` a
/// texel, tightly packed. The texture goes back to the layout its registration
/// names, which must be a layout an image can be moved into (not `UNDEFINED`),
/// so whatever uses it next finds it where the registration says.
pub(super) fn bytes_of_a_registered_texture(
    gpu: &GpuContext,
    surface_id: &str,
    bytes_per_texel: u32,
) -> Vec<u8> {
    let registration = gpu
        .producer_registered_texture_for_surface_id(surface_id)
        .expect("the texture is registered in this process");
    let known_layout = registration.current_layout();
    let texture = registration.texture();
    let (width, height) = (texture.width(), texture.height());
    let byte_count = (width * height * bytes_per_texel) as usize;
    let readback = gpu
        .acquire_storage_buffer(
            &crate::core::rhi::TensorStorageBufferLayout::of_bytes(byte_count as u64)
                .expect("a non-zero readback"),
        )
        .expect("readback allocation");
    let mut recorder = gpu
        .create_command_recorder("registered_texture_test_readback")
        .expect("recorder");
    recorder.begin().expect("begin");
    recorder
        .record_image_barrier(
            texture,
            known_layout,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_READ,
        )
        .expect("to transfer-src");
    recorder
        .record_copy_image_to_buffer(
            texture,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            &readback,
            ImageCopyRegion::tightly_packed(width, height),
        )
        .expect("read back");
    recorder
        .record_image_barrier(
            texture,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            known_layout,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::ALL_COMMANDS,
            VulkanAccess::TRANSFER_READ,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
        )
        .expect("back to the known layout");
    recorder
        .record_buffer_barrier(
            &readback,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::HOST,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::HOST_READ,
        )
        .expect("host-read barrier");
    recorder.submit_and_wait().expect("submit the readback");
    // SAFETY: the readback holds `byte_count` bytes the copy above wrote, and
    // the wait above retired it.
    unsafe { std::slice::from_raw_parts(readback.mapped_ptr(), byte_count) }.to_vec()
}
