// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Holding a project's time stops no node: while it is held, a continuous source keeps firing
//! and a node writing from its own thread, as one fed by a live device does, keeps writing,
//! every message stamped with the one project time it was held at; nodes added and linked
//! meanwhile run at once; and once released, project time carries on from where it stood, never
//! jumping or running backwards.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serial_test::serial;
use streamlib::sdk::graph::{InputLinkPortRef, OutputLinkPortRef};
use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::{NODE_REGISTRY, NodeSpec};
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner};
use streamlib_engine::core::{ProjectClockSpec, Result, RuntimeContextLimitedAccess};

/// Each message a sink took, by the sink's name: what it carried and its stamp.
static MESSAGES_TAKEN: Mutex<Vec<(&'static str, i64, i64)>> = Mutex::new(Vec::new());

/// Asks the device's writing thread to end.
static THE_DEVICE_STOPS: AtomicBool = AtomicBool::new(false);

#[streamlib::sdk::node(
    execution = continuous(interval_ms = 10),
    output("ticks", pin_type = String, flow = Stream),
)]
pub fn held_time_tick_source(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    let mut next_tick = 0i64;
    move |_ctx| {
        let tick = next_tick;
        next_tick += 1;
        outputs.write_msgpack("ticks", &tick)
    }
}

#[streamlib::sdk::node(execution = manual, output("frames", pin_type = String, flow = Stream))]
pub fn self_writing_device(outputs: OutputWriter) {
    std::thread::spawn(move || {
        let mut frame = 0i64;
        while !THE_DEVICE_STOPS.load(Ordering::SeqCst) {
            let _ = outputs.write_msgpack("frames", &frame);
            frame += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

#[streamlib::sdk::node(
    execution = reactive,
    input("ticks", delivery_profile = "ordered", pin_type = String, flow = Stream),
)]
pub fn held_time_tick_sink(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| take_every_message_on(&inputs, "ticks", "ticks")
}

#[streamlib::sdk::node(
    execution = reactive,
    input("frames", delivery_profile = "ordered", pin_type = String, flow = Stream),
)]
pub fn held_time_frame_sink(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| take_every_message_on(&inputs, "frames", "frames")
}

#[streamlib::sdk::node(
    execution = reactive,
    input("ticks", delivery_profile = "ordered", pin_type = String, flow = Stream),
)]
pub fn late_linked_tick_sink(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| take_every_message_on(&inputs, "ticks", "late ticks")
}

fn take_every_message_on(inputs: &InputMailboxes, port: &str, sink: &'static str) -> Result<()> {
    while let Some(message) = inputs.read_raw(port)? {
        let carried: i64 = rmp_serde::from_slice(&message.payload)
            .map_err(|decode| streamlib_engine::core::Error::Runtime(decode.to_string()))?;
        MESSAGES_TAKEN
            .lock()
            .push((sink, carried, message.timestamp_ns));
    }
    Ok(())
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<HeldTimeTickSource::Node>();
        NODE_REGISTRY.register::<SelfWritingDevice::Node>();
        NODE_REGISTRY.register::<HeldTimeTickSink::Node>();
        NODE_REGISTRY.register::<HeldTimeFrameSink::Node>();
        NODE_REGISTRY.register::<LateLinkedTickSink::Node>();
    });
}

fn load(
    runner: &Runner,
    project_directory: &Path,
    clock: ProjectClockSpec,
) -> Result<Arc<LoadedProjectInThisRuntime>> {
    runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(serde_json::json!({
            "project_id": "held",
            "clock": serde_json::to_value(clock).expect("a clock spec serializes"),
            "nodes": [
                {"name": "source", "type": HeldTimeTickSource::node_class_import_path().as_str()},
                {"name": "device", "type": SelfWritingDevice::node_class_import_path().as_str()},
                {"name": "sink", "type": HeldTimeTickSink::node_class_import_path().as_str()},
                {"name": "frame-sink", "type": HeldTimeFrameSink::node_class_import_path().as_str()},
            ],
            "links": [
                {"source": {"node": "source", "port": "ticks"}, "target": {"node": "sink", "port": "ticks"}},
                {"source": {"node": "device", "port": "frames"}, "target": {"node": "frame-sink", "port": "frames"}},
            ],
        }))
        .expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(project_directory, "held"),
    )
}

/// The messages `sink` took, as (carried, stamp).
fn taken_by(sink: &str) -> Vec<(i64, i64)> {
    MESSAGES_TAKEN
        .lock()
        .iter()
        .filter(|(taken_by, _, _)| *taken_by == sink)
        .map(|(_, carried, stamp)| (*carried, *stamp))
        .collect()
}

