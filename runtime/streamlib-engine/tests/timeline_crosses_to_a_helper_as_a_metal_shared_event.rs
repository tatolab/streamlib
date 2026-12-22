// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's per-surface timeline pair across real processes on macOS.
//!
//! A spawned helper imports `produce_done` / `consume_done` as Metal shared
//! events over the surface-share Mach channel and the two sides order frames
//! on them; a pair whose export fails orders the same frames host-side; and
//! a helper that stalls on the engine's timeline and is killed never costs
//! the engine its device. Needs MoltenVK on a real GPU.

#![cfg(target_os = "macos")]

use std::io::{BufRead as _, Write as _};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use streamlib_engine::HostGpuDeviceExt;
use streamlib_engine::apple_surface_share::{
    CROSS_PROCESS_TIMELINE_WAIT_BOUND, ConsumerReleaseOutcome, CrossProcessTimelinePair,
    IOSurfaceShareState, MachSurfaceShareService,
};
use streamlib_engine::core::context::GpuContext;
use streamlib_engine::core::rhi::{
    PixelBuffer, PixelFormat, RhiExternalHandle, RhiPixelBufferExport,
};
use streamlib_engine::host_rhi::{
    HostVulkanBuffer, HostVulkanDevice, HostVulkanTimelineSemaphore, RhiCommandRecorder,
};
use streamlib_surface_client::{
    OwnedMachSendRight, SURFACE_SHARE_HAS_CONSUME_DONE_PORT, SURFACE_SHARE_HAS_PRODUCE_DONE_PORT,
    SURFACE_SHARE_MACH_SERVICE_ENVIRONMENT_VARIABLE, SurfaceShareMachServiceConnection,
};

const HELPER_BINARY: &str = env!("CARGO_BIN_EXE_metal_shared_event_timeline_helper");

/// Generous: a helper's MoltenVK device is ~0.5 s cold, and its first
/// IOSurface call reads its executable's directory as the main bundle.
const HELPER_EVENT_BUDGET: Duration = Duration::from_secs(30);

const PING_PONG_ROUNDS: u64 = 500;
const HOST_SIDE_ROUNDS: u64 = 120;

/// Frame extent: large enough that the GPU copy into it outlasts a hand-off
/// that does not wait for it.
const FRAME_WIDTH: u32 = 2048;
const FRAME_HEIGHT: u32 = 1024;
const FRAME_BYTES: u64 = FRAME_WIDTH as u64 * FRAME_HEIGHT as u64 * 4;

/// An engine: a GPU context, a running surface-share service over a state whose
/// watch holds a helper's values, and one pooled frame registered with a
/// timeline pair. Fields drop in order, so the GPU context — and the device
/// every timeline was made on — goes last.
struct EngineWithOneFrameAndItsTimelinePair {
    service: MachSurfaceShareService,
    state: IOSurfaceShareState,
    pair: Arc<CrossProcessTimelinePair>,
    frame: PixelBuffer,
    frame_staging: HostVulkanBuffer,
    _registering_connection: SurfaceShareMachServiceConnection,
    device: Arc<HostVulkanDevice>,
    _gpu: GpuContext,
}

