// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Textures with mip chains: the chain filled on the GPU from level 0, a
//! trilinear anisotropic sampler filtering across it on a floor seen at a
//! grazing angle, a pass rendering into one chosen level, and the refusals
//! that guard them.

use super::*;
use crate::core::rhi::{
    DrawCall, SamplerAddressMode, SamplerDescriptor, SamplerMipmapMode,
    ShaderCompilationTargetStage, SlangShaderSourceCompiler, Texture, TextureDescriptor,
    TextureReadbackDescriptor, TextureSourceLayout, TextureUsages, VulkanLayout,
};
use crate::vulkan::rhi::{
    HostVulkanBuffer, HostVulkanTexture, RhiCommandRecorder, VulkanAccess, VulkanStage,
    VulkanTextureReadback,
};

/// A full-screen triangle out of the vertex index alone.
const FULL_SCREEN_TRIANGLE_VERTEX_SLANG: &str = "\
float4 main(uint vertex_index : SV_VulkanVertexID) : SV_Position {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    return float4(corner * 2.0 - 1.0, 0.0, 1.0);
}
";

/// A floor seen from one unit above it, looking along it, in a 256x256
/// target: the horizon crosses row 64, the rows below it are the floor, and
/// a row's distance grows without bound as it nears the horizon. The floor
/// is tiled with the bound texture, one texture repeat per unit, sampled
/// with implicit derivatives, so the sampler picks the level and the
/// anisotropy from each pixel's footprint. Above the horizon is black.
const GRAZING_FLOOR_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D floor_texture;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float2 ndc = fragment_position.xy / 128.0 - 1.0;
    float3 view_ray = float3(ndc.x, -ndc.y - 0.5, 1.0);
    if (view_ray.y >= -0.001) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }
    float distance_along_the_ray = 1.0 / -view_ray.y;
    float2 floor_point = view_ray.xz * distance_along_the_ray;
    return floor_texture.Sample(floor_point);
}
";

/// Every pixel the bound texture's colour at `chosen.uv`, read from mip
/// level `chosen.level` alone.
const SAMPLE_A_CHOSEN_LEVEL_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D chain;
struct ChosenLevel {
    float2 uv;
    float level;
    float unused;
};
[[vk::push_constant]] ConstantBuffer<ChosenLevel> chosen;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return chain.SampleLevel(chosen.uv, chosen.level);
}
";

/// Every pixel one colour, from the push constants.
pub(super) const FILL_FRAGMENT_SLANG: &str = "\
struct Fill {
    float4 colour;
};
[[vk::push_constant]] ConstantBuffer<Fill> fill;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return fill.colour;
}
";

