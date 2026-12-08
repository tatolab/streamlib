// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Cube textures: a pass renders each face of a chained cube its own colour,
//! the chain is filled for all six faces at once, and a shader sampling by
//! direction reads each axis's face back at a chosen level; and the cubes a
//! texture cannot be refused by name.

use super::mip_chains_and_level_targets::{
    FILL_FRAGMENT_SLANG, assert_close, full_screen_kernel, full_screen_triangle, read_back,
    sampled_usage,
};
use super::*;
use crate::core::rhi::{
    CUBE_FACE_COUNT, SamplerDescriptor, SamplerMipmapMode, Texture, TextureDescriptor,
    TextureShape, TextureSourceLayout, TextureUsages, VulkanLayout,
};
use crate::vulkan::rhi::{HostVulkanTexture, RhiCommandRecorder, VulkanAccess, VulkanStage};

/// Every pixel the bound cube sampled along `chosen.direction`, read from
/// mip level `chosen.level` alone.
const SAMPLE_BY_DIRECTION_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] SamplerCube cube;
struct ChosenDirection {
    float3 direction;
    float level;
};
[[vk::push_constant]] ConstantBuffer<ChosenDirection> chosen;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return cube.SampleLevel(chosen.direction, chosen.level);
}
";

/// The side of the target a sample by direction is drawn into.
const SAMPLE_TARGET_SIDE: u32 = 4;

/// Each face's colour, in face order +X, -X, +Y, -Y, +Z, -Z: six exactly
/// representable colours no two alike.
const FACE_COLOURS: [[u8; 4]; 6] = [
    [255, 0, 0, 255],
    [0, 255, 255, 255],
    [0, 255, 0, 255],
    [255, 0, 255, 255],
    [0, 0, 255, 255],
    [255, 255, 0, 255],
];

/// The direction straight through the centre of each face, in face order.
const FACE_AXES: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

fn cube_descriptor(side: u32) -> TextureDescriptor<'static> {
    TextureDescriptor::new(side, side, TextureFormat::Rgba8Unorm)
        .with_label("cube-test-texture")
        .with_usage(TextureUsages::RENDER_ATTACHMENT | sampled_usage())
        .with_full_mip_chain()
        .with_cube_faces()
}

/// The cube's colour along `direction` at `level`, drawn into a small target
/// and read back as one RGBA8 pixel.
fn sampled_by_direction(
    device: &Arc<HostVulkanDevice>,
    kernel: &VulkanGraphicsKernel,
    cube: &Texture,
    direction: [f32; 3],
    level: u32,
) -> [u8; 4] {
    let target = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            device,
            &TextureDescriptor::new(
                SAMPLE_TARGET_SIDE,
                SAMPLE_TARGET_SIDE,
                TextureFormat::Rgba8Unorm,
            )
            .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
        )
        .expect("the sample target"),
    );
    kernel
        .set_sampled_texture(0, 0, cube)
        .expect("the cube binds");
    kernel
        .set_push_constants_value(0, &[direction[0], direction[1], direction[2], level as f32])
        .expect("the direction stages");
    kernel
        .offscreen_render(
            0,
            &[OffscreenColorTarget {
                texture: &target,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 0.0]),
            }],
            None,
            (SAMPLE_TARGET_SIDE, SAMPLE_TARGET_SIDE),
            full_screen_triangle(),
        )
        .expect("the sample by direction draws");
    let pixels = read_back(
        device,
        &target,
        SAMPLE_TARGET_SIDE,
        TextureSourceLayout::ColorAttachment,
    );
    [pixels[0], pixels[1], pixels[2], pixels[3]]
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
fn each_face_of_a_cube_renders_its_own_colour_and_reads_back_along_its_axis_at_every_level() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    const SIDE: u32 = 16;
    let cube = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(&device, &cube_descriptor(SIDE))
            .expect("a chained cube"),
    );
    assert_eq!(cube.shape(), TextureShape::Cube);
    assert_eq!(cube.vulkan_inner().array_layer_count(), CUBE_FACE_COUNT);
    let level_count = cube.mip_level_count();
    assert_eq!(level_count, 5);

    let fill = full_screen_kernel(&device, "fill-a-face", FILL_FRAGMENT_SLANG, None, 16);
    for (face, colour) in FACE_COLOURS.iter().enumerate() {
        // The first face clears out of a cube holding nothing yet; the rest
        // clear their own face of a cube the earlier passes left in the
        // attachment layout, keeping the faces already drawn.
        let layout_now = if face == 0 {
            VulkanLayout::UNDEFINED
        } else {
            VulkanLayout::COLOR_ATTACHMENT_OPTIMAL
        };
        fill.set_push_constants_value(0, &colour.map(|channel| f32::from(channel) / 255.0))
            .expect("the colour stages");
        fill.offscreen_render(
            0,
            &[OffscreenColorTarget {
                texture: &cube,
                mip_level: 0,
                array_layer: face as u32,
                start: OffscreenAttachmentStart::ClearLevelTo {
                    value: [0.0; 4],
                    layout_now,
                },
            }],
            None,
            (SIDE, SIDE),
            full_screen_triangle(),
        )
        .unwrap_or_else(|refusal| panic!("face {face} draws: {refusal}"));
    }
    let mut recorder = RhiCommandRecorder::new(&device, "cube-fill").expect("a recorder");
    recorder.begin().expect("the recording begins");
    recorder
        .record_mip_chain_from_its_first_level(
            &cube,
            VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        )
        .expect("the fill of every face records");
    recorder.submit_and_wait().expect("the fill runs");

    let sample = full_screen_kernel(
        &device,
        "sample-by-direction",
        SAMPLE_BY_DIRECTION_FRAGMENT_SLANG,
        Some(SamplerDescriptor {
            mipmap_mode: SamplerMipmapMode::Nearest,
            ..SamplerDescriptor::LINEAR_CLAMP
        }),
        16,
    );
    for level in [0, 2, level_count - 1] {
        for (face, axis) in FACE_AXES.iter().enumerate() {
            assert_close(
                sampled_by_direction(&device, &sample, &cube, *axis, level),
                FACE_COLOURS[face],
                2,
                &format!("face {face} along {axis:?} at level {level}"),
            );
        }
    }

    // A whole-image copy carries every level of every face onto a twin cube.
    let twin = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(&device, &cube_descriptor(SIDE)).expect("a twin"),
    );
    let mut recorder = RhiCommandRecorder::new(&device, "cube-copy").expect("a recorder");
    recorder.begin().expect("the recording begins");
    let twin_resting_layout = recorder
        .record_copy_image_to_image(
            &cube,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            &twin,
            VulkanLayout::UNDEFINED,
        )
        .expect("the copy of every face records");
    // A twin entering from UNDEFINED comes to rest in GENERAL; the draw that
    // samples it reads it as SHADER_READ_ONLY_OPTIMAL.
    recorder
        .record_image_barrier(
            &twin,
            twin_resting_layout,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_COMMANDS,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::MEMORY_READ,
        )
        .expect("the twin's move to the sampled layout records");
    recorder.submit_and_wait().expect("the copy runs");
    for level in [0, level_count - 1] {
        for (face, axis) in FACE_AXES.iter().enumerate() {
            assert_close(
                sampled_by_direction(&device, &sample, &twin, *axis, level),
                FACE_COLOURS[face],
                2,
                &format!("the twin's face {face} along {axis:?} at level {level}"),
            );
        }
    }

    // A flat texture of the same extent and chain cannot take six faces.
    let flat = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(sampled_usage())
                .with_full_mip_chain(),
        )
        .expect("a flat chained texture"),
    );
    recorder.begin().expect("the recording begins");
    let refusal = recorder
        .record_copy_image_to_image(
            &cube,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            &flat,
            VulkanLayout::UNDEFINED,
        )
        .expect_err("a copy from a cube onto a flat texture is refused")
        .to_string();
    recorder.abort_recording();
    assert!(refusal.contains("every face onto its twin"), "{refusal}");
}

