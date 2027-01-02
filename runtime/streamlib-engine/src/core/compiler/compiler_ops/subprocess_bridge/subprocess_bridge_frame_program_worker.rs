// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bridge's frame program worker: started when the helper's first
//! declaration of a retained frame program creates its shared-memory
//! channel, it answers each tick handed over on it, on a thread of its own so
//! a tick never waits behind a request queued for the escalate worker.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::Instant;

use parking_lot::Mutex;

use super::ParentSideOfOneSubprocessBridgeSharedByItsThreads;
use super::host_wait_on_the_gpu_logged::{A_FRAME_PROGRAM_TICK, log_a_host_wait_on_the_gpu};
use super::subprocess_bridge_reader_and_escalate_workers::spawn_a_bridge_thread;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    nanoseconds_of, refused_naming_no_program, run_a_frame_program_tick,
};
use crate::core::context::{
    FrameProgramTickAtTheCompilePoint, FrameProgramTickTurnToSubmit, FrameProgramWorkerNumber,
    GpuContextLimitedAccess, ProjectClock, RenderSubmissionsOfOneNode, machine_monotonic_now_ns,
};
use crate::core::error::{Error, Result};
use crate::iceoryx2::{
    FrameProgramChannelOfTheEngine, FrameProgramChannelWorkerWake, FrameProgramDelta,
    FrameProgramTickAnswered, FrameProgramTickOutcome, FrameProgramTickRefusal, Iceoryx2Node,
};
use crate::vulkan::rhi::{
    naming_whose_work_this_thread_submits, timing_this_threads_host_waits_on_gpu_work,
};

/// What runs the tick a delta of a retained frame program hands over and
/// answers it: through the callback it is handed, at most once, where it
/// answers a tick ahead of its submission, and by what it returns, the same
/// answer again where it did.
///
/// The engine's own tick in production; a stand-in under test, so the frame
/// program worker is exercised without a GPU device.
pub(crate) type FrameProgramTickDispatch = Arc<
    dyn Fn(
            &FrameProgramDelta,
            &mut dyn FnMut(&FrameProgramTickAnswered),
        ) -> FrameProgramTickAnswered
        + Send
        + Sync,
>;

/// What fails the helper's node, saying why.
pub(crate) type FailTheNode = Arc<dyn Fn(String) + Send + Sync>;

/// The frame program worker once the helper's channel is created: its
/// thread, the wake its bridge's teardown ends its wait through, and the
/// lock each tick it runs holds.
#[derive(Default)]
pub(crate) struct FrameProgramWorkerStarted {
    pub(super) thread: Option<JoinHandle<()>>,
    pub(super) wake: Option<FrameProgramChannelWorkerWake>,
    /// Held by the worker around each tick, from its look at whether the
    /// helper was given up on to its answer; the bridge's teardown takes it
    /// once the helper is given up on, so no tick runs past it.
    pub(super) tick_running: Arc<Mutex<()>>,
    /// Whose ticks the worker answers, which leaves its project's compile
    /// point at its bridge's teardown.
    pub(super) ticks_of_the_node: Option<FrameProgramTicksOfOneNode>,
    /// How the worker's next wait on its channel ends, for a test.
    #[cfg(test)]
    pub(super) its_next_wait: Option<crate::iceoryx2::TheNextWaitForTests>,
}

/// Wake the frame program worker `frame_program_worker` holds, whose
/// helper `parent_side` must already have given up on, take its node off its
/// project's compile point, and wait out the tick it runs, if it runs one: no
/// tick runs once this returns, and it never joins the worker.
pub(super) fn tear_the_frame_program_worker_down(
    parent_side: &ParentSideOfOneSubprocessBridgeSharedByItsThreads,
    frame_program_worker: &Mutex<FrameProgramWorkerStarted>,
) {
    debug_assert!(parent_side.the_subprocess_was_given_up_on());
    let tick_running = {
        let started = frame_program_worker.lock();
        if let Some(wake) = &started.wake {
            wake.wake();
        }
        // A tick waiting in its collection is submitted without the members
        // it waits for, and one the worker is about to hand in is refused, so
        // the wait below never waits on another member.
        if let Some(ticks_of_the_node) = &started.ticks_of_the_node {
            ticks_of_the_node.leave();
        }
        Arc::clone(&started.tick_running)
    };
    drop(tick_running.lock());
}

