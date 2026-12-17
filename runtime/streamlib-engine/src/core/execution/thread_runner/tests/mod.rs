// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::context::ProjectBeat;
use crate::core::execution::node_scheduling_loop::{
    ContinuousLoopWaitOutcome, ContinuousPace, ContinuousSchedule, ReactiveLoopFdWaiter,
    ReactiveLoopWaitedFds, ReactiveLoopWakeOutcome, next_continuous_deadline_ns,
    wait_for_a_deadline_or_a_control,
};
use crate::core::graph::{NodeState, ShutdownChannelComponent};
use crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix;
use iceoryx2::prelude::*;
use std::os::fd::AsRawFd;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

fn unique_suffix(tag: &str) -> String {
    format!(
        "test/runner/{tag}/{}",
        mint_machine_global_unique_name_suffix()
    )
}

/// A production shutdown channel and a duplicate of its wake fd, as the
/// spawn op hands one to a reactive runner.
fn shutdown_channel_and_its_wake_fd() -> (ShutdownChannelComponent, OwnedFd) {
    let shutdown_channel = ShutdownChannelComponent::new();
    let shutdown_wake_fd = shutdown_channel
        .try_clone_shutdown_wake_fd()
        .expect("the shutdown wake fd duplicates");
    (shutdown_channel, shutdown_wake_fd)
}

fn ports_would_return_something(node: &Arc<Mutex<NodeInstance>>) -> Option<bool> {
    node.lock()
        .iceoryx2_input_mailboxes_inner()
        .map(|mailboxes| mailboxes.any_port_has_data())
}

fn drain_input_listener(node: &Arc<Mutex<NodeInstance>>) {
    if let Some(mailboxes) = node.lock().iceoryx2_input_mailboxes_inner() {
        mailboxes.drain_listener();
    }
}

fn run_reactive_scheduling_loop_calling_on_process(
    node: &Arc<Mutex<NodeInstance>>,
    shutdown_rx: &crossbeam_channel::Receiver<()>,
    shutdown_wake_fd: Option<OwnedFd>,
    mut on_process: impl FnMut(),
) {
    let project_clock = ProjectClock::starting_now(crate::core::context::ProjectClockSpec::real());
    let step_progress = StepProgressOfOneNode::default();
    let mut host = NodeSchedulingLoopHostOnAnEngineThread {
        node,
        shutdown_rx,
        shutdown_wake_fd,
        project_clock: &project_clock,
        step_progress: &step_progress,
        process: |_counted_on_the_step_ledger| on_process(),
    };
    run_reactive_scheduling_loop("Preactive-scheduling", &mut host);
}

/// Wait on `project_clock` for `deadline_ns` the way a continuous loop does,
/// on an engine thread's host over `shutdown_rx`.
fn wait_for_project_time_or_shutdown(
    project_clock: &ProjectClock,
    deadline_ns: i64,
    shutdown_rx: &crossbeam_channel::Receiver<()>,
    stops_waiting_early: impl Fn() -> bool,
) -> ContinuousLoopWaitOutcome {
    let (node, _mailboxes) = input_only_node_with_plain_port(None);
    let step_progress = StepProgressOfOneNode::default();
    let mut host = NodeSchedulingLoopHostOnAnEngineThread {
        node: &node,
        shutdown_rx,
        shutdown_wake_fd: None,
        project_clock,
        step_progress: &step_progress,
        process: |_| {},
    };
    wait_for_a_deadline_or_a_control(&mut host, project_clock, deadline_ns, stops_waiting_early)
}

fn listener_fd_of(listener: &iceoryx2::port::listener::Listener<ipc_threadsafe::Service>) -> i32 {
    // SAFETY: every caller uses the fd only while `listener` is alive.
    unsafe { listener.file_descriptor().native_handle() }
}

#[test]
fn a_bag_that_does_not_complete_a_window_does_not_dispatch_the_reactive_runner() {
    use crate::core::test_support::MockWindowedAudioConsumerNode;

    let mut instance = NodeInstance::new(Box::new(
        <MockWindowedAudioConsumerNode::Node as crate::core::GeneratedNode>::from_config(
            Default::default(),
        )
        .expect("the mock constructs from its default config"),
    ));
    instance
        .install_iceoryx2_resources()
        .expect("the mock accepts its iceoryx2 resources");
    let mailboxes = instance
        .iceoryx2_input_mailboxes_inner()
        .expect("a windowed mock holds input mailboxes");
    mailboxes.add_windowed_port(
        "audio",
        crate::iceoryx2::ReadMode::ReadNextInOrder,
        windowed_mock_contract(),
    );
    let node = Arc::new(Mutex::new(instance));

    assert_eq!(
        ports_would_return_something(&node),
        Some(false),
        "an empty windowed port must not dispatch"
    );

    // A third of the declared 512-sample window.
    let link_into_audio = a_test_link_into(&mailboxes, "audio");
    link_into_audio.send(&one_mono_audio_frame_for(160, 0));
    assert_eq!(
        ports_would_return_something(&node),
        Some(false),
        "160 of 512 samples is not a window, and dispatching here would hand \
         `process()` an empty read"
    );

    for block in 1..4i64 {
        link_into_audio.send(&one_mono_audio_frame_for(
            160,
            block * 160 * 1_000_000_000 / 16_000,
        ));
    }
    assert_eq!(
        ports_would_return_something(&node),
        Some(true),
        "640 samples completes a window, and a ready window must not sit latent"
    );
}

