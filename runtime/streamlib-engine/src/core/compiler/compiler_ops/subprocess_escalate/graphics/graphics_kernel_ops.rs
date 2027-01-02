// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::kernel_sampler_choice::kernel_sampler_choices_from_wire;
use super::super::kernel_shader_stage_source::registered_shader_stage_source;
use super::super::surface_bound_kernel_binding::reflected_kernel_binding_response;
use super::pipeline_state_from_wire::graphics_pipeline_state_from_wire;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGraphicsBindingKind, EscalateRequestRegisterGraphicsKernel,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::GpuContextLimitedAccess;
use crate::core::rhi::{ShaderCompilationTargetStage, SurfaceBoundKernelBindingKind};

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
    sampler_choices: Vec<crate::core::rhi::KernelBindingSamplerChoice>,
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
    let vertex_spv = vertex_source
        .spirv(sandbox, &req.label)
        .map_err(|e| e.to_string())?;
    let fragment_spv = fragment_source
        .spirv(sandbox, &req.label)
        .map_err(|e| e.to_string())?;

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
    let sampler_choices = kernel_sampler_choices_from_wire(&req.samplers)?;

    Ok(PreparedGraphicsKernelRegistration {
        label: req.label,
        vertex_spv,
        fragment_spv,
        vertex_entry_point: vertex_source.entry_point().to_string(),
        fragment_entry_point: fragment_source.entry_point().to_string(),
        declared_bindings,
        sampler_choices,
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
/// 3. `pipeline_state` names a shape a draw cannot run — MSAA, no color
///    attachment or more than four, half of a depth attachment, a vertex
///    input whose attributes name an undeclared binding, repeat a binding or
///    a location, or overrun their binding's stride, an unknown color format,
///    or a write mask no channel owns. A depth format among the color
///    formats is refused when the pipeline is built (item 6).
/// 4. The blobs' `OpName` decorations were stripped — bindings resolve by name,
///    so an unnamed binding cannot be bound at all.
/// 5. The declaration disagrees with reflection on a name, a kind, or a stage.
/// 6. Push-constant size mismatch, or pipeline build failure.
pub(in super::super) fn handle_register_graphics_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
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
        .build_a_kernel_outside_the_escalate_gate(|full| {
            let (kernel_id, kernel) = full.create_or_reuse_graphics_kernel(
                &prepared.label,
                &stages,
                prepared.push_constants,
                &prepared.pipeline_state,
                prepared.descriptor_sets_in_flight,
                &prepared.declared_bindings,
                &prepared.sampler_choices,
            )?;
            // The helper draws through a descriptor ring of its own, so its
            // draws and another helper's of the same kernel never take each
            // other's slots.
            registry.hold_the_helpers_own_graphics_kernel_over(&kernel_id, &kernel)?;
            Ok((kernel_id, kernel))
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