const FLOOR_SIDE: u32 = 256;
const CHECKERBOARD_SIDE: u32 = 256;
const BLACK: [u8; 4] = [0, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
/// The floor rows far enough away that every pixel's footprint covers many
/// checks: rows 66 through 96, from just below the horizon at row 64.
const FAR_FLOOR_ROWS: std::ops::RangeInclusive<u32> = 66..=96;
/// Mid-distance floor rows, where a pixel's footprint is four to six times
/// longer than it is wide.
const MID_FLOOR_ROWS: std::ops::RangeInclusive<u32> = 86..=94;
/// The middle columns of the floor target, within a tenth of its half-width
/// of the centre, where a footprint's long side runs straight away from the
/// camera.
const MIDDLE_COLUMNS: std::ops::Range<u32> = 115..141;
/// The side of the target a chosen-level sample is drawn into.
const SAMPLE_TARGET_SIDE: u32 = 4;

pub(super) fn compiled(
    source: &str,
    stage: ShaderCompilationTargetStage,
    label: &str,
) -> Arc<[u8]> {
    SlangShaderSourceCompiler::new()
        .compile_or_reuse(source, stage, "main", label)
        .unwrap_or_else(|refusal| panic!("{label} compiles: {refusal}"))
}

/// A kernel drawing `fragment_source` over a full-screen triangle into one
/// RGBA8 target, sampling binding 0 through `sampler` when there is one.
pub(super) fn full_screen_kernel(
    device: &Arc<HostVulkanDevice>,
    label: &'static str,
    fragment_source: &str,
    sampler: Option<SamplerDescriptor>,
    push_constant_size: u32,
) -> VulkanGraphicsKernel {
    let vertex = compiled(
        FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
        ShaderCompilationTargetStage::Vertex,
        "full-screen-triangle",
    );
    let fragment = compiled(
        fragment_source,
        ShaderCompilationTargetStage::Fragment,
        label,
    );
    let stages = [
        GraphicsStage::vertex(&vertex),
        GraphicsStage::fragment(&fragment),
    ];
    let bindings: Vec<GraphicsBindingSpec> = sampler
        .map(|sampler| {
            GraphicsBindingSpec::sampled_texture(0, GraphicsShaderStageFlags::FRAGMENT)
                .with_sampler(sampler)
        })
        .into_iter()
        .collect();
    let pipeline_state = GraphicsPipelineState {
        attachment_formats: AttachmentFormats::color_only(TextureFormat::Rgba8Unorm),
        ..default_pipeline_state()
    };
    VulkanGraphicsKernel::new(
        device,
        &GraphicsKernelDescriptor {
            label,
            stages: &stages,
            bindings: &bindings,
            push_constants: if push_constant_size == 0 {
                GraphicsPushConstants::NONE
            } else {
                GraphicsPushConstants {
                    size: push_constant_size,
                    stages: GraphicsShaderStageFlags::FRAGMENT,
                }
            },
            pipeline_state,
            descriptor_sets_in_flight: 1,
        },
    )
    .unwrap_or_else(|refusal| panic!("the {label} kernel builds: {refusal}"))
}

pub(super) fn full_screen_triangle() -> OffscreenDraw {
    OffscreenDraw::Draw(DrawCall {
        vertex_count: 3,
        instance_count: 1,
        first_vertex: 0,
        first_instance: 0,
        viewport: None,
        scissor: None,
    })
}

/// A device-local RGBA8 texture of `side` x `side` with a full mip chain,
/// level 0 holding `texel(x, y)`, every level in SHADER_READ_ONLY_OPTIMAL
/// and the levels below 0 not yet filled.
pub(super) fn chained_texture_with_level_zero(
    device: &Arc<HostVulkanDevice>,
    side: u32,
    usage: TextureUsages,
    texel: impl Fn(u32, u32) -> [u8; 4],
) -> Texture {
    let byte_count = (side as usize) * (side as usize) * 4;
    let staging = HostVulkanBuffer::new_storage_buffer_host_visible(device, byte_count as u64)
        .expect("staging buffer");
    let texels: Vec<u8> = (0..side)
        .flat_map(|y| (0..side).map(move |x| (x, y)))
        .flat_map(|(x, y)| texel(x, y))
        .collect();
    // SAFETY: the staging buffer is host-visible, mapped and `byte_count`
    // bytes long.
    unsafe {
        std::ptr::copy_nonoverlapping(texels.as_ptr(), staging.mapped_ptr(), byte_count);
    }
    let texture = HostVulkanTexture::new_device_local(
        device,
        &TextureDescriptor::new(side, side, TextureFormat::Rgba8Unorm)
            .with_label("mip-chain-test-texture")
            .with_usage(usage)
            .with_full_mip_chain(),
    )
    .expect("a device-local texture with a full chain");
    assert_eq!(
        texture.mip_level_count(),
        crate::core::rhi::full_mip_chain_level_count(side, side)
    );
    // SAFETY: the staging buffer holds level 0's texels and outlives the
    // upload, which waits for its submission.
    let uploaded = unsafe { device.upload_buffer_to_image(staging.buffer(), &texture, side, side) }
        .expect("level 0 uploads");
    assert_eq!(
        uploaded.final_texture_layout,
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
    );
    Texture::from_vulkan(texture)
}

/// Fill `texture`'s chain from level 0 on the GPU, every level resting in
/// SHADER_READ_ONLY_OPTIMAL before and after.
pub(super) fn fill_the_chain(device: &Arc<HostVulkanDevice>, texture: &Texture) {
    let mut recorder = RhiCommandRecorder::new(device, "mip-chain-fill").expect("a recorder");
    recorder.begin().expect("the recording begins");
    recorder
        .record_mip_chain_from_its_first_level(
            texture,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        )
        .expect("the fill records");
    recorder.submit_and_wait().expect("the fill runs");
}

/// A fine checkerboard: 1-texel checks of black and white.
fn checkerboard_texel(x: u32, y: u32) -> [u8; 4] {
    if (x + y).is_multiple_of(2) {
        BLACK
    } else {
        WHITE
    }
}

pub(super) fn sampled_usage() -> TextureUsages {
    TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST
}

/// The floor drawn over `floor_texture` through `sampler`, read back as
/// RGBA8 rows.
fn grazing_floor_drawn_through(
    device: &Arc<HostVulkanDevice>,
    floor_texture: &Texture,
    sampler: SamplerDescriptor,
) -> Vec<u8> {
    let kernel = full_screen_kernel(
        device,
        "grazing-floor",
        GRAZING_FLOOR_FRAGMENT_SLANG,
        Some(sampler),
        0,
    );
    let target = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            device,
            &TextureDescriptor::new(FLOOR_SIDE, FLOOR_SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
        )
        .expect("the floor target"),
    );
    kernel
        .set_sampled_texture(0, 0, floor_texture)
        .expect("the floor texture binds");
    kernel
        .offscreen_render(
            0,
            &[OffscreenColorTarget {
                texture: &target,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 1.0]),
            }],
            None,
            (FLOOR_SIDE, FLOOR_SIDE),
            full_screen_triangle(),
        )
        .expect("the floor draws");
    read_back(
        device,
        &target,
        FLOOR_SIDE,
        TextureSourceLayout::ColorAttachment,
    )
}

