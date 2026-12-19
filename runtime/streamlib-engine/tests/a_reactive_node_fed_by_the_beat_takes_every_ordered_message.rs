// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reactive node that follows the beat, or the steps, takes every message an
//! `ordered` port brings, however many a tick brings: after its run on a tick
//! it runs again on the same tick while an ordered port still holds a message,
//! and only a run on a later tick advances the tick.

use std::path::Path;
use std::sync::{Arc, Once};
use std::time::Duration;

use parking_lot::Mutex;
use serial_test::serial;
use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::NODE_REGISTRY;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner};
use streamlib_engine::core::{ProjectBeat, ProjectClockSpec, Result, RuntimeContextLimitedAccess};

/// Twenty ticks a second: slow enough that a loaded test machine keeps up.
const BEAT: ProjectBeat = match ProjectBeat::new(20, 1) {
    Some(beat) => beat,
    None => panic!("twenty ticks a second is a beat"),
};

/// About thirty ticks.
const HOW_LONG_THE_PROJECT_RUNS: Duration = Duration::from_millis(1_500);

/// How many messages the upstream writes on each tick.
const MESSAGES_EACH_TICK: u32 = 2;

/// The messages the upstream wrote, as (tick, place within the tick).
static MESSAGES_WRITTEN: Mutex<Vec<(i64, u32)>> = Mutex::new(Vec::new());

/// One run of the follower: the tick it ran on and the message it read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OneRunOfTheFollower {
    ran_on: Option<i64>,
    read: Option<(i64, u32)>,
}

static RUNS_OF_THE_FOLLOWER: Mutex<Vec<OneRunOfTheFollower>> = Mutex::new(Vec::new());

#[streamlib::sdk::node(
    execution = continuous,
    output("messages", pin_type = String, flow = Stream),
)]
pub fn ordered_follower_upstream(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let tick = ctx
            .tick()
            .expect("a continuous node on the project's beat runs on a tick")
            .index;
        for place in 0..MESSAGES_EACH_TICK {
            MESSAGES_WRITTEN.lock().push((tick, place));
            outputs.write_msgpack("messages", &(tick, place))?;
        }
        Ok(())
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("messages", delivery_profile = "ordered", pin_type = String, flow = Stream),
)]
pub fn ordered_follower_follower(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let read = inputs
            .read_raw("messages")?
            .map(|message| {
                rmp_serde::from_slice(&message.payload)
                    .map_err(|decode| streamlib_engine::core::Error::Runtime(decode.to_string()))
            })
            .transpose()?;
        RUNS_OF_THE_FOLLOWER.lock().push(OneRunOfTheFollower {
            ran_on: ctx.tick().map(|tick| tick.index),
            read,
        });
        Ok(())
    }
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<OrderedFollowerUpstream::Node>();
        NODE_REGISTRY.register::<OrderedFollowerFollower::Node>();
    });
}

fn load(
    runner: &Runner,
    project_directory: &Path,
    clock: ProjectClockSpec,
) -> Result<Arc<LoadedProjectInThisRuntime>> {
    let graph_document = serde_json::json!({
        "project_id": "an-ordered-follower-of-the-beat",
        "clock": serde_json::to_value(clock).expect("a clock spec serializes"),
        "nodes": [
            {"name": "follower", "type": OrderedFollowerFollower::node_class_import_path().as_str()},
            {"name": "upstream", "type": OrderedFollowerUpstream::node_class_import_path().as_str()},
        ],
        "links": [
            {"source": {"node": "upstream", "port": "messages"}, "target": {"node": "follower", "port": "messages"}},
        ],
    });
    runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(graph_document).expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(
            project_directory,
            "an-ordered-follower-of-the-beat",
        ),
    )
}

