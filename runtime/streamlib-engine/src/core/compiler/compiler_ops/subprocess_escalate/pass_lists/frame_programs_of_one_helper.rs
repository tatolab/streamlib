// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame programs one helper declared under a name, each resolved once
//! and kept, and each frame of one run from the fixed-size delta its helper
//! hands over: checked against the program's epoch and the registrations it
//! was resolved against, read into one tick's values, and run by
//! [`run_one_tick`], the one executor of every frame program.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::super::FrameProgramEpochsOfOneNode;
use super::super::graphics::{PassListsOfOneHelper, why_a_viewport_and_scissor_are_refused};
use super::super::handle_lifecycle::{
    EscalateHandleRegistry, let_go_of_what_the_pass_lists_hold_under,
};
use super::frame_program_delta_layout::{
    FRAME_PROGRAM_DELTA_LAYOUT_VERSION, FrameProgramDeltaLayout, lay_out_the_arena,
};
use super::frame_program_resolved::{
    FrameProgramResolved, FrameProgramTick, PassKindResolvedOnce, PassValuesForOneTick,
    RegistrationReleased, resolve_a_frame_program,
};
use super::imported_versions_leased::{
    ImportedVersionReadByOneSlot, ImportedVersionsLeasedByEachSlot,
};
use super::linux_and_macos::{
    OneTickAnswered, OneTickDropped, OneTickRefused, PassListRun, WhatRefusedATick, run_one_tick,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestExtent,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseFrameProgramRetained, EscalateResponseOk,
};
use crate::core::context::{FrameProgramTickTurnToSubmit, GpuContextLimitedAccess};
use crate::core::error::{Error, Result};
use crate::iceoryx2::{
    FrameProgramAnsweredExportedFrame, FrameProgramAnsweredGpuTime,
    FrameProgramChannelServiceNames, FrameProgramDelta, FrameProgramDeltaImportedSlot,
    FrameProgramTickAnswered, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

/// The frame programs one helper declared under a name, by id, and the
/// names each holds textures under, which one program's re-declaration lets
/// go of only where no other program of the helper names them.
#[derive(Default)]
pub(crate) struct FrameProgramsOfOneHelper {
    by_program_id: Mutex<HashMap<u64, Arc<Mutex<FrameProgramRetained>>>>,
    names_held_by_program_id: Mutex<HashMap<u64, Vec<String>>>,
}

/// One retained program: the declaration its ticks run, the one installed at
/// the first delta naming its epoch, why it runs no more, and the ticks whose
/// GPU times no answer has carried.
struct FrameProgramRetained {
    name: String,
    current: Option<FrameProgramOfOneEpoch>,
    pending: Option<FrameProgramOfOneEpoch>,
    /// Why the program runs no more: a registration it was resolved against
    /// was released.
    invalidated: Option<DeltaRefused>,
    /// The latest tick a delta of its current declaration named; `None` until
    /// one does.
    latest_tick: Option<u64>,
    ticks_awaiting_their_gpu_times: VecDeque<TickAwaitingItsGpuTimes>,
}

/// One declaration of a program: its epoch, the request it was resolved
/// from, the program resolved and the layout of its deltas.
struct FrameProgramOfOneEpoch {
    epoch: u32,
    declared_as: EscalateRequestDeclareFrameProgram,
    resolved: FrameProgramResolved,
    layout: FrameProgramDeltaLayout,
    imported_versions_leased: ImportedVersionsLeasedByEachSlot,
}

/// A tick that ran, by the batch it submitted, the tick's number and the
/// place of each pass it ran.
struct TickAwaitingItsGpuTimes {
    batch_number: u64,
    tick: u64,
    passes_run: Vec<usize>,
}

/// The ticks whose GPU times one program keeps waiting for, at most: a
/// queue writing no timestamps leaves them uncarried.
const TICKS_AWAITING_THEIR_GPU_TIMES: usize = 256;

/// Why a tick was refused: the refusal, and the pass or the selector,
/// import or resource it names, by its place, where it names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeltaRefused {
    refusal: FrameProgramTickRefusal,
    pass: Option<u32>,
    subject: Option<u32>,
}

impl DeltaRefused {
    fn naming_nothing(refusal: FrameProgramTickRefusal) -> Self {
        Self {
            refusal,
            pass: None,
            subject: None,
        }
    }

    fn naming_the_pass(refusal: FrameProgramTickRefusal, pass: Option<usize>) -> Self {
        Self {
            refusal,
            pass: pass.and_then(|pass| u32::try_from(pass).ok()),
            subject: None,
        }
    }

    fn naming_the_subject(refusal: FrameProgramTickRefusal, subject: usize) -> Self {
        Self {
            refusal,
            pass: None,
            subject: u32::try_from(subject).ok(),
        }
    }

    fn naming_the_pass_and_the_subject(
        refusal: FrameProgramTickRefusal,
        pass: Option<usize>,
        subject: usize,
    ) -> Self {
        Self {
            subject: u32::try_from(subject).ok(),
            ..Self::naming_the_pass(refusal, pass)
        }
    }

    /// `answered` refusing as this says.
    fn written_into(self, answered: FrameProgramTickAnswered) -> FrameProgramTickAnswered {
        answered.refusing(self.refusal, self.pass, self.subject)
    }
}

