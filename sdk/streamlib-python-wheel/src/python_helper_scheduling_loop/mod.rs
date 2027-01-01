// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper process's run loop: the engine's own scheduling loop, calling the
//! Python instance's callbacks in this process and taking the parent's
//! lifecycle commands between them.

use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use streamlib::sdk::context::BeatTickPublishedAfter;
use streamlib::sdk::execution::keep_this_process_at_its_full_rate_in_the_background;
use streamlib::sdk::execution::node_scheduling_loop::{
    NodeSchedulingLoopControl, NodeSchedulingLoopHost, RawWaitedDescriptor,
    run_continuous_scheduling_loop_on_its_project_clock,
    run_continuous_scheduling_loop_on_real_time, run_reactive_scheduling_loop,
};
use streamlib::sdk::execution::readable_descriptor_wait::{
    ReadableDescriptorsFound, wait_until_any_is_readable,
};
use streamlib::sdk::iceoryx2::{InputMailboxesInner, OutputWriterInner};

use crate::python_helper_project_clock::{
    HelperProcessProjectClock, beat_inbound_links_of_this_helpers_node,
    depth_of_this_helpers_node_in_each_step, helper_project_clock_beat_tick_published_after,
    helper_project_clock_step_open_to_its_node, this_helpers_project_is_recorded,
};
use crate::python_node_link_data_access::PythonNodeLinkDataAccess;

#[cfg(test)]
mod tests;

const PROCESS_FROM_THE_SCHEDULING_LOOP_METHOD: &str = "process_from_the_scheduling_loop";

const WAIT_FOR_ROOM_FOR_ANOTHER_FRAME_METHOD: &str = "wait_for_room_for_another_frame";

const BETWEEN_TWO_FRAMES_OF_THE_SCHEDULING_LOOP_METHOD: &str =
    "between_two_frames_of_the_scheduling_loop";

/// The calls of the node's per-frame function this helper has begun, each
/// numbered by the count so far.
static CALLS_OF_THE_PER_FRAME_FUNCTION_BEGUN: AtomicU64 = AtomicU64::new(0);

/// Whether a frame program left something undrawn in the latest call of the
/// per-frame function: an import read the frame before the one it was named, or
/// the frame was dropped.
static THE_LATEST_CALL_LEFT_A_PICTURE_UNDRAWN: AtomicBool = AtomicBool::new(false);

/// Note that a frame of the running call left something undrawn, so a reactive
/// node runs again a tick later though no input arrives. A frame on a thread
/// that runs no call, such as one the node started, notes nothing: its node
/// running again would not draw it.
pub(crate) fn note_a_picture_left_undrawn() {
    if the_frame_this_helper_runs().is_some() {
        THE_LATEST_CALL_LEFT_A_PICTURE_UNDRAWN.store(true, Ordering::Relaxed);
    }
}

/// The fewest frames in flight the engine is asked about room for another at:
/// it lets a project that names one go on without a wait.
const FEWEST_FRAMES_IN_FLIGHT_A_NODE_WAITS_AT: u32 = 2;

/// Whether the latest call of the per-frame function left as many frames on
/// the GPU as may keep the next from running.
static THE_NEXT_FRAME_MAY_HAVE_NO_ROOM: AtomicBool = AtomicBool::new(false);

/// How the engine answered a frame, as far as room for the next goes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum AFrameAnswered {
    /// It dropped the frame: the node had its budget of frames on the GPU.
    DroppedForWantOfRoom,
    /// The GPU still ran this many of the node's frames, this one among them.
    WithFramesInFlight(u32),
}

/// Note how a frame of the running call was answered; one on a thread that
/// runs no call notes nothing.
pub(crate) fn note_the_answer_to_a_frame(answered: AFrameAnswered) {
    let may_have_no_room = match answered {
        AFrameAnswered::DroppedForWantOfRoom => true,
        AFrameAnswered::WithFramesInFlight(frames) => {
            frames >= FEWEST_FRAMES_IN_FLIGHT_A_NODE_WAITS_AT
        }
    };
    if may_have_no_room && the_frame_this_helper_runs().is_some() {
        THE_NEXT_FRAME_MAY_HAVE_NO_ROOM.store(true, Ordering::Relaxed);
    }
}

