// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::compute::declare_one_dispatch;
use super::super::graphics::{PassListAdmission, declare_one_graphics_draw};
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::milliseconds_of;
use super::super::surface_bound_kernel_binding::{
    TexturesResolvedOnce, publish_bound_surface_layouts_to_surface_share,
};
use super::resources_of_a_list::{
    FramePickedForAnExport, ResourcesOfAListResolved, resolve_the_resources_of_a_list,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestPass, EscalateRequestRunPasses,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseExportedFrame, EscalateResponseGpuPoolSlotFrame,
    EscalateResponseOk, EscalateResponseTextureLayoutAfterTheRun,
};
use crate::core::context::pass_declaration::{
    AccessUsage, PassDeclaration, PassKind, PassStages, ResourceAccess, SubresourceRange,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{
    BoundResource, GpuContextLimitedAccess, LoweredPassNamed, PassListBoundForOneSubmission,
    PassListHandedOff,
};
use crate::core::error::{Error, Result};

/// Record a list of passes, each a draw, a dispatch, a copy or a mip-chain
/// fill, in the order it names them: every pass resolved and checked, then all
/// of them recorded into one command buffer and submitted once. A list
/// holding a draw is answered once the queue has it; any other once its work
/// is done, so the writes of its dispatches, copies and mip-chain fills are
/// visible to its caller when the reply arrives.
///
/// The reply carries the list's number and the GPU times, pass by pass and by
/// name, of the helper's earlier lists found complete since its last reply
/// that carried them. A list whose frame is past the project's budget of
/// frames in flight is dropped whole, and its reply says so; the GPU times
/// wait for the next. An earlier list found failed on the GPU, or still
/// running past the longest a submission may run, fails the node, and this
/// list is refused naming it.
///
/// Every refusal, a decode, an unknown kernel, a binding that does not match
/// the shaders, a surface this graph cannot resolve, geometry out of bounds, a
/// kernel run past its ring, raises before the recording opens or aborts it,
/// so a list either runs whole or submits nothing.
pub(in super::super) fn handle_run_passes(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestRunPasses,
) -> EscalateResponse {
    match run_the_pass_list(sandbox, registry, &req) {
        Ok(PassListAnswered::Run(PassListRun {
            texture_layouts_after_the_run,
            exported_frames,
            binding_resolution,
            times,
            batch_number,
        })) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            texture_layouts_after_the_run: Some(texture_layouts_after_the_run),
            exported_frames: (!exported_frames.is_empty()).then_some(exported_frames),
            batch_number: Some(batch_number),
            gpu_times_of_completed_batches: Some(
                registry
                    .pass_lists_of_the_helper()
                    .take_the_gpu_times_for_a_reply(),
            ),
            cpu_ms_through_the_submit: Some(milliseconds_of(times.cpu_time_until_the_submit)),
            gpu_wait_ms: Some(milliseconds_of(times.gpu_wait)),
            binding_resolution_ms: Some(milliseconds_of(binding_resolution)),
            ..Default::default()
        }),
        Ok(PassListAnswered::DroppedAtTheFramesInFlightBudget { batch_number }) => {
            EscalateResponse::Ok(EscalateResponseOk {
                request_id: rid,
                batch_number: Some(batch_number),
                dropped_at_the_frames_in_flight_budget: Some(true),
                ..Default::default()
            })
        }
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("run_passes failed: {e}"),
        }),
    }
}

/// How a list was answered: run, or dropped before anything of it was
/// submitted.
enum PassListAnswered {
    Run(PassListRun),
    DroppedAtTheFramesInFlightBudget { batch_number: u64 },
}

/// What a list run hands back: the layout each surface it names landed in,
/// how long it took on the CPU and waited on the GPU, and its number.
struct PassListRun {
    texture_layouts_after_the_run: Vec<EscalateResponseTextureLayoutAfterTheRun>,
    /// The frame published for each texture the list exports.
    exported_frames: Vec<EscalateResponseExportedFrame>,
    /// The CPU's time resolving the list before it was recorded.
    binding_resolution: std::time::Duration,
    times: crate::core::context::PassListTimes,
    batch_number: u64,
}

