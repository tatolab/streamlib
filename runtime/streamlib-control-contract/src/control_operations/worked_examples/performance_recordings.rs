// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use super::PROJECT_ID;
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
