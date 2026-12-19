// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! On a real clock that names a camera as the node whose frames drive its
//! beat, each frame the camera writes is a tick: a continuous node that
//! declares no interval runs once on each, as soon as it is published, and
//! reads the frame of its own tick, never the one before; a frame the camera's
//! device dropped is a tick skipped; and a reactive node fed by both pairs the
//! camera's frame with what the continuous node wrote on the same tick. A
//! camera that falls silent hands the beat to its timer until its frames come
//! back.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Once};
use std::thread::JoinHandle;
use std::time::Duration;

use parking_lot::Mutex;
use serial_test::serial;
use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::{NODE_REGISTRY, computed};
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner};
use streamlib_engine::core::execution::continuous_schedule::tick_of_the_run_in_progress;
use streamlib_engine::core::{
    ProjectBeat, ProjectBeatSource, ProjectClockSpec, Result, RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
};

/// Twenty ticks a second, the rate the beat expects: the camera delivers
/// faster and unevenly, and the beat follows the camera.
const BEAT: ProjectBeat = match ProjectBeat::new(20, 1) {
    Some(beat) => beat,
    None => panic!("twenty ticks a second is a beat"),
};

/// The waits between the camera's frames, in turn, in milliseconds.
const THE_CAMERAS_UNEVEN_INTERVALS_MS: [u64; 4] = [10, 23, 17, 31];

/// The camera's device drops the frame after this many, once.
const FRAMES_BEFORE_THE_DEVICE_DROPS_ONE: u64 = 40;

/// How long the project runs before the test reads what its nodes did.
const HOW_LONG_THE_PROJECT_RUNS: Duration = Duration::from_secs(3);

/// The first place in its device's sequence the camera writes.
const THE_CAMERAS_FIRST_SEQUENCE: u64 = 1_000;

/// One frame the camera wrote: its place in the device's sequence and the
/// tick it was written on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct OneFrameOfTheCamera {
    sequence: u64,
    tick: Option<i64>,
}

/// One run of the continuous node: its tick, its `dt`, the ticks it skipped
/// and the frame it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OneRunOfTheContinuousNode {
    tick: i64,
    dt_ns: i64,
    ticks_skipped: u64,
    frame_read: Option<OneFrameOfTheCamera>,
}

/// One run of the reactive node: its tick, and the tick of what it read of
/// each input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OneRunOfTheFollower {
    ran_on: Option<i64>,
    frame_read: Option<i64>,
    continuous_read: Option<i64>,
}

static FRAMES_THE_CAMERA_WROTE: Mutex<Vec<OneFrameOfTheCamera>> = Mutex::new(Vec::new());
static RUNS_OF_THE_CONTINUOUS_NODE: Mutex<Vec<OneRunOfTheContinuousNode>> = Mutex::new(Vec::new());
static RUNS_OF_THE_FOLLOWER: Mutex<Vec<OneRunOfTheFollower>> = Mutex::new(Vec::new());
static RUNS_OF_THE_FRAME_FOLLOWER: Mutex<Vec<OneRunOfTheFollower>> = Mutex::new(Vec::new());

/// The continuous node writes nothing while this is set.
static THE_CONTINUOUS_NODE_IS_SILENT: AtomicBool = AtomicBool::new(false);

/// The camera writes nothing while this is set.
static THE_CAMERA_IS_SILENT: AtomicBool = AtomicBool::new(false);

/// How many frames the camera wrote, the one its device dropped not counted.
static FRAMES_WRITTEN: AtomicU64 = AtomicU64::new(0);

/// The thread writing the camera's frames, stopped when dropped.
struct TheCamerasCaptureThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PartialEq for TheCamerasCaptureThread {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Drop for TheCamerasCaptureThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn machine_monotonic_now_ns() -> i64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec * 1_000_000_000 + now.tv_nsec
}

