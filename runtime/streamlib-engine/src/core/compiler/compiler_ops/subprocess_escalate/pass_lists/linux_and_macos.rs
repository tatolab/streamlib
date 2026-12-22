// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::FrameProgramEpochsOfOneNode;
use super::super::compute::declare_one_dispatch_for_a_tick;
use super::super::graphics::{
    GpuTimesKeptFor, PassListAdmission, declare_one_graphics_draw_for_a_tick, every_subresource_of,
};
use super::super::handle_lifecycle::{EscalateHandleRegistry, HelperBufferKind};
use super::super::milliseconds_of;
use super::super::surface_bound_kernel_binding::{
    TexturesResolvedOnce, publish_bound_surface_layouts_to_surface_share,
};
use super::frame_program_declared::{SelectorDeclared, TemporalHistoryFallback, WhenNeverWritten};
use super::frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassKindResolvedOnce, PassResolvedOnce,
    PassValuesForOneTick, refused_in, resolve_a_frame_program,
};
use super::frame_programs_of_one_helper::{
    declare_a_retained_frame_program, refuse_a_name_a_retained_program_holds,
};
use super::imported_versions_leased::ImportedVersionLease;
use super::resources_of_a_list::{ResourcesOfAListResolved, resolve_the_resources_of_a_list};
use super::tick_in_flight::TickInFlight;
use super::what_a_runs_reply_names::{
    ExportedFrameOfATick, exported_frames_of, tensor_completions_of_a_run,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestDeclareFrameProgram;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk, EscalateResponseTensorCompletionAfterTheRun,
    EscalateResponseTextureLayoutAfterTheRun,
};
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, PassDeclaration, PassKind, PassStages, ResourceAccess,
    SubresourceRange,
};
use crate::core::context::surfaces_and_their_stores::surface_backing_resolution::ResolvedSurfaceBacking;
use crate::core::context::{
    A_BATCH_ONLY_READING_A_SHARED_STORAGE_BUFFER_RETURNS_AT_ITS_SUBMIT, BoundResource,
    FrameProgramTickTurnToSubmit, GpuContextLimitedAccess, LoweredPassNamed,
    PassListBoundForOneSubmission, PassListHandedOff, PassListSubmittedWithOthers,
};
use crate::core::error::{Error, Result};

/// Record a frame program, a list of passes, each a draw, a dispatch, a copy
/// or a mip-chain fill, in the order it names them. A declaration naming a
/// program is resolved and kept, as [`declare_a_retained_frame_program`]
/// keeps it, and runs no tick. A one-shot, naming none, is resolved once, as
/// [`resolve_a_frame_program`] resolves it, then run for one tick, as
/// [`run_one_tick`] runs it, with the values it was resolved with, every
/// pass recorded into one command buffer and submitted once, and nothing of
/// it kept; a one-shot naming a texture a retained program of the helper
/// holds under a name is refused naming it. A list holding a draw is
/// answered once the queue has it; any other once its work is done, so the
/// writes of its dispatches, copies and mip-chain fills are visible to its
/// caller when the reply arrives.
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
    frame_program_epochs: &FrameProgramEpochsOfOneNode,
    request_id: String,
    request: EscalateRequestDeclareFrameProgram,
) -> EscalateResponse {
    if request.program.is_some() {
        return declare_a_retained_frame_program(
            sandbox,
            registry,
            frame_program_epochs,
            request_id,
            request,
        );
    }
    let tick = FrameProgramTick {
        frame_number: request.frame_number,
        ..FrameProgramTick::default()
    };
    let resolution_started = std::time::Instant::now();
    let answered = resolve_a_frame_program(sandbox, registry, request).and_then(|mut resolved| {
        refuse_a_name_a_retained_program_holds(registry, &resolved)?;
        let resolving_once = resolution_started.elapsed();
        run_one_tick(
            sandbox,
            registry,
            &mut resolved,
            tick,
            FrameProgramTickTurnToSubmit::of_a_tick_run_alone(),
        )
        .map(|answered| answered.with_the_resolving_once_counted(resolving_once))
        .map_err(|refused| refused.refusal)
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
        run_one_tick(
            sandbox,
            registry,
            resolved,
            tick,
            FrameProgramTickTurnToSubmit::of_a_tick_run_alone(),
        )
        .map_err(|refused| refused.refusal),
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
            pixel_buffers_read_after_the_reply,
            tensor_completions_after_the_run,
            ..
        })) => EscalateResponse::Ok(EscalateResponseOk {
            request_id,
            texture_layouts_after_the_run: Some(texture_layouts_after_the_run),
            exported_frames: (!exported_frames.is_empty()).then(|| {
                exported_frames
                    .into_iter()
                    .map(ExportedFrameOfATick::on_the_wire)
                    .collect()
            }),
            batch_number: Some(batch_number),
            pixel_buffers_read_after_the_reply: (!pixel_buffers_read_after_the_reply.is_empty())
                .then_some(pixel_buffers_read_after_the_reply),
            tensor_completions_after_the_run: (!tensor_completions_after_the_run.is_empty())
                .then_some(tensor_completions_after_the_run),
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
        Ok(OneTickAnswered::Dropped { batch_number, .. }) => {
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
/// was submitted, under the number it was counted as.
pub(super) enum OneTickAnswered {
    Run(PassListRun),
    Dropped {
        batch_number: u64,
        why: OneTickDropped,
    },
}

/// Why a tick was dropped before anything of it was submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OneTickDropped {
    /// Its frame is past the project's budget of frames in flight.
    AtTheFramesInFlightBudget,
    /// Every slot of a node output pool it exports through is held.
    EveryOutputSlotHeld,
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
            dropped @ Self::Dropped { .. } => dropped,
        }
    }
}

