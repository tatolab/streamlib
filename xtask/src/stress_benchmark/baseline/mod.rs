// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A committed baseline: the gated metrics of each stress project's Scene Renders, the medians
//! of several runs of one commit, beside what they were measured on and why they were taken. A
//! pull request's measurement is compared with it.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::measurement::{FrameProgramEpochs, SceneRenderMeasurement, StressProjectMeasurement};
use super::results::RESULTS_SCHEMA_VERSION;
use crate::build_runtime::RuntimeUnitBuildProfile;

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
    /// The median of each frame's whole frame less its CPU wait.
    pub cpu_off_the_wait_median_ms: Option<f64>,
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
            cpu_off_the_wait_median_ms: Some(render.cpu_off_the_wait.median_ms),
        }
    }

    /// Each metric's median over `runs`; a metric absent from any run is absent. `None` for no
    /// runs.
    pub fn median_of(runs: &[GatedMetrics]) -> Option<Self> {
        let of = |pick: fn(&GatedMetrics) -> f64| median(runs.iter().map(pick).collect());
        let of_any = |pick: fn(&GatedMetrics) -> Option<f64>| -> Option<f64> {
            median(runs.iter().map(pick).collect::<Option<Vec<f64>>>()?)
        };
        Some(Self {
            frames: of(|metrics| metrics.frames)?,
            frame_period_median_ms: of(|metrics| metrics.frame_period_median_ms)?,
            frame_period_p99_ms: of(|metrics| metrics.frame_period_p99_ms)?,
            cpu_wait_median_ms: of(|metrics| metrics.cpu_wait_median_ms)?,
            cpu_wait_over_gpu_time: of_any(|metrics| metrics.cpu_wait_over_gpu_time),
            cpu_off_the_wait_median_ms: of_any(|metrics| metrics.cpu_off_the_wait_median_ms),
        })
    }
}

/// `renders`' metrics ranked: each metric's values sorted from least to most across the Scene
/// Renders, the first entry holding each metric's least. Like Scene Renders sharing a GPU take
/// turns being the one that waits, and which drew first changes from run to run, so runs and
/// baselines are compared rank by rank, never place by place.
pub fn ranked(renders: &[GatedMetrics]) -> Vec<GatedMetrics> {
    let mut ranked = renders.to_vec();
    let sorted = |pick: fn(&GatedMetrics) -> f64| -> Vec<f64> {
        let mut values: Vec<f64> = renders.iter().map(pick).collect();
        values.sort_by(f64::total_cmp);
        values
    };
    let sorted_any = |pick: fn(&GatedMetrics) -> Option<f64>| -> Option<Vec<f64>> {
        let mut values = renders.iter().map(pick).collect::<Option<Vec<f64>>>()?;
        values.sort_by(f64::total_cmp);
        Some(values)
    };
    let frames = sorted(|metrics| metrics.frames);
    let frame_period_median_ms = sorted(|metrics| metrics.frame_period_median_ms);
    let frame_period_p99_ms = sorted(|metrics| metrics.frame_period_p99_ms);
    let cpu_wait_median_ms = sorted(|metrics| metrics.cpu_wait_median_ms);
    let cpu_wait_over_gpu_time = sorted_any(|metrics| metrics.cpu_wait_over_gpu_time);
    let cpu_off_the_wait_median_ms = sorted_any(|metrics| metrics.cpu_off_the_wait_median_ms);
    for (rank, metrics) in ranked.iter_mut().enumerate() {
        metrics.frames = frames[rank];
        metrics.frame_period_median_ms = frame_period_median_ms[rank];
        metrics.frame_period_p99_ms = frame_period_p99_ms[rank];
        metrics.cpu_wait_median_ms = cpu_wait_median_ms[rank];
        if let Some(values) = &cpu_wait_over_gpu_time {
            metrics.cpu_wait_over_gpu_time = Some(values[rank]);
        }
        if let Some(values) = &cpu_off_the_wait_median_ms {
            metrics.cpu_off_the_wait_median_ms = Some(values[rank]);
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

/// One stress project in a baseline: its Scene Renders' gated metrics, ranked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineStressProject {
    pub scene_renders: Vec<GatedMetrics>,
}

/// A committed baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    pub schema_version: u32,
    /// What the baseline stands for, as the gate names it.
    pub label: String,
    /// Why the baseline was taken, or taken again.
    pub reason: String,
    pub captured_at_commit: Option<String>,
    /// When it was captured, as a date.
    pub captured_on: Option<String>,
    pub device: Option<String>,
    pub driver: Option<String>,
    pub build_profile: Option<RuntimeUnitBuildProfile>,
    /// Whether a stress project's metrics are of runs on a GPU another process computed on, as
    /// none of its runs was on an idle GPU.
    pub gpu_shared: bool,
    /// How many runs each stress project's metrics are the medians of.
    pub runs: usize,
    pub stress_projects: BTreeMap<String, BaselineStressProject>,
}

impl Baseline {
    /// The baseline at `path`, refused for a layout it does not read or a missing reason.
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading the baseline {}", path.display()))?;
        let version: serde_json::Value = serde_json::from_str(&text)
            .with_context(|| format!("the baseline {} is not JSON", path.display()))?;
        anyhow::ensure!(
            version["schema_version"] == RESULTS_SCHEMA_VERSION,
            "the baseline {} has schema version {}; this benchmark reads {RESULTS_SCHEMA_VERSION}",
            path.display(),
            version["schema_version"]
        );
        let baseline: Self = serde_json::from_str(&text)
            .with_context(|| format!("reading the baseline {}", path.display()))?;
        anyhow::ensure!(
            !baseline.reason.trim().is_empty(),
            "the baseline {} gives no reason it was taken",
            path.display()
        );
        Ok(baseline)
    }
}

