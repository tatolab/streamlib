// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws against a depth target: the nearer of two overlapping shapes wins
//! whichever is drawn first, and a depth target that disagrees with its
//! kernel is refused before anything is recorded.

use super::*;

/// Two full-screen triangles from one instanced draw: an even instance at
/// depth 0.25 in green, an odd one at depth 0.75 in red. `first_instance` 0
/// draws the near one first, so without a depth test the far red one, drawn
/// last, is what is left; 1 draws the far one first.
const NEAR_GREEN_FAR_RED_VERTEX_SLANG: &str = "\
struct Shaded {
    float4 position : SV_Position;
    float4 colour : COLOR0;
};
Shaded main(uint vertex_index : SV_VulkanVertexID, uint instance_index : SV_VulkanInstanceID) {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    bool near = (instance_index & 1) == 0;
    Shaded shaded;
    shaded.position = float4(corner * 2.0 - 1.0, near ? 0.25 : 0.75, 1.0);
    shaded.colour = near ? float4(0.0, 1.0, 0.0, 1.0) : float4(1.0, 0.0, 0.0, 1.0);
    return shaded;
}
";

const PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG: &str = "\
float4 main(float4 position : SV_Position, float4 colour : COLOR0) : SV_Target {
    return colour;
}
";

const NEAR_GREEN_RGBA: [u8; 4] = [0, 255, 0, 255];
const FAR_RED_RGBA: [u8; 4] = [255, 0, 0, 255];

/// The two-shape kernel, depth-tested with `less` and writing depth when
/// `depth_tested`, and with no depth attachment otherwise.
fn register_near_and_far_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request_id: &str,
    depth_tested: bool,
) -> String {
    let mut req = make_register_req(request_id, "", "");
    req.vertex_source = NEAR_GREEN_FAR_RED_VERTEX_SLANG.to_string();
    req.fragment_source = PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG.to_string();
    if depth_tested {
        req.pipeline_state.depth_stencil_enabled = true;
        req.pipeline_state.attachment_depth_format = Some("depth32_float".to_string());
        req.pipeline_state.depth_compare_op =
            EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Less;
        req.pipeline_state.depth_write = true;
    }
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

/// A 64×64 colour target and a `depth_side`² depth target registered under
/// the given ids, returned held so neither slot is recycled under its
/// registration.
fn registered_colour_and_depth_targets(
    sandbox: &GpuContextLimitedAccess,
    colour_surface_id: &str,
    depth_surface_id: &str,
    depth_side: u32,
) -> (
    crate::core::context::PooledTextureHandle,
    crate::core::context::PooledTextureHandle,
) {
    sandbox
        .escalate(|full| {
            let colour = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            let depth = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(depth_side, depth_side, TextureFormat::Depth32Float)
                    .with_usage(TextureUsages::DEPTH_ATTACHMENT),
            )?;
            full.register_texture(colour_surface_id, colour.texture().clone());
            full.register_texture(depth_surface_id, depth.texture().clone());
            Ok((colour, depth))
        })
        .expect("a colour target and a depth target")
}

/// Both shapes in one 64×64 draw into `colour_surface_id`, the far one
/// first when `far_first`.
fn near_and_far_draw_req(
    request_id: &str,
    kernel_id: &str,
    colour_surface_id: &str,
    depth_surface_id: Option<&str>,
    far_first: bool,
) -> EscalateRequestRunGraphicsDraw {
    let mut run = make_run_req(request_id, kernel_id, colour_surface_id);
    run.extent_width = 64;
    run.extent_height = 64;
    run.draw.instance_count = 2;
    run.draw.first_instance = u32::from(far_first);
    run.depth_target_uuid = depth_surface_id.map(str::to_string);
    run
}

fn draw(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    run: EscalateRequestRunGraphicsDraw,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RunGraphicsDraw(run),
    )
    .expect("must produce a response")
}

fn every_pixel_of(
    sandbox: &GpuContextLimitedAccess,
    colour: &crate::core::rhi::Texture,
) -> Vec<u8> {
    sandbox
        .escalate(|full| {
            let readback =
                full.create_texture_readback("depth-readback", 64, 64, TextureFormat::Rgba8Unorm)?;
            let ticket = readback.submit(
                colour,
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback.wait_and_read(ticket, 2_000_000_000)?.to_vec())
        })
        .expect("the colour target reads back")
}