#[streamlib::sdk::node(
    execution = manual,
    paced_by_real_time,
    output("frames", pin_type = String, flow = Stream),
)]
pub fn camera_driving_the_beat(outputs: OutputWriter, ctx: &RuntimeContextFullAccess<'_>) {
    let device_frames = ctx.device_frames_on_the_projects_beat();
    computed(move |_build_ctx| {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_seen_by_the_thread = Arc::clone(&stop);
        let outputs = outputs.clone();
        let device_frames = device_frames.clone();
        let thread = std::thread::spawn(move || {
            let mut sequence = THE_CAMERAS_FIRST_SEQUENCE;
            let mut frames_delivered = 0u64;
            while !stop_seen_by_the_thread.load(Ordering::Relaxed) {
                let interval_ms = THE_CAMERAS_UNEVEN_INTERVALS_MS
                    [usize::try_from(frames_delivered).unwrap_or(0) % 4];
                std::thread::sleep(Duration::from_millis(interval_ms));
                if THE_CAMERA_IS_SILENT.load(Ordering::Relaxed) {
                    continue;
                }
                frames_delivered += 1;
                if frames_delivered == FRAMES_BEFORE_THE_DEVICE_DROPS_ONE {
                    sequence += 1;
                }
                let captured_at_ns = machine_monotonic_now_ns();
                device_frames.write_on_a_device_frame(sequence, captured_at_ns, || {
                    let frame = OneFrameOfTheCamera {
                        sequence,
                        tick: tick_of_the_run_in_progress().map(|tick| tick.index),
                    };
                    FRAMES_THE_CAMERA_WROTE.lock().push(frame);
                    FRAMES_WRITTEN.fetch_add(1, Ordering::Relaxed);
                    let _ = outputs.write_msgpack("frames", &frame);
                });
                sequence += 1;
            }
        });
        Ok::<_, String>(TheCamerasCaptureThread {
            stop,
            thread: Some(thread),
        })
    });
}

fn read_one<T: serde::de::DeserializeOwned>(
    inputs: &InputMailboxes,
    port: &str,
) -> Result<Option<T>> {
    inputs
        .read_raw(port)?
        .map(|message| {
            rmp_serde::from_slice(&message.payload)
                .map_err(|decode| streamlib_engine::core::Error::Runtime(decode.to_string()))
        })
        .transpose()
}

#[streamlib::sdk::node(
    execution = continuous,
    input("frames", delivery_profile = "newest", pin_type = String, flow = Stream),
    output("ticks", pin_type = String, flow = Stream),
)]
pub fn continuous_node_on_the_cameras_beat(
    inputs: InputMailboxes,
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let tick = ctx
            .tick()
            .expect("a continuous node on the project's beat runs on a tick");
        let frame_read = read_one::<OneFrameOfTheCamera>(&inputs, "frames")?;
        RUNS_OF_THE_CONTINUOUS_NODE
            .lock()
            .push(OneRunOfTheContinuousNode {
                tick: tick.index,
                dt_ns: tick.dt_ns,
                ticks_skipped: tick.ticks_skipped,
                frame_read,
            });
        if THE_CONTINUOUS_NODE_IS_SILENT.load(Ordering::Relaxed) {
            return Ok(());
        }
        outputs.write_msgpack("ticks", &tick.index)
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("frames", delivery_profile = "newest", pin_type = String, flow = Stream),
    input("ticks", delivery_profile = "newest", pin_type = String, flow = Stream),
)]
pub fn follower_of_the_cameras_beat(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let frame_read = read_one::<OneFrameOfTheCamera>(&inputs, "frames")?;
        let continuous_read = read_one::<i64>(&inputs, "ticks")?;
        RUNS_OF_THE_FOLLOWER.lock().push(OneRunOfTheFollower {
            ran_on: ctx.tick().map(|tick| tick.index),
            frame_read: frame_read.and_then(|frame| frame.tick),
            continuous_read,
        });
        Ok(())
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("frames", delivery_profile = "newest", pin_type = String, flow = Stream),
)]
pub fn follower_of_the_cameras_frames_alone(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let frame_read = read_one::<OneFrameOfTheCamera>(&inputs, "frames")?;
        RUNS_OF_THE_FRAME_FOLLOWER.lock().push(OneRunOfTheFollower {
            ran_on: ctx.tick().map(|tick| tick.index),
            frame_read: frame_read.and_then(|frame| frame.tick),
            continuous_read: None,
        });
        Ok(())
    }
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<CameraDrivingTheBeat::Node>();
        NODE_REGISTRY.register::<ContinuousNodeOnTheCamerasBeat::Node>();
        NODE_REGISTRY.register::<FollowerOfTheCamerasBeat::Node>();
        NODE_REGISTRY.register::<FollowerOfTheCamerasFramesAlone::Node>();
    });
}

