// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws against a depth target: the nearer of two overlapping shapes wins
//! whichever is drawn first, and a depth target that disagrees with its
//! kernel is refused before anything is recorded.

use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::A_TEST_READBACK_WAITS_AT_MOST_NS;
use super::*;

/// Two full-screen triangles from one instanced draw: an even instance at
/// depth 0.25 in green, an odd one at depth 0.75 in red. `first_instance` 0
/// draws the near one first, so without a depth test the far red one, drawn
/// last, is what is left; 1 draws the far one first.
const NEAR_GREEN_FAR_RED_VERTEX_SLANG: &str = "\
struct Shaded {
    float4 position : SV_Position;
    float4 color : COLOR0;
};
Shaded main(uint vertex_index : SV_VulkanVertexID, uint instance_index : SV_VulkanInstanceID) {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    bool near = (instance_index & 1) == 0;
    Shaded shaded;
    shaded.position = float4(corner * 2.0 - 1.0, near ? 0.25 : 0.75, 1.0);
    shaded.color = near ? float4(0.0, 1.0, 0.0, 1.0) : float4(1.0, 0.0, 0.0, 1.0);
    return shaded;
}
";

const NEAR_GREEN_RGBA: [u8; 4] = [0, 255, 0, 255];
const FAR_RED_RGBA: [u8; 4] = [255, 0, 0, 255];

/// The two-shape kernel, depth-tested with `depth_test` and writing depth,
/// or with no depth attachment when there is none.
fn register_near_and_far_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request_id: &str,
    depth_test: Option<EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp>,
) -> String {
    let mut req = make_register_req(request_id, "", "");
    req.vertex_source = NEAR_GREEN_FAR_RED_VERTEX_SLANG.to_string();
    req.fragment_source = PASS_THE_COLOR_THROUGH_FRAGMENT_SLANG.to_string();
    if let Some(depth_test) = depth_test {
        depth_tested_with(&mut req.pipeline_state, depth_test);
    }
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

/// Both shapes in one 64×64 draw into `color_surface_id`, the far one
/// first when `far_first`.
fn near_and_far_draw_req(
    request_id: &str,
    kernel_id: &str,
    color_surface_id: &str,
    depth_surface_id: Option<&str>,
    far_first: bool,
) -> DrawRequest {
    let mut run = make_run_req(request_id, kernel_id, color_surface_id);
    run.extent_width = 64;
    run.extent_height = 64;
    run.draw.instance_count = 2;
    run.draw.first_instance = u32::from(far_first);
    run.depth_target_uuid = depth_surface_id.map(str::to_string);
    run
}

fn assert_every_pixel_is(pixels: &[u8], expected: [u8; 4], context: &str) {
    for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(*pixel, expected, "{context}: pixel {pixel_index}");
    }
}

/// The depth test orders the two shapes by depth rather than by draw order,
/// and the draw publishes the layout it left the depth target in. The same
/// draw without a depth attachment leaves the shape drawn last, which is
/// what makes the depth-tested result discriminate.
#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_depth_tested_draw_keeps_the_nearer_shape_whichever_is_drawn_first() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_depth_tested_draw_keeps_the_nearer_shape: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let depth_tested = register_near_and_far_kernel(&sandbox, &registry, "reg-depth", LESS);
    let untested = register_near_and_far_kernel(&sandbox, &registry, "reg-no-depth", None);
    let held = registered_color_and_depth_targets(&sandbox, "depth-color", "depth-depth", 64, 64);

    for far_first in [false, true] {
        let run = near_and_far_draw_req(
            "run-depth",
            &depth_tested,
            "depth-color",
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
                    streamlib_consumer_rhi::VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL.0,
                    "the draw must publish the layout it left the depth target in"
                );
            }
            other => panic!("the depth-tested draw (far first: {far_first}) failed: {other:?}"),
        }
        assert_every_pixel_is(
            &every_pixel_of(&sandbox, held.0.texture(), 64),
            NEAR_GREEN_RGBA,
            &format!("far first: {far_first}, the near shape must win"),
        );
    }

    let run = near_and_far_draw_req("run-no-depth", &untested, "depth-color", None, false);
    match draw(&sandbox, &registry, run) {
        EscalateResponse::Ok(_) => {}
        other => panic!("the untested draw failed: {other:?}"),
    }
    assert_every_pixel_is(
        &every_pixel_of(&sandbox, held.0.texture(), 64),
        FAR_RED_RGBA,
        "with no depth test the far shape, drawn last, must win",
    );
    drop(held);
}