/// A node with one output port and no inputs.
fn a_mock_output_only_node() -> NodeInstance {
    NodeInstance::new(Box::new(
        <crate::core::test_support::MockOutputOnlyNode::Node as crate::core::GeneratedNode>::from_config(
            Default::default(),
        )
        .expect("the mock constructs from its default config"),
    ))
}

#[test]
fn a_node_with_no_input_mailboxes_is_not_gated_at_all() {
    let node = Arc::new(Mutex::new(a_mock_output_only_node()));

    assert_eq!(
        ports_would_return_something(&node),
        None,
        "there is nothing to gate on, and each caller says what that means"
    );
}

fn windowed_mock_contract() -> crate::iceoryx2::ResolvedAudioWindowContract {
    crate::iceoryx2::ResolvedAudioWindowContract::from_declared_values(
        &crate::core::descriptors::AudioWindowContractDeclaredValues {
            sample_rate: 16_000,
            channels: Some(1),
            dtype: "f32".to_string(),
            window_size: 512,
            hop: 512,
        },
    )
    .expect("the mock's own declaration resolves")
}

/// One sample carrying `frames` mono 16 kHz samples as an audio block bag.
fn one_mono_audio_frame_for(
    frames: usize,
    first_sample_timestamp_ns: i64,
) -> crate::iceoryx2::channel_sample_test_support::TestChannelSample {
    crate::iceoryx2::channel_sample_test_support::TestChannelSample::of_a_mono_channels_block(
        frames,
        16_000,
        first_sample_timestamp_ns,
    )
}

struct ReactiveSchedulingLoopOnItsOwnThread {
    process_calls: Arc<AtomicUsize>,
    shutdown_channel: ShutdownChannelComponent,
    loop_thread: std::thread::JoinHandle<()>,
}

impl ReactiveSchedulingLoopOnItsOwnThread {
    fn start(
        node: Arc<Mutex<NodeInstance>>,
        mailboxes: Arc<crate::iceoryx2::InputMailboxesInner>,
        each_dispatch_takes: std::time::Duration,
    ) -> Self {
        let process_calls: Arc<AtomicUsize> = Arc::default();
        let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
        let shutdown_receiver = shutdown_channel
            .take_receiver()
            .expect("a fresh shutdown channel holds its receiver");
        let loop_thread = std::thread::spawn({
            let process_calls = Arc::clone(&process_calls);
            move || {
                run_reactive_scheduling_loop_calling_on_process(
                    &node,
                    &shutdown_receiver,
                    Some(shutdown_wake_fd),
                    || {
                        let _ = mailboxes.read_raw("in1");
                        std::thread::sleep(each_dispatch_takes);
                        process_calls.fetch_add(1, Ordering::Relaxed);
                    },
                )
            }
        });
        Self {
            process_calls,
            shutdown_channel,
            loop_thread,
        }
    }

    fn process_calls(&self) -> usize {
        self.process_calls.load(Ordering::Relaxed)
    }