fn load(runner: &Runner, project_directory: &Path) -> Result<Arc<LoadedProjectInThisRuntime>> {
    let clock = ProjectClockSpec::Real {
        beat: BEAT,
        beat_source: Some(ProjectBeatSource::Node("Camera".to_string())),
    };
    let graph_document = serde_json::json!({
        "project_id": "a-camera-driving-the-beat",
        "clock": serde_json::to_value(clock).expect("a clock spec serializes"),
        "nodes": [
            {"name": "camera", "type": CameraDrivingTheBeat::node_class_import_path().as_str()},
            {"name": "stand_in", "type": ContinuousNodeOnTheCamerasBeat::node_class_import_path().as_str()},
            {"name": "follower", "type": FollowerOfTheCamerasBeat::node_class_import_path().as_str()},
            {"name": "frame_follower", "type": FollowerOfTheCamerasFramesAlone::node_class_import_path().as_str()},
        ],
        "links": [
            {"source": {"node": "camera", "port": "frames"}, "target": {"node": "stand_in", "port": "frames"}},
            {"source": {"node": "camera", "port": "frames"}, "target": {"node": "follower", "port": "frames"}},
            {"source": {"node": "stand_in", "port": "ticks"}, "target": {"node": "follower", "port": "ticks"}},
            {"source": {"node": "camera", "port": "frames"}, "target": {"node": "frame_follower", "port": "frames"}},
        ],
    });
    runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(graph_document).expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(
            project_directory,
            "a-camera-driving-the-beat",
        ),
    )
}

/// What the nodes did in one run of the project.
struct WhatTheNodesDid {
    frames: Vec<OneFrameOfTheCamera>,
    continuous: Vec<OneRunOfTheContinuousNode>,
    follower: Vec<OneRunOfTheFollower>,
    frame_follower: Vec<OneRunOfTheFollower>,
}

/// Run the project for a while, `meanwhile` called on the test's thread once
/// it starts, and return what its nodes did.
fn what_the_nodes_did_running(meanwhile: impl FnOnce()) -> WhatTheNodesDid {
    register_the_test_nodes();
    FRAMES_THE_CAMERA_WROTE.lock().clear();
    RUNS_OF_THE_CONTINUOUS_NODE.lock().clear();
    RUNS_OF_THE_FOLLOWER.lock().clear();
    RUNS_OF_THE_FRAME_FOLLOWER.lock().clear();
    THE_CAMERA_IS_SILENT.store(false, Ordering::Relaxed);
    THE_CONTINUOUS_NODE_IS_SILENT.store(false, Ordering::Relaxed);
    FRAMES_WRITTEN.store(0, Ordering::Relaxed);
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = load(&runner, project_directory.path())
        .expect("a project whose camera drives its beat loads");
    project.start().expect("the project starts");
    meanwhile();
    project.stop().expect("the project stops");
    WhatTheNodesDid {
        frames: FRAMES_THE_CAMERA_WROTE.lock().clone(),
        continuous: RUNS_OF_THE_CONTINUOUS_NODE.lock().clone(),
        follower: RUNS_OF_THE_FOLLOWER.lock().clone(),
        frame_follower: RUNS_OF_THE_FRAME_FOLLOWER.lock().clone(),
    }
}

/// The continuous node's runs from its first that read a frame of its own
/// tick: before then it ran on the beat's timer, waiting for the camera.
fn the_runs_on_the_cameras_frames(
    runs: &[OneRunOfTheContinuousNode],
) -> &[OneRunOfTheContinuousNode] {
    let first = runs
        .iter()
        .position(|run| {
            run.frame_read
                .is_some_and(|frame| frame.tick == Some(run.tick))
        })
        .unwrap_or_else(|| panic!("the continuous node never read a frame of its tick: {runs:?}"));
    &runs[first..]
}

