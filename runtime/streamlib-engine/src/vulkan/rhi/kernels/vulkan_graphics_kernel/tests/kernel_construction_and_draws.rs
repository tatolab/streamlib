// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn new_rejects_zero_descriptor_sets_in_flight() {
    // descriptor_sets_in_flight = 0 must fail before any Vulkan call.
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let pipeline_state = default_pipeline_state();
    let mut descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    descriptor.descriptor_sets_in_flight = 0;
    let err =
        VulkanGraphicsKernel::new(&device, &descriptor).expect_err("expected validation failure");
    let msg = format!("{err}");
    assert!(
        msg.contains("descriptor_sets_in_flight"),
        "expected zero-ring-depth error, got: {msg}"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn new_rejects_descriptor_without_vertex_stage() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [GraphicsStage::fragment(frag_spv())]; // no vertex
    let pipeline_state = default_pipeline_state();
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let err =
        VulkanGraphicsKernel::new(&device, &descriptor).expect_err("expected validation failure");
    let msg = format!("{err}");
    assert!(
        msg.contains("Vertex stage"),
        "expected error about missing Vertex stage, got: {msg}"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn new_rejects_descriptor_without_fragment_stage() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings: [GraphicsBindingSpec; 0] = [];
    let stages = [GraphicsStage::vertex(vert_spv())]; // no fragment
    let pipeline_state = default_pipeline_state();
    let mut descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    descriptor.push_constants = GraphicsPushConstants::NONE;
    let err =
        VulkanGraphicsKernel::new(&device, &descriptor).expect_err("expected validation failure");
    let msg = format!("{err}");
    assert!(
        msg.contains("Fragment stage"),
        "expected error about missing Fragment stage, got: {msg}"
    );
}

// ---- Pipeline construction (GPU device required) ----------------------

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn constructs_offscreen_blit_kernel() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let pipeline_state = default_pipeline_state();
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let kernel = VulkanGraphicsKernel::new(&device, &descriptor).expect("kernel must construct");
    assert_eq!(kernel.bindings().len(), 1);
    assert_eq!(kernel.push_constant_size(), 16);
    assert_eq!(kernel.descriptor_sets_in_flight(), 2);
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_sampled_texture_with_an_anisotropic_repeating_sampler_constructs() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let anisotropy =
        crate::vulkan::rhi::kernels::vulkan_kernel_samplers::the_most_anisotropy_the_rig_serves(
            &device,
        );
    let bindings = [
        GraphicsBindingSpec::sampled_texture(0, GraphicsShaderStageFlags::FRAGMENT).with_sampler(
            crate::core::rhi::SamplerDescriptor {
                address_modes: [crate::core::rhi::SamplerAddressMode::Repeat; 3],
                mipmap_mode: crate::core::rhi::SamplerMipmapMode::Linear,
                anisotropy,
                ..crate::core::rhi::SamplerDescriptor::LINEAR_CLAMP
            },
        ),
    ];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let pipeline_state = default_pipeline_state();
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let kernel =
        VulkanGraphicsKernel::new(&device, &descriptor).expect("the kernel must construct");
    let texture_descriptor =
        crate::core::rhi::TextureDescriptor::new(16, 16, TextureFormat::Bgra8Unorm)
            .with_usage(crate::core::rhi::TextureUsages::TEXTURE_BINDING);
    let texture =
        crate::vulkan::rhi::HostVulkanTexture::new_device_local(&device, &texture_descriptor)
            .expect("test texture allocation");
    kernel
        .begin_draw()
        .set_sampled_texture(0, &crate::core::rhi::Texture::from_vulkan(texture))
        .expect("the binding's sampler is created and bound");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn constructs_kernel_with_depth_stencil_enabled() {
    // Pipeline creation succeeds when both `depth_stencil = Enabled` and
    // `attachment_formats.depth = Some(...)` are set. That the depth test
    // then orders fragments is locked end to end through the escalate draw:
    // `a_depth_tested_draw_keeps_the_nearer_shape_whichever_is_drawn_first`.
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let mut pipeline_state = default_pipeline_state();
    pipeline_state.depth_stencil = DepthStencilState::Enabled {
        depth_test: DepthCompareOp::LessOrEqual,
        depth_write: true,
    };
    pipeline_state.attachment_formats = AttachmentFormats {
        color: vec![TextureFormat::Bgra8Unorm],
        depth: Some(TextureFormat::Depth32Float),
    };
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let kernel = VulkanGraphicsKernel::new(&device, &descriptor)
        .expect("depth-stencil kernel must construct");
    assert_eq!(kernel.bindings().len(), 1);
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn constructs_kernel_with_alpha_blending() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let mut pipeline_state = default_pipeline_state();
    pipeline_state.color_blend =
        ColorBlendState::Enabled(crate::core::rhi::ColorBlendAttachment::ALPHA_OVER);
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let _ = VulkanGraphicsKernel::new(&device, &descriptor)
        .expect("alpha-blending kernel must construct");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn constructs_kernel_with_vertex_input_buffers() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let _ = vertex_input_kernel(&device, "vertex-input");
}

/// A kernel whose pipeline declares one vertex input buffer at binding 0.
fn vertex_input_kernel(
    device: &Arc<HostVulkanDevice>,
    label: &'static str,
) -> VulkanGraphicsKernel {
    // A pipeline that *declares* vertex input buffers — the offscreen_blit
    // shader doesn't read them, but Vulkan permits unused vertex input
    // declarations. We're locking the pipeline-creation path here, not
    // shader-vs-input correctness.
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let mut pipeline_state = default_pipeline_state();
    pipeline_state.vertex_input = VertexInputState::Buffers {
        bindings: vec![VertexInputBinding {
            binding: 0,
            stride: 32,
            input_rate: VertexInputRate::Vertex,
        }],
        attributes: vec![
            VertexInputAttribute {
                location: 1, // location 0 is the vertex shader's gl_VertexIndex-derived UV
                binding: 0,
                format: VertexAttributeFormat::Rgb32Float,
                offset: 0,
            },
            VertexInputAttribute {
                location: 2,
                binding: 0,
                format: VertexAttributeFormat::Rg32Float,
                offset: 12,
            },
        ],
    };
    let mut descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    descriptor.label = label;
    VulkanGraphicsKernel::new(device, &descriptor).expect("vertex-input kernel must construct")
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_buffer_made_for_storage_and_vertex_use_binds_at_a_vertex_binding() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let kernel = vertex_input_kernel(&device, "storage-and-vertex");
    let storage_and_vertex = crate::core::rhi::Buffer::new_host_visible(
        &device,
        64,
        crate::core::rhi::BufferUsages::STORAGE | crate::core::rhi::BufferUsages::VERTEX,
    )
    .expect("a storage-and-vertex buffer allocates");

    kernel
        .begin_draw()
        .set_vertex_buffer(0, &storage_and_vertex, 0)
        .expect("a buffer made for vertices binds as a vertex buffer");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_buffer_made_without_vertex_usage_is_refused_at_a_vertex_binding_by_name() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let kernel = vertex_input_kernel(&device, "vertex-refusal");
    let storage_only = crate::core::rhi::Buffer::new_host_visible(
        &device,
        64,
        crate::core::rhi::BufferUsages::STORAGE,
    )
    .expect("a storage buffer allocates");

    let message = kernel
        .begin_draw()
        .set_vertex_buffer(0, &storage_only, 0)
        .expect_err("a storage-only buffer must not bind as a vertex buffer")
        .to_string();

    assert!(
        message.contains("Graphics kernel 'vertex-refusal' binding 0")
            && message.contains("bound as vertex")
            && message.contains("storage only"),
        "the refusal names the binding site, the role and the buffer's usages, got: {message}"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_descriptor_ring_slot_past_the_ring_is_refused() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let pipeline_state = default_pipeline_state();
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let kernel = VulkanGraphicsKernel::new(&device, &descriptor).expect("kernel construction");

    // Ring depth is 2; slot 2 must fail.
    let err = kernel
        .begin_draw()
        .staged_through_slot(2)
        .err()
        .expect("expected out-of-range error");
    let msg = format!("{err}");
    assert!(
        msg.contains("descriptor-ring slot 2 out of range"),
        "expected out-of-range error, got: {msg}"
    );
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn dispatch_without_setting_bindings_fails_loud() {
    let device = match try_vulkan_device() {
        Some(d) => d,
        None => return,
    };
    let bindings = [GraphicsBindingSpec::sampled_texture(
        0,
        GraphicsShaderStageFlags::FRAGMENT,
    )];
    let stages = [
        GraphicsStage::vertex(vert_spv()),
        GraphicsStage::fragment(frag_spv()),
    ];
    let pipeline_state = default_pipeline_state();
    let descriptor = offscreen_blit_descriptor(&stages, &bindings, &pipeline_state);
    let kernel = VulkanGraphicsKernel::new(&device, &descriptor).expect("kernel construction");
    let color_target_descriptor =
        crate::core::rhi::TextureDescriptor::new(16, 16, TextureFormat::Bgra8Unorm)
            .with_usage(crate::core::rhi::TextureUsages::RENDER_ATTACHMENT);
    let color_target = crate::core::rhi::Texture::from_vulkan(
        crate::vulkan::rhi::HostVulkanTexture::new_device_local(&device, &color_target_descriptor)
            .expect("color target allocation"),
    );
    // Nothing staged before the draw — it must fail with a clear error,
    // not corrupt GPU state.
    let draw = crate::core::rhi::DrawCall {
        vertex_count: 3,
        instance_count: 1,
        first_vertex: 0,
        first_instance: 0,
        viewport: Some(Viewport::full(16, 16)),
        scissor: Some(ScissorRect::full(16, 16)),
    };
    let draw_with_nothing_staged = || {
        draw_and_wait(
            &device,
            &kernel.begin_draw(),
            OffscreenColorTarget {
                texture: &color_target,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 0.0]),
            },
            (16, 16),
            OffscreenDraw::Draw(draw),
        )
    };
    let err = draw_with_nothing_staged().expect_err("expected missing-binding error");
    let msg = format!("{err}");
    assert!(
        msg.contains("not set before draw"),
        "expected missing-binding error, got: {msg}"
    );
    // A refused draw leaves the kernel free for the next one, refused alike.
    let err = draw_with_nothing_staged().expect_err("expected missing-binding error again");
    assert!(
        format!("{err}").contains("not set before draw"),
        "expected missing-binding error, got: {err}"
    );
}

/// A draw recorded on its own takes its kernel's one slot for the recording,
/// so a second of the same kernel is refused and the first still draws; the
/// next recording draws the kernel again.
///
/// Fail-without-fix: record both, and the target shows the second.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_kernel_recorded_already_is_refused_a_second_draw_of_its_own() {
    use super::mip_chains_and_level_targets::{
        FILL_FRAGMENT_SLANG, full_screen_kernel, full_screen_triangle, read_back,
    };
    use crate::core::rhi::{Texture, TextureDescriptor, TextureSourceLayout, TextureUsages};
    use crate::vulkan::rhi::{HostVulkanTexture, RhiCommandRecorder};

    const SIDE: u32 = 8;
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let fill = full_screen_kernel(&device, "drawn-twice", FILL_FRAGMENT_SLANG, None, 16);
    let target = Texture::from_vulkan(
        HostVulkanTexture::new_device_local(
            &device,
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
        )
        .expect("a color target"),
    );
    let mut recorder = RhiCommandRecorder::new(&device, "drawn-twice").expect("a recorder");
    let draw_in = |recorder: &mut RhiCommandRecorder, color: [f32; 4]| {
        let mut draw = fill.begin_draw();
        draw.set_push_constants_value(&color)
            .expect("the color stages");
        recorder.record_an_offscreen_draw(
            &draw,
            &[OffscreenColorTarget {
                texture: &target,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0; 4]),
            }],
            None,
            (SIDE, SIDE),
            full_screen_triangle(),
        )
    };
    let assert_drawn_in = |color: [u8; 4]| {
        let pixels = read_back(&device, &target, SIDE, TextureSourceLayout::ColorAttachment);
        for pixel in pixels.as_chunks::<4>().0 {
            assert_eq!(*pixel, color);
        }
    };

    recorder.begin().expect("the recording begins");
    draw_in(&mut recorder, [0.0, 1.0, 0.0, 1.0]).expect("the first draw records");
    let refusal = draw_in(&mut recorder, [1.0, 0.0, 0.0, 1.0])
        .expect_err("a second draw of the kernel")
        .to_string();
    assert!(refusal.contains("was recorded already"), "{refusal}");
    recorder.submit_and_wait().expect("the first draw runs");
    assert_drawn_in([0, 255, 0, 255]);

    recorder.begin().expect("the next recording begins");
    draw_in(&mut recorder, [1.0, 0.0, 0.0, 1.0]).expect("the kernel draws again");
    recorder.submit_and_wait().expect("the draw runs");
    assert_drawn_in([255, 0, 0, 255]);
}

