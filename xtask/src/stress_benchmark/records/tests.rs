// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_frame_record_is_read_from_its_project_log_line_split_and_submission_included() {
    let line = r#"{"schema_version":3,"host_ts":1797049217765069428,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{"cpu_ms_through_the_submit":3.0,"frame_period_ms":16.5,"gpu_ms":8.0,"gpu_ms_of_the_frames_before_the_latest":[7.0,7.5],"gpu_wait_ms":9.0,"host_waits_on_gpu_work_ms":9.25,"host_waits_on_gpu_work_in_the_submission_ms":8.75,"frames_in_flight":2,"frame_program_tick":7,"whole_frame_ms":15.0,"pass_building_ms":2.5,"wire_ms":1.5,"parent_decode_ms":0.75,"binding_resolution_ms":0.625,"recording_ms":0.375,"queue_wait_ms":0.125,"gpu_execution_ms":8.5,"parent_other_ms":0.0625,"submission_began_ns":100,"submission_ended_ns":160}}"#;
    let record = FrameRecord::from_log_line(line).unwrap().unwrap();
    assert_eq!(record.node_run_id, "P1");
    assert_eq!(record.host_ns, 1_797_049_217_765_069_428);
    assert_eq!(record.frame_period_ms, Some(16.5));
    assert_eq!(
        record.cpu_wait_ms,
        Some(9.25),
        "every wait counts, not only the submission's"
    );
    assert_eq!(record.blocked_in_its_submission_ms, Some(8.75));
    assert_eq!(record.submit_to_answer_ms, Some(9.0));
    assert_eq!(
        record.gpu_ms_of_each_frame_arrived().collect::<Vec<_>>(),
        [7.0, 7.5, 8.0]
    );
    assert_eq!(record.frames_in_flight, Some(2));
    assert_eq!(record.frame_program_tick, Some(7));
    assert_eq!(
        record.submission_split,
        SubmissionSplit {
            pass_building_ms: Some(2.5),
            wire_ms: Some(1.5),
            parent_decode_ms: Some(0.75),
            binding_resolution_ms: Some(0.625),
            recording_ms: Some(0.375),
            queue_wait_ms: Some(0.125),
            gpu_execution_ms: Some(8.5),
            parent_other_ms: Some(0.0625),
        }
    );
    assert_eq!(record.submission, Span::new(100, 160));
}

#[test]
fn a_node_s_first_frame_has_no_period_and_other_records_are_not_frames() {
    let first = r#"{"host_ts":1,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{"whole_frame_ms":3055.9}}"#;
    let record = FrameRecord::from_log_line(first).unwrap().unwrap();
    assert_eq!(record.frame_period_ms, None);
    assert_eq!(record.gpu_ms_of_each_frame_arrived().count(), 0);
    assert_eq!(record.submission_split, SubmissionSplit::default());
    let other = r#"{"host_ts":1,"message":"a project started","attrs":{}}"#;
    assert_eq!(FrameRecord::from_log_line(other).unwrap(), None);
}

#[test]
fn a_submission_with_one_end_or_its_ends_out_of_order_is_left_out() {
    for attrs in [
        r#"{"submission_began_ns":100}"#,
        r#"{"submission_began_ns":160,"submission_ended_ns":100}"#,
    ] {
        let line = format!(
            r#"{{"host_ts":1,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{attrs}}}"#
        );
        assert_eq!(
            FrameRecord::from_log_line(&line)
                .unwrap()
                .unwrap()
                .submission,
            None,
            "{attrs}"
        );
    }
}

#[test]
fn an_inference_record_is_read_and_one_whose_end_comes_first_is_not() {
    let line = r#"{"host_ts":7,"message":"A model ran on a frame","node_run_id":"D1","attrs":{"model":"estimate depth","began_ns":100,"ended_ns":250}}"#;
    assert_eq!(
        InferenceRecord::from_log_line(line).unwrap(),
        Some(InferenceRecord {
            model: "estimate depth".to_owned(),
            node_run_id: "D1".to_owned(),
            host_ns: 7,
            ran: Span::new(100, 250).unwrap(),
        })
    );
    let backwards = r#"{"host_ts":7,"message":"A model ran on a frame","node_run_id":"D1","attrs":{"model":"estimate depth","began_ns":250,"ended_ns":100}}"#;
    assert_eq!(InferenceRecord::from_log_line(backwards).unwrap(), None);
    let of_no_node = r#"{"host_ts":7,"message":"A model ran on a frame","attrs":{"model":"estimate depth","began_ns":100,"ended_ns":250}}"#;
    assert_eq!(InferenceRecord::from_log_line(of_no_node).unwrap(), None);
    let frame = r#"{"host_ts":7,"message":"Scene Render drew a frame","attrs":{}}"#;
    assert_eq!(InferenceRecord::from_log_line(frame).unwrap(), None);
}

#[test]
fn two_spans_share_the_time_both_hold() {
    let span = |began, ended| Span::new(began, ended).unwrap();
    assert_eq!(span(0, 10).overlap_ns(&span(5, 14)), 5);
    assert_eq!(span(0, 10).overlap_ns(&span(12, 14)), 0);
    assert_eq!(span(0, 10).overlap_ns(&span(2, 4)), 2);
    assert_eq!(span(3, 9).duration_ns(), 6);
}

#[test]
fn the_window_selects_the_records_taken_in_it_and_refuses_being_empty() {
    let at = |host_ns| InferenceRecord {
        model: "m".to_owned(),
        node_run_id: "M1".to_owned(),
        host_ns,
        ran: Span::new(0, 1).unwrap(),
    };
    let records = [at(5), at(10), at(19), at(20)];
    let window = MeasuredWindow::new(10, 20).unwrap();
    let selected: Vec<u64> = window
        .select(&records)
        .iter()
        .map(|record| record.host_ns)
        .collect();
    assert_eq!(selected, [10, 19]);
    assert!(MeasuredWindow::new(20, 20).is_err());
}

#[test]
fn a_frame_record_carries_its_frame_program_epoch_when_it_names_one() {
    let with_an_epoch = r#"{"host_ts":1,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{"whole_frame_ms":10.0,"frame_program_epoch":2}}"#;
    assert_eq!(
        FrameRecord::from_log_line(with_an_epoch)
            .unwrap()
            .unwrap()
            .frame_program_epoch,
        Some(2)
    );
    let without_one = r#"{"host_ts":1,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{"whole_frame_ms":10.0}}"#;
    assert_eq!(
        FrameRecord::from_log_line(without_one)
            .unwrap()
            .unwrap()
            .frame_program_epoch,
        None
    );
}
