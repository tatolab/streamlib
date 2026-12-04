// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::acquisition::parse_texture_format;
use super::super::hex_encoded_wire_bytes::decode_hex;
use super::super::kernel_shader_stage_source::registered_shader_stage_source;
use super::super::surface_bound_kernel_binding::{
    DeclaredKernelBindingUnderPlanning, SuppliedKernelBindingUnderPlanning,
    bound_surface_layout_publish_pairs, plan_supplied_surface_bound_kernel_bindings,
    publish_bound_surface_layouts_to_surface_share, reflected_kernel_binding_response,
    resolve_planned_surface_bound_kernel_bindings,
    transition_bound_kernel_inputs_into_descriptor_layouts,
};
use super::geometry_buffers::resolve_and_check_the_geometry_of_one_draw;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGraphicsBindingKind, EscalateRequestRegisterGraphicsKernel,
    EscalateRequestRegisterGraphicsKernelPipelineState,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateTopology,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate,
    EscalateRequestRunGraphicsDraw, EscalateRequestRunGraphicsDrawDrawKind,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::{
    GpuContextLimitedAccess, GraphicsKernelHeldForOneDraw, SurfaceBoundKernelBindingResource,
};
use crate::core::rhi::{ShaderCompilationTargetStage, SurfaceBoundKernelBindingKind};
use crate::host_rhi::HostTextureExt as _;

/// The RHI binding kind a graphics wire enum names.
pub(super) fn graphics_binding_kind_from_wire(
    kind: EscalateGraphicsBindingKind,
) -> crate::core::rhi::GraphicsBindingKind {
    use crate::core::rhi::GraphicsBindingKind;
    match kind {
        EscalateGraphicsBindingKind::SampledTexture => GraphicsBindingKind::SampledTexture,
        EscalateGraphicsBindingKind::StorageBuffer => GraphicsBindingKind::StorageBuffer,
        EscalateGraphicsBindingKind::StorageImage => GraphicsBindingKind::StorageImage,
        EscalateGraphicsBindingKind::UniformBuffer => GraphicsBindingKind::UniformBuffer,
    }
}

/// The wire enum for a graphics binding kind.
pub(super) fn graphics_binding_kind_to_wire(
    kind: crate::core::rhi::GraphicsBindingKind,
) -> EscalateGraphicsBindingKind {
    use crate::core::rhi::GraphicsBindingKind;
    match kind {
        GraphicsBindingKind::SampledTexture => EscalateGraphicsBindingKind::SampledTexture,
        GraphicsBindingKind::StorageBuffer => EscalateGraphicsBindingKind::StorageBuffer,
        GraphicsBindingKind::StorageImage => EscalateGraphicsBindingKind::StorageImage,
        GraphicsBindingKind::UniformBuffer => EscalateGraphicsBindingKind::UniformBuffer,
    }
}

/// Whether a graphics binding kind is one a draw can name a surface for.
pub(super) fn surface_bound_graphics_binding_kind(
    kind: crate::core::rhi::GraphicsBindingKind,
) -> Option<SurfaceBoundKernelBindingKind> {
    use crate::core::rhi::GraphicsBindingKind;
    match kind {
        GraphicsBindingKind::SampledTexture => Some(SurfaceBoundKernelBindingKind::SampledTexture),
        GraphicsBindingKind::StorageImage => Some(SurfaceBoundKernelBindingKind::StorageImage),
        GraphicsBindingKind::StorageBuffer => Some(SurfaceBoundKernelBindingKind::StorageBuffer),
        GraphicsBindingKind::UniformBuffer => None,
    }
}

/// Everything a `register_graphics_kernel` settles before it takes the device
/// gate: both stages compiled, the declaration read, the pipeline state
/// flattened.
pub(super) struct PreparedGraphicsKernelRegistration {
    label: String,
    vertex_spv: Arc<[u8]>,
    fragment_spv: Arc<[u8]>,
    vertex_entry_point: String,
    fragment_entry_point: String,
    declared_bindings: Vec<crate::core::rhi::GraphicsBindingDeclaration>,
    push_constants: crate::core::rhi::GraphicsPushConstants,
    pipeline_state: crate::core::rhi::GraphicsPipelineState,
    descriptor_sets_in_flight: u32,
}