impl EngineWithOneFrameAndItsTimelinePair {
    /// `None` when this machine has no GPU to run on.
    fn start(label: &str, surface_id: &str, timelines_export: bool) -> Option<Self> {
        let gpu = match GpuContext::init_for_platform() {
            Ok(gpu) => gpu,
            Err(unavailable) => {
                tracing::warn!("skipping — no GPU: {unavailable}");
                return None;
            }
        };
        let device = Arc::clone(gpu.device().vulkan_device());
        let timeline = || {
            Arc::new(if timelines_export {
                HostVulkanTimelineSemaphore::new_exportable(device.device(), 0)
                    .expect("an exportable timeline")
            } else {
                HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a local timeline")
            })
        };
        let pair = Arc::new(CrossProcessTimelinePair::new(timeline(), timeline()));
        let (_, frame) = gpu
            .acquire_pixel_buffer(FRAME_WIDTH, FRAME_HEIGHT, PixelFormat::Bgra32)
            .expect("a pooled, IOSurface-backed frame");
        let frame_staging = HostVulkanBuffer::new_storage_buffer_host_visible(&device, FRAME_BYTES)
            .expect("a staging buffer");

        let state = IOSurfaceShareState::new().expect("the share state's watch starts");
        let mut service = MachSurfaceShareService::new(
            state.clone(),
            format!(
                "com.tatolab.streamlib.timeline-test.{label}.{}",
                std::process::id()
            ),
        );
        service.start().expect("the service starts");
        state
            .cross_process_timeline_pairs()
            .insert(surface_id, Arc::clone(&pair));

        let RhiExternalHandle::IOSurfaceMachPort { port } =
            frame.export_handle().expect("the frame's IOSurface port");
        // SAFETY: the export handed this process one reference to the right.
        let mut ports = vec![unsafe { OwnedMachSendRight::from_raw_name(port) }];
        let carries_timeline_pair = pair.append_exported_send_rights_to(&mut ports);
        let registering_connection = SurfaceShareMachServiceConnection::connect(
            service.service_name(),
            Duration::from_secs(10),
        )
        .expect("this process connects to its own service");
        let (registered, _) = registering_connection
            .send_request_with_ports(
                &serde_json::json!({
                    "op": "register",
                    "surface_id": surface_id,
                    "runtime_id": "R-engine",
                    "width": FRAME_WIDTH,
                    "height": FRAME_HEIGHT,
                    "format": "bgra32",
                    SURFACE_SHARE_HAS_PRODUCE_DONE_PORT: carries_timeline_pair,
                    SURFACE_SHARE_HAS_CONSUME_DONE_PORT: carries_timeline_pair,
                }),
                ports,
            )
            .expect("register round-trip");
        assert_eq!(registered, serde_json::json!({"success": true}));

        Some(Self {
            service,
            state,
            pair,
            frame,
            frame_staging,
            _registering_connection: registering_connection,
            device,
            _gpu: gpu,
        })
    }

    /// Hold the helper's release of the frame at `value` on the watch,
    /// answering a receiver of how it was settled. Returns at once.
    fn release_of(
        &self,
        value: u64,
    ) -> mpsc::Receiver<streamlib_engine::core::Result<ConsumerReleaseOutcome>> {
        let (released, release) = mpsc::channel();
        self.pair
            .release_once_the_consumer_does_or_force_past_the_bound(
                self.state
                    .cross_process_timeline_pairs()
                    .helper_signaled_value_watch(),
                value,
                move |outcome| {
                    let _ = released.send(outcome);
                },
            );
        release
    }

    /// The test's own wait for how the release of the frame at `value` was
    /// settled.
    fn wait_for_the_release_of(&self, value: u64) -> ConsumerReleaseOutcome {
        self.release_of(value)
            .recv()
            .expect("the watch settles every release it holds")
            .expect("a settled release")
    }

    /// The test's own wait until the frame at `value` may go to the helper.
    fn wait_until_the_frame_may_be_handed_off(&self, value: u64) {
        let (handed_off, hand_off) = mpsc::channel();
        self.pair.hand_off_once_production_completes(
            self.state
                .cross_process_timeline_pairs()
                .helper_signaled_value_watch(),
            value,
            move |outcome| {
                let _ = handed_off.send(outcome);
            },
        );
        hand_off
            .recv()
            .expect("the watch settles every hand-off it holds")
            .expect("production completes before the hand-off");
    }

    /// Signal `produce_done` at `value` from the engine's GPU queue.
    fn signal_produce_done_on_the_gpu(&self, recorder: &mut RhiCommandRecorder, value: u64) {
        recorder.begin().expect("begin");
        recorder
            .submit_signaling_timeline(self.pair.produce_done(), value)
            .expect("the engine's GPU signals produce_done");
    }

    /// Fill the frame with `value`'s low byte on the GPU — a copy from a
    /// staging buffer — and signal `produce_done` at `value` when it lands.
    fn write_the_frame_on_the_gpu(&self, recorder: &mut RhiCommandRecorder, value: u64) {
        recorder.begin().expect("begin");
        // SAFETY: `begin` waited out the previous copy that read the staging.
        unsafe {
            std::ptr::write_bytes(
                self.frame_staging.mapped_ptr(),
                (value % 256) as u8,
                FRAME_BYTES as usize,
            );
        }
        recorder
            .record_copy_buffer_to_buffer(&self.frame_staging, &self.frame, FRAME_BYTES)
            .expect("record the frame's copy");
        recorder
            .submit_signaling_timeline(self.pair.produce_done(), value)
            .expect("the engine's GPU signals produce_done");
    }
}

struct SpawnedHelperProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout_lines: mpsc::Receiver<Option<String>>,
}

