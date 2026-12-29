// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use super::continuous_runs_on_device_frame_ticks::{
    WhyTheRunsOnDeviceFrameTicksEnded, run_continuous_scheduling_on_device_frame_ticks,
};
use super::continuous_runs_on_what_feeds_them::RunsOnWhatFeedsThem;
use super::continuous_schedule::WhatTheTickCounts;
pub use super::continuous_schedule::{
    ContinuousPace, ContinuousSchedule, next_continuous_deadline_ns,
};
use super::continuous_schedule::{TicksOfANodesRuns, run_on_a_tick};
pub(crate) use super::reactive_loop_waiter::ReactiveLoopWakeOutcome;
use super::reactive_loop_waiter::refresh_reactive_loop_waiter;
pub(crate) use super::reactive_loop_waiter::{
    REACTIVE_WAIT_BOUND, ReactiveLoopFdWaiter, ReactiveLoopWaitedFds,
};
use super::reactive_runs_on_the_beat::{ReactiveRunsOnTheBeat, WhatThisLookFound};
pub use super::readable_wake_descriptor::RawWaitedDescriptor;
use crate::core::context::{
    BeatTickPublishedAfter, ProjectBeat, ProjectBeatAsItIsDriven, ProjectBeatTick, ProjectClock,
    ProjectClockSpec, ticks_passed_over_between,
};
use crate::iceoryx2::{InputMailboxesInner, OutputWriterInner};

pub const NO_WAITER_FALLBACK_SLEEP: Duration = Duration::from_millis(100);

/// Longest single wait before a continuous loop re-reads its clock, so a live
/// rescale reaches a wait already under way.
pub const CONTINUOUS_LOOP_CLOCK_RECHECK: Duration = Duration::from_millis(100);

/// Whether a scheduling loop keeps running after what arrived for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeSchedulingLoopControl {
    KeepRunning,
    Stop,
}

/// The clock a continuous loop paces on.
pub trait ClockANodeSchedulingLoopPacesOn {
    /// Its pace time now, in nanoseconds, which a held project time does not stop.
    fn pace_now_ns(&self) -> i64;
    /// Machine nanoseconds until its pace reaches `deadline_ns`, as it runs now;
    /// zero or less once it has.
    fn machine_ns_until(&self, deadline_ns: i64) -> i64;
    /// Whether it advances one step at a time behind the step barrier now.
    fn runs_behind_the_step_barrier(&self) -> bool;
    /// The beat a continuous node that declares no interval follows on its
    /// pace time while it runs free of the step barrier.
    fn beat(&self) -> ProjectBeat;
    /// That beat as what drives it now drives it: its timer from pace time
    /// zero, for a clock no beat source ever drives.
    fn beat_as_it_is_driven(&self) -> ProjectBeatAsItIsDriven {
        ProjectBeatAsItIsDriven::by_its_timer_from_pace_time_zero(self.beat())
    }
}

impl ClockANodeSchedulingLoopPacesOn for ProjectClock {
    fn pace_now_ns(&self) -> i64 {
        ProjectClock::pace_now_ns(self)
    }

    fn machine_ns_until(&self, deadline_ns: i64) -> i64 {
        let machine_now_ns = crate::core::media_clock::MediaClock::now().as_nanos() as i64;
        self.machine_time_ns_reaching(deadline_ns, machine_now_ns)
            .saturating_sub(machine_now_ns)
    }

    fn runs_behind_the_step_barrier(&self) -> bool {
        ProjectClock::runs_behind_the_step_barrier(self)
    }

    fn beat(&self) -> ProjectBeat {
        ProjectClock::beat(self)
    }

    fn beat_as_it_is_driven(&self) -> ProjectBeatAsItIsDriven {
        ProjectClock::beat_as_it_is_driven(self)
    }
}

pub trait NodeSchedulingLoopHost {
    fn process(&mut self, counted_on_the_step_ledger: bool);

    fn note_step_finished(&mut self, step_index: u64);

    fn input_mailboxes(&self) -> Option<Arc<InputMailboxesInner>>;

    /// The writer of the node's output ports. On each pass while the node runs, the loop has
    /// it send each kept last message to a reader that connected after that message.
    fn output_writer(&self) -> Option<Arc<OutputWriterInner>>;

