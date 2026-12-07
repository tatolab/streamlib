// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::handle_lifecycle::EscalateHandleRegistry;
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
use super::pipeline_state_from_wire::graphics_pipeline_state_from_wire;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGraphicsBindingKind, EscalateRequestRegisterGraphicsKernel,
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
/// Vertex and index buffers are geometry buffers the drawing helper holds, each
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
    registry: &EscalateHandleRegistry,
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
                registry,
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
    registry: &EscalateHandleRegistry,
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
    // so no buffer a draw reads is freed or refilled under it.
    let mut geometry_held_with_index_bytes_kept_on_the_host = registry.hold_the_geometry_buffers();
    let geometry = resolve_and_check_the_geometry_of_one_draw(
        registry,
        &mut geometry_held_with_index_bytes_kept_on_the_host,
        kernel.vertex_input(),
        req,
    )?;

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
