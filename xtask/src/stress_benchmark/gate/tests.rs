// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use super::*;
use crate::build_runtime::RuntimeUnitBuildProfile;
use crate::stress_benchmark::RESULTS_SUMMARY_FILE_NAME;
use crate::stress_benchmark::baseline::BASELINE_SCHEMA_VERSION;
use crate::stress_benchmark::baseline::BaselineStressProject;
use crate::stress_benchmark::baseline::tests::{measured, render};
use crate::stress_benchmark::results::MeasuredOn;
use crate::stress_benchmark::speed_gate_metric::GatedMetrics;
use crate::stress_benchmark::stress_set::StressSetEntry;

const ONE_RUN: StressBenchmarkRunPlan = StressBenchmarkRunPlan {
    runs: 1,
    unpaced: false,
    reruns_of_a_gated_failure: 2,
};

/// A job canceled or timed out partway keeps what it measured.
///
/// Mental-revert: writing the results once every stress project has run leaves none behind a
/// run cut short.
#[test]
fn the_results_are_written_as_each_stress_project_ends() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = StressBenchmarkResults::new(MeasuredOn::default());
    let stress_projects = ["first".to_owned(), "second".to_owned()];
    let mut runs = 0;
    run_each_stress_project(
        &stress_projects,
        out_root.path(),
        &mut results,
        ONE_RUN,
        &StressSet::default(),
        |name, _, _| {
            runs += 1;
            if name == "second" {
                let written: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(out_root.path().join(RESULTS_FILE_NAME))
                        .expect("the results are written once the first stress project ends"),
                )
                .unwrap();
                assert_eq!(
                    written["stress_projects"]["first"]["outcome"], "failed",
                    "{written}"
                );
                let summary =
                    std::fs::read_to_string(out_root.path().join(RESULTS_SUMMARY_FILE_NAME))
                        .unwrap();
                assert!(summary.contains("**first** failed"), "{summary}");
            }
            anyhow::bail!("{name} drew no frame")
        },
    )
    .unwrap();
    assert_eq!(runs, 2);
    assert_eq!(results.failed(), ["first", "second"]);
}

fn release_results() -> StressBenchmarkResults {
    StressBenchmarkResults::new(MeasuredOn {
        build_profile: Some(RuntimeUnitBuildProfile::Release),
        driver: Some("595.112.07".to_owned()),
        ..MeasuredOn::default()
    })
}

fn baseline_of(stress_projects: &[&str], cpu_wait_median_ms: f64) -> Baseline {
    Baseline {
        schema_version: BASELINE_SCHEMA_VERSION,
        label: "main".to_owned(),
        reason: "a test".to_owned(),
        captured_at_commit: None,
        captured_on: None,
        device: None,
        driver: Some("595.112.07".to_owned()),
        build_profile: Some(RuntimeUnitBuildProfile::Release),
        gpu_shared: false,
        measured_seconds: 10.0,
        runs: 3,
        stress_projects: stress_projects
            .iter()
            .map(|name| {
                (
                    (*name).to_owned(),
                    BaselineStressProject {
                        scene_renders: vec![GatedMetrics::of(&render(1, 624, cpu_wait_median_ms))],
                    },
                )
            })
            .collect(),
    }
}

