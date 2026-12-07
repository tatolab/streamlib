// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! LPIPS on the stills and ColorVideoVDP on the clip, which are learned models with no Rust
//! implementation: `scripts/render_score_learned_metrics.py` runs them under `uv`, from one job
//! file to one result file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The script, from the repository root.
const LEARNED_METRICS_SCRIPT: &str = "scripts/render_score_learned_metrics.py";

/// The pictures the script scores.
#[derive(Debug, Serialize)]
pub struct LearnedMetricsJob {
    pub stills: Vec<LearnedMetricsStill>,
    pub clip: Option<LearnedMetricsClip>,
}

/// One capture and its reference, named as the result names its LPIPS.
#[derive(Debug, Serialize)]
pub struct LearnedMetricsStill {
    pub name: String,
    pub reference: PathBuf,
    pub capture: PathBuf,
    pub mask: Option<PathBuf>,
}

/// The two clips, frame by frame.
#[derive(Debug, Serialize)]
pub struct LearnedMetricsClip {
    pub reference: Vec<PathBuf>,
    pub capture: Vec<PathBuf>,
    pub frames_per_second: u32,
}

/// What the script measured.
#[derive(Debug, Deserialize, PartialEq)]
pub struct LearnedMetricsResult {
    pub stills: BTreeMap<String, f64>,
    pub clip: Option<LearnedClipResult>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct LearnedClipResult {
    pub color_video_vdp_jod: f64,
}

impl LearnedMetricsJob {
    /// Run the script on this job from `repository_root`, keeping its files in `work_directory`.
    pub fn run(
        &self,
        repository_root: &Path,
        work_directory: &Path,
    ) -> Result<LearnedMetricsResult> {
        let job_path = work_directory.join("learned-metrics-job.json");
        let result_path = work_directory.join("learned-metrics-result.json");
        std::fs::write(&job_path, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("writing {}", job_path.display()))?;
        let status = std::process::Command::new("uv")
            .args(["run", "--script"])
            .arg(repository_root.join(LEARNED_METRICS_SCRIPT))
            .arg(&job_path)
            .arg(&result_path)
            .status()
            .context("running uv; install it, or pass --without-learned-metrics")?;
        anyhow::ensure!(
            status.success(),
            "{LEARNED_METRICS_SCRIPT} failed ({status})"
        );
        LearnedMetricsResult::read(&result_path)
    }
}

impl LearnedMetricsResult {
    pub fn read(result_path: &Path) -> Result<Self> {
        let result_text = std::fs::read_to_string(result_path)
            .with_context(|| format!("reading {}", result_path.display()))?;
        serde_json::from_str(&result_text)
            .with_context(|| format!("{} is not a learned-metrics result", result_path.display()))
    }
}

#[cfg(test)]
mod tests;
