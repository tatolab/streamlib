// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::super::handle_lifecycle::{EscalateHandleRegistry, IndexBytesKeptOnTheHost};
use super::super::hex_encoded_wire_bytes::decode_hex;
use super::super::kernel_sampler_choice::kernel_sampler_choices_from_wire;
use super::super::kernel_shader_stage_source::registered_shader_stage_source;
use super::super::milliseconds_of;
use super::super::surface_bound_kernel_binding::{
    DeclaredKernelBindingUnderPlanning, SuppliedKernelBindingUnderPlanning, TexturesResolvedOnce,
    plan_supplied_surface_bound_kernel_bindings, publish_bound_surface_layouts_to_surface_share,
    reflected_kernel_binding_response, resolve_planned_surface_bound_kernel_bindings,
};
use super::geometry_buffers::resolve_and_check_the_geometry_of_one_draw;
use super::graphics_batches_of_one_helper::GraphicsBatchAdmission;
use super::pipeline_state_from_wire::graphics_pipeline_state_from_wire;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGraphicsBindingKind, EscalateRequestGraphicsBatchCopy,
    EscalateRequestRegisterGraphicsKernel, EscalateRequestRunGraphicsDraw,
    EscalateRequestRunGraphicsDrawBatch, EscalateRequestRunGraphicsDrawDrawKind,
    EscalateRequestRunGraphicsDrawUniformBuffer,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseTextureLayoutAfterTheRun;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, DeclaredKernel, KernelInterface, LoadOp, PassDeclaration, PassKind,
    PassStages, RasterDraw, RasterPass, ResourceAccess, StorageAccess, SubresourceRange,
    UniformBufferFill,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::core::context::{
    BoundKernel, BoundResource, GpuContextLimitedAccess, GraphicsBatchHandedOff, LoweredPassNamed,
    PassListBoundForOneSubmission, SurfaceBoundKernelBindingResource,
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

/// The bytes of each uniform buffer `kernel` declares, from `supplied`: one
/// for each, named as the shaders name it, at least the bytes they lay it out
/// over, and none the shaders do not declare.
fn uniform_buffers_of_one_draw(
    kernel: &crate::vulkan::rhi::VulkanGraphicsKernel,
    declared_specs: &[crate::core::rhi::GraphicsBindingSpec],
    supplied: &[EscalateRequestRunGraphicsDrawUniformBuffer],
) -> crate::core::error::Result<Vec<UniformBufferFill>> {
    use crate::core::error::Error;
    use crate::core::rhi::GraphicsBindingKind;
    let declared: Vec<(&str, u32)> = declared_specs
        .iter()
        .filter(|spec| spec.kind == GraphicsBindingKind::UniformBuffer)
        .filter_map(|spec| Some((spec.name.as_deref()?, spec.binding)))
        .collect();
    for (index, uniform_buffer) in supplied.iter().enumerate() {
        if !declared
            .iter()
            .any(|(name, _)| *name == uniform_buffer.name)
        {
            return Err(Error::GpuError(format!(
                "uniform buffer `{}` is not one this kernel declares; it declares {}",
                uniform_buffer.name,
                crate::core::rhi::quote_declared_shader_binding_names(
                    &declared.iter().map(|(name, _)| *name).collect::<Vec<_>>()
                )
            )));
        }
        if supplied[..index]
            .iter()
            .any(|earlier| earlier.name == uniform_buffer.name)
        {
            return Err(Error::GpuError(format!(
                "uniform buffer `{}` was filled twice; a draw fills each once",
                uniform_buffer.name
            )));
        }
    }
    declared
        .iter()
        .map(|&(name, binding)| {
            let supplied = supplied.iter().find(|uniform_buffer| uniform_buffer.name == name).ok_or_else(|| {
                Error::GpuError(format!(
                    "uniform buffer `{name}` was not filled; it does not persist between draws, \
                     so every draw supplies its bytes"
                ))
            })?;
            let bytes = decode_hex(&supplied.bytes_hex)
                .map_err(|e| Error::GpuError(format!("uniform buffer `{name}` bytes_hex decode: {e}")))?;
            kernel.refuse_a_short_uniform_fill(binding, bytes.len())?;
            Ok(UniformBufferFill { binding, bytes })
        })
        .collect()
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
                &prepared.sampler_choices,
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

/// Draw a batch of offscreen passes: every draw resolved and checked, then all
/// of them recorded into one command buffer and submitted once, answered once
/// the queue has it. A single draw is a batch of one. The exception is a
/// surface imported from another process in a layout other than UNDEFINED:
/// resolving it takes ownership of it from the other queue family, which adds
/// one submission and one wait before the batch's own.
///
/// The reply carries the batch's number and the GPU times of the helper's
/// earlier batches found complete since its last reply that drew. A batch
/// whose frame is past the project's budget of frames in flight is dropped
/// whole, and its reply says so; the GPU times wait for the next. An earlier
/// batch found failed on the GPU, or still running past the longest a batch's
/// submission may run, fails the node, and this batch is refused naming it.
///
/// Every refusal — a decode, an unknown kernel, a binding that does not match
/// the shaders, a surface this graph cannot resolve, geometry out of bounds,
/// one kernel drawn in more passes than its descriptor ring holds slots —
/// raises before the recording opens or aborts it, so a batch either runs
/// whole or submits nothing.
pub(in super::super) fn handle_run_graphics_draw_batch(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestRunGraphicsDrawBatch,
) -> EscalateResponse {
    match draw_the_graphics_batch(sandbox.host_inner(), registry, &req) {
        Ok(GraphicsBatchAnswered::Drawn(GraphicsBatchDrawn {
            texture_layouts_after_the_run,
            binding_resolution,
            times,
            batch_number,
        })) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            texture_layouts_after_the_run: Some(texture_layouts_after_the_run),
            batch_number: Some(batch_number),
            gpu_times_of_completed_batches: Some(
                registry
                    .graphics_batches_of_the_helper()
                    .take_the_gpu_times_for_a_reply(),
            ),
            cpu_ms_through_the_submit: Some(milliseconds_of(times.cpu_time_until_the_submit)),
            gpu_wait_ms: Some(milliseconds_of(times.gpu_wait)),
            binding_resolution_ms: Some(milliseconds_of(binding_resolution)),
            ..Default::default()
        }),
        Ok(GraphicsBatchAnswered::DroppedAtTheFramesInFlightBudget { batch_number }) => {
            EscalateResponse::Ok(EscalateResponseOk {
                request_id: rid,
                batch_number: Some(batch_number),
                dropped_at_the_frames_in_flight_budget: Some(true),
                ..Default::default()
            })
        }
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("run_graphics_draw_batch failed: {e}"),
        }),
    }
}

