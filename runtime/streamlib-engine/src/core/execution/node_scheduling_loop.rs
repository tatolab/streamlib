// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::os::fd::OwnedFd;

use crate::core::context::{ProjectBeat, ProjectBeatTick, ProjectClock, ProjectClockSpec};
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
    #[cfg(unix)]
    fn control_arrival_fd(&self) -> Option<std::os::fd::RawFd>;

    /// Take whatever control arrived, without waiting.
    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl;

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
}

// =============================================================================
// Reactive
// =============================================================================

pub fn run_reactive_scheduling_loop(
    node_name_for_logs: &str,
    host: &mut impl NodeSchedulingLoopHost,
) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let mut waiter: Option<ReactiveLoopFdWaiter> = None;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let mut waiter_setup_failed = false;

    loop {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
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
        send_each_kept_message_to_a_reader_it_missed(host);

        // A bag can be waiting with no notification left to wake on it: one
        // published after a first link's subscriber existed and before its
        // listener did, which notified nobody. So the loop asks before it waits.
        // Every path that is not waking on the listener drains it too, so the
        // next wait wakes only for a notification sent after this pass looked
        // at its ports, never for one it already answered.
        if !ports_would_return_something(host).unwrap_or(false) {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let waited = match waiter.as_ref() {
                Some(waiter) => match waiter.wait(REACTIVE_WAIT_BOUND) {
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
                    ReactiveLoopWakeOutcome::TimedOut => continue,
                    ReactiveLoopWakeOutcome::Error => wait_without_a_waiter_then_drain(host),
                },
                None => wait_without_a_waiter_then_drain(host),
            };
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let waited = wait_without_a_waiter_then_drain(host);
            if waited == NodeSchedulingLoopControl::Stop {
                return;
            }

            if !ports_would_return_something(host).unwrap_or(true) {
                continue;
            }
        }

        loop {
            host.process(true);

            if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
                tracing::info!("[{node_name_for_logs}] its scheduling loop was stopped");
                return;
            }
            // A long drain still reaches a reader that connected during it.
            send_each_kept_message_to_a_reader_it_missed(host);

            // Drained before the readiness check, so a bag whose notify this
            // clears is one that check sees.
            drain_input_listener(host);

            if !ports_would_return_something(host).unwrap_or(false) {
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
fn send_each_kept_message_to_a_reader_it_missed(host: &impl NodeSchedulingLoopHost) {
    if let Some(output_writer) = host.output_writer() {
        output_writer.send_each_kept_message_to_a_reader_it_missed();
    }
}

fn ports_would_return_something(host: &impl NodeSchedulingLoopHost) -> Option<bool> {
    host.input_mailboxes()
        .map(|mailboxes| mailboxes.any_port_has_data())
}

fn drain_input_listener(host: &impl NodeSchedulingLoopHost) {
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

pub fn run_continuous_scheduling_loop_on_real_time(
    host: &mut impl NodeSchedulingLoopHost,
    interval_ms: u32,
) {
    let machine_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let why_the_loop_left =
        run_continuous_scheduling_on_the_interval_grid(host, &machine_clock, interval_ms, || false);
    debug_assert_eq!(why_the_loop_left, ContinuousLoopLeftItsMode::Stopped);
}

pub fn run_continuous_scheduling_loop_on_its_project_clock(
    host: &mut impl NodeSchedulingLoopHost,
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    interval_ms: u32,
) {
    let mut last_step_handled: Option<u64> = None;
    loop {
        let why_the_loop_left_its_mode = if project_clock.runs_behind_the_step_barrier() {
            run_continuous_scheduling_in_steps(
                host,
                project_clock,
                interval_ms,
                &mut last_step_handled,
            )
        } else {
            run_continuous_scheduling_on_the_interval_grid(host, project_clock, interval_ms, || {
                project_clock.runs_behind_the_step_barrier()
            })
        };
        if why_the_loop_left_its_mode == ContinuousLoopLeftItsMode::Stopped {
            return;
        }
    }
}

fn run_continuous_scheduling_on_the_interval_grid(
    host: &mut impl NodeSchedulingLoopHost,
    clock_it_paces_on: &impl ClockANodeSchedulingLoopPacesOn,
    interval_ms: u32,
    leaves_when: impl Fn() -> bool,
) -> ContinuousLoopLeftItsMode {
    let mut schedule = ContinuousSchedule::starting_at(
        ContinuousPace::of(interval_ms, clock_it_paces_on.beat()),
        clock_it_paces_on.pace_now_ns(),
    );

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

        host.process(false);

        let ticks_skipped = schedule.after_a_run_ended_at(clock_it_paces_on.pace_now_ns());
        if ticks_skipped > 0 {
            tracing::debug!(
                "a continuous run went past {ticks_skipped} tick(s) of the project's beat, which \
                 are skipped, not caught up ({} skipped so far)",
                schedule.ticks_skipped()
            );
        }
    }
}

fn run_continuous_scheduling_in_steps(
    host: &mut impl NodeSchedulingLoopHost,
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    interval_ms: u32,
    last_step_handled: &mut Option<u64>,
) -> ContinuousLoopLeftItsMode {
    let interval_ns = match ContinuousPace::of(interval_ms, project_clock.beat()) {
        ContinuousPace::Interval { interval_ns } => Some(interval_ns),
        ContinuousPace::TheProjectsBeat(_) => None,
    };
    let mut next_deadline_ns: Option<i64> = None;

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

        match interval_ns {
            // Behind the barrier each step is a tick of the project's beat.
            None => host.process(true),
            Some(interval_ns) => {
                let step_ns = project_clock.pace_now_ns();
                let deadline_ns = *next_deadline_ns.get_or_insert(step_ns);
                if deadline_ns <= step_ns {
                    host.process(true);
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

/// What a continuous node runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuousPace {
    /// Its own interval: a real-time schedule such as an audio block, a poll
    /// or a rundown, which keeps its timing whatever the project's beat.
    Interval { interval_ns: i64 },
    /// The project's beat, when it declares no interval: one run each tick.
    TheProjectsBeat(ProjectBeat),
}

impl ContinuousPace {
    /// The pace of a node declaring `interval_ms`, zero for none, in a project
    /// beating `beat`.
    pub fn of(interval_ms: u32, beat: ProjectBeat) -> Self {
        if interval_ms > 0 {
            Self::Interval {
                interval_ns: i64::from(interval_ms) * 1_000_000,
            }
        } else {
            Self::TheProjectsBeat(beat)
        }
    }
}

/// When a continuous node free of the step barrier runs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuousSchedule {
    /// On its own interval, next at pace time `deadline_ns`.
    OnItsInterval { interval_ns: i64, deadline_ns: i64 },
    /// On the project's beat, next on `tick`.
    OnTheProjectsBeat {
        beat: ProjectBeat,
        tick: ProjectBeatTick,
        ticks_skipped: u64,
    },
}

impl ContinuousSchedule {
    /// A schedule whose first run is due at pace time `pace_now_ns`: at once
    /// on an interval, and on the beat's tick fallen by then.
    pub fn starting_at(pace: ContinuousPace, pace_now_ns: i64) -> Self {
        match pace {
            ContinuousPace::Interval { interval_ns } => Self::OnItsInterval {
                interval_ns,
                deadline_ns: pace_now_ns,
            },
            ContinuousPace::TheProjectsBeat(beat) => Self::OnTheProjectsBeat {
                beat,
                tick: beat.tick_at(pace_now_ns),
                ticks_skipped: 0,
            },
        }
    }

    /// The pace time the next run is due at.
    pub fn deadline_ns(&self) -> i64 {
        match self {
            Self::OnItsInterval { deadline_ns, .. } => *deadline_ns,
            Self::OnTheProjectsBeat { tick, .. } => tick.pace_ns,
        }
    }

    /// Move on past the run just due, which ended at pace time `pace_now_ns`;
    /// the ticks of the beat it went past, skipped and never caught up.
    pub fn after_a_run_ended_at(&mut self, pace_now_ns: i64) -> u64 {
        match self {
            Self::OnItsInterval {
                interval_ns,
                deadline_ns,
            } => {
                *deadline_ns = next_continuous_deadline_ns(*deadline_ns, *interval_ns, pace_now_ns);
                0
            }
            Self::OnTheProjectsBeat {
                beat,
                tick,
                ticks_skipped,
            } => {
                let (next, skipped) = beat.tick_after(*tick, pace_now_ns);
                *tick = next;
                *ticks_skipped = ticks_skipped.saturating_add(skipped);
                skipped
            }
        }
    }

    /// Ticks of the beat skipped since the schedule started; none on an interval.
    pub fn ticks_skipped(&self) -> u64 {
        match self {
            Self::OnItsInterval { .. } => 0,
            Self::OnTheProjectsBeat { ticks_skipped, .. } => *ticks_skipped,
        }
    }
}

/// The deadline of a continuous node's next run, from the deadline of the run that just finished
/// and the time it finished at: one interval on, or now when the run went past that.
pub fn next_continuous_deadline_ns(
    previous_deadline_ns: i64,
    interval_ns: i64,
    now_ns: i64,
) -> i64 {
    previous_deadline_ns.saturating_add(interval_ns).max(now_ns)
}

/// Wait until `clock` reaches `deadline_ns`, a control stops the loop, or
/// `stops_waiting_early` holds.
pub(crate) fn wait_for_a_deadline_or_a_control(
    host: &mut impl NodeSchedulingLoopHost,
    clock: &impl ClockANodeSchedulingLoopPacesOn,
    deadline_ns: i64,
    stops_waiting_early: impl Fn() -> bool,
) -> ContinuousLoopWaitOutcome {
    loop {
        if host.take_arrived_control() == NodeSchedulingLoopControl::Stop {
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
        if host.wait_on_the_machine_clock_or_a_control(machine_wait_before_recheck)
            == NodeSchedulingLoopControl::Stop
        {
            return ContinuousLoopWaitOutcome::Stopped;
        }
    }
}

// =============================================================================
// The reactive loop's waiter
// =============================================================================

/// Outcome of one [`ReactiveLoopFdWaiter::wait`] call.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ReactiveLoopWakeOutcome {
    /// The listener fd turned readable, an upstream notify having arrived, or the input
    /// mailboxes' wake did, a fire having been queued or a listener installed.
    Notified,
    /// The control arrival fd turned readable.
    ControlArrived,
    /// A signal interrupted the wait (`EINTR`).
    Interrupted,
    /// Nothing fired within the bounded wait; the caller comes round to check
    /// whether its listener is still the one the mailboxes hold.
    TimedOut,
    /// The wait returned an unrecoverable error.
    Error,
}

/// How long a reactive wait blocks before returning empty-handed, so a loop
/// whose listener was replaced while it slept comes round to rebuild its
/// waiter rather than sleeping on a dead fd.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const REACTIVE_WAIT_BOUND: Duration = Duration::from_millis(500);

/// The fds a reactive loop's waiter watches: the input listener, by the generation the
/// mailboxes assigned it, the mailboxes' own wake, and the host's control arrival fd. Each is
/// owned elsewhere and outlives the waiter.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReactiveLoopWaitedFds {
    pub(crate) listener: Option<(std::os::fd::RawFd, u64)>,
    pub(crate) reactive_loop_wake_fd: Option<std::os::fd::RawFd>,
    pub(crate) control_arrival_fd: Option<std::os::fd::RawFd>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopWaitedFds {
    fn none_to_wait_on(&self) -> bool {
        self.listener.is_none()
            && self.reactive_loop_wake_fd.is_none()
            && self.control_arrival_fd.is_none()
    }
}

/// Keep the waiter on the listener the mailboxes hold now.
///
/// A listener goes with a destination's last inbound link and comes back with
/// the next one, and a readiness queue never learns of the new fd on its own —
/// a closed fd simply leaves it. So a waiter built for another listener, or for
/// none when one is installed now, is released, and one is built for the fds
/// there are. Installing a listener makes the mailboxes' wake readable, so a
/// loop waiting with no listener comes round to register it at once.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn refresh_reactive_loop_waiter(
    node_name_for_logs: &str,
    waiter: &mut Option<ReactiveLoopFdWaiter>,
    waiter_setup_failed: &mut bool,
    waited_fds: ReactiveLoopWaitedFds,
) {
    let listener_generation = waited_fds.listener.map(|(_, generation)| generation);
    if waiter
        .as_ref()
        .is_some_and(|registered| registered.listener_generation != listener_generation)
    {
        *waiter = None;
    }
    if waiter.is_some() || *waiter_setup_failed || waited_fds.none_to_wait_on() {
        return;
    }
    match ReactiveLoopFdWaiter::new(waited_fds) {
        Ok(built) => *waiter = Some(built),
        Err(setup_failure) => {
            tracing::warn!(
                "[{node_name_for_logs}] its reactive waiter could not be set up, so it \
                 waits on the fallback interval instead: {setup_failure}"
            );
            *waiter_setup_failed = true;
        }
    }
}

/// Which of the waiter's fds a readiness-queue registration watches.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReactiveLoopFdRegistration {
    InputListener,
    InputMailboxesWake,
    ControlArrival,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopFdRegistration {
    /// The value carried in the kernel's per-registration user data.
    fn user_data(self) -> u64 {
        match self {
            Self::InputListener => 0,
            Self::ControlArrival => 1,
            Self::InputMailboxesWake => 2,
        }
    }

    fn from_user_data(user_data: u64) -> Self {
        if user_data == Self::ControlArrival.user_data() {
            Self::ControlArrival
        } else if user_data == Self::InputMailboxesWake.user_data() {
            Self::InputMailboxesWake
        } else {
            Self::InputListener
        }
    }
}

/// What one wait found readable; nothing means it timed out.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Default, Clone, Copy)]
struct ReactiveLoopReadableRegistrations {
    an_input_arrived: bool,
    control_arrival: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopReadableRegistrations {
    fn mark_readable(&mut self, registration: ReactiveLoopFdRegistration) {
        match registration {
            ReactiveLoopFdRegistration::InputListener
            | ReactiveLoopFdRegistration::InputMailboxesWake => self.an_input_arrived = true,
            ReactiveLoopFdRegistration::ControlArrival => self.control_arrival = true,
        }
    }
}

/// The reactive loop's readiness queue — an epoll set on Linux, a kqueue on
/// macOS. Level-triggered on both, so an undrained fd wakes every wait.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct ReactiveLoopReadinessQueue {
    readiness_queue_fd: OwnedFd,
}

/// The waiter a reactive loop blocks in: its readiness queue watching each fd
/// of [`ReactiveLoopWaitedFds`] there is.
///
/// Registers the fds without owning them; their owners outlive the loop.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct ReactiveLoopFdWaiter {
    readiness_queue: ReactiveLoopReadinessQueue,
    /// Which of the destination's listeners this waiter registered, by the
    /// generation the mailboxes assigned it, or `None` for none. A listener
    /// created after the last inbound link went away is a new fd the readiness
    /// queue never saw.
    listener_generation: Option<u64>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopFdWaiter {
    pub(crate) fn new(waited_fds: ReactiveLoopWaitedFds) -> std::io::Result<Self> {
        let readiness_queue = ReactiveLoopReadinessQueue::create()?;
        let registrations = [
            (
                waited_fds.listener.map(|(fd, _)| fd),
                ReactiveLoopFdRegistration::InputListener,
            ),
            (
                waited_fds.reactive_loop_wake_fd,
                ReactiveLoopFdRegistration::InputMailboxesWake,
            ),
            (
                waited_fds.control_arrival_fd,
                ReactiveLoopFdRegistration::ControlArrival,
            ),
        ];
        for (fd, registration) in registrations {
            if let Some(fd) = fd {
                readiness_queue.register_readable_fd(fd, registration)?;
            }
        }
        Ok(Self {
            readiness_queue,
            listener_generation: waited_fds.listener.map(|(_, generation)| generation),
        })
    }

    /// Block until a registered fd is readable, a signal interrupts the call,
    /// or `wait_bound` elapses with nothing to report.
    pub(crate) fn wait(&self, wait_bound: Duration) -> ReactiveLoopWakeOutcome {
        match self.readiness_queue.wait_for_readable(wait_bound) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                ReactiveLoopWakeOutcome::Interrupted
            }
            Err(e) => {
                tracing::warn!("reactive loop wait failed: {}", e);
                ReactiveLoopWakeOutcome::Error
            }
            // A control outranks a notify reported by the same wait, so a stop
            // ends the loop before it drains one more frame.
            Ok(readable) if readable.control_arrival => ReactiveLoopWakeOutcome::ControlArrived,
            Ok(readable) if readable.an_input_arrived => ReactiveLoopWakeOutcome::Notified,
            Ok(_) => ReactiveLoopWakeOutcome::TimedOut,
        }
    }
}

#[cfg(target_os = "linux")]
impl ReactiveLoopReadinessQueue {
    fn create() -> std::io::Result<Self> {
        use std::os::fd::FromRawFd;
        // SAFETY: epoll_create1 returns -1 on failure; checked below.
        let raw_epoll_fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if raw_epoll_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: raw_epoll_fd was just opened here and nothing else owns it.
        let readiness_queue_fd = unsafe { OwnedFd::from_raw_fd(raw_epoll_fd) };
        Ok(Self { readiness_queue_fd })
    }

    fn register_readable_fd(
        &self,
        watched_fd: std::os::fd::RawFd,
        registration: ReactiveLoopFdRegistration,
    ) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let mut event = libc::epoll_event {
            events: libc::EPOLLIN as u32,
            u64: registration.user_data(),
        };
        // SAFETY: epoll_ctl with EPOLL_CTL_ADD takes a pointer to a valid
        // epoll_event for the duration of the call.
        let result = unsafe {
            libc::epoll_ctl(
                self.readiness_queue_fd.as_raw_fd(),
                libc::EPOLL_CTL_ADD,
                watched_fd,
                &mut event,
            )
        };
        if result < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait_for_readable(
        &self,
        wait_bound: Duration,
    ) -> std::io::Result<ReactiveLoopReadableRegistrations> {
        use std::os::fd::AsRawFd;
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; 3];
        let timeout_ms = wait_bound.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: epoll_wait writes up to events.len() events into the buffer.
        let ready_count = unsafe {
            libc::epoll_wait(
                self.readiness_queue_fd.as_raw_fd(),
                events.as_mut_ptr(),
                events.len() as i32,
                timeout_ms,
            )
        };
        if ready_count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut readable = ReactiveLoopReadableRegistrations::default();
        for event in &events[..ready_count as usize] {
            readable.mark_readable(ReactiveLoopFdRegistration::from_user_data(event.u64));
        }
        Ok(readable)
    }
}