    /// The fd that turns readable when a control arrives, which a reactive
    /// loop waits on beside its input listener. Owned by the host for as long
    /// as the loop runs.
    fn control_arrival_fd(&self) -> Option<RawWaitedDescriptor>;

    /// Take whatever control arrived, without waiting.
    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl;

    /// Take whatever control arrived, without waiting, while the node owes a
    /// run: a host does nothing more here, since the project waits on it.
    fn take_arrived_control_with_a_run_owed(&mut self) -> NodeSchedulingLoopControl {
        self.take_arrived_control()
    }

    /// Take the control whose arrival turned the control arrival fd readable.
    fn take_the_control_its_fd_announced(&mut self) -> NodeSchedulingLoopControl;

    /// A signal interrupted the loop's wait.
    fn after_a_signal_interrupted_a_wait(&mut self) -> NodeSchedulingLoopControl;

    /// Wait `machine_wait` on the machine's monotonic clock, ending early when
    /// a control arrives, which this takes.
    fn wait_on_the_machine_clock_or_a_control(
        &mut self,
        machine_wait: Duration,
    ) -> NodeSchedulingLoopControl;

    /// The step open once one later than `after` is, waiting up to
    /// `longest_wait` for it; `None` when none opened in that time, a control
    /// arrived, or the clock runs free of the barrier.
    fn wait_for_a_step_opened_after(
        &mut self,
        after: Option<u64>,
        longest_wait: Duration,
    ) -> Option<u64>;

    /// The newest tick a beat source's frame brought once it is later than
    /// `after`, waiting up to `longest_wait`. A host that sees no published
    /// tick waits out `longest_wait` and finds none.
    fn wait_for_a_beat_tick_published_after(
        &mut self,
        _after: Option<i64>,
        longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        std::thread::sleep(longest_wait);
        BeatTickPublishedAfter::NoneYet
    }

    /// The inbound links this node waits on for each tick of its project's
    /// beat, as the runtime last told it: a reactive node's from nodes on the
    /// beat or following it, and likewise those of a continuous node on the
    /// beat. `None` until told.
    fn beat_inbound_link_ids(&self) -> Option<Arc<[String]>> {
        None
    }

    /// Whether the node's last run left something it was handed undrawn, no
    /// input announcing when it can be: a picture the GPU was still writing,
    /// or one whose frame was dropped. It runs again a tick later, should no
    /// input arrive before; that run starts with nothing left.
    fn its_last_run_left_something_to_draw(&self) -> bool {
        false
    }

    /// Note whether this reactive node follows the steps of the continuous
    /// nodes feeding it, so each step waits for it to finish.
    fn note_whether_it_follows_the_steps(&mut self, _follows_the_steps: bool) {}
}

// =============================================================================
// Reactive
// =============================================================================