/// The depth test orders the two shapes by depth rather than by draw order,
/// and the draw publishes the layout it left the depth target in. The same
/// draw without a depth attachment leaves the shape drawn last, which is
/// what makes the depth-tested result discriminate.
#[test]
fn a_depth_tested_draw_keeps_the_nearer_shape_whichever_is_drawn_first() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_depth_tested_draw_keeps_the_nearer_shape: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let depth_tested = register_near_and_far_kernel(&sandbox, &registry, "reg-depth", true);
    let untested = register_near_and_far_kernel(&sandbox, &registry, "reg-no-depth", false);
    let held = registered_colour_and_depth_targets(&sandbox, "depth-colour", "depth-depth", 64);

    for far_first in [false, true] {
        let run = near_and_far_draw_req(
            "run-depth",
            &depth_tested,
            "depth-colour",
            Some("depth-depth"),
            far_first,
        );
        match draw(&sandbox, &registry, run) {
            EscalateResponse::Ok(ok) => {
                let layouts = ok.texture_layouts_after_the_run.expect("published layouts");
                let depth_layout = layouts
                    .iter()
                    .find(|layout| layout.surface_id == "depth-depth")
                    .expect("the depth target's layout is published");
                assert_eq!(
                    depth_layout.image_layout,
                    streamlib_consumer_rhi::VulkanLayout::DEPTH_ATTACHMENT_OPTIMAL.0,
                    "the draw must publish the layout it left the depth target in"
                );
            }
            other => panic!("the depth-tested draw (far first: {far_first}) failed: {other:?}"),
        }
        for (pixel_index, pixel) in every_pixel_of(&sandbox, held.0.texture())
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            assert_eq!(
                *pixel, NEAR_GREEN_RGBA,
                "pixel {pixel_index} (far first: {far_first}) must be the near shape"
            );
        }
    }

    let run = near_and_far_draw_req("run-no-depth", &untested, "depth-colour", None, false);
    match draw(&sandbox, &registry, run) {
        EscalateResponse::Ok(_) => {}
        other => panic!("the untested draw failed: {other:?}"),
    }
    for (pixel_index, pixel) in every_pixel_of(&sandbox, held.0.texture())
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
    {
        assert_eq!(
            *pixel, FAR_RED_RGBA,
            "pixel {pixel_index}: with no depth test the far shape, drawn last, must win"
        );
    }
    drop(held);
}

#[test]
fn a_draw_without_the_depth_target_its_kernel_declares_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_without_the_depth_target: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-missing", true);
    let held = registered_colour_and_depth_targets(&sandbox, "missing-colour", "missing-depth", 64);
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        near_and_far_draw_req("run-missing", &kernel_id, "missing-colour", None, false),
    ));
    assert!(
        message.contains("every pass draws with a depth target"),
        "must say the kernel needs a depth target, got: {message}"
    );
    drop(held);
}

#[test]
fn a_draw_naming_a_depth_target_its_kernel_has_no_attachment_for_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!(
            "a_draw_naming_a_depth_target_its_kernel_has_no_attachment_for: no GPU — skipping"
        );
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-extra", false);
    let held = registered_colour_and_depth_targets(&sandbox, "extra-colour", "extra-depth", 64);
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        near_and_far_draw_req(
            "run-extra",
            &kernel_id,
            "extra-colour",
            Some("extra-depth"),
            false,
        ),
    ));
    assert!(
        message.contains("declares no depth attachment"),
        "must say the kernel has no depth attachment, got: {message}"
    );
    drop(held);
}

/// A pass resized past its depth target would test fragments outside the
/// image; the draw is refused rather than recorded.
#[test]
fn a_depth_target_smaller_than_the_pass_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_depth_target_smaller_than_the_pass: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-small", true);
    let held = registered_colour_and_depth_targets(&sandbox, "small-colour", "small-depth", 32);
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        near_and_far_draw_req(
            "run-small",
            &kernel_id,
            "small-colour",
            Some("small-depth"),
            false,
        ),
    ));
    assert!(
        message.contains("smaller than the pass's 64x64 extent"),
        "must name the size mismatch, got: {message}"
    );
    drop(held);
}

