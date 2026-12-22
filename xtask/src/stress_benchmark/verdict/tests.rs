// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use super::*;
use crate::stress_benchmark::baseline::BaselineStressProject;
use crate::stress_benchmark::baseline::tests::{measured, render};
use crate::stress_benchmark::baseline::{BASELINE_SCHEMA_VERSION, CpuWaitCounted};
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

const RELEASE: MeasuredOnForTheGate<'static> = MeasuredOnForTheGate {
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
        ticks_not_run_a_frame: Some(0.0),
    }
}

fn baseline(label: &str, gpu_shared: bool, renders: Vec<GatedMetrics>) -> Baseline {
    Baseline {
        schema_version: BASELINE_SCHEMA_VERSION,
        label: label.to_owned(),
        reason: "a test".to_owned(),
        captured_at_commit: None,
        captured_on: None,
        device: None,
        driver: Some("595.112.07".to_owned()),
        build_profile: Some(RuntimeUnitBuildProfile::Release),
        gpu_shared,
        measured_seconds: 10.0,
        runs: 3,
        cpu_wait_counts: Some(CpuWaitCounted::EveryWaitOnTheGpu),
        stress_projects: BTreeMap::from([(
            "virtual-set-1080p".to_owned(),
            BaselineStressProject {
                scene_renders: renders,
                gpu_shared: Some(gpu_shared),
            },
        )]),
    }
}

/// The runs read as `GatedRuns::of_measurements` reads them: the Scene Renders ranked.
fn measured_run(renders: Vec<GatedMetrics>, shared: bool) -> GatedRuns {
    GatedRuns {
        redeclared_on_most_frames: vec![Some(false); renders.len()],
        scene_renders: ranked(&renders),
        gpu_shared_with: if shared {
            vec!["chrome (pid 7) at 30% GPU utilization".to_owned()]
        } else {
            Vec::new()
        },
        idle_runs: usize::from(!shared),
        shared_runs: usize::from(shared),
        failures: Vec::new(),
        measured_seconds: Some(10.0),
    }
}

fn failed_run(why: &str) -> GatedRuns {
    GatedRuns {
        failures: vec![why.to_owned()],
        ..measured_run(Vec::new(), false)
    }
    .without_measured_runs()
}

trait WithoutMeasuredRuns {
    fn without_measured_runs(self) -> Self;
}

impl WithoutMeasuredRuns for GatedRuns {
    fn without_measured_runs(mut self) -> Self {
        self.idle_runs = 0;
        self.shared_runs = 0;
        self.measured_seconds = None;
        self
    }
}

fn verdict(run: &GatedRuns, baselines: &[Baseline]) -> StressProjectVerdict {
    verdict_of("virtual-set-1080p", run, None, baselines, RELEASE)
}

#[test]
fn each_tolerance_fails_only_past_its_limit_and_its_floor_keeps_small_metrics_from_noise() {
    let cpu_wait = SpeedGateMetric::CpuWaitMedian.tolerance(ProjectBeat::DEFAULT);
    assert_eq!(cpu_wait.metric, SpeedGateMetric::CpuWaitMedian);
    let limit = cpu_wait.limit(&metrics(600.0, 6.0)).unwrap();
    assert!((limit - 7.1).abs() < 1e-9);
    assert!(cpu_wait.within(limit, limit));
    assert!(!cpu_wait.within(7.11, limit));
    assert!(
        cpu_wait.within(0.6, cpu_wait.limit(&metrics(600.0, 0.1)).unwrap()),
        "six times a tenth of a millisecond is noise"
    );
    let frames = SpeedGateMetric::Frames.tolerance(ProjectBeat::DEFAULT);
    assert_eq!(frames.limit(&metrics(600.0, 6.0)), Some(540.0));
    assert!(frames.within(540.0, 540.0) && !frames.within(539.0, 540.0));
    let ratio = SpeedGateMetric::CpuWaitOverGpuTime.tolerance(ProjectBeat::DEFAULT);
    let limit = ratio.limit(&metrics(600.0, 6.0)).unwrap();
    assert!(ratio.within(1.07, limit) && !ratio.within(1.0701, limit));
}

