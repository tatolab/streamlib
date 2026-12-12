// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const MS: u64 = 1_000_000;

fn frame(node: &str, host_ms: u64, period_ms: f64, gpu_ms: f64) -> FrameRecord {
    FrameRecord {
        node_run_id: node.to_owned(),
        host_ns: host_ms * MS,
        frame_period_ms: Some(period_ms),
        whole_frame_ms: Some(period_ms - 1.0),
        cpu_ms_through_the_submit: Some(2.0),
        gpu_wait_ms: Some(gpu_ms + 0.5),
        gpu_ms: Some(gpu_ms),
    }
}

#[test]
fn a_frame_record_is_read_from_its_project_log_line() {
    let line = r#"{"schema_version":3,"host_ts":1797049217765069428,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{"cpu_ms_through_the_submit":3.0,"frame_period_ms":16.5,"gpu_ms":8.0,"gpu_wait_ms":9.0,"whole_frame_ms":15.0}}"#;
    let record = FrameRecord::from_log_line(line).unwrap().unwrap();
    assert_eq!(record.node_run_id, "P1");
    assert_eq!(record.host_ns, 1_797_049_217_765_069_428);
    assert_eq!(record.frame_period_ms, Some(16.5));
    assert_eq!(record.gpu_wait_ms, Some(9.0));
    assert_eq!(record.gpu_ms, Some(8.0));
}

#[test]
fn a_node_s_first_frame_has_no_period_and_other_records_are_not_frames() {
    let first = r#"{"host_ts":1,"message":"Scene Render drew a frame","node_run_id":"P1","attrs":{"whole_frame_ms":3055.9}}"#;
    assert_eq!(
        FrameRecord::from_log_line(first)
            .unwrap()
            .unwrap()
            .frame_period_ms,
        None
    );
    let other = r#"{"host_ts":1,"message":"a stream started","attrs":{}}"#;
    assert_eq!(FrameRecord::from_log_line(other).unwrap(), None);
}

#[test]
fn the_window_s_frame_periods_gaps_and_gpu_share_are_measured_per_scene_render() {
    let mut records = vec![frame("A", 50, 900.0, 5.0)];
    for index in 0..100u64 {
        let period = if index % 25 == 0 { 40.0 } else { 16.0 };
        records.push(frame("A", 1_000 + index * 16, period, 8.0));
        records.push(frame("B", 1_000 + index * 16, 16.0, 4.0));
    }
    records.push(frame("A", 5_000, 999.0, 5.0));

    let measured =
        StressStreamMeasurement::of("a stress", None, &records, 1_000 * MS, 2_600 * MS, 2).unwrap();

    assert_eq!(measured.scene_renders.len(), 2);
    let a = &measured.scene_renders[0];
    assert_eq!(a.frames, 100, "the records outside the window are left out");
    assert_eq!(a.frame_period.median_ms, 16.0);
    assert_eq!(a.frame_period.worst_ms, 40.0);
    assert_eq!(a.gaps, 4, "periods over 1.5 intervals, 24 ms");
    assert_eq!(a.cpu_wait.median_ms, 8.5);
    assert_eq!(measured.scene_renders[1].gaps, 0);
    let gpu_ms_in_the_window = 100.0 * 8.0 + 100.0 * 4.0;
    assert!((measured.scene_render_gpu_busy_share - gpu_ms_in_the_window / 1_600.0).abs() < 1e-12);
    assert_eq!(measured.frames_in_flight, 1);
}

#[test]
fn a_scene_render_that_stopped_drawing_before_the_window_ended_has_a_gap_to_its_end() {
    let records: Vec<FrameRecord> = (0..10)
        .map(|index| frame("A", 10 + index * 16, 16.0, 8.0))
        .collect();
    let measured = StressStreamMeasurement::of("a stress", None, &records, 0, 500 * MS, 1).unwrap();
    let a = &measured.scene_renders[0];
    assert_eq!(
        a.gaps, 1,
        "its last frame at 154 ms leaves 346 ms to the window's end"
    );
    assert_eq!(a.frame_period.worst_ms, 346.0);
}

#[test]
fn a_scene_render_that_drew_nothing_in_the_window_is_refused_by_count() {
    let records = vec![frame("A", 10, 16.0, 8.0), frame("A", 26, 16.0, 8.0)];
    let refusal = StressStreamMeasurement::of("a stress", None, &records, 0, 100 * MS, 2)
        .unwrap_err()
        .to_string();
    assert!(
        refusal.contains("1 of the stream's 2 Scene Render(s)"),
        "{refusal}"
    );
}