impl FrameProgramsOfOneHelper {
    fn locked_by_program_id(
        &self,
    ) -> MutexGuard<'_, HashMap<u64, Arc<Mutex<FrameProgramRetained>>>> {
        self.by_program_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn locked_names_held_by_program_id(&self) -> MutexGuard<'_, HashMap<u64, Vec<String>>> {
        self.names_held_by_program_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The program numbered `program_id`.
    fn program(&self, program_id: u64) -> Option<Arc<Mutex<FrameProgramRetained>>> {
        self.locked_by_program_id().get(&program_id).cloned()
    }

    /// Run `while_held` holding the program `program_id`, so a tick of it
    /// waits until it returns.
    #[cfg(test)]
    pub(crate) fn while_the_program_is_held<Returned>(
        &self,
        program_id: u64,
        while_held: impl FnOnce() -> Returned,
    ) -> Returned {
        let program = self.program(program_id).expect("the program is kept");
        let _held = locked(&program);
        while_held()
    }

    /// Let go of every program, as the helper's teardown does.
    pub(crate) fn let_go_of_every_program(&self) {
        self.locked_by_program_id().clear();
        self.locked_names_held_by_program_id().clear();
    }

    /// How many programs the helper keeps.
    #[cfg(test)]
    pub(crate) fn programs_kept(&self) -> usize {
        self.locked_by_program_id().len()
    }

    /// The extent the program `program_id` follows; `None` for a program
    /// the helper does not keep, or one that follows none.
    #[cfg(test)]
    pub(crate) fn extent_followed_by(&self, program_id: u64) -> Option<EscalateRequestExtent> {
        let program = self.program(program_id)?;
        let program = locked(&program);
        program.current.as_ref()?.resolved.extent
    }

    /// Stop waiting for the GPU times of every tick the program `program_id`
    /// ran, as a program waiting on more ticks than it keeps stops waiting
    /// for its oldest.
    #[cfg(test)]
    pub(crate) fn stop_waiting_for_the_gpu_times_of_every_tick(
        &self,
        program_id: u64,
        pass_lists: &mut PassListsOfOneHelper,
    ) {
        if let Some(program) = self.program(program_id) {
            stop_waiting_for_the_ticks_past(
                &mut locked(&program).ticks_awaiting_their_gpu_times,
                0,
                pass_lists,
            );
        }
    }

    /// Whether any program of the helper holds textures under `name`.
    pub(crate) fn a_program_holds_textures_under(&self, name: &str) -> bool {
        self.locked_names_held_by_program_id()
            .values()
            .any(|names| names.iter().any(|held| held == name))
    }

    /// Note `names`, the names a declaration of the program `program_id`
    /// waiting to be installed holds with those of the one it runs, as held
    /// by the program from now on, so no one-shot takes one before the
    /// declaration is installed.
    fn hold_the_names_of_a_pending_declaration(&self, program_id: u64, names: Vec<String>) {
        self.locked_names_held_by_program_id()
            .insert(program_id, names);
    }

    /// Note the names the program `program_id` now holds textures under,
    /// having `let_go_of` release what is held under those it held before
    /// that neither it nor any other program of the helper names now. Each
    /// of those stays the program's until its textures are let go of, so a
    /// one-shot on the escalate worker takes none of them up in between.
    fn note_the_names_held_by(
        &self,
        program_id: u64,
        names: Vec<String>,
        let_go_of: impl FnOnce(&[String]),
    ) {
        let no_longer_named: Vec<String> = {
            let mut names_held_by_program_id = self.locked_names_held_by_program_id();
            let held_before = names_held_by_program_id
                .insert(program_id, names.clone())
                .unwrap_or_default();
            let no_longer_named: Vec<String> = held_before
                .into_iter()
                .filter(|name| {
                    !names_held_by_program_id
                        .values()
                        .any(|names| names.contains(name))
                })
                .collect();
            if let Some(held) = names_held_by_program_id.get_mut(&program_id) {
                held.extend(no_longer_named.iter().cloned());
            }
            no_longer_named
        };
        let_go_of(&no_longer_named);
        self.locked_names_held_by_program_id()
            .insert(program_id, names);
    }
}

fn locked(program: &Mutex<FrameProgramRetained>) -> MutexGuard<'_, FrameProgramRetained> {
    program.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Declare the retained frame program `request` names: resolved once, as
/// [`resolve_a_frame_program`] resolves it, and its deltas' arena laid out,
/// as [`lay_out_the_arena`] lays it out, before anything is retained or an
/// epoch is numbered, so a refused declaration leaves the program as it
/// was. A declaration naming a texture the engine holds for a one-shot of
/// the helper under a name is refused naming it: a retained program and a
/// one-shot never share a name. A declaration the same as the program's
/// latest, which no registration it was resolved against has been released
/// from since, is answered with that one's epoch. Any other is numbered the
/// program's next epoch: a program the helper has not declared, or whose
/// ticks run no declaration, runs it from its next delta, and one whose
/// ticks run an earlier declaration keeps running that one until a delta
/// names the new epoch. The reply names the program's id, the epoch, the
/// layout of its deltas and the channel the helper hands them over, which
/// the helper's first declaration of a retained program creates; a
/// declaration whose channel cannot be created is refused before anything
/// is resolved.
pub(super) fn declare_a_retained_frame_program(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    frame_program_epochs: &FrameProgramEpochsOfOneNode,
    request_id: String,
    request: EscalateRequestDeclareFrameProgram,
) -> EscalateResponse {
    let retained = registry
        .frame_program_channel_of_the_helper()
        .service_names_created_at_the_first_retained_declaration()
        .map_err(|refusal| {
            refused_as_the_program(
                &frame_program_epochs.identity_of(request.program.as_deref().unwrap_or_default()),
                refusal,
            )
        })
        .and_then(|channel| {
            retain_a_declaration(sandbox, registry, frame_program_epochs, request, channel)
        });
    match retained {
        Ok(retained) => EscalateResponse::Ok(EscalateResponseOk {
            request_id,
            frame_program: Some(retained),
            ..Default::default()
        }),
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id,
            message: format!("declare_frame_program failed: {refusal}"),
        }),
    }
}