/// Wait until `sink` has taken `more` messages past the `already` it had.
fn wait_for(sink: &str, already: usize, more: usize) {
    let by = Instant::now() + Duration::from_secs(20);
    while taken_by(sink).len() < already + more {
        assert!(
            Instant::now() < by,
            "`{sink}` took {} of {} messages",
            taken_by(sink).len(),
            already + more
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn a_held_projects_nodes_keep_running_and_carry_on_from_where_its_time_stood(
    clock: ProjectClockSpec,
    project_seconds_per_machine_second: f64,
) {
    register_the_test_nodes();
    MESSAGES_TAKEN.lock().clear();
    THE_DEVICE_STOPS.store(false, Ordering::SeqCst);
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = load(&runner, project_directory.path(), clock).expect("the project loads");
    project.start().expect("the project starts");
    wait_for("ticks", 0, 5);
    wait_for("frames", 0, 5);

    project.set_its_project_time_held(true);
    assert!(project.project_time_is_held());
    let ticks_at_the_hold = taken_by("ticks").len();
    let frames_at_the_hold = taken_by("frames").len();
    // A message written as the hold landed may still be on its way.
    wait_for("ticks", ticks_at_the_hold, 3);
    wait_for("frames", frames_at_the_hold, 3);
    let ticks_held_from = taken_by("ticks").len();
    let frames_held_from = taken_by("frames").len();
    wait_for("ticks", ticks_held_from, 10);
    wait_for("frames", frames_held_from, 10);

    let late_source = project
        .add_node(NodeSpec::new(
            HeldTimeTickSource::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("a node added while time is held runs");
    let late_sink = project
        .add_node(NodeSpec::new(
            LateLinkedTickSink::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("a node added while time is held runs");
    project
        .connect(
            OutputLinkPortRef::new(&late_source, "ticks"),
            InputLinkPortRef::new(&late_sink, "ticks"),
        )
        .expect("a link made while time is held applies");
    wait_for("late ticks", 0, 5);
    let held_ticks = taken_by("ticks")[ticks_held_from..].to_vec();
    let held_frames = taken_by("frames")[frames_held_from..].to_vec();
    let held_at = held_ticks[0].1;
    for (carried, stamp) in held_ticks
        .iter()
        .chain(&held_frames)
        .chain(&taken_by("late ticks"))
    {
        assert_eq!(
            *stamp, held_at,
            "every message written while time is held carries the time it was held at, \
             {carried} included"
        );
    }

    let held_for = Duration::from_secs(1);
    std::thread::sleep(held_for);
    let released_at = Instant::now();
    project.set_its_project_time_held(false);
    assert!(!project.project_time_is_held());
    let ticks_at_the_release = taken_by("ticks").len();
    wait_for("ticks", ticks_at_the_release, 3);
    let ticks_released_from = taken_by("ticks").len();
    wait_for("ticks", ticks_released_from, 1);
    let first_released_tick_seen_after = released_at.elapsed();
    wait_for("ticks", ticks_released_from, 10);
    THE_DEVICE_STOPS.store(true, Ordering::SeqCst);
    project.stop().expect("the project stops");

    let ticks = taken_by("ticks");
    for pair in ticks.windows(2) {
        assert!(
            pair[0].1 <= pair[1].1,
            "project time never runs backwards: {ticks:?}"
        );
    }
    let released = &ticks[ticks_released_from..];
    let project_ns_since =
        |machine: Duration| (machine.as_nanos() as f64 * project_seconds_per_machine_second) as i64;
    let at_most_the_released_time_passed =
        project_ns_since(first_released_tick_seen_after + Duration::from_millis(20));
    assert!(
        released[0].1 > held_at && released[0].1 - held_at <= at_most_the_released_time_passed,
        "released, project time carries on from where it was held, advancing no further than \
         the time since the release ({at_most_the_released_time_passed} ns), not by the \
         {} ns held: held at {held_at}, then {:?}",
        project_ns_since(held_for),
        released
    );
    assert!(
        released.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "released, project time moves again: {released:?}"
    );
}

#[test]
#[serial]
fn a_real_time_projects_nodes_keep_running_while_its_time_is_held() {
    a_held_projects_nodes_keep_running_and_carry_on_from_where_its_time_stood(
        ProjectClockSpec::real(),
        1.0,
    );
}

#[test]
#[serial]
fn a_slow_motion_projects_nodes_keep_running_while_its_time_is_held() {
    a_held_projects_nodes_keep_running_and_carry_on_from_where_its_time_stood(
        ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 10_000_000,
        },
        0.5,
    );
}
