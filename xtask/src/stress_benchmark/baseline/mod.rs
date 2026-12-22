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
pub const BASELINE_SCHEMA_VERSION: u32 = 4;

/// The layout before, still read: it does not say which waits its CPU wait counts. The gate takes
/// its baselines from the base branch, so the pull request that brings a layout is judged against
/// baselines of the one before.
const BASELINE_SCHEMA_VERSION_BEFORE: u32 = 3;

/// Which waits on the GPU a baseline's CPU wait counts. Only like counts are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuWaitCounted {
    /// Every wait of the engine on the GPU for the node from one frame to the next, as a
    /// measurement counts.
    EveryWaitOnTheGpu,
    /// The time from each frame's submit to its answer, and no other wait.
    EachFramesSubmissionAlone,
}

/// One stress project in a baseline: its Scene Renders' gated metrics, ranked, and whether they
/// are of runs on a shared GPU.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineStressProject {
    pub scene_renders: Vec<GatedMetrics>,
    /// Whether none of its runs was on an idle GPU; absent in a baseline written before each
    /// stress project said so, which reads the baseline-wide flag instead.
    #[serde(default)]
    pub gpu_shared: Option<bool>,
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
    /// Whether some stress project's metrics are of runs on a GPU another process computed on,
    /// as none of its runs was on an idle GPU; each stress project says whether it is.
    pub gpu_shared: bool,
    /// The measured window of the runs it was taken from, which the frames it holds count over.
    pub measured_seconds: f64,
    /// How many runs each stress project's metrics are the medians of.
    pub runs: usize,
    /// Which waits its CPU wait counts; absent from the layout before, which did not say.
    #[serde(default)]
    pub cpu_wait_counts: Option<CpuWaitCounted>,
    pub stress_projects: BTreeMap<String, BaselineStressProject>,
}

impl Baseline {
    /// Whether `stress_project`'s metrics are of runs on a shared GPU: as it says, or, in a
    /// baseline written before each stress project said so, as the baseline says.
    pub fn stress_project_was_on_a_shared_gpu(&self, stress_project: &str) -> bool {
        self.stress_projects
            .get(stress_project)
            .and_then(|of_the_project| of_the_project.gpu_shared)
            .unwrap_or(self.gpu_shared)
    }

    /// Why a measurement's CPU wait is not compared with this baseline's; `None` where both count
    /// every wait on the GPU.
    pub fn why_its_cpu_wait_is_not_compared(&self) -> Option<&'static str> {
        match self.cpu_wait_counts {
            Some(CpuWaitCounted::EveryWaitOnTheGpu) => None,
            Some(CpuWaitCounted::EachFramesSubmissionAlone) => Some(
                "Its CPU wait is not compared: it counts each frame's submission alone, and a \
                 measurement counts every wait on the GPU",
            ),
            None => Some(
                "Its CPU wait is not compared: it does not say which waits it counts, and a \
                 measurement counts every wait on the GPU",
            ),
        }
    }

    /// The baseline at `path`, refused for a layout it does not read or a missing reason.
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading the baseline {}", path.display()))?;
        let version: serde_json::Value = serde_json::from_str(&text)
            .with_context(|| format!("the baseline {} is not JSON", path.display()))?;
        anyhow::ensure!(
            [BASELINE_SCHEMA_VERSION, BASELINE_SCHEMA_VERSION_BEFORE]
                .iter()
                .any(|read| version["schema_version"] == *read),
            "the baseline {} has schema version {}; this benchmark reads {BASELINE_SCHEMA_VERSION} \
             and {BASELINE_SCHEMA_VERSION_BEFORE}",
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
        anyhow::ensure!(
            baseline.schema_version == BASELINE_SCHEMA_VERSION_BEFORE
                || baseline.cpu_wait_counts.is_some(),
            "the baseline {} does not say which waits its CPU wait counts, as cpu_wait_counts",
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
    /// refused unless every run of a stress project has the same number of Scene Renders.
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
            anyhow::ensure!(
                !measured.iter().any(|run| run
                    .gpu_shared_with
                    .iter()
                    .any(|user| super::gpu_sharing::is_an_unknown_user(user))),
                "the GPU's users could not be sampled during a run of {name}, so whether its \
                 baseline was measured on a shared GPU is unknown; capture it again once \
                 sampling works"
            );
            most_runs = most_runs.max(measured.len());
            // Read as the gate reads a pull request's runs: those on an idle GPU when there are
            // any.
            let read = GatedRuns::of_measurements(&measured.iter().collect::<Vec<_>>(), Vec::new());
            let project_on_a_shared_gpu = read.idle_runs == 0;
            gpu_shared |= project_on_a_shared_gpu;
            measured_seconds = measured_seconds.or(read.measured_seconds);
            stress_projects.insert(
                name.clone(),
                BaselineStressProject {
                    scene_renders: read.scene_renders,
                    gpu_shared: Some(project_on_a_shared_gpu),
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
            cpu_wait_counts: Some(CpuWaitCounted::EveryWaitOnTheGpu),
            stress_projects,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