pub(super) fn read_back(
    device: &Arc<HostVulkanDevice>,
    texture: &Texture,
    side: u32,
    layout: TextureSourceLayout,
) -> Vec<u8> {
    let readback = VulkanTextureReadback::new(
        device,
        &TextureReadbackDescriptor {
            label: "mip-chain-test-readback",
            format: TextureFormat::Rgba8Unorm,
            width: side,
            height: side,
        },
    )
    .expect("a readback");
    let ticket = readback
        .submit(texture, layout)
        .expect("the readback submits");
    readback
        .wait_and_read(ticket, u64::MAX)
        .expect("the readback completes")
        .to_vec()
}

/// The mean and standard deviation of the red channel along `row` of an
/// RGBA8 image `side` pixels wide.
fn red_mean_and_deviation_of_row(pixels: &[u8], side: u32, row: u32) -> (f64, f64) {
    red_mean_and_deviation_of_row_across(pixels, side, row, 0..side)
}

/// [`red_mean_and_deviation_of_row`] over the pixels of `row` in `columns`
/// alone.
fn red_mean_and_deviation_of_row_across(
    pixels: &[u8],
    side: u32,
    row: u32,
    columns: std::ops::Range<u32>,
) -> (f64, f64) {
    let reds: Vec<f64> = columns
        .map(|x| f64::from(pixels[((row * side + x) * 4) as usize]))
        .collect();
    let mean = reds.iter().sum::<f64>() / reds.len() as f64;
    let variance = reds.iter().map(|red| (red - mean).powi(2)).sum::<f64>() / reds.len() as f64;
    (mean, variance.sqrt())
}