pub(super) fn prepare_graphics_kernel_registration(
    sandbox: &GpuContextLimitedAccess,
    req: EscalateRequestRegisterGraphicsKernel,
) -> std::result::Result<PreparedGraphicsKernelRegistration, String> {
    use crate::core::rhi::{
        GraphicsBindingDeclaration, GraphicsPushConstants, GraphicsShaderStageFlags,
    };

    let vertex_source = registered_shader_stage_source(
        "vertex_",
        &req.vertex_source,
        &req.vertex_spv_hex,
        ShaderCompilationTargetStage::Vertex,
        &req.vertex_entry_point,
    )?;
    let fragment_source = registered_shader_stage_source(
        "fragment_",
        &req.fragment_source,
        &req.fragment_spv_hex,
        ShaderCompilationTargetStage::Fragment,
        &req.fragment_entry_point,
    )?;
    let vertex_spv = vertex_source.spirv(sandbox).map_err(|e| e.to_string())?;
    let fragment_spv = fragment_source.spirv(sandbox).map_err(|e| e.to_string())?;

    let mut declared_bindings = Vec::with_capacity(req.bindings.len());
    for wire in &req.bindings {
        declared_bindings.push(GraphicsBindingDeclaration {
            name: wire.name.clone(),
            kind: graphics_binding_kind_from_wire(wire.kind),
            stages: GraphicsShaderStageFlags::from_bits(wire.stages).ok_or_else(|| {
                format!(
                    "binding `{}` names stages {:#b}, which sets a bit no graphics stage owns \
                     (1 = vertex, 2 = fragment)",
                    wire.name, wire.stages
                )
            })?,
        });
    }

    let push_constants = GraphicsPushConstants {
        size: req.push_constant_size,
        stages: GraphicsShaderStageFlags::from_bits(req.push_constant_stages).ok_or_else(|| {
            format!(
                "push_constant_stages {:#b} sets a bit no graphics stage owns (1 = vertex, \
                 2 = fragment)",
                req.push_constant_stages
            )
        })?,
    };

    let pipeline_state = graphics_pipeline_state_from_wire(req.pipeline_state)
        .map_err(|e| format!("pipeline_state: {e}"))?;

    Ok(PreparedGraphicsKernelRegistration {
        label: req.label,
        vertex_spv,
        fragment_spv,
        vertex_entry_point: vertex_source.entry_point().to_string(),
        fragment_entry_point: fragment_source.entry_point().to_string(),
        declared_bindings,
        push_constants,
        pipeline_state,
        descriptor_sets_in_flight: req.descriptor_sets_in_flight,
    })
}

/// Build a graphics kernel for a subprocess customer, against `GpuContext`.
///
/// The graphics twin of [`handle_register_compute_kernel`](crate::core::compiler::compiler_ops::subprocess_escalate::compute::handle_register_compute_kernel): reflection over
/// both stages derives the binding shape and its names, the request's own
/// declaration is checked against it rather than replacing it, and
/// re-registering an identical kernel is a cache hit that answers with the same
/// `kernel_id`.
///
/// Each stage arrives as Slang `*_source` the engine compiles, or as the
/// pre-compiled `*_spv_hex` escape hatch.
///
/// Failure modes (each an [`EscalateResponse::Err`] keyed by the request_id):
/// 1. A stage supplies neither `*_source` nor `*_spv_hex`, or both; its source
///    does not compile; or its hex doesn't decode.
/// 2. A binding's or the push-constant range's `stages` mask sets a bit no
///    graphics stage owns.
/// 3. `pipeline_state` names a shape a draw cannot run — MSAA, other than
///    exactly one colour attachment, `depth_stencil_enabled` or an
///    `attachment_depth_format` (the offscreen pass a draw runs through
///    attaches colour targets only), a vertex input whose attributes name an
///    undeclared binding, repeat a binding or a location, or overrun their
///    binding's stride, an unknown colour format, or a write mask no channel
///    owns.
/// 4. The blobs' `OpName` decorations were stripped — bindings resolve by name,
///    so an unnamed binding cannot be bound at all.
/// 5. The declaration disagrees with reflection on a name, a kind, or a stage.
/// 6. Push-constant size mismatch, or pipeline build failure.
pub(in super::super) fn handle_register_graphics_kernel(
    sandbox: &GpuContextLimitedAccess,
    rid: String,
    req: EscalateRequestRegisterGraphicsKernel,
) -> EscalateResponse {
    use crate::core::rhi::{GraphicsShaderStage, GraphicsStage};

    let prepared = match prepare_graphics_kernel_registration(sandbox, req) {
        Ok(prepared) => prepared,
        Err(e) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: format!("register_graphics_kernel: {e}"),
            });
        }
    };

    let stages = [
        GraphicsStage {
            stage: GraphicsShaderStage::Vertex,
            spv: &prepared.vertex_spv,
            entry_point: &prepared.vertex_entry_point,
        },
        GraphicsStage {
            stage: GraphicsShaderStage::Fragment,
            spv: &prepared.fragment_spv,
            entry_point: &prepared.fragment_entry_point,
        },
    ];

    let registered = sandbox
        .escalate(|full| {
            full.create_or_reuse_graphics_kernel(
                &prepared.label,
                &stages,
                prepared.push_constants,
                &prepared.pipeline_state,
                prepared.descriptor_sets_in_flight,
                &prepared.declared_bindings,
            )
        })
        .and_then(|(kernel_id, kernel)| {
            // The caller draws by name and only the shaders know which kind
            // each name is, so the shape goes back with the id.
            let bindings = kernel
                .bindings()
                .iter()
                .map(|spec| {
                    reflected_kernel_binding_response(
                        &kernel_id,
                        spec.binding,
                        graphics_binding_kind_to_wire(spec.kind).wire_name(),
                        spec.name.as_deref(),
                    )
                })
                .collect::<crate::core::error::Result<Vec<_>>>()?;
            Ok((kernel_id, bindings))
        });

    match registered {
        Ok((kernel_id, bindings)) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: kernel_id,
            bindings: Some(bindings),
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("register_graphics_kernel failed: {e}"),
        }),
    }
}