/// Mental-revert: a gate that only reports passes a 20% slower CPU wait.
#[test]
fn a_metric_past_its_limit_against_a_baseline_fails_the_stress_project_and_names_the_metric() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let passing = verdict(&measured_run(vec![metrics(620.0, 6.5)], false), &baselines);
    assert_eq!(
        passing.standing,
        StressProjectStandingAgainstBaselines::Pass
    );
    assert!(!passing.fails_the_gate());

    let failing = verdict(&measured_run(vec![metrics(620.0, 7.2)], false), &baselines);
    assert_eq!(
        failing.standing,
        StressProjectStandingAgainstBaselines::Fail
    );
    assert!(failing.fails_the_gate() && failing.is_worth_running_again());
    let past: Vec<SpeedGateMetric> = failing.against[0]
        .metrics
        .iter()
        .filter(|comparison| !comparison.within)
        .map(|comparison| comparison.metric)
        .collect();
    assert_eq!(past, [SpeedGateMetric::CpuWaitMedian]);
}

/// Mental-revert: a shared GPU read as a fail fails a pull request for a browser left open on
/// the rig.
#[test]
fn a_regression_measured_on_a_shared_gpu_is_inconclusive_unless_the_baseline_was_shared_too() {
    let slow = measured_run(vec![metrics(560.0, 7.5)], true);
    let idle_baseline = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let against_idle = verdict(&slow, &idle_baseline);
    assert_eq!(
        against_idle.standing,
        StressProjectStandingAgainstBaselines::Inconclusive
    );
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
    assert_eq!(
        verdict(&slow, &shared_baseline).standing,
        StressProjectStandingAgainstBaselines::Fail
    );

    let fast_on_a_shared_gpu = measured_run(vec![metrics(624.0, 6.0)], true);
    assert_eq!(
        verdict(&fast_on_a_shared_gpu, &idle_baseline).standing,
        StressProjectStandingAgainstBaselines::Pass
    );

    let mut another_project_was_shared = baseline("main", true, vec![metrics(624.0, 6.0)]);
    another_project_was_shared
        .stress_projects
        .get_mut("virtual-set-1080p")
        .unwrap()
        .gpu_shared = Some(false);
    assert_eq!(
        verdict(&slow, &[another_project_was_shared]).standing,
        StressProjectStandingAgainstBaselines::Inconclusive,
        "this project's baseline was of an idle GPU, whatever another project's was"
    );
}

/// Mental-revert: reading a missing epoch as re-declared fails every build that does not
/// record it.
#[test]
fn a_program_declared_again_on_most_frames_fails_whatever_the_timings_and_missing_epochs_pass() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let mut run = measured_run(vec![metrics(624.0, 6.0)], false);
    run.redeclared_on_most_frames = vec![None];
    assert_eq!(
        verdict(&run, &baselines).standing,
        StressProjectStandingAgainstBaselines::Pass
    );
    run = GatedRuns {
        redeclared_on_most_frames: vec![Some(true)],
        ..measured_run(run.scene_renders.clone(), true)
    };
    let redeclared = verdict(&run, &baselines);
    assert_eq!(
        redeclared.standing,
        StressProjectStandingAgainstBaselines::Fail,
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
        None,
        &baselines,
        RELEASE,
    );
    assert_eq!(
        other.standing,
        StressProjectStandingAgainstBaselines::NoBaseline
    );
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
        Some("TAT-1128"),
        &baselines,
        RELEASE,
    );
    assert_eq!(
        report_only.standing,
        StressProjectStandingAgainstBaselines::Fail
    );
    assert!(!report_only.fails_the_gate());
    assert!(!report_only.is_worth_running_again());
    let failed_to_run = verdict_of(
        "virtual-set-1080p",
        &failed_run("no frame"),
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
        &failed_run("the project failed"),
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
        None,
        &baselines,
        MeasuredOnForTheGate {
            driver: Some("600.1"),
            ..RELEASE
        },
    );
    assert_eq!(
        other_driver.standing,
        StressProjectStandingAgainstBaselines::Inconclusive
    );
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
        None,
        &baselines,
        MeasuredOnForTheGate {
            build_profile: Some(RuntimeUnitBuildProfile::Debug),
            ..RELEASE
        },
    );
    assert_eq!(
        debug.standing,
        StressProjectStandingAgainstBaselines::Inconclusive
    );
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
    assert_eq!(
        measured.against[0].standing,
        StressProjectStandingAgainstBaselines::Pass
    );
    assert_eq!(
        measured.against[1].standing,
        StressProjectStandingAgainstBaselines::Fail
    );
    assert_eq!(
        measured.standing,
        StressProjectStandingAgainstBaselines::Fail
    );
    assert!(
        measured.against[1]
            .metrics
            .iter()
            .all(|comparison| comparison.metric != SpeedGateMetric::CpuOffTheWaitMedian)
    );
}

