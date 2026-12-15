// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::compute::declare_one_dispatch_for_a_tick;
use super::super::graphics::{
    PassListAdmission, declare_one_graphics_draw_for_a_tick, every_subresource_of,
};
use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::super::milliseconds_of;
use super::super::surface_bound_kernel_binding::{
    TexturesResolvedOnce, publish_bound_surface_layouts_to_surface_share,
};
use super::frame_program_declared::{SelectorDeclared, TemporalHistoryFallback, WhenNeverWritten};
use super::frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassKindResolvedOnce, PassResolvedOnce,
    PassValuesForOneTick, refused_in, resolve_a_frame_program,
};
use super::resources_of_a_list::{
    FramePickedForAnExport, ResourcesOfAListResolved, resolve_the_resources_of_a_list,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestDeclareFrameProgram;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseExportedFrame, EscalateResponseGpuPoolSlotFrame,
    EscalateResponseOk, EscalateResponseTextureLayoutAfterTheRun,
};
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, PassDeclaration, PassKind, PassStages, ResourceAccess,
    SubresourceRange,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{
    BoundResource, GpuContextLimitedAccess, LoweredPassNamed, PassListBoundForOneSubmission,
    PassListHandedOff,
};
use crate::core::error::{Error, Result};

/// Record a frame program, a list of passes, each a draw, a dispatch, a copy
/// or a mip-chain fill, in the order it names them, once: the program
/// resolved, as [`resolve_a_frame_program`] resolves it, then run for one
/// tick, as [`run_one_tick`] runs it, with the values it was resolved with,
/// every pass recorded into one command buffer and submitted once, and
/// nothing of it kept. A declaration naming a program, to keep, is refused.
/// A list holding a draw is answered once the queue has it; any other once
/// its work is done, so the writes of its dispatches, copies and mip-chain
/// fills are visible to its caller when the reply arrives.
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
pub(in super::super) fn handle_declare_frame_program(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request_id: String,
    request: EscalateRequestDeclareFrameProgram,
) -> EscalateResponse {
    let tick = FrameProgramTick {
        frame_number: request.frame_number,
        ..FrameProgramTick::default()
    };
    let resolution_started = std::time::Instant::now();
    let answered = resolve_a_frame_program(sandbox, registry, request).and_then(|mut resolved| {
        let resolving_once = resolution_started.elapsed();
        run_one_tick(sandbox, registry, &mut resolved, tick)
            .map(|answered| answered.with_the_resolving_once_counted(resolving_once))
    });
    reply_to_one_tick(registry, request_id, answered)
}

/// Run one tick of `resolved` with `tick`'s values, answered as
/// [`handle_declare_frame_program`] answers a list.
#[cfg(test)]
pub(in super::super) fn handle_one_tick(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request_id: String,
    resolved: &mut FrameProgramResolved,
    tick: FrameProgramTick<'_>,
) -> EscalateResponse {
    reply_to_one_tick(
        registry,
        request_id,
        run_one_tick(sandbox, registry, resolved, tick),
    )
}

/// The reply to the request `request_id` for one tick of a list `answered`.
fn reply_to_one_tick(
    registry: &EscalateHandleRegistry,
    request_id: String,
    answered: Result<OneTickAnswered>,
) -> EscalateResponse {
    match answered {
        Ok(OneTickAnswered::Run(PassListRun {
            texture_layouts_after_the_run,
            exported_frames,
            binding_resolution,
            times,
            batch_number,
        })) => EscalateResponse::Ok(EscalateResponseOk {
            request_id,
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
        Ok(OneTickAnswered::DroppedAtTheFramesInFlightBudget { batch_number }) => {
            EscalateResponse::Ok(EscalateResponseOk {
                request_id,
                batch_number: Some(batch_number),
                dropped_at_the_frames_in_flight_budget: Some(true),
                ..Default::default()
            })
        }
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id,
            message: format!("declare_frame_program failed: {refusal}"),
        }),
    }
}

/// How a tick of a list was answered: run, or dropped before anything of it
/// was submitted.
enum OneTickAnswered {
    Run(PassListRun),
    DroppedAtTheFramesInFlightBudget { batch_number: u64 },
}