/// The declaration `request` without what differs from one declaration of a
/// program to the next that declares the same.
fn declared_as(request: &EscalateRequestDeclareFrameProgram) -> EscalateRequestDeclareFrameProgram {
    EscalateRequestDeclareFrameProgram {
        request_id: String::new(),
        ..request.clone()
    }
}

fn retain_a_declaration(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    frame_program_epochs: &FrameProgramEpochsOfOneNode,
    request: EscalateRequestDeclareFrameProgram,
    channel: Option<FrameProgramChannelServiceNames>,
) -> Result<EscalateResponseFrameProgramRetained> {
    let name = request.program.clone().unwrap_or_default();
    let identity = frame_program_epochs.identity_of(&name);
    let declared_as = declared_as(&request);
    let resolved = resolve_a_frame_program(sandbox, registry, request)
        .map_err(|refusal| refused_as_the_program(&identity, refusal))?;
    refuse_a_name_a_one_shot_holds(registry, &resolved)
        .map_err(|refusal| refused_as_the_program(&identity, refusal))?;
    let layout = lay_out_the_arena(
        resolved.per_frame_values_to_lay_out(),
        resolved
            .selectors
            .iter()
            .map(|selector| (selector.name.clone(), selector.candidates().len()))
            .collect(),
    )
    .map_err(|refusal| refused_as_the_program(&identity, refusal))?;
    let programs = registry.frame_programs_of_the_helper();
    let kept = frame_program_epochs.latest_of(&name).and_then(|latest| {
        programs
            .program(latest.program_id)
            .map(|kept| (latest, kept))
    });
    if let Some((latest, kept)) = &kept {
        let kept = locked(kept);
        let latest_declaration = kept.pending.as_ref().or(kept.current.as_ref());
        if let Some(latest_declaration) = latest_declaration
            && latest_declaration.epoch == latest.epoch
            && latest_declaration.declared_as == declared_as
            && kept.invalidated.is_none()
            && latest_declaration
                .resolved
                .a_registration_released_since(registry)
                .is_none()
        {
            return Ok(reply_naming(latest.program_id, latest_declaration, channel));
        }
    }
    let numbered = frame_program_epochs.number_a_new_declaration_of(&name)?;
    let declaration = FrameProgramOfOneEpoch {
        epoch: numbered.epoch,
        declared_as,
        resolved,
        layout,
        imported_versions_leased: ImportedVersionsLeasedByEachSlot::default(),
    };
    let reply = reply_naming(numbered.program_id, &declaration, channel);
    match kept {
        Some((_, kept)) => {
            let mut kept = locked(&kept);
            if let Some(current) = &kept.current {
                let mut names = current.resolved.names_the_engine_holds_textures_under();
                for name in declaration.resolved.names_held_under() {
                    if !names.iter().any(|held| held == name) {
                        names.push(name.to_string());
                    }
                }
                programs.hold_the_names_of_a_pending_declaration(numbered.program_id, names);
                kept.pending = Some(declaration);
            } else {
                install(
                    sandbox,
                    registry,
                    numbered.program_id,
                    &mut kept,
                    declaration,
                );
            }
        }
        None => {
            let mut retained = FrameProgramRetained {
                name,
                current: None,
                pending: None,
                invalidated: None,
                latest_tick: None,
                ticks_awaiting_their_gpu_times: VecDeque::new(),
            };
            install(
                sandbox,
                registry,
                numbered.program_id,
                &mut retained,
                declaration,
            );
            programs
                .locked_by_program_id()
                .insert(numbered.program_id, Arc::new(Mutex::new(retained)));
        }
    }
    tracing::debug!(
        program = identity,
        program_id = numbered.program_id,
        epoch = numbered.epoch,
        "a frame program is retained"
    );
    Ok(reply)
}

/// Refuse `resolved`, a retained program, naming a name the engine holds
/// textures under for the helper's one-shots: one it holds that no retained
/// program of the helper names.
fn refuse_a_name_a_one_shot_holds(
    registry: &EscalateHandleRegistry,
    resolved: &FrameProgramResolved,
) -> Result<()> {
    let programs = registry.frame_programs_of_the_helper();
    let held_for_the_helper = registry.locked_one_off_acquisitions_held_for_the_helper();
    for name in resolved.names_held_under() {
        if held_for_the_helper.holds_textures_for_its_pass_lists_under(name)
            && !programs.a_program_holds_textures_under(name)
        {
            return Err(Error::GpuError(format!(
                "`{name}` names textures the engine holds for a one-shot of this node; a \
                 retained program and a one-shot never share a name"
            )));
        }
    }
    Ok(())
}