impl SpawnedHelperProcess {
    fn spawn(engine: &EngineWithOneFrameAndItsTimelinePair, arguments: &[&str]) -> Self {
        let mut command = Command::new(HELPER_BINARY);
        streamlib_consumer_rhi::name_the_runtime_vulkan_device_to_a_spawned_process(
            &mut command,
            engine.device.physical_device_uuid(),
        );
        let mut child = command
            .args(arguments)
            .env(
                SURFACE_SHARE_MACH_SERVICE_ENVIRONMENT_VARIABLE,
                engine.service.service_name(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn the helper");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("the helper's stdout");
        let (line_sender, stdout_lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                let _ = line_sender.send(Some(line));
            }
            let _ = line_sender.send(None);
        });
        Self {
            child,
            stdin,
            stdout_lines,
        }
    }

    fn next_line(&self) -> String {
        self.stdout_lines
            .recv_timeout(HELPER_EVENT_BUDGET)
            .expect("the helper reported within the budget")
            .expect("the helper reported before exiting")
    }

    fn hand_off(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("the helper's stdin");
        writeln!(stdin, "{line}").expect("the helper takes the hand-off");
        stdin.flush().expect("flush the hand-off");
    }

    fn wait_for_exit(mut self) -> std::process::ExitStatus {
        let end_of_output = self
            .stdout_lines
            .recv_timeout(HELPER_EVENT_BUDGET)
            .expect("the helper closed its output within the budget");
        assert_eq!(
            end_of_output, None,
            "the helper reported more than expected"
        );
        self.child.wait().expect("reap the helper")
    }
}

/// Five hundred rounds, device-side on the helper's queue: the helper's GPU
/// waits for each `produce_done` value and signals the matching
/// `consume_done`; the engine's GPU signals `produce_done` and the engine
/// waits for the release host-side, bounded. Every round releases on time
/// and at exactly its own value, and both processes read the same counters.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn engine_and_helper_order_hundreds_of_frames_on_the_shared_events() {
    let Some(engine) = EngineWithOneFrameAndItsTimelinePair::start("ping-pong", "slot-pp", true)
    else {
        return;
    };
    let rounds = PING_PONG_ROUNDS.to_string();
    let helper = SpawnedHelperProcess::spawn(&engine, &["ping-pong", "slot-pp", &rounds]);
    let _admission = engine
        .service
        .rendezvous()
        .admit_helper_process(helper.child.id());
    assert_eq!(helper.next_line(), "IMPORTED produce_done=0 consume_done=0");

    let mut recorder = RhiCommandRecorder::new(&engine.device, "ping-pong").expect("a recorder");
    let mut mismatched_rounds = Vec::new();
    for round in 1..=PING_PONG_ROUNDS {
        engine.signal_produce_done_on_the_gpu(&mut recorder, round);
        let outcome = engine.wait_for_the_release_of(round);
        let released_at = engine.pair.consume_done().current_value().expect("counter");
        if outcome != ConsumerReleaseOutcome::Released || released_at != round {
            mismatched_rounds.push((round, outcome, released_at));
        }
    }

    assert_eq!(mismatched_rounds, Vec::new());
    assert_eq!(
        helper.next_line(),
        format!("DONE produce_done={PING_PONG_ROUNDS} consume_done={PING_PONG_ROUNDS}")
    );
    assert!(helper.wait_for_exit().success());
    assert!(!engine.pair.orders_host_side());
}

/// Timelines that will not export register without ports, and the same
/// frames order host-side: the engine's GPU writes each frame, the engine
/// completes that write before the hand-off, and the helper's release
/// arrives as a message. Without the completion the helper reads a frame the
/// copy has not reached.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn frames_order_host_side_when_the_timeline_export_fails() {
    let Some(engine) = EngineWithOneFrameAndItsTimelinePair::start("host-side", "slot-hs", false)
    else {
        return;
    };
    assert!(engine.pair.orders_host_side());
    let rounds = HOST_SIDE_ROUNDS.to_string();
    let mut helper = SpawnedHelperProcess::spawn(&engine, &["host-side", "slot-hs", &rounds]);
    let _admission = engine
        .service
        .rendezvous()
        .admit_helper_process(helper.child.id());
    assert_eq!(helper.next_line(), "READY");

    let mut recorder = RhiCommandRecorder::new(&engine.device, "host-side").expect("a recorder");
    for round in 1..=HOST_SIDE_ROUNDS {
        engine.write_the_frame_on_the_gpu(&mut recorder, round);
        engine.wait_until_the_frame_may_be_handed_off(round);
        helper.hand_off(&format!("FRAME {round}"));
        assert_eq!(
            engine.wait_for_the_release_of(round),
            ConsumerReleaseOutcome::Released,
            "round {round}"
        );
    }

    assert_eq!(helper.next_line(), "DONE mismatches=0");
    assert!(helper.wait_for_exit().success());
}

