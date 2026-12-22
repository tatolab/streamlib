// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The metrics of each Scene Render the speed gate compares, how they are ranked and taken as
//! medians over runs, and how far each may move from its baseline.

use serde::{Deserialize, Serialize};

use super::measurement::SceneRenderMeasurement;
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

use crate::render_score::moving_clip::period_ms_of;

/// The ticks not run for each frame drawn past which a Scene Render is said to miss beats, not to
/// have dropped a tick now and then.
const TICKS_NOT_RUN_A_FRAME_ONCE_BEATS_ARE_MISSED: f64 = 0.1;

/// The median frame period, in beats, past which a baseline that does not say its ticks not run
/// is taken to have missed beats.
const MEDIAN_PERIOD_IN_BEATS_TAKEN_TO_MISS_BEATS: f64 = 1.5;

/// The metrics of one Scene Render a baseline holds and the gate compares, in milliseconds
/// unless named otherwise; a metric the run could not measure is absent.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GatedMetrics {
    /// The frames drawn in the measured window.
    pub frames: f64,
    pub frame_period_median_ms: f64,
    pub frame_period_p99_ms: f64,
    pub cpu_wait_median_ms: f64,
    /// The median CPU wait on the GPU over the median GPU time.
    pub cpu_wait_over_gpu_time: Option<f64>,
    /// The median of each frame's whole frame less what its submission blocked on the GPU.
    pub cpu_off_the_wait_median_ms: Option<f64>,
    /// The frame program's ticks not run for each frame drawn, which says whether the frames
    /// missed beats. A share of one Scene Render's own frames, so it holds its meaning once ranked
    /// apart from them. Not gated itself: the frames drawn are.
    #[serde(default)]
    pub ticks_not_run_a_frame: Option<f64>,
}

impl GatedMetrics {
    /// The gated metrics of one measured Scene Render.
    pub fn of(render: &SceneRenderMeasurement) -> Self {
        Self {
            frames: render.frames as f64,
            frame_period_median_ms: render.frame_period.median_ms,
            frame_period_p99_ms: render.frame_period.p99_ms,
            cpu_wait_median_ms: render.cpu_wait.median_ms,
            cpu_wait_over_gpu_time: render.cpu_wait_over_gpu_time,
            cpu_off_the_wait_median_ms: render.cpu_off_the_wait.map(|spread| spread.median_ms),
            ticks_not_run_a_frame: render
                .ticks_not_run
                .filter(|_| render.frames > 0)
                .map(|ticks| ticks as f64 / render.frames as f64),
        }
    }

    /// Each metric's median over `runs`; a metric absent from any run is absent. `None` for no
    /// runs.
    pub fn median_of(runs: &[GatedMetrics]) -> Option<Self> {
        let mut medians = *runs.first()?;
        for metric in SpeedGateMetric::ALL {
            let values: Option<Vec<f64>> = runs.iter().map(|metrics| metric.of(metrics)).collect();
            metric.set(&mut medians, values.and_then(median));
        }
        let ticks_not_run_a_frame: Option<Vec<f64>> = runs
            .iter()
            .map(|metrics| metrics.ticks_not_run_a_frame)
            .collect();
        medians.ticks_not_run_a_frame = ticks_not_run_a_frame.and_then(median);
        Some(medians)
    }

    /// Whether the frames missed beats of `beat_period_ms`: more than a tenth of a tick was not run
    /// for each frame drawn, or, where the ticks not run were not recorded, as in a baseline of the
    /// layout before, the median frame is longer than one and a half beats.
    pub fn missed_beats(&self, beat_period_ms: f64) -> bool {
        self.ticks_not_run_a_frame.map_or(
            self.frame_period_median_ms
                > MEDIAN_PERIOD_IN_BEATS_TAKEN_TO_MISS_BEATS * beat_period_ms,
            |ticks| ticks > TICKS_NOT_RUN_A_FRAME_ONCE_BEATS_ARE_MISSED,
        )
    }
}

