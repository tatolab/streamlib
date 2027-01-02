// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A recording of a running project, read back by Perfetto's own `trace_processor_shell`: it
//! loads with no error, holds every run each node counted, named by node, with its tick, and
//! answers the runtime's own questions with them.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::NODE_REGISTRY;
use streamlib::sdk::runtime::Runner;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::{
    BlockOfARecordingAskedFor, GraphicsWorkToCount, StretchAskedFor, WhichBlockFound,
};
use streamlib_engine::core::{Result, RuntimeContextLimitedAccess};
use streamlib_project_repository::ProjectTransactionAuthor;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, StopRecordingToolResult, TotalOfRecordedBlocks,
    WhatARecordedTickCountsOnTheWire,
};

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
    move |ctx| {
        let _whole = ctx.timed_block("sink a tick");
        while inputs.read_raw("ticks")?.is_some() {}
        {
            let _inside = ctx.timed_block("rest");
            std::thread::sleep(Duration::from_millis(1));
        }
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _raises = ctx.timed_block("read the badge");
            std::panic::resume_unwind(Box::new("no badge"));
        }));
        assert!(panicked.is_err());
        ctx.report_value("rested ms", 1.5);
        tracing::info!("the sink rested");
        Ok(())
    }
}

fn trace_processor() -> PathBuf {
    std::env::var_os(TRACE_PROCESSOR_ENVIRONMENT_VARIABLE)
        .unwrap_or_else(|| panic!("{TRACE_PROCESSOR_ENVIRONMENT_VARIABLE} names no program"))
        .into()
}

