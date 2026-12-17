// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a stress project's frames are paced: on the real clock at Scene Render's frame interval,
//! or unpaced, on a clock stepped one frame interval at a time as fast as every node finishes,
//! which measures how many frames a second the engine can draw.

use serde::Serialize;
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectClockSpec;

use crate::render_score::moving_clip::SCENE_RENDER_INTERVAL_MS;

/// A frame period past this many frame intervals is a gap: a frame that came late enough to be
/// seen.
pub const GAP_INTERVALS: f64 = 1.5;

/// How a stress project's frames are paced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StressPacing {
    /// On the machine's clock, each Scene Render drawing once a frame interval.
    Paced,
    /// On a clock stepped by one frame interval, with no pace: each step follows the last as
    /// soon as every node finished it.
    Unpaced,
}

impl StressPacing {
    /// The project time between two frames.
    pub fn frame_interval_ms(self) -> f64 {
        SCENE_RENDER_INTERVAL_MS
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
                step_ns: (self.frame_interval_ms() * 1e6).round() as u64,
                pace: None,
                stop_after_steps: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests;