/// `renders`' metrics ranked: each metric's values sorted from least to most across the Scene
/// Renders, the first entry holding each metric's least. Like Scene Renders sharing a GPU take
/// turns being the one that waits, and which drew first changes from run to run, so runs and
/// baselines are compared rank by rank, never place by place. A metric some Scene Render lacks
/// is left as it is.
pub fn ranked(renders: &[GatedMetrics]) -> Vec<GatedMetrics> {
    let mut ranked = renders.to_vec();
    for metric in SpeedGateMetric::ALL {
        let Some(mut values) = renders
            .iter()
            .map(|metrics| metric.of(metrics))
            .collect::<Option<Vec<f64>>>()
        else {
            continue;
        };
        values.sort_by(f64::total_cmp);
        for (metrics, value) in ranked.iter_mut().zip(values) {
            metric.set(metrics, Some(value));
        }
    }
    // Ranked as the frame periods are, which are longest where the most ticks were not run.
    if let Some(mut ticks) = renders
        .iter()
        .map(|metrics| metrics.ticks_not_run_a_frame)
        .collect::<Option<Vec<f64>>>()
    {
        ticks.sort_by(f64::total_cmp);
        for (metrics, ticks) in ranked.iter_mut().zip(ticks) {
            metrics.ticks_not_run_a_frame = Some(ticks);
        }
    }
    ranked
}

/// The median of `values`: the middle one, or the mean of the middle two; `None` for none.
pub fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[middle]
    } else {
        (values[middle - 1] + values[middle]) / 2.0
    })
}

/// One metric the gate compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedGateMetric {
    Frames,
    FramePeriodMedian,
    FramePeriodP99,
    CpuWaitMedian,
    CpuWaitOverGpuTime,
    CpuOffTheWaitMedian,
}

impl SpeedGateMetric {
    /// Whether the metric is of the CPU wait, which is compared only with a baseline counting the
    /// same waits.
    pub fn is_of_the_cpu_wait(self) -> bool {
        matches!(self, Self::CpuWaitMedian | Self::CpuWaitOverGpuTime)
    }
}

impl SpeedGateMetric {
    /// Every metric, in the order the gate's tables list them.
    pub const ALL: [Self; 6] = [
        Self::Frames,
        Self::FramePeriodMedian,
        Self::FramePeriodP99,
        Self::CpuWaitMedian,
        Self::CpuWaitOverGpuTime,
        Self::CpuOffTheWaitMedian,
    ];

    /// The metric's name, as the gate's tables print it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Frames => "frames",
            Self::FramePeriodMedian => "frame period median ms",
            Self::FramePeriodP99 => "frame period p99 ms",
            Self::CpuWaitMedian => "CPU wait median ms",
            Self::CpuWaitOverGpuTime => "CPU wait / GPU time",
            Self::CpuOffTheWaitMedian => "CPU off the wait median ms",
        }
    }

    /// The metric of `metrics`, when it was measured.
    pub fn of(self, metrics: &GatedMetrics) -> Option<f64> {
        match self {
            Self::Frames => Some(metrics.frames),
            Self::FramePeriodMedian => Some(metrics.frame_period_median_ms),
            Self::FramePeriodP99 => Some(metrics.frame_period_p99_ms),
            Self::CpuWaitMedian => Some(metrics.cpu_wait_median_ms),
            Self::CpuWaitOverGpuTime => metrics.cpu_wait_over_gpu_time,
            Self::CpuOffTheWaitMedian => metrics.cpu_off_the_wait_median_ms,
        }
    }

    /// Set the metric of `metrics` to `value`; a metric every run measures keeps its value when
    /// `value` is absent.
    pub fn set(self, metrics: &mut GatedMetrics, value: Option<f64>) {
        let always_measured = match self {
            Self::Frames => &mut metrics.frames,
            Self::FramePeriodMedian => &mut metrics.frame_period_median_ms,
            Self::FramePeriodP99 => &mut metrics.frame_period_p99_ms,
            Self::CpuWaitMedian => &mut metrics.cpu_wait_median_ms,
            Self::CpuWaitOverGpuTime => {
                metrics.cpu_wait_over_gpu_time = value;
                return;
            }
            Self::CpuOffTheWaitMedian => {
                metrics.cpu_off_the_wait_median_ms = value;
                return;
            }
        };
        if let Some(value) = value {
            *always_measured = value;
        }
    }

    /// The metric's tolerance, each at least one and a half times the most it moved between
    /// five runs of one commit on the rig. The CPU wait is gated both in milliseconds and as a
    /// ratio to the GPU time. The 99th percentile frame period moves the most: one run on a
    /// loaded box can spike it by two thirds, so its tolerance is set against the medians of
    /// three runs, which is what a stress project past it is read as once it runs twice more.
    ///
    /// Frame periods are judged on `beat`, the beat of the runs compared.
    pub fn tolerance(self, beat: ProjectBeat) -> SpeedGateMetricTolerance {
        let (relative, absolute) = match self {
            Self::Frames => (0.10, 0.0),
            Self::FramePeriodMedian => (0.10, 0.5),
            Self::FramePeriodP99 => (0.25, 1.0),
            Self::CpuWaitMedian => (0.10, 0.5),
            Self::CpuWaitOverGpuTime => (0.0, 0.05),
            Self::CpuOffTheWaitMedian => (0.30, 0.5),
        };
        SpeedGateMetricTolerance {
            metric: self,
            relative,
            absolute,
            beat_period_ms: period_ms_of(beat),
        }
    }

    /// Whether the metric is gated at `rank` among a project's Scene Renders. The CPU wait is
    /// gated only on the Scene Render that waits least: the others also wait on another Scene
    /// Render's GPU work, which moves from run to run as they take turns.
    pub fn is_gated_at(self, rank: usize) -> bool {
        rank == 1 || !self.is_of_the_cpu_wait()
    }

    /// Whether fewer is worse, as for the frames drawn; more is worse for every other metric.
    fn fewer_is_worse(self) -> bool {
        matches!(self, Self::Frames)
    }
}

