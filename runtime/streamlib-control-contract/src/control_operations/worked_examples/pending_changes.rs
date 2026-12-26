// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The worked examples of the operations on a pending change: an agent asked to put a clamp in
//! has placed it, linked it and raised its top.

use serde_json::json;

use super::{
    CHANGE, CLAMP_NODE, CLAMP_NODE_TYPE, COMMIT, COMP_ASSET, COMPOSITOR_NODE, PROJECT_DIRECTORY,
    SOURCE_NODE, TRANSACTION,
};
use crate::control_operation::ControlOperationExample;

pub(in crate::control_operations) const LIST_PENDING_CHANGES: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_directory": PROJECT_DIRECTORY }),
        answer: Some(|| {
            json!({
                "changes": [{
                    "change": CHANGE,
                    "request_text": "Clamp the test pattern before it is composited",
                    "author_kind": "agent",
                    "author_name": "Assistant",
                    "transactions": [TRANSACTION],
                    "nodes_added": [{
                        "comp": COMP_ASSET,
                        "node": CLAMP_NODE,
                        "name": "clamp",
                        "type": CLAMP_NODE_TYPE,
                    }],
                    "nodes_removed": [],
                    "links_added": [{
                        "comp": COMP_ASSET,
                        "source_node": SOURCE_NODE,
                        "source_port": "video_out",
                        "target_node": CLAMP_NODE,
                        "target_port": "video_in",
                    }],
                    "links_removed": [],
                    "values_changed": [{
                        "comp": COMP_ASSET,
                        "node": COMPOSITOR_NODE,
                        "input": "opacity",
                        "old_value": null,
                        "new_value": 0.8,
                        "value_now": 0.8,
                    }],
                    "other_operations": [],
                }],
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const ACCEPT_CHANGE: ControlOperationExample =
    ControlOperationExample {
        params: || {
            json!({
                "project_directory": PROJECT_DIRECTORY,
                "change": CHANGE,
                "author": { "kind": "person", "name": "Ada" },
            })
        },
        answer: Some(|| {
            json!({
                "format_version": 5,
                "transaction": "0b7e3f1c-6d2a-4c95-8f4e-1a9d5c7b2e36",
                "commit": "7c0e2b5d8f1a4c7e0b3d6f9a2c5e8b9d3b6e1f4a",
                "parent_commit": COMMIT,
                "author_kind": "person",
                "author_name": "Ada",
                "operations": [],
                "inverse_operations": [],
                "accepts_change": CHANGE,
                "applied_at": "2026-12-26T19:41:07Z",
            })
        }),
        refusal: Some(|| {
            json!({
                "refusal_code": "refused",
                "action": "accept_change",
                "runtime_words": format!("accept_change failed: the project holds no pending change `{CHANGE}`: none was made, or it was accepted or undone"),
            })
        }),
    };

pub(in crate::control_operations) const UNDO_CHANGE: ControlOperationExample =
    ControlOperationExample {
        params: || {
            json!({
                "project_directory": PROJECT_DIRECTORY,
                "change": CHANGE,
                "author": { "kind": "person", "name": "Ada" },
            })
        },
        answer: None,
        refusal: None,
    };

pub(in crate::control_operations) const PUT_BACK_CHANGE_VALUES: ControlOperationExample =
    ControlOperationExample {
        params: || {
            json!({
                "project_directory": PROJECT_DIRECTORY,
                "change": CHANGE,
                "values": [{ "comp": COMP_ASSET, "node": COMPOSITOR_NODE, "input": "opacity" }],
                "author": { "kind": "person", "name": "Ada" },
            })
        },
        answer: None,
        refusal: None,
    };

pub(in crate::control_operations) const DUPLICATE_PROJECT_BEFORE_CHANGE: ControlOperationExample =
    ControlOperationExample {
        params: || {
            json!({
                "project_directory": PROJECT_DIRECTORY,
                "change": CHANGE,
                "into": "/home/ada/Tatolab/night-show-before",
            })
        },
        answer: None,
        refusal: None,
    };