/// A gated failure is run twice more and read as the median of its three runs, so one slow run
/// never fails a pull request; a pass and a report-only stress project are run once.
///
/// Mental-revert: gating the first run alone fails the pull request on the one slow run.
#[test]
fn a_gated_failure_is_run_twice_more_and_read_as_the_median_of_its_runs() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let stress_projects = ["flaky".to_owned(), "steady".to_owned(), "held".to_owned()];
    let mut runs: BTreeMap<String, usize> = BTreeMap::new();
    let mut run_one = |name: &str, _: &Path, _: StressPacing| {
        let run = runs.entry(name.to_owned()).or_default();
        *run += 1;
        let cpu_wait_ms = match (name, *run) {
            ("flaky", 1) | ("held", _) => 9.0,
            _ => 6.0,
        };
        Ok(measured(vec![render(1, 624, cpu_wait_ms)], false))
    };
    run_each_stress_project(
        &stress_projects,
        out_root.path(),
        &mut results,
        ONE_RUN,
        &StressSet::default(),
        &mut run_one,
    )
    .unwrap();
    let stress_set = StressSet {
        stress_projects: BTreeMap::from([(
            "held".to_owned(),
            StressSetEntry {
                report_only_until: Some("TAT-1128".to_owned()),
                warm_up_seconds: None,
            },
        )]),
    };
    gate_against_the_baselines(
        &mut results,
        &[baseline_of(&["flaky", "steady", "held"], 6.0)],
        &stress_set,
        ONE_RUN,
        out_root.path(),
        &mut run_one,
    )
    .unwrap();
    assert_eq!(
        runs,
        BTreeMap::from([
            ("flaky".to_owned(), 3),
            ("held".to_owned(), 1),
            ("steady".to_owned(), 1)
        ])
    );
    let verdict = results.verdict.as_ref().unwrap();
    assert!(verdict.failing().is_empty(), "{verdict:?}");
    assert_eq!(verdict.stress_projects[0].runs, 3);
    assert!(out_root.path().join("flaky-run-3").is_dir());
    let summary = std::fs::read_to_string(out_root.path().join(RESULTS_SUMMARY_FILE_NAME)).unwrap();
    assert!(summary.contains("### Speed gate"), "{summary}");
}

/// Mental-revert: without the unpaced run, the table has no measure of how fast the engine
/// draws past its pace.
#[test]
fn an_unpaced_run_follows_each_stress_project_s_paced_runs() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let mut paced_as = Vec::new();
    run_each_stress_project(
        &["virtual-set-1080p".to_owned()],
        out_root.path(),
        &mut results,
        StressBenchmarkRunPlan {
            runs: 2,
            unpaced: true,
            reruns_of_a_gated_failure: 0,
        },
        &StressSet::default(),
        |_, out, pacing| {
            paced_as.push((out.file_name().unwrap().to_owned(), pacing));
            Ok(measured(vec![render(1, 624, 6.0)], false))
        },
    )
    .unwrap();
    assert_eq!(
        paced_as,
        [
            ("virtual-set-1080p".into(), StressPacing::Paced),
            ("virtual-set-1080p-run-2".into(), StressPacing::Paced),
            ("virtual-set-1080p-unpaced".into(), StressPacing::Unpaced),
        ]
    );
    assert_eq!(results.every_run_of("virtual-set-1080p").len(), 2);
    assert!(results.unpaced.contains_key("virtual-set-1080p"));
}

/// A stress project held from the gate is not run unpaced: the moving cubes never draw on a
/// stepped clock.
///
/// Mental-revert: each pull request waits out the unpaced bound on a scene that cannot draw.
#[test]
fn a_report_only_stress_project_is_not_run_unpaced() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let mut paced_as = Vec::new();
    let stress_set = StressSet {
        stress_projects: BTreeMap::from([(
            "held".to_owned(),
            StressSetEntry {
                report_only_until: Some("TAT-1128".to_owned()),
                warm_up_seconds: None,
            },
        )]),
    };
    run_each_stress_project(
        &["held".to_owned(), "gated".to_owned()],
        out_root.path(),
        &mut results,
        StressBenchmarkRunPlan {
            runs: 1,
            unpaced: true,
            reruns_of_a_gated_failure: 0,
        },
        &stress_set,
        |name, _, pacing| {
            paced_as.push((name.to_owned(), pacing));
            Ok(measured(vec![render(1, 624, 6.0)], false))
        },
    )
    .unwrap();
    assert_eq!(
        paced_as,
        [
            ("held".to_owned(), StressPacing::Paced),
            ("gated".to_owned(), StressPacing::Paced),
            ("gated".to_owned(), StressPacing::Unpaced),
        ]
    );
}