#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_draw_without_the_depth_target_its_kernel_declares_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_without_the_depth_target: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-missing", LESS);
    let held =
        registered_color_and_depth_targets(&sandbox, "missing-color", "missing-depth", 64, 64);
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        near_and_far_draw_req("run-missing", &kernel_id, "missing-color", None, false),
    ));
    assert!(
        message.contains("every pass draws with a depth target"),
        "must say the kernel needs a depth target, got: {message}"
    );
    drop(held);
}

#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_draw_naming_a_depth_target_its_kernel_has_no_attachment_for_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!(
            "a_draw_naming_a_depth_target_its_kernel_has_no_attachment_for: no GPU — skipping"
        );
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-extra", None);
    let held = registered_color_and_depth_targets(&sandbox, "extra-color", "extra-depth", 64, 64);
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        near_and_far_draw_req(
            "run-extra",
            &kernel_id,
            "extra-color",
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
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_depth_target_smaller_than_the_pass_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_depth_target_smaller_than_the_pass: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-small", LESS);
    let held = registered_color_and_depth_targets(&sandbox, "small-color", "small-depth", 64, 32);
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        near_and_far_draw_req(
            "run-small",
            &kernel_id,
            "small-color",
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
/// stages, build a depth-tested kernel, acquire a color and a depth target,
/// and render through the host RHI with no escalate op in between. Drawn in
/// both orders at 64×64, then again at 96×96 against targets acquired at the
/// new size, which is what a resize is; at each size the two shapes are drawn
/// once more in two passes, the second keeping both targets.
#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_rust_node_keeps_the_nearer_shape_through_the_host_rhi_and_across_a_resize() {
    use crate::core::rhi::{
        AttachmentFormats, ColorBlendState, ColorWriteMask, DepthCompareOp, DepthStencilState,
        DrawCall, GraphicsDynamicState, GraphicsKernelDescriptor, GraphicsPipelineState,
        GraphicsPushConstants, GraphicsShaderStage, GraphicsStage, MultisampleState,
        PrimitiveTopology, RasterizationState, TextureSourceLayout, VertexInputState,
    };
    use crate::vulkan::rhi::{
        OffscreenAttachmentStart, OffscreenColorTarget, OffscreenDepthTarget, OffscreenDraw,
    };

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
                PASS_THE_COLOR_THROUGH_FRAGMENT_SLANG,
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

            let mut recorder = full.create_command_recorder("rust-node-depth-tested")?;
            let mut draw_and_wait = |color: OffscreenColorTarget<'_>,
                                     depth: OffscreenDepthTarget<'_>,
                                     extent: (u32, u32),
                                     draw: OffscreenDraw| {
                recorder.begin()?;
                recorder.record_an_offscreen_draw(
                    &kernel.begin_draw(),
                    &[color],
                    Some(depth),
                    extent,
                    draw,
                )?;
                recorder.submit_and_wait()
            };

            for side in [64u32, 96] {
                let color = full.host_inner().acquire_texture(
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
                    draw_and_wait(
                        OffscreenColorTarget {
                            texture: color.texture(),
                            mip_level: 0,
                            array_layer: 0,
                            start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 0.0]),
                        },
                        OffscreenDepthTarget {
                            texture: depth.texture(),
                            start: OffscreenAttachmentStart::ClearTo(1.0),
                        },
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
                        readback.submit(color.texture(), TextureSourceLayout::ColorAttachment)?;
                    let pixels = readback.wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?.to_vec();
                    assert_every_pixel_is(
                        &pixels,
                        NEAR_GREEN_RGBA,
                        &format!("{side}x{side}, far first: {far_first}, the near shape must win"),
                    );
                }

                // The near shape alone, then the far shape alone in a pass
                // that keeps both targets: the near shape shows only if the
                // second pass kept its color and was tested against its depth.
                let one_shape = |far: bool| {
                    OffscreenDraw::Draw(DrawCall {
                        vertex_count: 3,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: u32::from(far),
                        viewport: None,
                        scissor: None,
                    })
                };
                draw_and_wait(
                    OffscreenColorTarget {
                        texture: color.texture(),
                        mip_level: 0,
                        array_layer: 0,
                        start: OffscreenAttachmentStart::ClearTo([0.0, 0.0, 0.0, 0.0]),
                    },
                    OffscreenDepthTarget {
                        texture: depth.texture(),
                        start: OffscreenAttachmentStart::ClearTo(1.0),
                    },
                    (side, side),
                    one_shape(false),
                )?;
                draw_and_wait(
                    OffscreenColorTarget {
                        texture: color.texture(),
                        mip_level: 0,
                        array_layer: 0,
                        start: OffscreenAttachmentStart::Keep {
                            layout_now: streamlib_consumer_rhi::VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
                        },
                    },
                    OffscreenDepthTarget {
                        texture: depth.texture(),
                        start: OffscreenAttachmentStart::Keep {
                            layout_now:
                                streamlib_consumer_rhi::VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
                        },
                    },
                    (side, side),
                    one_shape(true),
                )?;
                let ticket =
                    readback.submit(color.texture(), TextureSourceLayout::ColorAttachment)?;
                let pixels = readback.wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?.to_vec();
                assert_every_pixel_is(
                    &pixels,
                    NEAR_GREEN_RGBA,
                    &format!("{side}x{side}, kept targets: the earlier pass's near shape must win"),
                );
            }
            Ok(())
        })
        .expect("the Rust node's depth-tested draws");
}

