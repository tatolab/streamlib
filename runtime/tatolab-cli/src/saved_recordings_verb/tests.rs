// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfASavedRecording, EventsOfASavedRecording, RecordedRun, RecordedRunsOfANode,
    RecordingUnderWaySoFar, TotalOfARecordedMesh, TotalOfARecordedShaderNumber,
    WhatARecordedTickCountsOnTheWire,
};

use super::*;

pub(super) fn a_recording(recording_id: &str) -> SavedRecordingOnTheWire {
    SavedRecordingOnTheWire {
        recording_id: recording_id.to_owned(),
        name: "Before the fix".to_owned(),
        is_kept: true,
        project_id: "show".to_owned(),
        project_name: "Tour\u{1b}[2J".to_owned(),
        comp_name: "main".to_owned(),
        beat: None,
        runtime_version: "1.2.3".to_owned(),
        packages: None,
        graphics_device: None,
        began_at_unix_ms: 1_798_600_000_000,
        path: PathBuf::from("/state/recordings/show-1.pftrace"),
        bytes: 48_213,
        so_far: None,
        ended: Some(EndOfASavedRecording {
            recorded_for_ms: 5012,
            events: Some(EventsOfASavedRecording {
                recorded: 602,
                lost: 0,
            }),
            because: WhyARecordingEndedOnTheWire::Stopped,
            graphics_card: None,
            threads_on_cores: None,
        }),
        counts_graphics_work: false,
        counts_each_mesh: false,
        counts_shader_numbers: false,
    }
}