    /// Whether the node has processed `times` times within `deadline`.
    fn processed_within(&self, times: usize, deadline: std::time::Duration) -> bool {
        let started = std::time::Instant::now();
        while started.elapsed() < deadline {
            if self.process_calls() >= times {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.process_calls() >= times
    }

    fn stop(self) {
        self.shutdown_channel.signal_shutdown();
        self.loop_thread
            .join()
            .expect("the scheduling loop must not panic");
    }
}

fn input_only_node_with_plain_port(
    listener: Option<iceoryx2::port::listener::Listener<ipc_threadsafe::Service>>,
) -> (
    Arc<Mutex<NodeInstance>>,
    Arc<crate::iceoryx2::InputMailboxesInner>,
) {
    use crate::core::test_support::MockInputOnlyNode;

    let mut instance = NodeInstance::new(Box::new(
        <MockInputOnlyNode::Node as crate::core::GeneratedNode>::from_config(Default::default())
            .expect("the mock constructs from its default config"),
    ));
    instance
        .install_iceoryx2_resources()
        .expect("the mock accepts its iceoryx2 resources");
    let mailboxes = instance
        .iceoryx2_input_mailboxes_inner()
        .expect("an input-only mock holds input mailboxes");
    mailboxes.add_port("in1", 16, crate::iceoryx2::ReadMode::ReadNextInOrder);
    if let Some(listener) = listener {
        mailboxes.set_listener(listener);
    }
    (Arc::new(Mutex::new(instance)), mailboxes)
}

/// One wire frame stamped for `in1`, carrying four opaque bytes.
fn one_frame_for_in1() -> crate::iceoryx2::channel_sample_test_support::TestChannelSample {
    crate::iceoryx2::channel_sample_test_support::TestChannelSample::carrying(0, &[0; 4])
}

/// A test link bound into `port` of `mailboxes`.
fn a_test_link_into(
    mailboxes: &crate::iceoryx2::InputMailboxesInner,
    port: &str,
) -> crate::iceoryx2::channel_sample_test_support::TestLinkIntoAnInputPort {
    crate::iceoryx2::channel_sample_test_support::TestLinkIntoAnInputPort::bound_into(
        mailboxes, port, 16,
    )
}

fn open_one_listener_event_service(
    node: &iceoryx2::node::Node<ipc_threadsafe::Service>,
    tag: &str,
) -> iceoryx2::service::port_factory::event::PortFactory<ipc_threadsafe::Service> {
    node.service_builder(&ServiceName::new(&unique_suffix(tag)).unwrap())
        .event()
        .max_notifiers(1)
        .max_listeners(1)
        .open_or_create()
        .unwrap()
}

#[test]
fn a_node_slower_than_its_upstream_keeps_every_notify_deliverable() {
    const FRAMES_AT_ONE_KILOHERTZ: usize = 1000;

    let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let service = open_one_listener_event_service(&node, "slow-consumer");
    let notifier = service.notifier_builder().create().unwrap();
    let (node, mailboxes) = input_only_node_with_plain_port(Some(
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
            .unwrap(),
    ));
    let link_into_in1 = a_test_link_into(&mailboxes, "in1");
    let running = ReactiveSchedulingLoopOnItsOwnThread::start(
        node,
        Arc::clone(&mailboxes),
        std::time::Duration::from_millis(2),
    );

    let mut undelivered_notifies = 0;
    for _ in 0..FRAMES_AT_ONE_KILOHERTZ {
        link_into_in1.send(&one_frame_for_in1());
        if notifier.notify().unwrap() == 0 {
            undelivered_notifies += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let dispatches = running.process_calls();
    running.stop();

    assert!(
        dispatches >= 100,
        "the consumer must have been kept busy for the burst; it dispatched {dispatches} times"
    );
    assert_eq!(
        undelivered_notifies, 0,
        "{undelivered_notifies} of {FRAMES_AT_ONE_KILOHERTZ} notifies reached nobody"
    );
}

/// A first live link creates its subscriber before its listener, so a bag
/// published in between notifies nobody and waits in the subscriber. The
/// runner reaches its next pass with that bag queued and a listener holding
/// nothing, which is the state built here before the loop starts.
///
/// Fail-without-fix: drop the check before the wait and the runner sleeps
/// on the empty listener until the upstream publishes again.
#[test]
fn a_bag_queued_before_the_listener_existed_is_dispatched_with_no_notify() {
    let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let service = open_one_listener_event_service(&node, "first-link-gap");
    let (node, mailboxes) = input_only_node_with_plain_port(None);
    let link_into_in1 = a_test_link_into(&mailboxes, "in1");
    link_into_in1.send(&one_frame_for_in1());
    mailboxes.set_listener(
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
            .unwrap(),
    );

    let running =
        ReactiveSchedulingLoopOnItsOwnThread::start(node, mailboxes, std::time::Duration::ZERO);
    let dispatched = running.processed_within(1, std::time::Duration::from_secs(2));
    running.stop();
    assert!(
        dispatched,
        "the queued bag must be dispatched without waiting for a notify"
    );
}

/// The drain every reactive tick runs leaves the listener fd not readable
/// however many notifications piled up behind it, and the next send makes
/// it readable again — so a wait after a drain wakes only for something new.
///
/// Fail-without-fix: make `drain_input_listener` a no-op and the fd still
/// reads readable after the drain.
#[test]
fn a_drained_listener_waits_for_the_next_send_however_many_came_before() {
    use crate::core::test_support::MockInputOnlyNode;

    let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let service = open_one_listener_event_service(&node, "drain-then-wait");
    let notifier = service.notifier_builder().create().unwrap();

    let mut instance = NodeInstance::new(Box::new(
        <MockInputOnlyNode::Node as crate::core::GeneratedNode>::from_config(Default::default())
            .expect("the mock constructs from its default config"),
    ));
    instance
        .install_iceoryx2_resources()
        .expect("the mock accepts its iceoryx2 resources");
    let input_mailboxes = instance
        .iceoryx2_input_mailboxes_inner()
        .expect("an input-only mock holds input mailboxes");
    input_mailboxes.set_listener(
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
            .unwrap(),
    );
    let waiter = ReactiveLoopFdWaiter::new(ReactiveLoopWaitedFds {
        listener: Some((
            input_mailboxes
                .listener_fd()
                .expect("the listener was just installed"),
            1,
        )),
        reactive_loop_wake_fd: input_mailboxes.reactive_loop_wake_fd(),
        control_arrival_fd: None,
    })
    .expect("the readiness queue registers the listener fd and the mailboxes' wake");
    let node = Arc::new(Mutex::new(instance));

    for _ in 0..8192 {
        notifier.notify().unwrap();
    }
    drain_input_listener(&node);
    let outcome_after_the_drain = waiter.wait(std::time::Duration::ZERO);
    assert!(
        matches!(outcome_after_the_drain, ReactiveLoopWakeOutcome::TimedOut),
        "a drained listener must not wake the next wait; got {outcome_after_the_drain:?}"
    );

    notifier.notify().unwrap();
    let outcome_after_the_next_send = waiter.wait(std::time::Duration::ZERO);
    assert!(
        matches!(
            outcome_after_the_next_send,
            ReactiveLoopWakeOutcome::Notified
        ),
        "the next send must wake the wait; got {outcome_after_the_next_send:?}"
    );
}

/// A waiter on a fresh listener, and the notifier that feeds it.
struct ListenerWaiterFixture {
    _node: iceoryx2::node::Node<ipc_threadsafe::Service>,
    notifier: iceoryx2::port::notifier::Notifier<ipc_threadsafe::Service>,
    listener: iceoryx2::port::listener::Listener<ipc_threadsafe::Service>,
    shutdown_channel: ShutdownChannelComponent,
    waiter: ReactiveLoopFdWaiter,
    /// Registered by the waiter without being owned by it.
    _shutdown_wake_fd: OwnedFd,
}

impl ListenerWaiterFixture {
    fn new(tag: &str) -> Self {
        let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
        let service = open_one_listener_event_service(&node, tag);
        let notifier = service.notifier_builder().create().unwrap();
        let listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
                .unwrap();
        let (shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
        let waiter = ReactiveLoopFdWaiter::new(ReactiveLoopWaitedFds {
            listener: Some((listener_fd_of(&listener), 1)),
            reactive_loop_wake_fd: None,
            control_arrival_fd: Some(shutdown_wake_fd.as_raw_fd()),
        })
        .expect("the readiness queue registers both fds");
        Self {
            _node: node,
            notifier,
            listener,
            shutdown_channel,
            waiter,
            _shutdown_wake_fd: shutdown_wake_fd,
        }
    }
}

/// The waiter reports the listener's readiness. Level-triggered, so the
/// notify lands first and the wait is a zero-bound poll.
#[test]
fn a_delivered_notify_makes_the_wait_report_notified() {
    let fixture = ListenerWaiterFixture::new("wait-notified");
    fixture.notifier.notify().unwrap();

    let outcome = fixture.waiter.wait(std::time::Duration::ZERO);

    assert!(
        matches!(outcome, ReactiveLoopWakeOutcome::Notified),
        "expected Notified, got {outcome:?}"
    );
    fixture.listener.try_wait(|_| {}).unwrap();
}

/// The production shutdown signal makes the waiter report shutdown, with
/// no listener activity at all.
#[test]
fn a_signaled_shutdown_makes_the_wait_report_shutdown() {
    let fixture = ListenerWaiterFixture::new("wait-shutdown");
    fixture.shutdown_channel.signal_shutdown();

    let outcome = fixture.waiter.wait(std::time::Duration::ZERO);

    assert!(
        matches!(outcome, ReactiveLoopWakeOutcome::ControlArrived),
        "expected Shutdown, got {outcome:?}"
    );
}

/// A runner woken by both exits rather than draining one more frame.
#[test]
fn shutdown_outranks_a_notify_reported_by_the_same_wait() {
    let fixture = ListenerWaiterFixture::new("wait-both");
    fixture.notifier.notify().unwrap();
    fixture.shutdown_channel.signal_shutdown();

    let outcome = fixture.waiter.wait(std::time::Duration::ZERO);

    assert!(
        matches!(outcome, ReactiveLoopWakeOutcome::ControlArrived),
        "expected Shutdown, got {outcome:?}"
    );
    fixture.listener.try_wait(|_| {}).unwrap();
}

/// A wait with nothing to report returns on its own, which is what lets a
/// runner whose listener was replaced while it slept come round to rebuild
/// rather than sleeping on a dead fd until shutdown.
#[test]
fn a_wait_with_nothing_to_report_times_out() {
    let fixture = ListenerWaiterFixture::new("wait-idle");

    let outcome = fixture.waiter.wait(std::time::Duration::ZERO);

    assert!(
        matches!(outcome, ReactiveLoopWakeOutcome::TimedOut),
        "an idle wait must time out rather than block; got {outcome:?}"
    );
}

/// The one cross-thread check: a shutdown made visible only on the wake
/// fd ends a reactive loop blocked in its wait. The crossbeam half of the
/// shutdown is withheld, so the channel-poll fallback never exits here.
/// The deadline is generous and nothing is asserted about latency.
#[test]
fn a_shutdown_seen_only_on_the_wake_fd_ends_a_loop_blocked_in_its_wait() {
    let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
    let service = open_one_listener_event_service(&node, "loop-wake-fd-shutdown");
    let (node, _mailboxes) = input_only_node_with_plain_port(Some(
        crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&service)
            .unwrap(),
    ));
    let (shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let (withheld_shutdown_sender, withheld_shutdown_receiver) = crossbeam_channel::bounded(1);
    let (loop_exited_sender, loop_exited_receiver) = crossbeam_channel::bounded(1);
    let loop_thread = std::thread::spawn(move || {
        run_reactive_scheduling_loop_calling_on_process(
            &node,
            &withheld_shutdown_receiver,
            Some(shutdown_wake_fd),
            || {},
        );
        let _ = loop_exited_sender.send(());
    });

    shutdown_channel.signal_shutdown();
    let exited_on_the_wake_fd = loop_exited_receiver
        .recv_timeout(std::time::Duration::from_secs(10))
        .is_ok();
    let _ = withheld_shutdown_sender.send(());
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");

    assert!(
        exited_on_the_wake_fd,
        "the loop never saw the wake fd's shutdown, so it is not waiting on it"
    );
}

#[test]
fn a_helper_dying_soon_after_each_start_is_restarted_four_times_then_fails() {
    let id = NodeRunId::from("Pblur");
    let state = ObservableNodeState::new(NodeState::Running);
    let mut restart_backoff = ChildProcessRestartBackoff::new();

    for death in 1..=4 {
        let next_start = after_a_helper_process_death(
            &id,
            &state,
            &mut restart_backoff,
            HelperProcessRunEnd::Died(format!(
                "its helper process ended with exit status: {death}"
            )),
            Duration::from_millis(200),
        );
        assert!(next_start.is_some(), "death {death} gave up");
        assert_eq!(state.current(), NodeState::Restarting);
    }
    let fifth = after_a_helper_process_death(
        &id,
        &state,
        &mut restart_backoff,
        HelperProcessRunEnd::Died("its helper process ended with exit status: 5".to_string()),
        Duration::ZERO,
    );

    assert!(fifth.is_none());
    assert_eq!(state.current(), NodeState::Error);
    assert_eq!(
        state.failure().map(|failure| failure.cause.on_the_wire()),
        Some(DiagnosticKindOnTheWire::HelperProcessKeepsDying),
        "a helper given up on fails its node as one that keeps dying"
    );
    let failure_reason = state.failure_reason().expect("the failure is explained");
    assert!(
        failure_reason.contains("ended 5 times in a row")
            && failure_reason.contains("last died")
            && failure_reason.ends_with("exit status: 5"),
        "{failure_reason}"
    );
    assert_eq!(
        state
            .helper_process_restart_record()
            .last_exit_reason
            .as_deref(),
        Some("its helper process ended with exit status: 5")
    );
}

/// A helper whose last restart the engine could not make fails its node as one not
/// restarted, not as one that keeps dying. Mental-revert: a restart refusal counted as one
/// more death answers `helper_process_keeps_dying`.
#[test]
fn a_helper_whose_restarts_keep_being_refused_fails_as_not_restarted() {
    let id = NodeRunId::from("Pblur");
    let state = ObservableNodeState::new(NodeState::Running);
    let mut restart_backoff = ChildProcessRestartBackoff::new();
    for death in 1..=4 {
        after_a_helper_process_death(
            &id,
            &state,
            &mut restart_backoff,
            HelperProcessRunEnd::Died(format!("exit status: {death}")),
            Duration::from_millis(200),
        )
        .expect("a helper is restarted before the limit");
    }

    let fifth = after_a_helper_process_death(
        &id,
        &state,
        &mut restart_backoff,
        HelperProcessRunEnd::NotRestarted("its venv's python is gone".to_string()),
        Duration::ZERO,
    );

    assert!(fifth.is_none());
    assert_eq!(
        state.failure().map(|failure| failure.cause.on_the_wire()),
        Some(DiagnosticKindOnTheWire::HelperProcessNotRestarted)
    );
    let failure_reason = state.failure_reason().expect("the failure is explained");
    assert!(
        failure_reason.contains("could not be started again")
            && failure_reason.ends_with("its venv's python is gone"),
        "{failure_reason}"
    );
}

#[test]
fn a_helper_that_ran_healthily_before_dying_starts_again_after_the_first_wait() {
    let id = NodeRunId::from("Pblur");
    let state = ObservableNodeState::new(NodeState::Running);
    let mut restart_backoff = ChildProcessRestartBackoff::new();
    let before = Instant::now();

    let next_start = after_a_helper_process_death(
        &id,
        &state,
        &mut restart_backoff,
        HelperProcessRunEnd::Died("its helper process ended with signal: 11 (SIGSEGV)".to_string()),
        Duration::from_secs(3600),
    )
    .expect("a healthy helper is never given up on");

    assert_eq!(state.current(), NodeState::Restarting);
    assert!(next_start >= before + Duration::from_secs(1));
    assert!(next_start < before + Duration::from_secs(2));
}

#[test]
fn a_continuous_deadline_steps_one_interval_on_its_grid() {
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_050), 1_100);
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 900), 1_100);
}

#[test]
fn a_run_that_ends_on_its_next_deadline_keeps_the_grid() {
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_100), 1_100);
}