/// Render one offscreen pass with a registered graphics kernel, its bindings
/// resolved by name.
///
/// The draw is synchronous on the host — `offscreen_render` submits and waits
/// on its own fence — so by the time this emits an `Ok`, the GPU work has
/// retired and the writes to the colour targets are visible to any later
/// submission on the same device.
///
/// Vertex and index buffers are geometry buffers the helper created, each
/// checked against the kernel's vertex input before anything binds; see
/// [`resolve_and_check_the_geometry_of_one_draw`].
///
/// A kernel registered with a depth attachment format draws against
/// `depth_target_uuid`, which the pass first clears to the depth its compare
/// op lets every first fragment pass against; whether
/// the target is present must agree with the kernel, which the host raises
/// before anything is recorded. Any count of colour targets other than exactly
/// one has no host path and is refused rather than silently dropped.
///
/// Every binding error raises before anything is submitted, and names the
/// kernel's own bindings so the caller can see what it should have supplied.
pub(in super::super) fn handle_run_graphics_draw(
    sandbox: &GpuContextLimitedAccess,
    rid: String,
    req: EscalateRequestRunGraphicsDraw,
) -> EscalateResponse {
    if req.color_target_uuids.len() != 1 {
        return EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!(
                "run_graphics_draw: color_target_uuids names {} targets; the pipeline is built \
                 for exactly one colour attachment",
                req.color_target_uuids.len()
            ),
        });
    }

    let push_constants = match decode_hex(&req.push_constants_hex) {
        Ok(b) => b,
        Err(e) => {
            return EscalateResponse::Err(EscalateResponseErr {
                request_id: rid,
                message: format!("run_graphics_draw: push_constants_hex decode: {e}"),
            });
        }
    };

    let host_gpu_context = sandbox.host_inner();
    let drawn = host_gpu_context
        .graphics_kernel_by_id_held_for_one_draw(&req.kernel_id)
        .ok_or_else(|| {
            crate::core::error::Error::GpuError(format!(
                "run_graphics_draw: no kernel registered under id {:?}",
                req.kernel_id
            ))
        })
        .and_then(|mut held_kernel| {
            bind_and_render_graphics_kernel(
                host_gpu_context,
                &mut held_kernel,
                &req,
                &push_constants,
            )
        });

    match drawn {
        Ok(texture_layouts_after_the_run) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            // Echo the kernel_id back — the draw is sync host-side, so no
            // separate handle is allocated per draw.
            handle_id: req.kernel_id,
            texture_layouts_after_the_run: Some(texture_layouts_after_the_run),
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("run_graphics_draw failed: {e}"),
        }),
    }
}