/// How a batch was answered: drawn, or dropped before anything of it was
/// submitted.
enum GraphicsBatchAnswered {
    Drawn(GraphicsBatchDrawn),
    DroppedAtTheFramesInFlightBudget { batch_number: u64 },
}

/// What a batch drawn hands back: the layout each surface it names landed in,
/// how long it took on the CPU and waited on the GPU, and its number.
struct GraphicsBatchDrawn {
    texture_layouts_after_the_run: Vec<EscalateResponseTextureLayoutAfterTheRun>,
    /// The CPU's time resolving the batch before it was recorded.
    binding_resolution: std::time::Duration,
    times: crate::core::context::GraphicsBatchTimes,
    batch_number: u64,
}

/// Everything a batch of graphics draws reads on the GPU, held until its
/// submission completes.
#[allow(
    dead_code,
    reason = "held only so its textures and buffers outlive the GPU's reads of them"
)]
struct WhatAGraphicsBatchReads {
    passes: Vec<LoweredPassNamed>,
    bound: PassListBoundForOneSubmission,
    textures_resolved: TexturesResolvedOnce,
}

/// Resolve every copy and draw of the batch into one pass list, the copies
/// before the draws at its front and those after at its back, lower it,
/// record it as one submission, and publish the layout each surface it names
/// landed in once it is submitted, so a refused batch leaves the published
/// layouts as they arrived. The reply names, for each surface the batch writes
/// with a `produce_done` timeline, the value its submission signals there,
/// which a reader on another device waits for.
///
/// The helper's geometry buffers are held from the first draw's check through
/// the submit, and the submission is noted as one reading them, which a refill
/// waits for. They are taken before the context's lock over batches of graphics
/// draws, and nothing takes that lock before a geometry hold, so the order
/// cannot deadlock. The lock over the helper's batches is taken alone, before
/// the geometry hold, and after it is let go, never around either lock. What
/// the batch reads is handed to it once submitted, and held until its
/// submission completes; the frame it is counted in is reserved before it
/// resolves anything, and let go of unless it is submitted.
fn draw_the_graphics_batch(
    host_gpu_context: &crate::core::context::GpuContext,
    registry: &EscalateHandleRegistry,
    req: &EscalateRequestRunGraphicsDrawBatch,
) -> crate::core::error::Result<GraphicsBatchAnswered> {
    use crate::core::error::Error;

    registry.read_the_completion_of_each_graphics_batch_handed_off(host_gpu_context)?;
    let (numbered, admission) = {
        let mut graphics_batches = registry.graphics_batches_of_the_helper();
        let numbered = graphics_batches.number_the_next_batch(req.frame_number);
        (numbered, graphics_batches.admit(host_gpu_context, numbered))
    };
    let frame_reservation = match admission
        .inspect_err(|gpu_failure| registry.fail_the_node(gpu_failure.to_string()))?
    {
        GraphicsBatchAdmission::Admitted(frame_reservation) => frame_reservation,
        GraphicsBatchAdmission::DroppedAtTheFramesInFlightBudget { frames_in_flight } => {
            tracing::debug!(
                batch_number = numbered.batch_number,
                frames_in_flight,
                frames_the_project_dropped = host_gpu_context
                    .graphics_frames_in_flight_budget()
                    .frames_dropped(),
                "a batch of graphics draws is dropped: its frame is past the project's budget"
            );
            return Ok(GraphicsBatchAnswered::DroppedAtTheFramesInFlightBudget {
                batch_number: numbered.batch_number,
            });
        }
    };
    let resolution_started = std::time::Instant::now();
    let mut geometry_buffers = registry.hold_the_geometry_buffers();
    let mut bound = PassListBoundForOneSubmission::default();
    let mut textures_resolved = TexturesResolvedOnce::default();
    // Every copy is resolved before any draw, so a copy's refusal is the
    // batch's whatever the draws hold.
    let copies_before = resolve_the_batchs_copies(
        host_gpu_context,
        &mut textures_resolved,
        &req.copies_before_the_draws,
        "before this batch's draws",
    )?;
    let copies_after = resolve_the_batchs_copies(
        host_gpu_context,
        &mut textures_resolved,
        &req.copies_after_the_draws,
        "after this batch's draws",
    )?;
    for (name, copy) in copies_before {
        declare_a_copy(&mut bound, name, copy)?;
    }
    for (index, draw) in req.draws.iter().enumerate() {
        // A batch's only draw is named by nothing, so its refusals name no
        // draw of a batch its caller never wrote.
        let name = if req.draws.len() == 1 {
            String::new()
        } else {
            format!("draw {index} of this batch")
        };
        let in_this_batch = |e: Error| {
            if name.is_empty() {
                e
            } else {
                Error::GpuError(format!("{name}: {e}"))
            }
        };
        let declared = declare_one_graphics_draw(
            host_gpu_context,
            registry,
            geometry_buffers.index_bytes_kept_on_the_host(),
            draw,
            &name,
            &mut textures_resolved,
            &mut bound,
        )
        .map_err(in_this_batch)?;
        bound.push(declared)?;
    }
    for (name, copy) in copies_after {
        declare_a_copy(&mut bound, name, copy)?;
    }
    let passes = host_gpu_context.lower_the_pass_list(&bound)?;
    let binding_resolution = resolution_started.elapsed();
    let in_flight = host_gpu_context.submit_the_lowered_passes(&passes)?;
    if let Some(submission) = in_flight.submission() {
        if let Some(frame_reservation) = frame_reservation {
            frame_reservation.note_the_submission(submission);
        }
        if passes
            .iter()
            .any(|named| named.pass.reads_geometry_buffers())
        {
            geometry_buffers.read_by(submission);
        }
    }
    drop(geometry_buffers);
    let texture_layouts_after_the_run = publish_bound_surface_layouts_to_surface_share(
        host_gpu_context.surface_store(),
        &bound.textures_left_in_a_layout_to_publish(),
        |registration| in_flight.completion_value_signaled_for(registration),
    );
    in_flight.hold_until_its_submission_completes(Box::new(WhatAGraphicsBatchReads {
        passes,
        bound,
        textures_resolved,
    }));
    let times = match host_gpu_context.hand_off_the_graphics_batch(in_flight)? {
        GraphicsBatchHandedOff::AtItsSubmit { times, in_flight } => {
            registry
                .graphics_batches_of_the_helper()
                .keep_until_it_completes(numbered.batch_number, in_flight);
            times
        }
        GraphicsBatchHandedOff::OnceItsSubmissionCompleted { times, gpu_times } => {
            // Every batch handed off before this one went to the one queue
            // ahead of it, so has completed too: read them first, so their
            // GPU times are carried with this batch's rather than after them.
            registry.read_the_completion_of_each_graphics_batch_handed_off(host_gpu_context)?;
            registry
                .graphics_batches_of_the_helper()
                .keep_for_the_next_reply(numbered.batch_number, gpu_times);
            times
        }
    };
    Ok(GraphicsBatchAnswered::Drawn(GraphicsBatchDrawn {
        texture_layouts_after_the_run,
        binding_resolution,
        times,
        batch_number: numbered.batch_number,
    }))
}

