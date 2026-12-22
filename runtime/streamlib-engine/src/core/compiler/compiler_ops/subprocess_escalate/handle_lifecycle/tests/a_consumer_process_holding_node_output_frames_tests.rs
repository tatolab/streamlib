// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A consumer in another process holding a node's output frames: stalled, it
//! delays no frame its producer hands off; killed, the slots it held come
//! back within the bound the engine gives any value a helper signals.
//!
//! The consumer is this test binary re-run as a child process, which checks
//! the frames out over the surface-share service and then holds them until it
//! is killed.

use std::collections::HashSet;
use std::io::{BufRead as _, Write as _};
use std::process::Child;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::super::release_everything_a_torn_down_helper_held;
use super::*;
use crate::core::context::helper_signaled_value_watch::CROSS_PROCESS_TIMELINE_WAIT_BOUND;
use crate::core::context::texture_pools_and_rings::node_output_surface_pool::NODE_OUTPUT_SURFACE_POOL_CAPACITY;
use crate::core::context::{GpuContext, GpuContextLimitedAccess};
use crate::core::rhi::pool_slot_key_of_surface_id;

/// The surface-share service a re-run child connects to as the consumer.
const CONSUMER_PROCESS_SERVICE_ENVIRONMENT_VARIABLE: &str =
    "STREAMLIB_TEST_CONSUMER_PROCESS_SURFACE_SHARE_SERVICE";

/// The frames a re-run child checks out and holds, comma-separated.
const CONSUMER_PROCESS_FRAMES_ENVIRONMENT_VARIABLE: &str =
    "STREAMLIB_TEST_CONSUMER_PROCESS_FRAMES_IT_HOLDS";

/// A 60 Hz beat.
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// Far past any hand-off that allocates nothing, and far short of the bound
/// a wait on the consumer would cost.
const A_HAND_OFF_THAT_WAITED_ON_NO_CONSUMER: Duration = Duration::from_millis(100);

/// How long the stalled consumer holds its frame.
const STALL: Duration = Duration::from_secs(3);

/// A run of hand-offs as long as the pool is deep that adds no slot: the pool
/// has grown to what its rotation needs.
const HAND_OFFS_IN_A_ROW_THAT_ADD_NO_SLOT_TO_A_SETTLED_POOL: usize =
    NODE_OUTPUT_SURFACE_POOL_CAPACITY;

/// Each slot the pool can add, followed by a run that adds none: a pool still
/// growing past this never settles.
const HAND_OFFS_A_POOL_MAY_TAKE_TO_SETTLE: usize =
    NODE_OUTPUT_SURFACE_POOL_CAPACITY * (HAND_OFFS_IN_A_ROW_THAT_ADD_NO_SLOT_TO_A_SETTLED_POOL + 1);

/// A node output pool's producer, handing off frames over the real escalate
/// op, and the surface-share service a consumer process checks them out from.
struct NodeOutputPoolProducer {
    service: LiveSurfaceShareServiceForATest,
    sandbox: GpuContextLimitedAccess,
    registry: std::sync::Arc<EscalateHandleRegistry>,
    pool_key: String,
}

impl NodeOutputPoolProducer {
    /// `None` when this machine has no GPU to run on.
    fn start() -> Option<Self> {
        let Ok(gpu) = GpuContext::init_for_platform_sync() else {
            println!("no GPU device — skipping");
            return None;
        };
        let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
        Some(Self {
            service,
            sandbox: GpuContextLimitedAccess::new(gpu),
            registry: EscalateHandleRegistry::new(),
            pool_key: format!("consumer-process-test-{}", Uuid::new_v4().simple()),
        })
    }

    fn next_frame(&self, rotation_depth: u32) -> std::result::Result<String, String> {
        next_node_output_frame_over_the_escalate_op(
            &self.sandbox,
            &self.registry,
            &self.pool_key,
            rotation_depth,
        )
    }

