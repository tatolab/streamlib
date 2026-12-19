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
        frame_times: Some(FrameTimeSpread::of(&[16.0, 17.0, 40.0], ProjectBeat::DEFAULT).unwrap()),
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

/// A one-shot footage manifest graded against its ACES reference: no Cycles picture, and EEVEE
/// left out, so the sheet's EEVEE column is black.
#[test]
fn footage_is_graded_against_its_aces_reference_with_no_cycles_picture() {
    let directory = tempfile::tempdir().unwrap();
    let (cache, captures, out) = (
        directory.path().join("cache"),
        directory.path().join("captures"),
        directory.path().join("out"),
    );
    for made in [&cache, &captures, &out] {
        std::fs::create_dir_all(made).unwrap();
    }
    let gray = Rgba8Image::from_rgba_bytes(4, 4, [96u8, 128, 160, 255].repeat(16)).unwrap();
    let reference_path = cache.join("aces-frame-0060-4x4.png");
    gray.write_png(&reference_path).unwrap();
    gray.write_png(&captures.join("frame-0060.png")).unwrap();
    let manifest: ReferenceSetManifest = serde_json::from_value(serde_json::json!({
        "shots": {"frame-0060": {"frame": 60}},
        "not_rendered": {"eevee": "footage is graded against the ACES reference alone"},
        "pictures": [{
            "file": "aces-frame-0060-4x4.png", "kind": "aces", "shot": "frame-0060",
            "width": 4, "height": 4,
            "sha256": sha256_hex(&std::fs::read(&reference_path).unwrap()),
            "url": "unpublished: made by a test"
        }]
    }))
    .unwrap();

    let graded = grade_the_stills(&manifest, &captures, &cache, &out).unwrap();

    let against: Vec<&str> = graded
        .still_scores
        .iter()
        .map(|score| score.against.as_str())
        .collect();
    assert_eq!(against, ["aces"]);
    assert_eq!(graded.still_scores[0].flip, 0.0);
    let [_, eevee, _, _] = &graded.contact_sheet_rows[0];
    assert!(
        eevee.rgba_bytes.iter().all(|&byte| byte == 0),
        "EEVEE left out shows black"
    );
}
