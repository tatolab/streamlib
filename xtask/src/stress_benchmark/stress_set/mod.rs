// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The stress set: what the gate does with each stress project beyond comparing it, as
//! `stress-set.json` beside the comp documents says. A stress project it does not name is gated,
//! on the default warm-up.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

/// Where the stress set is, from the repository root.
pub const STRESS_SET_PATH: &str = "tests/project-on-runtime/stress-projects/stress-set.json";

/// What the gate does with one stress project.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StressSetEntry {
    /// The issue the stress project is reported, not gated, until.
    pub report_only_until: Option<String>,
    /// Its warm-up, when it needs longer than the default to settle.
    pub warm_up_seconds: Option<f64>,
}

/// The stress set.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StressSet {
    pub stress_projects: BTreeMap<String, StressSetEntry>,
}

impl StressSet {
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_str(
            &std::fs::read_to_string(path)
                .with_context(|| format!("reading the stress set {}", path.display()))?,
        )
        .with_context(|| format!("reading the stress set {}", path.display()))
    }

    /// The issue `stress_project` is reported only until, when it is held from the gate.
    pub fn report_only_until(&self, stress_project: &str) -> Option<&str> {
        self.stress_projects
            .get(stress_project)?
            .report_only_until
            .as_deref()
    }

    /// `stress_project`'s own warm-up, when it has one.
    pub fn warm_up_seconds(&self, stress_project: &str) -> Option<f64> {
        self.stress_projects.get(stress_project)?.warm_up_seconds
    }
}

#[cfg(test)]
mod tests;
