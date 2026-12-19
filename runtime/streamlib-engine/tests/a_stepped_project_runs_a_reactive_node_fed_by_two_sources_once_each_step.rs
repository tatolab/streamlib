// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Behind the step barrier, a reactive node fed by two continuous nodes of
//! unequal cost runs once in each step, after both, on what both wrote in
//! that step, as that step's tick: never once for each input that arrives.
//! When one of them writes only on some steps, the node still runs once each
//! step, and two runs of the project give the same runs.

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serial_test::serial;
use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::NODE_REGISTRY;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner};
use streamlib_engine::core::{ProjectClockSpec, Result, RuntimeContextLimitedAccess};

/// Project nanoseconds per step.
const STEP_NS: u64 = 50_000_000;

/// The steps the project runs before it stops itself.
const STEPS_THE_PROJECT_RUNS: u64 = 12;

/// How long each source takes before it writes, on the machine clock: unequal,
/// so the cheaper one's message always arrives first.
const THE_CHEAPER_SOURCES_COST: Duration = Duration::from_millis(1);
const THE_COSTLIER_SOURCES_COST: Duration = Duration::from_millis(8);

/// The costlier source writes only on a step that is a multiple of this; 1 for
/// every step.
static THE_COSTLIER_SOURCE_WRITES_ON_EVERY: AtomicI64 = AtomicI64::new(1);

/// One run of the follower: the tick it ran on, what it read from the cheaper
/// source, and the costlier source's last message it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OneRunOfTheFollower {
    ran_on: Option<i64>,
    read_of_the_cheaper: Option<i64>,
    held_of_the_costlier: Option<i64>,
}

static RUNS_OF_THE_FOLLOWER: Mutex<Vec<OneRunOfTheFollower>> = Mutex::new(Vec::new());

fn the_step_of(ctx: &RuntimeContextLimitedAccess<'_>) -> i64 {
    ctx.tick()
        .expect("a continuous node behind the step barrier runs on a tick")
        .index
}

#[streamlib::sdk::node(
    execution = continuous,
    output("steps", pin_type = String, flow = Stream),
)]
pub fn stepped_follower_cheaper_source(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        std::thread::sleep(THE_CHEAPER_SOURCES_COST);
        outputs.write_msgpack("steps", &the_step_of(ctx))
    }
}

#[streamlib::sdk::node(
    execution = continuous,
    output("steps", pin_type = String, flow = Stream),
)]
pub fn stepped_follower_costlier_source(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        std::thread::sleep(THE_COSTLIER_SOURCES_COST);
        let step = the_step_of(ctx);
        if step % THE_COSTLIER_SOURCE_WRITES_ON_EVERY.load(Ordering::Relaxed) != 0 {
            return Ok(());
        }
        outputs.write_msgpack("steps", &step)
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("cheaper", delivery_profile = "newest", pin_type = String, flow = Stream),
    input("costlier", delivery_profile = "newest", pin_type = String, flow = Stream),
)]
pub fn stepped_follower_follower(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    let mut held_of_the_costlier = None;
    move |ctx| {
        let read = |port: &str| -> Result<Option<i64>> {
            inputs
                .read_raw(port)?
                .map(|message| {
                    rmp_serde::from_slice(&message.payload).map_err(|decode| {
                        streamlib_engine::core::Error::Runtime(decode.to_string())
                    })
                })
                .transpose()
        };
        let read_of_the_cheaper = read("cheaper")?;
        if let Some(costlier) = read("costlier")? {
            held_of_the_costlier = Some(costlier);
        }
        RUNS_OF_THE_FOLLOWER.lock().push(OneRunOfTheFollower {
            ran_on: ctx.tick().map(|tick| tick.index),
            read_of_the_cheaper,
            held_of_the_costlier,
        });
        Ok(())
    }
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<SteppedFollowerCheaperSource::Node>();
        NODE_REGISTRY.register::<SteppedFollowerCostlierSource::Node>();
        NODE_REGISTRY.register::<SteppedFollowerFollower::Node>();
    });
}

