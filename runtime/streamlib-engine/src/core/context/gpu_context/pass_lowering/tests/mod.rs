// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pass lists lowered on a device: what lowering refuses by name, and how a
//! target starts.

mod lowering_refusal_and_target_start_tests;
mod repeated_sampled_reads_tests;
mod what_a_copy_or_a_clear_reaches_tests;

use std::sync::Arc;

use super::super::pass_declaration::{
    AccessUsage, ClearValue, ComputePass, DeclaredKernel, KernelBindingInterface,
    KernelBindingKind, KernelInterface, LoadOp, NamedResource, PassDeclaration, PassKind,
    PassStages, RasterDraw, RasterPass, ResourceAccess, ResourceIndex, StorageAccess,
    SubresourceRange,
};
use super::raster_pass::{color_clear_value, lowered_target};
use super::{
    BoundKernel, BoundResource, LoweredPass, LoweredPassNamed, LoweredTarget,
    PassListBoundForOneSubmission, the_accesses_of,
};
use crate::core::Result;
use crate::core::context::TextureAccessLeft;
use crate::core::context::{
    GpuContext, PooledTextureHandle, TexturePoolDescriptor, TextureRegistration,
};
use crate::core::rhi::{
    AttachmentFormats, ColorBlendState, ColorWriteMask, DepthStencilState, DrawCall,
    GraphicsDynamicState, GraphicsPipelineState, GraphicsPushConstants, GraphicsStage,
    MultisampleState, PrimitiveTopology, RasterizationState, ShaderCompilationTargetStage,
    TextureFormat, TextureUsages, VertexInputState,
};

/// The side of every target a test draws into.
const SIDE: u32 = 64;

/// A triangle covering the whole target, made from the vertex index alone.
const FULL_SCREEN_TRIANGLE_VERTEX_SLANG: &str = "\
float4 main(uint vertex_index : SV_VulkanVertexID) : SV_Position {
    float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);
    return float4(corner * 2.0 - 1.0, 0.0, 1.0);
}
";

/// Paints every fragment opaque red.
const RED_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(1.0, 0.0, 0.0, 1.0);
}
";

/// The device a test lowers on; `None` on a machine with none.
fn a_device() -> Option<GpuContext> {
    GpuContext::init_for_platform_sync().ok()
}

/// The id of a kernel drawing [`RED_FRAGMENT_SLANG`] over the full-screen
/// triangle into one `rgba8_unorm` target, with no depth test and no bindings.
fn red_full_screen_kernel(gpu: &GpuContext) -> String {
    let compiled = |source: &str, stage: ShaderCompilationTargetStage| {
        gpu.compile_slang_shader_source_to_spirv(source, stage, "main", "pass-lowering-test")
            .expect("the test's Slang compiles")
    };
    let vertex = compiled(
        FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
        ShaderCompilationTargetStage::Vertex,
    );
    let fragment = compiled(RED_FRAGMENT_SLANG, ShaderCompilationTargetStage::Fragment);
    let pipeline_state = GraphicsPipelineState {
        topology: PrimitiveTopology::TriangleList,
        vertex_input: VertexInputState::None,
        rasterization: RasterizationState::default(),
        multisample: MultisampleState::default(),
        depth_stencil: DepthStencilState::Disabled,
        color_blend: ColorBlendState::Disabled {
            color_write_mask: ColorWriteMask::RGBA,
        },
        attachment_formats: AttachmentFormats::color_only(TextureFormat::Rgba8Unorm),
        dynamic_state: GraphicsDynamicState::ViewportScissor,
    };
    gpu.create_or_reuse_graphics_kernel(
        "pass-lowering-test",
        &[
            GraphicsStage::vertex(&vertex),
            GraphicsStage::fragment(&fragment),
        ],
        GraphicsPushConstants::NONE,
        &pipeline_state,
        2,
        &[],
        &[],
    )
    .expect("the test kernel builds")
    .0
}

/// A [`SIDE`]² `rgba8_unorm` color target, held so its slot is not recycled
/// under the registration.
fn a_color_target(gpu: &GpuContext) -> (PooledTextureHandle, TextureRegistration) {
    let held = gpu
        .acquire_texture(
            &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::RENDER_ATTACHMENT),
        )
        .expect("a color target");
    let registration =
        TextureRegistration::new(held.texture().clone(), TextureAccessLeft::never_written());
    (held, registration)
}

/// A pass `name` of `kind` and nothing else.
fn pass_of(name: &str, kind: PassKind, accesses: Vec<ResourceAccess>) -> PassDeclaration {
    PassDeclaration {
        name: name.to_owned(),
        kind,
        accesses,
    }
}

/// A raster pass `name` of `kernel_id` drawing the full-screen triangle over
/// [`SIDE`]² with `accesses`.
fn full_screen_raster_pass(
    name: &str,
    kernel_id: &str,
    accesses: Vec<ResourceAccess>,
) -> PassDeclaration {
    pass_of(
        name,
        PassKind::Raster(RasterPass {
            draws: None,
            kernel: DeclaredKernel {
                kernel_id: kernel_id.to_owned(),
                interface: Arc::new(KernelInterface::default()),
            },
            draw: RasterDraw::Draw(DrawCall {
                vertex_count: 3,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
                viewport: None,
                scissor: None,
            }),
            index_ranges: None,
            meshes: None,
            extent: (SIDE, SIDE),
            push_constants: Vec::new(),
            uniform_buffers: Vec::new(),
        }),
        accesses,
    )
}

/// The graphics kernel `kernel_id`, registered on `gpu`, bound for the
/// submission `bound` lowers, answering the id its passes name it by.
fn bind_the_graphics_kernel(
    gpu: &GpuContext,
    bound: &mut PassListBoundForOneSubmission,
    kernel_id: &str,
) -> String {
    let kernel = gpu
        .graphics_kernel_by_id(kernel_id)
        .expect("the test kernel is registered");
    bound.bind_the_kernel(kernel_id, BoundKernel::Graphics(kernel))
}

/// `registration` bound as the surface `surface_id` of `bound`.
fn bound_texture(
    bound: &mut PassListBoundForOneSubmission,
    surface_id: &str,
    registration: &TextureRegistration,
) -> NamedResource {
    bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()))
}

/// What lowering `bound` on `gpu` refused, said in full.
fn lowering_refusal(gpu: &GpuContext, bound: &PassListBoundForOneSubmission) -> String {
    match gpu.lower_the_pass_list(bound) {
        Ok(lowered) => panic!(
            "the list lowered into {} passes, where a refusal was expected",
            lowered.len()
        ),
        Err(refusal) => refusal.to_string(),
    }
}

/// What a target lowered alone refused, said in full.
fn target_refusal<V>(lowered: Result<LoweredTarget<V>>) -> String {
    match lowered {
        Ok(_) => panic!("the target lowered, where a refusal was expected"),
        Err(refusal) => refusal.to_string(),
    }
}

/// The one raster pass `lowered` holds.
fn the_one_raster_pass(lowered: &[LoweredPassNamed]) -> &super::LoweredRasterPass {
    match lowered {
        [
            LoweredPassNamed {
                pass: LoweredPass::Raster(raster),
                ..
            },
        ] => raster,
        _ => panic!("the list did not lower into one raster pass"),
    }
}