/// Run a reactive node: whenever an input arrives, or, while it follows the
/// project's beat on `project_clock`, once for each tick its beat inbound
/// links bring, and once in each step, in its wave, behind the step barrier
/// (see [`ReactiveRunsOnTheBeat`]).
pub fn run_reactive_scheduling_loop(
    node_name_for_logs: &str,
    host: &mut impl NodeSchedulingLoopHost,
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
) {
    let mut waiter: Option<ReactiveLoopFdWaiter> = None;
    let mut waiter_setup_failed = false;
    let mut runs = ReactiveRunsOnTheBeat::default();

    loop {
        {
            let (listener, reactive_loop_wake_fd) = match host.input_mailboxes() {
                Some(mailboxes) => (
                    mailboxes
                        .listener_fd()
                        .map(|fd| (fd, mailboxes.listener_generation())),
                    mailboxes.reactive_loop_wake_fd(),
                ),
                None => (None, None),
            };
            refresh_reactive_loop_waiter(
                node_name_for_logs,
                &mut waiter,
                &mut waiter_setup_failed,
                ReactiveLoopWaitedFds {
                    listener,
                    reactive_loop_wake_fd,
                    control_arrival_fd: host.control_arrival_fd(),
                },
            );
        }

        if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
            tracing::info!("[{node_name_for_logs}] its scheduling loop was stopped");
            return;
        }
        // A bag can be waiting with no notification left to wake on it: one
        // published after a first link's subscriber existed and before its
        // listener did, which notified nobody. So the loop asks before it waits.
        // Every path that is not waking on the listener drains it too, so the
        // next wait wakes only for a notification sent after this pass looked
        // at its ports, never for one it already answered.
        let mut found = runs.look(host, project_clock);
        if found == Some(WhatThisLookFound::FollowTheSteps) {
            if runs.run_the_steps_while_it_follows_them(host, project_clock)
                == NodeSchedulingLoopControl::Stop
            {
                tracing::info!("[{node_name_for_logs}] its scheduling loop was stopped");
                return;
            }
            continue;
        }
        send_each_kept_message_to_a_reader_it_missed(host);

        if !found.is_some_and(WhatThisLookFound::is_a_run) {
            let waited = match waiter.as_ref() {
                Some(waiter) => match waiter.wait(ReactiveRunsOnTheBeat::longest_wait(
                    found,
                    project_clock,
                    REACTIVE_WAIT_BOUND,
                )) {
                    ReactiveLoopWakeOutcome::Notified => {
                        drain_input_listener(host);
                        NodeSchedulingLoopControl::KeepRunning
                    }
                    ReactiveLoopWakeOutcome::ControlArrived => {
                        if host.take_the_control_its_fd_announced()
                            == NodeSchedulingLoopControl::Stop
                        {
                            return;
                        }
                        continue;
                    }
                    ReactiveLoopWakeOutcome::Interrupted => {
                        if host.after_a_signal_interrupted_a_wait()
                            == NodeSchedulingLoopControl::Stop
                        {
                            return;
                        }
                        continue;
                    }
                    ReactiveLoopWakeOutcome::TimedOut
                        if found == Some(WhatThisLookFound::RunAgainUnlessAnInputArrives) =>
                    {
                        NodeSchedulingLoopControl::KeepRunning
                    }
                    ReactiveLoopWakeOutcome::TimedOut => continue,
                    ReactiveLoopWakeOutcome::Error => wait_without_a_waiter_then_drain(host),
                },
                None => wait_without_a_waiter_then_drain(host),
            };
            if waited == NodeSchedulingLoopControl::Stop {
                return;
            }

            // A node with no input mailboxes runs once each wake.
            found = runs.look(host, project_clock);
            let runs_again = found == Some(WhatThisLookFound::RunAgainUnlessAnInputArrives);
            if !runs_again && !found.is_none_or(WhatThisLookFound::is_a_run) {
                continue;
            }
        }

        loop {
            runs.run(found, host);

            if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
                tracing::info!("[{node_name_for_logs}] its scheduling loop was stopped");
                return;
            }
            // A long drain still reaches a reader that connected during it.
            send_each_kept_message_to_a_reader_it_missed(host);

            // Drained before the readiness check, so a bag whose notify this
            // clears is one that check sees.
            drain_input_listener(host);

            found = runs.look(host, project_clock);
            if !found.is_some_and(WhatThisLookFound::is_a_run) {
                break;
            }
        }
    }
}

/// Wait the fallback interval for a control, then drain the listener.
fn wait_without_a_waiter_then_drain(
    host: &mut impl NodeSchedulingLoopHost,
) -> NodeSchedulingLoopControl {
    let waited = host.wait_on_the_machine_clock_or_a_control(NO_WAITER_FALLBACK_SLEEP);
    drain_input_listener(host);
    waited
}

/// Have the node's output ports send each kept last message to a reader that connected after
/// it. Called on every pass of a loop, so a reader that connects while the node writes nothing
/// still reads its value.
pub(crate) fn send_each_kept_message_to_a_reader_it_missed(host: &impl NodeSchedulingLoopHost) {
    if let Some(output_writer) = host.output_writer() {
        output_writer.send_each_kept_message_to_a_reader_it_missed();
    }
}

pub(crate) fn drain_input_listener(host: &impl NodeSchedulingLoopHost) {
    if let Some(mailboxes) = host.input_mailboxes() {
        mailboxes.drain_listener();
    }
}