/// A pass refused for its target leaves what the draw staged in place: the
/// pass naming a target the pipeline takes draws with the push constants
/// staged before the refusal, without staging them again.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_refused_target_leaves_the_draw_staged_for_a_corrected_target() {
    use super::mip_chains_and_level_targets::{
        FILL_FRAGMENT_SLANG, full_screen_kernel, full_screen_triangle, read_back,
    };
    use crate::core::rhi::{Texture, TextureDescriptor, TextureSourceLayout, TextureUsages};
    use crate::vulkan::rhi::HostVulkanTexture;

    const SIDE: u32 = 8;
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let fill = full_screen_kernel(
        &device,
        "staged-across-a-refusal",
        FILL_FRAGMENT_SLANG,
        None,
        16,
    );
    let target_of = |format: TextureFormat| {
        Texture::from_vulkan(
            HostVulkanTexture::new_device_local(
                &device,
                &TextureDescriptor::new(SIDE, SIDE, format)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )
            .expect("a color target"),
        )
    };
    let wrong_format = target_of(TextureFormat::Bgra8Unorm);
    let target = target_of(TextureFormat::Rgba8Unorm);
    let mut draw = fill.begin_draw();
    draw.set_push_constants_value(&[0.0f32, 1.0, 0.0, 1.0])
        .expect("the color stages");
    let drawn_into = |texture: &Texture| {
        draw_and_wait(
            &device,
            &draw,
            OffscreenColorTarget {
                texture,
                mip_level: 0,
                array_layer: 0,
                start: OffscreenAttachmentStart::ClearTo([0.0; 4]),
            },
            (SIDE, SIDE),
            full_screen_triangle(),
        )
    };

    let refusal = drawn_into(&wrong_format).expect_err("a bgra8 target on an rgba8 pipeline");
    assert!(
        refusal
            .to_string()
            .contains("color target 0 is bgra8_unorm"),
        "{refusal}"
    );
    drawn_into(&target).expect("the corrected target draws with what was staged");
    let pixels = read_back(&device, &target, SIDE, TextureSourceLayout::ColorAttachment);
    for pixel in pixels.as_chunks::<4>().0 {
        assert_eq!(*pixel, [0, 255, 0, 255], "every pixel is the staged green");
    }
}