/// A metric the baseline holds and the run could not measure is named in the verdict.
///
/// Mental-revert: skip it without a word, and a run whose records lost a metric passes as one that
/// was compared on everything.
#[test]
fn a_metric_the_run_lacks_and_the_baseline_holds_is_named() {
    let mut without = metrics(624.0, 6.6);
    without.cpu_off_the_wait_median_ms = None;
    let measured = verdict(
        &measured_run(vec![without], false),
        &[baseline("main", false, vec![metrics(624.0, 6.6)])],
    );
    assert_eq!(
        measured.standing,
        StressProjectStandingAgainstBaselines::Pass
    );
    assert_eq!(
        measured.against[0].notes,
        [
            "the baseline holds its CPU off the wait median ms and the run measured none, so it is not \
          compared"
        ]
    );
}

/// Mental-revert: reading the first of three runs lets one slow run fail the pull request.
#[test]
fn several_runs_are_read_as_their_medians_preferring_runs_on_an_idle_gpu() {
    let runs = [
        measured(vec![render(1, 560, 9.0)], true),
        measured(vec![render(1, 620, 6.2)], false),
        measured(vec![render(1, 624, 6.0)], false),
        measured(vec![render(1, 610, 6.4)], false),
    ];
    let read =
        GatedRuns::of_measurements(&runs.iter().collect::<Vec<_>>(), vec!["a flake".to_owned()]);
    assert_eq!(read.scene_renders[0].frames, 620.0);
    assert_eq!(read.scene_renders[0].cpu_wait_median_ms, 6.2);
    assert_eq!((read.idle_runs, read.shared_runs, read.runs()), (3, 1, 5));

    let all_shared = [
        measured(vec![render(1, 560, 9.0)], true),
        measured(vec![render(1, 600, 7.0)], true),
    ];
    let read = GatedRuns::of_measurements(&all_shared.iter().collect::<Vec<_>>(), Vec::new());
    assert_eq!(read.scene_renders[0].frames, 580.0);
    assert!(!read.gpu_shared_with.is_empty());

    let none = GatedRuns::of(&[&StressProjectOutcome::Failed {
        why: "no frame\nmore".to_owned(),
    }]);
    assert!(none.scene_renders.is_empty());
    assert_eq!(none.failures, ["no frame"]);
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
        markdown.contains("CPU wait / GPU time at most the baseline's + 0.05"),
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
    assert_eq!(
        swapped.standing,
        StressProjectStandingAgainstBaselines::Pass,
        "{swapped:?}"
    );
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
    assert_eq!(
        measured.standing,
        StressProjectStandingAgainstBaselines::Pass,
        "{measured:?}"
    );
    let mut slower = least;
    slower.cpu_wait_median_ms = 7.5;
    slower.cpu_wait_over_gpu_time = Some(1.2);
    let slower_least = verdict(
        &measured_run(vec![slower, waiting_on_the_other], false),
        &baselines,
    );
    assert_eq!(
        slower_least.standing,
        StressProjectStandingAgainstBaselines::Fail
    );
}