/// Why a tick's run was refused, and what refused it, where something did.
#[derive(Debug)]
pub(super) struct OneTickRefused {
    pub(super) refused_by: Option<WhatRefusedATick>,
    pub(super) refusal: Error,
}

/// What refused a tick's run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhatRefusedATick {
    /// The pass, by its place in the list.
    Pass(usize),
    /// The pass, by its place in the list, reading the imported slot
    /// `resource`, by its place among the list's resources, the tick names no
    /// frame for.
    PassReadingAnImportNamingNoFrame { pass: usize, resource: usize },
    /// The resource, by its place among the list's, whose texture the engine
    /// could not hold.
    ResourceNotHeld(usize),
}

impl From<Error> for OneTickRefused {
    fn from(refusal: Error) -> Self {
        Self {
            refused_by: None,
            refusal,
        }
    }
}

/// What a list run hands back: the layout each surface it names landed in,
/// how long it took on the CPU and waited on the GPU, its number, the passes
/// it ran, and whether it was answered at its submit.
pub(super) struct PassListRun {
    texture_layouts_after_the_run: Vec<EscalateResponseTextureLayoutAfterTheRun>,
    /// The frame published for each texture the list exports.
    pub(super) exported_frames: Vec<ExportedFrameOfATick>,
    /// The CPU's time resolving the list before it was recorded.
    pub(super) binding_resolution: std::time::Duration,
    pub(super) times: crate::core::context::PassListTimes,
    pub(super) batch_number: u64,
    /// The place in the program of each pass the tick ran, in its order:
    /// the order the GPU times of its passes name them in.
    pub(super) passes_run: Vec<usize>,
    /// Whether the run was answered once the queue had it rather than once
    /// its work was done.
    pub(super) answered_at_its_submit: bool,
    /// The surface id of each pixel buffer the run copies out of where it was
    /// answered at its submit, so the GPU reads it after the answer; empty
    /// for a run waited on.
    pub(super) pixel_buffers_read_after_the_reply: Vec<String>,
    /// The value the run signals on the completion timeline of each tensor it
    /// binds that carries one, where its answer names them.
    pub(super) tensor_completions_after_the_run: Vec<EscalateResponseTensorCompletionAfterTheRun>,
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
    /// The imported frames the list reads, each held against its producer's
    /// reuse.
    imported_frames_claimed: Vec<ImportedVersionLease>,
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
/// pass the list does not hold or of a kind the pass does not take. A
/// refusal names the pass that refused, where one did.
///
/// Each previous view of a temporal history no list has written reads its
/// fallback, where the program names one: its texture cleared to the value
/// by a clear at the head of the list, before any pass reads it, whose GPU
/// time counts in the first pass the list declares, or the selector choosing
/// among it set to its fallback candidate for this tick.
/// Every other selector reads its first candidate.
///
/// The helper's buffers are held, when the list draws, from the first draw's
/// declaration through the submit, and the submission is noted as one reading
/// its geometry buffers, which a refill waits for; a draw's geometry is checked
/// again where a refill or a release since it was last checked, or the tick's
/// draw counts, may have moved it. They are taken before the context's lock
/// over pass lists, and nothing takes that lock before a hold of the helper's
/// buffers, so the order cannot deadlock. The lock over the helper's lists is
/// taken alone, before that hold, and after it is let go, never around either
/// lock. What the list reads is handed to it once submitted, and held until its
/// submission completes, the claim on each frame it imports among it; the frame
/// it is counted in is reserved before it resolves anything, and let go of
/// unless it is submitted. Each temporal history the list names is flipped once
/// it is submitted, its current texture noted written where a pass writes it.
/// The GPU times of a retained program's submission are kept for the answer to
/// a later tick of it, and any other's for the next reply.
///
/// Everything up to the recording is the tick's own work; it records and
/// submits in `turn`, waiting for it first and letting go of it once the
/// queue has the submission, so ticks compiled together prepare at once and
/// submit in node order. A tick that ends before it submits lets go of its
/// turn as it ends.
///
/// The tick follows the extent it carries, and is held by a
/// [`TickInFlight`] until its submission is queued: from there the extent
/// and what it replaced for the node's lists stay as it left them, and a
/// failure after leaves them so. Refused or dropped before, by whatever
/// refuses or drops it, a pass, an import it names no frame for, a texture
/// the engine cannot hold, a lowering or submit failure or every slot of an
/// export's pool held, it leaves the program as the last accepted tick left
/// it: every texture it allocated is let go of, the extent is followed back,
/// a name it resized holds its texture at the last accepted shape again,
/// histories and their written views included, and a name it held for the
/// first time holds nothing. Two kinds of name held a texture before the
/// tick and hold nothing after, their textures let go of during the tick: a
/// name it changed to the other kind in the shape it held, and one whose
/// kept texture gave way at a shape's limit.
pub(super) fn run_one_tick(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    resolved: &mut FrameProgramResolved,
    mut tick: FrameProgramTick<'_>,
    turn: FrameProgramTickTurnToSubmit,
) -> std::result::Result<OneTickAnswered, OneTickRefused> {
    let mut tick_in_flight =
        TickInFlight::following(sandbox, registry, resolved, tick.extent_to_follow)?;
    let resolved = &mut *tick_in_flight.resolved;
    refuse_values_the_passes_do_not_take(resolved, &tick)?;
    let host_gpu_context = sandbox.host_inner();
    registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;
    let (numbered, admission) = {
        let mut pass_lists = registry.pass_lists_of_the_helper();
        let numbered = pass_lists.number_the_next_batch(tick.frame_number);
        (numbered, pass_lists.admit(host_gpu_context, numbered))
    };
    let gpu_times_kept_for = if resolved.program.is_some() {
        GpuTimesKeptFor::ItsProgram
    } else {
        GpuTimesKeptFor::TheNextReply
    };
    // A one-shot's reply names the pixel buffers it copies out of, whose
    // helper's write waits for those reads, and the values it signals on the
    // tensors it binds, which their readers wait for; the answer to a tick of
    // a retained program names neither, so such a tick is waited on instead.
    let the_answer_names_what_the_gpu_reads_and_signals = resolved.program.is_none();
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
            return Ok(OneTickAnswered::Dropped {
                batch_number: numbered.batch_number,
                why: OneTickDropped::AtTheFramesInFlightBudget,
            });
        }
    };
    let resolution_started = std::time::Instant::now();
    let mut resources = match resolve_the_resources_of_a_list(
        sandbox,
        registry,
        &resolved.resources,
        &tick.imported_surface_ids,
        &mut tick_in_flight.replaced,
    )? {
        ResourcesOfAListResolved::Resolved(resources) => resources,
        ResourcesOfAListResolved::EveryOutputSlotHeld { output_pool_key } => {
            tracing::debug!(
                batch_number = numbered.batch_number,
                output_pool_key,
                "a pass list is dropped: every slot of a node output pool it exports through \
                 is held"
            );
            return Ok(OneTickAnswered::Dropped {
                batch_number: numbered.batch_number,
                why: OneTickDropped::EveryOutputSlotHeld,
            });
        }
        ResourcesOfAListResolved::TextureNotHeld { resource, refusal } => {
            return Err(OneTickRefused {
                refused_by: Some(WhatRefusedATick::ResourceNotHeld(resource)),
                refusal,
            });
        }
    };
    #[cfg(test)]
    super::tick_test_hooks::run_what_is_to_run_between_resolution_and_the_passes();
    // A history the tick resets reads its fallback, as one never written
    // does.
    for &(place, reset_bit) in &resolved.previous_views_by_reset_bit {
        if tick.histories_reset & 1u64.checked_shl(reset_bit).unwrap_or(0) != 0
            && !resources.previous_views_never_written.contains(&place)
        {
            resources.previous_views_never_written.push(place);
        }
    }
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
    set_each_selector_to_its_choice_this_tick(
        selectors,
        resolved_passes,
        &fallbacks_this_tick,
        tick.choices,
    )?;
    let mut helper_buffers = draws.then(|| registry.hold_the_helper_buffers());
    let mut bound = PassListBoundForOneSubmission::default();
    for (surface_id, held) in resources.held_by_the_engine {
        bound.hold_the_surface(surface_id, held);
    }
    let mut textures_resolved = TexturesResolvedOnce::default();
    let surfaces = &resources.surfaces;
    // Every place a pass names was checked to be in the list as it resolved;
    // an imported slot the tick names no frame for is refused where it is
    // read.
    let resource_imported_naming_no_frame = std::cell::Cell::new(None);
    let surface_id_of = |resource: u32| -> Result<&str> {
        surfaces[resource as usize]
            .surface_id(resource)
            .inspect_err(|_| resource_imported_naming_no_frame.set(usize::try_from(resource).ok()))
    };
    // Each never-written previous view that falls back to a clear is
    // cleared before any pass reads it.
    let mut histories_cleared: Vec<&str> = Vec::new();
    let mut pixel_buffers_copied_out_of: Vec<String> = Vec::new();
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
            surface_id_of(fallback.resource)?,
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
    let mut passes_run = Vec::with_capacity(resolved_passes.len());
    for (index, pass) in resolved_passes.iter_mut().enumerate() {
        if !tick.runs(pass.enable_bit) {
            continue;
        }
        passes_run.push(index);
        resource_imported_naming_no_frame.set(None);
        let values = tick.values_of_the_pass(index);
        let name = pass.name.as_str();
        match &mut pass.resolved {
            PassKindResolvedOnce::Draw(draw) => declare_one_graphics_draw_for_a_tick(
                host_gpu_context,
                registry,
                helper_buffers.get_or_insert_with(|| registry.hold_the_helper_buffers()),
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
            } => surface_id_of(*source).and_then(|source| {
                declare_a_copy(
                    host_gpu_context,
                    source,
                    surface_id_of(*destination)?,
                    name,
                    &mut textures_resolved,
                    &mut bound,
                    &mut pixel_buffers_copied_out_of,
                )
            }),
            PassKindResolvedOnce::FillMipChain { resource } => {
                surface_id_of(*resource).and_then(|resource| {
                    declare_a_mip_chain_fill(
                        host_gpu_context,
                        resource,
                        name,
                        &mut textures_resolved,
                        &mut bound,
                    )
                })
            }
        }
        .and_then(|declared| bound.push(declared))
        .map_err(|refusal| OneTickRefused {
            refused_by: Some(match resource_imported_naming_no_frame.take() {
                Some(resource) => WhatRefusedATick::PassReadingAnImportNamingNoFrame {
                    pass: index,
                    resource,
                },
                None => WhatRefusedATick::Pass(index),
            }),
            refusal: refused_in(name, refusal),
        })?;
    }
    let passes = host_gpu_context.lower_the_pass_list(&bound)?;
    let binding_resolution = resolution_started.elapsed();
    // A list binding a storage buffer another process may import holds the
    // helper's buffers through its submit too, and its submission is noted as
    // one reading such a buffer, which a rewrite of one waits for; only on
    // the platforms that answer a batch only reading one at its submit.
    let tracks_reads_of_a_storage_buffer_another_process_may_import =
        A_BATCH_ONLY_READING_A_SHARED_STORAGE_BUFFER_RETURNS_AT_ITS_SUBMIT
            && passes
                .iter()
                .any(|named| named.pass.binds_a_storage_buffer_that_may_cross_a_process());
    // A list copying out of a pixel buffer holds them through its submit too,
    // and its submission is noted as one reading each, which the helper's
    // write of one waits for.
    if tracks_reads_of_a_storage_buffer_another_process_may_import
        || !pixel_buffers_copied_out_of.is_empty()
    {
        helper_buffers.get_or_insert_with(|| registry.hold_the_helper_buffers());
    }
    // A tensor the helper holds a writable view of, or a pixel buffer whose
    // memory it handed out as a raw handle, may be written while the list
    // reads it, so such a list is answered only once it is done; one the
    // helper let go of, as by dropping its handle, no longer is written.
    if let Some(held) = helper_buffers.as_mut() {
        held.forget_the_writes_of_buffers_let_go_of(host_gpu_context);
    }
    let binds_a_tensor_written_outside_the_engine =
        tracks_reads_of_a_storage_buffer_another_process_may_import
            && helper_buffers.as_ref().is_some_and(|held| {
                passes.iter().any(|named| {
                    named
                        .pass
                        .storage_buffers_bound()
                        .any(|buffer| held.is_written_outside_the_engine(buffer))
                })
            });
    let copies_out_of_a_pixel_buffer_handed_out_as_a_raw_handle =
        helper_buffers.as_ref().is_some_and(|held| {
            pixel_buffers_copied_out_of
                .iter()
                .any(|surface_id| held.is_a_pixel_buffer_handed_out_as_a_raw_handle(surface_id))
        });
    // A tick of a compile records its passes on this thread while the rest
    // of its compile record theirs, and is submitted with them.
    let (passes, in_flight) = if turn.submits_with_the_rest_of_its_compile() {
        let prepared = host_gpu_context.prepare_the_lowered_passes_to_submit_with_others(passes);
        let PassListSubmittedWithOthers { passes, in_flight } = turn
            .submitting_with_the_rest_of_its_compile(prepared, |prepared| {
                host_gpu_context.submit_the_pass_lists_prepared_together(prepared)
            });
        (passes, in_flight?)
    } else {
        let in_flight = host_gpu_context.submit_the_lowered_passes(&passes)?;
        (passes, in_flight)
    };
    if let Some(submission) = in_flight.submission() {
        if let Some(frame_reservation) = frame_reservation {
            frame_reservation
                .note_the_submission(submission, in_flight.completions_signaled().to_vec());
        }
        if let Some(helper_buffers) = helper_buffers.as_mut() {
            if passes
                .iter()
                .any(|named| named.pass.reads_geometry_buffers())
            {
                helper_buffers.read_by(HelperBufferKind::Geometry, submission);
            }
            if tracks_reads_of_a_storage_buffer_another_process_may_import {
                helper_buffers.read_by(
                    HelperBufferKind::StorageBufferAnotherProcessMayImport,
                    submission,
                );
            }
            if !pixel_buffers_copied_out_of.is_empty() {
                helper_buffers.pixel_buffers_read_by(
                    &pixel_buffers_copied_out_of,
                    submission,
                    |reading| {
                        host_gpu_context
                            .device()
                            .every_queue_submission_in_snapshot_has_completed(reading)
                            .unwrap_or(false)
                    },
                );
            }
        }
    }
    drop(helper_buffers);
    tick_in_flight.submitted();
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
    let textures_left_in_a_layout = bound.textures_left_in_a_layout_to_publish();
    let texture_layouts_after_the_run = publish_bound_surface_layouts_to_surface_share(
        host_gpu_context.surface_store(),
        &textures_left_in_a_layout,
        |registration| in_flight.completion_value_signaled_for(registration),
    );
    let exported_frames = exported_frames_of(
        resources.frames_picked_for_its_exports,
        &texture_layouts_after_the_run,
        |surface_id| {
            textures_left_in_a_layout
                .iter()
                .find(|(left, _)| left == surface_id)
                .and_then(|(_, registration)| in_flight.completion_value_signaled_for(registration))
        },
    );
    let tensor_completions_after_the_run = if the_answer_names_what_the_gpu_reads_and_signals {
        tensor_completions_of_a_run(&bound, &in_flight)
    } else {
        Vec::new()
    };
    in_flight.hold_until_its_submission_completes(Box::new(WhatAPassListReads {
        passes,
        bound,
        textures_resolved,
        imported_frames_claimed: std::mem::take(&mut tick.imported_frames_claimed),
    }));
    // A list is handed to its readers at its submit where everything it
    // writes carries its completion, whether it draws, dispatches, copies or
    // fills a mip chain; one reading a tensor the helper may write while it
    // runs, a pixel buffer handed out as a raw handle, or a pixel buffer its
    // answer cannot name, is answered once its work is done.
    let reads_a_pixel_buffer_its_answer_cannot_name =
        !the_answer_names_what_the_gpu_reads_and_signals && !pixel_buffers_copied_out_of.is_empty();
    let writes_a_tensor_its_answer_cannot_name = !the_answer_names_what_the_gpu_reads_and_signals
        && in_flight.writes_a_storage_buffer_carrying_a_completion_timeline();
    let handed_off = if !binds_a_tensor_written_outside_the_engine
        && !copies_out_of_a_pixel_buffer_handed_out_as_a_raw_handle
        && !reads_a_pixel_buffer_its_answer_cannot_name
        && !writes_a_tensor_its_answer_cannot_name
    {
        host_gpu_context.hand_off_the_pass_list(in_flight)?
    } else {
        let (times, gpu_times) = host_gpu_context.wait_for_the_pass_list(in_flight)?;
        PassListHandedOff::OnceItsSubmissionCompleted { times, gpu_times }
    };
    let answered_at_its_submit = matches!(handed_off, PassListHandedOff::AtItsSubmit { .. });
    let times = match handed_off {
        PassListHandedOff::AtItsSubmit { times, in_flight } => {
            if let Some(submission) = in_flight.submission() {
                tat_1166_watch_the_completion(host_gpu_context, submission, numbered.batch_number);
            }
            registry.pass_lists_of_the_helper().keep_until_it_completes(
                numbered.batch_number,
                in_flight,
                gpu_times_kept_for,
            );
            times
        }
        PassListHandedOff::OnceItsSubmissionCompleted { times, gpu_times } => {
            // Every list handed off before this one went to the one queue
            // ahead of it, so has completed too: read them first, so their
            // GPU times are carried with this list's rather than after them.
            registry.read_the_completion_of_each_pass_list_handed_off(host_gpu_context)?;
            registry.pass_lists_of_the_helper().keep_the_gpu_times(
                numbered.batch_number,
                gpu_times,
                gpu_times_kept_for,
            );
            times
        }
    };
    #[cfg(test)]
    registry.refuse_if_this_tick_is_to_fail_once_submitted()?;
    Ok(OneTickAnswered::Run(PassListRun {
        texture_layouts_after_the_run,
        exported_frames,
        binding_resolution,
        times,
        batch_number: numbered.batch_number,
        passes_run,
        answered_at_its_submit,
        pixel_buffers_read_after_the_reply: if answered_at_its_submit {
            pixel_buffers_copied_out_of
        } else {
            Vec::new()
        },
        tensor_completions_after_the_run,
    }))
}

