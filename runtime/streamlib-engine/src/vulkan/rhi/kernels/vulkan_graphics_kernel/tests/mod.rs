// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::rhi::spirv_module_rewriting_for_tests::{
    move_binding_to_another_descriptor_set_in_spirv_module,
    move_binding_to_another_slot_in_spirv_module, rename_binding_in_spirv_module,
    strip_every_debug_name_from_spirv_module,
};
use crate::core::rhi::{
    AttachmentFormats, ColorBlendState, ColorWriteMask, DepthCompareOp, DepthStencilState,
    GraphicsBindingSpec, GraphicsDynamicState, GraphicsKernelDescriptor, GraphicsPipelineState,
    GraphicsPushConstants, GraphicsShaderStageFlags, GraphicsStage, MultisampleState,
    PrimitiveTopology, RasterizationState, ScissorRect, TextureFormat, VertexAttributeFormat,
    VertexInputAttribute, VertexInputBinding, VertexInputRate, VertexInputState, Viewport,
    derive_bindings_from_spirv_multistage,
};
use crate::host_rhi::HostTextureExt;

use super::spirv_validation::validate_against_spirv;
use crate::vulkan::rhi::kernels::vulkan_kernel_capability_refusal::VulkanShaderCapabilitySupport;

fn try_vulkan_device() -> Option<Arc<HostVulkanDevice>> {
    match HostVulkanDevice::new() {
        Ok(d) => Some(d),
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            None
        }
    }
}

/// Draw `draw`, staged on `draw_bindings`, into `color_target` alone over
/// `extent`, submitted on its own and waited for.
pub(super) fn draw_and_wait(
    device: &Arc<HostVulkanDevice>,
    draw_bindings: &StagedGraphicsDrawBindings,
    color_target: OffscreenColorTarget<'_>,
    extent: (u32, u32),
    draw: OffscreenDraw,
) -> Result<()> {
    let mut recorder = crate::vulkan::rhi::RhiCommandRecorder::new(device, "one-test-draw")?;
    recorder.begin()?;
    recorder.record_an_offscreen_draw(draw_bindings, &[color_target], None, extent, draw)?;
    recorder.submit_and_wait()
}

fn vert_spv() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/offscreen_blit_vertex.slang.spv"))
}
fn frag_spv() -> &'static [u8] {
    include_bytes!(concat!(
        env!("OUT_DIR"),
        "/offscreen_blit_fragment.slang.spv"
    ))
}

fn default_pipeline_state() -> GraphicsPipelineState {
    GraphicsPipelineState {
        topology: PrimitiveTopology::TriangleList,
        vertex_input: VertexInputState::None,
        rasterization: RasterizationState::default(),
        multisample: MultisampleState::default(),
        depth_stencil: DepthStencilState::Disabled,
        color_blend: ColorBlendState::Disabled {
            color_write_mask: ColorWriteMask::RGBA,
        },
        attachment_formats: AttachmentFormats::color_only(TextureFormat::Bgra8Unorm),
        dynamic_state: GraphicsDynamicState::ViewportScissor,
    }
}

fn offscreen_blit_descriptor<'a>(
    stages: &'a [GraphicsStage<'a>],
    bindings: &'a [GraphicsBindingSpec],
    pipeline_state: &'a GraphicsPipelineState,
) -> GraphicsKernelDescriptor<'a> {
    GraphicsKernelDescriptor {
        label: "display-blit",
        stages,
        bindings,
        push_constants: GraphicsPushConstants {
            size: 16,
            stages: GraphicsShaderStageFlags::FRAGMENT,
        },
        pipeline_state: pipeline_state.clone(),
        descriptor_sets_in_flight: 2,
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod a_kernel_released_while_another_streams_work_runs;
mod attachment_load_and_store_ops;
mod binding_validation_against_the_shaders;
mod cube_faces_rendered_and_sampled_by_direction;
mod kernel_construction_and_draws;
mod mip_chain_storage_writes_copies_and_refusals;
mod mip_chains_and_level_targets;
mod offscreen_attachment_entry_layouts;
