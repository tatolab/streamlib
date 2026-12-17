// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use super::*;
use crate::stress_benchmark::baseline::BaselineStressProject;

const RELEASE: GatedOn<'static> = GatedOn {
    build_profile: Some(RuntimeUnitBuildProfile::Release),
    driver: Some("595.112.07"),
};

fn metrics(frames: f64, cpu_wait_median_ms: f64) -> GatedMetrics {
    GatedMetrics {
        frames,
        frame_period_median_ms: 16.0,
        frame_period_p99_ms: 17.0,
        cpu_wait_median_ms,
        cpu_wait_over_gpu_time: Some(1.02),
        cpu_off_the_wait_median_ms: Some(4.5),
    }
}

fn baseline(label: &str, gpu_shared: bool, renders: Vec<GatedMetrics>) -> Baseline {
    Baseline {
        schema_version: 2,
        label: label.to_owned(),
        reason: "a test".to_owned(),
        captured_at_commit: None,
        captured_on: None,
        device: None,
        driver: Some("595.112.07".to_owned()),
        build_profile: Some(RuntimeUnitBuildProfile::Release),
        gpu_shared,
        runs: 3,
        stress_projects: BTreeMap::from([(
            "virtual-set-1080p".to_owned(),
            BaselineStressProject {
                scene_renders: renders,
            },
        )]),
    }
}

fn measured_run(renders: Vec<GatedMetrics>, shared: bool) -> GatedRun {
    GatedRun::Measured {
        redeclared_on_most_frames: vec![Some(false); renders.len()],
        scene_renders: renders,
        gpu_shared_with: if shared {
            vec!["chrome (pid 7) at 30% GPU utilization".to_owned()]
        } else {
            Vec::new()
        },
    }
}

fn verdict(run: &GatedRun, baselines: &[Baseline]) -> StressProjectVerdict {
    verdict_of("virtual-set-1080p", run, 1, None, baselines, RELEASE)
}

#[test]
fn each_tolerance_fails_only_past_its_limit_and_its_floor_keeps_small_metrics_from_noise() {
    let cpu_wait = TOLERANCES[3];
    assert_eq!(cpu_wait.metric, Metric::CpuWaitMedian);
    assert!((cpu_wait.limit(6.0) - 7.1).abs() < 1e-9);
    assert!(cpu_wait.within(7.1, 6.0));
    assert!(!cpu_wait.within(7.11, 6.0));
    assert!(
        cpu_wait.within(0.6, 0.1),
        "six times a tenth of a millisecond is noise"
    );
    let frames = TOLERANCES[0];
    assert_eq!(frames.limit(600.0), 540.0);
    assert!(frames.within(540.0, 600.0) && !frames.within(539.0, 600.0));
    let ratio = TOLERANCES[4];
    assert!(ratio.within(1.07, 1.02) && !ratio.within(1.0701, 1.02));
}

/// Mental-revert: a gate that only reports passes a 20% slower CPU wait.
#[test]
fn a_metric_past_its_limit_against_a_baseline_fails_the_stress_project_and_names_the_metric() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let passing = verdict(&measured_run(vec![metrics(620.0, 6.5)], false), &baselines);
    assert_eq!(passing.standing, Standing::Pass);
    assert!(!passing.fails_the_gate());

    let failing = verdict(&measured_run(vec![metrics(620.0, 7.2)], false), &baselines);
    assert_eq!(failing.standing, Standing::Fail);
    assert!(failing.fails_the_gate() && failing.is_worth_running_again());
    let past: Vec<Metric> = failing.against[0]
        .metrics
        .iter()
        .filter(|comparison| !comparison.within)
        .map(|comparison| comparison.metric)
        .collect();
    assert_eq!(past, [Metric::CpuWaitMedian]);
}

/// Mental-revert: a shared GPU read as a fail fails a pull request for a browser left open on
/// the rig.
#[test]
fn a_regression_measured_on_a_shared_gpu_is_inconclusive_unless_the_baseline_was_shared_too() {
    let slow = measured_run(vec![metrics(560.0, 7.5)], true);
    let idle_baseline = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let against_idle = verdict(&slow, &idle_baseline);
    assert_eq!(against_idle.standing, Standing::Inconclusive);
    assert!(!against_idle.fails_the_gate());
    assert!(against_idle.is_worth_running_again());
    assert!(
        against_idle.against[0]
            .notes
            .iter()
            .any(|note| note.contains("chrome")),
        "{against_idle:?}"
    );

    let shared_baseline = [baseline("main", true, vec![metrics(624.0, 6.0)])];
    assert_eq!(verdict(&slow, &shared_baseline).standing, Standing::Fail);

    let fast_on_a_shared_gpu = measured_run(vec![metrics(624.0, 6.0)], true);
    assert_eq!(
        verdict(&fast_on_a_shared_gpu, &idle_baseline).standing,
        Standing::Pass
    );
}

