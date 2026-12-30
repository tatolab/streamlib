// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A recording of a running project, read back by Perfetto's own `trace_processor_shell`: it
//! loads with no error, and holds every run each node counted, named by node, with its tick.

use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::NODE_REGISTRY;
use streamlib::sdk::runtime::Runner;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_engine::core::{Result, RuntimeContextLimitedAccess};

/// Names the `trace_processor_shell` the recording is read with.
const TRACE_PROCESSOR_ENVIRONMENT_VARIABLE: &str = "TATOLAB_TRACE_PROCESSOR_SHELL";

static RUNS_OF_THE_SOURCE: AtomicU64 = AtomicU64::new(0);

#[streamlib::sdk::node(
    execution = continuous,
    output("ticks", pin_type = String, flow = Stream),
)]
pub fn recorded_beat_source(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        let run = RUNS_OF_THE_SOURCE.fetch_add(1, Ordering::Relaxed);
        outputs.write_msgpack("ticks", &(run as i64))
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("ticks", delivery_profile = "ordered", pin_type = String, flow = Stream),
)]
pub fn recorded_sink(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        while inputs.read_raw("ticks")?.is_some() {}
        std::thread::sleep(Duration::from_millis(1));
        Ok(())
    }
}

/// The rows `query` answers over the recording at `recording`, each a line of comma-separated
/// values without the header.
fn rows_trace_processor_answers(recording: &std::path::Path, query: &str) -> Vec<String> {
    let trace_processor = std::env::var_os(TRACE_PROCESSOR_ENVIRONMENT_VARIABLE)
        .unwrap_or_else(|| panic!("{TRACE_PROCESSOR_ENVIRONMENT_VARIABLE} names no program"));
    let answered = Command::new(trace_processor)
        .args(["query", "--format", "csv"])
        .arg(recording)
        .arg(query)
        .output()
        .expect("trace_processor_shell runs");
    assert!(
        answered.status.success(),
        "{}",
        String::from_utf8_lossy(&answered.stderr)
    );
    String::from_utf8(answered.stdout)
        .expect("its answer is text")
        .lines()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore = "reads a recording with Perfetto's trace_processor_shell, which TATOLAB_TRACE_PROCESSOR_SHELL names"]
fn a_recording_of_a_running_project_loads_with_no_error_and_holds_each_run() -> Result<()> {
    NODE_REGISTRY.register::<RecordedBeatSource::Node>();
    NODE_REGISTRY.register::<RecordedSink::Node>();
    let recordings_directory =
        a_temporary_directory_at_owner_only_mode().expect("a recordings directory");
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new()?;
    runner.set_performance_recordings_directory(recordings_directory.path().to_path_buf())?;
    let project = runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(serde_json::json!({
            "project_id": "recorded",
            "nodes": [
                {"name": "source", "type": RecordedBeatSource::node_class_import_path().as_str()},
                {"name": "sink", "type": RecordedSink::node_class_import_path().as_str()},
            ],
            "links": [
                {"source": {"node": "source", "port": "ticks"}, "target": {"node": "sink", "port": "ticks"}},
            ],
        }))
        .expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(project_directory.path(), "recorded"),
    )?;
    project.start()?;
    while RUNS_OF_THE_SOURCE.load(Ordering::Relaxed) == 0 {
        std::thread::sleep(Duration::from_millis(10));
    }

    let started = runner.start_recording(project.project_id(), Some(30))?;
    let runs_before = RUNS_OF_THE_SOURCE.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(2));
    let runs_while_recorded = RUNS_OF_THE_SOURCE.load(Ordering::Relaxed) - runs_before;
    let saved = runner.stop_recording(&started.recording_id)?;
    runner.unload_project(project.project_id())?;
    let rows = |query: &str| rows_trace_processor_answers(&saved.path, query);

    assert_eq!(saved.events_lost, 0);
    assert_eq!(
        rows(
            "select name, value from stats where severity in ('error', 'data_loss') and value > 0"
        ),
        Vec::<String>::new(),
        "Perfetto loads the recording with no error"
    );
    let runs_of = |node: &str| -> u64 {
        rows(&format!(
            "select count(*) from slice join track on slice.track_id = track.id \
             where track.name = '{node}' and slice.name = '{node}' and slice.dur >= 0"
        ))[0]
            .parse()
            .expect("a count")
    };
    assert!(
        runs_of("source").abs_diff(runs_while_recorded) <= 2,
        "{} runs in the file, {runs_while_recorded} run while recorded",
        runs_of("source")
    );
    assert_eq!(saved.events_recorded, runs_of("source") + runs_of("sink"));
    assert_eq!(
        rows(
            "with runs as (select extract_arg(arg_set_id, 'debug.tick') as tick, \
             lag(extract_arg(arg_set_id, 'debug.tick')) over (order by ts) as before \
             from slice where name = 'source') \
             select count(*) from runs where before is not null and tick <= before"
        ),
        ["0"],
        "each run is on a later tick than the one before"
    );
    assert_eq!(
        rows("select count(*) from slice where name = 'sink' and dur < 1000000"),
        ["0"],
        "the sink sleeps a millisecond in each run"
    );
    assert_eq!(
        rows(
            "select distinct extract_arg(arg_set_id, 'debug.tick_counts'), \
             extract_arg(arg_set_id, 'debug.tick') is not null, \
             extract_arg(arg_set_id, 'debug.beat_epoch') is not null, \
             extract_arg(arg_set_id, 'debug.thread_processor_time_ns') is not null \
             from slice where name = 'source'"
        ),
        ["\"beat\",1,1,1"],
        "each run states its tick and its thread's processor time"
    );
    assert_eq!(
        rows(
            "select extract_arg(arg_set_id, 'debug.project_id'), \
             extract_arg(arg_set_id, 'debug.events_lost'), \
             extract_arg(arg_set_id, 'debug.ended_because') from slice where name = 'Recording'"
        ),
        [format!("\"{}\",0,\"stopped\"", project.project_id())]
    );
    Ok(())
}
