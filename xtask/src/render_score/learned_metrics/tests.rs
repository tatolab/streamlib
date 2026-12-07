// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_result_reads_each_stills_lpips_and_the_clips_jod() {
    let scratch = tempfile::tempdir().unwrap();
    let result_path = scratch.path().join("result.json");
    std::fs::write(
        &result_path,
        r#"{"stills": {"default-cycles": 0.31}, "clip": {"color_video_vdp_jod": 7.25}}"#,
    )
    .unwrap();

    let result = LearnedMetricsResult::read(&result_path).unwrap();

    assert_eq!(result.stills["default-cycles"], 0.31);
    assert_eq!(
        result.clip,
        Some(LearnedClipResult {
            color_video_vdp_jod: 7.25
        })
    );
}

#[test]
fn a_job_serialises_with_the_names_the_script_reads() {
    let job = LearnedMetricsJob {
        stills: vec![LearnedMetricsStill {
            name: "default-cycles".to_owned(),
            reference: PathBuf::from("r.png"),
            capture: PathBuf::from("c.png"),
            mask: None,
        }],
        clip: None,
    };

    let json: serde_json::Value = serde_json::to_value(&job).unwrap();

    assert_eq!(json["stills"][0]["reference"], "r.png");
    assert_eq!(json["stills"][0]["mask"], serde_json::Value::Null);
    assert_eq!(json["clip"], serde_json::Value::Null);
}