    /// Hand off a frame each 60 Hz tick until the pool settles, adding each
    /// slot handed out to `slots_handed_out`; returns how many hand-offs that
    /// took. None of them may hand out `held_slot`, which a consumer holds.
    fn hand_off_until_the_pool_stops_growing(
        &self,
        rotation_depth: u32,
        held_slot: &str,
        slots_handed_out: &mut HashSet<String>,
    ) -> usize {
        let mut hand_offs_in_a_row_that_added_no_slot = 0;
        for hand_offs_taken in 1..=HAND_OFFS_A_POOL_MAY_TAKE_TO_SETTLE {
            let frame = self
                .next_frame(rotation_depth)
                .expect("a frame is handed off while the pool grows");
            assert_ne!(
                pool_slot_key_of_surface_id(&frame),
                held_slot,
                "settling hand-off {hand_offs_taken} handed out the slot the consumer holds"
            );
            if slots_handed_out.insert(pool_slot_key_of_surface_id(&frame).to_string()) {
                hand_offs_in_a_row_that_added_no_slot = 0;
            } else {
                hand_offs_in_a_row_that_added_no_slot += 1;
            }
            if hand_offs_in_a_row_that_added_no_slot
                == HAND_OFFS_IN_A_ROW_THAT_ADD_NO_SLOT_TO_A_SETTLED_POOL
            {
                return hand_offs_taken;
            }
            std::thread::sleep(FRAME_INTERVAL);
        }
        panic!(
            "the pool still grew after {HAND_OFFS_A_POOL_MAY_TAKE_TO_SETTLE} hand-offs; \
             it handed out {} slots",
            slots_handed_out.len()
        );
    }

    /// How many check-outs of `frame` the service holds.
    fn check_outs_of(&self, frame: &str) -> u32 {
        self.service
            .check_out_leases()
            .outstanding_check_out_count(frame)
            .expect("the lease table reads")
    }

    fn tear_down(self) {
        release_everything_a_torn_down_helper_held(&self.sandbox, &self.registry);
        self.service.stop();
    }
}

/// This test binary re-run as a consumer process holding frames.
struct ConsumerProcess {
    child: Child,
    #[cfg(target_os = "macos")]
    _admission: crate::apple::surface_share::SurfaceShareHelperProcessAdmission,
}

impl ConsumerProcess {
    /// Re-run the test `test_name` of this module as a consumer that checks
    /// `frames` out from `producer`'s service, returning once it holds them
    /// all.
    fn holding(producer: &NodeOutputPoolProducer, test_name: &str, frames: &[String]) -> Self {
        let test_path = crate::core::test_support::path_of_the_test(module_path!(), test_name);
        let frames_it_holds = frames.join(",");
        let mut child =
            crate::core::test_support::start_this_test_in_a_child_process_with_environment(
                &test_path,
                &[
                    (
                        CONSUMER_PROCESS_SERVICE_ENVIRONMENT_VARIABLE,
                        producer.service.address_a_consumer_process_connects_to(),
                    ),
                    (
                        CONSUMER_PROCESS_FRAMES_ENVIRONMENT_VARIABLE,
                        std::ffi::OsStr::new(&frames_it_holds),
                    ),
                ],
            );
        #[cfg(target_os = "macos")]
        let admission = producer.service.admit_consumer_process(child.id());
        let stdout = child.stdout.take().expect("the consumer's stdout");
        let (reported, report) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                // `--exact` on a name that matches nothing runs no test. The
                // report follows the test's name on the line libtest starts.
                if line.starts_with("running 0 tests") {
                    let _ = reported.send(line);
                } else if let Some(at) = line.find("CONSUMER HOLDS") {
                    let _ = reported.send(line[at..].to_string());
                }
            }
        });
        let report = report.recv_timeout(Duration::from_secs(30));
        let consumer = Self {
            #[cfg(target_os = "macos")]
            _admission: admission,
            child,
        };
        let report = report.expect("the consumer reported the frames it holds");
        assert_eq!(
            report,
            format!("CONSUMER HOLDS {}", frames.len()),
            "the consumer did not run as `{test_path}`"
        );
        consumer
    }

    fn kill(&mut self) {
        self.child.kill().expect("kill the consumer");
        self.child.wait().expect("reap the consumer");
    }
}

