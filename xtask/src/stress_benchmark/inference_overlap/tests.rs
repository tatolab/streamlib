// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::records::SubmissionSplit;

const MS: u64 = 1_000_000;

fn submission_of(scene_render: &str, began_ms: u64, ended_ms: u64) -> FrameRecord {
    FrameRecord {
        node_run_id: scene_render.to_owned(),
        host_ns: 10 * MS,
        frame_period_ms: Some(16.0),
        whole_frame_ms: Some(15.0),
        cpu_ms_through_the_submit: Some(0.5),
        gpu_wait_ms: Some(6.0),
        gpu_ms: Some(6.0),
        submission_split: SubmissionSplit::default(),
        submission: Span::new(began_ms * MS, ended_ms * MS),
    }
}

fn inference(model: &str, began_ms: u64, ended_ms: u64) -> InferenceRecord {
    InferenceRecord {
        model: model.to_owned(),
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
    )
    .unwrap();

    let depth = &overlaps[0];
    assert_eq!(
        (depth.model.as_str(), depth.scene_render.as_str()),
        ("estimate depth", "R")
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
    let trace = chrome_trace(&frames.iter().collect::<Vec<_>>(), &[&depth]);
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
            ("Scene Render R", 0.0, 10_000.0),
            ("estimate depth", 2_000.0, 18_000.0)
        ]
    );
}