/// Whose frame program ticks one worker answers, and where they are
/// compiled: at the compile point of its project's clock while it is on the
/// beat, as the worker numbered there.
#[derive(Clone)]
pub(crate) struct FrameProgramTicksOfOneNode {
    node_run_id: String,
    /// None for a node run outside a project.
    at_the_compile_point: Option<FrameProgramWorkerAtTheCompilePoint>,
    /// The channel the worker's ticks come over, once it runs.
    channel: Arc<OnceLock<Weak<FrameProgramChannelOfTheEngine>>>,
}

/// A worker at its project's compile point: the clock of the node's project,
/// and the number its compile point gave the worker.
#[derive(Clone)]
struct FrameProgramWorkerAtTheCompilePoint {
    project_clock: Arc<ProjectClock>,
    worker_number: FrameProgramWorkerNumber,
}

impl FrameProgramTicksOfOneNode {
    /// The ticks of the node `node_run_id` a new worker answers, numbered at
    /// the compile point of `project_clock`, its project's clock.
    pub(crate) fn of_a_new_worker(
        node_run_id: String,
        project_clock: Option<Arc<ProjectClock>>,
    ) -> Self {
        let at_the_compile_point = project_clock.map(|project_clock| {
            let worker_number = project_clock
                .frame_program_compile_point()
                .number_a_new_worker();
            FrameProgramWorkerAtTheCompilePoint {
                project_clock,
                worker_number,
            }
        });
        Self {
            node_run_id,
            at_the_compile_point,
            channel: Arc::default(),
        }
    }

    /// The worker hands its project's compile point no more ticks, even one
    /// it is about to hand in.
    fn leave(&self) {
        if let Some(FrameProgramWorkerAtTheCompilePoint {
            project_clock,
            worker_number,
        }) = &self.at_the_compile_point
        {
            project_clock
                .frame_program_compile_point()
                .a_member_leaves(&self.node_run_id, *worker_number);
        }
    }
}

/// What each tick of one node runs against, shared by every tick of it.
struct WhatANodesFrameProgramTicksRunAgainst {
    sandbox: GpuContextLimitedAccess,
    render_submissions: Option<RenderSubmissionsOfOneNode>,
    node_run_id: String,
}

impl WhatANodesFrameProgramTicksRunAgainst {
    /// Log what the tick `delta` asked for was `answered` and how long it
    /// waited for that since `handed_in_at`, its collection's wait included,
    /// with every queue submission the device has made by then and what
    /// `registry` noted of the versions of imported frames it read.
    fn log_how_the_tick_was_answered(
        &self,
        registry: &EscalateHandleRegistry,
        delta: &FrameProgramDelta,
        answered: &FrameProgramTickAnswered,
        handed_in_at: Instant,
    ) {
        let versions_read = registry
            .frame_programs_of_the_helper()
            .take_what_was_noted_of_the_versions_the_latest_tick_read();
        tracing::debug!(
            target: "streamlib::frame_program_compile",
            node = self.node_run_id,
            program_id = delta.program_id,
            tick = delta.tick,
            frame_number = delta.frame_number,
            beat_tick = delta.beat_tick(),
            answered_after_us = handed_in_at.elapsed().as_micros() as u64,
            queue_submissions_of_the_device = self.sandbox.host_inner().queue_submission_count(),
            outcome = answered.outcome().map(tracing::field::debug),
            imported_versions_claimed = %serde_json::json!(versions_read.claimed),
            imported_versions_still_written = %serde_json::json!(versions_read.still_written),
            "a frame program's tick is answered"
        );
    }