/// Level `level` of `texture` at `uv`, sampled through a kernel that reads
/// that level alone, drawn into a small target and read back as one RGBA8
/// pixel.
pub(super) fn sampled_at_level(
    device: &Arc<HostVulkanDevice>,
    kernel: &VulkanGraphicsKernel,
    texture: &Texture,
    level: u32,
    uv: [f32; 2],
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
        .set_sampled_texture(0, 0, texture)
        .expect("the chain binds");
    kernel
        .set_push_constants_value(0, &[uv[0], uv[1], level as f32, 0.0])
        .expect("the chosen level stages");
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
        .expect("the chosen level draws");
    let pixels = read_back(
        device,
        &target,
        SAMPLE_TARGET_SIDE,
        TextureSourceLayout::ColorAttachment,
    );
    [pixels[0], pixels[1], pixels[2], pixels[3]]
}

/// A kernel sampling one chosen level of a chain, exactly that level.
pub(super) fn chosen_level_kernel(device: &Arc<HostVulkanDevice>) -> VulkanGraphicsKernel {
    full_screen_kernel(
        device,
        "sample-a-chosen-level",
        SAMPLE_A_CHOSEN_LEVEL_FRAGMENT_SLANG,
        Some(SamplerDescriptor {
            mipmap_mode: SamplerMipmapMode::Nearest,
            ..SamplerDescriptor::LINEAR_CLAMP
        }),
        16,
    )
}