/// Mental-revert: reading a missing epoch as re-declared fails every build that does not
/// record it.
#[test]
fn a_program_declared_again_on_most_frames_fails_whatever_the_timings_and_missing_epochs_pass() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let mut run = measured_run(vec![metrics(624.0, 6.0)], false);
    if let GatedRun::Measured {
        redeclared_on_most_frames,
        ..
    } = &mut run
    {
        *redeclared_on_most_frames = vec![None];
    }
    assert_eq!(verdict(&run, &baselines).standing, Standing::Pass);
    if let GatedRun::Measured {
        redeclared_on_most_frames,
        gpu_shared_with,
        ..
    } = &mut run
    {
        *redeclared_on_most_frames = vec![Some(true)];
        *gpu_shared_with = vec!["chrome (pid 7) at 30% GPU utilization".to_owned()];
    }
    let redeclared = verdict(&run, &baselines);
    assert_eq!(
        redeclared.standing,
        Standing::Fail,
        "a shared GPU never explains a program declared again"
    );
    assert!(
        redeclared
            .notes
            .iter()
            .any(|note| note.contains("declared its frame program again")),
        "{redeclared:?}"
    );
}

#[test]
fn a_stress_project_no_baseline_holds_is_reported_as_having_none() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let other = verdict_of(
        "virtual-set-4k",
        &measured_run(vec![metrics(300.0, 20.0)], false),
        1,
        None,
        &baselines,
        RELEASE,
    );
    assert_eq!(other.standing, Standing::NoBaseline);
    assert!(!other.fails_the_gate());
}

/// A stress project held from the gate is still compared, and never fails it.
///
/// Mental-revert: gating a stress project known to fail on main fails every pull request.
#[test]
fn a_report_only_stress_project_is_compared_and_never_fails_the_gate() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let report_only = verdict_of(
        "virtual-set-1080p",
        &measured_run(vec![metrics(300.0, 20.0)], false),
        1,
        Some("TAT-1128"),
        &baselines,
        RELEASE,
    );
    assert_eq!(report_only.standing, Standing::Fail);
    assert!(!report_only.fails_the_gate());
    assert!(!report_only.is_worth_running_again());
    let failed_to_run = verdict_of(
        "virtual-set-1080p",
        &GatedRun::Failed {
            why: "no frame".to_owned(),
        },
        1,
        Some("TAT-1128"),
        &baselines,
        RELEASE,
    );
    assert!(!failed_to_run.fails_the_gate());
}

/// Mental-revert: a stress project that cannot run is missing from the gate, so a pull request
/// that breaks Scene Render passes it.
#[test]
fn a_gated_stress_project_that_failed_to_run_fails_the_gate() {
    let failed = verdict(
        &GatedRun::Failed {
            why: "the project failed".to_owned(),
        },
        &[baseline("main", false, vec![metrics(624.0, 6.0)])],
    );
    assert!(failed.fails_the_gate(), "{failed:?}");
    assert!(
        failed
            .notes
            .iter()
            .any(|note| note.contains("the project failed"))
    );
}

/// Mental-revert: compared across driver versions or with a debug unit, a pull request fails for
/// what it did not change.
#[test]
fn a_different_driver_or_a_unit_not_built_for_release_is_inconclusive() {
    let slow = measured_run(vec![metrics(560.0, 7.5)], false);
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let other_driver = verdict_of(
        "virtual-set-1080p",
        &slow,
        1,
        None,
        &baselines,
        GatedOn {
            driver: Some("600.1"),
            ..RELEASE
        },
    );
    assert_eq!(other_driver.standing, Standing::Inconclusive);
    assert!(!other_driver.is_worth_running_again());
    assert!(
        other_driver.against[0]
            .notes
            .iter()
            .any(|note| note.contains("595.112.07")),
        "{other_driver:?}"
    );
    let debug = verdict_of(
        "virtual-set-1080p",
        &slow,
        1,
        None,
        &baselines,
        GatedOn {
            build_profile: Some(RuntimeUnitBuildProfile::Debug),
            ..RELEASE
        },
    );
    assert_eq!(debug.standing, Standing::Inconclusive);
}

/// A stress project fails when it fails against either baseline.
#[test]
fn a_fail_against_any_baseline_fails_and_a_metric_a_baseline_lacks_is_not_compared() {
    let mut old = metrics(624.0, 5.0);
    old.cpu_off_the_wait_median_ms = None;
    let baselines = [
        baseline("main", false, vec![metrics(624.0, 6.6)]),
        baseline("before", false, vec![old]),
    ];
    let measured = verdict(&measured_run(vec![metrics(624.0, 6.6)], false), &baselines);
    assert_eq!(measured.against[0].standing, Standing::Pass);
    assert_eq!(measured.against[1].standing, Standing::Fail);
    assert_eq!(measured.standing, Standing::Fail);
    assert!(
        measured.against[1]
            .metrics
            .iter()
            .all(|comparison| comparison.metric != Metric::CpuOffTheWaitMedian)
    );
}