/// Set the binding or target of `passes` each of `selectors` chooses for to
/// read the candidate it chooses this tick: the candidate a fallback of
/// `fallbacks_this_tick`, those of never-written previous views, names for
/// it, else the one `choices` names by its index among the selector's
/// candidates, else its first. Refused, naming the selector, for a choice
/// past its candidates.
fn set_each_selector_to_its_choice_this_tick(
    selectors: &[SelectorDeclared],
    passes: &mut [PassResolvedOnce],
    fallbacks_this_tick: &[&TemporalHistoryFallback],
    choices: &[u8],
) -> std::result::Result<(), OneTickRefused> {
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
        let chosen = match (fallen_back_to, choices.get(index)) {
            (Some(fallen_back_to), _) => fallen_back_to,
            (None, Some(&choice)) => selector.candidate_at(choice).ok_or_else(|| {
                Error::GpuError(format!(
                    "selector `{}` is handed choice {choice}, and chooses among {} candidate(s)",
                    selector.name,
                    selector.candidates().len()
                ))
            })?,
            (None, None) => selector.first_candidate,
        };
        let held = passes.len();
        let pass = passes.get_mut(selector.pass).ok_or_else(|| {
            Error::GpuError(format!(
                "selector `{}` chooses for pass {}, and the program holds {held} pass(es)",
                selector.name, selector.pass
            ))
        })?;
        let place = pass
            .resolved
            .place_a_selector_chooses(&selector.chooses)
            .ok_or_else(|| OneTickRefused {
                refused_by: Some(WhatRefusedATick::Pass(selector.pass)),
                refusal: refused_in(
                    &pass.name,
                    Error::GpuError(format!(
                        "selector `{}` chooses for a binding or target the pass does not hold",
                        selector.name
                    )),
                ),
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

/// Resolve a copy of `source_surface_id` into `destination_surface_id`, each
/// texture through `textures_resolved`, which the list's other passes resolve
/// theirs through too, and declare it as the copy pass `name` of `bound`'s
/// list, each side bound to the backing it resolved to. A source that is a
/// pixel buffer is noted, once, in `pixel_buffers_copied_out_of`.
fn declare_a_copy(
    host_gpu_context: &crate::core::context::GpuContext,
    source_surface_id: &str,
    destination_surface_id: &str,
    name: &str,
    textures_resolved: &mut TexturesResolvedOnce,
    bound: &mut PassListBoundForOneSubmission,
    pixel_buffers_copied_out_of: &mut Vec<String>,
) -> Result<PassDeclaration> {
    let mut copy =
        host_gpu_context.resolve_a_surface_copy(source_surface_id, destination_surface_id)?;
    copy.share_texture_registrations(|surface_id| {
        textures_resolved.resolve(host_gpu_context, surface_id)
    })?;
    let [source, destination] = copy.into_surface_ids_and_backings();
    if matches!(source.1, ResolvedSurfaceBacking::PixelBuffer(_))
        && !pixel_buffers_copied_out_of.contains(&source.0)
    {
        pixel_buffers_copied_out_of.push(source.0.clone());
    }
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

/// TAT-1166 experiment: writes when each handed-off pass list completed on the GPU, from a thread
/// blocked on its submission's timeline value, to the file `TAT1166_COMPLETIONS_FILE` names.
fn tat_1166_watch_the_completion(
    gpu: &crate::core::context::GpuContext,
    submission: crate::core::rhi::GpuQueueSubmissionsSnapshot,
    batch_number: u64,
) {
    use std::io::Write as _;
    type Watched = (
        std::sync::Arc<crate::core::rhi::GpuDevice>,
        crate::core::rhi::GpuQueueSubmissionsSnapshot,
        u64,
        i64,
    );
    static WATCHER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<Watched>>> =
        std::sync::OnceLock::new();
    let watcher = WATCHER.get_or_init(|| {
        let path = std::env::var_os("TAT1166_COMPLETIONS_FILE")?;
        let mut file = std::fs::File::create(path).ok()?;
        let (sender, receiver) = std::sync::mpsc::channel::<Watched>();
        std::thread::Builder::new()
            .name("tat1166-watch".into())
            .spawn(move || {
                for (device, submission, batch_number, submitted_ns) in receiver {
                    let done = device.wait_for_every_queue_submission_in_snapshot(
                        &submission,
                        std::time::Duration::from_secs(5),
                    );
                    let completed_ns = tat_1166_monotonic_ns();
                    let _ = writeln!(
                        file,
                        "{batch_number}\t{submitted_ns}\t{completed_ns}\t{}",
                        matches!(done, Ok(true))
                    );
                }
            })
            .ok()?;
        Some(sender)
    });
    if let Some(watcher) = watcher {
        let _ = watcher.send((
            std::sync::Arc::clone(gpu.device()),
            submission,
            batch_number,
            tat_1166_monotonic_ns(),
        ));
    }
}

fn tat_1166_monotonic_ns() -> i64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is a valid timespec for the call to write.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec * 1_000_000_000 + now.tv_nsec
}
