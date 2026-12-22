// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The clock a project's spec names, as its graph document writes it and `graph` answers it.

use serde::{Deserialize, Serialize};

use super::{ProjectBeat, ProjectBeatSource};

/// Stream nanoseconds per step a scaled clock takes when its spec names none: one frame at
/// 60 Hz.
pub const DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS: u64 = 16_666_667;

fn default_scaled_project_clock_step_ns() -> u64 {
    DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS
}

/// The clock a project's spec names: the graph document's `clock` key, tagged by its `mode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectClockSpec {
    /// The machine's monotonic clock.
    Real {
        /// The project's frame rate: the beat its continuous nodes follow; 60/1 when absent,
        /// and left out when it is 60/1.
        #[serde(default, skip_serializing_if = "ProjectBeat::is_the_default")]
        beat: ProjectBeat,
        /// What drives the beat: the frames a node's device delivers, or the pictures a presenter
        /// shows, each one tick; the beat's own timer when absent, and left out then.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beat_source: Option<ProjectBeatSource>,
    },
    /// `base + scale × elapsed` on the machine's monotonic clock.
    Scaled {
        /// Project seconds per machine second; greater than zero.
        #[cfg_attr(feature = "json-schema", schemars(extend("exclusiveMinimum" = 0)))]
        scale: f64,
        /// Project nanoseconds per step when the scale runs behind the step barrier; at least one.
        #[serde(default = "default_scaled_project_clock_step_ns")]
        #[cfg_attr(feature = "json-schema", schemars(range(min = 1)))]
        step_ns: u64,
    },
    /// Advances `step_ns` at a time, once every node finished the step.
    Stepped {
        /// Project nanoseconds per step; at least one.
        #[cfg_attr(feature = "json-schema", schemars(range(min = 1)))]
        step_ns: u64,
        /// The multiple of real time steps are paced to, greater than zero; unpaced when absent
        /// or null.
        #[serde(default)]
        #[cfg_attr(feature = "json-schema", schemars(extend("exclusiveMinimum" = 0)))]
        pace: Option<f64>,
        /// The step after which the project stops itself, at least the first; it runs on while
        /// absent or null.
        #[serde(default)]
        #[cfg_attr(feature = "json-schema", schemars(range(min = 1)))]
        stop_after_steps: Option<u64>,
    },
}

impl Default for ProjectClockSpec {
    /// The machine's clock at the default beat.
    fn default() -> Self {
        Self::real()
    }
}

impl ProjectClockSpec {
    /// The machine's clock at the default beat, 60/1.
    pub const fn real() -> Self {
        Self::Real {
            beat: ProjectBeat::DEFAULT,
            beat_source: None,
        }
    }

    /// The machine's clock at `beat`, driven by its own timer.
    pub const fn real_at(beat: ProjectBeat) -> Self {
        Self::Real {
            beat,
            beat_source: None,
        }
    }

    /// The source a real clock names for its beat; `None` for its own timer and for a clock that
    /// is not real.
    pub fn beat_source(&self) -> Option<&ProjectBeatSource> {
        match self {
            Self::Real { beat_source, .. } => beat_source.as_ref(),
            Self::Scaled { .. } | Self::Stepped { .. } => None,
        }
    }

    /// Whether this is the machine's own clock.
    pub fn is_real(&self) -> bool {
        matches!(self, Self::Real { .. })
    }

    /// Whether this is the clock a project runs on when it names none: the machine's own, at the
    /// default beat, driven by its own timer.
    pub fn is_the_default(&self) -> bool {
        *self == Self::default()
    }

    /// The mode's name, as the graph document spells it.
    pub fn mode_name(&self) -> &'static str {
        match self {
            Self::Real { .. } => "real",
            Self::Scaled { .. } => "scaled",
            Self::Stepped { .. } => "stepped",
        }
    }
}