    /// Run the tick `delta` asks of the program it names, on this thread,
    /// submitting its work in `turn`, publishing it as one of the project's
    /// render submissions as it is answered and logging how long it blocked on
    /// the GPU. A tick answered at its collection is handed to
    /// `answer_at_its_collection`, which returns to its submission.
    fn run_the_tick(
        &self,
        registry: &Arc<EscalateHandleRegistry>,
        delta: &FrameProgramDelta,
        turn: FrameProgramTickTurnToSubmit<'_>,
        handed_in_at: Instant,
        answer_at_its_collection: &mut dyn FnMut(&FrameProgramTickAnswered),
    ) -> FrameProgramTickAnswered {
        let tick_began_at_machine_ns = machine_monotonic_now_ns();
        let publish_as_a_render_submission = |answered: &FrameProgramTickAnswered| {
            self.log_how_the_tick_was_answered(registry, delta, answered, handed_in_at);
            if let Some(render_submissions) = &self.render_submissions {
                render_submissions.publish_the_tick_answered(
                    answered,
                    tick_began_at_machine_ns,
                    machine_monotonic_now_ns(),
                );
            }
        };
        let mut was_answered_at_its_collection = false;
        let (answered, waited) = timing_this_threads_host_waits_on_gpu_work(|| {
            naming_whose_work_this_thread_submits(
                self.sandbox.host_inner().recorder_of_its_project(),
                || vec![(self.node_run_id.clone(), delta.beat_tick())],
                || {
                    run_a_frame_program_tick(
                        &self.sandbox,
                        registry,
                        delta,
                        turn,
                        &mut |answered| {
                            publish_as_a_render_submission(answered);
                            answer_at_its_collection(answered);
                            was_answered_at_its_collection = true;
                        },
                    )
                },
            )
        });
        if answered.outcome() == Some(FrameProgramTickOutcome::StaleEpoch)
            || answered.refusal() == Some(FrameProgramTickRefusal::TickAlreadyPast)
        {
            tracing::warn!(
                node = self.node_run_id,
                program_id = delta.program_id,
                tick = delta.tick,
                epoch = delta.epoch,
                current_epoch = answered.current_epoch,
                "a frame program's tick is refused: it was built for an epoch or a tick already past"
            );
        }
        if !was_answered_at_its_collection {
            publish_as_a_render_submission(&answered);
        }
        log_a_host_wait_on_the_gpu(&self.node_run_id, A_FRAME_PROGRAM_TICK, waited);
        answered
    }
}

/// The engine's tick of each delta of the node `ticks_of_the_node` names,
/// run against the registry `registry` points at, each tick that runs
/// published through `render_submissions` as one of the project's render
/// submissions, and compiled at its project's compile point while the node
/// is on its beat; a registry gone with its bridge, or a tick handed in once
/// the node had left, answers the delta refused for naming no program.
pub(crate) fn the_engines_frame_program_tick(
    sandbox: GpuContextLimitedAccess,
    registry: Weak<EscalateHandleRegistry>,
    render_submissions: Option<RenderSubmissionsOfOneNode>,
    ticks_of_the_node: FrameProgramTicksOfOneNode,
) -> FrameProgramTickDispatch {
    let FrameProgramTicksOfOneNode {
        node_run_id,
        at_the_compile_point,
        channel,
    } = ticks_of_the_node;
    let run_against = WhatANodesFrameProgramTicksRunAgainst {
        sandbox,
        render_submissions,
        node_run_id,
    };
    Arc::new(move |delta, answer_at_its_collection| {
        let handed_in_at = Instant::now();
        let Some(registry) = registry.upgrade() else {
            return refused_naming_no_program(delta);
        };
        let Some(FrameProgramWorkerAtTheCompilePoint {
            project_clock,
            worker_number,
        }) = &at_the_compile_point
        else {
            return run_against.run_the_tick(
                &registry,
                delta,
                FrameProgramTickTurnToSubmit::of_a_tick_run_alone(),
                handed_in_at,
                answer_at_its_collection,
            );
        };
        match project_clock
            .frame_program_compile_point()
            .run_in_its_compile(
                &run_against.node_run_id,
                *worker_number,
                (delta.program_id, delta.frame_number, delta.beat_tick()),
                || project_clock.how_a_collection_of_frame_program_ticks_compiles(),
                || {
                    channel
                        .get()
                        .and_then(Weak::upgrade)
                        .is_some_and(|channel| channel.a_delta_waits())
                },
                |turn| {
                    run_against.run_the_tick(
                        &registry,
                        delta,
                        turn,
                        handed_in_at,
                        &mut *answer_at_its_collection,
                    )
                },
            ) {
            FrameProgramTickAtTheCompilePoint::Answered(answered) => *answered,
            FrameProgramTickAtTheCompilePoint::NotAMember => run_against.run_the_tick(
                &registry,
                delta,
                FrameProgramTickTurnToSubmit::of_a_tick_run_alone(),
                handed_in_at,
                answer_at_its_collection,
            ),
            // Its worker left as its helper was given up on, so the worker
            // publishes no answer to it.
            FrameProgramTickAtTheCompilePoint::Withdrawn => refused_naming_no_program(delta),
        }
    })
}