impl OneTickAnswered {
    /// This answer with `resolving_once`, the CPU's time resolving the list
    /// before its tick, counted in its time resolving the list.
    fn with_the_resolving_once_counted(self, resolving_once: std::time::Duration) -> Self {
        match self {
            Self::Run(run) => Self::Run(PassListRun {
                binding_resolution: run.binding_resolution + resolving_once,
                ..run
            }),
            dropped @ Self::DroppedAtTheFramesInFlightBudget { .. } => dropped,
        }
    }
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

/// Run one tick of `resolved`, each pass with `tick`'s values for it in place
/// of those it was resolved with: the tick admitted against the project's
/// budget of frames in flight, each resource resolved for it, every pass
/// declared over the surfaces it resolved into one pass list in the list's
/// order, the list lowered and recorded as one submission, and the layout
/// each surface it names landed in published once it is submitted, so a
/// refused tick leaves the published layouts as they arrived. The reply
/// names, for each surface the list writes with a `produce_done` timeline,
/// the value its submission signals there, which a reader on another device
/// waits for. Refused, before anything is admitted, for values handed to a
/// pass the list does not hold or of a kind the pass does not take.
///
/// Each previous view of a temporal history no list has written reads its
/// fallback, where the program names one: its texture cleared to the value
/// by a clear at the head of the list, before any pass reads it, whose GPU
/// time counts in the first pass the list declares, or the selector choosing
/// among it set to its fallback candidate for this tick.
/// Every other selector reads its first candidate.
///
/// The helper's geometry buffers are held, when the list draws, from the
/// first draw's declaration through the submit, and the submission is noted
/// as one reading them, which a refill waits for; a draw's geometry is
/// checked again where a refill or a release since it was last checked, or
/// the tick's draw counts, may have moved it. They are taken before the
/// context's lock over pass lists, and nothing takes that lock before a
/// geometry hold, so the order cannot deadlock. The lock over the helper's
/// lists is taken alone, before the geometry hold, and after it is let go,
/// never around either lock. What the list reads is handed to it once
/// submitted, and held until its submission completes; the frame it is
/// counted in is reserved before it resolves anything, and let go of unless
/// it is submitted. Each temporal history the list names is flipped once it
/// is submitted, its current texture noted written where a pass writes it.
fn run_one_tick(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    resolved: &mut FrameProgramResolved,
    tick: FrameProgramTick<'_>,
) -> Result<OneTickAnswered> {
    refuse_values_the_passes_do_not_take(resolved, &tick)?;
    let host_gpu_context = sandbox.host_inner();
    registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;
    let (numbered, admission) = {
        let mut pass_lists = registry.pass_lists_of_the_helper();
        let numbered = pass_lists.number_the_next_batch(tick.frame_number);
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
            return Ok(OneTickAnswered::DroppedAtTheFramesInFlightBudget {
                batch_number: numbered.batch_number,
            });
        }
    };
    let resolution_started = std::time::Instant::now();
    let resources = match resolve_the_resources_of_a_list(sandbox, registry, &resolved.resources)? {
        ResourcesOfAListResolved::Resolved(resources) => resources,
        ResourcesOfAListResolved::EveryOutputSlotHeld { output_pool_key } => {
            tracing::debug!(
                batch_number = numbered.batch_number,
                output_pool_key,
                "a pass list is dropped: every slot of a node output pool it exports through \
                 is held"
            );
            return Ok(OneTickAnswered::DroppedAtTheFramesInFlightBudget {
                batch_number: numbered.batch_number,
            });
        }
    };
    let draws = resolved.draws();
    let FrameProgramResolved {
        passes: resolved_passes,
        selectors,
        history_fallbacks,
        ..
    } = resolved;
    let fallbacks_this_tick: Vec<&TemporalHistoryFallback> = history_fallbacks
        .iter()
        .filter(|fallback| {
            resources
                .previous_views_never_written
                .contains(&(fallback.resource as usize))
        })
        .collect();
    set_each_selector_to_its_choice_this_tick(selectors, resolved_passes, &fallbacks_this_tick)?;
    let mut geometry_buffers = draws.then(|| registry.hold_the_geometry_buffers());
    let mut bound = PassListBoundForOneSubmission::default();
    for (surface_id, held) in resources.held_by_the_engine {
        bound.hold_the_surface(surface_id, held);
    }
    let mut textures_resolved = TexturesResolvedOnce::default();
    let surface_ids = &resources.surface_ids;
    // Every place a pass names was checked to be in the list as it resolved.
    let surface_id_of = |resource: u32| -> &str { &surface_ids[resource as usize] };
    // Each never-written previous view that falls back to a clear is
    // cleared before any pass reads it.
    let mut histories_cleared: Vec<&str> = Vec::new();
    for fallback in fallbacks_this_tick {
        let WhenNeverWritten::Clear(value) = fallback.when_never_written else {
            continue;
        };
        if histories_cleared.contains(&fallback.history.as_str()) {
            continue;
        }
        histories_cleared.push(&fallback.history);
        let declared = declare_a_clear(
            host_gpu_context,
            surface_id_of(fallback.resource),
            value,
            &format!(
                "the clear of the never-written previous view of `{}`",
                fallback.history
            ),
            &mut textures_resolved,
            &mut bound,
        )?;
        bound.push(declared)?;
    }
    for (index, pass) in resolved_passes.iter_mut().enumerate() {
        let values = tick.values_of_the_pass(index);
        let name = pass.name.as_str();
        let declared = match &mut pass.resolved {
            PassKindResolvedOnce::Draw(draw) => declare_one_graphics_draw_for_a_tick(
                host_gpu_context,
                registry,
                geometry_buffers.get_or_insert_with(|| registry.hold_the_geometry_buffers()),
                draw,
                values.and_then(PassValuesForOneTick::of_a_draw),
                &surface_id_of,
                name,
                &mut textures_resolved,
                &mut bound,
            ),
            PassKindResolvedOnce::Dispatch(dispatch) => declare_one_dispatch_for_a_tick(
                host_gpu_context,
                dispatch,
                values.and_then(PassValuesForOneTick::of_a_dispatch),
                &surface_id_of,
                name,
                &mut textures_resolved,
                &mut bound,
            ),
            PassKindResolvedOnce::Copy {
                source,
                destination,
            } => declare_a_copy(
                host_gpu_context,
                surface_id_of(*source),
                surface_id_of(*destination),
                name,
                &mut textures_resolved,
                &mut bound,
            ),
            PassKindResolvedOnce::FillMipChain { resource } => declare_a_mip_chain_fill(
                host_gpu_context,
                surface_id_of(*resource),
                name,
                &mut textures_resolved,
                &mut bound,
            ),
        }
        .map_err(|refusal| refused_in(name, refusal))?;
        bound.push(declared)?;
    }
    let passes = host_gpu_context.lower_the_pass_list(&bound)?;
    let binding_resolution = resolution_started.elapsed();
    let in_flight = host_gpu_context.submit_the_lowered_passes(&passes)?;
    if let Some(submission) = in_flight.submission() {
        if let Some(frame_reservation) = frame_reservation {
            frame_reservation
                .note_the_submission(submission, in_flight.completions_signaled().to_vec());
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
        for (history, current_view_written) in
            bound.temporal_histories_and_whether_their_current_view_is_written()
        {
            if current_view_written {
                held_for_the_helper.note_the_current_view_of_the_temporal_history_written(history);
            }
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
    Ok(OneTickAnswered::Run(PassListRun {
        texture_layouts_after_the_run,
        exported_frames,
        binding_resolution,
        times,
        batch_number: numbered.batch_number,
    }))
}

/// Set the binding or target of `passes` each of `selectors` chooses for to
/// read the candidate it chooses this tick: the candidate a fallback of
/// `fallbacks_this_tick`, those of never-written previous views, names for
/// it, else its first.
fn set_each_selector_to_its_choice_this_tick(
    selectors: &[SelectorDeclared],
    passes: &mut [PassResolvedOnce],
    fallbacks_this_tick: &[&TemporalHistoryFallback],
) -> Result<()> {
    for (index, selector) in selectors.iter().enumerate() {
        let fallen_back_to =
            fallbacks_this_tick
                .iter()
                .find_map(|fallback| match fallback.when_never_written {
                    WhenNeverWritten::SelectorCandidate { selector, resource }
                        if selector == index =>
                    {
                        Some(resource)
                    }
                    WhenNeverWritten::SelectorCandidate { .. } | WhenNeverWritten::Clear(_) => None,
                });
        let chosen = fallen_back_to.unwrap_or(selector.first_candidate);
        // Each selector's pass was checked to be in the program as it was
        // declared.
        let pass = &mut passes[selector.pass];
        let place = pass
            .resolved
            .place_a_selector_chooses(&selector.chooses)
            .ok_or_else(|| {
                refused_in(
                    &pass.name,
                    Error::GpuError(format!(
                        "selector `{}` chooses for a binding or target the pass does not hold",
                        selector.name
                    )),
                )
            })?;
        *place = chosen;
    }
    Ok(())
}

/// Resolve the texture `surface_id` names through `textures_resolved` and
/// declare the clear of every level and layer of it to `value` as the clear
/// pass `name` of `bound`'s list.
fn declare_a_clear(
    host_gpu_context: &crate::core::context::GpuContext,
    surface_id: &str,
    value: ClearValue,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
) -> Result<PassDeclaration> {
    let registration = textures_resolved.resolve(host_gpu_context, surface_id)?;
    let every_subresource = every_subresource_of(registration.texture());
    let resource =
        bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone()));
    Ok(PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Clear(value),
        accesses: vec![
            ResourceAccess::of(
                resource,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            )
            .of_subresources(every_subresource),
        ],
    })
}

/// Refuse `tick` for values it hands a pass `resolved` does not hold, and for
/// values of one kind of pass handed a pass of another; a copy and a
/// mip-chain fill take none.
fn refuse_values_the_passes_do_not_take(
    resolved: &FrameProgramResolved,
    tick: &FrameProgramTick<'_>,
) -> Result<()> {
    for (index, values) in tick
        .values_by_pass
        .iter()
        .enumerate()
        .filter_map(|(index, values)| Some((index, values.as_ref()?)))
    {
        let pass = resolved.passes.get(index).ok_or_else(|| {
            Error::GpuError(format!(
                "the tick hands values to pass {index}, and the list holds {} pass(es)",
                resolved.passes.len()
            ))
        })?;
        let pass_kind = pass.resolved.kind_named();
        if values.kind_named() != pass_kind {
            return Err(refused_in(
                &pass.name,
                Error::GpuError(format!(
                    "the tick hands pass {index}, a {pass_kind}, the values of a {}",
                    values.kind_named()
                )),
            ));
        }
    }
    Ok(())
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