/// The rows `query` answers over the recording at `recording`, each a line of comma-separated
/// values without the header.
fn rows_trace_processor_answers(recording: &std::path::Path, query: &str) -> Vec<String> {
    let answered = Command::new(trace_processor())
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
    runner.set_performance_recordings_directory(
        recordings_directory.path().to_path_buf(),
        Ok(trace_processor()),
    )?;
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

    let started = runner.start_recording(
        project.project_id(),
        Some(30),
        GraphicsWorkToCount::default(),
    )?;
    let runs_before = RUNS_OF_THE_SOURCE.load(Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(2));
    let runs_while_recorded = RUNS_OF_THE_SOURCE.load(Ordering::Relaxed) - runs_before;
    runner.add_a_marker_to_the_recording(
        &started.recording_id,
        "about to stop",
        &ProjectTransactionAuthor::the_runtime(),
    )?;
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
    let answered_a_count = |query: &str| -> u64 { rows(query)[0].parse().expect("a count") };
    let blocks_and_values = answered_a_count(
        "select count(*) from slice join track on slice.track_id = track.id \
         where track.name = 'blocks'",
    ) + answered_a_count("select count(*) from counter where value = 1.5");
    let marked_messages = answered_a_count(
        "select count(*) from slice join track on slice.track_id = track.id \
         where track.name = 'messages'",
    );
    let moments = answered_a_count(
        "select count(*) from slice join track on slice.track_id = track.id \
         where track.name in ('log lines', 'edits', 'markers')",
    );
    // One each second for each figure this machine's card and driver have.
    let readings_of_the_card = answered_a_count(
        "select count(*) from counter join track on counter.track_id = track.id \
         join track card on track.parent_id = card.id where card.name = 'graphics card'",
    );
    // Some each second for each process of the project.
    let figures_of_processes = answered_a_count(
        "select count(*) from counter join track on counter.track_id = track.id \
         join track process on track.parent_id = process.id \
         join track processes on process.parent_id = processes.id \
         where processes.name = 'memory and disk'",
    );
    let times_of_threads = answered_a_count(
        "select count(*) from slice join track on slice.track_id = track.id \
         join track threads on track.parent_id = threads.id \
         where threads.name = 'this project''s threads'",
    );
    assert_eq!(
        saved.events_recorded,
        runs_of("source")
            + runs_of("sink")
            + blocks_and_values
            + marked_messages
            + moments
            + readings_of_the_card
            + figures_of_processes
            + times_of_threads
    );
    assert!(
        figures_of_processes > 0,
        "the runtime's own process is measured"
    );
    // Where the system refuses to say when a thread is on a core, there are no such times, and it
    // is not seen for the first moments of a recording. Half of what it sleeps is asked for, as a
    // virtual machine's cores may tell times a tenth of a millisecond apart.
    if times_of_threads > 0 {
        assert_eq!(
            rows(
                "with on_a_core as (select time.ts, time.dur from slice time \
                 join track on time.track_id = track.id \
                 join track threads on track.parent_id = threads.id \
                 where threads.name = 'this project''s threads' and track.name = 'sink' \
                 and time.name <> 'not seen'), \
                 runs as (select run.ts, run.dur, coalesce(sum( \
                 max(0, min(run.ts + run.dur, on_a_core.ts + on_a_core.dur) \
                 - max(run.ts, on_a_core.ts))), 0) as on_one \
                 from slice run left join on_a_core on on_a_core.ts < run.ts + run.dur \
                 and on_a_core.ts + on_a_core.dur > run.ts where run.name = 'sink' group by run.id) \
                 select count(*) from runs where dur - on_one < 500000"
            ),
            ["0"],
            "the sink is off every core while it sleeps"
        );
    }
    assert!(
        answered_a_count(
            "select count(distinct run.id) from slice line \
             join track on line.track_id = track.id join track node on track.parent_id = node.id \
             join slice run on run.track_id = node.id \
             and line.ts between run.ts and run.ts + run.dur \
             where track.name = 'log lines' and line.name = 'the sink rested' \
             and node.name = 'sink' and extract_arg(line.arg_set_id, 'debug.level') = 'info'"
        )
        .abs_diff(runs_of("sink"))
            <= 1,
        "the line each run logged is on its node, inside the run"
    );
    assert_eq!(
        rows(
            "select slice.name, extract_arg(arg_set_id, 'debug.author') from slice \
             join track on slice.track_id = track.id where track.name = 'markers'"
        ),
        ["\"about to stop\",\"tatolab runtime\""]
    );
    // A run under way as the recording starts or stops is not in the file, and what it marks may be,
    // so only the runs in the file are asked after.
    let runs_of_the_sink_holding = |marked: &str| -> u64 {
        answered_a_count(&format!(
            "select count(distinct run.id) from ({marked}) marked \
             join track on marked.track_id = track.id join track around on track.parent_id = around.id \
             join track node on node.id in (around.id, around.parent_id) \
             join slice run on run.track_id = node.id \
             and marked.ts between run.ts and run.ts + run.dur \
             where node.name = 'sink' and run.name = 'sink'"
        ))
    };
    for (marked, says) in [
        (
            "select inside.ts, inside.track_id from slice inside \
             join slice whole on inside.parent_id = whole.id \
             where inside.name = 'rest' and whole.name = 'sink a tick'",
            "each run of the sink rests inside its tick, under its node",
        ),
        (
            "select ts, track_id from slice where name = 'read the badge' \
             and extract_arg(arg_set_id, 'debug.raised') = 1",
            "a block a panic left is finished, and marked",
        ),
        (
            "select counter.ts, counter.track_id from counter \
             join track on counter.track_id = track.id \
             where track.name = 'rested ms' and counter.value = 1.5",
            "each run of the sink states how long it rested",
        ),
    ] {
        assert_eq!(runs_of_the_sink_holding(marked), runs_of("sink"), "{says}");
    }
    assert!(
        answered_a_count(
            "select count(*) from flow join slice sent on flow.slice_out = sent.id \
             join slice read on flow.slice_in = read.id \
             join track on read.track_id = track.id join track node on track.parent_id = node.id \
             where sent.name = 'source' and sent.ts <= read.ts \
             and (read.name = 'sink' or (read.name = 'message read' and node.name = 'sink'))"
        )
        .abs_diff(runs_of("source"))
            <= 1,
        "each message is one arrow from the run that sent it to where it was read"
    );
    assert_eq!(
        rows("select count(*) from flow").first(),
        rows("select count(*) from (select distinct slice_out from flow)").first(),
        "one reader makes one arrow of each message"
    );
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
    let everything = runner
        .saved_performance_recordings()?
        .stretch_of(&saved.recording_id, StretchAskedFor::default())?;
    assert_eq!(
        u64::from(everything.block_count),
        answered_a_count("select count(*) from slice where name != 'Recording'"),
        "the runtime reads each block and point Perfetto does"
    );
    assert_eq!(
        u64::from(everything.line_count),
        answered_a_count("select count(*) from counter")
    );
    assert_eq!(
        everything.rows.len() as u64,
        answered_a_count("select count(*) from track")
    );
    the_runtime_answers_questions_of_the_recording(
        &runner,
        &saved,
        [("source", runs_of("source")), ("sink", runs_of("sink"))],
    )
}

