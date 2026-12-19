// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a stress project's frames are paced: on the real clock at the project's beat, or unpaced,
//! on a clock stepped one beat period at a time as fast as every node finishes, which measures how
//! many frames a second the engine can draw.

use serde::Serialize;
use streamlib_runtime_client_contract::local_api_wire_contract::{ProjectBeat, ProjectClockSpec};

use crate::render_score::moving_clip::period_ms_of;

/// A frame period past this many frame intervals is a gap: a frame that came late enough to be
/// seen.
pub const GAP_INTERVALS: f64 = 1.5;

/// How a stress project's frames are paced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StressPacing {
    /// On the machine's clock, each Scene Render drawing once on each tick of the project's beat.
    Paced,
    /// On a clock stepped by one beat period, with no pace: each step follows the last as soon
    /// as every node finished it.
    Unpaced,
}

impl StressPacing {
    /// The beat the staged project's clock runs on: the beat a project's clock is on when it
    /// names none, which a paced run's real clock leaves out and an unpaced run's steps by.
    pub const fn beat(self) -> ProjectBeat {
        ProjectBeat::DEFAULT
    }

    /// The project time between two frames: the period of the project's beat.
    pub fn frame_interval_ms(self) -> f64 {
        period_ms_of(self.beat())
    }

    /// The frame period past which a frame is a gap; none for an unpaced run, which nothing
    /// holds to an interval.
    pub fn gap_threshold_ms(self) -> Option<f64> {
        match self {
            Self::Paced => Some(self.frame_interval_ms() * GAP_INTERVALS),
            Self::Unpaced => None,
        }
    }

    /// The clock the staged project runs on; none for the machine's own.
    pub fn clock(self) -> Option<ProjectClockSpec> {
        match self {
            Self::Paced => None,
            Self::Unpaced => Some(ProjectClockSpec::Stepped {
                step_ns: self.beat().period_ns_rounded().unsigned_abs(),
                pace: None,
                stop_after_steps: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests;
