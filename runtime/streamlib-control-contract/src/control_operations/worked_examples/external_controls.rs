// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Value, json};

use super::{CLAMP_NODE, COMMIT, PROJECT_DIRECTORY, PROJECT_ID, TRANSACTION};
use crate::control_operation::ControlOperationExample;

const BINDING: &str = "d3c5a7e9-1b2f-4a6c-8e0d-5f7b9a1c3e24";

fn a_binding() -> Value {
    json!({
        "binding": BINDING,
        "control": {
            "kind": "midi",
            "device": "X-TOUCH MINI",
            "channel": 11,
            "message": "control_change",
            "number": 1,
        },
        "target": { "kind": "input", "node": CLAMP_NODE, "input": "maximum" },
        "behavior": "follow",
        "low": 0.0,
        "high": 0.8,
    })
}

pub(in crate::control_operations) const LIST_EXTERNAL_CONTROLS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "midi_devices": [{ "name": "X-TOUCH MINI", "sends": true, "takes": true }],
                "osc": { "listening": false, "port": 9000, "from_other_machines": false },
                "bindings": [],
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const LEARN_EXTERNAL_CONTROL: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "seconds": 20, "project_directory": PROJECT_DIRECTORY }),
        answer: Some(|| {
            json!({
                "control": {
                    "kind": "midi",
                    "device": "X-TOUCH MINI",
                    "channel": 11,
                    "message": "control_change",
                    "number": 1,
                },
                "acted_as_a_button": false,
                "sent": 0.5,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const REPORT_EXTERNAL_CONTROL_MOVE: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_id": PROJECT_ID, "control": { "kind": "event", "name": "goal" } }),
        answer: Some(|| json!({ "project_id": PROJECT_ID })),
        refusal: None,
    };

pub(in crate::control_operations) const SET_OSC_LISTENING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "listening": true, "port": 9000 }),
        answer: Some(
            || json!({ "osc": { "listening": true, "port": 9000, "from_other_machines": false } }),
        ),
        refusal: None,
    };

pub(in crate::control_operations) const SET_REMOTE_EVENTS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_directory": PROJECT_DIRECTORY, "taking": true }),
        answer: Some(|| {
            json!({
                "remote_events": { "taking": true, "port": 9010, "from_other_machines": false },
                "token": "5b0f8a1c2d3e4f5061728394a5b6c7d85b0f8a1c2d3e4f5061728394a5b6c7d8",
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const SET_EXTERNAL_CONTROL_BINDING: ControlOperationExample =
    ControlOperationExample {
        params: || {
            let mut params = a_binding();
            if let Some(params) = params.as_object_mut() {
                params.remove("binding");
                params.insert("project_directory".to_owned(), json!(PROJECT_DIRECTORY));
            }
            params
        },
        answer: Some(
            || json!({ "binding": a_binding(), "transaction": TRANSACTION, "commit": COMMIT }),
        ),
        refusal: None,
    };

pub(in crate::control_operations) const REMOVE_EXTERNAL_CONTROL_BINDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_directory": PROJECT_DIRECTORY, "binding": BINDING }),
        answer: Some(|| json!({ "binding": null, "transaction": TRANSACTION, "commit": COMMIT })),
        refusal: None,
    };