/// The questions [`Runner::saved_performance_recordings`] answers over the recording `saved`,
/// which holds `runs_of_each_node`.
fn the_runtime_answers_questions_of_the_recording(
    runner: &Runner,
    saved: &StopRecordingToolResult,
    runs_of_each_node: [(&str, u64); 2],
) -> Result<()> {
    let recordings = runner.saved_performance_recordings()?;
    let recording = saved.recording_id.as_str();

    let slowest = recordings.runs_recorded(recording, None, None, Some(5))?;
    assert_eq!(slowest.runs.len(), 5);
    assert!(slowest.more);
    assert!(
        slowest
            .runs
            .is_sorted_by(|before, after| before.lasted_ns >= after.lasted_ns)
    );
    let a_run_of_the_source = recordings
        .runs_recorded(recording, Some("source"), None, Some(1))?
        .runs
        .remove(0);
    assert_eq!(a_run_of_the_source.node, "source");
    assert_eq!(
        a_run_of_the_source.tick_counts,
        Some(WhatARecordedTickCountsOnTheWire::Beat)
    );
    let of_its_tick = recordings.runs_recorded(
        recording,
        a_run_of_the_source.node_id.as_deref(),
        a_run_of_the_source.tick,
        None,
    )?;
    assert_eq!(of_its_tick.runs, [a_run_of_the_source]);
    assert!(!of_its_tick.more);

    let totals = recordings.total_runs_of_each_node(recording, None)?;
    assert!(!totals.more);
    let by_step = recordings.totals_of_blocks(recording, None, None, Some(1_000))?;
    for (node, runs) in runs_of_each_node {
        let total = totals
            .nodes
            .iter()
            .find(|total| total.node == node)
            .expect("each node that ran is totaled");
        assert_eq!(total.runs, runs);
        assert!(total.longest_lasted_ns >= total.mean_lasted_ns);
        assert!(total.lasted_ns_in_all >= total.longest_lasted_ns);
        let read_from_memory = by_step
            .totals
            .iter()
            .find(|total| total.kind == KindOfARecordedRow::Node && total.name == node)
            .expect("each node that ran is totaled from memory too");
        assert_eq!(
            (
                u64::from(read_from_memory.block_count),
                read_from_memory.lasted_ns_in_all,
                read_from_memory.longest_lasted_ns,
            ),
            (runs, total.lasted_ns_in_all, total.longest_lasted_ns),
            "both answers total the same runs of {node}"
        );
    }

    let a_step = recordings.query(
        recording,
        "SELECT count(*), sum(dur), max(dur) FROM slice WHERE name = 'rest';",
        None,
    )?;
    // A run still going as the recording ends is not in it, so the steps it had finished are
    // totaled inside of no run, apart from the rest.
    let every_rest: Vec<_> = by_step
        .totals
        .iter()
        .filter(|total| total.name == "rest")
        .collect();
    assert_eq!(
        serde_json::to_value(&a_step.rows).unwrap(),
        serde_json::json!([[
            every_rest
                .iter()
                .map(|total| total.block_count)
                .sum::<u32>(),
            every_rest
                .iter()
                .map(|total| total.lasted_ns_in_all)
                .sum::<u64>(),
            every_rest.iter().map(|total| total.longest_lasted_ns).max(),
        ]])
    );
    let rest = every_rest
        .iter()
        .max_by_key(|total| total.block_count)
        .expect("a step of a run is totaled");
    let around = |total: &TotalOfRecordedBlocks| {
        &by_step.totals[total.inside_of.expect("it is inside of another") as usize]
    };
    assert_eq!(around(rest).name, "sink a tick");
    assert_eq!(around(around(rest)).name, "sink");

    // The sink reads the newest, so it may pass over what the first of all sent.
    let first_read = recordings.query(
        recording,
        "SELECT min(sent.ts) - trace_start() FROM flow \
         JOIN slice sent ON flow.slice_out = sent.id WHERE sent.name = 'source';",
        None,
    )?;
    let first_read_was_sent_after_ns = serde_json::to_value(&first_read.rows).unwrap()[0][0]
        .as_u64()
        .expect("a message of the source is read");
    let source = recordings
        .block_named_in(
            recording,
            "source",
            WhichBlockFound::FromTheMoment(first_read_was_sent_after_ns),
        )?
        .block
        .expect("the source ran");
    let its_run = recordings.block_of(
        recording,
        BlockOfARecordingAskedFor {
            row: source.row,
            depth: source.depth,
            began_after_ns: source.began_after_ns..=source.began_after_ns,
        },
    )?;
    let read_by = recordings.query(
        recording,
        "SELECT read.name, read.ts - trace_start(), read.dur FROM flow \
         JOIN slice sent ON flow.slice_out = sent.id JOIN slice read ON flow.slice_in = read.id \
         WHERE sent.id = (SELECT slice_out FROM flow JOIN slice ON slice_out = slice.id \
                          WHERE slice.name = 'source' ORDER BY slice.ts LIMIT 1);",
        None,
    )?;
    let sent_to: Vec<_> = its_run
        .sent_messages_to
        .iter()
        .map(|reader| serde_json::json!([reader.name, reader.began_after_ns, reader.lasted_ns]))
        .collect();
    assert_eq!(sent_to.len(), 1, "the source sends one message in a run");
    assert_eq!(
        serde_json::to_value(&read_by.rows).unwrap(),
        serde_json::json!(sent_to)
    );

    let answered = recordings.query(
        recording,
        "SELECT 1 AS whole, 0.5 AS half, 'text' AS words, NULL AS absent UNION ALL SELECT 2, 1.5, '', NULL;",
        Some(1),
    )?;
    assert_eq!(
        serde_json::to_value(answered).unwrap(),
        serde_json::json!({
            "columns": ["whole", "half", "words", "absent"],
            "rows": [[1, 0.5, "text", null]],
            "more": true,
        })
    );
    let bytes_before = std::fs::read(&saved.path).unwrap();
    // Wherever its runtime died, among them between a run's beginning and its end.
    let cut_short = saved.path.with_file_name("cut-short.pftrace");
    for bytes_kept in (bytes_before.len() / 2..bytes_before.len())
        .step_by(7)
        .take(40)
    {
        std::fs::write(&cut_short, &bytes_before[..bytes_kept]).unwrap();
        let totals = recordings.total_runs_of_each_node("cut-short", None)?;
        assert_eq!(totals.nodes.len(), 2, "cut at {bytes_kept}");
        recordings.runs_recorded("cut-short", None, None, Some(1_000))?;
    }
    for (query, why) in [
        ("DELETE FROM slice", "syntax error"),
        ("DROP VIEW slice", "syntax error"),
        ("CREATE TABLE added AS SELECT 1", "syntax error"),
        ("SELECT 1; DROP VIEW slice", "the query is not run"),
        ("SELECT 1 FROM nowhere", "nowhere"),
    ] {
        let refusal = recordings
            .query(recording, query, None)
            .expect_err(query)
            .to_string();
        assert!(refusal.contains(why), "{query}: {refusal}");
    }
    assert_eq!(std::fs::read(&saved.path).unwrap(), bytes_before);
    Ok(())
}