/// What a Python node does: the depth target comes from the `acquire_texture`
/// op, with the surface-share service wired in as it is in a running project.
/// It never crosses, so it is not exported or registered for checkout, yet a
/// draw resolves it by the id the op answered; releasing that id hands its
/// pool slot back.
#[cfg(unix)]
#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_depth_target_from_the_acquire_op_draws_and_is_released_with_its_handle() {
    use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
        EscalateRequestAcquireTexture, EscalateRequestReleaseHandle,
    };
    use crate::core::test_support::LiveSurfaceShareServiceForATest;

    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_depth_target_from_the_acquire_op: no GPU — skipping");
        return;
    };
    let live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let texture_pool = gpu.texture_pool().clone();
    let sandbox = GpuContextLimitedAccess::new(gpu);
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(&sandbox, &registry, "reg-op-depth", LESS);
    let color = sandbox
        .escalate(|full| {
            let color = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture("op-depth-color", color.texture().clone());
            Ok(color)
        })
        .expect("a color target");

    let depth_in_use_before = texture_pool.stats().textures_in_use;
    let depth_surface_id = match handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "req-op-depth".to_string(),
            width: 64,
            height: 64,
            format: "depth32_float".to_string(),
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: vec!["depth_attachment".to_string()],
        }),
    )
    .expect("must produce a response")
    {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("acquiring a depth texture over the op failed: {other:?}"),
    };
    assert_eq!(
        texture_pool.stats().textures_in_use,
        depth_in_use_before + 1
    );

    for far_first in [false, true] {
        let run = near_and_far_draw_req(
            "run-op-depth",
            &kernel_id,
            "op-depth-color",
            Some(&depth_surface_id),
            far_first,
        );
        match draw(&sandbox, &registry, run) {
            EscalateResponse::Ok(_) => {}
            other => panic!("the draw against the op's depth target failed: {other:?}"),
        }
        assert_every_pixel_is(
            &every_pixel_of(&sandbox, color.texture(), 64),
            NEAR_GREEN_RGBA,
            &format!("far first: {far_first}, the near shape must win"),
        );
    }

    match handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            request_id: "req-op-depth-release".to_string(),
            handle_id: depth_surface_id,
        }),
    )
    .expect("must produce a response")
    {
        EscalateResponse::Ok(_) => {}
        other => panic!("releasing the depth texture failed: {other:?}"),
    }
    assert_eq!(
        texture_pool.stats().textures_in_use,
        depth_in_use_before,
        "releasing the depth texture's handle hands its pool slot back"
    );
    drop(color);
    live_service.stop();
}

/// A `greater` test keeps the greater depth, which only works because the
/// pass clears to 0.0 for it: cleared to 1.0, no fragment inside the range
/// would pass, and the frame would stay transparent black.
#[test]
#[allow(
    clippy::disallowed_macros,
    reason = "the test prints its skip reason for whoever reads the run"
)]
fn a_greater_depth_test_keeps_the_greater_depth_whichever_is_drawn_first() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_greater_depth_test: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_near_and_far_kernel(
        &sandbox,
        &registry,
        "reg-greater",
        Some(EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Greater),
    );
    let held =
        registered_color_and_depth_targets(&sandbox, "greater-color", "greater-depth", 64, 64);
    for far_first in [false, true] {
        let run = near_and_far_draw_req(
            "run-greater",
            &kernel_id,
            "greater-color",
            Some("greater-depth"),
            far_first,
        );
        match draw(&sandbox, &registry, run) {
            EscalateResponse::Ok(_) => {}
            other => panic!("the greater-tested draw failed: {other:?}"),
        }
        assert_every_pixel_is(
            &every_pixel_of(&sandbox, held.0.texture(), 64),
            FAR_RED_RGBA,
            &format!("far first: {far_first}, the greater depth must win"),
        );
    }
    drop(held);
}