/// Everything a pass list reads on the GPU, held until its submission
/// completes.
#[allow(
    dead_code,
    reason = "held only so its textures and buffers outlive the GPU's reads of them"
)]
struct WhatAPassListReads {
    passes: Vec<LoweredPassNamed>,
    bound: PassListBoundForOneSubmission,
    textures_resolved: TexturesResolvedOnce,
}

/// The name a pass is refused under and reports its GPU time by: the one the
/// helper gave it, else `kind N of this batch` for the Nth pass of its kind,
/// or nothing for a list of this one pass, whose caller wrote no list.
fn name_of_the_pass(given: Option<&str>, kind: &str, of_its_kind: usize, passes: usize) -> String {
    match given {
        Some(name) => name.to_owned(),
        None if passes == 1 => String::new(),
        None => format!("{kind} {of_its_kind} of this batch"),
    }
}

/// `refusal`, prefixed by `name` where it is not empty.
fn refused_in(name: &str, refusal: Error) -> Error {
    if name.is_empty() {
        refusal
    } else {
        Error::GpuError(format!("{name}: {refusal}"))
    }
}

/// Resolve every pass of the list into one pass list in its order, lower it,
/// record it as one submission, and publish the layout each surface it names
/// landed in once it is submitted, so a refused list leaves the published
/// layouts as they arrived. The reply names, for each surface the list writes
/// with a `produce_done` timeline, the value its submission signals there,
/// which a reader on another device waits for.
///
/// The helper's geometry buffers are held, when the list draws, from the
/// first draw's check through the submit, and the submission is noted as one
/// reading them, which a refill waits for. They are taken before the
/// context's lock over pass lists, and nothing takes that lock before a
/// geometry hold, so the order cannot deadlock. The lock over the helper's
/// lists is taken alone, before the geometry hold, and after it is let go,
/// never around either lock. What the list reads is handed to it once
/// submitted, and held until its submission completes; the frame it is
/// counted in is reserved before it resolves anything, and let go of unless
/// it is submitted.
fn run_the_pass_list(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    req: &EscalateRequestRunPasses,
) -> Result<PassListAnswered> {
    let host_gpu_context = sandbox.host_inner();
    registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;
    let (numbered, admission) = {
        let mut pass_lists = registry.pass_lists_of_the_helper();
        let numbered = pass_lists.number_the_next_batch(req.frame_number);
        (numbered, pass_lists.admit(host_gpu_context, numbered))
    };
    let frame_reservation = match admission
        .inspect_err(|gpu_failure| registry.fail_the_node(gpu_failure.to_string()))?
    {
        PassListAdmission::Admitted(frame_reservation) => frame_reservation,
        PassListAdmission::DroppedAtTheFramesInFlightBudget { frames_in_flight } => {
            tracing::debug!(
                batch_number = numbered.batch_number,
                frames_in_flight,
                frames_the_project_dropped = host_gpu_context
                    .graphics_frames_in_flight_budget()
                    .frames_dropped(),
                "a pass list is dropped: its frame is past the project's budget"
            );
            return Ok(PassListAnswered::DroppedAtTheFramesInFlightBudget {
                batch_number: numbered.batch_number,
            });
        }
    };
    let resolution_started = std::time::Instant::now();
    let resources = match resolve_the_resources_of_a_list(sandbox, registry, &req.resources)? {
        ResourcesOfAListResolved::Resolved(resources) => resources,
        ResourcesOfAListResolved::EveryOutputSlotHeld { output_pool_key } => {
            tracing::debug!(
                batch_number = numbered.batch_number,
                output_pool_key,
                "a pass list is dropped: every slot of a node output pool it exports through \
                 is held"
            );
            return Ok(PassListAnswered::DroppedAtTheFramesInFlightBudget {
                batch_number: numbered.batch_number,
            });
        }
    };
    let draws = req
        .passes
        .iter()
        .any(|pass| matches!(pass, EscalateRequestPass::Draw(_)));
    let mut geometry_buffers = draws.then(|| registry.hold_the_geometry_buffers());
    let mut bound = PassListBoundForOneSubmission::default();
    for (surface_id, held) in resources.held_by_the_engine {
        bound.hold_the_surface(surface_id, held);
    }
    let mut textures_resolved = TexturesResolvedOnce::default();
    let surface_id_of = |resource: u32| -> Result<&str> {
        resources
            .surface_ids
            .get(resource as usize)
            .map(String::as_str)
            .ok_or_else(|| {
                Error::GpuError(format!(
                    "resource {resource} is not in the list's resources, which hold {}",
                    req.resources.len()
                ))
            })
    };
    let mut passes_of_each_kind: std::collections::HashMap<&'static str, usize> =
        std::collections::HashMap::new();
    for pass in &req.passes {
        let (kind, given_name) = pass.kind_and_given_name();
        let earlier_passes_of_its_kind = passes_of_each_kind.entry(kind).or_insert(0);
        let name = name_of_the_pass(
            given_name,
            kind,
            *earlier_passes_of_its_kind,
            req.passes.len(),
        );
        *earlier_passes_of_its_kind += 1;
        let declared = match pass {
            EscalateRequestPass::Draw(draw) => declare_one_graphics_draw(
                host_gpu_context,
                registry,
                geometry_buffers
                    .as_mut()
                    .expect("a list that draws holds the geometry buffers")
                    .index_bytes_kept_on_the_host(),
                draw,
                &surface_id_of,
                &name,
                &mut textures_resolved,
                &mut bound,
            ),
            EscalateRequestPass::Dispatch(dispatch) => declare_one_dispatch(
                host_gpu_context,
                dispatch,
                &surface_id_of,
                &name,
                &mut textures_resolved,
                &mut bound,
            ),
            EscalateRequestPass::Copy(copy) => surface_id_of(copy.source).and_then(|source| {
                declare_a_copy(
                    host_gpu_context,
                    source,
                    surface_id_of(copy.destination)?,
                    &name,
                    &mut textures_resolved,
                    &mut bound,
                )
            }),
            EscalateRequestPass::FillMipChain(fill) => {
                surface_id_of(fill.resource).and_then(|surface_id| {
                    declare_a_mip_chain_fill(
                        host_gpu_context,
                        surface_id,
                        &name,
                        &mut textures_resolved,
                        &mut bound,
                    )
                })
            }
        }
        .map_err(|refusal| refused_in(&name, refusal))?;
        bound.push(declared)?;
    }
    let passes = host_gpu_context.lower_the_pass_list(&bound)?;
    let binding_resolution = resolution_started.elapsed();
    let in_flight = host_gpu_context.submit_the_lowered_passes(&passes)?;
    if let Some(submission) = in_flight.submission() {
        if let Some(frame_reservation) = frame_reservation {
            frame_reservation.note_the_submission(submission);
        }
        if let Some(geometry_buffers) = geometry_buffers.as_mut()
            && passes
                .iter()
                .any(|named| named.pass.reads_geometry_buffers())
        {
            geometry_buffers.read_by(submission);
        }
    }
    drop(geometry_buffers);
    {
        // Flipped once the frame writing it is submitted: the next frame
        // reads what this one wrote.
        let mut held_for_the_helper = registry.locked_one_off_acquisitions_held_for_the_helper();
        for history in bound.temporal_histories() {
            held_for_the_helper.flip_the_temporal_history(history);
        }
    }
    // Published once the queue accepted the submission and before any wait on
    // it: a list whose wait then fails or runs out still leaves the store
    // naming the layouts its submission leaves, and answers the failure; a
    // refused recording returned above and publishes nothing.
    let texture_layouts_after_the_run = publish_bound_surface_layouts_to_surface_share(
        host_gpu_context.surface_store(),
        &bound.textures_left_in_a_layout_to_publish(),
        |registration| in_flight.completion_value_signaled_for(registration),
    );
    let exported_frames = exported_frames_of(
        resources.frames_picked_for_its_exports,
        &texture_layouts_after_the_run,
    );
    in_flight.hold_until_its_submission_completes(Box::new(WhatAPassListReads {
        passes,
        bound,
        textures_resolved,
    }));
    // A list that draws is handed to its readers at its submit where its
    // pictures carry their completion; any other is answered once its work is
    // done, so its caller reads what it wrote as soon as the reply arrives.
    let handed_off = if draws {
        host_gpu_context.hand_off_the_pass_list(in_flight)?
    } else {
        let (times, gpu_times) = host_gpu_context.wait_for_the_pass_list(in_flight)?;
        PassListHandedOff::OnceItsSubmissionCompleted { times, gpu_times }
    };
    let times = match handed_off {
        PassListHandedOff::AtItsSubmit { times, in_flight } => {
            registry
                .pass_lists_of_the_helper()
                .keep_until_it_completes(numbered.batch_number, in_flight);
            times
        }
        PassListHandedOff::OnceItsSubmissionCompleted { times, gpu_times } => {
            // Every list handed off before this one went to the one queue
            // ahead of it, so has completed too: read them first, so their
            // GPU times are carried with this list's rather than after them.
            registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;
            registry
                .pass_lists_of_the_helper()
                .keep_for_the_next_reply(numbered.batch_number, gpu_times);
            times
        }
    };
    Ok(PassListAnswered::Run(PassListRun {
        texture_layouts_after_the_run,
        exported_frames,
        binding_resolution,
        times,
        batch_number: numbered.batch_number,
    }))
}

