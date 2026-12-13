// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use super::{
    COMP_ASSET, COMPOSITOR_NODE, COMPOSITOR_NODE_TYPE, PROJECT, PROJECT_ACTION, PROJECT_DIRECTORY,
    PROJECT_ID, SOURCE_NODE, SOURCE_NODE_TYPE,
};
use crate::control_operation::ControlOperationExample;

pub(in crate::control_operations) const DESCRIBE_RUNTIME: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: None,
        refusal: None,
    };

pub(in crate::control_operations) const LIST_AUDIO_CAPTURE_DEVICES: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "audio_backend": "pipewire",
                "devices": [
                    {
                        "id": "alsa_input.usb-microphone.mono",
                        "name": "USB Microphone",
                        "kind": "input",
                    },
                    {
                        "id": "@DEFAULT_MONITOR@",
                        "name": "What the default output plays (now Monitor of Speakers)",
                        "kind": "output_monitor",
                    },
                    {
                        "id": "alsa_output.speakers.analog-stereo.monitor",
                        "name": "Monitor of Speakers",
                        "kind": "output_monitor",
                    },
                ],
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const LIST_VIDEO_CAPTURE_DEVICES: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "video_backend": "v4l2",
                "devices": [
                    { "id": "/dev/video0", "name": "Integrated Camera" },
                    { "id": "/dev/video2", "name": "USB Webcam" },
                ],
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const LIST_PROJECTS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "projects": [{
                    "project_id": PROJECT_ID,
                    "display_name": "Main",
                    "location": {
                        "project_directory": PROJECT_DIRECTORY,
                        "project": PROJECT,
                    },
                    "state": "running",
                    "node_count": 2,
                    "capture_devices_whose_access_was_never_asked_for": [],
                }],
            })
        }),
        refusal: Some(|| {
            json!({
                "refusal_code": "params_do_not_match_schema",
                "action": "list_open_projects",
                "refused_params_pointer": "/comp",
                "suggested_call": {
                    "operation": "describe_operations",
                    "params": { "operations": ["list_open_projects"] },
                },
                "runtime_words": "list_open_projects failed: the params do not match its params schema at `/comp`: unknown field `comp`, it takes no params",
            })
        }),
    };

pub(in crate::control_operations) const GRAPH: ControlOperationExample = ControlOperationExample {
    params: || json!({ "comp": COMP_ASSET }),
    answer: Some(|| {
        json!({
            "asset": COMP_ASSET,
            "display_name": "Main",
            "project_id": PROJECT_ID,
            "machine": "ada-workstation",
            "nodes": [
                {
                    "id": SOURCE_NODE,
                    "type": SOURCE_NODE_TYPE,
                    "kind": "process",
                    "name": "source",
                    "ports": {
                        "inputs": [],
                        "outputs": [{
                            "name": "video",
                            "pin_type": { "type": "texture" },
                            "flow": "stream",
                        }],
                    },
                    "components": {
                        "state": "Running",
                        "failed_because": null,
                        "process_raising_because": null,
                        "not_ready_because": null,
                    },
                },
                {
                    "id": COMPOSITOR_NODE,
                    "type": COMPOSITOR_NODE_TYPE,
                    "kind": "process",
                    "name": "compositor",
                    "ports": {
                        "inputs": [{
                            "name": "layers.0.picture",
                            "pin_type": { "type": "texture" },
                            "flow": "stream",
                        }],
                        "outputs": [{
                            "name": "video",
                            "pin_type": { "type": "texture" },
                            "flow": "stream",
                        }],
                    },
                    "components": {
                        "state": "Running",
                        "failed_because": null,
                        "process_raising_because": null,
                        "not_ready_because": null,
                    },
                },
            ],
            "links": [{
                "id": "0e5b9d3f-2c7a-4f1e-8b6d-4a9c1e3f5b70",
                "source": { "node": SOURCE_NODE, "port": "video" },
                "target": { "node": COMPOSITOR_NODE, "port": "layers.0.picture" },
                "state": "wired",
                "components": {},
            }],
        })
    }),
    refusal: Some(|| {
        json!({
            "refusal_code": "comp_not_found",
            "action": "graph",
            "suggested_call": { "operation": "list_open_projects", "params": {} },
            "runtime_words": format!("graph failed: the runtime holds no comp or open project named `night-show-preview`; it holds `{PROJECT_ID}`"),
        })
    }),
};

pub(in crate::control_operations) const LOGS: ControlOperationExample = ControlOperationExample {
    params: || {
        json!({
            "project_directory": PROJECT_DIRECTORY,
            "project_id": PROJECT_ID,
            "action": PROJECT_ACTION,
            "count": 50,
        })
    },
    answer: None,
    refusal: None,
};
