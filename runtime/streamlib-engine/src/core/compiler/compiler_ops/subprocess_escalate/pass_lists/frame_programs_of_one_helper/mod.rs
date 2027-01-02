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
#[cfg(test)]
use super::super::graphics::PassListsOfOneHelper;
use super::super::handle_lifecycle::{
    EscalateHandleRegistry, let_go_of_what_the_pass_lists_hold_under,
};
use super::frame_program_delta_layout::{
    FRAME_PROGRAM_DELTA_LAYOUT_VERSION, FrameProgramDeltaLayout, lay_out_the_arena,
};
use super::frame_program_ops::{
    OneTickAnswered, OneTickDropped, OneTickRefused, PassListRun, WhatRefusedATick, run_one_tick,
};
use super::frame_program_resolved::{
    FrameProgramResolved, RegistrationReleased, resolve_a_frame_program,
};
use super::imported_versions_leased::{
    ImportedVersionsLeasedByEachSlot, VersionsNotedOfTheLatestTick, VersionsTheLatestTickRead,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestDeclareFrameProgram;
#[cfg(test)]
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestExtent;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseFrameProgramRetained, EscalateResponseOk,
};
use crate::core::context::{FrameProgramTickTurnToSubmit, GpuContextLimitedAccess};
use crate::core::error::{Error, Result};
use crate::iceoryx2::{
    FrameProgramChannelServiceNames, FrameProgramDelta, FrameProgramTickAnswered,
    FrameProgramTickOutcome, FrameProgramTickRefusal,
};
use crate::vulkan::rhi::{
    locked_recording_the_wait, record_the_frames_in_flight_of_this_threads_node,
};

mod answers_of_the_ticks_that_ran;
mod gpu_times_an_answer_carries;
mod tick_read_from_a_delta;
mod what_submits_the_tick_under_way;

use answers_of_the_ticks_that_ran::{AnswerOfOneTick, TicksFailedOnceAnswered};
use tick_read_from_a_delta::{TickOfTheDelta, tick_of_the_delta};
use what_submits_the_tick_under_way::WhatSubmitsTheTickUnderWay;

/// What a recording calls the lock of one frame program.
const LOCK_OF_A_FRAME_PROGRAM: &str = "a frame program";

/// The frame programs one helper declared under a name, by id, and the
/// names each holds textures under, which one program's re-declaration lets
/// go of only where no other program of the helper names them.
#[derive(Default)]
pub(crate) struct FrameProgramsOfOneHelper {
    by_program_id: Mutex<HashMap<u64, Arc<Mutex<FrameProgramRetained>>>>,
    names_held_by_program_id: Mutex<HashMap<u64, Vec<String>>>,
    ticks_failed_once_answered: TicksFailedOnceAnswered,
    submits_the_tick_under_way: WhatSubmitsTheTickUnderWay,
    /// Held by a tick answered ahead of its submission that touches a one-off
    /// it reserved no value on, until it is submitted.
    one_offs_a_tick_is_yet_to_touch: Mutex<()>,
    versions_noted_of_the_latest_tick: VersionsNotedOfTheLatestTick,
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
    /// The latest tick a delta of any of its declarations named; `None` until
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
/// place of each pass it ran, as [`PassListRun::passes_run`] names them.
struct TickAwaitingItsGpuTimes {
    batch_number: u64,
    tick: u64,
    passes_run: Vec<Option<usize>>,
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