#[test]
fn an_overrun_runs_again_at_once_instead_of_waiting_for_the_next_grid_slot() {
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_117), 1_117);
    assert_eq!(next_continuous_deadline_ns(1_000, 100, 1_350), 1_350);
}

/// How many runs of `run_ns` each a continuous loop on `interval_ns` starts in one second.
fn runs_in_one_second(interval_ns: i64, run_ns: i64) -> u32 {
    let (mut deadline_ns, mut runs) = (0_i64, 0);
    while deadline_ns < 1_000_000_000 {
        runs += 1;
        deadline_ns = next_continuous_deadline_ns(deadline_ns, interval_ns, deadline_ns + run_ns);
    }
    runs
}

#[test]
fn a_frame_a_little_over_its_16_ms_interval_runs_near_60_a_second() {
    assert_eq!(runs_in_one_second(16_000_000, 17_000_000), 59);
    assert_eq!(runs_in_one_second(16_000_000, 20_000_000), 50);
}

#[test]
fn a_frame_inside_its_16_ms_interval_keeps_the_grid_cadence() {
    assert_eq!(runs_in_one_second(16_000_000, 12_000_000), 63);
}

/// A continuous loop on real time whose every run takes 17 ms of its 16 ms interval runs close
/// to 59 times a second, measured over its first 60 runs or more.
///
/// Fail-without-fix: wait for the next grid slot after an overrun, and the loop runs every 32 ms,
/// about 31 times a second.
#[test]
fn a_real_time_loop_whose_runs_take_17_ms_of_a_16_ms_interval_runs_near_59_a_second() {
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let run_starts = Arc::new(Mutex::new(Vec::new()));
    let run_starts_noted_by_the_loop = Arc::clone(&run_starts);
    let loop_thread = std::thread::spawn(move || {
        let node = Arc::new(Mutex::new(a_mock_output_only_node()));
        let project_clock =
            ProjectClock::starting_now(crate::core::context::ProjectClockSpec::real());
        let step_progress = StepProgressOfOneNode::default();
        let mut host = NodeSchedulingLoopHostOnAnEngineThread {
            node: &node,
            shutdown_rx: &shutdown_receiver,
            shutdown_wake_fd: Some(shutdown_wake_fd),
            project_clock: &project_clock,
            step_progress: &step_progress,
            process: |_| {
                run_starts_noted_by_the_loop.lock().push(Instant::now());
                std::thread::sleep(Duration::from_millis(17));
            },
        };
        run_continuous_scheduling_loop_on_real_time(&mut host, 16);
    });

    let given_up_at = Instant::now() + Duration::from_secs(10);
    while run_starts.lock().len() < 60 && Instant::now() < given_up_at {
        std::thread::sleep(Duration::from_millis(10));
    }
    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");

    let run_starts = run_starts.lock();
    assert!(
        run_starts.len() >= 60,
        "ran only {} times in 10 s",
        run_starts.len()
    );
    let (first, last) = (run_starts[0], run_starts[run_starts.len() - 1]);
    let runs_a_second = (run_starts.len() - 1) as f64 / (last - first).as_secs_f64();
    assert!(
        (40.0..=62.5).contains(&runs_a_second),
        "ran {runs_a_second:.1} times a second over {} runs",
        run_starts.len()
    );
}

