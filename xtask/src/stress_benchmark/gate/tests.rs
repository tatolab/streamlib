// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use super::*;
use crate::build_runtime::RuntimeUnitBuildProfile;
use crate::stress_benchmark::RESULTS_SUMMARY_FILE_NAME;
use crate::stress_benchmark::baseline::BaselineStressProject;
use crate::stress_benchmark::baseline::tests::{measured, render};
use crate::stress_benchmark::baseline::{BASELINE_SCHEMA_VERSION, CpuWaitCounted};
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
        cpu_wait_counts: Some(CpuWaitCounted::EveryWaitOnTheGpu),
        stress_projects: stress_projects
            .iter()
            .map(|name| {
                (
                    (*name).to_owned(),
                    BaselineStressProject {
                        scene_renders: vec![GatedMetrics::of(&render(1, 624, cpu_wait_median_ms))],
                        gpu_shared: Some(false),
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
                unpaced_run_left_out_until: None,
                warm_up: None,
            },
        )]),
    };
    gate_against_the_baselines(
        &mut results,
        &[baseline_of(&["flaky", "steady", "held"], 6.0)],
        &stress_set,
        ONE_RUN,
        &stress_projects,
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

/// A stress project held from the gate, or whose unpaced run is left out, is not run unpaced:
/// the moving cubes never draw on a stepped clock.
///
/// Mental-revert: each pull request waits out the unpaced bound on a scene that cannot draw.
#[test]
fn a_report_only_stress_project_or_one_whose_unpaced_run_is_left_out_is_not_run_unpaced() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let mut paced_as = Vec::new();
    let stress_set = StressSet {
        stress_projects: BTreeMap::from([
            (
                "held".to_owned(),
                StressSetEntry {
                    report_only_until: Some("TAT-1128".to_owned()),
                    unpaced_run_left_out_until: None,
                    warm_up: None,
                },
            ),
            (
                "paced-only".to_owned(),
                StressSetEntry {
                    report_only_until: None,
                    unpaced_run_left_out_until: Some("TAT-1155".to_owned()),
                    warm_up: None,
                },
            ),
        ]),
    };
    run_each_stress_project(
        &[
            "held".to_owned(),
            "paced-only".to_owned(),
            "gated".to_owned(),
        ],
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
            ("paced-only".to_owned(), StressPacing::Paced),
            ("gated".to_owned(), StressPacing::Paced),
            ("gated".to_owned(), StressPacing::Unpaced),
        ]
    );
}

/// A run that failed fails its gated stress project whatever the others measure, so running it
/// again cannot change its standing and is skipped.
///
/// Mental-revert: a crashed stress project runs twice more for a verdict already decided.
#[test]
fn a_gated_stress_project_with_a_failed_run_is_not_run_again() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let stress_projects = ["crashed".to_owned()];
    let mut runs = 0;
    let mut run_one = |_: &str, _: &Path, _: StressPacing| {
        runs += 1;
        anyhow::bail!("the project failed while it was measured")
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
    gate_against_the_baselines(
        &mut results,
        &[baseline_of(&["crashed"], 6.0)],
        &StressSet::default(),
        ONE_RUN,
        &stress_projects,
        out_root.path(),
        &mut run_one,
    )
    .unwrap();
    assert_eq!(runs, 1);
    assert_eq!(results.verdict.unwrap().failing(), ["crashed"]);
}

/// A stress project the base's baselines or stress set name that this checkout no longer has,
/// as when a pull request removes or renames its comp, is named inconclusive: never passed in
/// silence, never failed, as its removal may be meant.
///
/// Mental-revert: the gate reads only the stress projects that ran, and a removed comp drops
/// out of the gate unseen.
#[test]
fn a_stress_project_the_base_names_and_this_checkout_lacks_is_inconclusive() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let stress_projects = ["kept".to_owned()];
    let mut run_one =
        |_: &str, _: &Path, _: StressPacing| Ok(measured(vec![render(1, 624, 6.0)], false));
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
            "named-in-the-stress-set".to_owned(),
            StressSetEntry {
                report_only_until: None,
                unpaced_run_left_out_until: None,
                warm_up: Some(std::time::Duration::from_secs(90)),
            },
        )]),
    };
    gate_against_the_baselines(
        &mut results,
        &[baseline_of(&["kept", "removed"], 6.0)],
        &stress_set,
        ONE_RUN,
        &stress_projects,
        out_root.path(),
        &mut run_one,
    )
    .unwrap();
    let verdict = results.verdict.unwrap();
    assert!(verdict.failing().is_empty(), "{verdict:?}");
    assert_eq!(
        verdict.inconclusive(),
        ["named-in-the-stress-set", "removed"],
        "{verdict:?}"
    );
    let removed = verdict
        .stress_projects
        .iter()
        .find(|project| project.stress_project == "removed")
        .unwrap();
    assert!(
        removed
            .notes
            .iter()
            .any(|note| note.contains("this checkout has no stress project of that name")),
        "{removed:?}"
    );
}