/// What a Rust node does with the capability it is handed: compile the two
/// stages, build a depth-tested kernel, acquire a colour and a depth target,
/// and render through the host RHI with no escalate op in between. Drawn in
/// both orders at 64×64, then again at 96×96 against targets acquired at the
/// new size, which is what a resize is.
#[test]
fn a_rust_node_keeps_the_nearer_shape_through_the_host_rhi_and_across_a_resize() {
    use crate::core::rhi::{
        AttachmentFormats, ColorBlendState, ColorWriteMask, DepthCompareOp, DepthStencilState,
        DrawCall, GraphicsDynamicState, GraphicsKernelDescriptor, GraphicsPipelineState,
        GraphicsPushConstants, GraphicsShaderStage, GraphicsStage, MultisampleState,
        PrimitiveTopology, RasterizationState, TextureSourceLayout, VertexInputState,
    };
    use crate::vulkan::rhi::{OffscreenColorTarget, OffscreenDepthTarget, OffscreenDraw};

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_rust_node_keeps_the_nearer_shape: no GPU — skipping");
        return;
    };
    sandbox
        .escalate(|full| {
            let vertex = full.host_inner().compile_slang_shader_source_to_spirv(
                NEAR_GREEN_FAR_RED_VERTEX_SLANG,
                ShaderCompilationTargetStage::Vertex,
                "main",
                "near-and-far-vertex",
            )?;
            let fragment = full.host_inner().compile_slang_shader_source_to_spirv(
                PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG,
                ShaderCompilationTargetStage::Fragment,
                "main",
                "near-and-far-fragment",
            )?;
            let stages = [
                GraphicsStage {
                    stage: GraphicsShaderStage::Vertex,
                    spv: &vertex,
                    entry_point: "main",
                },
                GraphicsStage {
                    stage: GraphicsShaderStage::Fragment,
                    spv: &fragment,
                    entry_point: "main",
                },
            ];
            let kernel = full.create_graphics_kernel(&GraphicsKernelDescriptor {
                label: "rust-node-depth-tested",
                stages: &stages,
                bindings: &[],
                push_constants: GraphicsPushConstants::NONE,
                pipeline_state: GraphicsPipelineState {
                    topology: PrimitiveTopology::TriangleList,
                    vertex_input: VertexInputState::None,
                    rasterization: RasterizationState::default(),
                    multisample: MultisampleState::default(),
                    depth_stencil: DepthStencilState::Enabled {
                        depth_test: DepthCompareOp::Less,
                        depth_write: true,
                    },
                    color_blend: ColorBlendState::Disabled {
                        color_write_mask: ColorWriteMask::RGBA,
                    },
                    attachment_formats: AttachmentFormats {
                        color: vec![TextureFormat::Rgba8Unorm],
                        depth: Some(TextureFormat::Depth32Float),
                    },
                    dynamic_state: GraphicsDynamicState::ViewportScissor,
                },
                descriptor_sets_in_flight: 1,
            })?;

            for side in [64u32, 96] {
                let colour = full.host_inner().acquire_texture(
                    &TexturePoolDescriptor::new(side, side, TextureFormat::Rgba8Unorm)
                        .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
                )?;
                let depth = full.host_inner().acquire_texture(
                    &TexturePoolDescriptor::new(side, side, TextureFormat::Depth32Float)
                        .with_usage(TextureUsages::DEPTH_ATTACHMENT),
                )?;
                let readback = full.create_texture_readback(
                    "rust-node-depth-readback",
                    side,
                    side,
                    TextureFormat::Rgba8Unorm,
                )?;
                for far_first in [false, true] {
                    kernel.offscreen_render(
                        0,
                        &[OffscreenColorTarget {
                            texture: colour.texture(),
                            clear_color: Some([0.0, 0.0, 0.0, 0.0]),
                        }],
                        Some(OffscreenDepthTarget {
                            texture: depth.texture(),
                            clear_depth: 1.0,
                        }),
                        (side, side),
                        OffscreenDraw::Draw(DrawCall {
                            vertex_count: 3,
                            instance_count: 2,
                            first_vertex: 0,
                            first_instance: u32::from(far_first),
                            viewport: None,
                            scissor: None,
                        }),
                    )?;
                    let ticket =
                        readback.submit(colour.texture(), TextureSourceLayout::ColorAttachment)?;
                    let pixels = readback.wait_and_read(ticket, 2_000_000_000)?.to_vec();
                    for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                        assert_eq!(
                            *pixel, NEAR_GREEN_RGBA,
                            "{side}x{side}, far first: {far_first}: pixel {pixel_index} must be \
                             the near shape"
                        );
                    }
                }
            }
            Ok(())
        })
        .expect("the Rust node's depth-tested draws");
}
