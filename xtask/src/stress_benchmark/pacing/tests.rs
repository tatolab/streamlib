// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// The gap threshold comes from the pacing's own frame interval, in one place.
///
/// Mental-revert: a hard-coded 24 ms threshold counts every frame of an unpaced run that runs
/// slower than that as a gap, though nothing paced it to 16 ms.
#[test]
fn a_paced_run_counts_gaps_past_its_frame_interval_and_an_unpaced_run_counts_none() {
    assert_eq!(StressPacing::Paced.frame_interval_ms(), 1_000.0 / 60.0);
    let gap_threshold_ms = StressPacing::Paced.gap_threshold_ms().unwrap();
    assert!((gap_threshold_ms - 25.0).abs() < 1e-9, "{gap_threshold_ms}");
    assert_eq!(StressPacing::Unpaced.gap_threshold_ms(), None);
}

/// Mental-revert: an unpaced run on the real clock is still paced at the project's beat; a step
/// of 16 ms runs project time 4% slow against the 60/1 beat.
#[test]
fn an_unpaced_run_steps_its_clock_by_the_frame_interval_with_no_pace() {
    assert_eq!(StressPacing::Paced.clock(), None);
    assert_eq!(
        StressPacing::Unpaced.clock(),
        Some(ProjectClockSpec::Stepped {
            step_ns: 16_666_667,
            pace: None,
            stop_after_steps: None,
        })
    );
    assert_eq!(
        serde_json::to_value(StressPacing::Unpaced.clock()).unwrap(),
        serde_json::json!({"mode": "stepped", "step_ns": 16_666_667, "pace": null, "stop_after_steps": null})
    );
}

/// The frame interval, the gap threshold and the unpaced clock's step all come from the beat the
/// staged project runs on.
#[test]
fn the_frame_interval_and_the_unpaced_step_are_one_period_of_the_staged_projects_beat() {
    let beat = StressPacing::Paced.beat();
    assert_eq!(StressPacing::Paced.frame_interval_ms(), period_ms_of(beat));
    assert_eq!(StressPacing::Unpaced.beat(), beat);
    assert!(matches!(
        StressPacing::Unpaced.clock(),
        Some(ProjectClockSpec::Stepped { step_ns, .. }) if step_ns as i64 == beat.period_ns_rounded()
    ));
}