#[test]
fn a_continuous_node_declaring_no_interval_follows_the_projects_beat() {
    assert_eq!(
        ContinuousPace::of(0, ProjectBeat::DEFAULT),
        ContinuousPace::TheProjectsBeat(ProjectBeat::DEFAULT)
    );
    assert_eq!(
        ContinuousPace::of(1_000, ProjectBeat::DEFAULT),
        ContinuousPace::Interval {
            interval_ns: 1_000_000_000
        }
    );
}

#[test]
fn a_node_on_the_beat_starts_on_the_tick_fallen_and_runs_on_each_tick_after() {
    let beat = ProjectBeat::DEFAULT;
    let mut schedule =
        ContinuousSchedule::starting_at(ContinuousPace::TheProjectsBeat(beat), 20_000_000);
    assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(1));
    for tick in 2..10 {
        assert_eq!(
            schedule.after_a_run_ended_at(schedule.deadline_ns() + 4_000_000),
            0
        );
        assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(tick));
    }
    assert_eq!(schedule.ticks_skipped(), 0);
}

#[test]
fn a_node_on_the_beat_whose_run_goes_past_ticks_skips_and_counts_them() {
    let beat = ProjectBeat::DEFAULT;
    let mut schedule = ContinuousSchedule::starting_at(ContinuousPace::TheProjectsBeat(beat), 0);
    // A run of 40 ms from tick 0 ends inside tick 2: tick 1 is skipped and
    // tick 2 runs at once, never tick 1 late.
    assert_eq!(schedule.after_a_run_ended_at(40_000_000), 1);
    assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(2));
    assert_eq!(
        schedule.after_a_run_ended_at(beat.pace_ns_of_tick(2) + 1),
        0
    );
    assert_eq!(schedule.deadline_ns(), beat.pace_ns_of_tick(3));
    assert_eq!(schedule.ticks_skipped(), 1);
}

