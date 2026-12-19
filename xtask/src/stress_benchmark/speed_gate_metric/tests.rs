// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

fn metrics(frames: f64, cpu_wait_median_ms: f64, cpu_off: Option<f64>) -> GatedMetrics {
    GatedMetrics {
        frames,
        frame_period_median_ms: 16.0,
        frame_period_p99_ms: 17.0,
        cpu_wait_median_ms,
        cpu_wait_over_gpu_time: Some(cpu_wait_median_ms / 6.0),
        cpu_off_the_wait_median_ms: cpu_off,
    }
}

#[test]
fn a_median_of_an_even_count_is_the_mean_of_the_middle_two() {
    assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
    assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
    assert_eq!(median(Vec::new()), None);
}

/// Every metric is read and set through the one list, so a metric added to it is ranked and
/// taken as a median like the rest.
#[test]
fn each_metric_reads_back_what_it_sets() {
    for metric in SpeedGateMetric::ALL {
        let mut written = metrics(1.0, 1.0, Some(1.0));
        metric.set(&mut written, Some(42.0));
        assert_eq!(metric.of(&written), Some(42.0), "{metric:?}");
    }
}

#[test]
fn each_metric_s_median_is_taken_alone_and_one_absent_from_a_run_is_absent() {
    let medians = GatedMetrics::median_of(&[
        metrics(620.0, 9.0, Some(4.0)),
        metrics(624.0, 6.0, None),
        metrics(622.0, 6.5, Some(5.0)),
    ])
    .unwrap();
    assert_eq!(medians.frames, 622.0);
    assert_eq!(medians.cpu_wait_median_ms, 6.5);
    assert_eq!(medians.cpu_off_the_wait_median_ms, None);
    assert_eq!(GatedMetrics::median_of(&[]), None);
}

#[test]
fn ranking_sorts_each_metric_on_its_own() {
    let ranked = ranked(&[
        metrics(621.0, 9.0, Some(4.0)),
        metrics(620.0, 6.0, Some(5.0)),
    ]);
    assert_eq!(
        (
            ranked[0].frames,
            ranked[0].cpu_wait_median_ms,
            ranked[0].cpu_off_the_wait_median_ms
        ),
        (620.0, 6.0, Some(4.0))
    );
    assert_eq!(
        (
            ranked[1].frames,
            ranked[1].cpu_wait_median_ms,
            ranked[1].cpu_off_the_wait_median_ms
        ),
        (621.0, 9.0, Some(5.0))
    );
}

/// Each metric names its own tolerance, so no list ties the two by position.
///
/// Mental-revert: a metric added to `ALL` out of step with a separate tolerance list is held to
/// another metric's tolerance.
#[test]
fn each_metric_s_tolerance_is_its_own() {
    for metric in SpeedGateMetric::ALL {
        assert_eq!(metric.tolerance(ProjectBeat::DEFAULT).metric, metric);
    }
    let cpu_off = SpeedGateMetric::CpuOffTheWaitMedian.tolerance(ProjectBeat::DEFAULT);
    assert_eq!((cpu_off.relative, cpu_off.absolute), (0.30, 0.5));
}

/// Runs of one commit have medians a beat apart where frames miss beats, which a baseline median
/// past 25 ms stands for.
///
/// Mental-revert: without the beat, a run at 83 ms fails against a baseline of 67 ms though it
/// drew as many frames.
#[test]
fn a_median_frame_period_may_land_one_beat_later_only_past_a_baseline_of_one_and_a_half_beats() {
    let period = SpeedGateMetric::FramePeriodMedian.tolerance(ProjectBeat::DEFAULT);
    assert!(period.within(82.96, 67.34));
    assert!(!period.within(99.6, 67.34), "two beats later is slower");
    assert!(
        !period.within(33.3, 16.7),
        "a frame that fit in the beat and no longer does is slower"
    );
    assert!(!period.within(40.0, 24.9));
    assert!(period.within(40.0, 25.1));
    assert!(
        period
            .describe()
            .ends_with("+ 16.7 where the baseline's is over 25.0"),
        "{}",
        period.describe()
    );
    let frames = SpeedGateMetric::Frames.tolerance(ProjectBeat::DEFAULT);
    assert!(frames.within(132.0, 135.0));
    assert!(!frames.within(120.0, 135.0));
}

/// On a 30/1 beat a median frame period may land one 33.3 ms beat later, past a baseline of
/// one and a half of those beats.
///
/// Mental-revert: judge every run on the default beat, and a 30/1 run whose 100 ms median
/// landed a beat after its baseline's 66.7 ms fails as slower.
#[test]
fn a_median_frame_period_is_judged_on_the_beat_of_the_runs_compared() {
    let thirty = ProjectBeat::new(30, 1).unwrap();
    let period = SpeedGateMetric::FramePeriodMedian.tolerance(thirty);

    assert!((period.beat_period_ms - 1_000.0 / 30.0).abs() < 1e-9);
    assert!(period.within(100.0, 66.7));
    assert!(
        !period.within(40.0, 33.4),
        "past the baseline within one and a half beats"
    );
    assert!(
        !SpeedGateMetric::FramePeriodMedian
            .tolerance(ProjectBeat::DEFAULT)
            .within(100.0, 66.7)
    );
}