/// Have the helper's first retained declaration, through `registry`, create
/// its channel on `iceoryx2_node` and start its frame program worker,
/// ticking through `frame_program_tick_dispatch`, kept in
/// `frame_program_worker` with `ticks_of_the_node`, which its teardown
/// leaves. A worker that can answer no more fails the
/// helper's node through `registry`.
pub(crate) fn start_the_frame_program_worker_at_the_first_retained_declaration(
    registry: &Arc<EscalateHandleRegistry>,
    iceoryx2_node: Iceoryx2Node,
    parent_side: &Arc<ParentSideOfOneSubprocessBridgeSharedByItsThreads>,
    frame_program_tick_dispatch: FrameProgramTickDispatch,
    ticks_of_the_node: FrameProgramTicksOfOneNode,
    frame_program_worker: &Arc<Mutex<FrameProgramWorkerStarted>>,
) {
    let failing_registry = Arc::downgrade(registry);
    let fail_the_node: FailTheNode = Arc::new(move |reason| {
        if let Some(registry) = failing_registry.upgrade() {
            registry.fail_the_node(reason);
        }
    });
    let parent_side = Arc::clone(parent_side);
    let frame_program_worker = Arc::clone(frame_program_worker);
    registry
        .frame_program_channel_of_the_helper()
        .create_at_the_first_retained_declaration(
            iceoryx2_node,
            parent_side.node_run_id.clone(),
            Box::new(move |channel| {
                // Given up on is checked, and the worker spawned and kept, under
                // one hold: a teardown gives the helper up before it takes the
                // worker's thread under this hold, so either it takes the
                // thread spawned here or this sees the give-up and spawns none.
                let mut started = frame_program_worker.lock();
                if parent_side.the_subprocess_was_given_up_on() {
                    return Err(Error::Runtime(format!(
                        "the helper process hosting '{}' was given up on",
                        parent_side.node_run_id
                    )));
                }
                let wake = channel.a_wake_of_its_worker()?;
                #[cfg(test)]
                let its_next_wait = channel.its_next_wait();
                let channel = Arc::new(channel);
                ticks_of_the_node
                    .channel
                    .get_or_init(|| Arc::downgrade(&channel));
                let tick_running = Arc::clone(&started.tick_running);
                started.thread = Some(spawn_the_frame_program_worker(
                    channel,
                    FrameProgramWorkerTicking {
                        parent_side,
                        frame_program_tick_dispatch,
                        fail_the_node,
                        tick_running,
                    },
                )?);
                started.wake = Some(wake);
                started.ticks_of_the_node = Some(ticks_of_the_node);
                #[cfg(test)]
                {
                    started.its_next_wait = Some(its_next_wait);
                }
                Ok(())
            }),
        );
}