#[test]
#[serial]
fn each_frame_of_the_camera_is_a_tick_the_continuous_node_runs_on_reading_that_frame() {
    let did = what_the_nodes_did_running(|| std::thread::sleep(HOW_LONG_THE_PROJECT_RUNS));

    let frames_on_a_tick: Vec<&OneFrameOfTheCamera> = did
        .frames
        .iter()
        .filter(|frame| frame.tick.is_some())
        .collect();
    assert!(
        frames_on_a_tick.len() >= 60,
        "the camera wrote its frames on the ticks they map to: {:?}",
        did.frames
    );
    assert!(
        frames_on_a_tick
            .windows(2)
            .all(|pair| pair[1].tick.unwrap() - pair[0].tick.unwrap()
                == i64::try_from(pair[1].sequence - pair[0].sequence).unwrap()),
        "a frame's tick runs on with its device sequence: {:?}",
        did.frames
    );

    let on_the_frames = the_runs_on_the_cameras_frames(&did.continuous);
    let ticks: Vec<i64> = on_the_frames.iter().map(|run| run.tick).collect();
    assert!(
        ticks.windows(2).all(|pair| pair[0] < pair[1]),
        "the continuous node runs once on each tick, never twice on one: {ticks:?}"
    );
    let frames_after_the_first_run = frames_on_a_tick
        .iter()
        .filter(|frame| frame.tick.unwrap() >= ticks[0])
        .count();
    assert!(
        on_the_frames.len() * 10 >= frames_after_the_first_run * 9,
        "the continuous node runs on the tick of nearly every frame the camera wrote: {} runs \
         for {frames_after_the_first_run} frames: {on_the_frames:?}",
        on_the_frames.len()
    );
    let runs_reading_an_older_frame: Vec<&OneRunOfTheContinuousNode> = on_the_frames
        .iter()
        .filter(|run| run.frame_read.and_then(|frame| frame.tick) != Some(run.tick))
        .collect();
    assert!(
        runs_reading_an_older_frame.is_empty(),
        "a run woken by a frame's tick reads that frame, never the one before: \
         {runs_reading_an_older_frame:?}"
    );

    let period_ns = BEAT.period_ns_rounded();
    let dropped_sequence = THE_CAMERAS_FIRST_SEQUENCE + FRAMES_BEFORE_THE_DEVICE_DROPS_ONE - 1;
    let tick_of_the_dropped_frame = frames_on_a_tick
        .iter()
        .find(|frame| frame.sequence == dropped_sequence + 1)
        .map(|frame| frame.tick.unwrap() - 1)
        .expect("the camera wrote the frame after the one its device dropped on a tick");
    assert!(
        !ticks.contains(&tick_of_the_dropped_frame),
        "no run is on the tick of the frame the device dropped: {ticks:?}"
    );
    let run_after_the_drop = on_the_frames
        .iter()
        .find(|run| run.tick == tick_of_the_dropped_frame + 1)
        .expect("the continuous node ran on the tick after the dropped frame's");
    assert_eq!(
        (run_after_the_drop.ticks_skipped, run_after_the_drop.dt_ns),
        (1, 2 * period_ns),
        "the dropped frame's tick is skipped, counted, and the run after it steps two periods"
    );
    assert!(
        on_the_frames
            .iter()
            .filter(|run| run.ticks_skipped == 0)
            .skip(1)
            .all(|run| run.dt_ns == period_ns),
        "a run's dt is the beat's period for each tick it advanced, however uneven the \
         camera's frames: {on_the_frames:?}"
    );

    let follower_on_the_frames: Vec<&OneRunOfTheFollower> = did
        .follower
        .iter()
        .filter(|run| run.ran_on.is_some_and(|tick| tick > ticks[0] + 4))
        .collect();
    assert!(
        follower_on_the_frames.len() >= 40,
        "the follower runs on the camera's ticks: {:?}",
        did.follower
    );
    let follower_ticks: Vec<i64> = follower_on_the_frames
        .iter()
        .filter_map(|run| run.ran_on)
        .collect();
    assert!(
        follower_ticks.windows(2).all(|pair| pair[0] < pair[1]),
        "the follower runs once on each tick: {follower_ticks:?}"
    );
    let paired = follower_on_the_frames
        .iter()
        .filter(|run| run.frame_read == run.ran_on && run.continuous_read == run.ran_on)
        .count();
    assert!(
        paired * 10 >= follower_on_the_frames.len() * 9,
        "the follower pairs the camera's frame with what the continuous node wrote on the \
         same tick: {follower_on_the_frames:?}"
    );

    let frame_follower_on_the_frames: Vec<&OneRunOfTheFollower> = did
        .frame_follower
        .iter()
        .filter(|run| run.frame_read.is_some_and(|tick| tick > ticks[0] + 4))
        .collect();
    assert!(
        frame_follower_on_the_frames.len() >= 40,
        "the node fed by the camera alone runs on its frames: {:?}",
        did.frame_follower
    );
    let frame_follower_runs_on_their_frames_tick = frame_follower_on_the_frames
        .iter()
        .filter(|run| run.ran_on.is_some() && run.ran_on == run.frame_read)
        .count();
    assert!(
        frame_follower_runs_on_their_frames_tick * 10 >= frame_follower_on_the_frames.len() * 9,
        "a node fed by the camera alone follows the beat the camera drives, each run on the \
         tick of the frame it reads: {frame_follower_on_the_frames:?}"
    );
}

