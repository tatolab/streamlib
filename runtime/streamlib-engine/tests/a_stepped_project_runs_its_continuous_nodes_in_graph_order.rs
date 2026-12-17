// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stepped project runs its continuous nodes in graph order within each
//! step: a continuous node fed by another, through a reactive node between
//! them, runs only once what its upstream wrote in the same step has
//! reached it, so it takes each step's tick in that step, never a step late.

use std::path::Path;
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

/// Project nanoseconds per step, and each continuous node's interval.
const STEP_NS: u64 = 50_000_000;

/// The steps the project runs before it stops itself.
const STEPS_THE_PROJECT_RUNS: u64 = 10;

/// How long the source and the relay take over each call, on the machine
/// clock, so a downstream node run out of graph order finds nothing yet.
const MACHINE_TIME_PER_CALL: Duration = Duration::from_millis(5);

/// What the downstream node took on each of its runs, beside the step it ran in.
static TICKS_TAKEN_ON_EACH_DOWNSTREAM_RUN: Mutex<Vec<(Option<u64>, Vec<u64>)>> =
    Mutex::new(Vec::new());

#[streamlib::sdk::node(
    execution = continuous(interval_ms = 50),
    output("ticks", pin_type = String, flow = Stream),
)]
pub fn graph_order_upstream_source(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    let mut next_tick = 0u64;
    move |_ctx| {
        std::thread::sleep(MACHINE_TIME_PER_CALL);
        let tick = next_tick;
        next_tick += 1;
        outputs.write_msgpack("ticks", &tick)
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("ticks", delivery_profile = "ordered", pin_type = String, flow = Stream),
    output("relayed", pin_type = String, flow = Stream),
)]
pub fn graph_order_relay(
    inputs: InputMailboxes,
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        while let Some(message) = inputs.read_raw("ticks")? {
            std::thread::sleep(MACHINE_TIME_PER_CALL);
            let tick: u64 = rmp_serde::from_slice(&message.payload)
                .map_err(|decode| streamlib_engine::core::Error::Runtime(decode.to_string()))?;
            outputs.write_msgpack("relayed", &tick)?;
        }
        Ok(())
    }
}

#[streamlib::sdk::node(
    execution = continuous(interval_ms = 50),
    input("relayed", delivery_profile = "ordered", pin_type = String, flow = Stream),
)]
pub fn graph_order_downstream_sink(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let mut taken = Vec::new();
        while let Some(message) = inputs.read_raw("relayed")? {
            taken
                .push(rmp_serde::from_slice(&message.payload).map_err(|decode| {
                    streamlib_engine::core::Error::Runtime(decode.to_string())
                })?);
        }
        let step = ctx.tick().map(|tick| tick.index as u64);
        TICKS_TAKEN_ON_EACH_DOWNSTREAM_RUN
            .lock()
            .push((step, taken));
        Ok(())
    }
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<GraphOrderUpstreamSource::Node>();
        NODE_REGISTRY.register::<GraphOrderRelay::Node>();
        NODE_REGISTRY.register::<GraphOrderDownstreamSink::Node>();
    });
}

fn load(
    runner: &Runner,
    project_directory: &Path,
    graph_document: serde_json::Value,
) -> Result<Arc<LoadedProjectInThisRuntime>> {
    let comp_name = graph_document["project_id"]
        .as_str()
        .expect("a test's graph document names its comp")
        .to_owned();
    runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(graph_document).expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(project_directory, &comp_name),
    )
}

fn wait_for_the_project_to_end(project: &LoadedProjectInThisRuntime, budget: Duration) {
    let ends_by = Instant::now() + budget;
    while !project.has_ended() {
        assert!(
            Instant::now() < ends_by,
            "the project did not stop itself within {budget:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[serial]
fn a_continuous_node_takes_what_its_upstream_wrote_in_the_same_step() {
    register_the_test_nodes();
    TICKS_TAKEN_ON_EACH_DOWNSTREAM_RUN.lock().clear();
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");

    let project = load(
        &runner,
        project_directory.path(),
        serde_json::json!({
            "project_id": "graph-order",
            "clock": serde_json::to_value(ProjectClockSpec::Stepped {
                step_ns: STEP_NS,
                pace: None,
                stop_after_steps: Some(STEPS_THE_PROJECT_RUNS),
            }).expect("a clock spec serializes"),
            "nodes": [
                {"name": "sink", "type": GraphOrderDownstreamSink::node_class_import_path().as_str()},
                {"name": "relay", "type": GraphOrderRelay::node_class_import_path().as_str()},
                {"name": "source", "type": GraphOrderUpstreamSource::node_class_import_path().as_str()},
            ],
            "links": [
                {"source": {"node": "source", "port": "ticks"}, "target": {"node": "relay", "port": "ticks"}},
                {"source": {"node": "relay", "port": "relayed"}, "target": {"node": "sink", "port": "relayed"}},
            ],
        }),
    )
    .expect("a stepped project of two continuous nodes in a chain loads");
    project.start().expect("the project starts");
    wait_for_the_project_to_end(&project, Duration::from_secs(30));

    let runs = TICKS_TAKEN_ON_EACH_DOWNSTREAM_RUN.lock().clone();
    assert_eq!(
        runs.len() as u64,
        STEPS_THE_PROJECT_RUNS,
        "the downstream node runs once each step: {runs:?}"
    );
    for (step, (ran_in, taken)) in runs.iter().enumerate() {
        assert_eq!(
            (*ran_in, taken.as_slice()),
            (Some(step as u64), [step as u64].as_slice()),
            "in each step the downstream node takes the tick its upstream wrote in that step: \
             {runs:?}"
        );
    }
}
