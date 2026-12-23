// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::records::{MeasuredWindow, SubmissionSplit};

const MS: u64 = 1_000_000;

fn submission_of(scene_render: &str, began_ms: u64, ended_ms: u64) -> FrameRecord {
    FrameRecord {
        node_run_id: scene_render.to_owned(),
        host_ns: 10 * MS,
        frame_period_ms: Some(16.0),
        whole_frame_ms: Some(15.0),
        cpu_ms_through_the_submit: Some(0.5),
        cpu_wait_ms: Some(6.0),
        blocked_in_its_submission_ms: Some(6.0),
        submit_to_answer_ms: Some(6.0),
        frames_in_flight: None,
        frame_program_tick: None,
        gpu_ms: Some(6.0),
        gpu_ms_of_the_frames_before_the_latest: Vec::new(),
        submission_split: SubmissionSplit::default(),
        submission: Span::new(began_ms * MS, ended_ms * MS),
        frame_program_epoch: None,
    }
}

fn inference(model: &str, began_ms: u64, ended_ms: u64) -> InferenceRecord {
    inference_of_node(model, "D1", began_ms, ended_ms)
}

fn inference_of_node(model: &str, node: &str, began_ms: u64, ended_ms: u64) -> InferenceRecord {
    InferenceRecord {
        model: model.to_owned(),
        node_run_id: node.to_owned(),
        host_ns: 10 * MS,
        ran: Span::new(began_ms * MS, ended_ms * MS).unwrap(),
    }
}

#[test]
fn each_model_s_inference_is_laid_against_every_submission_it_ran_during() {
    let frames = [
        submission_of("R", 0, 10),
        submission_of("R", 16, 26),
        submission_of("R", 32, 42),
    ];
    let inferences = [
        // Over the first submission's last 5 ms and the gap after it.
        inference("estimate depth", 5, 14),
        // Wholly inside the third submission.
        inference("estimate depth", 34, 38),
        // Between submissions.
        inference("segment body parts", 27, 31),
    ];

    let overlaps = inference_overlaps(
        &frames.iter().collect::<Vec<_>>(),
        &inferences.iter().collect::<Vec<_>>(),
        &NodePlaces::of(&frames, &inferences),
    )
    .unwrap();

    let depth = &overlaps[0];
    assert_eq!(
        (depth.model.as_str(), depth.scene_render),
        ("estimate depth", 1)
    );
    assert_eq!((depth.inferences, depth.submissions), (2, 3));
    assert_eq!(depth.submissions_overlapped, 2);
    let overlapped = depth.overlap_per_overlapped_submission.unwrap();
    assert_eq!((overlapped.median_ms, overlapped.worst_ms), (4.0, 5.0));
    assert!((depth.share_of_inference_time_overlapping - 9.0 / 13.0).abs() < 1e-12);
    let segmentation = &overlaps[1];
    assert_eq!(segmentation.submissions_overlapped, 0);
    assert_eq!(segmentation.overlap_per_overlapped_submission, None);
    assert_eq!(segmentation.share_of_inference_time_overlapping, 0.0);
}

#[test]
fn two_scene_renders_submitting_at_once_are_each_laid_against_on_their_own() {
    let frames = [submission_of("A", 0, 10), submission_of("B", 0, 10)];
    let inferences = [inference("estimate depth", 0, 10)];

    let overlaps = inference_overlaps(
        &frames.iter().collect::<Vec<_>>(),
        &inferences.iter().collect::<Vec<_>>(),
        &NodePlaces::of(&frames, &inferences),
    )
    .unwrap();

    assert_eq!(overlaps.len(), 2, "one overlap for each Scene Render");
    for overlap in &overlaps {
        assert_eq!(
            overlap.share_of_inference_time_overlapping, 1.0,
            "{}: a share never counts another Scene Render's submissions",
            overlap.scene_render
        );
    }
}

