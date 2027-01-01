// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The stress set: what the gate does with each stress project beyond comparing it, as
//! `stress-set.json` beside the comp documents says. A stress project it does not name is gated,
//! on the default warm-up.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

/// Where the stress set is, from the repository root.
pub const STRESS_SET_PATH: &str = "tests/project-on-runtime/stress-projects/stress-set.json";

/// What the gate does with one stress project.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StressSetEntry {
    /// The issue the stress project is reported, not gated, until.
    pub report_only_until: Option<String>,
    /// The issue the stress project's unpaced run is left out until, when only that run cannot
    /// yet be gated.
    pub unpaced_run_left_out_until: Option<String>,
    /// Its warm-up, when it needs longer than the default to settle.
    pub warm_up: Option<Duration>,
    /// The types, as its comp document spells them, of its nodes that run at a rate of their own.
    /// Every other node is taken to be on the project's beat.
    pub node_types_off_the_beat: Vec<String>,
}

/// One stress project as `stress-set.json` writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StressSetEntryOnDisk {
    report_only_until: Option<String>,
    unpaced_run_left_out_until: Option<String>,
    warm_up_seconds: Option<f64>,
    #[serde(default)]
    node_types_off_the_beat: Vec<String>,
}

/// `stress-set.json` as it is written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StressSetOnDisk {
    stress_projects: BTreeMap<String, StressSetEntryOnDisk>,
}

/// The stress set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StressSet {
    pub stress_projects: BTreeMap<String, StressSetEntry>,
}

impl StressSet {
    /// The stress set at `path`, refused for a warm-up that is no number of seconds.
    pub fn read(path: &Path) -> Result<Self> {
        let on_disk: StressSetOnDisk = serde_json::from_str(
            &std::fs::read_to_string(path)
                .with_context(|| format!("reading the stress set {}", path.display()))?,
        )
        .with_context(|| format!("reading the stress set {}", path.display()))?;
        let stress_projects = on_disk
            .stress_projects
            .into_iter()
            .map(|(stress_project, entry)| {
                let warm_up = entry
                    .warm_up_seconds
                    .map(Duration::try_from_secs_f64)
                    .transpose()
                    .with_context(|| {
                        format!(
                            "{stress_project}'s warm-up in the stress set {} is no number of \
                             seconds",
                            path.display()
                        )
                    })?;
                Ok((
                    stress_project,
                    StressSetEntry {
                        report_only_until: entry.report_only_until,
                        unpaced_run_left_out_until: entry.unpaced_run_left_out_until,
                        warm_up,
                        node_types_off_the_beat: entry.node_types_off_the_beat,
                    },
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self { stress_projects })
    }

    /// The issue `stress_project` is reported only until, when it is held from the gate.
    pub fn report_only_until(&self, stress_project: &str) -> Option<&str> {
        self.stress_projects
            .get(stress_project)?
            .report_only_until
            .as_deref()
    }

    /// Whether `stress_project` runs unpaced when asked: not while it is held from the gate, nor
    /// while its unpaced run is left out until an issue.
    pub fn runs_unpaced(&self, stress_project: &str) -> bool {
        self.stress_projects
            .get(stress_project)
            .is_none_or(|entry| {
                entry.report_only_until.is_none() && entry.unpaced_run_left_out_until.is_none()
            })
    }

    /// `stress_project`'s own warm-up, when it has one.
    pub fn warm_up(&self, stress_project: &str) -> Option<Duration> {
        self.stress_projects.get(stress_project)?.warm_up
    }

    /// The types of `stress_project`'s nodes that run off the project's beat.
    pub fn node_types_off_the_beat(&self, stress_project: &str) -> &[String] {
        self.stress_projects
            .get(stress_project)
            .map_or(&[], |entry| &entry.node_types_off_the_beat)
    }
}

#[cfg(test)]
mod tests;
