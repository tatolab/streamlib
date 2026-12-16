// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stress benchmark run's results: what was measured on, each stress project's measurement or
//! why it failed, keyed by the stress project's name, and the Markdown table a pull request
//! shows them in.

use std::collections::BTreeMap;

use serde::Serialize;

use super::measurement::{Spread, StressProjectMeasurement};
use crate::build_runtime::RuntimeUnitBuildProfile;

/// The version of the results' layout, written beside them so a reader such as a comparison
/// with a baseline can refuse a layout it does not read.
pub const RESULTS_SCHEMA_VERSION: u32 = 2;

/// What a run was measured on.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MeasuredOn {
    /// The checkout's commit.
    pub commit: Option<String>,
    /// Whether the checkout's tracked files differed from its commit.
    pub uncommitted_changes: bool,
    /// The runtime unit's build profile.
    pub build_profile: Option<RuntimeUnitBuildProfile>,
    /// The Vulkan device the runtime drew on.
    pub device: Option<String>,
    /// The GPU driver's version.
    pub driver: Option<String>,
}

/// How one stress project's run ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum StressProjectOutcome {
    Measured(StressProjectMeasurement),
    Failed { why: String },
}

/// A stress benchmark run's results.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StressBenchmarkResults {
    pub schema_version: u32,
    #[serde(flatten)]
    pub measured_on: MeasuredOn,
    pub stress_projects: BTreeMap<String, StressProjectOutcome>,
}

impl StressBenchmarkResults {
    pub fn new(measured_on: MeasuredOn) -> Self {
        Self {
            schema_version: RESULTS_SCHEMA_VERSION,
            measured_on,
            stress_projects: BTreeMap::new(),
        }
    }

    /// The stress projects that failed, by name.
    pub fn failed(&self) -> Vec<&str> {
        self.stress_projects
            .iter()
            .filter(|(_, outcome)| matches!(outcome, StressProjectOutcome::Failed { .. }))
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// The results as a Markdown table, one row a Scene Render, under what they were measured
    /// on, with each failed stress project and why below it.
    pub fn markdown_summary(&self) -> String {
        let named = |value: Option<&str>| value.unwrap_or("unknown").to_owned();
        let on = &self.measured_on;
        let mut lines = vec![
            "### Stress benchmark".to_owned(),
            String::new(),
            format!(
                "Commit `{}`{}, a {} runtime unit, on {} with driver {}.",
                named(on.commit.as_deref()),
                if on.uncommitted_changes {
                    " with uncommitted changes"
                } else {
                    ""
                },
                named(on.build_profile.map(RuntimeUnitBuildProfile::name)),
                named(on.device.as_deref()),
                named(on.driver.as_deref())
            ),
        ];
        if on.build_profile != Some(RuntimeUnitBuildProfile::Release) {
            lines.push(String::new());
            lines.push(
                "These timings are of a unit not built for release, so they are not comparable \
                 with a release unit's."
                    .to_owned(),
            );
        }
        lines.extend([
            String::new(),
            "Times in ms, median / p99. CPU wait is each frame's wait on the GPU for its \
             submission; CPU wait / GPU time is the ratio of their medians."
                .to_owned(),
            String::new(),
            "| stress project | Scene Render | frames | frame period | CPU wait | CPU wait / GPU \
             time | whole frame | GPU time | gaps | GPU busy | program epoch |"
                .to_owned(),
            "|---|---|---|---|---|---|---|---|---|---|---|".to_owned(),
        ]);
        let mut failures = Vec::new();
        for (name, outcome) in &self.stress_projects {
            let measurement = match outcome {
                StressProjectOutcome::Measured(measurement) => measurement,
                StressProjectOutcome::Failed { why } => {
                    failures.push(format!("- **{name}** failed: {why}"));
                    continue;
                }
            };
            for render in &measurement.scene_renders {
                lines.push(format!(
                    "| {name} | {} | {} | {} | {} | {} | {:.2} | {:.2} | {} | {:.0}% | {} |",
                    render.scene_render,
                    render.frames,
                    median_and_p99(&render.frame_period),
                    median_and_p99(&render.cpu_wait),
                    render
                        .cpu_wait_over_gpu_time
                        .map_or_else(|| "–".to_owned(), |ratio| format!("{ratio:.3}")),
                    render.whole_frame.median_ms,
                    render.gpu_time.median_ms,
                    render.gaps,
                    measurement.scene_render_gpu_busy_share * 100.0,
                    render.frame_program.map_or_else(
                        || "–".to_owned(),
                        |epochs| format!(
                            "{} → {}, {} rises",
                            epochs.first_epoch, epochs.last_epoch, epochs.rises
                        )
                    ),
                ));
            }
        }
        if !failures.is_empty() {
            lines.push(String::new());
            lines.extend(failures);
        }
        lines.join("\n") + "\n"
    }
}

/// The driver version `nvidia-smi --query-gpu=driver_version --format=csv,noheader` printed:
/// its first GPU's.
pub fn driver_version_in(nvidia_smi_output: &str) -> Option<String> {
    nvidia_smi_output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// A spread's median and 99th percentile, in milliseconds.
fn median_and_p99(spread: &Spread) -> String {
    format!("{:.2} / {:.2}", spread.median_ms, spread.p99_ms)
}

#[cfg(test)]
mod tests;
