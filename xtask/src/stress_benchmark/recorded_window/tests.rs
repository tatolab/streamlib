// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const MS: u64 = 1_000_000;

fn block(node: &str, name: &str, began_ms: u64, lasted_ms: u64, raised: u8) -> TimedBlock {
    TimedBlock {
        node: node.to_owned(),
        name: name.to_owned(),
        began_ns: began_ms * MS,
        lasted_ns: lasted_ms * MS,
        raised,
    }
}

fn wait(node: &str, began_ms: u64, lasted_ms: u64) -> WaitOnTheGpu {
    WaitOnTheGpu {
        node: node.to_owned(),
        began_ns: began_ms * MS,
        lasted_ns: lasted_ms * MS,
    }
}

fn gpu_work(node: &str, began_ms: u64, finished_ms: u64, on_it_ms: u64) -> GpuWorkOfATick {
    GpuWorkOfATick {
        node: node.to_owned(),
        began_ns: began_ms * MS,
        finished_ns: finished_ms * MS,
        on_it_ns: on_it_ms * MS,
    }
}

fn value(node: &str, name: &str, at_ms: u64, value: f64) -> ReportedValue {
    ReportedValue {
        node: node.to_owned(),
        name: name.to_owned(),
        at_ns: at_ms * MS,
        value,
    }
}

/// A frame of 10 ms at `began_ms` whose passes are handed over from 2 ms to 6 ms into it.
fn a_frame(node: &str, began_ms: u64, raised: u8) -> [TimedBlock; 2] {
    [
        block(node, FRAME_BLOCK, began_ms, 10, raised),
        block(node, PASSES_BLOCK, began_ms + 2, 4, raised),
    ]
}

#[test]
fn a_frame_is_read_with_its_waits_its_values_and_the_earlier_frames_gpu_times() {
    let rows = RowsOfARecording {
        blocks: [a_frame("set/render", 100, 0), a_frame("set/render", 116, 0)].concat(),
        waits: vec![
            wait("set/render", 101, 1),
            wait("set/render", 111, 2),
            wait("other", 112, 9),
            wait("set/render", 119, 1),
        ],
        gpu_work: vec![
            gpu_work("set/render", 90, 98, 7),
            gpu_work("set/render", 98, 105, 6),
            gpu_work("set/render", 106, 118, 11),
        ],
        values: vec![
            value("set/render", "pass building ms", 107, 1.5),
            value("set/render", "submission ms", 107, 3.0),
            value("set/render", "submission, recording commands ms", 107, 0.5),
            value("set/render", "frame program declarations", 107, 4.0),
            value("set/render", "submission, blocked on the GPU ms", 107, 0.25),
            value("set/render", "frame program ticks", 107, 8.0),
            value("set/render", "frame program ticks", 123, 10.0),
        ],
        frames_in_flight: vec![value("set/render", "frames in flight", 105, 2.0)],
    };

    let frames = rows.frames();
    let [first, second] = &frames[..] else {
        panic!("two frames are drawn: {frames:?}");
    };
    assert_eq!(first.node_path, "set/render");
    assert_eq!(first.host_ns, 110 * MS, "a frame is of when it ended");
    assert_eq!(first.frame_period_ms, None, "none is before it");
    assert_eq!(first.whole_frame_ms, Some(10.0));
    assert_eq!(first.cpu_wait_ms, Some(1.0));
    assert_eq!(first.blocked_in_its_submission_ms, Some(0.25));
    assert_eq!(first.frame_program_tick, Some(8));
    assert_eq!(first.cpu_ms_through_the_submit, Some(0.5));
    assert_eq!(first.frames_in_flight, Some(2));
    assert_eq!(first.frame_program_epoch, Some(4));
    assert_eq!(
        first.gpu_ms_of_each_frame_arrived().collect::<Vec<_>>(),
        [7.0, 6.0],
        "two frames finished on the GPU by the end of this one"
    );
    assert_eq!(first.submission, Span::new(103 * MS, 106 * MS));
    assert_eq!(first.submission_split.pass_building_ms, Some(1.5));
    assert_eq!(first.submission_split.recording_ms, Some(0.5));
    assert_eq!(first.submission_split.wire_ms, None);
    assert_eq!(first.submission_split.gpu_execution_ms, Some(7.0));

    assert_eq!(second.frame_period_ms, Some(16.0));
    assert_eq!(
        second.cpu_wait_ms,
        Some(3.0),
        "a wait after the frame before's passes counts for this one, and no other node's does"
    );
    assert_eq!(second.blocked_in_its_submission_ms, None);
    assert_eq!(second.frame_program_tick, Some(10));
    assert_eq!(second.gpu_ms, Some(11.0));
    assert_eq!(second.submission, None, "no value says how long it took");
}