#[test]
fn each_recording_is_a_row_with_its_name_project_time_length_and_size() {
    let under_way = SavedRecordingOnTheWire {
        name: "main".to_owned(),
        is_kept: false,
        bytes: 900,
        so_far: Some(RecordingUnderWaySoFar {
            recorded_for_ms: 1_200,
            events: EventsOfASavedRecording::default(),
        }),
        ended: None,
        ..a_recording("show-2")
    };
    let interrupted = SavedRecordingOnTheWire {
        ended: Some(EndOfASavedRecording {
            recorded_for_ms: 200,
            events: None,
            because: WhyARecordingEndedOnTheWire::Interrupted,
            graphics_card: None,
            threads_on_cores: None,
        }),
        ..a_recording("show-3")
    };
    assert_eq!(
        rendered_recordings(
            &ListRecordingsToolResult {
                recordings: vec![under_way, a_recording("show-1"), interrupted],
                limits: RecordingLimits::default(),
            },
            &TimeZone::UTC
        ),
        "\
NAME            PROJECT  BEGAN                LENGTH  SIZE     STATE              RECORDING
main            Tour[2J  2026-12-30 03:06:40  1.2 s   900 B    recording          show-2
Before the fix  Tour[2J  2026-12-30 03:06:40  5.0 s   48.2 kB  kept               show-1
Before the fix  Tour[2J  2026-12-30 03:06:40  0.2 s   48.2 kB  kept, interrupted  show-3
97.3 kB of the 10.0 GB all may take
"
    );
}

#[test]
fn gigabytes_are_read_as_bytes_and_anything_else_is_refused() {
    assert_eq!(bytes_of_a_gigabytes_argument("2.5"), Ok(2_500_000_000));
    assert_eq!(bytes_of_a_gigabytes_argument("0"), Ok(0));
    for refused in ["-1", "inf", "NaN", "ten", "18446744074", "1e300"] {
        assert!(bytes_of_a_gigabytes_argument(refused).is_err(), "{refused}");
    }
}

#[test]
fn each_run_and_total_is_a_row_and_a_line_says_when_there_are_more() {
    let runs = ListRecordedRunsToolResult {
        runs: vec![
            RecordedRun {
                node: "blur\u{1b}[2J".to_owned(),
                node_id: Some("id-1".to_owned()),
                tick: Some(7),
                tick_counts: Some(WhatARecordedTickCountsOnTheWire::Beat),
                beat_epoch: Some(1),
                began_after_ns: 2_000_000,
                lasted_ns: 1_234_567,
                thread_processor_time_ns: Some(1_000),
            },
            RecordedRun {
                node: "log".to_owned(),
                node_id: None,
                tick: None,
                tick_counts: None,
                beat_epoch: None,
                began_after_ns: 0,
                lasted_ns: 10,
                thread_processor_time_ns: None,
            },
        ],
        more: true,
    };
    assert_eq!(
        rendered_runs(&runs),
        "\
NODE     TICK    BEGAN AFTER  LASTED    PROCESSOR TIME  NODE ID
blur[2J  beat 7  2.000 ms     1.235 ms  0.001 ms        id-1
log              0.000 ms     0.000 ms
There are more. `--at-most` prints up to 1000.
"
    );
    let totals = TotalRecordedRunsByNodeToolResult {
        nodes: vec![RecordedRunsOfANode {
            node: "blur".to_owned(),
            node_id: Some("id-1".to_owned()),
            runs: 2,
            lasted_ns_in_all: 3_000_000,
            mean_lasted_ns: 1_500_000,
            longest_lasted_ns: 2_000_000,
            thread_processor_time_ns_in_all: None,
        }],
        more: false,
    };
    assert_eq!(
        rendered_totals(&totals),
        "\
NODE  RUNS  IN ALL    ON AVERAGE  LONGEST   PROCESSOR TIME  NODE ID
blur  2     3.000 ms  1.500 ms    2.000 ms                  id-1
"
    );
}

#[test]
fn each_mesh_of_a_pass_is_a_row_and_what_has_no_name_leaves_it_blank() {
    let total = |mesh: Option<&str>, triangles, pixel_shader_runs| TotalOfARecordedMesh {
        mesh: mesh.map(str::to_owned),
        pass: "material: Road".to_owned(),
        node: "render".to_owned(),
        node_id: None,
        counted_in_passes: 2,
        instances: 1,
        triangles,
        triangles_after_clipping: 4,
        pixel_shader_runs,
    };
    let listed = TotalRecordedMeshesToolResult {
        meshes: vec![
            total(Some("/Street/Sign\u{1b}[2J"), 24, 0),
            total(None, 2, 900),
        ],
        more: false,
    };
    assert_eq!(
        rendered_meshes(&listed),
        "\
MESH             PASS            NODE    TRIANGLES  AFTER CLIPPING  PIXEL SHADER RUNS  PASSES  INSTANCES
/Street/Sign[2J  material: Road  render  24         4               0                  2       1
                 material: Road  render  2          4               900                2       1
"
    );
}

#[test]
fn each_number_of_a_pass_is_a_row_and_one_with_no_average_leaves_it_blank() {
    let total = |pass: &str, average_in_thousandths| TotalOfARecordedShaderNumber {
        number: "lights".to_owned(),
        pass: pass.to_owned(),
        node: "render".to_owned(),
        node_id: None,
        counted_in_passes: 2,
        told: 640,
        average_in_thousandths,
        most: 57,
    };
    let listed = TotalRecordedShaderNumbersToolResult {
        numbers: vec![total("glass", None), total("Road", Some(2_050))],
        more: false,
    };
    assert_eq!(
        rendered_shader_numbers(&listed),
        "\
NUMBER  PASS   NODE    AVERAGE  MOST  TIMES TOLD  PASSES
lights  glass  render           57    640         2
lights  Road   render  2.050    57    640         2
"
    );
}

#[test]
fn a_querys_answer_is_a_table_of_its_columns() {
    let answered = QueryRecordingToolResult {
        columns: vec!["name".to_owned(), "runs".to_owned(), "share".to_owned()],
        rows: vec![
            vec![
                Some(CellOfARecordingQuery::Text("blur".to_owned())),
                Some(CellOfARecordingQuery::Integer(3)),
                Some(CellOfARecordingQuery::Number(0.5)),
            ],
            vec![None, Some(CellOfARecordingQuery::Integer(1)), None],
        ],
        more: false,
    };
    assert_eq!(
        rendered_answer(answered),
        "name  runs  share\nblur  3     0.5\nnull  1     null\n"
    );
}
