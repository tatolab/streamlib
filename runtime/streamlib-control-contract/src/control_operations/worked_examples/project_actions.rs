// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use super::{PROJECT_ACTION, PROJECT_ID};
use crate::control_operation::ControlOperationExample;

pub(in crate::control_operations) const DESCRIBE_PROJECT_ACTION: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "action": PROJECT_ACTION }),
        answer: None,
        refusal: None,
    };

pub(in crate::control_operations) const CANCEL_PROJECT_ACTION: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "action": PROJECT_ACTION }),
        answer: None,
        refusal: None,
    };

pub(in crate::control_operations) const SET_PROJECT_CLOCK_SCALE: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_id": PROJECT_ID, "scale": 0.5 }),
        answer: None,
        refusal: None,
    };

pub(in crate::control_operations) const SET_PROJECT_TIME_HELD: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_id": PROJECT_ID, "held": true }),
        answer: None,
        refusal: None,
    };