impl Drop for ConsumerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(target_os = "linux")]
fn connect_to_the_surface_share_service(
    socket_path: &std::ffi::OsStr,
) -> std::os::unix::net::UnixStream {
    streamlib_surface_client::connect_to_surface_share_socket(std::path::Path::new(socket_path))
        .expect("the consumer connects to the surface-share socket")
}

#[cfg(target_os = "macos")]
fn connect_to_the_surface_share_service(
    service_name: &std::ffi::OsStr,
) -> streamlib_surface_client::SurfaceShareMachServiceConnection {
    streamlib_surface_client::SurfaceShareMachServiceConnection::connect(
        service_name.to_str().expect("a UTF-8 service name"),
        Duration::from_secs(10),
    )
    .expect("the consumer connects to the surface-share Mach service")
}

/// The service's answer to `request`, with the handles it carried let go of.
#[cfg(target_os = "linux")]
fn answer_to(
    connection: &std::os::unix::net::UnixStream,
    request: &serde_json::Value,
) -> serde_json::Value {
    let (response, reply_fds) = streamlib_surface_client::send_request_with_fds(
        connection,
        request,
        &[],
        streamlib_surface_client::MAX_DMA_BUF_PLANES,
    )
    .expect("the request round-trips");
    for fd in reply_fds {
        // SAFETY: the reply handed this process each fd to own.
        unsafe { libc::close(fd) };
    }
    response
}

/// The service's answer to `request`, with the handles it carried let go of.
#[cfg(target_os = "macos")]
fn answer_to(
    connection: &streamlib_surface_client::SurfaceShareMachServiceConnection,
    request: &serde_json::Value,
) -> serde_json::Value {
    connection
        .send_request_with_ports(request, Vec::new())
        .expect("the request round-trips")
        .0
}

/// When this process is a re-run consumer, check out the frames it was
/// named, report that it holds them, and hold them until it is killed.
fn hold_the_named_frames_until_killed_when_run_as_the_consumer() {
    let Some(service) = std::env::var_os(CONSUMER_PROCESS_SERVICE_ENVIRONMENT_VARIABLE) else {
        return;
    };
    let frames = std::env::var(CONSUMER_PROCESS_FRAMES_ENVIRONMENT_VARIABLE)
        .expect("the consumer is named the frames it holds");
    let connection = connect_to_the_surface_share_service(&service);
    let frames: Vec<&str> = frames.split(',').collect();
    for frame in &frames {
        let response = answer_to(
            &connection,
            &serde_json::json!({"op": "check_out", "surface_id": frame}),
        );
        assert!(
            response.get("error").is_none(),
            "the consumer could not check {frame} out: {response}"
        );
    }
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "CONSUMER HOLDS {}", frames.len()).expect("report the frames held");
    stdout.flush().expect("flush the report");
    loop {
        std::thread::park();
    }
}