/// Fail-without-fix: with no run again on the tick, the follower takes one
/// message a tick of the two written, and falls a message further behind on
/// every tick.
#[test]
#[serial]
fn a_reactive_node_on_the_beat_takes_every_message_an_ordered_port_brings() {
    register_the_test_nodes();
    MESSAGES_WRITTEN.lock().clear();
    RUNS_OF_THE_FOLLOWER.lock().clear();
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = load(
        &runner,
        project_directory.path(),
        ProjectClockSpec::Real { beat: BEAT },
    )
    .expect("a node on the beat feeding a reactive node loads");
    project.start().expect("the project starts");
    std::thread::sleep(HOW_LONG_THE_PROJECT_RUNS);
    let messages_written = MESSAGES_WRITTEN.lock().clone();
    // Long enough for the follower to take what was written by now.
    std::thread::sleep(Duration::from_millis(200));
    project.stop().expect("the project stops");
    let runs = RUNS_OF_THE_FOLLOWER.lock().clone();

    let first_on_a_tick = runs
        .iter()
        .position(|run| run.ran_on.is_some())
        .unwrap_or_else(|| panic!("the follower never ran on a tick of the beat: {runs:?}"));
    let on_the_beat = &runs[first_on_a_tick..];
    let first_read_on_the_beat = on_the_beat
        .iter()
        .find_map(|run| run.read)
        .unwrap_or_else(|| panic!("the follower read nothing on the beat: {runs:?}"));
    let written_since: Vec<(i64, u32)> = messages_written
        .iter()
        .copied()
        .skip_while(|written| *written != first_read_on_the_beat)
        .collect();
    let read_since: Vec<(i64, u32)> = on_the_beat.iter().filter_map(|run| run.read).collect();

    assert!(
        written_since.len() >= 40,
        "the upstream wrote on about thirty ticks: {messages_written:?}"
    );
    assert!(
        read_since.starts_with(&written_since),
        "the follower takes every message the upstream wrote, in order:\n written {written_since:?}\n read {read_since:?}"
    );
    assert!(
        on_the_beat.iter().all(|run| run.ran_on.is_some()),
        "once it follows the beat, every run is on a tick: {runs:?}"
    );
    for pair in on_the_beat.windows(2) {
        let (before, run) = (pair[0], pair[1]);
        assert!(
            run.ran_on >= before.ran_on,
            "a run never goes back a tick: {runs:?}"
        );
        if run.ran_on == before.ran_on {
            assert!(
                run.read.is_some(),
                "a run again on the same tick is made only to take what an ordered port \
                 holds: {runs:?}"
            );
        }
    }
    let ticks_run: Vec<i64> = on_the_beat.iter().filter_map(|run| run.ran_on).collect();
    let mut distinct_ticks = ticks_run.clone();
    distinct_ticks.dedup();
    assert!(
        ticks_run.len() > distinct_ticks.len(),
        "the follower ran again on a tick to take its second message: {runs:?}"
    );
}

/// Behind the step barrier the follower takes both messages of each step in
/// that step, each run on the step's tick.
///
/// Fail-without-fix: with one run a step, the follower takes one of each
/// step's two messages, as the step's, and the other a step late.
#[test]
#[serial]
fn a_reactive_node_following_the_steps_takes_every_ordered_message_in_its_step() {
    const STEPS: u64 = 12;
    register_the_test_nodes();
    MESSAGES_WRITTEN.lock().clear();
    RUNS_OF_THE_FOLLOWER.lock().clear();
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = load(
        &runner,
        project_directory.path(),
        ProjectClockSpec::Stepped {
            step_ns: 50_000_000,
            pace: None,
            stop_after_steps: Some(STEPS),
        },
    )
    .expect("a continuous node feeding a reactive node loads");
    project.start().expect("the project starts");
    let given_up_at = std::time::Instant::now() + Duration::from_secs(30);
    while !project.has_ended() {
        assert!(
            std::time::Instant::now() < given_up_at,
            "the project did not stop itself after its steps"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let messages_written = MESSAGES_WRITTEN.lock().clone();
    let runs = RUNS_OF_THE_FOLLOWER.lock().clone();

    let following = &runs[runs
        .iter()
        .position(|run| run.ran_on.is_some())
        .unwrap_or_else(|| panic!("the follower never followed the steps: {runs:?}"))..];
    let read: Vec<(i64, u32)> = following.iter().filter_map(|run| run.read).collect();
    let written_since: Vec<(i64, u32)> = messages_written
        .iter()
        .copied()
        .skip_while(|written| Some(*written) != read.first().copied())
        .collect();
    assert!(
        written_since.len() >= 16,
        "the upstream wrote on most steps: {messages_written:?}"
    );
    assert_eq!(
        read, written_since,
        "every message is taken, in order: {runs:?}"
    );
    for run in following {
        let read = run.read.expect("each run takes a message");
        assert_eq!(
            run.ran_on,
            Some(read.0),
            "each message is taken in the step that wrote it: {runs:?}"
        );
    }
}
