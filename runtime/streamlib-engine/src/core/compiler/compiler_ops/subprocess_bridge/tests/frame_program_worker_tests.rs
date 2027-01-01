// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame program worker over a real shared-memory channel, with a
//! stand-in tick in place of the GPU one where a test needs no device, and
//! a real bridge's where it does.

use super::*;
use std::io::Read;
use std::sync::Mutex;
use std::time::Instant;

use super::super::subprocess_bridge_frame_program_worker::{
    FrameProgramWorkerStarted, start_the_frame_program_worker_at_the_first_retained_declaration,
    tear_the_frame_program_worker_down,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::a_gpu_sandbox;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::EscalateHandleRegistry;
use crate::iceoryx2::{
    FrameProgramChannelOfTheHelper, FrameProgramChannelServiceNames, FrameProgramDelta,
    FrameProgramTickAnswered, FrameProgramTickOutcome, Iceoryx2Node,
};

/// Longest a helper waits on the answer to one tick.
pub(crate) const LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER: Duration = Duration::from_secs(5);

/// Longest a worker may take to leave once woken to find its helper given
/// up on.
const LONGEST_THE_WORKER_TAKES_TO_LEAVE: Duration = Duration::from_secs(5);

/// One helper's frame program worker as its bridge starts it, over
/// `registry`, at the first retained declaration, with the helper's end of
/// the socket its bridge writes on in the test's hands.
pub(crate) struct FrameProgramWorkerUnderTest {
    registry: Arc<EscalateHandleRegistry>,
    parent_side: Arc<ParentSideOfOneSubprocessBridgeSharedByItsThreads>,
    helper_end: HelperProcessStream,
    worker: Arc<parking_lot::Mutex<FrameProgramWorkerStarted>>,
}

impl FrameProgramWorkerUnderTest {
    /// The worker `registry`'s first retained declaration starts, ticking
    /// through `tick_dispatch`, its channel created on a node of this test
    /// process.
    pub(crate) fn of_the_registry_ticking_through(
        registry: Arc<EscalateHandleRegistry>,
        tick_dispatch: FrameProgramTickDispatch,
    ) -> Self {
        Self::of_the_registry_ticking_through_for(
            registry,
            tick_dispatch,
            FrameProgramTicksOfOneNode::of_a_new_worker(
                "p-frame-program-worker-test".to_string(),
                None,
            ),
        )
    }

    /// [`Self::of_the_registry_ticking_through`], the node `ticks_of_the_node`
    /// names leaving its project's compile point at its teardown.
    pub(crate) fn of_the_registry_ticking_through_for(
        registry: Arc<EscalateHandleRegistry>,
        tick_dispatch: FrameProgramTickDispatch,
        ticks_of_the_node: FrameProgramTicksOfOneNode,
    ) -> Self {
        let (parent_end, helper_end) = HelperProcessStream::pair().expect("socketpair");
        let parent_side = Arc::new(
            ParentSideOfOneSubprocessBridgeSharedByItsThreads::over(
                parent_end,
                "p-frame-program-worker-test".to_string(),
            )
            .expect("the parent's side of the socket"),
        );
        let worker = Arc::default();
        start_the_frame_program_worker_at_the_first_retained_declaration(
            &registry,
            Iceoryx2Node::for_this_test_process(),
            &parent_side,
            tick_dispatch,
            ticks_of_the_node,
            &worker,
        );
        Self {
            registry,
            parent_side,
            helper_end,
            worker,
        }
    }

    /// Create the channel as the helper's first retained declaration does,
    /// and open the helper's side of it.
    fn declare_and_open_the_helpers_side(&self) -> FrameProgramChannelOfTheHelper {
        the_helpers_side_of(
            self.registry
                .frame_program_channel_of_the_helper()
                .service_names_created_at_the_first_retained_declaration()
                .expect("the channel is created")
                .expect("a helper with a worker is opened a channel"),
        )
    }

    /// Give the helper up, wake the worker and wait out the tick it runs, as
    /// its bridge's teardown does before it lets go of what ticks read.
    pub(crate) fn tear_the_bridge_down(&self) {
        self.parent_side.give_up_on_the_subprocess("is gone");
        tear_the_frame_program_worker_down(&self.parent_side, &self.worker);
    }

    /// The hook ending the worker's next wait on its channel as a test says.
    fn its_next_wait(&self) -> crate::iceoryx2::TheNextWaitForTests {
        self.worker
            .lock()
            .its_next_wait
            .clone()
            .expect("the worker's channel hook")
    }

    /// End the worker's wait on its channel without handing it a delta.
    fn wake_the_worker_with_no_delta(&self) {
        self.worker
            .lock()
            .wake
            .as_ref()
            .expect("the worker's wake")
            .wake();
    }

    /// Whether the worker was started.
    fn the_worker_was_started(&self) -> bool {
        self.worker.lock().thread.is_some()
    }

    /// Assert the worker leaves within [`LONGEST_THE_WORKER_TAKES_TO_LEAVE`].
    #[track_caller]
    pub(crate) fn assert_it_leaves(&self) {
        let worker = self
            .worker
            .lock()
            .thread
            .take()
            .expect("the worker was started");
        assert_a_thread_ends_within(worker, LONGEST_THE_WORKER_TAKES_TO_LEAVE);
    }

    /// Assert the worker wrote nothing on the helper's socket: every tick
    /// travels on the channel, never as a frame.
    #[track_caller]
    pub(crate) fn assert_the_helpers_socket_carried_nothing(&self) {
        self.helper_end
            .set_read_timeout(Some(Duration::from_millis(1)))
            .expect("a helper end that does not wait");
        let mut byte = [0u8; 1];
        match self
            .helper_end
            .try_clone()
            .expect("a second hold on the helper end")
            .read(&mut byte)
        {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            read => panic!("the helper's socket carried something: {read:?}"),
        }
    }
}

impl Drop for FrameProgramWorkerUnderTest {
    fn drop(&mut self) {
        self.tear_the_bridge_down();
        if self.the_worker_was_started() && !std::thread::panicking() {
            self.assert_it_leaves();
        }
    }
}

/// Assert `thread` ends within `bound`, and join it.
#[track_caller]
fn assert_a_thread_ends_within(thread: std::thread::JoinHandle<()>, bound: Duration) {
    let gave_up_at = Instant::now() + bound;
    while !thread.is_finished() {
        assert!(
            Instant::now() < gave_up_at,
            "the frame program worker did not leave within {bound:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    thread
        .join()
        .expect("the frame program worker left without panicking");
}

/// The names of this process's threads that are frame program workers.
#[cfg(target_os = "linux")]
fn frame_program_worker_threads_of_this_process() -> Vec<String> {
    std::fs::read_dir("/proc/self/task")
        .expect("this process's threads")
        .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| name.starts_with("br-frm"))
        .collect()
}

/// The helper's side of the channel named `service_names`, opened on a
/// node of this test process.
pub(crate) fn the_helpers_side_of(
    service_names: FrameProgramChannelServiceNames,
) -> FrameProgramChannelOfTheHelper {
    Iceoryx2Node::for_this_test_process()
        .open_frame_program_channel_of_the_helper(service_names)
        .expect("the helper opens the channel its engine named")
}

/// A stand-in tick reporting each delta it is handed and answering it
/// submitted, its batch numbered ten times its tick.
fn a_stand_in_worker() -> (
    FrameProgramWorkerUnderTest,
    mpsc::Receiver<FrameProgramDelta>,
) {
    a_stand_in_worker_that_first(|_delta| {})
}

/// [`a_stand_in_worker`], whose tick calls `first` with each delta before
/// it answers it.
fn a_stand_in_worker_that_first(
    first: impl Fn(&FrameProgramDelta) + Send + Sync + 'static,
) -> (
    FrameProgramWorkerUnderTest,
    mpsc::Receiver<FrameProgramDelta>,
) {
    let (deltas_ticked_tx, deltas_ticked) = mpsc::channel();
    let deltas_ticked_tx = Mutex::new(deltas_ticked_tx);
    let worker = FrameProgramWorkerUnderTest::of_the_registry_ticking_through(
        EscalateHandleRegistry::new(),
        Arc::new(move |delta, _answer_at_its_collection| {
            first(delta);
            let _ = deltas_ticked_tx.lock().unwrap().send(*delta);
            let mut answered = FrameProgramTickAnswered::of(
                delta.program_id,
                delta.epoch,
                delta.tick,
                FrameProgramTickOutcome::Submitted,
            );
            answered.batch_number = delta.tick * 10;
            answered
        }),
    );
    (worker, deltas_ticked)
}

/// Fail-without-fix: a worker that takes the channel and never answers a
/// delta leaves each tick's wait to run out.
#[test]
fn each_delta_is_ticked_and_answered_over_the_channel_in_the_order_sent() {
    let (worker, deltas_ticked) = a_stand_in_worker();
    let helper = worker.declare_and_open_the_helpers_side();

    for tick in 1..=3u64 {
        let answered = helper
            .send_a_delta_and_wait_for_its_answer(
                |delta| {
                    delta.program_id = 4;
                    delta.epoch = 2;
                    delta.tick = tick;
                },
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            )
            .expect("the worker answers the tick");
        assert_eq!(
            (answered.tick, answered.batch_number),
            (tick, tick * 10),
            "tick {tick} is answered with what its own tick made of it"
        );
        let ticked = deltas_ticked
            .recv_timeout(LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER)
            .expect("the worker ticked the delta");
        assert_eq!((ticked.program_id, ticked.tick), (4, tick));
    }
    worker.assert_the_helpers_socket_carried_nothing();
}

/// No frame program worker runs for a helper that has not declared a
/// retained program; its first declaration starts one.
///
/// Fail-without-fix: create the channel, and so start the worker, when the
/// bridge is wired.
#[test]
fn no_frame_program_worker_runs_before_the_helpers_first_retained_declaration() {
    let (worker, _deltas_ticked) = a_stand_in_worker();

    assert!(!worker.the_worker_was_started());
    #[cfg(target_os = "linux")]
    assert_eq!(
        frame_program_worker_threads_of_this_process(),
        Vec::<String>::new()
    );

    let helper = worker.declare_and_open_the_helpers_side();
    assert!(worker.the_worker_was_started());
    // The worker names its own thread as it starts, before it runs a tick,
    // so a tick it answers proves its name is set before it is counted.
    helper
        .send_a_delta_and_wait_for_its_answer(
            |delta| delta.tick = 1,
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect("the worker answers a tick");
    #[cfg(target_os = "linux")]
    assert_eq!(frame_program_worker_threads_of_this_process().len(), 1);
}

/// Fail-without-fix: teardown that never wakes the worker leaves it waiting
/// on a channel no delta will come over.
#[test]
fn a_worker_waiting_for_a_tick_leaves_once_its_bridge_is_torn_down() {
    let (worker, _deltas_ticked) = a_stand_in_worker();
    let helper = worker.declare_and_open_the_helpers_side();
    helper
        .send_a_delta_and_wait_for_its_answer(
            |delta| delta.tick = 1,
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect("the worker answers a tick before the teardown");

    worker.tear_the_bridge_down();

    worker.assert_it_leaves();
}

/// A tick handed over once its helper was given up on is never run.
///
/// Fail-without-fix: drop the give-up check before each tick and the tick
/// that wakes the worker runs.
#[test]
fn a_tick_handed_over_once_its_helper_was_given_up_on_is_never_run() {
    let (worker, deltas_ticked) = a_stand_in_worker();
    let helper = worker.declare_and_open_the_helpers_side();
    worker.parent_side.give_up_on_the_subprocess("is gone");

    let unanswered = helper
        .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = 3, Duration::from_millis(200));

    assert!(unanswered.is_err(), "a tick past the give-up is answered");
    assert!(
        deltas_ticked.try_recv().is_err(),
        "a tick past the give-up was run"
    );
    worker.assert_it_leaves();
}

/// A worker whose channel fails leaves failing the helper's node, saying
/// why, and the helper's next tick is refused at once rather than waiting
/// out its bound.
///
/// Fail-without-fix: leave without failing the node, and the node reads as
/// running while no tick of it is answered.
#[test]
fn a_worker_whose_channel_fails_fails_the_node_and_the_next_tick_is_refused_at_once() {
    let (worker, _deltas_ticked) = a_stand_in_worker();
    let helper = worker.declare_and_open_the_helpers_side();
    worker.its_next_wait().is_refused();
    // Woken with no delta queued, the worker's first wait is the refused
    // one, whether it is already waiting or not yet there.
    worker.wake_the_worker_with_no_delta();

    worker.assert_it_leaves();

    let failure = worker
        .registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(failure.contains("can answer no more ticks"), "{failure}");
    let refused_at = Instant::now();
    let refusal = helper
        .send_a_delta_and_wait_for_its_answer(
            |delta| delta.tick = 2,
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect_err("no worker takes the tick");
    assert!(
        refused_at.elapsed() < Duration::from_secs(1),
        "the tick waited {:?} on a worker that had left",
        refused_at.elapsed()
    );
    assert!(refusal.to_string().contains("no longer takes"), "{refusal}");
}

/// A wait a signal interrupts wakes the worker spuriously: it goes on
/// answering ticks, and the node is not failed.
///
/// Fail-without-fix: take an interrupted wait for a refused one, and the
/// worker leaves failing the node.
#[test]
fn a_worker_whose_wait_a_signal_interrupts_goes_on_answering_and_fails_nothing() {
    let (worker, _deltas_ticked) = a_stand_in_worker();
    let helper = worker.declare_and_open_the_helpers_side();
    worker.its_next_wait().is_interrupted();

    for tick in 1..=2u64 {
        let answered = helper
            .send_a_delta_and_wait_for_its_answer(
                |delta| delta.tick = tick,
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            )
            .expect("the worker answers past the interrupted wait");
        assert_eq!(answered.tick, tick);
    }
    assert_eq!(worker.registry.failure_the_node_reported_of_itself(), None);
}

/// A tick that panics fails the node, naming the panic, and the worker
/// leaves.
///
/// Fail-without-fix: let the panic unwind the worker, and the node reads as
/// running while no tick of it is answered.
#[test]
fn a_tick_that_panics_fails_the_node_naming_the_panic() {
    let (worker, _deltas_ticked) = a_stand_in_worker_that_first(|delta| {
        if delta.tick == 2 {
            panic!("the tick under test panics");
        }
    });
    let helper = worker.declare_and_open_the_helpers_side();
    helper
        .send_a_delta_and_wait_for_its_answer(
            |delta| delta.tick = 1,
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect("the tick before the panic is answered");

    let unanswered = helper
        .send_a_delta_and_wait_for_its_answer(|delta| delta.tick = 2, Duration::from_millis(500));

    assert!(unanswered.is_err(), "the tick that panicked is answered");
    worker.assert_it_leaves();
    let failure = worker
        .registry
        .failure_the_node_reported_of_itself()
        .expect("the node is failed");
    assert!(
        failure.contains("panicked: the tick under test panics"),
        "{failure}"
    );
}

/// A bridge's teardown waits out the tick its worker runs before it goes
/// on to let go of what ticks read, and never waits longer.
///
/// Fail-without-fix: tear down without taking the tick-running lock, and
/// the teardown returns while the tick still runs.
#[test]
fn a_teardown_waits_out_the_tick_its_worker_runs() {
    let (the_tick_started_tx, the_tick_started) = mpsc::channel();
    let the_tick_started_tx = Mutex::new(the_tick_started_tx);
    let (let_the_tick_end, the_tick_may_end) = mpsc::channel::<()>();
    let the_tick_may_end = Mutex::new(the_tick_may_end);
    let (worker, _deltas_ticked) = a_stand_in_worker_that_first(move |_delta| {
        let _ = the_tick_started_tx.lock().unwrap().send(());
        let _ = the_tick_may_end
            .lock()
            .unwrap()
            .recv_timeout(LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER);
    });
    let helper = worker.declare_and_open_the_helpers_side();

    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _ = helper.send_a_delta_and_wait_for_its_answer(
                |delta| delta.tick = 1,
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            );
        });
        the_tick_started
            .recv_timeout(LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER)
            .expect("the tick starts");
        let tearing_down = scope.spawn(|| worker.tear_the_bridge_down());
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !tearing_down.is_finished(),
            "the teardown went on while a tick still ran"
        );
        let_the_tick_end.send(()).expect("the tick waits to end");
        let ends_by = Instant::now() + LONGEST_THE_WORKER_TAKES_TO_LEAVE;
        while !tearing_down.is_finished() {
            assert!(
                Instant::now() < ends_by,
                "the teardown did not end once the tick did"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    worker.assert_it_leaves();
}

/// A bridge over the helper's end of a socketpair, handed a node to create
/// its helper's frame program channel on.
pub(crate) struct BridgeWithAFrameProgramChannel {
    pub(crate) bridge: SubprocessBridge,
    pub(crate) helper_end_writer: BufWriter<HelperProcessStream>,
    pub(crate) helper_end_reader: BufReader<HelperProcessStream>,
}

/// A retained program a helper declared over its bridge's socket: its id,
/// its epoch and the channel its reply named.
pub(crate) struct DeclaredOverTheSocket {
    pub(crate) program_id: u64,
    pub(crate) epoch: u32,
    pub(crate) channel: FrameProgramChannelServiceNames,
}

impl BridgeWithAFrameProgramChannel {
    pub(crate) fn over(sandbox: GpuContextLimitedAccess) -> Self {
        let (parent_end, helper_end) = HelperProcessStream::pair().expect("socketpair");
        helper_end
            .set_read_timeout(Some(LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER))
            .expect("a read timeout on the helper end");
        let bridge = SubprocessBridge::new(
            parent_end,
            None,
            sandbox,
            "p-frame-program-bridge-test".to_string(),
            WhatAHelperPlacedNodeReaches::default(),
            Some(Iceoryx2Node::for_this_test_process()),
        )
        .expect("bridge construction");
        Self {
            bridge,
            helper_end_writer: BufWriter::new(
                helper_end.try_clone().expect("clone the helper end"),
            ),
            helper_end_reader: BufReader::new(helper_end),
        }
    }

    pub(crate) fn send_from_the_helper(&mut self, frame: &serde_json::Value) {
        write_frame(&mut self.helper_end_writer, frame).expect("write from the helper end");
    }

    pub(crate) fn read_at_the_helper(&mut self) -> Result<serde_json::Value> {
        read_frame(&mut self.helper_end_reader)
    }

    /// Declare the retained program `name` of no resource and no pass over
    /// the bridge's socket, through its escalate worker.
    pub(crate) fn declare_an_empty_program(&mut self, name: &str) -> DeclaredOverTheSocket {
        self.send_from_the_helper(&serde_json::json!({
            "rpc": "escalate_request",
            "op": "declare_frame_program",
            "program": name,
            "resources": [],
            "passes": [],
            "request_id": "r-declare",
        }));
        let reply = self
            .read_at_the_helper()
            .expect("the declaration is answered");
        assert_eq!(reply["request_id"], "r-declare");
        let named = |field: &str| {
            reply["frame_program"][field]
                .as_str()
                .unwrap_or_else(|| panic!("the reply names the channel: {reply}"))
                .to_string()
        };
        DeclaredOverTheSocket {
            program_id: reply["frame_program"]["program_id"]
                .as_u64()
                .expect("the reply names the program"),
            epoch: reply["frame_program"]["epoch"]
                .as_u64()
                .expect("the reply names the epoch") as u32,
            channel: FrameProgramChannelServiceNames {
                delta: named("delta_service_name"),
                answer: named("answer_service_name"),
            },
        }
    }

    /// Tear the bridge down and join each of its threads.
    pub(crate) fn tear_down(self) {
        tear_the_bridge_down_and_join_its_threads(self.bridge);
    }
}

/// A delta naming an epoch after `declared`'s, which its program answers
/// stale without running anything.
pub(crate) fn a_stale_delta_of(
    declared: &DeclaredOverTheSocket,
    tick: u64,
) -> impl FnOnce(&mut FrameProgramDelta) {
    let (program_id, epoch) = (declared.program_id, declared.epoch + 1);
    move |delta| {
        delta.program_id = program_id;
        delta.epoch = epoch;
        delta.tick = tick;
    }
}

/// A bridge whose helper never declares a retained program runs no frame
/// program worker.
///
/// Fail-without-fix: start the worker as the bridge is wired.
#[test]
fn a_bridge_whose_helper_never_declares_a_program_runs_no_frame_program_worker() {
    let bridge = BridgeWithAFrameProgramChannel::over(a_gpu_sandbox());

    assert!(bridge.bridge.frame_program_worker.lock().thread.is_none());
    #[cfg(target_os = "linux")]
    assert_eq!(
        frame_program_worker_threads_of_this_process(),
        Vec::<String>::new()
    );

    bridge.tear_down();
}

/// The helper's first retained declaration over the bridge's socket names
/// the channel in its reply, a tick over it is answered, and the worker,
/// waiting on the channel with no timeout, leaves with the bridge's other
/// threads once the bridge is torn down.
///
/// Fail-without-fix: a teardown that never wakes the worker leaves it
/// waiting, and the bounded wait for the bridge's threads runs out.
#[test]
fn a_torn_down_bridges_waiting_frame_program_worker_leaves_with_its_other_threads() {
    let mut bridge = BridgeWithAFrameProgramChannel::over(a_gpu_sandbox());
    let declared = bridge.declare_an_empty_program("empty");
    let helper = the_helpers_side_of(declared.channel.clone());

    let stale = helper
        .send_a_delta_and_wait_for_its_answer(
            a_stale_delta_of(&declared, 1),
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect("the bridge's worker answers the tick");
    assert_eq!(
        stale.outcome(),
        Some(FrameProgramTickOutcome::StaleEpoch),
        "a delta naming an epoch the program never ran is answered stale"
    );
    assert_eq!(
        stale.current_epoch, declared.epoch,
        "naming the program's epoch"
    );
    assert!(bridge.bridge.frame_program_worker.lock().thread.is_some());
    #[cfg(target_os = "linux")]
    assert_eq!(frame_program_worker_threads_of_this_process().len(), 1);

    bridge.tear_down();
}

/// The bytes a frame of `frame` takes on the bridge's socket: its length
/// prefix and its JSON.
fn bytes_on_the_socket_of(frame: &serde_json::Value) -> u64 {
    4 + serialized_frame(frame).expect("the frame serializes").len() as u64
}

/// Wait until the bridge has read `bytes` from its helper's socket, as its
/// reader reads on a thread of its own.
#[track_caller]
fn wait_until_the_bridge_has_read(bridge: &BridgeWithAFrameProgramChannel, bytes: u64) {
    let gave_up_at = Instant::now() + LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER;
    while bridge.bridge.bytes_read_from_its_helper() < bytes {
        assert!(
            Instant::now() < gave_up_at,
            "the bridge read {} bytes from its helper, not {bytes}",
            bridge.bridge.bytes_read_from_its_helper()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The bridge counts every byte it reads from its helper's socket, and the
/// bytes of the requests among them, and each tick's answer carries both as
/// the worker answers it: ticks with nothing written on the socket between
/// them are answered with the same counts, and a log record written between
/// two ticks is counted whole in the second's bytes and not among its
/// requests'.
///
/// Fail-without-fix: an answer that carries no count reads zero, and a
/// bridge that counts nothing reads zero after the declaration.
#[test]
fn each_tick_is_answered_with_the_bytes_its_bridge_read_from_the_helpers_sockets() {
    let mut bridge = BridgeWithAFrameProgramChannel::over(a_gpu_sandbox());
    let declared = bridge.declare_an_empty_program("counted");
    let declaration = serde_json::json!({
        "rpc": "escalate_request",
        "op": "declare_frame_program",
        "program": "counted",
        "resources": [],
        "passes": [],
        "request_id": "r-declare",
    });
    let read_by_the_declaration = bytes_on_the_socket_of(&declaration);
    assert_eq!(
        bridge.bridge.bytes_read_from_its_helper(),
        read_by_the_declaration,
        "the declaration is every byte the helper wrote"
    );
    let helper = the_helpers_side_of(declared.channel.clone());
    let tick = |tick| {
        helper
            .send_a_delta_and_wait_for_its_answer(
                a_stale_delta_of(&declared, tick),
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            )
            .expect("the bridge's worker answers the tick")
    };

    let first = tick(1);
    let second = tick(2);
    assert_eq!(
        [
            first.bytes_read_from_the_helpers_sockets,
            second.bytes_read_from_the_helpers_sockets
        ],
        [read_by_the_declaration; 2],
        "a tick travels in shared memory, so it adds no byte to the socket's count"
    );

    assert_eq!(
        [
            first.bytes_of_requests_read_from_the_helpers_sockets,
            second.bytes_of_requests_read_from_the_helpers_sockets
        ],
        [read_by_the_declaration; 2],
        "the declaration is a request the helper waits on an answer to"
    );

    let log_record = log_frame();
    bridge.send_from_the_helper(&log_record);
    let read_with_the_log_record = read_by_the_declaration + bytes_on_the_socket_of(&log_record);
    wait_until_the_bridge_has_read(&bridge, read_with_the_log_record);
    let third = tick(3);
    assert_eq!(
        third.bytes_read_from_the_helpers_sockets, read_with_the_log_record,
        "a frame written between two ticks is counted in the second's answer"
    );
    assert_eq!(
        third.bytes_of_requests_read_from_the_helpers_sockets, read_by_the_declaration,
        "a log record is no request: the requests' count holds"
    );

    bridge.tear_down();
}