// =============================================================================
// Continuous
// =============================================================================

/// Why a continuous loop left the way it was running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContinuousLoopLeftItsMode {
    Stopped,
    /// The project clock moved behind the step barrier or out of it.
    TheClockChangedHowItAdvances,
}

/// How a continuous loop's wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContinuousLoopWaitOutcome {
    DeadlineReached,
    Stopped,
    /// What the wait was told to stop early for held.
    StoppedWaitingEarly,
}

/// Run a continuous node that paces itself on real time, outside the step
/// barrier: its runs keep time of their own, so what it writes carries no tick
/// of the project's beat for a reactive node to follow.
pub fn run_continuous_scheduling_loop_on_real_time(
    host: &mut impl NodeSchedulingLoopHost,
    interval_ms: u32,
) {
    let machine_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let why_the_loop_left = run_continuous_scheduling_on_the_interval_grid(
        host,
        &machine_clock,
        ContinuousPace::of(interval_ms, machine_clock.beat()),
        |pace| TicksOfANodesRuns::with_a_period_of(pace.period_ns()),
        &mut None,
        || false,
    );
    debug_assert_eq!(why_the_loop_left, ContinuousLoopLeftItsMode::Stopped);
}

pub fn run_continuous_scheduling_loop_on_its_project_clock(
    host: &mut impl NodeSchedulingLoopHost,
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    interval_ms: u32,
) {
    let mut last_step_handled: Option<u64> = None;
    // The last tick of the project's beat it ran on, on its timer, on a
    // device frame's or in a step, carried from one to the next so no tick
    // runs twice, none runs after a later one, and the next run's `dt` and
    // skips count from it.
    let mut last_beat_tick_run: Option<ProjectBeatTick> = None;
    loop {
        let driven = project_clock.beat_as_it_is_driven();
        let why_the_loop_left_its_mode = if project_clock.runs_behind_the_step_barrier() {
            run_continuous_scheduling_in_steps(
                host,
                project_clock,
                interval_ms,
                &mut last_step_handled,
                &mut last_beat_tick_run,
            )
        } else if interval_ms == 0 && driven.is_driven_by_device_frames() {
            match run_continuous_scheduling_on_device_frame_ticks(
                host,
                project_clock,
                driven,
                &mut last_beat_tick_run,
            ) {
                WhyTheRunsOnDeviceFrameTicksEnded::Stopped => ContinuousLoopLeftItsMode::Stopped,
                WhyTheRunsOnDeviceFrameTicksEnded::WhatDrivesTheBeatChanged => {
                    ContinuousLoopLeftItsMode::TheClockChangedHowItAdvances
                }
            }
        } else {
            // A run on the timer of a beat whose clock names a source reads no message of a
            // later tick, as a run on the source's ticks does, so it never takes the frame
            // that anchors the beat on the source.
            let reads_capped_at_its_tick = interval_ms == 0 && driven.names_a_beat_source();
            run_continuous_scheduling_on_the_interval_grid(
                host,
                project_clock,
                ContinuousPace::of(interval_ms, driven.anchored_beat()),
                |pace| {
                    if reads_capped_at_its_tick {
                        TicksOfANodesRuns::counting(
                            WhatTheTickCounts::TheProjectsBeatOnItsTimerReadUpToTheTick,
                            pace.period_ns(),
                        )
                    } else {
                        pace.ticks_of_its_runs()
                    }
                },
                &mut last_beat_tick_run,
                || {
                    project_clock.runs_behind_the_step_barrier()
                        || (interval_ms == 0
                            && project_clock.beat_as_it_is_driven().epoch != driven.epoch)
                },
            )
        };
        if why_the_loop_left_its_mode == ContinuousLoopLeftItsMode::Stopped {
            return;
        }
    }
}