/// Mental-revert: a missing epoch read as a re-declaration fails every scene of a build whose
/// records name none.
#[test]
fn a_program_re_declared_on_most_frames_is_caught_and_missing_epochs_pass() {
    let epochs = |rises, frames| crate::stress_benchmark::measurement::FrameProgramEpochs {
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

/// An inconclusive gated stress project heads the gate's text, so nobody reads a pass.
///
/// Mental-revert: the headline says no project is slower while one could not be judged.
#[test]
fn the_headline_names_each_inconclusive_gated_stress_project() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let shared_and_slow = verdict(&measured_run(vec![metrics(560.0, 7.5)], true), &baselines);
    assert_eq!(
        shared_and_slow.standing,
        StressProjectStandingAgainstBaselines::Inconclusive
    );
    let markdown = Verdict {
        stress_projects: vec![shared_and_slow],
    }
    .markdown(&baselines);
    assert!(
        markdown.contains("**Inconclusive, run again:** virtual-set-1080p."),
        "{markdown}"
    );
    assert!(!markdown.contains("No gated stress project"), "{markdown}");
}

/// One idle run past a limit beside runs on a shared GPU within it is not enough to fail.
///
/// Mental-revert: the idle run alone is read, and one noisy idle run fails the pull request
/// although the shared runs say otherwise.
#[test]
fn a_fail_read_from_fewer_than_two_idle_runs_beside_shared_ones_is_inconclusive() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let runs = [
        measured(vec![render(1, 624, 9.0)], false),
        measured(vec![render(1, 624, 6.0)], true),
        measured(vec![render(1, 624, 6.0)], true),
    ];
    let read = GatedRuns::of_measurements(&runs.iter().collect::<Vec<_>>(), Vec::new());
    let judged = verdict(&read, &baselines);
    assert_eq!(
        judged.standing,
        StressProjectStandingAgainstBaselines::Inconclusive,
        "{judged:?}"
    );
    assert!(judged.is_worth_running_again());
}

/// A gated stress project that crashed on any of its runs fails, though its other runs pass.
///
/// Mental-revert: an intermittent crash hides behind the runs that measured.
#[test]
fn a_failed_run_of_a_gated_stress_project_fails_the_gate() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let runs = [
        measured(vec![render(1, 624, 6.0)], false),
        measured(vec![render(1, 624, 6.0)], false),
    ];
    let read = GatedRuns::of_measurements(
        &runs.iter().collect::<Vec<_>>(),
        vec!["the project failed while it was measured".to_owned()],
    );
    let judged = verdict(&read, &baselines);
    assert!(judged.fails_the_gate(), "{judged:?}");
    assert!(
        judged
            .notes
            .iter()
            .any(|note| note.contains("the project failed while it was measured")),
        "{judged:?}"
    );
}

/// Frames are counted over the window, so a run measured over another window is not compared.
///
/// Mental-revert: a five-second run has half the frames of a ten-second baseline and fails.
#[test]
fn a_run_measured_over_another_window_than_the_baseline_s_is_inconclusive() {
    let baselines = [baseline("main", false, vec![metrics(624.0, 6.0)])];
    let mut short = measured_run(vec![metrics(312.0, 6.0)], false);
    short.measured_seconds = Some(5.0);
    let judged = verdict(&short, &baselines);
    assert_eq!(
        judged.standing,
        StressProjectStandingAgainstBaselines::Inconclusive
    );
    assert!(
        judged.against[0]
            .notes
            .iter()
            .any(|note| note.contains("5.0 s") && note.contains("10.0 s")),
        "{judged:?}"
    );
    assert!(!judged.is_worth_running_again());
}

/// A Scene Render that declares its frame program again on most frames fails its project
/// whatever place it drew at in each run, as the first draws of a project's Scene Renders race
/// and their places can swap between runs.
///
/// Mental-revert: voting place by place reads a render that always redeclares, at place 1 in one
/// run and place 2 in the other, as `[true, false]` at each place, which no majority fails.
#[test]
fn a_render_redeclaring_on_most_frames_fails_whatever_place_it_drew_at_in_each_run() {
    let epochs = |rises| crate::stress_benchmark::measurement::FrameProgramEpochs {
        first_epoch: 1,
        last_epoch: 1 + rises as u64,
        rises,
        frames: 600,
    };
    let with_epochs = |first_rises, second_rises| {
        let mut first = render(1, 600, 6.0);
        first.frame_program = Some(epochs(first_rises));
        let mut second = render(2, 600, 6.0);
        second.frame_program = Some(epochs(second_rises));
        measured(vec![first, second], false)
    };
    let swapped = [with_epochs(600, 0), with_epochs(0, 600)];
    let read = GatedRuns::of_measurements(&swapped.iter().collect::<Vec<_>>(), Vec::new());
    assert_eq!(
        read.redeclared_on_most_frames
            .iter()
            .filter(|redeclared| **redeclared == Some(true))
            .count(),
        1,
        "{read:?}"
    );
    let baselines = [baseline(
        "main",
        false,
        vec![metrics(600.0, 6.0), metrics(600.0, 6.0)],
    )];
    assert_eq!(
        verdict(&read, &baselines).standing,
        StressProjectStandingAgainstBaselines::Fail
    );

    let neither = [with_epochs(1, 0), with_epochs(0, 1)];
    let read = GatedRuns::of_measurements(&neither.iter().collect::<Vec<_>>(), Vec::new());
    assert!(
        read.redeclared_on_most_frames
            .iter()
            .all(|redeclared| *redeclared == Some(false)),
        "{read:?}"
    );
}