/// A helper whose GPU waits on a `produce_done` value that never comes holds
/// the frame for 3 s and is then killed. The engine holds the helper's
/// release on its watch and goes on producing a frame each 60 Hz tick
/// through the stall, none of them late; the release is forced past within
/// the bound, the killed helper's slot comes back within it too, the engine
/// never waits on the helper device-side, and it is still producing on a live device after the ~5 s at which a device-side
/// wait would have lost it.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_stalled_then_killed_helper_delays_no_frame_and_leaves_the_engine_on_a_live_device() {
    const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);
    const STALL: Duration = Duration::from_secs(3);
    let Some(engine) = EngineWithOneFrameAndItsTimelinePair::start("stall", "slot-stall", true)
    else {
        return;
    };
    let mut helper = SpawnedHelperProcess::spawn(&engine, &["stall", "slot-stall"]);
    let _admission = engine
        .service
        .rendezvous()
        .admit_helper_process(helper.child.id());
    assert_eq!(helper.next_line(), "HOLDING");
    let stall_began = Instant::now();

    let mut recorder = RhiCommandRecorder::new(&engine.device, "stall").expect("a recorder");
    engine.signal_produce_done_on_the_gpu(&mut recorder, 1);
    let release = engine.release_of(1);
    let mut round = 1;
    let mut longest_frame = Duration::ZERO;
    while stall_began.elapsed() < STALL {
        let frame_began = Instant::now();
        round += 1;
        engine.signal_produce_done_on_the_gpu(&mut recorder, round);
        recorder
            .wait_for_completion()
            .expect("the engine's device is alive");
        longest_frame = longest_frame.max(frame_began.elapsed());
        let next_frame_due = stall_began + FRAME_INTERVAL * round as u32;
        std::thread::sleep(next_frame_due.saturating_duration_since(Instant::now()));
    }
    println!(
        "frames_during_the_stall={} longest_frame_ms={:.3}",
        round - 1,
        longest_frame.as_secs_f64() * 1000.0
    );
    // A wait on the stalled consumer would hold one frame for the 2 s bound.
    assert!(
        longest_frame < Duration::from_millis(250),
        "a frame took {longest_frame:?} while a consumer stalled"
    );
    assert!(round > 150, "only {} frames in {STALL:?}", round - 1);
    assert_eq!(
        release
            .try_recv()
            .expect("the stalled release was settled during the stall")
            .expect("a settled release"),
        ConsumerReleaseOutcome::ForcedPastAStalledConsumer
    );

    let check_outs_the_helper_holds = || {
        engine
            .state
            .check_out_leases()
            .outstanding_check_out_count("slot-stall")
            .expect("the lease table reads")
    };
    assert_eq!(
        check_outs_the_helper_holds(),
        1,
        "the stalled helper still holds its frame"
    );

    let killed_at = Instant::now();
    helper.child.kill().expect("kill the helper");
    helper.child.wait().expect("reap the helper");
    while check_outs_the_helper_holds() > 0
        && killed_at.elapsed() < CROSS_PROCESS_TIMELINE_WAIT_BOUND
    {
        std::thread::sleep(Duration::from_millis(1));
    }
    println!(
        "slot_released_after_kill_ms={:.3}",
        killed_at.elapsed().as_secs_f64() * 1000.0
    );
    assert_eq!(
        check_outs_the_helper_holds(),
        0,
        "the killed helper's slot was still held {:?} after the kill",
        killed_at.elapsed()
    );

    while stall_began.elapsed() < Duration::from_secs(7) {
        round += 1;
        engine.signal_produce_done_on_the_gpu(&mut recorder, round);
        recorder
            .wait_for_completion()
            .expect("the engine's device is alive");
        std::thread::sleep(FRAME_INTERVAL);
    }
    engine
        .pair
        .produce_done()
        .wait(round, 1_000_000_000)
        .expect("the engine is still producing");
}