    /// Lock `held_by_a_tick`, which a tick of the helper holds until it is
    /// submitted, for another request of the helper: the tick is submitted
    /// without the members its compile waits for. A recording shows the wait
    /// under `named`.
    pub(crate) fn lock_what_a_tick_holds<'held, Held>(
        &self,
        named: &'static str,
        held_by_a_tick: &'held Mutex<Held>,
    ) -> MutexGuard<'held, Held> {
        self.submits_the_tick_under_way
            .lock_what_it_holds(named, held_by_a_tick)
    }

    /// Hold the helper's other requests back from its one-offs until the
    /// guard drops, for a tick answered ahead of its submission.
    pub(super) fn hold_the_one_offs_until_the_tick_is_submitted(&self) -> MutexGuard<'_, ()> {
        self.one_offs_a_tick_is_yet_to_touch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Return once no tick answered already is yet to touch a one-off of the
    /// helper, for a request that may: the tick is submitted without the
    /// members its compile waits for.
    pub(crate) fn have_a_tick_answered_submitted_ahead_of_a_request(&self) {
        drop(self.lock_what_a_tick_holds(
            "what a tick is yet to submit",
            &self.one_offs_a_tick_is_yet_to_touch,
        ));
    }

    /// Take what was noted of the versions of imported frames the helper's
    /// latest tick read, for the line its answer logs; nothing while that line
    /// is not logged.
    pub(crate) fn take_what_was_noted_of_the_versions_the_latest_tick_read(
        &self,
    ) -> VersionsTheLatestTickRead {
        self.versions_noted_of_the_latest_tick.take()
    }

    /// Have each program resolved against a registration the helper has
    /// released run no more, letting go of the frames its imports last read:
    /// one never ticked again would keep them from their producers. A tick
    /// under way is submitted first, without the members its compile waits
    /// for.
    pub(crate) fn invalidate_each_resolved_against_a_registration_released(
        &self,
        registry: &EscalateHandleRegistry,
    ) {
        let programs: Vec<_> = self.locked_by_program_id().values().cloned().collect();
        for program in programs {
            let mut program = self.lock_what_a_tick_holds(LOCK_OF_A_FRAME_PROGRAM, &program);
            let FrameProgramRetained {
                name,
                current,
                invalidated,
                ..
            } = &mut *program;
            if let Some(current) = current {
                invalidate_once_a_registration_was_released(name, current, invalidated, registry);
            }
        }
    }

    /// Let go of every program, as the helper's teardown does.
    pub(crate) fn let_go_of_every_program(&self) {
        self.locked_by_program_id().clear();
        self.locked_names_held_by_program_id().clear();
    }

    /// How many of the helper's ticks failed once answered.
    #[cfg(test)]
    pub(crate) fn ticks_failed_once_answered(&self) -> u64 {
        self.ticks_failed_once_answered.counted()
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
            gpu_times_an_answer_carries::stop_waiting_for_the_ticks_past(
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

/// Have `current`, the declaration the program `name` runs, run no more once
/// a registration it was resolved against was released: `invalidated` names it
/// from then on, and every version it leased is held on only by the
/// submissions still reading it.
fn invalidate_once_a_registration_was_released(
    name: &str,
    current: &mut FrameProgramOfOneEpoch,
    invalidated: &mut Option<DeltaRefused>,
    registry: &EscalateHandleRegistry,
) {
    if invalidated.is_some() {
        return;
    }
    let Some(released) = current.resolved.a_registration_released_since(registry) else {
        return;
    };
    tracing::debug!(
        program = name,
        ?released,
        "a frame program runs no more: a registration it was resolved against was released"
    );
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

#[cfg(test)]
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
        let kept = programs.lock_what_a_tick_holds(LOCK_OF_A_FRAME_PROGRAM, kept);
        let latest_declaration = kept.pending.as_ref().or(kept.current.as_ref());
        if let Some(latest_declaration) = latest_declaration
            && latest_declaration.epoch == latest.epoch
            && latest_declaration.declared_as == declared_as
            && (kept.pending.is_some() || kept.invalidated.is_none())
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
            let mut kept = programs.lock_what_a_tick_holds(LOCK_OF_A_FRAME_PROGRAM, &kept);
            if let Some(current) = &kept.current {
                let mut names = current.resolved.names_the_engine_holds_textures_under();
                for name in declaration.resolved.names_held_under() {
                    if !names.iter().any(|held| *held == name) {
                        names.push(name.into_owned());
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
        if held_for_the_helper.holds_textures_for_its_pass_lists_under(&name)
            && !programs.a_program_holds_textures_under(&name)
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
        if programs.a_program_holds_textures_under(&name) {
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
/// export published, the frame each import read, each pixel buffer the GPU
/// reads after it, which the helper's write of one waits for, the CPU's
/// timings, and the GPU time of each pass of the program's earlier ticks found
/// complete since its last answer that carried them, by tick and pass. The
/// answer to a tick that ran also names how many of the node's frames are on
/// the GPU, and how long the engine blocked on the GPU's work for the helper
/// since the one before it.
///
/// A tick [`run_one_tick`] answers at its collection is handed to
/// `answer_at_its_collection`, at most once, and the same answer is returned
/// once the tick is submitted. One that fails after is not taken back: its
/// failure is logged and counted, and the next tick of any program of the
/// helper is refused, once.
pub(crate) fn run_a_frame_program_tick(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    delta: &FrameProgramDelta,
    turn: FrameProgramTickTurnToSubmit<'_>,
    answer_at_its_collection: &mut dyn FnMut(&FrameProgramTickAnswered),
) -> FrameProgramTickAnswered {
    let host_waits = registry.counting_this_threads_host_waits_on_gpu_work();
    let with_what_it_counts = |mut answered: FrameProgramTickAnswered| {
        if !matches!(
            answered.outcome(),
            Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed)
        ) {
            return answered;
        }
        host_waits.count_those_so_far();
        answered.host_waits_on_gpu_work_ns = registry.take_its_host_waits_on_gpu_work_ns();
        match registry
            .pass_lists_of_the_helper()
            .frames_in_flight(sandbox.host_inner())
        {
            Ok(frames_in_flight) => {
                answered.frames_in_flight = u32::try_from(frames_in_flight).unwrap_or(u32::MAX);
                record_the_frames_in_flight_of_this_threads_node(answered.frames_in_flight);
            }
            Err(failure) => {
                tracing::warn!(tick = delta.tick, %failure, "the frames in flight were not read");
            }
        }
        answered
    };
    let mut answered_at_its_collection = None;
    let answered = the_tick_answered(sandbox, registry, delta, turn, &mut |answered| {
        let answered = with_what_it_counts(answered);
        answer_at_its_collection(&answered);
        answered_at_its_collection = Some(answered);
    });
    answered_at_its_collection.unwrap_or_else(|| with_what_it_counts(answered))
}

/// The answer [`run_a_frame_program_tick`] gives, less what it counts over
/// the helper's other requests, handed to `answer_at_its_collection` first
/// where the tick is answered there.
fn the_tick_answered(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    delta: &FrameProgramDelta,
    turn: FrameProgramTickTurnToSubmit<'_>,
    answer_at_its_collection: &mut dyn FnMut(FrameProgramTickAnswered),
) -> FrameProgramTickAnswered {
    let answer =
        |outcome| FrameProgramTickAnswered::of(delta.program_id, delta.epoch, delta.tick, outcome);
    let refused =
        |refusal: DeltaRefused| refusal.written_into(answer(FrameProgramTickOutcome::Refused));
    let programs = registry.frame_programs_of_the_helper();
    let Some(program) = programs.program(delta.program_id) else {
        return refused_naming_no_program(delta);
    };
    programs
        .submits_the_tick_under_way
        .note(turn.what_submits_its_compile());
    let mut program = locked_recording_the_wait(LOCK_OF_A_FRAME_PROGRAM, &program);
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
    let ticks_failed_once_answered = &programs.ticks_failed_once_answered;
    if ticks_failed_once_answered.take_the_refusal_of_the_next_tick() {
        return with_the_latest_epoch(refused(DeltaRefused::naming_nothing(
            FrameProgramTickRefusal::RunRefused,
        )));
    }
    invalidate_once_a_registration_was_released(name, current, invalidated, registry);
    if let Some(invalidated) = *invalidated {
        return with_the_latest_epoch(
            invalidated.written_into(answer(FrameProgramTickOutcome::Invalidated)),
        );
    }
    current
        .resolved
        .run_through_the_kernels_the_helper_registered_since(registry);
    let decode_started = std::time::Instant::now();
    let read_from_the_delta = tick_of_the_delta(
        sandbox,
        current,
        delta,
        &programs.versions_noted_of_the_latest_tick,
    );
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
    let mut answer_of_the_tick = AnswerOfOneTick {
        registry,
        delta,
        decode_ns,
        latest_epoch,
        imported_versions_leased: &mut current.imported_versions_leased,
        version_each_slot_reads,
        ticks_awaiting_their_gpu_times,
        answered: None,
    };
    let ran = run_one_tick(
        sandbox,
        registry,
        &mut current.resolved,
        tick,
        turn,
        Some(&mut |run: &PassListRun| {
            answer_at_its_collection(answer_of_the_tick.of_the_run(run));
        }),
    );
    if let Some(answered) = answer_of_the_tick.answered {
        match ran {
            Ok(OneTickAnswered::Run(mut run)) => {
                answer_of_the_tick.await_the_gpu_times_of(&mut run);
            }
            Ok(OneTickAnswered::Dropped { .. }) => {}
            Err(OneTickRefused { refusal, .. }) => {
                ticks_failed_once_answered.note(name, delta, &refusal);
            }
        }
        return answered;
    }
    let answered = match ran {
        Ok(OneTickAnswered::Run(mut run)) => {
            answer_of_the_tick.await_the_gpu_times_of(&mut run);
            return answer_of_the_tick.of_the_run(&run);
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
            let import_at = |resource: usize| {
                current
                    .resolved
                    .imports
                    .iter()
                    .position(|(place, _)| *place as usize == resource)
            };
            refused(match refused_by {
                Some(WhatRefusedATick::ResourceNotHeld(resource)) => {
                    DeltaRefused::naming_the_subject(
                        FrameProgramTickRefusal::ResourceNotHeld,
                        resource,
                    )
                }
                Some(WhatRefusedATick::ImportNotCopied(resource)) => {
                    match import_at(resource as usize) {
                        Some(import) => DeltaRefused::naming_the_subject(
                            FrameProgramTickRefusal::RunRefused,
                            import,
                        ),
                        None => DeltaRefused::naming_nothing(FrameProgramTickRefusal::RunRefused),
                    }
                }
                Some(WhatRefusedATick::PassReadingAnImportNamingNoFrame { pass, resource }) => {
                    match import_at(resource) {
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
    answer_of_the_tick.with_what_every_answer_carries(answered)
}

/// `duration` in nanoseconds, the most a `u64` holds where it is longer.
pub(crate) fn nanoseconds_of(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