/// Whether the latest call of the per-frame function left as many frames on
/// the GPU as may keep its next one from running.
pub(crate) fn the_next_frame_may_have_no_room() -> bool {
    THE_NEXT_FRAME_MAY_HAVE_NO_ROOM.load(Ordering::Relaxed)
}

/// Whether the latest call of the per-frame function left a picture undrawn.
pub(crate) fn a_picture_was_left_undrawn() -> bool {
    THE_LATEST_CALL_LEFT_A_PICTURE_UNDRAWN.load(Ordering::Relaxed)
}

thread_local! {
    /// The number of the call of the node's per-frame function this thread
    /// runs now; `None` while it runs none.
    static THE_CALL_THIS_THREAD_RUNS: std::cell::Cell<Option<NonZeroU64>> =
        const { std::cell::Cell::new(None) };
}

/// The number of the call of the node's per-frame function the calling thread
/// runs now, which each batch of graphics draws it sends names as its frame;
/// `None` while it runs none: in setup, in teardown, between calls, and on any
/// other thread, such as one the node started, whose draws belong to no frame.
pub(crate) fn the_frame_this_helper_runs() -> Option<NonZeroU64> {
    THE_CALL_THIS_THREAD_RUNS.with(std::cell::Cell::get)
}

/// Run `call` on this thread as the next call of the node's per-frame
/// function, numbering it for [`the_frame_this_helper_runs`] on this thread
/// while it runs.
pub(crate) fn run_as_the_next_call_of_the_per_frame_function<Answer>(
    call: impl FnOnce() -> Answer,
) -> Answer {
    let number =
        NonZeroU64::new(CALLS_OF_THE_PER_FRAME_FUNCTION_BEGUN.fetch_add(1, Ordering::Relaxed) + 1);
    THE_LATEST_CALL_LEFT_A_PICTURE_UNDRAWN.store(false, Ordering::Relaxed);
    THE_NEXT_FRAME_MAY_HAVE_NO_ROOM.store(false, Ordering::Relaxed);
    THE_CALL_THIS_THREAD_RUNS.with(|running| running.set(number));
    let answer = call();
    THE_CALL_THIS_THREAD_RUNS.with(|running| running.set(None));
    answer
}

const TAKE_THE_LIFECYCLE_COMMANDS_THAT_WOKE_THE_SCHEDULING_LOOP_METHOD: &str =
    "take_the_lifecycle_commands_that_woke_the_scheduling_loop";

/// What Python names a descriptor it waits on by: a file descriptor, or on Windows the handle of
/// an event object.
#[cfg(unix)]
pub(crate) type WaitedDescriptorNumber = std::os::fd::RawFd;
#[cfg(windows)]
pub(crate) type WaitedDescriptorNumber = isize;

/// How often a wait on Windows looks for a Python signal, which ends no wait there.
#[cfg(windows)]
const PYTHON_SIGNALS_ARE_LOOKED_FOR_EVERY: Duration = Duration::from_millis(50);

/// The longest a macOS helper's main thread waits on its descriptors before it
/// does what CoreMediaIO handed it.
#[cfg(target_os = "macos")]
const MAIN_RUN_LOOP_SERVED_EVERY: Duration = Duration::from_millis(50);

/// Have this helper's timed waits end on time, whatever window is in front: the loop's own, and
/// those a manual node makes itself.
#[pyfunction]
pub(crate) fn keep_this_helper_process_at_its_full_rate() {
    if let Err(refusal) = keep_this_process_at_its_full_rate_in_the_background() {
        tracing::warn!(%refusal, "this node may miss its rate while no window is in front");
    }
}

