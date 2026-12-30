// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Value, json};

use super::{PROJECT_ID, PROJECT_NAME};
use crate::control_operation::ControlOperationExample;

const RECORDING: &str = "night-show-ck3f8a1b2c4d5e6f7g8h9i0j";
const RECORDING_FILE: &str =
    "/home/ada/.local/state/tatolab/recordings/night-show-ck3f8a1b2c4d5e6f7g8h9i0j.pftrace";

pub(in crate::control_operations) const START_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_id": PROJECT_ID, "seconds": 30 }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "project_id": PROJECT_ID,
                "path": RECORDING_FILE,
                "ends_by_itself_after_seconds": 30,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const STOP_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "project_id": PROJECT_ID,
                "path": RECORDING_FILE,
                "recorded_for_ms": 5012,
                "events_recorded": 602,
                "events_lost": 0,
                "ended_because": "stopped",
            })
        }),
        refusal: None,
    };

/// The recording as `list_recordings` lists it, named `name` and kept or not.
fn the_recording(name: &str, is_kept: bool) -> Value {
    json!({
        "recording_id": RECORDING,
        "name": name,
        "is_kept": is_kept,
        "project_id": PROJECT_ID,
        "project_name": PROJECT_NAME,
        "comp_name": "main",
        "beat": { "frames": 60, "per_seconds": 1 },
        "runtime_version": "0.68.82",
        "graphics_device": {
            "name": "NVIDIA GeForce RTX 3090",
            "driver": "NVIDIA 595.112.07",
        },
        "began_at_unix_ms": 1_798_600_000_000_u64,
        "path": RECORDING_FILE,
        "bytes": 48_213,
        "ended": {
            "recorded_for_ms": 5012,
            "events": { "recorded": 602, "lost": 0 },
            "because": "stopped",
        },
    })
}

pub(in crate::control_operations) const LIST_RECORDINGS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "recordings": [the_recording("main", false)],
                "limits": {
                    "most_bytes_in_all": 10_000_000_000_u64,
                    "longest_seconds": 300,
                    "least_free_bytes": 1_000_000_000,
                },
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const CHANGE_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "name": "Before the fix", "is_kept": true }),
        answer: Some(|| json!({ "recording": the_recording("Before the fix", true) })),
        refusal: None,
    };

pub(in crate::control_operations) const EXPORT_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "to": "/home/ada/before-the-fix.pftrace" }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "path": "/home/ada/before-the-fix.pftrace",
                "bytes": 48_213,
                "notice": "The file names the project, its comp and each node that ran, private ones too, and this machine's graphics device: whoever is handed it can read them.",
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const DELETE_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING }),
        answer: Some(|| json!({ "recording_id": RECORDING })),
        refusal: None,
    };

pub(in crate::control_operations) const CHANGE_RECORDING_LIMITS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "most_bytes_in_all": 2_000_000_000 }),
        answer: Some(|| {
            json!({
                "limits": {
                    "most_bytes_in_all": 2_000_000_000,
                    "longest_seconds": 300,
                    "least_free_bytes": 1_000_000_000,
                },
            })
        }),
        refusal: None,
    };
