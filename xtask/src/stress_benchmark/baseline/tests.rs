// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::measurement::Spread;
use crate::stress_benchmark::pacing::StressPacing;

pub(crate) fn spread(median_ms: f64, p99_ms: f64) -> Spread {
    Spread {
        median_ms,
        p99_ms,
        worst_ms: p99_ms + 1.0,
    }
}

pub(crate) fn render(
    scene_render: usize,
    frames: usize,
    cpu_wait_ms: f64,
) -> SceneRenderMeasurement {
    SceneRenderMeasurement {
        scene_render,
        frames,
        frame_period: spread(16.0, 17.0),
        gaps: Some(0),
        gap_threshold_ms: Some(24.0),
        cpu_wait: spread(cpu_wait_ms, cpu_wait_ms + 1.0),
        cpu_through_the_submit: spread(0.5, 1.0),
        whole_frame: spread(10.0, 12.0),
        cpu_off_the_wait: spread(10.0 - cpu_wait_ms, 6.0),
        gpu_time: spread(6.0, 6.5),
        cpu_wait_over_gpu_time: Some(cpu_wait_ms / 6.0),
        frame_program: None,
        submission_split: Vec::new(),
    }
}

pub(crate) fn measured(
    renders: Vec<SceneRenderMeasurement>,
    shared: bool,
) -> StressProjectMeasurement {
    StressProjectMeasurement {
        stress_project: "virtual-set-1080p".to_owned(),
        pacing: StressPacing::Paced,
        device: Some("NVIDIA GeForce RTX 3090".to_owned()),
        measured_seconds: 10.0,
        scene_renders: renders,
        scene_render_gpu_busy_share: 0.38,
        frames_in_flight: 1,
        inference_overlap: Vec::new(),
        gpu_shared_with: if shared {
            vec!["chrome (pid 7) on 30% of the GPU's SMs".to_owned()]
        } else {
            Vec::new()
        },
    }
}

fn capture() -> BaselineCapture<'static> {
    BaselineCapture {
        label: "main",
        reason: "the gate's first baseline",
        captured_at_commit: Some("4f1b2c789".to_owned()),
        captured_on: Some("2026-12-16".to_owned()),
        device: Some("NVIDIA GeForce RTX 3090".to_owned()),
        driver: Some("595.112.07".to_owned()),
        build_profile: Some(RuntimeUnitBuildProfile::Release),
    }
}

/// Mental-revert: a baseline of one run carries that run's noise into every comparison.
#[test]
fn a_baseline_holds_each_scene_render_s_medians_over_its_runs() {
    let runs = BTreeMap::from([(
        "virtual-set-1080p".to_owned(),
        vec![
            measured(vec![render(1, 620, 6.0)], false),
            measured(vec![render(1, 624, 9.0)], true),
            measured(vec![render(1, 625, 6.5)], false),
        ],
    )]);
    let baseline = Baseline::of_runs(capture(), &runs).unwrap();
    assert_eq!(baseline.runs, 3);
    assert!(baseline.gpu_shared, "one run was on a shared GPU");
    let metrics = baseline.stress_projects["virtual-set-1080p"].scene_renders[0];
    assert_eq!(metrics.frames, 624.0);
    assert_eq!(metrics.cpu_wait_median_ms, 6.5);
    assert_eq!(metrics.cpu_off_the_wait_median_ms, Some(3.5));
}

#[test]
fn a_median_of_an_even_count_is_the_mean_of_the_middle_two() {
    assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
    assert_eq!(median(Vec::new()), None);
}

/// Mental-revert: a baseline read whatever its version compares fields of another meaning.
#[test]
fn a_baseline_is_written_and_read_back_and_refused_for_another_version_or_no_reason() {
    let runs = BTreeMap::from([(
        "virtual-set-1080p".to_owned(),
        vec![measured(vec![render(1, 620, 6.0)], false)],
    )]);
    let baseline = Baseline::of_runs(capture(), &runs).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("baseline.json");
    std::fs::write(&path, serde_json::to_string_pretty(&baseline).unwrap()).unwrap();
    assert_eq!(Baseline::read(&path).unwrap(), baseline);

    let mut other_version = serde_json::to_value(&baseline).unwrap();
    other_version["schema_version"] = 1.into();
    std::fs::write(&path, other_version.to_string()).unwrap();
    assert!(format!("{:#}", Baseline::read(&path).unwrap_err()).contains("schema version 1"),);

    let mut no_reason = serde_json::to_value(&baseline).unwrap();
    no_reason["reason"] = " ".into();
    std::fs::write(&path, no_reason.to_string()).unwrap();
    assert!(format!("{:#}", Baseline::read(&path).unwrap_err()).contains("no reason"));
}

/// Mental-revert: a missing epoch read as a re-declaration fails every scene of a build whose
/// records name none.
#[test]
fn a_program_re_declared_on_most_frames_is_caught_and_missing_epochs_pass() {
    let epochs = |rises, frames| FrameProgramEpochs {
        first_epoch: 1,
        last_epoch: 1 + rises as u64,
        rises,
        frames,
    };
    assert_eq!(
        redeclared_on_most_frames(Some(&epochs(1148, 1148))),
        Some(true)
    );
    assert_eq!(
        redeclared_on_most_frames(Some(&epochs(301, 600))),
        Some(true)
    );
    assert_eq!(
        redeclared_on_most_frames(Some(&epochs(300, 600))),
        Some(false)
    );
    assert_eq!(
        redeclared_on_most_frames(Some(&epochs(1, 600))),
        Some(false)
    );
    assert_eq!(redeclared_on_most_frames(None), None);
}
