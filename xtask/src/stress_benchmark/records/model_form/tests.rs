// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn read(line: &str) -> ModelFormRecord {
    ModelFormRecord::from_log_line(line).unwrap().unwrap()
}

#[test]
fn each_model_is_named_in_the_form_it_had_when_the_window_ended() {
    let records = [
        read(
            r#"{"host_ts":10,"message":"model runs compiled","node_run_id":"P1","attrs":{"model":"Depth","compiler":"TensorRT"}}"#,
        ),
        read(
            r#"{"host_ts":11,"message":"model runs compiled","node_run_id":"P2","attrs":{"model":"Segmenter","compiler":"TensorRT"}}"#,
        ),
        read(
            r#"{"host_ts":20,"message":"model runs in PyTorch","node_run_id":"P2","attrs":{"model":"Segmenter","because":"its weights changed"}}"#,
        ),
        read(
            r#"{"host_ts":99,"message":"model runs in PyTorch","node_run_id":"P1","attrs":{"model":"Depth","because":"its weights changed"}}"#,
        ),
    ];
    let named: Vec<String> = each_model_s_form_at(50, &records)
        .into_iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        named,
        [
            "Depth ran compiled with TensorRT",
            "Segmenter ran in PyTorch: its weights changed",
        ]
    );
}

#[test]
fn another_record_is_no_model_s_form() {
    let other = r#"{"host_ts":1,"message":"model runs somewhere","node_run_id":"P1","attrs":{"model":"Depth"}}"#;
    assert_eq!(ModelFormRecord::from_log_line(other).unwrap(), None);
}
