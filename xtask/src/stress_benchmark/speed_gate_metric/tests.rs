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
        ticks_not_run_a_frame: None,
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

/// The metrics of a Scene Render that drew `frames` at a median of `median_ms`, with
/// `ticks_not_run` between them.
fn paced(frames: f64, median_ms: f64, ticks_not_run: Option<f64>) -> GatedMetrics {
    GatedMetrics {
        frame_period_median_ms: median_ms,
        ticks_not_run_a_frame: ticks_not_run.map(|ticks| ticks / frames),
        ..metrics(frames, 0.0, None)
    }
}

/// Whether a median frame period of `measured` is within its limit against `baseline`, judged on
/// `beat`.
fn median_within(beat: ProjectBeat, measured: f64, baseline: &GatedMetrics) -> bool {
    let period = SpeedGateMetric::FramePeriodMedian.tolerance(beat);
    period.within(measured, period.limit(baseline).unwrap())
}

/// Runs of one commit have medians a beat apart where frames miss beats, which the baseline's
/// ticks not run say.
///
/// Mental-revert: decided from the baseline's median, one of 17.3 ms at 4K gets no extra beat,
/// and one of 27 ms gets one though the CPU alone made its frames long.
#[test]
fn a_median_frame_period_may_land_one_beat_later_only_where_the_baseline_missed_beats() {
    let within =
        |measured, baseline: &GatedMetrics| median_within(ProjectBeat::DEFAULT, measured, baseline);
    let instanced = paced(135.0, 67.34, Some(466.0));
    assert!(within(82.96, &instanced));
    assert!(!within(99.6, &instanced), "two beats later is slower");
    assert!(within(32.5, &paced(399.0, 17.3, Some(200.0))));
    let moving_cubes = paced(368.0, 27.0, Some(0.0));
    assert!(within(30.0, &moving_cubes));
    assert!(!within(33.3, &moving_cubes));
    assert!(
        !within(33.3, &paced(600.0, 16.7, Some(2.0))),
        "a tick dropped now and then is not a scene that misses beats"
    );
    assert!(
        within(82.96, &paced(135.0, 67.34, None)) && !within(32.5, &paced(399.0, 17.3, None)),
        "a baseline that does not say is judged by whether its median is over one and a half beats"
    );
    let period = SpeedGateMetric::FramePeriodMedian.tolerance(ProjectBeat::DEFAULT);
    assert!(
        period
            .describe()
            .ends_with("+ 16.7 where the baseline's frames missed beats"),
        "{}",
        period.describe()
    );
}

/// On a 30/1 beat a median frame period may land one 33.3 ms beat later.
///
/// Mental-revert: judge every run on the default beat, and a 30/1 run whose 100 ms median
/// landed a beat after its baseline's 66.7 ms fails as slower.
#[test]
fn a_median_frame_period_is_judged_on_the_beat_of_the_runs_compared() {
    let baseline = paced(150.0, 66.7, Some(150.0));
    let thirty = ProjectBeat::new(30, 1).unwrap();
    assert!(median_within(thirty, 100.0, &baseline));
    assert!(!median_within(ProjectBeat::DEFAULT, 100.0, &baseline));
}

/// The ticks not run are kept beside the gated metrics: a median over the runs, absent where any
/// run lacks them, and ranked as the frame periods are.
#[test]
fn the_ticks_not_run_are_taken_as_a_median_and_ranked() {
    let runs = [200.0, 190.0, 203.0].map(|ticks| paced(400.0, 32.5, Some(ticks)));
    let median_of =
        |runs: &[GatedMetrics]| GatedMetrics::median_of(runs).unwrap().ticks_not_run_a_frame;
    assert_eq!(median_of(&runs), Some(0.5));
    assert_eq!(median_of(&[runs[0], paced(399.0, 32.5, None)]), None);
    let places: Vec<(f64, Option<f64>)> = ranked(&[
        paced(300.0, 32.5, Some(150.0)),
        paced(600.0, 16.7, Some(0.0)),
    ])
    .iter()
    .map(|place| (place.frame_period_median_ms, place.ticks_not_run_a_frame))
    .collect();
    assert_eq!(places, [(16.7, Some(0.0)), (32.5, Some(0.5))]);
}

/// Of two Scene Renders drawing at different rates, the one that misses beats is told from the one
/// that does not once each metric is ranked on its own.
///
/// Mental-revert: rank the count of ticks not run beside the frames drawn, and the slow Scene
/// Render's 90 ticks land beside the fast one's 1,000 frames, a share under a tenth.
#[test]
fn ranked_scene_renders_of_unequal_rates_still_say_which_missed_beats() {
    let beat_period_ms = period_ms_of(ProjectBeat::DEFAULT);
    let missed: Vec<(f64, bool)> = ranked(&[
        paced(1000.0, 16.7, Some(10.0)),
        paced(300.0, 33.3, Some(90.0)),
    ])
    .iter()
    .map(|place| {
        (
            place.frame_period_median_ms,
            place.missed_beats(beat_period_ms),
        )
    })
    .collect();
    assert_eq!(missed, [(16.7, false), (33.3, true)]);
}