/// A run on a shared GPU waives its timing, never its frame program's votes: a render that
/// redeclares on two of three runs, both on a GPU another process shared, still fails.
///
/// Mental-revert: voting only on the runs read for timing leaves the one idle run, which did
/// not redeclare, and the render passes.
#[test]
fn a_run_on_a_shared_gpu_still_votes_on_its_frame_program() {
    let with_rises = |rises, shared| {
        let mut drawn = render(1, 600, 6.0);
        drawn.frame_program = Some(crate::stress_benchmark::measurement::FrameProgramEpochs {
            first_epoch: 1,
            last_epoch: 1 + rises as u64,
            rises,
            frames: 600,
        });
        measured(vec![drawn], shared)
    };
    let runs = [
        with_rises(600, true),
        with_rises(0, false),
        with_rises(600, true),
    ];
    let read = GatedRuns::of_measurements(&runs.iter().collect::<Vec<_>>(), Vec::new());
    assert_eq!(read.idle_runs, 1);
    assert_eq!(read.redeclared_on_most_frames, vec![Some(true)], "{read:?}");
}

/// A baseline whose CPU wait counts other waits than a measurement's, or does not say which, is
/// compared on every other metric, and the text says its CPU wait is not.
///
/// Mental-revert: a run that waits nowhere in its submission and 3 ms elsewhere fails against a
/// baseline that never counted the waits elsewhere.
#[test]
fn the_cpu_wait_is_compared_only_with_a_baseline_counting_the_same_waits() {
    let every_wait = baseline("main", false, vec![metrics(600.0, 0.0)]);
    let slower_waits = measured_run(vec![metrics(600.0, 3.0)], false);
    assert_eq!(
        verdict(&slower_waits, std::slice::from_ref(&every_wait)).standing,
        StressProjectStandingAgainstBaselines::Fail
    );
    for counts in [None, Some(CpuWaitCounted::EachFramesSubmissionAlone)] {
        let baselines = [Baseline {
            cpu_wait_counts: counts,
            ..every_wait.clone()
        }];
        let read = verdict(&slower_waits, &baselines);
        assert_eq!(
            read.standing,
            StressProjectStandingAgainstBaselines::Pass,
            "{counts:?}"
        );
        let compared: Vec<SpeedGateMetric> = read.against[0]
            .metrics
            .iter()
            .map(|comparison| comparison.metric)
            .collect();
        assert_eq!(
            compared,
            [
                SpeedGateMetric::Frames,
                SpeedGateMetric::FramePeriodMedian,
                SpeedGateMetric::FramePeriodP99,
                SpeedGateMetric::CpuOffTheWaitMedian,
            ]
        );
        let text = Verdict {
            stress_projects: vec![read],
        }
        .markdown(&baselines);
        assert!(text.contains("Its CPU wait is not compared"), "{text}");
    }
    let text = Verdict::default().markdown(&[every_wait]);
    assert!(!text.contains("not compared"), "{text}");
}

/// An unchanged run whose median frame period landed a beat later passes where the baseline's
/// frames missed beats, whichever beat the baseline's own median landed on.
///
/// Mental-revert: decided from the baseline's median, 17.3 ms gets no extra beat and the run
/// fails.
#[test]
fn a_run_of_a_scene_that_misses_beats_passes_with_its_median_a_beat_later() {
    let at_4k = |median_ms| GatedMetrics {
        frame_period_median_ms: median_ms,
        frame_period_p99_ms: 34.2,
        ticks_not_run_a_frame: Some(0.5),
        ..metrics(399.0, 0.0)
    };
    assert_eq!(
        verdict(
            &measured_run(vec![at_4k(32.5)], false),
            &[baseline("main", false, vec![at_4k(17.3)])]
        )
        .standing,
        StressProjectStandingAgainstBaselines::Pass
    );
}