/// Run a continuous node on `pace`'s grid on `clock_it_paces_on`, each run's
/// tick counted by `ticks_of_its_runs`, until `leaves_when` holds. On the
/// project's beat it runs no tick at or before `last_beat_tick_run`, counts
/// each run's `dt` and skips on from it, and notes each tick it runs there.
fn run_continuous_scheduling_on_the_interval_grid(
    host: &mut impl NodeSchedulingLoopHost,
    clock_it_paces_on: &impl ClockANodeSchedulingLoopPacesOn,
    pace: ContinuousPace,
    ticks_of_its_runs: impl FnOnce(ContinuousPace) -> TicksOfANodesRuns,
    last_beat_tick_run: &mut Option<ProjectBeatTick>,
    leaves_when: impl Fn() -> bool,
) -> ContinuousLoopLeftItsMode {
    let on_the_beat = matches!(pace, ContinuousPace::TheProjectsBeat(_));
    let mut schedule = ContinuousSchedule::starting_at(pace, clock_it_paces_on.pace_now_ns());
    let mut ticks = if on_the_beat {
        ticks_of_its_runs(pace).after_a_run_on(*last_beat_tick_run)
    } else {
        ticks_of_its_runs(pace)
    };
    let mut ticks_skipped_before_this_run = 0;
    let beat_period = Duration::from_nanos(u64::try_from(pace.period_ns()).unwrap_or(0));
    let mut runs_on_what_feeds_them = RunsOnWhatFeedsThem::default();

    loop {
        match wait_for_a_deadline_or_a_control(
            host,
            clock_it_paces_on,
            schedule.deadline_ns(),
            &leaves_when,
        ) {
            ContinuousLoopWaitOutcome::Stopped => return ContinuousLoopLeftItsMode::Stopped,
            ContinuousLoopWaitOutcome::StoppedWaitingEarly => {
                return ContinuousLoopLeftItsMode::TheClockChangedHowItAdvances;
            }
            ContinuousLoopWaitOutcome::DeadlineReached => {}
        }
        if leaves_when() {
            return ContinuousLoopLeftItsMode::TheClockChangedHowItAdvances;
        }

        let index_due = schedule.index_due();
        if !on_the_beat || last_beat_tick_run.is_none_or(|last| index_due > last.index) {
            let ticks_skipped = match *last_beat_tick_run {
                Some(last) if on_the_beat => ticks_passed_over_between(last.index, index_due),
                _ => ticks_skipped_before_this_run,
            };
            let tick = ticks.of_a_run_due(index_due, schedule.deadline_ns(), ticks_skipped);
            if on_the_beat {
                let next_tick_ns = schedule.deadline_ns().saturating_add(pace.period_ns());
                let ns_until_the_next_tick = clock_it_paces_on.machine_ns_until(next_tick_ns);
                runs_on_what_feeds_them.run_once_its_links_brought(
                    host,
                    tick,
                    beat_period,
                    Duration::from_nanos(u64::try_from(ns_until_the_next_tick).unwrap_or(0)),
                );
                *last_beat_tick_run = Some(ProjectBeatTick {
                    index: index_due,
                    pace_ns: tick.pace_ns,
                });
            } else {
                run_on_a_tick(tick, || host.process(false));
            }
        }

        let ticks_skipped = schedule.after_a_run_ended_at(clock_it_paces_on.pace_now_ns());
        ticks_skipped_before_this_run = ticks_skipped;
        if ticks_skipped > 0 {
            tracing::debug!(
                "a continuous run went past {ticks_skipped} tick(s) of the project's beat, which \
                 are skipped, not caught up ({} skipped so far)",
                schedule.ticks_skipped()
            );
        }
    }
}

/// The tick of `clock`'s beat a step at pace time `step_ns` fell in, at the
/// step's own time: what a node that ran in the step counts its next run off
/// the steps from, since the steps are numbered apart from the beat.
pub(crate) fn tick_of_the_beat_a_step_fell_in(
    clock: &impl ClockANodeSchedulingLoopPacesOn,
    step_ns: i64,
) -> ProjectBeatTick {
    ProjectBeatTick {
        index: clock.beat_as_it_is_driven().current_tick_index(step_ns),
        pace_ns: step_ns,
    }
}