pub(super) fn assert_close(actual: [u8; 4], expected: [u8; 4], tolerance: u8, what: &str) {
    for channel in 0..4 {
        assert!(
            actual[channel].abs_diff(expected[channel]) <= tolerance,
            "{what}: got {actual:?}, expected {expected:?} within {tolerance}"
        );
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_fine_checkerboard_floor_at_a_grazing_angle_comes_out_an_even_grey_far_away() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let checkerboard = chained_texture_with_level_zero(
        &device,
        CHECKERBOARD_SIDE,
        sampled_usage(),
        checkerboard_texel,
    );
    fill_the_chain(&device, &checkerboard);

    let anisotropy =
        crate::vulkan::rhi::kernels::vulkan_kernel_samplers::the_most_anisotropy_the_rig_serves(
            &device,
        );
    let trilinear_anisotropic = SamplerDescriptor {
        mipmap_mode: SamplerMipmapMode::Linear,
        address_modes: [SamplerAddressMode::Repeat; 3],
        anisotropy,
        ..SamplerDescriptor::LINEAR_CLAMP
    };
    let filtered = grazing_floor_drawn_through(&device, &checkerboard, trilinear_anisotropic);
    let halfway = (f64::from(BLACK[0]) + f64::from(WHITE[0])) / 2.0;
    for row in FAR_FLOOR_ROWS {
        let (mean, deviation) = red_mean_and_deviation_of_row(&filtered, FLOOR_SIDE, row);
        assert!(
            deviation < 3.0,
            "far floor row {row} through the chain must be an even grey, but its red channel \
             deviates by {deviation:.2}"
        );
        assert!(
            (mean - halfway).abs() < 8.0,
            "far floor row {row} through the chain must be halfway between the checks \
             ({halfway}), but its mean red is {mean:.2}"
        );
    }

    // The same floor with level 0 alone: its far rows alias into noise, so
    // the even grey above is the chain's doing.
    let level_zero_only = SamplerDescriptor {
        mipmap_mode: SamplerMipmapMode::BaseLevelOnly,
        ..trilinear_anisotropic
    };
    let aliased = grazing_floor_drawn_through(&device, &checkerboard, level_zero_only);
    let row_count = FAR_FLOOR_ROWS.clone().count() as f64;
    let mean_deviation_of = |pixels: &[u8]| {
        FAR_FLOOR_ROWS
            .map(|row| red_mean_and_deviation_of_row(pixels, FLOOR_SIDE, row).1)
            .sum::<f64>()
            / row_count
    };
    let aliased_deviation = mean_deviation_of(&aliased);
    let filtered_deviation = mean_deviation_of(&filtered);
    assert!(
        aliased_deviation > 6.0 && aliased_deviation > 4.0 * filtered_deviation.max(0.5),
        "the far rows read from level 0 alone must alias into noise, but their red channel \
         deviates by {aliased_deviation:.2} on average (through the chain: \
         {filtered_deviation:.2})"
    );

    // Mid-distance, stripes 16 texels wide running away from the camera: a
    // pixel's footprint there is about five times longer than it is wide.
    // Isotropic trilinear sizes the level to the long side, where the
    // stripes have averaged to grey; anisotropic filtering sizes it to the
    // short side and keeps them. Only the middle columns are measured,
    // where the footprint's long side runs along the stripes.
    let stripes =
        chained_texture_with_level_zero(&device, CHECKERBOARD_SIDE, sampled_usage(), stripe_texel);
    fill_the_chain(&device, &stripes);
    let isotropic = SamplerDescriptor {
        anisotropy: crate::core::rhi::SamplerAnisotropy::Off,
        ..trilinear_anisotropic
    };
    let mean_middle_deviation_of = |pixels: &[u8]| {
        MID_FLOOR_ROWS
            .map(|row| {
                red_mean_and_deviation_of_row_across(pixels, FLOOR_SIDE, row, MIDDLE_COLUMNS).1
            })
            .sum::<f64>()
            / MID_FLOOR_ROWS.clone().count() as f64
    };
    let anisotropic_contrast = mean_middle_deviation_of(&grazing_floor_drawn_through(
        &device,
        &stripes,
        trilinear_anisotropic,
    ));
    let isotropic_contrast =
        mean_middle_deviation_of(&grazing_floor_drawn_through(&device, &stripes, isotropic));
    assert!(
        anisotropic_contrast > 25.0 && anisotropic_contrast > 3.0 * isotropic_contrast.max(1.0),
        "mid-distance stripes must keep their contrast through the anisotropic sampler and \
         lose it through the isotropic one, but the red channel deviates by \
         {anisotropic_contrast:.2} anisotropic and {isotropic_contrast:.2} isotropic"
    );
}

/// Stripes 16 texels wide, black and white, running along the texture's
/// rows, so a floor tiled with it has stripes running away from the camera.
fn stripe_texel(x: u32, _y: u32) -> [u8; 4] {
    if (x / 16).is_multiple_of(2) {
        BLACK
    } else {
        WHITE
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn the_gpu_mip_fill_of_a_two_colour_texture_averages_the_colours_at_every_level() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    const SIDE: u32 = 64;
    const FIRST: [u8; 4] = [200, 40, 0, 255];
    const SECOND: [u8; 4] = [0, 120, 240, 255];
    let two_colour = chained_texture_with_level_zero(&device, SIDE, sampled_usage(), |x, y| {
        if (x + y) % 2 == 0 { FIRST } else { SECOND }
    });
    fill_the_chain(&device, &two_colour);

    let kernel = chosen_level_kernel(&device);
    let texel_centre = 0.5 / SIDE as f32;
    assert_close(
        sampled_at_level(
            &device,
            &kernel,
            &two_colour,
            0,
            [texel_centre, texel_centre],
        ),
        FIRST,
        1,
        "level 0 keeps the picture it was uploaded with",
    );
    let average = [100, 80, 120, 255];
    for level in 1..two_colour.mip_level_count() {
        assert_close(
            sampled_at_level(&device, &kernel, &two_colour, level, [0.5, 0.5]),
            average,
            2,
            &format!("level {level} averages the two colours"),
        );
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_pass_renders_into_a_chosen_level_and_the_other_levels_keep_their_contents() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    const SIDE: u32 = 64;
    let texture = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::RENDER_ATTACHMENT | sampled_usage())
                .with_full_mip_chain(),
        )
        .expect("a render target with a full chain"),
    );
    let level_count = texture.mip_level_count();
    assert_eq!(level_count, 7);
    let colour_of_level = |level: u32| -> [u8; 4] {
        [
            (level * 30) as u8,
            255 - (level * 30) as u8,
            (level * 17 + 5) as u8,
            255,
        ]
    };
    let as_unit = |colour: [u8; 4]| colour.map(|channel| f32::from(channel) / 255.0);
    let fill = full_screen_kernel(&device, "fill-a-level", FILL_FRAGMENT_SLANG, None, 16);
    let draw_into_level =
        |level: u32, colour: [u8; 4], start: OffscreenAttachmentStart<[f32; 4]>| {
            let (width, height) = texture.vulkan_inner().mip_level_extent(level);
            fill.set_push_constants_value(0, &as_unit(colour))
                .expect("the colour stages");
            fill.offscreen_render(
                0,
                &[OffscreenColorTarget {
                    texture: &texture,
                    mip_level: level,
                    array_layer: 0,
                    start,
                }],
                None,
                (width, height),
                full_screen_triangle(),
            )
        };

    // Every level gets its own colour. The first pass clears level 0 out of
    // a texture holding nothing yet; the rest draw over levels the earlier
    // passes left in the attachment layout.
    for level in 0..level_count {
        let start = if level == 0 {
            OffscreenAttachmentStart::ClearLevelTo {
                value: [0.0; 4],
                layout_now: VulkanLayout::UNDEFINED,
            }
        } else {
            OffscreenAttachmentStart::Keep {
                layout_now: VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            }
        };
        draw_into_level(level, colour_of_level(level), start)
            .unwrap_or_else(|refusal| panic!("level {level} draws: {refusal}"));
    }
    // Level 2 again, cleared first, in a new colour.
    let redrawn_level = 2;
    let redrawn_colour = [250, 10, 90, 255];
    draw_into_level(
        redrawn_level,
        redrawn_colour,
        OffscreenAttachmentStart::ClearLevelTo {
            value: [0.0; 4],
            layout_now: VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        },
    )
    .expect("level 2 redraws");

    // Every level leaves a pass in the attachment layout, so one barrier
    // moves the whole chain to be sampled.
    let mut recorder =
        RhiCommandRecorder::new(&device, "level-targets-to-sampled").expect("a recorder");
    recorder.begin().expect("the recording begins");
    recorder
        .record_image_barrier(
            &texture,
            VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_GRAPHICS,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::SHADER_READ,
        )
        .expect("the barrier records");
    recorder.submit_and_wait().expect("the barrier runs");

    let kernel = chosen_level_kernel(&device);
    for level in 0..level_count {
        let expected = if level == redrawn_level {
            redrawn_colour
        } else {
            colour_of_level(level)
        };
        assert_close(
            sampled_at_level(&device, &kernel, &texture, level, [0.5, 0.5]),
            expected,
            1,
            &format!("level {level}"),
        );
    }

    // A whole-image clear on a chained target would discard the levels the
    // pass does not draw, so it is refused by name.
    let refusal = draw_into_level(
        1,
        colour_of_level(1),
        OffscreenAttachmentStart::ClearTo([0.0; 4]),
    )
    .expect_err("ClearTo on a chained target is refused")
    .to_string();
    assert!(refusal.contains("ClearLevelTo"), "{refusal}");
    // A level the chain does not have is refused too.
    let refusal = fill
        .offscreen_render(
            0,
            &[OffscreenColorTarget {
                texture: &texture,
                mip_level: level_count,
                array_layer: 0,
                start: OffscreenAttachmentStart::Keep {
                    layout_now: VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
                },
            }],
            None,
            (1, 1),
            full_screen_triangle(),
        )
        .expect_err("a level past the chain is refused")
        .to_string();
    assert!(refusal.contains("mip level 7"), "{refusal}");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_mip_fill_of_a_texture_without_transfer_usage_is_refused() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let texture = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(32, 32, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST)
                .with_full_mip_chain(),
        )
        .expect("a chained texture that cannot be read by a transfer"),
    );
    let mut recorder = RhiCommandRecorder::new(&device, "refused-mip-fill").expect("a recorder");
    recorder.begin().expect("the recording begins");
    let refusal = recorder
        .record_mip_chain_from_its_first_level(
            &texture,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
            VulkanLayout::SHADER_READ_ONLY_OPTIMAL,
        )
        .expect_err("a fill needs both transfer directions")
        .to_string();
    recorder.abort_recording();
    assert!(refusal.contains("copy_src"), "{refusal}");
}