/// Every node on the project's beat runs on the same ticks, wherever on the
/// beat it starts, so two continuous nodes are in phase with no drift.
///
/// Fail-without-fix: on a private grid of `start + k × 16 ms` the two nodes
/// below run 8 ms apart forever, and 62.5 times a second against a 60 Hz beat.
#[test]
fn two_nodes_on_the_beat_run_on_the_same_ticks_whenever_each_started() {
    let beat = ProjectBeat::DEFAULT;
    let deadlines_of_a_node_starting_at = |start_ns: i64| {
        let mut schedule = ContinuousSchedule::starting_at(ContinuousPace::of(0, beat), start_ns);
        let mut deadlines = Vec::new();
        while deadlines.len() < 600 {
            deadlines.push(schedule.deadline_ns());
            schedule.after_a_run_ended_at(schedule.deadline_ns() + 1_000_000);
        }
        deadlines
    };
    let early = deadlines_of_a_node_starting_at(0);
    let late = deadlines_of_a_node_starting_at(beat.pace_ns_of_tick(10) + 8_000_000);
    assert!(
        early[10..] == late[..590],
        "the two nodes ran out of phase: {:?} against {:?}",
        &early[10..13],
        &late[..3]
    );
    assert_eq!(*early.last().unwrap(), beat.pace_ns_of_tick(599));
    assert_eq!(beat.pace_ns_of_tick(600), 10_000_000_000);
}