/// Run a continuous node in the steps of a clock behind the step barrier until
/// the clock leaves it: each step on the project's beat, and each step its
/// interval has passed by on an interval of its own. On the beat each run's `dt`
/// counts on from `last_beat_tick_run`, and each run notes the tick of the beat
/// its step fell in there.
fn run_continuous_scheduling_in_steps(
    host: &mut impl NodeSchedulingLoopHost,
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    interval_ms: u32,
    last_step_handled: &mut Option<u64>,
    last_beat_tick_run: &mut Option<ProjectBeatTick>,
) -> ContinuousLoopLeftItsMode {
    let pace = ContinuousPace::of(interval_ms, project_clock.beat());
    let interval_ns = match pace {
        ContinuousPace::Interval { interval_ns } => Some(interval_ns),
        ContinuousPace::TheProjectsBeat(_) => None,
    };
    let mut next_deadline_ns: Option<i64> = None;
    let mut ticks = match pace {
        ContinuousPace::Interval { .. } => pace.ticks_of_its_runs(),
        ContinuousPace::TheProjectsBeat(_) => {
            pace.ticks_of_its_runs().after_a_run_on(*last_beat_tick_run)
        }
    };

    loop {
        if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
            return ContinuousLoopLeftItsMode::Stopped;
        }
        send_each_kept_message_to_a_reader_it_missed(host);
        let Some(step_index) =
            host.wait_for_a_step_opened_after(*last_step_handled, CONTINUOUS_LOOP_CLOCK_RECHECK)
        else {
            if !project_clock.runs_behind_the_step_barrier() {
                return ContinuousLoopLeftItsMode::TheClockChangedHowItAdvances;
            }
            continue;
        };

        let step_ns = project_clock.pace_now_ns();
        let step_tick = i64::try_from(step_index).unwrap_or(i64::MAX);
        match interval_ns {
            // Behind the barrier each step is a tick of the project's beat.
            None => {
                let tick = ticks.of_a_run_due(step_tick, step_ns, 0);
                run_on_a_tick(tick, || host.process(true));
                *last_beat_tick_run = Some(tick_of_the_beat_a_step_fell_in(project_clock, step_ns));
            }
            Some(interval_ns) => {
                let deadline_ns = *next_deadline_ns.get_or_insert(step_ns);
                if deadline_ns <= step_ns {
                    let tick = ticks.of_a_run_due(step_tick, step_ns, 0);
                    run_on_a_tick(tick, || host.process(true));
                    next_deadline_ns = Some(next_continuous_deadline_ns(
                        deadline_ns,
                        interval_ns,
                        step_ns,
                    ));
                }
            }
        }
        host.note_step_finished(step_index);
        *last_step_handled = Some(step_index);
    }
}

/// Wait until `clock` reaches `deadline_ns`, a control stops the loop, or
/// `stops_waiting_early` holds.
pub(crate) fn wait_for_a_deadline_or_a_control(
    host: &mut impl NodeSchedulingLoopHost,
    clock: &impl ClockANodeSchedulingLoopPacesOn,
    deadline_ns: i64,
    stops_waiting_early: impl Fn() -> bool,
) -> ContinuousLoopWaitOutcome {
    let mut waited = false;
    loop {
        // What runs between two frames ran as the wait began, so a run the
        // deadline makes due once it waited is not held up by it again.
        let control = if waited && clock.machine_ns_until(deadline_ns) <= 0 {
            host.take_arrived_control_with_a_run_owed()
        } else {
            host.take_arrived_control()
        };
        if control == NodeSchedulingLoopControl::Stop {
            return ContinuousLoopWaitOutcome::Stopped;
        }
        send_each_kept_message_to_a_reader_it_missed(host);
        if stops_waiting_early() {
            return ContinuousLoopWaitOutcome::StoppedWaitingEarly;
        }
        let machine_ns_to_go = clock.machine_ns_until(deadline_ns);
        if machine_ns_to_go <= 0 {
            return ContinuousLoopWaitOutcome::DeadlineReached;
        }
        let machine_wait_before_recheck =
            Duration::from_nanos(machine_ns_to_go as u64).min(CONTINUOUS_LOOP_CLOCK_RECHECK);
        waited = true;
        if host.wait_on_the_machine_clock_or_a_control(machine_wait_before_recheck)
            == NodeSchedulingLoopControl::Stop
        {
            return ContinuousLoopWaitOutcome::Stopped;
        }
    }
}