fn load(runner: &Runner, project_directory: &Path) -> Result<Arc<LoadedProjectInThisRuntime>> {
    let graph_document = serde_json::json!({
        "project_id": "a-follower-of-the-steps",
        "clock": serde_json::to_value(ProjectClockSpec::Stepped {
            step_ns: STEP_NS,
            pace: None,
            stop_after_steps: Some(STEPS_THE_PROJECT_RUNS),
        }).expect("a clock spec serializes"),
        "nodes": [
            {"name": "follower", "type": SteppedFollowerFollower::node_class_import_path().as_str()},
            {"name": "cheaper", "type": SteppedFollowerCheaperSource::node_class_import_path().as_str()},
            {"name": "costlier", "type": SteppedFollowerCostlierSource::node_class_import_path().as_str()},
        ],
        "links": [
            {"source": {"node": "cheaper", "port": "steps"}, "target": {"node": "follower", "port": "cheaper"}},
            {"source": {"node": "costlier", "port": "steps"}, "target": {"node": "follower", "port": "costlier"}},
        ],
    });
    runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(graph_document).expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(project_directory, "a-follower-of-the-steps"),
    )
}

/// Run the project to its end with the costlier source writing on every
/// `writes_on_every` step, and return the follower's runs.
fn the_runs_of_the_follower_with_the_costlier_writing_on_every(
    writes_on_every: i64,
) -> Vec<OneRunOfTheFollower> {
    register_the_test_nodes();
    RUNS_OF_THE_FOLLOWER.lock().clear();
    THE_COSTLIER_SOURCE_WRITES_ON_EVERY.store(writes_on_every, Ordering::Relaxed);
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = load(&runner, project_directory.path())
        .expect("a stepped project of two sources feeding a reactive node loads");
    project.start().expect("the project starts");
    let ends_by = Instant::now() + Duration::from_secs(30);
    while !project.has_ended() {
        assert!(
            Instant::now() < ends_by,
            "the project did not stop itself within 30 s"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    RUNS_OF_THE_FOLLOWER.lock().clone()
}

/// What the follower runs in step `step` when the costlier source writes on
/// every `writes_on_every` step.
fn the_run_in_step(step: i64, writes_on_every: i64) -> OneRunOfTheFollower {
    OneRunOfTheFollower {
        ran_on: Some(step),
        read_of_the_cheaper: Some(step),
        held_of_the_costlier: Some(step - step % writes_on_every),
    }
}

#[test]
#[serial]
fn a_reactive_node_fed_by_two_continuous_nodes_runs_once_each_step_on_what_both_wrote() {
    let runs = the_runs_of_the_follower_with_the_costlier_writing_on_every(1);

    let expected: Vec<OneRunOfTheFollower> = (0..STEPS_THE_PROJECT_RUNS as i64)
        .map(|step| the_run_in_step(step, 1))
        .collect();
    assert_eq!(
        runs, expected,
        "the follower runs once in each step, after both its sources, on the tick of that step"
    );
}

#[test]
#[serial]
fn a_reactive_node_runs_once_each_step_when_one_source_writes_on_even_steps_alone() {
    let runs = the_runs_of_the_follower_with_the_costlier_writing_on_every(2);
    let runs_again = the_runs_of_the_follower_with_the_costlier_writing_on_every(2);

    let expected: Vec<OneRunOfTheFollower> = (0..STEPS_THE_PROJECT_RUNS as i64)
        .map(|step| the_run_in_step(step, 2))
        .collect();
    assert_eq!(
        runs, expected,
        "the follower runs once in each step, holding the costlier source's last message on \
         a step it wrote nothing"
    );
    assert_eq!(
        runs_again, runs,
        "two runs of the project give the same runs"
    );
}