/// A continuous node declaring no interval runs once on each tick of its
/// project's 60 Hz beat on the machine's clock, never twice on one tick.
///
/// Fail-without-fix: a node with no interval ran every 100 µs, thousands of
/// times a second.
#[test]
fn a_real_time_loop_with_no_interval_runs_once_on_each_tick_of_the_beat() {
    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let project_clock = Arc::new(ProjectClock::starting_now(
        crate::core::context::ProjectClockSpec::real(),
    ));
    let run_pace_times = Arc::new(Mutex::new(Vec::new()));
    let run_pace_times_noted_by_the_loop = Arc::clone(&run_pace_times);
    let project_clock_of_the_loop = Arc::clone(&project_clock);
    let loop_thread = std::thread::spawn(move || {
        let node = Arc::new(Mutex::new(a_mock_output_only_node()));
        let step_progress = StepProgressOfOneNode::default();
        let clock = &*project_clock_of_the_loop;
        let mut host = NodeSchedulingLoopHostOnAnEngineThread {
            node: &node,
            shutdown_rx: &shutdown_receiver,
            shutdown_wake_fd: Some(shutdown_wake_fd),
            project_clock: clock,
            step_progress: &step_progress,
            process: |_| {
                run_pace_times_noted_by_the_loop
                    .lock()
                    .push(clock.pace_now_ns());
            },
        };
        run_continuous_scheduling_loop_on_its_project_clock(&mut host, clock, 0);
    });

    std::thread::sleep(Duration::from_millis(500));
    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");

    let beat = project_clock.beat();
    let ticks: Vec<i64> = run_pace_times
        .lock()
        .iter()
        .map(|&pace_ns| beat.tick_at(pace_ns).index)
        .collect();
    assert!(
        (20..=32).contains(&ticks.len()),
        "ran {} times in half a second",
        ticks.len()
    );
    assert!(
        ticks.windows(2).all(|pair| pair[0] < pair[1]),
        "a tick ran twice: {ticks:?}"
    );
}

fn a_scaled_project_clock(scale: f64) -> ProjectClock {
    ProjectClock::starting_now(crate::core::context::ProjectClockSpec::Scaled {
        scale,
        step_ns: crate::core::context::DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS,
    })
}

#[test]
fn a_wait_on_a_half_speed_project_takes_twice_the_project_time_on_the_machine_clock() {
    let project_clock = a_scaled_project_clock(0.5);
    let (_shutdown_tx, shutdown_rx) = crossbeam_channel::unbounded::<()>();
    let machine_started = Instant::now();
    let deadline_project_ns = project_clock.now_ns() + 20_000_000;

    let outcome = wait_for_project_time_or_shutdown(
        &project_clock,
        deadline_project_ns,
        &shutdown_rx,
        || false,
    );

    assert_eq!(outcome, ContinuousLoopWaitOutcome::DeadlineReached);
    assert!(machine_started.elapsed() >= Duration::from_millis(40));
    assert!(project_clock.now_ns() >= deadline_project_ns);
}

