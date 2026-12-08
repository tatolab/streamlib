// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn lpips_lands_on_the_still_it_was_measured_for() {
    let still = |shot: &str, against: &str| StillScore {
        shot: shot.to_owned(),
        against: against.to_owned(),
        flip: 0.5,
        ssim: 0.5,
        lpips: None,
    };
    let learned = LearnedMetricsResult {
        stills: [("close-eevee".to_owned(), 0.2)].into_iter().collect(),
        clip: None,
    };

    let scored = with_lpips(
        vec![still("default", "cycles"), still("close", "eevee")],
        Some(&learned),
    );

    assert_eq!(scored[0].lpips, None);
    assert_eq!(scored[1].lpips, Some(0.2));
}

#[test]
fn the_summary_shows_every_still_and_the_frame_time_spread() {
    let report = RenderScoreReport {
        reference_set_manifest_sha256: String::new(),
        width: 1280,
        height: 720,
        stills: vec![StillScore {
            shot: "default".to_owned(),
            against: "cycles".to_owned(),
            flip: 0.5621,
            ssim: 0.57,
            lpips: Some(0.4),
        }],
        moving_clip: None,
        frame_times: Some(FrameTimeSpread::of(&[16.0, 17.0, 40.0]).unwrap()),
        node_timings: vec![NodeTiming {
            name: "whole frame".to_owned(),
            average_ms: 19.0,
        }],
    };

    let summary = report_summary(&report);

    assert!(
        summary.contains("default  vs cycles  FLIP 0.5621  SSIM 0.5700  LPIPS 0.4000"),
        "{summary}"
    );
    assert!(
        summary.contains("median 17.00 ms, p99 40.00 ms, worst 40.00 ms over 3 frames"),
        "{summary}"
    );
    assert!(summary.contains("whole frame"), "{summary}");
}