/// Resolve each of `copies`, its textures through `textures_resolved`, which
/// the batch's draws resolve theirs through too, each with the name its pass
/// is refused under; a refusal names the copy and `where_` it runs.
fn resolve_the_batchs_copies(
    host_gpu_context: &crate::core::context::GpuContext,
    textures_resolved: &mut TexturesResolvedOnce,
    copies: &[EscalateRequestGraphicsBatchCopy],
    where_: &str,
) -> crate::core::error::Result<Vec<(String, ResolvedSurfaceCopy)>> {
    let mut resolved_copies = Vec::with_capacity(copies.len());
    for (index, copy) in copies.iter().enumerate() {
        let name = format!("copy {index} {where_}");
        let in_this_batch = |e: crate::core::error::Error| {
            crate::core::error::Error::GpuError(format!("{name}: {e}"))
        };
        let mut resolved = host_gpu_context
            .resolve_a_surface_copy(&copy.source_surface_id, &copy.destination_surface_id)
            .map_err(in_this_batch)?;
        resolved
            .share_texture_registrations(|surface_id| {
                textures_resolved.resolve(host_gpu_context, surface_id)
            })
            .map_err(in_this_batch)?;
        resolved_copies.push((name, resolved));
    }
    Ok(resolved_copies)
}

/// Declare `copy` as the copy pass `name` of `bound`'s list, each side bound
/// to the backing it resolved to.
fn declare_a_copy(
    bound: &mut PassListBoundForOneSubmission,
    name: String,
    copy: ResolvedSurfaceCopy,
) -> crate::core::error::Result<()> {
    let [source, destination] = copy.into_surface_ids_and_backings();
    let mut side = |(surface_id, backing): (String, ResolvedSurfaceBacking), usage| {
        let resource = bound.resource_of_the_surface(&surface_id, backing.into());
        ResourceAccess::of(resource, usage, PassStages::TRANSFER)
    };
    let accesses = vec![
        side(source, AccessUsage::TransferSource),
        side(destination, AccessUsage::TransferDestination),
    ];
    bound.push(PassDeclaration {
        name,
        kind: PassKind::Copy,
        accesses,
    })?;
    Ok(())
}

