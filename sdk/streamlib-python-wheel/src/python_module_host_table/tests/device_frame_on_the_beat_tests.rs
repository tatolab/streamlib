// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib::sdk::execution::continuous_schedule::beat_tick_of_the_run_in_progress;
use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_OK, MODULE_HOST_TABLE_STATUS_REFUSED,
};

use super::super::device_frames_on_the_beat::write_on_the_tick_the_parent_decides;

const TICK_THE_PARENT_DECIDES: i64 = 1_326_964;

/// A parent that decides every frame is written on `TICK_THE_PARENT_DECIDES`, recording each
/// request it is sent.
fn a_parent_deciding_the_tick(
    requests: &mut Vec<serde_json::Value>,
) -> impl FnMut(serde_json::Value) -> Result<serde_json::Value, String> + '_ {
    |request| {
        let answer = match request["op"].as_str() {
            Some("decide_the_beat_tick_of_a_device_frame") => serde_json::json!({
                "result": "ok",
                "beat_tick_of_a_device_frame": {
                    "index": TICK_THE_PARENT_DECIDES,
                    "pace_ns": 22_116_052_793_200_i64,
                    "dt_ns": 16_666_667,
                    "ticks_skipped": 0,
                },
            }),
            _ => serde_json::json!({"result": "ok", "device_frame_reported": true}),
        };
        requests.push(request);
        Ok(answer)
    }
}

fn the_ops_of(requests: &[serde_json::Value]) -> Vec<&str> {
    requests
        .iter()
        .map(|request| request["op"].as_str().unwrap_or_default())
        .collect()
}

/// A write that wrote its frame runs on the tick the parent decided, and the parent is told the
/// frame is written, so it publishes the tick.
#[test]
fn a_written_device_frame_runs_on_the_parents_tick_and_the_parent_is_told() {
    let mut requests = Vec::new();
    let status = write_on_the_tick_the_parent_decides(
        a_parent_deciding_the_tick(&mut requests),
        42,
        22_116_052_793_200,
        || {
            assert_eq!(
                beat_tick_of_the_run_in_progress(),
                Some(TICK_THE_PARENT_DECIDES)
            );
            MODULE_HOST_TABLE_STATUS_OK
        },
    );
    assert_eq!(status, MODULE_HOST_TABLE_STATUS_OK);
    assert_eq!(
        the_ops_of(&requests),
        [
            "decide_the_beat_tick_of_a_device_frame",
            "report_the_device_frame_written"
        ]
    );
    assert_eq!(requests[1]["tick_index"], TICK_THE_PARENT_DECIDES);
}

/// A write that failed, or panicked, wrote no frame: the parent is not told, so it publishes no
/// tick for it.
///
/// Fail-without-fix: tell the parent after any write, and a tick is published for a frame never
/// written, so a follower runs on it and reads the frame before.
#[test]
fn a_failed_device_frame_write_publishes_no_tick() {
    let mut requests = Vec::new();
    let status = write_on_the_tick_the_parent_decides(
        a_parent_deciding_the_tick(&mut requests),
        43,
        22_116_069_459_867,
        || MODULE_HOST_TABLE_STATUS_REFUSED,
    );
    assert_eq!(status, MODULE_HOST_TABLE_STATUS_REFUSED);
    assert_eq!(
        the_ops_of(&requests),
        ["decide_the_beat_tick_of_a_device_frame"]
    );
}

/// A parent whose beat source does not name this node decides no tick: the frame is written off
/// the beat, and the parent is not told of it.
#[test]
fn a_device_frame_the_parent_decides_no_tick_for_is_written_off_the_beat() {
    let mut requests = Vec::new();
    let status = write_on_the_tick_the_parent_decides(
        |request| {
            requests.push(request);
            Ok(serde_json::json!({"result": "ok"}))
        },
        44,
        22_116_086_126_534,
        || {
            assert_eq!(beat_tick_of_the_run_in_progress(), None);
            MODULE_HOST_TABLE_STATUS_OK
        },
    );
    assert_eq!(status, MODULE_HOST_TABLE_STATUS_OK);
    assert_eq!(
        the_ops_of(&requests),
        ["decide_the_beat_tick_of_a_device_frame"]
    );
}
