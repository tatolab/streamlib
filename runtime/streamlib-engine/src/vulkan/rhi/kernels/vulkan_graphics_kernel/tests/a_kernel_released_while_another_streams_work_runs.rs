// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graphics kernel let go of waits for the GPU work that used it alone,
//! never for another stream's, nor holding up that stream's submissions.

use super::mip_chains_and_level_targets::{
    FILL_FRAGMENT_SLANG, full_screen_kernel, full_screen_triangle,
};
use super::*;
use crate::core::rhi::{Texture, TextureDescriptor, TextureUsages};
use crate::vulkan::rhi::HostVulkanTexture;
use crate::vulkan::rhi::kernels::a_release_while_gpu_work_is_held_back_test_fixture::release_while_another_streams_work_is_held_back;

/// A kernel that drew, let go of while another stream's work is held back on
/// the GPU, is destroyed without waiting for that work, and the other stream
/// submits meanwhile without stalling.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_graphics_kernel_released_while_another_streams_work_runs_waits_for_none_of_it() {
    const SIDE: u32 = 8;
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let kernel = full_screen_kernel(
        &device,
        "released-while-another-stream-runs",
        FILL_FRAGMENT_SLANG,
        None,
        16,
    );
    let target = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::RENDER_ATTACHMENT),
        )
        .expect("a color target"),
    );
    let mut draw = kernel.begin_draw();
    draw.set_push_constants_value(&[0.0f32, 1.0, 0.0, 1.0])
        .expect("the color stages");
    draw_and_wait(
        &device,
        &draw,
        OffscreenColorTarget {
            texture: &target,
            mip_level: 0,
            array_layer: 0,
            start: OffscreenAttachmentStart::ClearTo([0.0; 4]),
        },
        (SIDE, SIDE),
        full_screen_triangle(),
    )
    .expect("the kernel draws");
    // The draw holds the kernel too, which would outlive the release below.
    drop(draw);

    release_while_another_streams_work_is_held_back(&device, move || drop(kernel))
        .assert_neither_waited_on_the_other("a graphics kernel");
}