/// Mental-revert: reading the first of three runs lets one slow run fail the pull request.
#[test]
fn several_runs_are_read_as_their_medians_preferring_runs_on_an_idle_gpu() {
    let runs = [
        measured_run(vec![metrics(560.0, 9.0)], true),
        measured_run(vec![metrics(620.0, 6.2)], false),
        GatedRun::Failed {
            why: "a flake".to_owned(),
        },
        measured_run(vec![metrics(624.0, 6.0)], false),
        measured_run(vec![metrics(610.0, 6.4)], false),
    ];
    let GatedRun::Measured {
        scene_renders,
        gpu_shared_with,
        ..
    } = GatedRun::median_of(&runs)
    else {
        panic!("three runs measured")
    };
    assert_eq!(scene_renders[0].frames, 620.0);
    assert_eq!(scene_renders[0].cpu_wait_median_ms, 6.2);
    assert!(gpu_shared_with.is_empty(), "the idle runs are read");

    let all_shared = [
        measured_run(vec![metrics(560.0, 9.0)], true),
        measured_run(vec![metrics(600.0, 7.0)], true),
    ];
    let GatedRun::Measured {
        scene_renders,
        gpu_shared_with,
        ..
    } = GatedRun::median_of(&all_shared)
    else {
        panic!("two runs measured")
    };
    assert_eq!(scene_renders[0].frames, 580.0);
    assert!(!gpu_shared_with.is_empty());

    assert!(matches!(
        GatedRun::median_of(&[GatedRun::Failed {
            why: "no frame".to_owned()
        }]),
        GatedRun::Failed { .. }
    ));
}

#[test]
fn the_verdict_s_markdown_names_each_standing_each_metric_past_its_limit_and_the_tolerances() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let verdict = Verdict {
        stress_projects: vec![
            verdict(&measured_run(vec![metrics(620.0, 7.5)], false), &baselines),
            verdict_of(
                "virtual-set-50-materials-cubes-moving",
                &measured_run(vec![metrics(200.0, 7.5)], false),
                1,
                Some("TAT-1128"),
                &baselines,
                RELEASE,
            ),
        ],
    };
    assert_eq!(verdict.failing(), ["virtual-set-1080p"]);
    let markdown = verdict.markdown(&baselines);
    assert!(
        markdown.contains("| virtual-set-1080p | 1 | **fail** | fail |"),
        "{markdown}"
    );
    assert!(
        markdown.contains("| virtual-set-50-materials-cubes-moving | 1 | report only until TAT-1128 (no baseline) | no baseline |"),
        "{markdown}"
    );
    assert!(
        markdown
            .contains("| virtual-set-1080p | 1 | main | CPU wait median ms | 7.50 | 6.00 | 7.10 |"),
        "{markdown}"
    );
    assert!(
        markdown.contains("CPU wait / GPU time at most the baseline's + 0% + 0.05"),
        "{markdown}"
    );
}

/// Two like Scene Renders sharing a GPU take turns being the one that waits; which drew first
/// changes from run to run, so each metric pairs the Scene Renders by rank, the least with the
/// least.
///
/// Mental-revert: paired by place, the run where the other Scene Render drew first fails the
/// CPU wait of one and passes the other's.
#[test]
fn like_scene_renders_are_paired_by_rank_on_each_metric_whatever_order_they_drew_in() {
    let waits_first = metrics(621.0, 9.1);
    let waits_less = metrics(620.0, 6.1);
    let baselines = [baseline("main", false, vec![waits_less, waits_first])];
    let swapped = verdict(
        &measured_run(vec![waits_first, waits_less], false),
        &baselines,
    );
    assert_eq!(swapped.standing, Standing::Pass, "{swapped:?}");
}

/// Of several Scene Renders sharing the GPU, all but the one that waits least also wait on the
/// others' GPU work, which moves by a third from run to run; the CPU wait is gated on the one
/// that waits least, whose wait is its own GPU work.
///
/// Mental-revert: gating the CPU wait at every rank fails main itself on two-scene-renders,
/// where the second Scene Render's wait swings from 6.8 to 9.1 ms between runs.
#[test]
fn the_cpu_wait_is_gated_on_the_scene_render_that_waits_least() {
    let mut least = metrics(620.0, 6.1);
    least.cpu_wait_over_gpu_time = Some(1.02);
    let mut waiting_on_the_other = metrics(621.0, 9.1);
    waiting_on_the_other.cpu_wait_over_gpu_time = Some(1.53);
    let mut baseline_second = metrics(621.0, 6.2);
    baseline_second.cpu_wait_over_gpu_time = Some(1.03);
    let baselines = [baseline("main", false, vec![least, baseline_second])];
    let measured = verdict(
        &measured_run(vec![least, waiting_on_the_other], false),
        &baselines,
    );
    assert_eq!(measured.standing, Standing::Pass, "{measured:?}");
    let mut slower = least;
    slower.cpu_wait_median_ms = 7.5;
    slower.cpu_wait_over_gpu_time = Some(1.2);
    let slower_least = verdict(
        &measured_run(vec![slower, waiting_on_the_other], false),
        &baselines,
    );
    assert_eq!(slower_least.standing, Standing::Fail);
}