#[cfg(target_os = "macos")]
impl ReactiveLoopReadinessQueue {
    fn create() -> std::io::Result<Self> {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: kqueue returns -1 on failure; checked below.
        let raw_kqueue_fd = unsafe { libc::kqueue() };
        if raw_kqueue_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: raw_kqueue_fd was just opened here and nothing else owns it.
        let readiness_queue_fd = unsafe { OwnedFd::from_raw_fd(raw_kqueue_fd) };
        // Darwin has no `kqueue1`, so close-on-exec is set before the fd is used.
        // SAFETY: fcntl on a live fd this function owns.
        if unsafe {
            libc::fcntl(
                readiness_queue_fd.as_raw_fd(),
                libc::F_SETFD,
                libc::FD_CLOEXEC,
            )
        } < 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { readiness_queue_fd })
    }

    /// No `EV_CLEAR`, which is what keeps the registration level-triggered.
    fn register_readable_fd(
        &self,
        watched_fd: std::os::fd::RawFd,
        registration: ReactiveLoopFdRegistration,
    ) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let change = libc::kevent {
            ident: watched_fd as libc::uintptr_t,
            filter: libc::EVFILT_READ,
            flags: libc::EV_ADD,
            fflags: 0,
            data: 0,
            udata: std::ptr::without_provenance_mut(registration.user_data() as usize),
        };
        // SAFETY: one valid change in, no event slots out; a failed
        // registration returns -1 when the event list is empty.
        let result = unsafe {
            libc::kevent(
                self.readiness_queue_fd.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if result < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait_for_readable(
        &self,
        wait_bound: Duration,
    ) -> std::io::Result<ReactiveLoopReadableRegistrations> {
        use std::os::fd::AsRawFd;
        let timeout = libc::timespec {
            tv_sec: wait_bound.as_secs().min(libc::time_t::MAX as u64) as libc::time_t,
            tv_nsec: wait_bound.subsec_nanos() as libc::c_long,
        };
        // SAFETY: an all-zero `kevent` is a valid out-slot.
        let mut events: [libc::kevent; 3] = unsafe { std::mem::zeroed() };
        // SAFETY: kevent writes up to events.len() events into the buffer; the
        // timeout is a valid stack slot.
        let ready_count = unsafe {
            libc::kevent(
                self.readiness_queue_fd.as_raw_fd(),
                std::ptr::null(),
                0,
                events.as_mut_ptr(),
                events.len() as libc::c_int,
                &timeout,
            )
        };
        if ready_count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut readable = ReactiveLoopReadableRegistrations::default();
        for event in &events[..ready_count as usize] {
            if event.flags & libc::EV_ERROR != 0 {
                return Err(std::io::Error::from_raw_os_error(event.data as i32));
            }
            readable.mark_readable(ReactiveLoopFdRegistration::from_user_data(
                event.udata.addr() as u64,
            ));
        }
        Ok(readable)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix;
    use iceoryx2::prelude::*;
    use std::os::fd::AsRawFd;

    fn unique_suffix(tag: &str) -> String {
        format!(
            "test/scheduling-loop/{tag}/{}",
            mint_machine_global_unique_name_suffix()
        )
    }

    fn listener_fd_of(
        listener: &iceoryx2::port::listener::Listener<ipc_threadsafe::Service>,
    ) -> i32 {
        // SAFETY: every caller uses the fd only while `listener` is alive.
        unsafe { listener.file_descriptor().native_handle() }
    }

    /// A destination that loses its last inbound link drops its listener, and
    /// the next connect creates a new one the readiness queue never saw. The runner
    /// keeps its waiter on the listener the mailboxes hold now, so a frame on
    /// the reconnected link wakes it. Revert lock: register the listener once
    /// before the loop and the second notify below wakes nothing.
    #[test]
    fn the_waiter_follows_a_listener_replaced_after_the_last_link_went_away() {
        let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
        let open_event_service = |suffix: &str| {
            node.service_builder(&ServiceName::new(&unique_suffix(suffix)).unwrap())
                .event()
                .max_notifiers(1)
                .max_listeners(1)
                .open_or_create()
                .unwrap()
        };
        let mut waiter = None;
        let mut waiter_setup_failed = false;

        let first = open_event_service("replaced-first");
        let first_listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&first)
                .unwrap();
        let first_fd = listener_fd_of(&first_listener);
        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: Some((first_fd, 1)),
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        let first_readiness_queue_fd = waiter
            .as_ref()
            .expect("a waiter for the first listener")
            .readiness_queue
            .readiness_queue_fd
            .as_raw_fd();

        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: Some((first_fd, 1)),
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        assert_eq!(
            waiter
                .as_ref()
                .map(|registered| registered.readiness_queue.readiness_queue_fd.as_raw_fd()),
            Some(first_readiness_queue_fd),
            "the same listener keeps the same waiter"
        );

        // The last link goes, and the listener with it.
        drop(first_listener);
        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: None,
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        assert!(
            waiter.is_none(),
            "a waiter on a dropped listener is released"
        );

        // A reconnect creates a new listener, on a fresh notify service.
        let second = open_event_service("replaced-second");
        let second_listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&second)
                .unwrap();
        let second_fd = listener_fd_of(&second_listener);
        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: Some((second_fd, 2)),
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        let waiter = waiter.expect("a waiter for the new listener");
        let notifier = second.notifier_builder().create().unwrap();

        notifier.notify().unwrap();
        let outcome = waiter.wait(std::time::Duration::ZERO);
        assert!(
            matches!(outcome, ReactiveLoopWakeOutcome::Notified),
            "a notify on the reconnected link must wake the runner; got {outcome:?}"
        );
        second_listener.try_wait(|_| {}).unwrap();
    }
}