#[pyfunction]
#[pyo3(signature = (
    *,
    node_interpreter,
    link_data_access,
    lifecycle_command_arrival_fd,
    execution_mode,
    interval_ms,
    paced_by_real_time,
    project_clock_may_step,
))]
#[allow(
    clippy::too_many_arguments,
    reason = "each argument is a separate piece of the helper's scheduling state"
)]
pub(crate) fn run_the_scheduling_loop_of_this_helper(
    python: Python<'_>,
    node_interpreter: Py<PyAny>,
    link_data_access: Py<PythonNodeLinkDataAccess>,
    lifecycle_command_arrival_fd: WaitedDescriptorNumber,
    execution_mode: &str,
    interval_ms: u32,
    paced_by_real_time: bool,
    project_clock_may_step: bool,
) -> PyResult<()> {
    let mut host = NodeSchedulingLoopHostInThisHelper {
        node_interpreter,
        link_data_access,
        lifecycle_command_arrival_fd,
        project_clock_may_step,
        keeps_time_of_its_own: execution_mode == "continuous"
            && (interval_ms > 0 || paced_by_real_time),
        depth_noted: None,
        stopped: false,
        raised_from_python: None,
    };
    match execution_mode {
        "reactive" => python.detach(|| {
            run_reactive_scheduling_loop(
                "this helper's node",
                &mut host,
                &HelperProcessProjectClock,
            )
        }),
        "continuous" if paced_by_real_time => {
            python.detach(|| run_continuous_scheduling_loop_on_real_time(&mut host, interval_ms))
        }
        "continuous" => python.detach(|| {
            run_continuous_scheduling_loop_on_its_project_clock(
                &mut host,
                &HelperProcessProjectClock,
                interval_ms,
            )
        }),
        other => {
            return Err(PyValueError::new_err(format!(
                "execution mode {other:?} has no scheduling loop; a helper runs one for \
                 `reactive` and `continuous`"
            )));
        }
    }
    match host.raised_from_python {
        Some(raised) => Err(raised),
        None => Ok(()),
    }
}

struct NodeSchedulingLoopHostInThisHelper {
    node_interpreter: Py<PyAny>,
    link_data_access: Py<PythonNodeLinkDataAccess>,
    lifecycle_command_arrival_fd: WaitedDescriptorNumber,
    /// Whether the project's clock may run behind the step barrier, so the
    /// node's callbacks count on the step ledger.
    project_clock_may_step: bool,
    /// Whether the node runs on an interval of its own, which nothing on the
    /// GPU holds up.
    keeps_time_of_its_own: bool,
    /// The depth this helper last noted on its loss-count board that its node
    /// waits at in each step.
    depth_noted: Option<u32>,
    /// Latched once a command or a Python exception stops the loop.
    stopped: bool,
    /// The first exception a Python call raised, raised again once the loop
    /// returns.
    raised_from_python: Option<PyErr>,
}

impl NodeSchedulingLoopHostInThisHelper {
    fn link_data_access(&self) -> &PythonNodeLinkDataAccess {
        self.link_data_access.get()
    }

    fn stop_on(&mut self, raised: PyErr) -> NodeSchedulingLoopControl {
        self.raised_from_python.get_or_insert(raised);
        self.stopped = true;
        NodeSchedulingLoopControl::Stop
    }

    fn control_after_what_arrived(&self) -> NodeSchedulingLoopControl {
        if self.stopped {
            NodeSchedulingLoopControl::Stop
        } else {
            NodeSchedulingLoopControl::KeepRunning
        }
    }

    /// Wait, where the run just ended left the GPU as many of the node's frames
    /// as may keep the next from running, until the engine has room for it. So
    /// the next run starts as the GPU makes room, on the newest tick and input
    /// by then, and prepares no frame to have it dropped.
    fn wait_for_room_for_another_frame(&mut self) {
        if !the_next_frame_may_have_no_room() {
            return;
        }
        let waited = Python::attach(|python| {
            self.node_interpreter
                .call_method0(python, WAIT_FOR_ROOM_FOR_ANOTHER_FRAME_METHOD)
                .map(drop)
        });
        if let Err(raised) = waited {
            self.stop_on(raised);
        }
    }