/// What the worker ticks through, and how it fails the node.
struct FrameProgramWorkerTicking {
    parent_side: Arc<ParentSideOfOneSubprocessBridgeSharedByItsThreads>,
    frame_program_tick_dispatch: FrameProgramTickDispatch,
    fail_the_node: FailTheNode,
    tick_running: Arc<Mutex<()>>,
}

/// Start the worker answering each tick handed over on `channel`.
fn spawn_the_frame_program_worker(
    channel: Arc<FrameProgramChannelOfTheEngine>,
    ticking: FrameProgramWorkerTicking,
) -> Result<JoinHandle<()>> {
    let node_run_id = ticking.parent_side.node_run_id.clone();
    spawn_a_bridge_thread("br-frm", &node_run_id, "frame program worker", move || {
        frame_program_worker_loop(&channel, &ticking);
    })
}

/// Answer each delta on `channel` with what the tick dispatch makes of it,
/// carrying the bytes the engine has read from the helper's sockets by then,
/// in arrival order, waiting on the channel between them with no timeout,
/// until the subprocess is given up on; its bridge's teardown wakes the
/// wait. Each tick holds the tick-running lock, one answered at its collection
/// until it is submitted, and a delta taken or ticked once the subprocess was
/// given up on is left unanswered. A channel that fails the
/// worker, or a tick that panics, fails the node, saying so.
fn frame_program_worker_loop(
    channel: &FrameProgramChannelOfTheEngine,
    ticking: &FrameProgramWorkerTicking,
) {
    let parent_side = &ticking.parent_side;
    loop {
        let mut panicked = None;
        let answered = channel.answer_each_delta_received(|delta, answer_now| {
            let _tick_running = ticking.tick_running.lock();
            if parent_side.the_subprocess_was_given_up_on() {
                return None;
            }
            let handling_started = std::time::Instant::now();
            let as_the_worker_answers = |answered: &FrameProgramTickAnswered| {
                let bytes_read = &parent_side.bytes_read_from_the_subprocess;
                FrameProgramTickAnswered {
                    bytes_read_from_the_helpers_sockets: bytes_read.every_byte(),
                    bytes_of_requests_read_from_the_helpers_sockets: bytes_read.bytes_of_requests(),
                    handled_ns: nanoseconds_of(handling_started.elapsed()),
                    ..*answered
                }
            };
            let ticked = std::panic::catch_unwind(AssertUnwindSafe(|| {
                parent_side.recorded_as_handling_a_tick(delta, |is_answered| {
                    (ticking.frame_program_tick_dispatch)(delta, &mut |answered| {
                        if !parent_side.the_subprocess_was_given_up_on() {
                            answer_now(as_the_worker_answers(answered));
                            is_answered();
                        }
                    })
                })
            }));
            if parent_side.the_subprocess_was_given_up_on() {
                return None;
            }
            match ticked {
                Ok(answered) => Some(as_the_worker_answers(&answered)),
                Err(panic) => {
                    panicked = Some(what_a_panic_says(&*panic));
                    None
                }
            }
        });
        if let Some(panic) = panicked {
            return leave_failing_the_node(
                ticking,
                Error::Runtime(format!("a tick panicked: {panic}")),
            );
        }
        if let Err(refusal) = answered {
            return leave_failing_the_node(ticking, refusal);
        }
        if parent_side.the_subprocess_was_given_up_on() {
            return;
        }
        if let Err(refusal) = channel.wait_for_a_delta() {
            return leave_failing_the_node(ticking, refusal);
        }
    }
}

/// What the panic `panic` carries, where it carries a message.
fn what_a_panic_says(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| message.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic carrying no message".to_string())
}

/// Fail the node of a helper not given up on, whose worker `refusal` ends.
fn leave_failing_the_node(ticking: &FrameProgramWorkerTicking, refusal: Error) {
    if ticking.parent_side.the_subprocess_was_given_up_on() {
        return;
    }
    let reason = format!(
        "the frame program worker of '{}' can answer no more ticks: {refusal}",
        ticking.parent_side.node_run_id
    );
    tracing::warn!("{reason}");
    (ticking.fail_the_node)(reason);
}