#[test]
fn a_frame_that_raised_or_was_refused_is_no_frame_and_its_waits_are_the_next_one_s() {
    let rows = RowsOfARecording {
        blocks: [
            a_frame("render", 0, 0).to_vec(),
            a_frame("render", 20, 1).to_vec(),
            a_frame("render", 40, 0).to_vec(),
            vec![block("render", FRAME_BLOCK, 60, 1, 0)],
            a_frame("render", 80, 0).to_vec(),
        ]
        .concat(),
        waits: vec![wait("render", 23, 2), wait("render", 43, 1)],
        values: vec![
            value("render", TICKS_VALUE, 7, 1.0),
            value("render", TICKS_VALUE, 87, 4.0),
        ],
        ..RowsOfARecording::default()
    };
    let read: Vec<_> = rows
        .frames()
        .into_iter()
        .map(|frame| {
            (
                frame.frame_program_tick,
                frame.frame_period_ms,
                frame.cpu_wait_ms,
            )
        })
        .collect();
    assert_eq!(
        read,
        [(Some(1), None, Some(0.0)), (Some(4), Some(80.0), Some(3.0))]
    );
}

#[test]
fn a_version_whose_frames_are_drawn_and_not_counted_is_refused_as_too_old() {
    let mut rows = RowsOfARecording {
        blocks: a_frame("render", 0, 0).to_vec(),
        ..RowsOfARecording::default()
    };
    let refused = rows.refuse_frames_it_does_not_count().unwrap_err();
    assert!(refused.to_string().contains("too old"), "{refused}");

    rows.values = vec![value("render", TICKS_VALUE, 7, 1.0)];
    rows.refuse_frames_it_does_not_count().unwrap();
    RowsOfARecording::default()
        .refuse_frames_it_does_not_count()
        .expect("a project drawing nothing is not told its version is too old");
}

#[test]
fn two_scene_renders_frames_are_told_apart_in_the_order_they_ended() {
    let drawn = [("left", 0), ("right", 3), ("left", 16), ("right", 19)];
    let rows = RowsOfARecording {
        blocks: drawn
            .iter()
            .flat_map(|(node, began_ms)| a_frame(node, *began_ms, 0))
            .collect(),
        values: drawn
            .iter()
            .map(|(node, began_ms)| value(node, TICKS_VALUE, began_ms + 7, 1.0))
            .collect(),
        ..RowsOfARecording::default()
    };
    let read: Vec<_> = rows
        .frames()
        .into_iter()
        .map(|frame| (frame.node_path, frame.frame_period_ms))
        .collect();
    assert_eq!(
        read,
        [
            ("left".to_owned(), None),
            ("right".to_owned(), None),
            ("left".to_owned(), Some(16.0)),
            ("right".to_owned(), Some(16.0)),
        ]
    );
}

#[test]
fn an_inference_is_the_block_its_model_is_timed_as() {
    let rows = RowsOfARecording {
        blocks: vec![
            block("depth", "estimate depth", 5, 20, 0),
            block("depth", "load: Depth Anything small", 0, 4, 0),
            block("people", "segment body parts", 6, 10, 0),
            block("depth", "estimate depth", 30, 1, 1),
        ],
        ..RowsOfARecording::default()
    };
    let read: Vec<_> = rows
        .inferences()
        .into_iter()
        .map(|inference| (inference.model, inference.node_path, inference.ran))
        .collect();
    assert_eq!(
        read,
        [
            (
                "segment body parts".to_owned(),
                "people".to_owned(),
                Span::new(6 * MS, 16 * MS).unwrap()
            ),
            (
                "estimate depth".to_owned(),
                "depth".to_owned(),
                Span::new(5 * MS, 25 * MS).unwrap()
            ),
        ]
    );
}

#[test]
fn events_lost_where_no_frame_of_the_window_runs_do_not_refuse_it() {
    let window = MeasuredWindow::new(700 * MS, 1_500 * MS).unwrap();
    refuse_events_lost_in(&window, &[(0, 200 * MS), (1_500 * MS, 100 * MS)]).unwrap();
    for lost in [(1_400 * MS, 100 * MS), (600 * MS, 100 * MS)] {
        let refused = refuse_events_lost_in(&window, &[lost]).unwrap_err();
        assert!(refused.to_string().contains("lost events"), "{refused}");
    }
}

#[test]
fn a_recording_that_ended_before_its_window_did_is_refused() {
    let ended_after = |recorded_for_ms: u64| -> StopRecordingToolResult {
        serde_json::from_value(serde_json::json!({
            "recording_id": "main-1", "project_id": "show", "path": "/main-1.pftrace",
            "recorded_for_ms": recorded_for_ms, "events_recorded": 9, "events_lost": 0,
            "ended_because": "disk_nearly_full",
        }))
        .unwrap()
    };
    let window_ends_after = Duration::from_millis(1_500);
    refuse_a_recording_ended_before(window_ends_after, &ended_after(1_500)).unwrap();
    let refused =
        refuse_a_recording_ended_before(window_ends_after, &ended_after(1_499)).unwrap_err();
    assert!(refused.to_string().contains("1499 ms"), "{refused}");
}

#[test]
fn an_answer_s_rows_are_read_by_their_columns_order() {
    let answered: RowsAnswered<ReportedValue> = serde_json::from_str(
        r#"{"columns":["a","b","c","d"],"rows":[["render","triangles",5,12],["render","submission ms",6,0.5]],"more":false}"#,
    )
    .unwrap();
    assert_eq!(answered.rows[0].value, 12.0);
    assert_eq!(answered.rows[1].at_ns, 6);
    assert!(!answered.more);
}