    /// Note on this helper's loss-count board the depth its node waits at in
    /// each step, once each time the runtime tells it a new one, so the step
    /// coordinator opens the step's waves by the depth the node really waits at.
    fn note_the_depth_this_helpers_node_waits_at(&mut self) {
        let depth = depth_of_this_helpers_node_in_each_step();
        if self.depth_noted == Some(depth) {
            return;
        }
        if let Some(writer) = self
            .link_data_access()
            .loss_count_board_writer_of_this_helper()
        {
            writer.note_it_waits_at_depth(depth);
            self.depth_noted = Some(depth);
        }
    }

    /// What `found` finds on this helper's project clock board, waiting up to `longest_wait`
    /// for the board's next publish when it finds nothing now; `None` when it finds nothing then,
    /// or a lifecycle command arrived, which this takes.
    fn wait_on_the_project_clock_board_for<Found>(
        &mut self,
        longest_wait: Duration,
        found: impl Fn() -> Option<Found>,
    ) -> Option<Found> {
        if let Some(found_now) = found() {
            return Some(found_now);
        }
        let Some(publish_listener) = self
            .link_data_access()
            .project_clock_board_publish_listener_of_this_helper()
        else {
            std::thread::sleep(longest_wait);
            return found();
        };
        let waited = [
            publish_listener.waited_descriptor(),
            self.lifecycle_command_arrival_fd as RawWaitedDescriptor,
        ];
        match wait_for_readable(&waited, longest_wait) {
            Ok(readable) => {
                if readable.contains(0) {
                    publish_listener.take_every_publish_noted();
                }
                if readable.contains(1) {
                    self.take_the_control_its_fd_announced();
                    return None;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                self.after_a_signal_interrupted_a_wait();
                return None;
            }
            Err(e) => {
                tracing::warn!("this helper's wait on its project clock board failed: {e}");
                std::thread::sleep(longest_wait);
            }
        }
        found()
    }

    /// Wait for a lifecycle command for up to `longest_wait`, taking any that
    /// arrived.
    fn wait_for_a_lifecycle_command(
        &mut self,
        longest_wait: Duration,
    ) -> NodeSchedulingLoopControl {
        let waited = [self.lifecycle_command_arrival_fd as RawWaitedDescriptor];
        match wait_for_readable(&waited, longest_wait) {
            Ok(readable) if readable.is_empty() => self.control_after_what_arrived(),
            Ok(_) => self.take_the_control_its_fd_announced(),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                self.after_a_signal_interrupted_a_wait()
            }
            Err(e) => {
                tracing::warn!("this helper's wait for a lifecycle command failed: {e}");
                std::thread::sleep(longest_wait);
                self.control_after_what_arrived()
            }
        }
    }
}

/// Whether the loop asks for room after a call, which the node's next frame
/// needs. A node on an interval of its own never waits; nor does one whose
/// call a step is counted by, as the next step waits for the GPU itself. A
/// reactive node has each of its calls counted, though no step is taken where
/// the project's clock runs on real time.
fn a_call_is_followed_by_a_wait_for_room(
    counted_on_the_step_ledger: bool,
    project_clock_may_step: bool,
    keeps_time_of_its_own: bool,
) -> bool {
    !keeps_time_of_its_own && !(counted_on_the_step_ledger && project_clock_may_step)
}

impl NodeSchedulingLoopHost for NodeSchedulingLoopHostInThisHelper {
    fn process(&mut self, counted_on_the_step_ledger: bool) {
        let board = self
            .link_data_access()
            .loss_count_board_writer_of_this_helper();
        let step_ledger =
            board.filter(|_| counted_on_the_step_ledger && self.project_clock_may_step);
        let waits_for_room = a_call_is_followed_by_a_wait_for_room(
            counted_on_the_step_ledger,
            self.project_clock_may_step,
            self.keeps_time_of_its_own,
        );
        if let Some(step_ledger) = step_ledger {
            step_ledger.note_a_callback_started();
        }
        let call = || {
            run_as_the_next_call_of_the_per_frame_function(|| {
                Python::attach(|python| {
                    self.node_interpreter
                        .call_method0(python, PROCESS_FROM_THE_SCHEDULING_LOOP_METHOD)
                        .map(drop)
                })
            })
        };
        let called = match board {
            Some(board) => board.record_a_run_of_its_node(
                &HelperProcessProjectClock,
                this_helpers_project_is_recorded(),
                call,
            ),
            None => call(),
        };
        if let Some(step_ledger) = step_ledger {
            step_ledger.note_a_callback_returned(None);
        }
        match called {
            Err(raised) => {
                self.stop_on(raised);
            }
            Ok(()) if waits_for_room => self.wait_for_room_for_another_frame(),
            Ok(()) => {}
        }
    }