/// The frame published for each texture a list exports, each with the value
/// its submission signals on the frame's `produce_done` timeline, as the
/// layouts it left say.
fn exported_frames_of(
    frames_picked: Vec<FramePickedForAnExport>,
    texture_layouts_after_the_run: &[EscalateResponseTextureLayoutAfterTheRun],
) -> Vec<EscalateResponseExportedFrame> {
    frames_picked
        .into_iter()
        .map(
            |FramePickedForAnExport {
                 resource,
                 published,
             }| {
                let timeline_value = texture_layouts_after_the_run
                    .iter()
                    .find(|layout| layout.surface_id == published.published_frame_id)
                    .and_then(|layout| layout.timeline_value.clone());
                EscalateResponseExportedFrame {
                    resource,
                    handle_id: published.published_frame_id,
                    gpu_pool_slot_frame: published
                        .gpu_pool_slot_frame
                        .map(EscalateResponseGpuPoolSlotFrame::of_the_body),
                    timeline_value,
                }
            },
        )
        .collect()
}

/// Resolve a copy of `source_surface_id` into `destination_surface_id`, each
/// texture through `textures_resolved`, which the list's other passes resolve
/// theirs through too, and declare it as the copy pass `name` of `bound`'s
/// list, each side bound to the backing it resolved to.
fn declare_a_copy(
    host_gpu_context: &crate::core::context::GpuContext,
    source_surface_id: &str,
    destination_surface_id: &str,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> Result<PassDeclaration> {
    let mut copy =
        host_gpu_context.resolve_a_surface_copy(source_surface_id, destination_surface_id)?;
    copy.share_texture_registrations(|surface_id| {
        textures_resolved.resolve(host_gpu_context, surface_id)
    })?;
    let [source, destination] = copy.into_surface_ids_and_backings();
    let mut side = |(surface_id, backing): (String, ResolvedSurfaceBacking), usage| {
        let resource = bound.resource_of_the_surface(&surface_id, backing.into());
        ResourceAccess::of(resource, usage, PassStages::TRANSFER)
    };
    let accesses = vec![
        side(source, AccessUsage::TransferSource),
        side(destination, AccessUsage::TransferDestination),
    ];
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Copy,
        accesses,
    })
}

/// Resolve the texture `surface_id` names through `textures_resolved` and
/// declare the fill of its mip chain from level 0, in every layer, as the
/// mip-chain fill pass `name` of `bound`'s list; refused for a texture of one
/// level, which holds no chain to fill.
fn declare_a_mip_chain_fill(
    host_gpu_context: &crate::core::context::GpuContext,
    surface_id: &str,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> Result<PassDeclaration> {
    let registration = textures_resolved.resolve(host_gpu_context, surface_id)?;
    let texture = registration.texture();
    let mip_level_count = texture.mip_level_count();
    if mip_level_count < 2 {
        return Err(Error::GpuError(format!(
            "surface {surface_id} has one mip level, so it has no chain to fill; acquire it \
             with a mip_level_count above 1"
        )));
    }
    let every_layer = 0..texture.shape().drawable_layer_count();
    let resource =
        bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::MipChainFill,
        accesses: vec![
            ResourceAccess::of(resource, AccessUsage::TransferSource, PassStages::TRANSFER)
                .of_subresources(SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: every_layer.clone(),
                }),
            ResourceAccess::of(
                resource,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            )
            .of_subresources(SubresourceRange {
                mip_levels: 1..mip_level_count,
                array_layers: every_layer,
            }),
        ],
    })
}
