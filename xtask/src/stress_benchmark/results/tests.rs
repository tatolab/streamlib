// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::measurement::{FrameProgramEpochs, SceneRenderMeasurement};

fn spread(median_ms: f64, p99_ms: f64) -> Spread {
    Spread {
        median_ms,
        p99_ms,
        worst_ms: p99_ms + 1.0,
    }
}

fn scene_render(
    scene_render: usize,
    frame_program: Option<FrameProgramEpochs>,
) -> SceneRenderMeasurement {
    SceneRenderMeasurement {
        scene_render,
        frames: 624,
        frame_period: spread(16.02, 17.18),
        gaps: 1,
        gap_threshold_ms: 24.0,
        cpu_wait: spread(6.26, 6.41),
        cpu_through_the_submit: spread(0.5, 5.3),
        whole_frame: spread(10.33, 12.0),
        gpu_time: spread(6.18, 6.3),
        cpu_wait_over_gpu_time: Some(6.26 / 6.18),
        frame_program,
        submission_split: Vec::new(),
    }
}

fn measured(
    stress_project: &str,
    scene_renders: Vec<SceneRenderMeasurement>,
) -> StressProjectMeasurement {
    StressProjectMeasurement {
        stress_project: stress_project.to_owned(),
        device: Some("NVIDIA GeForce RTX 3090".to_owned()),
        measured_seconds: 10.0,
        scene_renders,
        scene_render_gpu_busy_share: 0.386,
        frames_in_flight: 1,
        inference_overlap: Vec::new(),
    }
}

fn results() -> StressBenchmarkResults {
    let mut results = StressBenchmarkResults::new(MeasuredOn {
        commit: Some("79078b172".to_owned()),
        uncommitted_changes: false,
        build_profile: Some(RuntimeUnitBuildProfile::Release),
        device: Some("NVIDIA GeForce RTX 3090".to_owned()),
        driver: Some("580.95.05".to_owned()),
    });
    results.stress_projects.insert(
        "virtual-set-1080p".to_owned(),
        StressProjectOutcome::Measured(measured(
            "virtual-set-1080p",
            vec![scene_render(
                1,
                Some(FrameProgramEpochs {
                    first_epoch: 2,
                    last_epoch: 2,
                    rises: 0,
                    frames: 624,
                }),
            )],
        )),
    );
    results.stress_projects.insert(
        "two-scene-renders".to_owned(),
        StressProjectOutcome::Measured(measured(
            "two-scene-renders",
            vec![scene_render(1, None), scene_render(2, None)],
        )),
    );
    results.stress_projects.insert(
        "virtual-set-4k".to_owned(),
        StressProjectOutcome::Failed {
            why: "a node cannot start before every Scene Render draws: scene_render: ImportError"
                .to_owned(),
        },
    );
    results
}

/// Mental-revert: the layout the committed baseline has, an array of measurements each keyed
/// by its Scene Renders' run ids, names no commit, profile or driver to compare like with like.
#[test]
fn the_results_record_what_they_were_measured_on_and_key_each_stress_project_by_name() {
    let written: serde_json::Value = serde_json::to_value(results()).unwrap();
    assert_eq!(written["schema_version"], 2);
    assert_eq!(written["commit"], "79078b172");
    assert_eq!(written["uncommitted_changes"], false);
    assert_eq!(written["build_profile"], "release");
    assert_eq!(written["driver"], "580.95.05");
    assert_eq!(written["device"], "NVIDIA GeForce RTX 3090");
    let two = &written["stress_projects"]["two-scene-renders"];
    assert_eq!(two["outcome"], "measured");
    assert_eq!(two["scene_renders"][1]["scene_render"], 2);
    assert_eq!(
        written["stress_projects"]["virtual-set-4k"],
        serde_json::json!({
            "outcome": "failed",
            "why": "a node cannot start before every Scene Render draws: scene_render: ImportError",
        })
    );
    assert_eq!(results().failed(), ["virtual-set-4k"]);
}

#[test]
fn the_markdown_summary_has_a_row_for_each_scene_render_and_names_each_failure() {
    let summary = results().markdown_summary();
    assert!(summary.contains("79078b172"), "{summary}");
    assert!(summary.contains("release"), "{summary}");
    assert!(summary.contains("580.95.05"), "{summary}");
    let rows: Vec<&str> = summary
        .lines()
        .filter(|line| line.starts_with("| ") && !line.starts_with("| stress project"))
        .collect();
    assert_eq!(
        rows,
        [
            "| two-scene-renders | 1 | 624 | 16.02 / 17.18 | 6.26 / 6.41 | 1.013 | 10.33 | 6.18 | 1 | 39% | – |",
            "| two-scene-renders | 2 | 624 | 16.02 / 17.18 | 6.26 / 6.41 | 1.013 | 10.33 | 6.18 | 1 | 39% | – |",
            "| virtual-set-1080p | 1 | 624 | 16.02 / 17.18 | 6.26 / 6.41 | 1.013 | 10.33 | 6.18 | 1 | 39% | 2 → 2, 0 rises |",
        ],
        "{summary}"
    );
    assert!(
        summary.contains("**virtual-set-4k** failed: a node cannot start"),
        "{summary}"
    );
}

#[test]
fn a_build_of_a_debug_unit_is_called_out_in_the_summary() {
    let mut results = results();
    results.measured_on.build_profile = Some(RuntimeUnitBuildProfile::Debug);
    let summary = results.markdown_summary();
    assert!(summary.contains("not comparable"), "{summary}");
    results.measured_on.build_profile = None;
    assert!(results.markdown_summary().contains("not comparable"));
}

#[test]
fn the_driver_version_is_the_first_gpu_s_that_nvidia_smi_prints() {
    assert_eq!(
        driver_version_in("580.95.05\n580.95.05\n").as_deref(),
        Some("580.95.05")
    );
    assert_eq!(driver_version_in("\n"), None);
    assert_eq!(driver_version_in(""), None);
}