    fn note_step_finished(&mut self, step_index: u64) {
        if let Some(step_ledger) = self
            .link_data_access()
            .loss_count_board_writer_of_this_helper()
        {
            step_ledger.note_a_callback_started();
            step_ledger.note_a_callback_returned(Some(step_index));
        }
    }

    fn input_mailboxes(&self) -> Option<Arc<InputMailboxesInner>> {
        self.link_data_access().input_mailboxes_of_this_helper()
    }

    fn output_writer(&self) -> Option<Arc<OutputWriterInner>> {
        self.link_data_access().output_writer_of_this_helper()
    }

    fn control_arrival_fd(&self) -> Option<RawWaitedDescriptor> {
        Some(self.lifecycle_command_arrival_fd as RawWaitedDescriptor)
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        if self.stopped {
            return NodeSchedulingLoopControl::Stop;
        }
        // Every loop looks for a command on each pass, idle ones included, and
        // once a step it ran is noted finished.
        let called = Python::attach(|python| {
            self.node_interpreter
                .call_method0(python, BETWEEN_TWO_FRAMES_OF_THE_SCHEDULING_LOOP_METHOD)
                .map(drop)
        });
        if let Err(raised) = called {
            return self.stop_on(raised);
        }
        self.wait_for_a_lifecycle_command(Duration::ZERO)
    }

    /// Leaves what runs between two frames, a full collection among it, for
    /// once the run is done.
    fn take_arrived_control_with_a_run_owed(&mut self) -> NodeSchedulingLoopControl {
        if self.stopped {
            return NodeSchedulingLoopControl::Stop;
        }
        self.wait_for_a_lifecycle_command(Duration::ZERO)
    }

    fn take_the_control_its_fd_announced(&mut self) -> NodeSchedulingLoopControl {
        let taken = Python::attach(|python| {
            self.node_interpreter
                .call_method0(
                    python,
                    TAKE_THE_LIFECYCLE_COMMANDS_THAT_WOKE_THE_SCHEDULING_LOOP_METHOD,
                )
                .and_then(|answer| answer.extract::<bool>(python))
        });
        match taken {
            Ok(still_running) => {
                if !still_running {
                    self.stopped = true;
                }
                self.control_after_what_arrived()
            }
            Err(raised) => self.stop_on(raised),
        }
    }

    fn after_a_signal_interrupted_a_wait(&mut self) -> NodeSchedulingLoopControl {
        match Python::attach(|python| python.check_signals()) {
            Ok(()) => self.control_after_what_arrived(),
            Err(raised) => self.stop_on(raised),
        }
    }

    fn wait_on_the_machine_clock_or_a_control(
        &mut self,
        machine_wait: Duration,
    ) -> NodeSchedulingLoopControl {
        // On Linux and macOS a wait counts whole milliseconds, so a shorter
        // one sleeps on the machine clock and then looks for a command. A run is most likely due
        // by then, so what runs between two frames is left for after it.
        if machine_wait < Duration::from_millis(1) {
            std::thread::sleep(machine_wait);
            return self.take_arrived_control_with_a_run_owed();
        }
        self.wait_for_a_lifecycle_command(machine_wait)
    }

    fn wait_for_a_step_opened_after(
        &mut self,
        after: Option<u64>,
        longest_wait: Duration,
    ) -> Option<u64> {
        self.note_the_depth_this_helpers_node_waits_at();
        let a_step_opened_after = || {
            helper_project_clock_step_open_to_its_node()
                .filter(|step_index| after.is_none_or(|after| *step_index > after))
        };
        self.wait_on_the_project_clock_board_for(longest_wait, a_step_opened_after)
    }

