// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use crate::control_operation::ControlOperationExample;

pub(in crate::control_operations) const LIST_EXTERNAL_CONTROLS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "midi_devices": [{ "name": "X-TOUCH MINI", "sends": true, "takes": true }],
                "osc": { "listening": false, "port": 9000, "from_other_machines": false },
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const LEARN_EXTERNAL_CONTROL: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "seconds": 20 }),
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

pub(in crate::control_operations) const SET_OSC_LISTENING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "listening": true, "port": 9000 }),
        answer: Some(
            || json!({ "osc": { "listening": true, "port": 9000, "from_other_machines": false } }),
        ),
        refusal: None,
    };