#[test]
fn the_trace_lays_each_scene_render_and_model_on_a_row_of_its_own_from_the_first_span() {
    let frames = [submission_of("R", 10, 20)];
    let depth = inference("estimate depth", 12, 30);
    let places = NodePlaces::of(&frames, std::slice::from_ref(&depth));
    let trace = chrome_trace(&frames.iter().collect::<Vec<_>>(), &[&depth], &places);
    let spans: Vec<(&str, f64, f64)> = trace["traceEvents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["ph"] == "X")
        .map(|event| {
            (
                event["name"].as_str().unwrap(),
                event["ts"].as_f64().unwrap(),
                event["dur"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        spans,
        [
            ("Scene Render 1", 0.0, 10_000.0),
            ("estimate depth 1", 2_000.0, 18_000.0)
        ]
    );
}

#[test]
fn two_nodes_of_one_model_are_laid_against_the_submissions_apart() {
    let frames = [submission_of("R", 0, 10)];
    let inferences = [
        inference_of_node("estimate depth", "D1", 0, 10),
        inference_of_node("estimate depth", "D2", 20, 30),
    ];

    let overlaps = inference_overlaps(
        &frames.iter().collect::<Vec<_>>(),
        &inferences.iter().collect::<Vec<_>>(),
        &NodePlaces::of(&frames, &inferences),
    )
    .unwrap();

    let by_node: Vec<(usize, usize, f64)> = overlaps
        .iter()
        .map(|overlap| {
            (
                overlap.model_node,
                overlap.inferences,
                overlap.share_of_inference_time_overlapping,
            )
        })
        .collect();
    assert_eq!(by_node, [(1, 1, 1.0), (2, 1, 0.0)]);
    let trace = chrome_trace(
        &frames.iter().collect::<Vec<_>>(),
        &inferences.iter().collect::<Vec<_>>(),
        &NodePlaces::of(&frames, &inferences),
    );
    let rows: Vec<&str> = trace["traceEvents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["ph"] == "M")
        .map(|event| event["args"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        rows,
        ["Scene Render 1", "estimate depth 1", "estimate depth 2"]
    );
}

#[test]
fn the_windows_inferences_are_those_logged_in_it_and_those_that_ran_during_its_submissions() {
    let window = MeasuredWindow::new(0, 200 * MS).unwrap();
    let frames = [submission_of("R", 0, 10), submission_of("R", 100, 110)];
    let at = |host_ms: u64, inference: InferenceRecord| InferenceRecord {
        host_ns: host_ms * MS,
        ..inference
    };
    let inferences = [
        at(15, inference_of_node("estimate depth", "D1", 5, 15)),
        // Ran in the window and never during a submission: still the window's.
        at(50, inference_of_node("estimate depth", "D1", 40, 50)),
        at(50, inference_of_node("estimate depth", "D2", 40, 50)),
        // Logged after the window ended, yet ran during its last submission.
        at(900, inference_of_node("estimate depth", "D1", 105, 150)),
        // Logged after the window and never during a submission.
        at(900, inference_of_node("estimate depth", "D1", 300, 310)),
    ];
    let frames: Vec<&FrameRecord> = frames.iter().collect();

    let taken = inferences_of_the_window(&window, &frames, &inferences);
    assert_eq!(taken.len(), 4, "{taken:?}");

    let places = NodePlaces::of(&[], &inferences);
    let overlaps = inference_overlaps(&frames, &taken, &places).unwrap();
    let by_node: Vec<(usize, usize, f64)> = overlaps
        .iter()
        .map(|overlap| {
            (
                overlap.model_node,
                overlap.inferences,
                overlap.share_of_inference_time_overlapping,
            )
        })
        .collect();
    assert_eq!(by_node, [(1, 3, 10.0 / 65.0), (2, 1, 0.0)]);
}

/// An overlap and a trace row name each Scene Render and each model node by its place, as the
/// Scene Render headings do, never by a run id that differs on every run.
///
/// Mental-revert: labeled by run id, the overlap says "beside Scene Render Pq7…" under the
/// headings "Scene Render 1" and "Scene Render 2".
#[test]
fn overlaps_and_trace_rows_name_nodes_by_their_place_of_the_whole_run() {
    let mut early = inference_of_node("estimate depth", "Pzzz", 0, 1);
    early.host_ns = MS;
    let frames = [
        FrameRecord {
            host_ns: MS,
            ..submission_of("Pyyy", 0, 1)
        },
        submission_of("Pxxx", 100, 110),
        submission_of("Pyyy", 100, 110),
    ];
    let inferences = [
        early,
        inference_of_node("estimate depth", "Pzzz", 100, 110),
        inference_of_node("estimate depth", "Paaa", 100, 105),
    ];
    let places = NodePlaces::of(&frames, &inferences);
    let in_the_window: Vec<&FrameRecord> = frames[1..].iter().collect();
    let inferences_in_the_window: Vec<&InferenceRecord> = inferences[1..].iter().collect();

    let overlaps = inference_overlaps(&in_the_window, &inferences_in_the_window, &places).unwrap();
    let named: Vec<(usize, usize)> = overlaps
        .iter()
        .map(|overlap| (overlap.model_node, overlap.scene_render))
        .collect();
    assert_eq!(named, [(1, 1), (1, 2), (2, 1), (2, 2)]);
    let trace = chrome_trace(&in_the_window, &inferences_in_the_window, &places);
    let rows: Vec<&str> = trace["traceEvents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["ph"] == "M")
        .map(|event| event["args"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        rows,
        [
            "Scene Render 1",
            "Scene Render 2",
            "estimate depth 1",
            "estimate depth 2"
        ]
    );
    let written = serde_json::to_string(&overlaps).unwrap();
    assert!(
        !written.contains("Pzzz") && !written.contains("Pyyy"),
        "{written}"
    );
}
