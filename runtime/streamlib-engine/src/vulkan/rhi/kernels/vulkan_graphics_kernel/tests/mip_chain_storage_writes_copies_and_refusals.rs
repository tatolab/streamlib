// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! More of a chain's life: a compute dispatch writing one chosen level, a
//! whole-image copy carrying every level onto a twin, and the mip fill
//! refusing a depth format.

use super::mip_chains_and_level_targets::{
    assert_close, chained_texture_with_level_zero, chosen_level_kernel, compiled, fill_the_chain,
    sampled_at_level, sampled_usage,
};
use super::*;
use crate::core::rhi::{
    ComputeBindingSpec, ComputeKernelDescriptor, ShaderCompilationTargetStage, Texture,
    TextureDescriptor, TextureUsages, VulkanLayout,
};
use crate::vulkan::rhi::{
    HostVulkanTexture, RhiCommandRecorder, VulkanAccess, VulkanComputeKernel, VulkanStage,
};

/// Writes one constant colour into every texel of the bound storage image.
const WRITE_A_CONSTANT_COMPUTE_SLANG: &str = "\
[[vk::binding(0, 0)]] [format(\"rgba8\")] RWTexture2D<float4> written_level;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    uint width;
    uint height;
    written_level.GetDimensions(width, height);
    if (invocation.x < width && invocation.y < height) {
        written_level[invocation.xy] = float4(0.2, 0.6, 1.0, 1.0);
    }
}
";

/// The colour [`WRITE_A_CONSTANT_COMPUTE_SLANG`] writes, in RGBA8.
const WRITTEN_COLOUR: [u8; 4] = [51, 153, 255, 255];