/// Resolve every named binding onto the kernel's slots, render, and publish the
/// layout each colour and depth target was left in.
///
/// The plan is total and every surface is resolved before the first `set_*`
/// call, so a refused draw never leaves the kernel holding a mix of this draw's
/// bindings and the last one's. The kernel's staged bindings are shared across
/// every caller of the cache, so the whole draw runs under the held draw lock.
pub(super) fn bind_and_render_graphics_kernel(
    host_gpu_context: &crate::core::context::GpuContext,
    held_kernel: &mut GraphicsKernelHeldForOneDraw<'_>,
    req: &EscalateRequestRunGraphicsDraw,
    push_constants: &[u8],
) -> crate::core::error::Result<Vec<crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseTextureLayoutAfterTheRun>>{
    use crate::core::error::Error;
    use crate::core::rhi::{DrawCall, DrawIndexedCall, ScissorRect, Viewport, VulkanLayout};
    use crate::vulkan::rhi::{
        OffscreenColorTarget, OffscreenDepthTarget, OffscreenDraw, VulkanStage,
    };

    let (kernel, input_transition_recorder_slot) =
        held_kernel.kernel_and_input_transition_recorder_slot();
    let declared_specs = kernel.bindings();
    let declared: Vec<DeclaredKernelBindingUnderPlanning<'_>> = declared_specs
        .iter()
        .map(|spec| DeclaredKernelBindingUnderPlanning {
            binding_slot: spec.binding,
            name: spec.name.as_deref(),
            kind_wire_name: graphics_binding_kind_to_wire(spec.kind).wire_name(),
            surface_bound_kind: surface_bound_graphics_binding_kind(spec.kind),
        })
        .collect();
    let supplied: Vec<SuppliedKernelBindingUnderPlanning<'_>> = req
        .bindings
        .iter()
        .map(|wire| SuppliedKernelBindingUnderPlanning {
            name: wire.name.as_str(),
            target_id: wire.surface_uuid.as_str(),
            kind_wire_name: wire.kind.wire_name(),
        })
        .collect();
    let planned = plan_supplied_surface_bound_kernel_bindings("draw", &supplied, &declared)?;
    // Resolved and checked before anything binds, and held across the render
    // so no buffer a draw reads is freed under it.
    let geometry =
        resolve_and_check_the_geometry_of_one_draw(host_gpu_context, kernel.vertex_input(), req)?;

    // Held across the render, not consumed by the bind loop: a registration is
    // a refcount on the texture the descriptor set now points at, and dropping
    // the last one before the GPU has run frees the image out from under it.
    let bound_inputs = resolve_planned_surface_bound_kernel_bindings(host_gpu_context, planned)?;
    transition_bound_kernel_inputs_into_descriptor_layouts(
        host_gpu_context,
        input_transition_recorder_slot,
        "escalate_graphics_draw_input_layouts",
        VulkanStage::ALL_GRAPHICS,
        &bound_inputs,
    )?;

    // An attachment enters the pass from UNDEFINED, which discards what it
    // held — so a binding reading the very image this draw renders into reads
    // discarded pixels. A target carrying no image is its own error, raised
    // where the attachment is built.
    let resolve_attachment_target = |surface_id: &str, role: &str| {
        let registration = host_gpu_context
            .resolve_texture_registration_by_surface_id(surface_id, None, 0, 0)
            .map_err(|e| {
                Error::GpuError(format!(
                    "{role} target {surface_id:?} is not something this graph can resolve to a \
                     device texture: {e}"
                ))
            })?;
        let clashing_binding =
            registration
                .texture()
                .vulkan_inner()
                .image()
                .and_then(|target_image| {
                    bound_inputs.iter().find(|input| {
                        input.surface_bound_resource.bound_image() == Some(target_image)
                    })
                });
        if let Some(clashing) = clashing_binding {
            return Err(Error::GpuError(format!(
                "binding `{}` (surface {:?}) and {role} target {surface_id:?} name one texture; \
                 the pass discards a {role} target's contents on entry, so the binding would \
                 read what this draw has already thrown away",
                clashing.name, clashing.target_id
            )));
        }
        Ok(registration)
    };
    let mut color_targets = Vec::with_capacity(req.color_target_uuids.len());
    for surface_id in &req.color_target_uuids {
        color_targets.push(resolve_attachment_target(surface_id, "colour")?);
    }
    let depth_target = req
        .depth_target_uuid
        .as_deref()
        .map(|surface_id| resolve_attachment_target(surface_id, "depth"))
        .transpose()?;

    for binding in &bound_inputs {
        match &binding.surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => kernel
                .set_sampled_texture(
                    req.frame_index,
                    binding.binding_slot,
                    registration.texture(),
                )?,
            SurfaceBoundKernelBindingResource::StorageImage(registration) => kernel
                .set_storage_image(
                    req.frame_index,
                    binding.binding_slot,
                    registration.texture(),
                )?,
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => {
                kernel.set_storage_buffer(req.frame_index, binding.binding_slot, buffer)?
            }
        }
    }

    for vertex_buffer in &geometry.vertex_buffers {
        kernel.set_vertex_buffer(
            req.frame_index,
            vertex_buffer.binding,
            &vertex_buffer.buffer,
            vertex_buffer.offset,
        )?;
    }
    if let Some(index_buffer) = &geometry.index_buffer {
        kernel.set_index_buffer(
            req.frame_index,
            &index_buffer.buffer,
            index_buffer.offset,
            index_buffer.index_type,
        )?;
    }

    // A kernel that declares push constants must be given them even when the
    // payload is empty, so `set_push_constants` produces the size mismatch
    // rather than the draw running against whatever the kernel's staged buffer
    // last held.
    if kernel.push_constant_size() > 0 || !push_constants.is_empty() {
        kernel.set_push_constants(req.frame_index, push_constants)?;
    }

    let viewport = req.viewport.as_ref().map(|v| Viewport {
        x: v.x,
        y: v.y,
        width: v.width,
        height: v.height,
        min_depth: v.min_depth,
        max_depth: v.max_depth,
    });
    let scissor = req.scissor.as_ref().map(|s| ScissorRect {
        x: s.x,
        y: s.y,
        width: s.width,
        height: s.height,
    });
    let draw = match req.draw.kind {
        EscalateRequestRunGraphicsDrawDrawKind::Draw => OffscreenDraw::Draw(DrawCall {
            vertex_count: req.draw.vertex_count,
            instance_count: req.draw.instance_count,
            first_vertex: req.draw.first_vertex,
            first_instance: req.draw.first_instance,
            viewport,
            scissor,
        }),
        EscalateRequestRunGraphicsDrawDrawKind::DrawIndexed => {
            OffscreenDraw::DrawIndexed(DrawIndexedCall {
                index_count: req.draw.index_count,
                instance_count: req.draw.instance_count,
                first_index: req.draw.first_index,
                vertex_offset: req.draw.vertex_offset,
                first_instance: req.draw.first_instance,
                viewport,
                scissor,
            })
        }
    };

    // `clear_color: None` would load an attachment the pass has just
    // transitioned from UNDEFINED, whose contents are undefined by then. The
    // op carries no clear colour of its own, so transparent black is what a
    // discarded target starts from.
    let attachments: Vec<OffscreenColorTarget<'_>> = color_targets
        .iter()
        .map(|registration| OffscreenColorTarget {
            texture: registration.texture(),
            clear_color: Some([0.0, 0.0, 0.0, 0.0]),
        })
        .collect();
    // Cleared to the depth the kernel's own test lets every first fragment
    // pass against; a kernel with no test refuses the target in the render.
    let clear_depth = match kernel.depth_stencil() {
        crate::core::rhi::DepthStencilState::Enabled { depth_test, .. } => {
            depth_test.depth_every_first_fragment_passes_against()
        }
        crate::core::rhi::DepthStencilState::Disabled => 1.0,
    };
    let depth_attachment = depth_target
        .as_ref()
        .map(|registration| OffscreenDepthTarget {
            texture: registration.texture(),
            clear_depth,
        });
    let rendered = kernel.offscreen_render(
        req.frame_index,
        &attachments,
        depth_attachment,
        (req.extent_width, req.extent_height),
        draw,
    );
    drop(attachments);

    // `offscreen_render` transitions each colour target into
    // COLOR_ATTACHMENT_OPTIMAL, and the depth target into
    // DEPTH_STENCIL_ATTACHMENT_OPTIMAL, and never tells their registrations, so the
    // record would otherwise keep claiming the pre-draw layout and the next
    // consumer's barrier would name the wrong oldLayout. A refused draw
    // transitioned nothing, so only a rendered one publishes.
    rendered?;
    for registration in &color_targets {
        registration.update_layout(VulkanLayout::COLOR_ATTACHMENT_OPTIMAL);
    }
    if let Some(registration) = &depth_target {
        registration.update_layout(VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
    }
    let mut bound_surfaces = bound_surface_layout_publish_pairs(&bound_inputs);
    bound_surfaces.extend(
        req.color_target_uuids
            .iter()
            .cloned()
            .zip(color_targets.iter().cloned()),
    );
    bound_surfaces.extend(
        req.depth_target_uuid
            .iter()
            .cloned()
            .zip(depth_target.iter().cloned()),
    );
    let texture_layouts_after_the_run = publish_bound_surface_layouts_to_surface_share(
        host_gpu_context.surface_store(),
        &bound_surfaces,
    );
    drop(color_targets);
    drop(depth_target);
    drop(bound_inputs);
    Ok(texture_layouts_after_the_run)
}