/// Refuse `resolved`, a one-shot, naming a name a retained program of the
/// helper holds textures under: a retained program and a one-shot never
/// share a name.
pub(super) fn refuse_a_name_a_retained_program_holds(
    registry: &EscalateHandleRegistry,
    resolved: &FrameProgramResolved,
) -> Result<()> {
    let programs = registry.frame_programs_of_the_helper();
    for name in resolved.names_held_under() {
        if programs.a_program_holds_textures_under(name) {
            return Err(Error::GpuError(format!(
                "`{name}` names textures a retained frame program of this node holds; a \
                 retained program and a one-shot never share a name"
            )));
        }
    }
    Ok(())
}

/// `refusal` of the program `identity` names, prefixed by it.
fn refused_as_the_program(identity: &str, refusal: Error) -> Error {
    match refusal {
        Error::GpuError(message) => Error::GpuError(format!("{identity}: {message}")),
        other => Error::GpuError(format!("{identity}: {other}")),
    }
}

/// The reply naming `declaration` of the program `program_id`, whose deltas
/// travel `channel`.
fn reply_naming(
    program_id: u64,
    declaration: &FrameProgramOfOneEpoch,
    channel: Option<FrameProgramChannelServiceNames>,
) -> EscalateResponseFrameProgramRetained {
    EscalateResponseFrameProgramRetained {
        program_id,
        epoch: declaration.epoch,
        layout_version: FRAME_PROGRAM_DELTA_LAYOUT_VERSION,
        arena_bytes: declaration.layout.arena_bytes,
        slots: declaration.layout.slots_of_the_reply(),
        selectors: declaration.layout.selectors_of_the_reply(),
        histories: declaration.resolved.histories.clone(),
        imports: declaration
            .resolved
            .imports
            .iter()
            .map(|(resource, _)| *resource)
            .collect(),
        channel,
    }
}

/// Install `declaration` as the one `program`, numbered `program_id`, runs,
/// at a tick boundary: every texture the declaration it replaces held under
/// a name that no program of the helper names now is let go of, as a
/// changed shape lets one go, each held by any submission still reading it
/// until that completes.
fn install(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    program_id: u64,
    program: &mut FrameProgramRetained,
    declaration: FrameProgramOfOneEpoch,
) {
    registry
        .frame_programs_of_the_helper()
        .note_the_names_held_by(
            program_id,
            declaration.resolved.names_the_engine_holds_textures_under(),
            |no_longer_named| {
                let_go_of_what_the_pass_lists_hold_under(
                    sandbox,
                    registry,
                    no_longer_named.iter().map(String::as_str),
                );
            },
        );
    program.current = Some(declaration);
    program.invalidated = None;
}

/// The answer to `delta` refusing it for naming a program the helper did not
/// declare.
pub(crate) fn refused_naming_no_program(delta: &FrameProgramDelta) -> FrameProgramTickAnswered {
    DeltaRefused::naming_nothing(FrameProgramTickRefusal::NoSuchProgram).written_into(
        FrameProgramTickAnswered::of(
            delta.program_id,
            delta.epoch,
            delta.tick,
            FrameProgramTickOutcome::Refused,
        ),
    )
}

/// Run one tick of the retained program the delta `delta` names, with the
/// values its arena holds, as [`run_one_tick`] runs any program, submitting
/// in `turn`, and answer it. A delta naming the epoch of a declaration
/// waiting to be installed installs it first. Answered, before anything is
/// resolved: refused for a program the helper did not declare; stale for an
/// epoch other than the one the program runs, naming its latest;
/// invalidated for a program a registration it was resolved against has
/// been released since, naming it, from then on; and refused as
/// [`tick_of_the_delta`] refuses a delta, leaving the program as it was
/// apart from installing the declaration the delta's epoch names. A tick
/// refused as it runs names the pass that refused it. The program leases
/// the version each imported slot reads only once the tick runs: a tick
/// refused or dropped leaves it leasing the versions the last tick that ran
/// read, and a version the tick claimed is held on only by its submission,
/// where one was queued before the refusal. The answer names the frame each
/// export published, the CPU's timings, and the GPU time of each pass of
/// the program's earlier ticks found complete since its last answer that
/// carried them, by tick and pass. The answer to a tick that ran also names
/// how many of the node's frames are on the GPU, and how long the engine
/// blocked on the GPU's work for the helper since the one before it.
pub(crate) fn run_a_frame_program_tick(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    delta: &FrameProgramDelta,
    turn: FrameProgramTickTurnToSubmit,
) -> FrameProgramTickAnswered {
    let mut answered = registry
        .counting_its_host_waits_on_gpu_work(|| the_tick_answered(sandbox, registry, delta, turn));
    if matches!(
        answered.outcome(),
        Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed)
    ) {
        answered.host_waits_on_gpu_work_ns = registry.take_its_host_waits_on_gpu_work_ns();
        let frames_in_flight = registry
            .pass_lists_of_the_helper()
            .frames_in_flight(sandbox.host_inner())
            .unwrap_or_else(|failure| {
                tracing::warn!(tick = delta.tick, %failure, "the frames in flight were not read");
                0
            });
        answered.frames_in_flight = u32::try_from(frames_in_flight).unwrap_or(u32::MAX);
    }
    answered
}