#[test]
fn a_rescale_reaches_a_wait_already_under_way() {
    let project_clock = Arc::new(a_scaled_project_clock(0.001));
    let (_shutdown_tx, shutdown_rx) = crossbeam_channel::unbounded::<()>();
    let deadline_project_ns = project_clock.now_ns() + 50_000_000;
    let rescaling_clock = Arc::clone(&project_clock);
    let rescaler = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        rescaling_clock
            .rescale("warped", 1.0)
            .expect("a scaled clock rescales");
    });
    let machine_started = Instant::now();

    let outcome = wait_for_project_time_or_shutdown(
        &project_clock,
        deadline_project_ns,
        &shutdown_rx,
        || false,
    );

    rescaler.join().expect("the rescaling thread finishes");
    assert_eq!(outcome, ContinuousLoopWaitOutcome::DeadlineReached);
    assert!(machine_started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_shutdown_ends_a_continuous_wait_before_its_deadline() {
    let project_clock = a_scaled_project_clock(0.001);
    let (shutdown_tx, shutdown_rx) = crossbeam_channel::unbounded::<()>();
    shutdown_tx.send(()).expect("the shutdown channel is open");

    let outcome = wait_for_project_time_or_shutdown(
        &project_clock,
        project_clock.now_ns() + 1_000_000_000,
        &shutdown_rx,
        || false,
    );

    assert_eq!(outcome, ContinuousLoopWaitOutcome::Stopped);
}

/// A node whose output `out1` keeps its last message and has written it before any link.
fn a_node_that_wrote_a_kept_message_before_any_link() -> (
    Arc<Mutex<NodeInstance>>,
    Arc<crate::iceoryx2::OutputWriterInner>,
) {
    use crate::iceoryx2::MessageGroupBoundary;

    let mut instance = a_mock_output_only_node();
    instance
        .install_iceoryx2_resources()
        .expect("the mock accepts its iceoryx2 resources");
    let output_writer = instance
        .iceoryx2_output_writer_inner()
        .expect("an output-only mock holds an output writer");
    output_writer.keep_the_last_message_of_output_ports(["out1".to_string()]);
    output_writer
        .write_bytes_with_timestamp("out1", b"the value", 0, MessageGroupBoundary::StartsGroup)
        .expect("a write to a declared port no link reached sends nothing");
    (Arc::new(Mutex::new(instance)), output_writer)
}

/// Run `scheduling_loop` on its own thread over an engine thread's host for `node` on a project
/// clock of `project_clock_spec`, link the node's `out1` and connect a reader while the loop
/// idles, and answer what the reader read within `deadline`.
fn what_a_reader_connected_while_the_loop_idles_reads(
    node: Arc<Mutex<NodeInstance>>,
    output_writer: &crate::iceoryx2::OutputWriterInner,
    project_clock_spec: crate::core::context::ProjectClockSpec,
    deadline: Duration,
    scheduling_loop: impl FnOnce(
        &mut NodeSchedulingLoopHostOnAnEngineThread<'_, fn(bool)>,
        &ProjectClock,
    ) + Send
    + 'static,
) -> Option<Vec<u8>> {
    use crate::iceoryx2::channel_sample_test_support::{
        a_test_channel, install_a_test_channel_publisher, stamped_payload_of,
    };

    let (mut shutdown_channel, shutdown_wake_fd) = shutdown_channel_and_its_wake_fd();
    let shutdown_receiver = shutdown_channel
        .take_receiver()
        .expect("a fresh shutdown channel holds its receiver");
    let loop_thread = std::thread::spawn(move || {
        let project_clock = ProjectClock::starting_now(project_clock_spec);
        let step_progress = StepProgressOfOneNode::default();
        let mut host = NodeSchedulingLoopHostOnAnEngineThread {
            node: &node,
            shutdown_rx: &shutdown_receiver,
            shutdown_wake_fd: Some(shutdown_wake_fd),
            project_clock: &project_clock,
            step_progress: &step_progress,
            process: (|_| {}) as fn(bool),
        };
        scheduling_loop(&mut host, &project_clock);
    });

    let channel = a_test_channel("runner/kept-message", 2);
    install_a_test_channel_publisher(output_writer, "out1", &channel);
    let reader = channel.create_subscriber(4).expect("the port's reader");
    let started = Instant::now();
    let mut received = None;
    while received.is_none() && started.elapsed() < deadline {
        received = reader
            .receive()
            .expect("the reader receives")
            .map(|sample| stamped_payload_of(&sample).to_vec());
        std::thread::sleep(Duration::from_millis(5));
    }
    shutdown_channel.signal_shutdown();
    loop_thread
        .join()
        .expect("the scheduling loop must not panic");
    received
}

/// A reactive loop sends its node's kept last message to a reader that connects while the node
/// writes nothing and nothing arrives for it.
///
/// Fail-without-fix: drop the send from the reactive loop's pass, and the reader never reads.
#[test]
fn a_reactive_loop_sends_a_kept_message_to_a_reader_that_connects_while_it_idles() {
    let (node, output_writer) = a_node_that_wrote_a_kept_message_before_any_link();
    let received = what_a_reader_connected_while_the_loop_idles_reads(
        node,
        &output_writer,
        crate::core::context::ProjectClockSpec::real(),
        Duration::from_secs(5),
        |host, _| run_reactive_scheduling_loop("Preactive-kept-message", host),
    );
    assert_eq!(received.as_deref(), Some(&b"the value"[..]));
}

/// A continuous loop waiting out a long interval sends a kept message while it waits.
///
/// Fail-without-fix: drop the send from the wait for a deadline, and the reader reads nothing
/// before the minute-long interval ends.
#[test]
fn a_continuous_loop_waiting_for_its_deadline_sends_a_kept_message() {
    let (node, output_writer) = a_node_that_wrote_a_kept_message_before_any_link();
    let received = what_a_reader_connected_while_the_loop_idles_reads(
        node,
        &output_writer,
        crate::core::context::ProjectClockSpec::real(),
        Duration::from_secs(5),
        |host, _| run_continuous_scheduling_loop_on_real_time(host, 60_000),
    );
    assert_eq!(received.as_deref(), Some(&b"the value"[..]));
}

/// A continuous loop behind the step barrier sends a kept message while no step opens.
///
/// Fail-without-fix: drop the send from the stepped loop's pass, and the reader reads nothing,
/// since no step ever opens.
#[test]
fn a_continuous_loop_behind_the_step_barrier_sends_a_kept_message() {
    let (node, output_writer) = a_node_that_wrote_a_kept_message_before_any_link();
    let received = what_a_reader_connected_while_the_loop_idles_reads(
        node,
        &output_writer,
        crate::core::context::ProjectClockSpec::Scaled {
            scale: 4.0,
            step_ns: 1_000_000,
        },
        Duration::from_secs(5),
        |host, stepped_clock| {
            assert!(stepped_clock.runs_behind_the_step_barrier());
            run_continuous_scheduling_loop_on_its_project_clock(host, stepped_clock, 10);
        },
    );
    assert_eq!(received.as_deref(), Some(&b"the value"[..]));
}

mod trigger_reads;
