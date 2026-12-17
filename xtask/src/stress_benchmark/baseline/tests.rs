// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::measurement::{SceneRenderMeasurement, Spread};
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
            vec!["chrome (pid 7) at 30% GPU utilization".to_owned()]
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

/// Mental-revert: a baseline of one run carries that run's noise into every comparison; one
/// run on a shared GPU marks the stress project shared; and one stress project measured only
/// on a shared GPU marks every other stress project shared too.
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
    assert!(
        !baseline.stress_projects["virtual-set-1080p"].gpu_shared,
        "the runs on an idle GPU are read, so the baseline is of an idle GPU"
    );
    let metrics = baseline.stress_projects["virtual-set-1080p"].scene_renders[0];
    assert_eq!(metrics.frames, 622.5);
    assert_eq!(metrics.cpu_wait_median_ms, 6.25);
    assert_eq!(metrics.cpu_off_the_wait_median_ms, Some(3.75));

    let one_project_every_run_shared = BTreeMap::from([
        (
            "virtual-set-1080p".to_owned(),
            vec![measured(vec![render(1, 620, 6.0)], true)],
        ),
        (
            "virtual-set-4k".to_owned(),
            vec![measured(vec![render(1, 340, 24.0)], false)],
        ),
    ]);
    let baseline = Baseline::of_runs(capture(), &one_project_every_run_shared).unwrap();
    assert!(baseline.stress_projects["virtual-set-1080p"].gpu_shared);
    assert!(
        !baseline.stress_projects["virtual-set-4k"].gpu_shared,
        "another stress project's shared runs say nothing of this one's"
    );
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

/// Every committed baseline reads in the layout the gate reads and names only stress projects
/// that exist.
///
/// Mental-revert: the first baseline's layout, an array keyed by run ids, is refused by the gate
/// on every pull request.
#[test]
fn every_committed_baseline_reads_and_names_only_stress_projects_that_exist() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let directory = repository_root.join(crate::stress_benchmark::STRESS_PROJECTS_DIRECTORY);
    let every_one = crate::stress_benchmark::every_stress_project(&repository_root).unwrap();
    let mut read = Vec::new();
    for entry in std::fs::read_dir(&directory).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.starts_with("rig-baseline-") && name.ends_with(".json")) {
            continue;
        }
        let baseline = Baseline::read(&path).unwrap_or_else(|refused| panic!("{refused:#}"));
        for stress_project in baseline.stress_projects.keys() {
            assert!(
                every_one.contains(stress_project),
                "{name} names {stress_project}, which is not a stress project"
            );
        }
        read.push(name);
    }
    read.sort();
    assert_eq!(
        read,
        [
            "rig-baseline-before-milestone-2.json",
            "rig-baseline-before-the-retained-frame-program.json",
            "rig-baseline-of-main.json"
        ]
    );
}

/// The baseline's layout is versioned on its own, apart from the results'.
///
/// Mental-revert: a results layout change bumps the one shared version and refuses every
/// committed baseline, or a baseline change slips past a reader of the old layout.
#[test]
fn baselines_and_results_each_carry_their_own_schema_version() {
    assert_eq!(BASELINE_SCHEMA_VERSION, 4);
    assert_eq!(crate::stress_benchmark::results::RESULTS_SCHEMA_VERSION, 3);
    let runs = BTreeMap::from([(
        "virtual-set-1080p".to_owned(),
        vec![measured(vec![render(1, 620, 6.0)], false)],
    )]);
    let baseline = Baseline::of_runs(capture(), &runs).unwrap();
    assert_eq!(baseline.schema_version, BASELINE_SCHEMA_VERSION);
    assert_eq!(baseline.measured_seconds, 10.0, "the runs' window");
}