#[test]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
fn a_cube_that_cannot_be_or_a_draw_that_would_discard_its_faces_is_refused_by_name() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let refusal_of = |result: crate::core::Result<HostVulkanTexture>| match result {
        Ok(_) => panic!("the texture was created"),
        Err(refusal) => refusal.to_string(),
    };
    let not_square = refusal_of(HostVulkanTexture::new_device_local(
        &device,
        &TextureDescriptor::new(16, 8, TextureFormat::Rgba8Unorm).with_cube_faces(),
    ));
    assert!(not_square.contains("faces are square"), "{not_square}");
    let shared = refusal_of(HostVulkanTexture::new(
        &device,
        &TextureDescriptor::new(16, 16, TextureFormat::Rgba8Unorm).with_cube_faces(),
    ));
    assert!(shared.contains("is a cube"), "{shared}");
    let multi_planar = refusal_of(HostVulkanTexture::new_device_local(
        &device,
        &TextureDescriptor::new(16, 16, TextureFormat::Nv12).with_cube_faces(),
    ));
    assert!(multi_planar.contains("multi-planar"), "{multi_planar}");

    let cube = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(&device, &cube_descriptor(16)).expect("a cube"),
    );
    let level_view = cube
        .vulkan_inner()
        .image_view_of_level(0)
        .unwrap_err()
        .to_string();
    assert!(level_view.contains("six faces"), "{level_view}");

    let fill = full_screen_kernel(&device, "fill-refused", FILL_FRAGMENT_SLANG, None, 16);
    let draw_with = |array_layer: u32, start: OffscreenAttachmentStart<[f32; 4]>| {
        fill.offscreen_render(
            0,
            &[OffscreenColorTarget {
                texture: &cube,
                mip_level: 0,
                array_layer,
                start,
            }],
            None,
            (16, 16),
            full_screen_triangle(),
        )
        .unwrap_err()
        .to_string()
    };
    let whole_clear = draw_with(0, OffscreenAttachmentStart::ClearTo([0.0; 4]));
    assert!(whole_clear.contains("has 5 mip levels"), "{whole_clear}");
    let seventh_face = draw_with(
        CUBE_FACE_COUNT,
        OffscreenAttachmentStart::ClearLevelTo {
            value: [0.0; 4],
            layout_now: VulkanLayout::UNDEFINED,
        },
    );
    assert!(
        seventh_face.contains("names array layer 6") && seventh_face.contains("6 layer(s)"),
        "{seventh_face}"
    );

    let single_level_cube = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(16, 16, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::RENDER_ATTACHMENT | sampled_usage())
                .with_cube_faces(),
        )
        .expect("a one-level cube"),
    );
    let whole_clear_of_one_level = fill
        .offscreen_render(
            0,
            &[OffscreenColorTarget {
                texture: &single_level_cube,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0; 4]),
            }],
            None,
            (16, 16),
            full_screen_triangle(),
        )
        .unwrap_err()
        .to_string();
    assert!(
        whole_clear_of_one_level.contains("is a cube")
            && whole_clear_of_one_level.contains("ClearLevelTo"),
        "{whole_clear_of_one_level}"
    );
}