/// One arm-for-arm mapping from a wire blend-factor enum to the RHI's.
///
/// A macro rather than a function per enum: the wire carries four separate
/// factor enums with identical arms, and four hand-written copies of the same
/// fifteen-arm match is four things to keep in step.
macro_rules! blend_factor_from_wire {
    ($enum:ident, $value:expr) => {{
        use $enum as W;

        use crate::core::rhi::BlendFactor;
        match $value {
            W::Zero => BlendFactor::Zero,
            W::One => BlendFactor::One,
            W::SrcColor => BlendFactor::SrcColor,
            W::OneMinusSrcColor => BlendFactor::OneMinusSrcColor,
            W::DstColor => BlendFactor::DstColor,
            W::OneMinusDstColor => BlendFactor::OneMinusDstColor,
            W::SrcAlpha => BlendFactor::SrcAlpha,
            W::OneMinusSrcAlpha => BlendFactor::OneMinusSrcAlpha,
            W::DstAlpha => BlendFactor::DstAlpha,
            W::OneMinusDstAlpha => BlendFactor::OneMinusDstAlpha,
            W::ConstantColor => BlendFactor::ConstantColor,
            W::OneMinusConstantColor => BlendFactor::OneMinusConstantColor,
            W::ConstantAlpha => BlendFactor::ConstantAlpha,
            W::OneMinusConstantAlpha => BlendFactor::OneMinusConstantAlpha,
            W::SrcAlphaSaturate => BlendFactor::SrcAlphaSaturate,
        }
    }};
}