    fn wait_for_a_beat_tick_published_after(
        &mut self,
        after: Option<i64>,
        longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        let found = || {
            Some(helper_project_clock_beat_tick_published_after(after))
                .filter(|found| *found != BeatTickPublishedAfter::NoneYet)
        };
        self.wait_on_the_project_clock_board_for(longest_wait, found)
            .unwrap_or(BeatTickPublishedAfter::NoneYet)
    }

    fn beat_inbound_link_ids(&self) -> Option<Arc<[String]>> {
        beat_inbound_links_of_this_helpers_node()
    }

    fn its_last_run_left_something_to_draw(&self) -> bool {
        a_picture_was_left_undrawn()
    }

    fn note_whether_it_follows_the_steps(&mut self, follows_the_steps: bool) {
        if let Some(writer) = self
            .link_data_access()
            .loss_count_board_writer_of_this_helper()
        {
            writer.note_whether_it_follows_the_steps(follows_the_steps);
        }
    }
}

/// Wait on `waited` for up to `longest_wait`, answering which of them are readable.
///
/// On macOS the helper's main thread also does what CoreMediaIO hands it
/// at least every [`MAIN_RUN_LOOP_SERVED_EVERY`], so a camera a node adds
/// or that comes back later reaches the node's lookup on another thread.
#[cfg(target_os = "macos")]
fn wait_for_readable(
    waited: &[RawWaitedDescriptor],
    longest_wait: Duration,
) -> std::io::Result<ReadableDescriptorsFound> {
    use streamlib::sdk::engine::apple_main_run_loop::{
        on_the_main_thread, run_what_the_main_run_loop_holds,
    };
    if !on_the_main_thread() {
        return wait_until_any_is_readable(waited, longest_wait);
    }
    let waiting_since = Instant::now();
    loop {
        run_what_the_main_run_loop_holds();
        let left = longest_wait.saturating_sub(waiting_since.elapsed());
        let readable = wait_until_any_is_readable(waited, left.min(MAIN_RUN_LOOP_SERVED_EVERY))?;
        if !readable.is_empty() || left <= MAIN_RUN_LOOP_SERVED_EVERY {
            return Ok(readable);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn wait_for_readable(
    waited: &[RawWaitedDescriptor],
    longest_wait: Duration,
) -> std::io::Result<ReadableDescriptorsFound> {
    wait_until_any_is_readable(waited, longest_wait)
}

/// Wait up to `longest_wait_seconds` (forever when `None`) for `fd` to become
/// readable, with the GIL released; whether it did. On macOS the main thread
/// does what CoreMediaIO hands it meanwhile, so a helper whose main thread
/// waits here between lifecycle commands still sees a camera a node adds.
#[pyfunction]
#[pyo3(signature = (fd, longest_wait_seconds=None))]
pub(crate) fn wait_until_readable(
    python: Python<'_>,
    fd: WaitedDescriptorNumber,
    longest_wait_seconds: Option<f64>,
) -> PyResult<bool> {
    let deadline = longest_wait_seconds
        .and_then(|seconds| Duration::try_from_secs_f64(seconds.max(0.0)).ok())
        .and_then(|longest_wait| Instant::now().checked_add(longest_wait));
    loop {
        let left = deadline.map_or(Duration::MAX, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        #[cfg(unix)]
        let this_wait = left;
        #[cfg(windows)]
        let this_wait = left.min(PYTHON_SIGNALS_ARE_LOOKED_FOR_EVERY);
        match python.detach(|| wait_for_readable(&[fd as RawWaitedDescriptor], this_wait)) {
            Ok(readable) if !readable.is_empty() => return Ok(true),
            Ok(_) if left <= this_wait && deadline.is_some() => return Ok(false),
            Ok(_) => python.check_signals()?,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => python.check_signals()?,
            Err(e) => return Err(e.into()),
        }
    }
}