/// How far a metric may move the worse way from its baseline: a share of the baseline and an
/// absolute amount past it, which keeps a small metric from failing on noise. The median frame
/// period may move one beat further where the baseline's frames missed beats.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SpeedGateMetricTolerance {
    pub metric: SpeedGateMetric,
    pub relative: f64,
    pub absolute: f64,
    /// The period of the beat the runs compared were on.
    pub beat_period_ms: f64,
}

impl SpeedGateMetricTolerance {
    /// What a median may move past its baseline with nothing slower. Frames that miss beats last
    /// a whole number of them, so runs of one commit have medians a beat apart; the frames drawn
    /// tell a slower run.
    fn period_the_median_may_land_past(&self, baseline: &GatedMetrics) -> f64 {
        if self.metric == SpeedGateMetric::FramePeriodMedian
            && baseline.missed_beats(self.beat_period_ms)
        {
            self.beat_period_ms
        } else {
            0.0
        }
    }

    /// The worst the metric may be against `baseline`; `None` where the baseline lacks it.
    pub fn limit(&self, baseline: &GatedMetrics) -> Option<f64> {
        let baseline_value = self.metric.of(baseline)?;
        Some(if self.metric.fewer_is_worse() {
            baseline_value * (1.0 - self.relative) - self.absolute
        } else {
            baseline_value * (1.0 + self.relative)
                + self.absolute
                + self.period_the_median_may_land_past(baseline)
        })
    }

    /// Whether `measured` is no worse than `limit`.
    pub fn within(&self, measured: f64, limit: f64) -> bool {
        if self.metric.fewer_is_worse() {
            measured >= limit
        } else {
            measured <= limit
        }
    }

    /// The tolerance in words.
    pub fn describe(&self) -> String {
        let (direction, sign) = if self.metric.fewer_is_worse() {
            ("at least", '-')
        } else {
            ("at most", '+')
        };
        let mut past = Vec::new();
        if self.relative > 0.0 {
            past.push(format!("{sign} {:.0}%", self.relative * 100.0));
        }
        if self.absolute > 0.0 {
            past.push(format!("{sign} {}", self.absolute));
        }
        if self.metric == SpeedGateMetric::FramePeriodMedian {
            past.push(format!(
                "+ {:.1} where the baseline's frames missed beats",
                self.beat_period_ms
            ));
        }
        format!(
            "{} {direction} the baseline's {}",
            self.metric.name(),
            past.join(" ")
        )
    }
}

#[cfg(test)]
mod tests;
