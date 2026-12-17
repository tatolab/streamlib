// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A committed baseline: the gated metrics of each stress project's Scene Renders, the medians
//! of several runs of one commit, beside what they were measured on and why they were taken. A
//! pull request's measurement is compared with it.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::measurement::StressProjectMeasurement;
use super::speed_gate_metric::GatedMetrics;
use super::verdict::GatedRuns;
use crate::build_runtime::RuntimeUnitBuildProfile;

/// The version of a baseline's layout, written in it so the gate refuses a layout it does not
/// read.
pub const BASELINE_SCHEMA_VERSION: u32 = 3;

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
    /// The measured window of the runs it was taken from, which the frames it holds count over.
    pub measured_seconds: f64,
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
            version["schema_version"] == BASELINE_SCHEMA_VERSION,
            "the baseline {} has schema version {}; this benchmark reads {BASELINE_SCHEMA_VERSION}",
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
        let mut measured_seconds = None;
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
            // Read as the gate reads a pull request's runs: those on an idle GPU when there are
            // any.
            let read = GatedRuns::of_measurements(&measured.iter().collect::<Vec<_>>(), Vec::new());
            gpu_shared |= read.idle_runs == 0;
            measured_seconds = measured_seconds.or(read.measured_seconds);
            stress_projects.insert(
                name.clone(),
                BaselineStressProject {
                    scene_renders: read.scene_renders,
                },
            );
        }
        Ok(Self {
            schema_version: BASELINE_SCHEMA_VERSION,
            label: capture.label.to_owned(),
            reason: capture.reason.to_owned(),
            captured_at_commit: capture.captured_at_commit,
            captured_on: capture.captured_on,
            device: capture.device,
            driver: capture.driver,
            build_profile: capture.build_profile,
            gpu_shared,
            measured_seconds: measured_seconds.context("no stress project measured")?,
            runs: most_runs,
            stress_projects,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