/// Once a run of a gated stress project fails, its standing is decided, so neither its paced
/// repetitions nor its reruns go on; a report-only stress project keeps its repetitions.
///
/// Mental-revert: a crashed gated stress project waits out every remaining run's timeout for a
/// verdict already decided.
#[test]
fn a_gated_stress_project_runs_no_more_once_one_of_its_runs_failed() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let stress_projects = ["crashes".to_owned(), "held".to_owned()];
    let stress_set = StressSet {
        stress_projects: BTreeMap::from([(
            "held".to_owned(),
            StressSetEntry {
                report_only_until: Some("TAT-1128".to_owned()),
                unpaced_run_left_out_until: None,
                warm_up: None,
            },
        )]),
    };
    let mut runs: BTreeMap<String, usize> = BTreeMap::new();
    run_each_stress_project(
        &stress_projects,
        out_root.path(),
        &mut results,
        StressBenchmarkRunPlan {
            runs: 3,
            unpaced: false,
            reruns_of_a_gated_failure: 2,
        },
        &stress_set,
        |name, _, _| {
            *runs.entry(name.to_owned()).or_default() += 1;
            anyhow::bail!("{name} drew no frame")
        },
    )
    .unwrap();
    assert_eq!(
        runs,
        BTreeMap::from([("crashes".to_owned(), 1), ("held".to_owned(), 3)])
    );

    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let stress_projects = ["slow-then-crashes".to_owned()];
    let mut runs = 0;
    let mut run_one = |_: &str, _: &Path, _: StressPacing| {
        runs += 1;
        if runs == 1 {
            Ok(measured(vec![render(1, 624, 9.0)], false))
        } else {
            anyhow::bail!("the runtime exited with signal 11")
        }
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
    gate_against_the_baselines(
        &mut results,
        &[baseline_of(&["slow-then-crashes"], 6.0)],
        &StressSet::default(),
        ONE_RUN,
        &stress_projects,
        out_root.path(),
        &mut run_one,
    )
    .unwrap();
    assert_eq!(runs, 2, "the rerun that crashed is the last");
    assert_eq!(results.verdict.unwrap().failing(), ["slow-then-crashes"]);
}

/// The verdict written beside each rerun's result counts that rerun, so a job cut short after
/// it publishes a standing that agrees with the runs it holds.
///
/// Mental-revert: writing the verdict from before the reruns beside a failed rerun publishes no
/// failed run.
#[test]
fn the_verdict_written_beside_each_rerun_counts_it() {
    let out_root = tempfile::tempdir().unwrap();
    let mut results = release_results();
    let stress_projects = ["slow".to_owned()];
    let mut runs = 0;
    let results_file = out_root.path().join(RESULTS_FILE_NAME);
    let mut run_one = |_: &str, _: &Path, _: StressPacing| {
        runs += 1;
        if runs == 3 {
            let written: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&results_file).unwrap()).unwrap();
            assert_eq!(
                written["verdict"]["stress_projects"][0]["runs"], 2,
                "{written}"
            );
        }
        Ok(measured(vec![render(1, 624, 9.0)], false))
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
    gate_against_the_baselines(
        &mut results,
        &[baseline_of(&["slow"], 6.0)],
        &StressSet::default(),
        ONE_RUN,
        &stress_projects,
        out_root.path(),
        &mut run_one,
    )
    .unwrap();
    assert_eq!(runs, 3);
}