/// The answer [`run_a_frame_program_tick`] gives, less what it counts over
/// the helper's other requests.
fn the_tick_answered(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    delta: &FrameProgramDelta,
    turn: FrameProgramTickTurnToSubmit,
) -> FrameProgramTickAnswered {
    let answer =
        |outcome| FrameProgramTickAnswered::of(delta.program_id, delta.epoch, delta.tick, outcome);
    let refused =
        |refusal: DeltaRefused| refusal.written_into(answer(FrameProgramTickOutcome::Refused));
    let Some(program) = registry
        .frame_programs_of_the_helper()
        .program(delta.program_id)
    else {
        return refused_naming_no_program(delta);
    };
    let mut program = locked(&program);
    if program
        .pending
        .as_ref()
        .is_some_and(|pending| pending.epoch == delta.epoch)
        && let Some(pending) = program.pending.take()
    {
        install(sandbox, registry, delta.program_id, &mut program, pending);
    }
    let latest_epoch = program
        .pending
        .as_ref()
        .or(program.current.as_ref())
        .map_or(0, |latest| latest.epoch);
    let FrameProgramRetained {
        name,
        current,
        invalidated,
        latest_tick,
        ticks_awaiting_their_gpu_times,
        ..
    } = &mut *program;
    let Some(current) = current
        .as_mut()
        .filter(|current| current.epoch == delta.epoch)
    else {
        let mut stale = answer(FrameProgramTickOutcome::StaleEpoch);
        stale.current_epoch = latest_epoch;
        return stale;
    };
    let with_the_latest_epoch = |mut answered: FrameProgramTickAnswered| {
        answered.current_epoch = latest_epoch;
        answered
    };
    if latest_tick.is_some_and(|latest| delta.tick <= latest) {
        return with_the_latest_epoch(refused(DeltaRefused::naming_nothing(
            FrameProgramTickRefusal::TickAlreadyPast,
        )));
    }
    *latest_tick = Some(delta.tick);
    if invalidated.is_none()
        && let Some(released) = current.resolved.a_registration_released_since(registry)
    {
        tracing::warn!(
            program = name.as_str(),
            ?released,
            "a frame program runs no more: a registration it was resolved against was released"
        );
        // A program that runs no more names no version: what it leased is
        // held on only by the submissions still reading it.
        current.imported_versions_leased.let_go_of_every_version();
        *invalidated = Some(match released {
            RegistrationReleased::ComputeKernel { pass, .. } => {
                DeltaRefused::naming_the_pass(FrameProgramTickRefusal::KernelReleased, Some(pass))
            }
            RegistrationReleased::OneOff { resource, .. } => DeltaRefused {
                refusal: FrameProgramTickRefusal::ResourceReleased,
                pass: None,
                subject: Some(resource),
            },
        });
    }
    if let Some(invalidated) = *invalidated {
        return with_the_latest_epoch(
            invalidated.written_into(answer(FrameProgramTickOutcome::Invalidated)),
        );
    }
    current
        .resolved
        .run_through_the_kernels_the_helper_registered_since(registry);
    let decode_started = std::time::Instant::now();
    let read_from_the_delta = tick_of_the_delta(sandbox, current, delta);
    let decode_ns = nanoseconds_of(decode_started.elapsed());
    let (tick, version_each_slot_reads) = match read_from_the_delta {
        Ok(TickOfTheDelta {
            tick,
            version_each_slot_reads,
        }) => (tick, version_each_slot_reads),
        Err(refusal) => {
            tracing::debug!(
                program = name.as_str(),
                tick = delta.tick,
                ?refusal,
                "a delta of a frame program is refused"
            );
            let mut refused_for_its_delta = refused(refusal);
            refused_for_its_delta.decode_ns = decode_ns;
            return with_the_latest_epoch(refused_for_its_delta);
        }
    };
    let mut answered = match run_one_tick(sandbox, registry, &mut current.resolved, tick, turn) {
        Ok(OneTickAnswered::Run(run)) => {
            current
                .imported_versions_leased
                .lease_the_versions_read(version_each_slot_reads);
            let answered = answer_of_a_run(delta, &run);
            ticks_awaiting_their_gpu_times.push_back(TickAwaitingItsGpuTimes {
                batch_number: run.batch_number,
                tick: delta.tick,
                passes_run: run.passes_run,
            });
            answered
        }
        Ok(OneTickAnswered::Dropped { batch_number, why }) => {
            let mut dropped = answer(match why {
                OneTickDropped::AtTheFramesInFlightBudget => {
                    FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget
                }
                OneTickDropped::EveryOutputSlotHeld => FrameProgramTickOutcome::EveryOutputSlotHeld,
            });
            dropped.batch_number = batch_number;
            dropped
        }
        Err(OneTickRefused {
            refused_by,
            refusal,
        }) => {
            tracing::warn!(
                program = name.as_str(),
                tick = delta.tick,
                ?refused_by,
                "a tick of a frame program is refused: {refusal}"
            );
            refused(match refused_by {
                Some(WhatRefusedATick::ResourceNotHeld(resource)) => {
                    DeltaRefused::naming_the_subject(
                        FrameProgramTickRefusal::ResourceNotHeld,
                        resource,
                    )
                }
                Some(WhatRefusedATick::PassReadingAnImportNamingNoFrame { pass, resource }) => {
                    match current.resolved.imports.iter().position(|(place, _)| {
                        usize::try_from(*place).is_ok_and(|place| place == resource)
                    }) {
                        Some(import) => DeltaRefused::naming_the_pass_and_the_subject(
                            FrameProgramTickRefusal::ImportedSlotNamesNoFrame,
                            Some(pass),
                            import,
                        ),
                        None => DeltaRefused::naming_the_pass(
                            FrameProgramTickRefusal::RunRefused,
                            Some(pass),
                        ),
                    }
                }
                Some(WhatRefusedATick::Pass(pass)) => {
                    DeltaRefused::naming_the_pass(FrameProgramTickRefusal::RunRefused, Some(pass))
                }
                None => DeltaRefused::naming_the_pass(FrameProgramTickRefusal::RunRefused, None),
            })
        }
    };
    answered.decode_ns = decode_ns;
    carry_the_gpu_times_found_complete(
        &mut registry.pass_lists_of_the_helper(),
        ticks_awaiting_their_gpu_times,
        &mut answered,
    );
    with_the_latest_epoch(answered)
}