#[test]
#[serial]
fn a_camera_that_falls_silent_hands_the_beat_to_its_timer_until_its_frames_come_back() {
    const SILENCE: Duration = Duration::from_millis(900);
    let did = what_the_nodes_did_running(|| {
        std::thread::sleep(Duration::from_millis(1_200));
        THE_CAMERA_IS_SILENT.store(true, Ordering::Relaxed);
        std::thread::sleep(SILENCE);
        THE_CAMERA_IS_SILENT.store(false, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(1_200));
    });

    let on_the_frames = the_runs_on_the_cameras_frames(&did.continuous);
    let ticks: Vec<i64> = on_the_frames.iter().map(|run| run.tick).collect();
    assert!(
        ticks.windows(2).all(|pair| pair[0] < pair[1]),
        "no tick runs twice, through the silence and after it: {ticks:?}"
    );
    let last_frame_before_the_silence = did
        .frames
        .windows(2)
        .filter(|pair| pair[0].tick.is_some() && pair[1].tick.is_some())
        .max_by_key(|pair| pair[1].tick.unwrap() - pair[0].tick.unwrap())
        .map(|pair| pair[0])
        .unwrap_or_else(|| panic!("the camera wrote frames on ticks: {:?}", did.frames));
    let last_tick_before = last_frame_before_the_silence
        .tick
        .expect("a frame on a tick");
    let runs_on_the_timer: Vec<&OneRunOfTheContinuousNode> = on_the_frames
        .iter()
        .filter(|run| {
            run.tick > last_tick_before
                && run.frame_read.and_then(|frame| frame.tick) != Some(run.tick)
        })
        .collect();
    let period_ms = BEAT.period_ns_rounded() / 1_000_000;
    let silence_ms = i64::try_from(SILENCE.as_millis()).expect("a short silence");
    let timer_ticks_expected = (silence_ms - 4 * period_ms) / period_ms;
    assert!(
        i64::try_from(runs_on_the_timer.len()).expect("a few runs") >= timer_ticks_expected / 2,
        "while the camera is silent past its bound, the beat's timer drives the continuous node \
         on: {runs_on_the_timer:?} in {on_the_frames:?}"
    );
    let runs_on_frames_after_the_silence = on_the_frames
        .iter()
        .filter(|run| {
            run.tick > last_tick_before + timer_ticks_expected
                && run.frame_read.and_then(|frame| frame.tick) == Some(run.tick)
        })
        .count();
    assert!(
        runs_on_frames_after_the_silence >= 30,
        "the camera's frames drive the beat again once they come back: {on_the_frames:?}"
    );
}

/// The most ticks a silent upstream may hold its follower: the few the runtime
/// waits on a silent link, and a few more for a loaded test machine.
const TICKS_A_SILENT_UPSTREAM_MAY_HOLD_THE_FOLLOWER: i64 = 8;

#[test]
#[serial]
fn an_upstream_that_falls_silent_holds_a_follower_of_the_cameras_beat_only_briefly() {
    let did = what_the_nodes_did_running(|| {
        std::thread::sleep(Duration::from_millis(1_200));
        THE_CONTINUOUS_NODE_IS_SILENT.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(1_500));
    });

    let silent_from = did
        .follower
        .iter()
        .filter_map(|run| run.continuous_read)
        .max()
        .unwrap_or_else(|| panic!("the follower read the continuous node: {:?}", did.follower));
    let ticks_after_the_silence: Vec<i64> = did
        .follower
        .iter()
        .filter_map(|run| run.ran_on)
        .filter(|tick| *tick > silent_from)
        .collect();
    assert!(
        ticks_after_the_silence.len() >= 30,
        "the follower runs on, on the camera's frames alone, once the continuous node fell \
         silent after tick {silent_from}: {:?}",
        did.follower
    );
    assert!(
        ticks_after_the_silence[0] - silent_from <= TICKS_A_SILENT_UPSTREAM_MAY_HOLD_THE_FOLLOWER,
        "the silent continuous node held the follower from tick {silent_from} to tick {}: {:?}",
        ticks_after_the_silence[0],
        did.follower
    );
}