/// A consumer process holding a frame stalls for 3 s while its producer, its
/// pool grown to what the rotation needs, hands off a frame each 60 Hz tick:
/// no hand-off waits on the consumer, grows the pool, is refused, or rewrites
/// the slot the consumer holds.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_consumer_process_stalled_for_three_seconds_delays_no_frame_its_producer_hands_off() {
    hold_the_named_frames_until_killed_when_run_as_the_consumer();
    let Some(producer) = NodeOutputPoolProducer::start() else {
        return;
    };
    let held_frame = producer.next_frame(2).expect("the first frame");
    let consumer = ConsumerProcess::holding(
        &producer,
        "a_consumer_process_stalled_for_three_seconds_delays_no_frame_its_producer_hands_off",
        std::slice::from_ref(&held_frame),
    );
    assert_eq!(producer.check_outs_of(&held_frame), 1);
    let mut slots_handed_out_before_the_stall =
        HashSet::from([pool_slot_key_of_surface_id(&held_frame).to_string()]);
    let hand_offs_the_pool_took_to_settle = producer.hand_off_until_the_pool_stops_growing(
        2,
        pool_slot_key_of_surface_id(&held_frame),
        &mut slots_handed_out_before_the_stall,
    );

    let stall_began = Instant::now();
    let mut frames_handed_off = 0_u32;
    let mut longest_hand_off = Duration::ZERO;
    while stall_began.elapsed() < STALL {
        let hand_off_began = Instant::now();
        let frame = producer
            .next_frame(2)
            .expect("a frame is handed off while the consumer stalls");
        let hand_off_took = hand_off_began.elapsed();
        longest_hand_off = longest_hand_off.max(hand_off_took);
        frames_handed_off += 1;
        assert_ne!(
            pool_slot_key_of_surface_id(&frame),
            pool_slot_key_of_surface_id(&held_frame),
            "the producer was handed the slot the stalled consumer holds"
        );
        assert!(
            slots_handed_out_before_the_stall.contains(pool_slot_key_of_surface_id(&frame)),
            "hand-off {frames_handed_off} inside the stall window grew the pool with the fresh \
             slot of {frame}, after {hand_off_took:?}"
        );
        let next_frame_due = stall_began + FRAME_INTERVAL * frames_handed_off;
        std::thread::sleep(next_frame_due.saturating_duration_since(Instant::now()));
    }
    println!(
        "pool_settled_after_hand_offs={hand_offs_the_pool_took_to_settle} slots={} \
         frames_handed_off={frames_handed_off} stall_ms={} longest_hand_off_us={}",
        slots_handed_out_before_the_stall.len(),
        stall_began.elapsed().as_millis(),
        longest_hand_off.as_micros()
    );

    assert!(
        frames_handed_off >= 150,
        "only {frames_handed_off} frames in {STALL:?}"
    );
    assert!(
        longest_hand_off < A_HAND_OFF_THAT_WAITED_ON_NO_CONSUMER,
        "a hand-off took {longest_hand_off:?} while the consumer stalled"
    );
    assert_eq!(
        producer.check_outs_of(&held_frame),
        1,
        "the stalled consumer still holds its frame"
    );
    drop(consumer);
    producer.tear_down();
}

/// A consumer process holding three frames is killed: every slot it held is
/// released within the bound and returns to its producer's rotation.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_killed_consumer_process_releases_every_slot_it_held_within_the_bound() {
    const ROTATION_DEPTH: u32 = 4;
    hold_the_named_frames_until_killed_when_run_as_the_consumer();
    let Some(producer) = NodeOutputPoolProducer::start() else {
        return;
    };
    let held_frames: Vec<String> = (0..3)
        .map(|_| producer.next_frame(ROTATION_DEPTH).expect("a frame"))
        .collect();
    let mut consumer = ConsumerProcess::holding(
        &producer,
        "a_killed_consumer_process_releases_every_slot_it_held_within_the_bound",
        &held_frames,
    );
    for frame in &held_frames {
        assert_eq!(producer.check_outs_of(frame), 1, "{frame} is held");
    }

    let killed_at = Instant::now();
    consumer.kill();
    let deadline = killed_at + CROSS_PROCESS_TIMELINE_WAIT_BOUND;
    while held_frames
        .iter()
        .any(|frame| producer.check_outs_of(frame) > 0)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(1));
    }
    let released_after = killed_at.elapsed();
    println!(
        "slots_released_after_kill_ms={:.3}",
        released_after.as_secs_f64() * 1000.0
    );

    for frame in &held_frames {
        assert_eq!(
            producer.check_outs_of(frame),
            0,
            "{frame} was still held {released_after:?} after its consumer was killed"
        );
    }
    let mut slots_back_in_rotation = std::collections::HashSet::new();
    for _ in 0..(ROTATION_DEPTH * 4) {
        let frame = producer.next_frame(ROTATION_DEPTH).expect("a frame");
        slots_back_in_rotation.insert(pool_slot_key_of_surface_id(&frame).to_string());
    }
    for frame in &held_frames {
        assert!(
            slots_back_in_rotation.contains(pool_slot_key_of_surface_id(frame)),
            "the slot of {frame} never came back to its producer"
        );
    }
    producer.tear_down();
}