/// The tick `delta` hands `current`, its values borrowed from its arena by
/// the program's layout. Refused, before anything of the program changes:
/// for a flag or a filled pad, a layout version or arena other than the
/// layout's, or a value not within the arena; for an extent where nothing
/// follows one; for a selector's choice past its candidates; for a draw's
/// viewport and scissor [`why_a_viewport_and_scissor_are_refused`] refuses
/// over its render area; for an imported frame no claim table here
/// publishes, one retired since, one its producer has since rehanded, or
/// one of a kind, format or usage other than its slot's; and for an extent
/// the program cannot follow, which the tick carries for [`run_one_tick`]
/// to follow. Each imported frame is held against its producer's reuse by
/// the one lease on its version, taken by the first tick naming it, and the
/// tick answers the version each import reads, for the program to lease in
/// place of those it leased before once the tick runs; an imported
/// slot that is all zero names no frame, and the tick imports nothing for it.
fn tick_of_the_delta<'delta>(
    sandbox: &GpuContextLimitedAccess,
    current: &FrameProgramOfOneEpoch,
    delta: &'delta FrameProgramDelta,
) -> std::result::Result<TickOfTheDelta<'delta>, DeltaRefused> {
    let not_the_layout =
        DeltaRefused::naming_nothing(FrameProgramTickRefusal::LayoutNotTheProgramsLayout);
    let layout = &current.layout;
    let resolved = &current.resolved;
    if delta.flags != 0
        || delta.pad != 0
        || delta.imported.iter().any(|slot| slot.ready_or_previous > 1)
        || delta.layout_version != FRAME_PROGRAM_DELTA_LAYOUT_VERSION
        || delta.arena_bytes_used != layout.arena_bytes
    {
        return Err(not_the_layout);
    }
    let arena = delta
        .arena
        .get(..layout.arena_bytes as usize)
        .ok_or(not_the_layout)?;
    let [width, height] = delta.extent;
    let follows_an_extent = resolved.follows_an_extent();
    if !follows_an_extent && delta.extent != [0, 0] {
        return Err(DeltaRefused::naming_nothing(
            FrameProgramTickRefusal::ExtentRefused,
        ));
    }
    let values_by_pass = layout
        .values_of_the_arena(arena, resolved.passes.len())
        .map_err(|_| not_the_layout)?;
    let choices = layout
        .choices_of_the_arena(arena)
        .map_err(|_| not_the_layout)?;
    for (selector, (choice, laid_out)) in choices.iter().zip(&layout.selectors).enumerate() {
        if u32::from(*choice) >= laid_out.candidates {
            return Err(DeltaRefused::naming_the_subject(
                FrameProgramTickRefusal::SelectorChoicePastItsCandidates,
                selector,
            ));
        }
    }
    refuse_a_viewport_or_scissor_of_the_tick(resolved, &values_by_pass)?;
    let mut version_each_slot_reads = Vec::with_capacity(resolved.imports.len());
    for (import, ((_, expected), slot)) in resolved.imports.iter().zip(&delta.imported).enumerate()
    {
        version_each_slot_reads.push(if *slot == FrameProgramDeltaImportedSlot::NONE {
            None
        } else {
            Some(
                current
                    .imported_versions_leased
                    .version_read(sandbox, import, *slot, expected)
                    .map_err(|refusal| DeltaRefused::naming_the_subject(refusal, import))?,
            )
        });
    }
    let (imported_surface_ids, imported_frames_claimed) = resolved
        .imports
        .iter()
        .zip(&version_each_slot_reads)
        .filter_map(|((place, _), named)| {
            named.as_ref().map(|slot| {
                (
                    (*place, slot.read.surface_id.clone()),
                    Arc::clone(&slot.read.lease),
                )
            })
        })
        .unzip();
    let extent_to_follow = follows_an_extent.then_some(EscalateRequestExtent { width, height });
    if extent_to_follow.is_some_and(|extent| !current.resolved.can_follow_the_extent(extent)) {
        return Err(DeltaRefused::naming_nothing(
            FrameProgramTickRefusal::ExtentRefused,
        ));
    }
    let tick = FrameProgramTick {
        frame_number: (delta.frame_number != 0).then_some(delta.frame_number),
        values_by_pass,
        enable_bits: Some(delta.pass_enabled),
        choices,
        histories_reset: delta.history_reset,
        imported_surface_ids,
        imported_frames_claimed,
        extent_to_follow,
    };
    Ok(TickOfTheDelta {
        tick,
        version_each_slot_reads,
    })
}

/// A tick read from its delta, and the version each imported slot reads,
/// by the slot's place among the program's imports, for the program to
/// lease once the tick runs.
struct TickOfTheDelta<'delta> {
    tick: FrameProgramTick<'delta>,
    version_each_slot_reads: Vec<Option<ImportedVersionReadByOneSlot>>,
}