/// Move every level of `texture` from `from` to `to`, and wait for it.
fn move_every_level(
    device: &Arc<HostVulkanDevice>,
    texture: &Texture,
    from: VulkanLayout,
    to: VulkanLayout,
) {
    let mut recorder = RhiCommandRecorder::new(device, "move-every-level").expect("a recorder");
    recorder.begin().expect("the recording begins");
    recorder
        .record_image_barrier(
            texture,
            from,
            to,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_COMMANDS,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
        )
        .expect("the barrier records");
    recorder.submit_and_wait().expect("the barrier runs");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_compute_dispatch_writes_one_chosen_level_and_the_neighbouring_levels_keep_theirs() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    const SIDE: u32 = 32;
    const STARTING_COLOUR: [u8; 4] = [10, 200, 30, 255];
    let texture = chained_texture_with_level_zero(
        &device,
        SIDE,
        sampled_usage() | TextureUsages::STORAGE_BINDING,
        |_, _| STARTING_COLOUR,
    );
    // A uniform level 0 fills every level with its colour; the chain rests
    // in GENERAL, the layout a storage write takes.
    let mut recorder = RhiCommandRecorder::new(&device, "fill-to-general").expect("a recorder");
    recorder.begin().expect("the recording begins");
    recorder
        .record_mip_chain_from_its_first_level(
            &texture,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanLayout::GENERAL,
        )
        .expect("the fill records");
    recorder.submit_and_wait().expect("the fill runs");

    let spv = compiled(
        WRITE_A_CONSTANT_COMPUTE_SLANG,
        ShaderCompilationTargetStage::Compute,
        "write-a-constant",
    );
    let kernel = VulkanComputeKernel::new(
        &device,
        &ComputeKernelDescriptor {
            label: "write-a-constant",
            spv: &spv,
            entry_point: "main",
            bindings: &[ComputeBindingSpec::storage_image(0)],
            push_constant_size: 0,
            specialization_constants: &[],
        },
    )
    .expect("the writing kernel builds");
    let written_level = 2;
    kernel
        .set_storage_image_of_level(0, &texture, written_level)
        .expect("level 2 binds as the storage image");
    let (width, height) = texture.vulkan_inner().mip_level_extent(written_level);
    kernel
        .dispatch(width.div_ceil(8), height.div_ceil(8), 1)
        .expect("the write dispatches");
    let refusal = kernel
        .set_storage_image_of_level(0, &texture, texture.mip_level_count())
        .expect_err("a level past the chain has no view")
        .to_string();
    assert!(refusal.contains("mip level"), "{refusal}");

    move_every_level(
        &device,
        &texture,
        VulkanLayout::GENERAL,
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
    );
    let sampler = chosen_level_kernel(&device);
    for level in 0..texture.mip_level_count() {
        let expected = if level == written_level {
            WRITTEN_COLOUR
        } else {
            STARTING_COLOUR
        };
        assert_close(
            sampled_at_level(&device, &sampler, &texture, level, [0.5, 0.5]),
            expected,
            1,
            &format!("level {level} after the dispatch wrote level {written_level}"),
        );
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_whole_image_copy_carries_every_level_of_a_chain_onto_its_twin() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    const SIDE: u32 = 32;
    const FIRST: [u8; 4] = [200, 40, 0, 255];
    const SECOND: [u8; 4] = [0, 120, 240, 255];
    const AVERAGE: [u8; 4] = [100, 80, 120, 255];
    let source = chained_texture_with_level_zero(&device, SIDE, sampled_usage(), |x, y| {
        if (x + y).is_multiple_of(2) {
            FIRST
        } else {
            SECOND
        }
    });
    fill_the_chain(&device, &source);
    // The twin's level 0 holds something else, so a copy that skipped it
    // would show.
    let twin =
        chained_texture_with_level_zero(&device, SIDE, sampled_usage(), |_, _| [0, 0, 0, 255]);

    let mut recorder = RhiCommandRecorder::new(&device, "copy-a-chain").expect("a recorder");
    recorder.begin().expect("the recording begins");
    let twin_resting_layout = recorder
        .record_copy_image_to_image(
            &source,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            &twin,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        )
        .expect("the copy records");
    recorder.submit_and_wait().expect("the copy runs");
    assert_eq!(twin_resting_layout, VulkanLayout::SHADER_READ_ONLY_OPTIMAL);

    let sampler = chosen_level_kernel(&device);
    let texel_centre = 0.5 / SIDE as f32;
    assert_close(
        sampled_at_level(&device, &sampler, &twin, 0, [texel_centre, texel_centre]),
        FIRST,
        1,
        "the twin's level 0 is the source's",
    );
    for level in 1..twin.mip_level_count() {
        assert_close(
            sampled_at_level(&device, &sampler, &twin, level, [0.5, 0.5]),
            AVERAGE,
            2,
            &format!("the twin's level {level} is the source's filled level"),
        );
    }

    // A twin with fewer levels cannot take every level, so it is refused
    // before anything is recorded.
    let shorter = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(sampled_usage())
                .with_mip_level_count(2),
        )
        .expect("a two-level texture"),
    );
    recorder.begin().expect("the recording begins");
    let refusal = recorder
        .record_copy_image_to_image(
            &source,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            &shorter,
            VulkanLayout::UNDEFINED,
        )
        .expect_err("a copy between different level counts is refused")
        .to_string();
    recorder.abort_recording();
    assert!(refusal.contains("mip levels"), "{refusal}");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_mip_fill_of_a_depth_texture_is_refused_by_name() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let depth = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(32, 32, TextureFormat::Depth32Float)
                .with_usage(
                    TextureUsages::DEPTH_ATTACHMENT
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                )
                .with_full_mip_chain(),
        )
        .expect("a depth texture with a chain"),
    );
    let mut recorder = RhiCommandRecorder::new(&device, "refused-depth-fill").expect("a recorder");
    recorder.begin().expect("the recording begins");
    let refusal = recorder
        .record_mip_chain_from_its_first_level(
            &depth,
            VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        )
        .expect_err("a depth texture's chain is not filled by a colour blit")
        .to_string();
    recorder.abort_recording();
    assert!(refusal.contains("depth32_float"), "{refusal}");
}