/// What a baseline is written from beside the runs: what it stands for, why, and what the runs
/// were measured on.
pub struct BaselineCapture<'a> {
    pub label: &'a str,
    pub reason: &'a str,
    pub captured_at_commit: Option<String>,
    pub captured_on: Option<String>,
    pub device: Option<String>,
    pub driver: Option<String>,
    pub build_profile: Option<RuntimeUnitBuildProfile>,
}

impl Baseline {
    /// The baseline of `runs`, each stress project's measured runs, its metrics the medians over
    /// its runs on an idle GPU, or over all when none was, of its Scene Renders' ranked metrics;
    /// refused unless every run of a stress
    /// project has the same number of Scene Renders.
    pub fn of_runs(
        capture: BaselineCapture<'_>,
        runs: &BTreeMap<String, Vec<StressProjectMeasurement>>,
    ) -> Result<Self> {
        let mut stress_projects = BTreeMap::new();
        let mut gpu_shared = false;
        let mut most_runs = 0;
        for (name, measured) in runs {
            let renders = measured
                .first()
                .with_context(|| format!("{name} has no measured run"))?
                .scene_renders
                .len();
            anyhow::ensure!(
                measured
                    .iter()
                    .all(|run| run.scene_renders.len() == renders),
                "the runs of {name} drew with different numbers of Scene Renders"
            );
            most_runs = most_runs.max(measured.len());
            // The runs on an idle GPU when there are any, as the gate reads a pull request's.
            let on_an_idle_gpu: Vec<&StressProjectMeasurement> = measured
                .iter()
                .filter(|run| run.gpu_shared_with.is_empty())
                .collect();
            let read: Vec<&StressProjectMeasurement> = if on_an_idle_gpu.is_empty() {
                gpu_shared = true;
                measured.iter().collect()
            } else {
                on_an_idle_gpu
            };
            let ranked_runs: Vec<Vec<GatedMetrics>> = read
                .iter()
                .map(|run| {
                    ranked(
                        &run.scene_renders
                            .iter()
                            .map(GatedMetrics::of)
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            let scene_renders = (0..renders)
                .map(|rank| {
                    let of_each_run: Vec<GatedMetrics> =
                        ranked_runs.iter().map(|run| run[rank]).collect();
                    GatedMetrics::median_of(&of_each_run).context("a run measured")
                })
                .collect::<Result<Vec<_>>>()?;
            stress_projects.insert(name.clone(), BaselineStressProject { scene_renders });
        }
        Ok(Self {
            schema_version: RESULTS_SCHEMA_VERSION,
            label: capture.label.to_owned(),
            reason: capture.reason.to_owned(),
            captured_at_commit: capture.captured_at_commit,
            captured_on: capture.captured_on,
            device: capture.device,
            driver: capture.driver,
            build_profile: capture.build_profile,
            gpu_shared,
            runs: most_runs,
            stress_projects,
        })
    }
}

/// Whether a Scene Render declared its frame program again on more than half its frames: a
/// program that is never retained, whatever the timings say. `None` when no record names an
/// epoch, which passes.
pub fn redeclared_on_most_frames(frame_program: Option<&FrameProgramEpochs>) -> Option<bool> {
    frame_program.map(|epochs| epochs.rises * 2 > epochs.frames)
}

#[cfg(test)]
pub(crate) mod tests;
