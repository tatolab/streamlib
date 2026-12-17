// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// The gap threshold comes from the pacing's own frame interval, in one place.
///
/// Mental-revert: a hard-coded 24 ms threshold counts every frame of an unpaced run that runs
/// slower than that as a gap, though nothing paced it to 16 ms.
#[test]
fn a_paced_run_counts_gaps_past_its_frame_interval_and_an_unpaced_run_counts_none() {
    assert_eq!(StressPacing::Paced.frame_interval_ms(), 16.0);
    assert_eq!(StressPacing::Paced.gap_threshold_ms(), Some(24.0));
    assert_eq!(StressPacing::Unpaced.gap_threshold_ms(), None);
}

/// Mental-revert: an unpaced run on the real clock is still paced at Scene Render's interval.
#[test]
fn an_unpaced_run_steps_its_clock_by_the_frame_interval_with_no_pace() {
    assert_eq!(StressPacing::Paced.clock(), None);
    assert_eq!(
        StressPacing::Unpaced.clock(),
        Some(ProjectClockSpec::Stepped {
            step_ns: 16_000_000,
            pace: None,
            stop_after_steps: None,
        })
    );
    assert_eq!(
        serde_json::to_value(StressPacing::Unpaced.clock()).unwrap(),
        serde_json::json!({"mode": "stepped", "step_ns": 16_000_000, "pace": null, "stop_after_steps": null})
    );
}