/// One arm-for-arm mapping from a wire blend-op enum to the RHI's, for the same
/// reason [`blend_factor_from_wire`] is a macro.
macro_rules! blend_op_from_wire {
    ($enum:ident, $value:expr) => {{
        use $enum as W;

        use crate::core::rhi::BlendOp;
        match $value {
            W::Add => BlendOp::Add,
            W::Subtract => BlendOp::Subtract,
            W::ReverseSubtract => BlendOp::ReverseSubtract,
            W::Min => BlendOp::Min,
            W::Max => BlendOp::Max,
        }
    }};
}

/// Flatten the wire's one-level pipeline state into the RHI's nested one.
///
/// The wire is flat because JSON has no sum types: every field is present and
/// the flags decide which ones mean anything. The RHI's sum types are what the
/// pipeline is actually built from, so the two shapes meet here.
///
/// Refuses what a draw over this op has no path for — MSAA beyond one sample,
/// other than exactly one colour attachment, half of a depth attachment, an
/// `attachment_depth_format` naming a colour format,
/// a vertex input that disagrees with itself, a colour format the texture
/// vocabulary doesn't name, and a write mask naming a bit no channel owns.
pub(super) fn graphics_pipeline_state_from_wire(
    p: EscalateRequestRegisterGraphicsKernelPipelineState,
) -> std::result::Result<crate::core::rhi::GraphicsPipelineState, String> {
    use crate::core::rhi::{
        AttachmentFormats, ColorBlendAttachment, ColorBlendState, ColorWriteMask, CullMode,
        DepthStencilState, FrontFace, GraphicsDynamicState, GraphicsPipelineState,
        MultisampleState, PolygonMode, PrimitiveTopology, RasterizationState,
    };

    if p.multisample_samples != 1 {
        return Err(format!(
            "multisample_samples is {}; the graphics kernel builds single-sampled pipelines only",
            p.multisample_samples
        ));
    }
    if p.attachment_color_formats.len() != 1 {
        return Err(format!(
            "attachment_color_formats names {} formats; the graphics kernel targets exactly one \
             colour attachment",
            p.attachment_color_formats.len()
        ));
    }
    // A depth attachment with no test would be cleared and stored for nothing,
    // and a test with no attachment has nothing to compare against, so the two
    // halves arrive together or not at all.
    let depth_format = match (&p.attachment_depth_format, p.depth_stencil_enabled) {
        (None, false) => None,
        (Some(format), true) => {
            let format = parse_texture_format(format)
                .map_err(|e| format!("attachment_depth_format: {e}"))?;
            if !format.is_depth() {
                return Err(format!(
                    "attachment_depth_format is {:?}, a colour format; a depth attachment takes \
                     a depth format such as {}",
                    format.wire_name(),
                    crate::core::rhi::TextureFormat::Depth32Float.wire_name()
                ));
            }
            Some(format)
        }
        (None, true) => {
            return Err(
                "depth_stencil_enabled is set with no attachment_depth_format, so the depth test \
                 has no attachment to compare against"
                    .to_string(),
            );
        }
        (Some(_), false) => {
            return Err(
                "attachment_depth_format names a depth attachment with depth_stencil_enabled \
                 false; a depth attachment no test reads would be cleared and stored for nothing"
                    .to_string(),
            );
        }
    };

    let vertex_input =
        vertex_input_state_from_wire(&p.vertex_input_bindings, &p.vertex_input_attributes)?;

    let topology = match p.topology {
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::PointList => {
            PrimitiveTopology::PointList
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::LineList => {
            PrimitiveTopology::LineList
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::LineStrip => {
            PrimitiveTopology::LineStrip
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleList => {
            PrimitiveTopology::TriangleList
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleStrip => {
            PrimitiveTopology::TriangleStrip
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleFan => {
            PrimitiveTopology::TriangleFan
        }
    };

    let rasterization = RasterizationState {
        polygon_mode: match p.rasterization_polygon_mode {
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Fill => {
                PolygonMode::Fill
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Line => {
                PolygonMode::Line
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Point => {
                PolygonMode::Point
            }
        },
        cull_mode: match p.rasterization_cull_mode {
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::None => {
                CullMode::None
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Front => {
                CullMode::Front
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Back => {
                CullMode::Back
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::FrontAndBack => {
                CullMode::FrontAndBack
            }
        },
        front_face: match p.rasterization_front_face {
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::CounterClockwise => {
                FrontFace::CounterClockwise
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::Clockwise => {
                FrontFace::Clockwise
            }
        },
        line_width: p.rasterization_line_width,
    };

    let color_write_mask = ColorWriteMask::from_bits(p.color_write_mask).ok_or_else(|| {
        format!(
            "color_write_mask {:#b} sets a bit no colour channel owns (1 = R, 2 = G, 4 = B, \
             8 = A)",
            p.color_write_mask
        )
    })?;
    let color_blend = if p.color_blend_enabled {
        ColorBlendState::Enabled(ColorBlendAttachment {
            src_color_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,
                p.color_blend_src_color_factor
            ),
            dst_color_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,
                p.color_blend_dst_color_factor
            ),
            color_blend_op: blend_op_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,
                p.color_blend_color_op
            ),
            src_alpha_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,
                p.color_blend_src_alpha_factor
            ),
            dst_alpha_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,
                p.color_blend_dst_alpha_factor
            ),
            alpha_blend_op: blend_op_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,
                p.color_blend_alpha_op
            ),
            color_write_mask,
        })
    } else {
        ColorBlendState::Disabled { color_write_mask }
    };

    let mut color = Vec::with_capacity(p.attachment_color_formats.len());
    for format in &p.attachment_color_formats {
        color.push(
            parse_texture_format(format).map_err(|e| format!("attachment_color_formats: {e}"))?,
        );
    }
    let attachment_formats = AttachmentFormats {
        color,
        depth: depth_format,
    };
    let depth_stencil = if depth_format.is_some() {
        DepthStencilState::Enabled {
            depth_test: depth_compare_op_from_wire(p.depth_compare_op),
            depth_write: p.depth_write,
        }
    } else {
        DepthStencilState::Disabled
    };

    let dynamic_state = match p.dynamic_state {
        EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState::None => {
            GraphicsDynamicState::None
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState::ViewportScissor => {
            GraphicsDynamicState::ViewportScissor
        }
    };

    Ok(GraphicsPipelineState {
        topology,
        vertex_input,
        rasterization,
        multisample: MultisampleState {
            samples: p.multisample_samples,
        },
        depth_stencil,
        color_blend,
        attachment_formats,
        dynamic_state,
    })
}

fn depth_compare_op_from_wire(
    op: EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
) -> crate::core::rhi::DepthCompareOp {
    use crate::core::rhi::DepthCompareOp;
    use EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp as W;
    match op {
        W::Never => DepthCompareOp::Never,
        W::Less => DepthCompareOp::Less,
        W::Equal => DepthCompareOp::Equal,
        W::LessOrEqual => DepthCompareOp::LessOrEqual,
        W::Greater => DepthCompareOp::Greater,
        W::NotEqual => DepthCompareOp::NotEqual,
        W::GreaterOrEqual => DepthCompareOp::GreaterOrEqual,
        W::Always => DepthCompareOp::Always,
    }
}

/// The RHI vertex input the wire's two flat arrays describe, refusing
/// attributes that name a binding the arrays do not declare, a binding or a
/// location declared twice, and an attribute reaching past its binding's
/// stride. Both arrays empty is a vertex stage that makes its own positions.
/// The vertex-input limits every Vulkan device guarantees at least
/// (`maxVertexInputBindings`, `maxVertexInputAttributes`,
/// `maxVertexInputBindingStride`, `maxVertexInputAttributeOffset`). A wire
/// shape is held to these floors so a pipeline is never created past what the
/// device it lands on supports.
const VERTEX_INPUT_BINDINGS_EVERY_DEVICE_SUPPORTS: u32 = 16;
const VERTEX_INPUT_ATTRIBUTES_EVERY_DEVICE_SUPPORTS: u32 = 16;
const VERTEX_INPUT_BINDING_STRIDE_EVERY_DEVICE_SUPPORTS: u32 = 2048;
const VERTEX_INPUT_ATTRIBUTE_OFFSET_EVERY_DEVICE_SUPPORTS: u32 = 2047;

fn vertex_input_state_from_wire(
    wire_bindings: &[EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding],
    wire_attributes: &[EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute],
) -> std::result::Result<crate::core::rhi::VertexInputState, String> {
    use crate::core::rhi::{
        VertexAttributeFormat, VertexInputAttribute, VertexInputBinding, VertexInputRate,
        VertexInputState,
    };
    use EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat as W;

    if wire_bindings.is_empty() && wire_attributes.is_empty() {
        return Ok(VertexInputState::None);
    }
    let mut bindings: Vec<VertexInputBinding> = Vec::with_capacity(wire_bindings.len());
    for wire in wire_bindings {
        if wire.binding >= VERTEX_INPUT_BINDINGS_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "vertex_input_bindings declares binding {}, and bindings run 0..\
                 {VERTEX_INPUT_BINDINGS_EVERY_DEVICE_SUPPORTS} on every device",
                wire.binding
            ));
        }
        if wire.stride > VERTEX_INPUT_BINDING_STRIDE_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "binding {}'s stride of {} is past the \
                 {VERTEX_INPUT_BINDING_STRIDE_EVERY_DEVICE_SUPPORTS} bytes every device supports",
                wire.binding, wire.stride
            ));
        }
        if bindings.iter().any(|b| b.binding == wire.binding) {
            return Err(format!(
                "vertex_input_bindings declares binding {} twice",
                wire.binding
            ));
        }
        bindings.push(VertexInputBinding {
            binding: wire.binding,
            stride: wire.stride,
            input_rate: match wire.input_rate {
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Vertex => {
                    VertexInputRate::Vertex
                }
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Instance => {
                    VertexInputRate::Instance
                }
            },
        });
    }
    let mut attributes: Vec<VertexInputAttribute> = Vec::with_capacity(wire_attributes.len());
    for wire in wire_attributes {
        if wire.location >= VERTEX_INPUT_ATTRIBUTES_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "vertex_input_attributes declares location {}, and locations run 0..\
                 {VERTEX_INPUT_ATTRIBUTES_EVERY_DEVICE_SUPPORTS} on every device",
                wire.location
            ));
        }
        if wire.offset > VERTEX_INPUT_ATTRIBUTE_OFFSET_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "vertex input location {} starts at byte {}, past the \
                 {VERTEX_INPUT_ATTRIBUTE_OFFSET_EVERY_DEVICE_SUPPORTS} every device supports",
                wire.location, wire.offset
            ));
        }
        let Some(binding) = bindings.iter().find(|b| b.binding == wire.binding) else {
            return Err(format!(
                "vertex input location {} reads binding {}, which vertex_input_bindings does not \
                 declare",
                wire.location, wire.binding
            ));
        };
        if attributes.iter().any(|a| a.location == wire.location) {
            return Err(format!(
                "vertex_input_attributes declares location {} twice",
                wire.location
            ));
        }
        let format = match wire.format {
            W::R32Float => VertexAttributeFormat::R32Float,
            W::R32Sint => VertexAttributeFormat::R32Sint,
            W::R32Uint => VertexAttributeFormat::R32Uint,
            W::Rg32Float => VertexAttributeFormat::Rg32Float,
            W::Rg32Sint => VertexAttributeFormat::Rg32Sint,
            W::Rg32Uint => VertexAttributeFormat::Rg32Uint,
            W::Rgb32Float => VertexAttributeFormat::Rgb32Float,
            W::Rgb32Sint => VertexAttributeFormat::Rgb32Sint,
            W::Rgb32Uint => VertexAttributeFormat::Rgb32Uint,
            W::Rgba32Float => VertexAttributeFormat::Rgba32Float,
            W::Rgba32Sint => VertexAttributeFormat::Rgba32Sint,
            W::Rgba32Uint => VertexAttributeFormat::Rgba32Uint,
            W::Rgba8Snorm => VertexAttributeFormat::Rgba8Snorm,
            W::Rgba8Unorm => VertexAttributeFormat::Rgba8Unorm,
        };
        let component_size = format.component_byte_size();
        if wire.offset % component_size != 0 || binding.stride % component_size != 0 {
            return Err(format!(
                "vertex input location {} reads its {component_size}-byte components at byte {} \
                 of a {}-byte stride; both must be multiples of {component_size}, or the \
                 attribute's addresses are misaligned",
                wire.location, wire.offset, binding.stride
            ));
        }
        let attribute_end = u64::from(wire.offset) + u64::from(format.byte_size());
        if binding.stride != 0 && attribute_end > u64::from(binding.stride) {
            return Err(format!(
                "vertex input location {} reads bytes {}..{attribute_end} of each vertex, past \
                 binding {}'s stride of {}",
                wire.location, wire.offset, wire.binding, binding.stride
            ));
        }
        attributes.push(VertexInputAttribute {
            location: wire.location,
            binding: wire.binding,
            format,
            offset: wire.offset,
        });
    }
    Ok(VertexInputState::Buffers {
        bindings,
        attributes,
    })
}