/// Refuse a viewport and scissor among `values_by_pass` that
/// [`why_a_viewport_and_scissor_are_refused`] refuses over the render area of
/// the draw of `resolved` it is handed to, naming the pass.
fn refuse_a_viewport_or_scissor_of_the_tick(
    resolved: &FrameProgramResolved,
    values_by_pass: &[Option<PassValuesForOneTick<'_>>],
) -> std::result::Result<(), DeltaRefused> {
    for (pass, values) in values_by_pass.iter().enumerate() {
        let Some((viewport, scissor)) = values
            .as_ref()
            .and_then(PassValuesForOneTick::of_a_draw)
            .and_then(|draw| draw.viewport_and_scissor.as_ref())
        else {
            continue;
        };
        let refused = DeltaRefused::naming_the_pass(
            FrameProgramTickRefusal::ViewportOrScissorRefused,
            Some(pass),
        );
        let Some(PassKindResolvedOnce::Draw(draw)) =
            resolved.passes.get(pass).map(|resolved| &resolved.resolved)
        else {
            return Err(refused);
        };
        if let Some(why) = why_a_viewport_and_scissor_are_refused(viewport, scissor, draw.extent) {
            tracing::debug!(pass, why, "a delta's viewport and scissor are refused");
            return Err(refused);
        }
    }
    Ok(())
}

/// The answer to the tick `delta` names, which ran as `run`.
fn answer_of_a_run(delta: &FrameProgramDelta, run: &PassListRun) -> FrameProgramTickAnswered {
    let mut answered = FrameProgramTickAnswered::of(
        delta.program_id,
        delta.epoch,
        delta.tick,
        if run.answered_at_its_submit {
            FrameProgramTickOutcome::Submitted
        } else {
            FrameProgramTickOutcome::Completed
        },
    );
    answered.batch_number = run.batch_number;
    answered.cpu_ns_through_the_submit = nanoseconds_of(run.times.cpu_time_until_the_submit);
    answered.gpu_wait_ns = nanoseconds_of(run.times.gpu_wait);
    answered.host_waits_on_gpu_work_in_the_submission_ns =
        nanoseconds_of(run.times.blocked_on_the_gpu);
    answered.binding_resolution_ns = nanoseconds_of(run.binding_resolution);
    let mut exported_count = 0u32;
    for (entry, exported) in answered.exported.iter_mut().zip(&run.exported_frames) {
        *entry = match &exported.gpu_pool_slot_frame {
            Some(frame) => FrameProgramAnsweredExportedFrame::of(exported.resource, frame),
            None => FrameProgramAnsweredExportedFrame {
                export_index: exported.resource,
                ..FrameProgramAnsweredExportedFrame::NONE
            },
        };
        exported_count += 1;
    }
    answered.exported_count = exported_count;
    answered
}

/// Carry in `answered` the GPU time of each pass of each tick of
/// `ticks_awaiting` whose batch has completed since, by tick and pass, each
/// tick's behind the time of the whole tick, which counts the passes of it
/// the answer has no room for: an answer has room for every whole tick
/// first, and those left out are counted as lost. Then stop waiting for the
/// oldest ticks past the
/// [`TICKS_AWAITING_THEIR_GPU_TIMES`] a program keeps waiting for.
fn carry_the_gpu_times_found_complete(
    pass_lists: &mut PassListsOfOneHelper,
    ticks_awaiting: &mut VecDeque<TickAwaitingItsGpuTimes>,
    answered: &mut FrameProgramTickAnswered,
) {
    let mut completed_ticks = Vec::new();
    ticks_awaiting.retain(|awaiting| {
        let Some(completed) =
            pass_lists.take_the_gpu_times_kept_for_its_program(awaiting.batch_number)
        else {
            return true;
        };
        let mut each_pass = Vec::with_capacity(awaiting.passes_run.len());
        let mut not_named = 0;
        for timed in completed.gpu_time_of_each_pass.iter().flatten() {
            let Some(pass) = awaiting.passes_run.get(timed.place) else {
                continue;
            };
            // A place an answer cannot name, at or past the whole tick's
            // sentinel, is left out.
            match u16::try_from(*pass).ok().and_then(|pass| {
                FrameProgramAnsweredGpuTime::of_a_pass(
                    awaiting.tick,
                    pass,
                    nanoseconds_of(timed.time),
                )
            }) {
                Some(entry) => each_pass.push(entry),
                None => not_named += 1,
            }
        }
        completed_ticks.push(GpuTimesOfACompletedTick {
            tick: awaiting.tick,
            whole_tick: completed.gpu_execution.map(nanoseconds_of),
            each_pass,
            not_named,
        });
        false
    });
    carry_the_gpu_times_of(&completed_ticks, answered);
    stop_waiting_for_the_ticks_past(ticks_awaiting, TICKS_AWAITING_THEIR_GPU_TIMES, pass_lists);
}

/// The GPU times of one tick whose batch completed, in nanoseconds.
struct GpuTimesOfACompletedTick {
    tick: u64,
    /// The time of its whole submission; `None` when the queue writes no
    /// timestamps, and then no pass has one either.
    whole_tick: Option<u64>,
    /// An entry for each pass timed, in the program's order.
    each_pass: Vec<FrameProgramAnsweredGpuTime>,
    /// How many timed passes no entry can name.
    not_named: usize,
}

/// Fill `answered` with the times of `completed_ticks`, oldest first: each
/// whole tick's, then as many of its passes as leave room for the whole ticks
/// after it.
fn carry_the_gpu_times_of(
    completed_ticks: &[GpuTimesOfACompletedTick],
    answered: &mut FrameProgramTickAnswered,
) {
    let mut whole_ticks_to_come = completed_ticks
        .iter()
        .filter(|completed| completed.whole_tick.is_some())
        .count();
    let mut entries = Vec::with_capacity(answered.gpu_times.len());
    let mut lost = 0;
    for completed in completed_ticks {
        let room = answered
            .gpu_times
            .len()
            .saturating_sub(entries.len() + whole_ticks_to_come);
        let carried = completed.each_pass.len().min(room);
        let left_out = completed.each_pass.len() - carried + completed.not_named;
        lost += left_out;
        if let Some(gpu_ns) = completed.whole_tick {
            whole_ticks_to_come -= 1;
            entries.push(FrameProgramAnsweredGpuTime::of_the_whole_tick(
                completed.tick,
                gpu_ns,
                u32::try_from(left_out).unwrap_or(u32::MAX),
            ));
        }
        entries.extend_from_slice(&completed.each_pass[..carried]);
    }
    // Reached only by more whole ticks than an answer has entries.
    lost += entries.len().saturating_sub(answered.gpu_times.len());
    entries.truncate(answered.gpu_times.len());
    answered.gpu_times[..entries.len()].copy_from_slice(&entries);
    answered.gpu_times_count = entries.len() as u32;
    answered.gpu_times_lost = u32::try_from(lost).unwrap_or(u32::MAX);
}

/// Stop waiting for the GPU times of the oldest of `ticks_awaiting` past
/// the newest `kept`, the helper forgetting the batch of each, so neither
/// the batch nor its times are kept for an answer no tick will give.
fn stop_waiting_for_the_ticks_past(
    ticks_awaiting: &mut VecDeque<TickAwaitingItsGpuTimes>,
    kept: usize,
    pass_lists: &mut PassListsOfOneHelper,
) {
    let past = ticks_awaiting.len().saturating_sub(kept);
    pass_lists.forget_the_batches(
        ticks_awaiting
            .drain(..past)
            .map(|awaiting| awaiting.batch_number),
    );
}

/// `duration` in nanoseconds, the most a `u64` holds where it is longer.
pub(crate) fn nanoseconds_of(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_a_program_drops_stays_its_own_until_its_textures_are_let_go_of() {
        let programs = FrameProgramsOfOneHelper::default();
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        programs.note_the_names_held_by(1, names(&["kept", "dropped", "shared"]), |none| {
            assert!(none.is_empty(), "{none:?}");
        });
        programs.note_the_names_held_by(2, names(&["shared"]), |_| {});
        let mut let_go_of = Vec::new();
        programs.note_the_names_held_by(1, names(&["kept", "added"]), |no_longer_named| {
            let_go_of = no_longer_named.to_vec();
            for name in ["kept", "added", "dropped", "shared"] {
                assert!(programs.a_program_holds_textures_under(name), "{name}");
            }
        });
        assert_eq!(let_go_of, ["dropped"]);
        assert!(!programs.a_program_holds_textures_under("dropped"));
        assert!(programs.a_program_holds_textures_under("shared"));
    }

    /// Every whole tick's time is carried, however many passes the ticks
    /// before it ran, and says how many of its passes are left out.
    ///
    /// Fail-without-fix: carry each tick's passes ahead of its whole time, and
    /// the first tick's passes leave no room for either whole time.
    #[test]
    fn an_answer_carries_every_whole_tick_and_counts_the_passes_it_has_no_room_for() {
        let of_a_tick = |tick: u64, passes: u16| GpuTimesOfACompletedTick {
            tick,
            whole_tick: Some(1_000),
            each_pass: (0..passes)
                .filter_map(|pass| FrameProgramAnsweredGpuTime::of_a_pass(tick, pass, 10))
                .collect(),
            not_named: 0,
        };
        let mut answered =
            FrameProgramTickAnswered::of(1, 1, 3, FrameProgramTickOutcome::Submitted);
        carry_the_gpu_times_of(&[of_a_tick(1, 100), of_a_tick(2, 3)], &mut answered);
        let carried = answered.gpu_times_carried();
        assert_eq!(carried.len(), 64);
        let whole_ticks: Vec<(u64, u32)> = carried
            .iter()
            .filter(|time| time.is_of_the_whole_tick())
            .map(|time| (time.tick, time.passes_left_out))
            .collect();
        assert_eq!(whole_ticks, [(1, 38), (2, 3)]);
        assert_eq!(
            carried[1..63]
                .iter()
                .map(|time| (time.tick, time.pass))
                .collect::<Vec<_>>(),
            (0..62).map(|pass| (1, pass)).collect::<Vec<_>>(),
            "the first tick's passes, in the program's order, as many as fit"
        );
        assert_eq!(answered.gpu_times_lost, 41);

        let more_ticks_than_entries: Vec<_> = (0..70).map(|tick| of_a_tick(tick, 1)).collect();
        carry_the_gpu_times_of(&more_ticks_than_entries, &mut answered);
        assert_eq!(answered.gpu_times_carried().len(), 64);
        assert_eq!(answered.gpu_times_lost, 76, "70 passes and 6 whole ticks");
    }
}