/// The pipeline stages a graphics binding's stage flags name.
fn pass_stages_of(stages: crate::core::rhi::GraphicsShaderStageFlags) -> PassStages {
    use crate::core::rhi::GraphicsShaderStageFlags;
    let mut pass_stages = PassStages::NONE;
    if stages.contains(GraphicsShaderStageFlags::VERTEX) {
        pass_stages = pass_stages | PassStages::VERTEX_SHADER;
    }
    if stages.contains(GraphicsShaderStageFlags::FRAGMENT) {
        pass_stages = pass_stages | PassStages::FRAGMENT_SHADER;
    }
    pass_stages
}

/// Every mip level of every layer a draw renders into of `texture`, which a
/// sampled read reads.
fn every_subresource_of(texture: &crate::core::rhi::Texture) -> SubresourceRange {
    SubresourceRange {
        mip_levels: 0..texture.mip_level_count(),
        array_layers: 0..texture.shape().drawable_layer_count(),
    }
}

/// Resolve one draw of a batch, its kernel, every named binding, its geometry
/// checked against the kernel's vertex input and its attachments, into the
/// raster pass `name` of `bound`'s list, each surface it names bound in the
/// list's table. Textures resolve through `textures_resolved`, shared by the
/// whole batch, so a surface two draws name is one image the recording can
/// track.
///
/// Nothing is staged on the kernel here: each draw stages its own bindings
/// as the list is lowered.
fn declare_one_graphics_draw(
    host_gpu_context: &crate::core::context::GpuContext,
    registry: &EscalateHandleRegistry,
    index_bytes_kept_on_the_host: &mut IndexBytesKeptOnTheHost,
    req: &EscalateRequestRunGraphicsDraw,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> crate::core::error::Result<PassDeclaration> {
    use crate::core::error::Error;
    use crate::core::rhi::{DrawCall, DrawIndexedCall, ScissorRect, Viewport};

    if req.keep_color_targets.len() != req.color_target_uuids.len() {
        return Err(Error::GpuError(format!(
            "keep_color_targets has {} entries for {} color targets; it says, for each target in \
             order, whether the draw keeps what it holds",
            req.keep_color_targets.len(),
            req.color_target_uuids.len()
        )));
    }
    if !req.color_target_mip_levels.is_empty()
        && req.color_target_mip_levels.len() != req.color_target_uuids.len()
    {
        return Err(Error::GpuError(format!(
            "color_target_mip_levels has {} entries for {} color targets; it names, for each \
             target in order, the mip level drawn into, or is empty to draw every level 0",
            req.color_target_mip_levels.len(),
            req.color_target_uuids.len()
        )));
    }
    if !req.color_target_array_layers.is_empty()
        && req.color_target_array_layers.len() != req.color_target_uuids.len()
    {
        return Err(Error::GpuError(format!(
            "color_target_array_layers has {} entries for {} color targets; it names, for each \
             target in order, the cube face drawn into, or is empty to draw every layer 0",
            req.color_target_array_layers.len(),
            req.color_target_uuids.len()
        )));
    }
    for (field, entries) in [
        ("color_target_mip_levels", &req.color_target_mip_levels),
        ("color_target_array_layers", &req.color_target_array_layers),
    ] {
        if let Some(index) = entries.iter().position(|entry| *entry == u32::MAX) {
            return Err(Error::GpuError(format!(
                "{field} names {} for color target {index}, which no texture holds",
                u32::MAX
            )));
        }
    }
    if req.keep_depth_target && req.depth_target_uuid.is_none() {
        return Err(Error::GpuError(
            "keep_depth_target is set and the draw names no depth target to keep".to_string(),
        ));
    }
    let push_constants = decode_hex(&req.push_constants_hex)
        .map_err(|e| Error::GpuError(format!("push_constants_hex decode: {e}")))?;
    let kernel = host_gpu_context
        .graphics_kernel_by_id(&req.kernel_id)
        .ok_or_else(|| {
            Error::GpuError(format!("no kernel registered under id {:?}", req.kernel_id))
        })?;
    bound.bind_the_kernel(&req.kernel_id, || {
        BoundKernel::Graphics(Arc::clone(&kernel))
    });

    let declared_specs = kernel.bindings();
    let uniform_buffers =
        uniform_buffers_of_one_draw(&kernel, &declared_specs, &req.uniform_buffers)?;
    // A uniform buffer is filled from the draw's own bytes, so the surface
    // planner neither asks for one nor resolves one.
    let declared: Vec<DeclaredKernelBindingUnderPlanning<'_>> = declared_specs
        .iter()
        .filter(|spec| spec.kind != crate::core::rhi::GraphicsBindingKind::UniformBuffer)
        .map(|spec| DeclaredKernelBindingUnderPlanning {
            binding_slot: spec.binding,
            name: spec.name.as_deref(),
            kind_wire_name: graphics_binding_kind_to_wire(spec.kind).wire_name(),
            surface_bound_kind: surface_bound_graphics_binding_kind(spec.kind),
            count: spec.count,
        })
        .collect();
    let supplied: Vec<SuppliedKernelBindingUnderPlanning<'_>> = req
        .bindings
        .iter()
        .map(|wire| SuppliedKernelBindingUnderPlanning {
            name: wire.name.as_str(),
            target_id: wire.surface_uuid.as_str(),
            kind_wire_name: wire.kind.wire_name(),
            element: wire.element,
        })
        .collect();
    let planned = plan_supplied_surface_bound_kernel_bindings("draw", &supplied, &declared)?;
    let geometry = resolve_and_check_the_geometry_of_one_draw(
        registry,
        index_bytes_kept_on_the_host,
        kernel.vertex_input(),
        req,
    )?;
    let bound_inputs = resolve_planned_surface_bound_kernel_bindings(
        host_gpu_context,
        planned,
        textures_resolved,
    )?;

    // A binding reading the very image this draw renders into would sample
    // pixels the pass is writing, or has discarded on entry when it clears
    // the target. One image named as two targets would take two outputs at
    // once. A target carrying no image is its own error, raised where the
    // attachment is recorded.
    let mut target_images = Vec::new();
    let mut resolve_attachment_target = |surface_id: &str, role: &str| {
        let registration = textures_resolved
            .resolve(host_gpu_context, surface_id)
            .map_err(|e| {
                Error::GpuError(format!(
                    "{role} {surface_id:?} is not something this graph can resolve to a \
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
                "binding `{}` (surface {:?}) and {role} {surface_id:?} name one texture; \
                 a pass cannot sample a texture it is drawing into",
                clashing.name, clashing.target_id
            )));
        }
        if let Some(target_image) = registration.texture().vulkan_inner().image() {
            if let Some((_, earlier_role)) = target_images
                .iter()
                .find(|(image, _)| *image == target_image)
            {
                return Err(Error::GpuError(format!(
                    "{role} {surface_id:?} is also this draw's {earlier_role}; each \
                     target takes its own output, so a draw names a texture as one target only"
                )));
            }
            target_images.push((target_image, role.to_string()));
        }
        Ok(registration)
    };
    let mut color_targets = Vec::with_capacity(req.color_target_uuids.len());
    for (index, surface_id) in req.color_target_uuids.iter().enumerate() {
        color_targets.push(resolve_attachment_target(
            surface_id,
            &format!("color target {index}"),
        )?);
    }
    let depth_target = req
        .depth_target_uuid
        .as_deref()
        .map(|surface_id| resolve_attachment_target(surface_id, "depth target"))
        .transpose()?;

    let mut accesses = Vec::new();
    for input in &bound_inputs {
        let stages = declared_specs
            .iter()
            .find(|spec| spec.binding == input.binding_slot)
            .map_or(PassStages::NONE, |spec| pass_stages_of(spec.stages));
        let (resource, usage, subresources) = match &input.surface_bound_resource {
            SurfaceBoundKernelBindingResource::SampledTexture(registration) => (
                bound.resource_of_the_surface(
                    input.target_id,
                    BoundResource::Texture(registration.clone()),
                ),
                AccessUsage::SampledRead {
                    binding: input.binding_slot,
                    element: input.element,
                },
                every_subresource_of(registration.texture()),
            ),
            SurfaceBoundKernelBindingResource::StorageImage(registration) => (
                bound.resource_of_the_surface(
                    input.target_id,
                    BoundResource::Texture(registration.clone()),
                ),
                AccessUsage::StorageImage {
                    binding: input.binding_slot,
                    access: StorageAccess::ReadWrite,
                },
                SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: 0..registration.texture().shape().drawable_layer_count(),
                },
            ),
            SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => (
                bound.resource_of_the_surface(
                    input.target_id,
                    BoundResource::StorageBuffer(buffer.clone()),
                ),
                AccessUsage::StorageBuffer {
                    binding: input.binding_slot,
                    access: StorageAccess::ReadWrite,
                },
                SubresourceRange::FIRST_LEVEL_OF_THE_FIRST_LAYER,
            ),
        };
        accesses.push(ResourceAccess::of(resource, usage, stages).of_subresources(subresources));
    }
    for vertex_buffer in &geometry.vertex_buffers {
        let resource = bound.resource_of_the_surface(
            vertex_buffer.surface_id,
            BoundResource::GeometryBuffer(vertex_buffer.buffer.clone()),
        );
        accesses.push(ResourceAccess::of(
            resource,
            AccessUsage::VertexBuffer {
                binding: vertex_buffer.binding,
                byte_offset: vertex_buffer.offset,
            },
            PassStages::VERTEX_INPUT,
        ));
    }
    if let Some(index_buffer) = &geometry.index_buffer {
        let resource = bound.resource_of_the_surface(
            index_buffer.surface_id,
            BoundResource::GeometryBuffer(index_buffer.buffer.clone()),
        );
        accesses.push(ResourceAccess::of(
            resource,
            AccessUsage::IndexBuffer {
                byte_offset: index_buffer.offset,
                index_type: index_buffer.index_type,
            },
            PassStages::VERTEX_INPUT,
        ));
    }
    for (index, ((surface_id, registration), keeps_what_it_holds)) in req
        .color_target_uuids
        .iter()
        .zip(&color_targets)
        .zip(&req.keep_color_targets)
        .enumerate()
    {
        let resource =
            bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
        let load = if *keeps_what_it_holds {
            LoadOp::Load
        } else {
            LoadOp::Clear(ClearValue::Color([0.0; 4]))
        };
        let location = u32::try_from(index).map_err(|_| {
            Error::GpuError("a draw names more color targets than a u32 counts".to_string())
        })?;
        accesses.push(
            ResourceAccess::target(resource, AccessUsage::ColorTarget { location }, load)
                .of_subresources(SubresourceRange::level_of_layer(
                    req.color_target_mip_levels.get(index).copied().unwrap_or(0),
                    req.color_target_array_layers
                        .get(index)
                        .copied()
                        .unwrap_or(0),
                )),
        );
    }
    if let (Some(surface_id), Some(registration)) = (&req.depth_target_uuid, &depth_target) {
        let resource =
            bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
        // A kernel with no depth test refuses the target as it records.
        let load = if req.keep_depth_target {
            LoadOp::Load
        } else {
            LoadOp::Clear(ClearValue::Depth(
                kernel
                    .depth_stencil()
                    .depth_a_never_written_target_clears_to(),
            ))
        };
        accesses.push(ResourceAccess::target(
            resource,
            AccessUsage::DepthTarget,
            load,
        ));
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
        EscalateRequestRunGraphicsDrawDrawKind::Draw => RasterDraw::Draw(DrawCall {
            vertex_count: req.draw.vertex_count,
            instance_count: req.draw.instance_count,
            first_vertex: req.draw.first_vertex,
            first_instance: req.draw.first_instance,
            viewport,
            scissor,
        }),
        EscalateRequestRunGraphicsDrawDrawKind::DrawIndexed => {
            RasterDraw::DrawIndexed(DrawIndexedCall {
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
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Raster(RasterPass {
            kernel: DeclaredKernel {
                kernel_id: req.kernel_id.clone(),
                interface: Arc::new(KernelInterface::of_graphics_kernel_bindings(
                    &declared_specs,
                )),
            },
            draw,
            extent: (req.extent_width, req.extent_height),
            push_constants,
            uniform_buffers,
        }),
        accesses,
    })
}
