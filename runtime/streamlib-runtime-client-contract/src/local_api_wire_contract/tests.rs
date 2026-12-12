// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use serde::Serialize;

use super::*;

#[test]
fn a_runtime_description_names_its_log_folder_or_null_and_its_machine() {
    let described = |runtime_log_directory: Option<&str>| DescribeRuntimeToolResult {
        version: "0.55.1".to_owned(),
        build_id: "0.55.1+0123abc.9f8e7d".to_owned(),
        up_for_ms: 266_400_000,
        runtime_log_directory: runtime_log_directory.map(PathBuf::from),
        machine: "rig".to_owned(),
        tato_studio_camera: TatoStudioCameraStateOnTheWire::NotCarried,
    };
    for (description, expected_wire_text) in [
        (
            described(Some("/home/u/.local/state/tatolab/logs")),
            r#"{"version":"0.55.1","build_id":"0.55.1+0123abc.9f8e7d","up_for_ms":266400000,"runtime_log_directory":"/home/u/.local/state/tatolab/logs","machine":"rig","tato_studio_camera":{"state":"not_carried"}}"#,
        ),
        (
            described(None),
            r#"{"version":"0.55.1","build_id":"0.55.1+0123abc.9f8e7d","up_for_ms":266400000,"runtime_log_directory":null,"machine":"rig","tato_studio_camera":{"state":"not_carried"}}"#,
        ),
    ] {
        let wire_text = serde_json::to_string(&description).unwrap();
        assert_eq!(wire_text, expected_wire_text);
        assert_eq!(
            serde_json::from_str::<DescribeRuntimeToolResult>(&wire_text).unwrap(),
            description
        );
    }
}

#[test]
fn a_description_from_a_runtime_older_than_the_camera_reads_as_carrying_none() {
    let described: DescribeRuntimeToolResult = serde_json::from_str(
        r#"{"version":"0.55.1","build_id":"0.55.1+0123abc.9f8e7d","up_for_ms":1,"runtime_log_directory":null,"machine":"rig"}"#,
    )
    .unwrap();
    assert_eq!(
        described.tato_studio_camera,
        TatoStudioCameraStateOnTheWire::NotCarried
    );
}

#[test]
fn tato_studio_cameras_state_is_tagged_and_a_refusal_carries_why() {
    for (state, expected_wire_text) in [
        (
            TatoStudioCameraStateOnTheWire::WaitingForApproval,
            r#"{"state":"waiting_for_approval"}"#,
        ),
        (
            TatoStudioCameraStateOnTheWire::Refused {
                because: "Move Tato Studio to the Applications folder".to_owned(),
            },
            r#"{"state":"refused","because":"Move Tato Studio to the Applications folder"}"#,
        ),
    ] {
        let wire_text = serde_json::to_string(&state).unwrap();
        assert_eq!(wire_text, expected_wire_text);
        assert_eq!(
            serde_json::from_str::<TatoStudioCameraStateOnTheWire>(&wire_text).unwrap(),
            state
        );
    }
}

#[test]
fn the_machine_runtime_lock_holders_answer_is_its_pid_alone() {
    let answer = MachineRuntimeLockHolderPidAnswer { pid: 4242 };
    let wire_text = serde_json::to_string(&answer).unwrap();
    assert_eq!(wire_text, r#"{"pid":4242}"#);
    assert_eq!(
        serde_json::from_str::<MachineRuntimeLockHolderPidAnswer>(&wire_text).unwrap(),
        answer
    );
}

/// Each stream-action result in the order and spelling the runtime writes its keys.
#[test]
fn every_stream_action_result_serializes_its_keys_in_wire_order() {
    fn wire_text(result: &impl Serialize) -> String {
        serde_json::to_string(result).unwrap()
    }

    assert_eq!(
        wire_text(&RemoveProjectToolResult {
            action: "R-9".to_owned(),
            project_directory: PathBuf::from("/srv/project"),
        }),
        r#"{"action":"R-9","project_directory":"/srv/project"}"#
    );
    assert_eq!(
        wire_text(&ListStreamsToolResult {
            streams: vec![
                ListStreamsToolResultStream {
                    stream: "cam-main-0a1b2c".to_owned(),
                    display_name: "Desk camera".to_owned(),
                    location: Some(StreamLocationOnTheWire {
                        project_directory: PathBuf::from("/srv/cam"),
                        project: uuid::Uuid::from_u128(1),
                        stream_asset: uuid::Uuid::from_u128(2),
                    }),
                    state: ListedStreamState::Running,
                    condition: Some(StreamConditionOnTheWire {
                        load: StreamLoadOnTheWire::Loaded,
                        health: StreamHealthOnTheWire::Degraded,
                        diagnostics: vec![DiagnosticOnTheWire::of(
                            DiagnosticKindOnTheWire::NodeNotReady,
                            DiagnosticPlaceOnTheWire::Node {
                                node_id: "n-1".to_owned(),
                                node_name: "camera".to_owned(),
                                comp: None,
                            },
                            "waiting for its first frame".to_owned(),
                        )],
                    }),
                    node_count: Some(4),
                    failed_because: None,
                    capture_devices_whose_access_was_never_asked_for: vec![
                        CaptureDeviceOnTheWire::Camera,
                        CaptureDeviceOnTheWire::Microphone,
                    ],
                    action: None,
                    step: None,
                    time_held: true,
                },
                ListStreamsToolResultStream {
                    stream: "main".to_owned(),
                    display_name: "main".to_owned(),
                    location: None,
                    state: ListedStreamState::Failed,
                    condition: Some(StreamConditionOnTheWire {
                        load: StreamLoadOnTheWire::NotLoaded,
                        health: StreamHealthOnTheWire::Failed,
                        diagnostics: vec![DiagnosticOnTheWire::of(
                            DiagnosticKindOnTheWire::RecordedByAnEarlierRuntime,
                            DiagnosticPlaceOnTheWire::Stream,
                            "an earlier runtime recorded it".to_owned(),
                        )],
                    }),
                    node_count: None,
                    failed_because: Some("an earlier runtime recorded it".to_owned()),
                    capture_devices_whose_access_was_never_asked_for: Vec::new(),
                    action: None,
                    step: None,
                    time_held: false,
                },
                ListStreamsToolResultStream {
                    stream: "desk-0a1b2c".to_owned(),
                    display_name: "desk".to_owned(),
                    location: Some(StreamLocationOnTheWire {
                        project_directory: PathBuf::from("/srv/desk"),
                        project: uuid::Uuid::from_u128(3),
                        stream_asset: uuid::Uuid::from_u128(4),
                    }),
                    state: ListedStreamState::Preparing,
                    condition: Some(StreamConditionOnTheWire {
                        load: StreamLoadOnTheWire::Loading,
                        health: StreamHealthOnTheWire::Healthy,
                        diagnostics: Vec::new(),
                    }),
                    node_count: None,
                    failed_because: None,
                    capture_devices_whose_access_was_never_asked_for: Vec::new(),
                    action: Some("Rabc-3".to_owned()),
                    step: Some(StreamActionStepOnTheWire::MakingTheVenv),
                    time_held: false,
                },
            ],
        }),
        r#"{"streams":[{"stream":"cam-main-0a1b2c","display_name":"Desk camera","location":{"project_directory":"/srv/cam","project":"00000000-0000-0000-0000-000000000001","stream_asset":"00000000-0000-0000-0000-000000000002"},"state":"running","condition":{"load":"loaded","health":"degraded","diagnostics":[{"kind":"node_not_ready","place":{"on":"node","node_id":"n-1","node_name":"camera"},"words":"waiting for its first frame","recovery":"wait_for_the_node"}]},"node_count":4,"failed_because":null,"capture_devices_whose_access_was_never_asked_for":["camera","microphone"],"action":null,"step":null,"time_held":true},{"stream":"main","display_name":"main","location":null,"state":"failed","condition":{"load":"not_loaded","health":"failed","diagnostics":[{"kind":"recorded_by_an_earlier_runtime","place":{"on":"stream"},"words":"an earlier runtime recorded it","recovery":"remove_the_stream"}]},"node_count":null,"failed_because":"an earlier runtime recorded it","capture_devices_whose_access_was_never_asked_for":[],"action":null,"step":null,"time_held":false},{"stream":"desk-0a1b2c","display_name":"desk","location":{"project_directory":"/srv/desk","project":"00000000-0000-0000-0000-000000000003","stream_asset":"00000000-0000-0000-0000-000000000004"},"state":"preparing","condition":{"load":"loading","health":"healthy","diagnostics":[]},"node_count":null,"failed_because":null,"capture_devices_whose_access_was_never_asked_for":[],"action":"Rabc-3","step":"making_the_venv","time_held":false}]}"#
    );
    assert_eq!(
        wire_text(&ProjectStreamActionQueuedToolResult {
            action: "Rabc-3".to_owned(),
            project_directory: PathBuf::from("/srv/desk"),
        }),
        r#"{"action":"Rabc-3","project_directory":"/srv/desk"}"#
    );
    assert_eq!(
        wire_text(&CreateProjectToolResult {
            action: "Rabc-4".to_owned(),
            stream: "brisk-otter-main-0a1b2c".to_owned(),
            project_directory: PathBuf::from("/home/me/streams/brisk-otter"),
        }),
        r#"{"action":"Rabc-4","stream":"brisk-otter-main-0a1b2c","project_directory":"/home/me/streams/brisk-otter"}"#
    );
    assert_eq!(
        wire_text(&ListSamplesToolResult {
            samples: vec![ListSamplesToolResultSample {
                name: "camera-halftone".to_owned(),
                title: "Camera halftone".to_owned(),
                summary: "Your webcam printed as newsprint.".to_owned(),
            }],
        }),
        r#"{"samples":[{"name":"camera-halftone","title":"Camera halftone","summary":"Your webcam printed as newsprint."}]}"#
    );
    assert_eq!(
        wire_text(&DescribeStreamActionToolResult {
            action: "Rabc-3".to_owned(),
            project_directory: PathBuf::from("/srv/desk"),
            kind: StreamActionKindOnTheWire::Load,
            state: StreamActionStateOnTheWire::InProgress,
            step: Some(StreamActionStepOnTheWire::Starting),
            venv_sync: None,
            streams: vec![DescribeStreamActionToolResultStream {
                stream: "desk-main-0a1b2c".to_owned(),
                display_name: "main".to_owned(),
                state: None,
            }],
            failed_because: None,
        }),
        r#"{"action":"Rabc-3","project_directory":"/srv/desk","kind":"load","state":"in_progress","step":"starting","venv_sync":null,"streams":[{"stream":"desk-main-0a1b2c","display_name":"main","state":null}],"failed_because":null}"#
    );
    assert_eq!(
        wire_text(&ProjectVenvSyncOnTheWire {
            phase: ProjectVenvSyncPhaseOnTheWire::Downloading,
            packages_resolved: Some(8),
            packages_prepared: None,
            packages_installed: None,
            downloads_started: 2,
            downloads_done: 1,
            packages: vec![
                ProjectVenvSyncPackageOnTheWire {
                    name: "numpy".to_owned(),
                    version: None,
                    kind: ProjectVenvSyncPackageKindOnTheWire::Distribution,
                    state: ProjectVenvSyncPackageStateOnTheWire::Downloading,
                    download_size_bytes: Some(16_672_358),
                },
                ProjectVenvSyncPackageOnTheWire {
                    name: "cpython-3.12.15-macos-aarch64-none".to_owned(),
                    version: None,
                    kind: ProjectVenvSyncPackageKindOnTheWire::PythonInterpreter,
                    state: ProjectVenvSyncPackageStateOnTheWire::Downloaded,
                    download_size_bytes: Some(34_288_435),
                },
            ],
        }),
        r#"{"phase":"downloading","packages_resolved":8,"packages_prepared":null,"packages_installed":null,"downloads_started":2,"downloads_done":1,"packages":[{"name":"numpy","version":null,"kind":"distribution","state":"downloading","download_size_bytes":16672358},{"name":"cpython-3.12.15-macos-aarch64-none","version":null,"kind":"python_interpreter","state":"downloaded","download_size_bytes":34288435}]}"#
    );
    assert_eq!(
        wire_text(&CancelStreamActionToolResult {
            action: "Rabc-3".to_owned(),
            state: StreamActionStateOnTheWire::Canceled,
        }),
        r#"{"action":"Rabc-3","state":"canceled"}"#
    );
    assert_eq!(
        wire_text(&LogsToolResult {
            project_directory: PathBuf::from("/srv/project"),
            records: vec![serde_json::json!({"message": "hello"})],
            next_after: "2:17".to_owned(),
            records_no_longer_held: false,
        }),
        r#"{"project_directory":"/srv/project","records":[{"message":"hello"}],"next_after":"2:17","records_no_longer_held":false}"#
    );
}

/// The `Display` spelling a client prints is the spelling the wire carries.
#[test]
fn each_state_displays_as_the_wire_spells_it() {
    for state in [
        ListedStreamState::Running,
        ListedStreamState::Closed,
        ListedStreamState::Failed,
        ListedStreamState::Preparing,
        ListedStreamState::Closing,
    ] {
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            serde_json::Value::String(state.to_string())
        );
    }
}

/// Asset results carry the UUID, kind, path and content hash under the names clients read.
#[test]
fn an_asset_transaction_result_spells_its_fields_as_the_wire_carries_them() {
    let result = AssetTransactionToolResult {
        asset: ProjectAssetOnTheWire {
            asset: "6f1c2a52-8f0e-4d55-9a57-1f1b8f6f0a11".to_owned(),
            kind: "media".to_owned(),
            path: "media/intro.mp4".to_owned(),
            content_sha256: "ab".repeat(32),
            content_byte_len: 12,
            import_settings: serde_json::Map::new(),
        },
        transaction: "0b6f4e1d-3c55-4b0e-8d1e-6e2f0f9b7c21".to_owned(),
        commit: "c".repeat(40),
        action: None,
    };
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        serde_json::json!({
            "asset": {
                "asset": "6f1c2a52-8f0e-4d55-9a57-1f1b8f6f0a11",
                "kind": "media",
                "path": "media/intro.mp4",
                "content_sha256": "ab".repeat(32),
                "content_byte_len": 12,
                "import_settings": {},
            },
            "transaction": "0b6f4e1d-3c55-4b0e-8d1e-6e2f0f9b7c21",
            "commit": "c".repeat(40),
        })
    );
}

/// A source's origin rides flat beside its listing, under `source`.
#[test]
fn a_node_type_source_spells_its_origin_flat_and_keeps_a_null_default() {
    let wire = serde_json::json!({
        "source": "dependency",
        "project": "6f1c2a52-8f0e-4d55-9a57-1f1b8f6f0a11",
        "folder": "gripper",
        "version": "ab".repeat(32),
        "project_name": "Gripper",
        "node_types": [{
            "type": "nodes.gripper:Gripper",
            "kind": "function",
            "description": "",
            "category": null,
            "category_from": null,
            "inputs": [{"name": "grip", "description": "", "annotation": "float | None", "pin_default": null}],
            "outputs": null,
            "path": "nodes/gripper.py",
            "line": 4,
        }],
        "graph_generators": [],
        "named_pin_types": [],
        "unreadable_modules": [],
    });

    let source: NodeTypeSourceReadWithoutRunningIt = serde_json::from_value(wire.clone()).unwrap();

    assert_eq!(
        source.origin,
        NodeTypeSourceOrigin::Dependency {
            project: "6f1c2a52-8f0e-4d55-9a57-1f1b8f6f0a11".to_owned(),
            folder: "gripper".to_owned(),
            version: "ab".repeat(32),
            project_name: Some("Gripper".to_owned()),
        }
    );
    assert_eq!(serde_json::to_value(&source).unwrap(), wire);
}

/// The project's interpreter lists an import's source with no project name, which the runtime
/// names from the import's project file.
#[test]
fn an_imports_source_listed_with_no_project_name_reads_with_none() {
    let source: NodeTypeSourceReadWithoutRunningIt = serde_json::from_value(serde_json::json!({
        "source": "dependency",
        "project": "6f1c2a52-8f0e-4d55-9a57-1f1b8f6f0a11",
        "folder": "gripper",
        "version": "ab".repeat(32),
        "node_types": [],
        "graph_generators": [],
        "unreadable_modules": [],
    }))
    .unwrap();

    assert!(matches!(
        source.origin,
        NodeTypeSourceOrigin::Dependency {
            project_name: None,
            ..
        }
    ));
}

#[test]
fn a_refusal_carries_its_code_and_leaves_out_every_place_it_does_not_name() {
    let refusal = ControlOperationRefusalOnTheWire::of_the_action(
        "transact",
        ControlOperationRefusalCode::ParamsDoNotMatchSchema,
        "missing field `stream`",
    );

    assert_eq!(
        serde_json::to_value(&refusal).unwrap(),
        serde_json::json!({
            "refusal_code": "params_do_not_match_schema",
            "action": "transact",
            "runtime_words": "missing field `stream`",
        })
    );
}

#[test]
fn a_refusal_code_a_client_does_not_know_reads_as_refused() {
    let refusal: ControlOperationRefusalOnTheWire = serde_json::from_value(serde_json::json!({
        "refusal_code": "a_code_added_after_this_client",
        "action": "transact",
        "runtime_words": "no",
    }))
    .unwrap();

    assert_eq!(refusal.refusal_code, ControlOperationRefusalCode::Refused);
}

#[test]
fn a_refusal_from_a_runtime_that_sends_no_code_reads_as_refused() {
    let refusal: ControlOperationRefusalOnTheWire = serde_json::from_value(serde_json::json!({
        "action": "transact",
        "refused_operation_index": 1,
        "runtime_words": "no",
    }))
    .unwrap();

    assert_eq!(refusal.refusal_code, ControlOperationRefusalCode::Refused);
    assert_eq!(refusal.refused_operation_index, Some(1));
}

#[test]
fn a_refusal_names_a_file_place_and_a_suggested_call_as_the_wire_spells_them() {
    let refusal = ControlOperationRefusalOnTheWire {
        refused_params_pointer: Some("/operations/0/stream".to_owned()),
        refused_file: Some(ProjectFilePlaceOnTheWire {
            path: "nodes/blur.py".to_owned(),
            line: Some(4),
            column: None,
        }),
        suggested_call: Some(SuggestedOperationCall {
            operation: "read_project_file".to_owned(),
            params: serde_json::Map::from_iter([(
                "path".to_owned(),
                serde_json::Value::from("nodes/blur.py"),
            )]),
        }),
        ..ControlOperationRefusalOnTheWire::of_the_action(
            "write_project_file",
            ControlOperationRefusalCode::Refused,
            "changed since it was read",
        )
    };

    let on_the_wire = serde_json::to_value(&refusal).unwrap();

    assert_eq!(
        on_the_wire["refused_params_pointer"],
        "/operations/0/stream"
    );
    assert_eq!(
        on_the_wire["refused_file"],
        serde_json::json!({"path": "nodes/blur.py", "line": 4})
    );
    assert_eq!(
        on_the_wire["suggested_call"],
        serde_json::json!({"operation": "read_project_file", "params": {"path": "nodes/blur.py"}})
    );
    assert_eq!(
        serde_json::from_value::<ControlOperationRefusalOnTheWire>(on_the_wire).unwrap(),
        refusal
    );
}

#[test]
fn a_graph_answer_reads_as_one_stream_or_every_stream_and_writes_back_as_it_was_read() {
    let one_stream = serde_json::json!({
        "stream": "rig-main-7bd4ff",
        "nodes": [{
            "id": "1c1c1c1c-1c1c-4c1c-8c1c-1c1c1c1c1c1c",
            "type": "tatolab.stream:Mixer",
            "kind": "process",
            "name": "mixer",
            "ports": {
                "inputs": [
                    {"name": "gain", "description": "", "port_kind": "data",
                     "delivery_profile": "newest", "pin_type": {"type": "float"},
                     "flow": "value", "value": 0.25, "value_comes_from": "live"},
                    {"name": "trim", "description": "", "port_kind": "data",
                     "delivery_profile": "newest", "value": 0.5, "value_comes_from": "saved"},
                    {"name": "pan", "description": "", "port_kind": "data",
                     "delivery_profile": "newest", "pin_default": 0.0, "value": 0.0,
                     "value_comes_from": "default"},
                    {"name": "level", "description": "", "port_kind": "data",
                     "delivery_profile": "newest", "value_comes_from": "wire"},
                    {"name": "bias", "description": "", "port_kind": "data",
                     "delivery_profile": "newest", "pin_default": null, "value": null},
                    {"name": "video", "description": "", "port_kind": "data",
                     "delivery_profile": "newest"},
                    {"name": "reading", "description": "", "port_kind": "data",
                     "delivery_profile": "newest", "member_values": [
                        {"member": "level", "value": 1.0, "value_comes_from": "live"},
                        {"member": "label", "value": null},
                     ]},
                ],
                "outputs": [
                    {"name": "out", "description": "", "port_kind": "data",
                     "delivery_profile": null},
                ],
            },
            "input_values": {"frame_width": 640, "trim": 0.5},
            "components": {
                "state": "Running",
                "failed_because": null,
                "process_raising_because": null,
                "not_ready_because": null,
                "metrics": {"frames_dropped": 2, "dropped_bags_by_link": {"L1": 2},
                            "refused_bags_by_output_port": {},
                            "written_bags_by_output_port": {"out": 40}},
                "host": {"inside_the_read_of": ["reader"]},
            },
        }],
        "links": [{"id": "L1", "source": {"node": "a", "port": "out"},
                   "target": {"node": "mixer", "port": "level"}, "capacity": 4,
                   "state": "wired", "free_conversion": true,
                   "warnings": [{"warning": "vector_read_as_a_color",
                                 "words": "a Vector is read as a Color"}],
                   "components": {"state": "Wired"}}],
        "clock": {"mode": "stepped", "step_ns": 1000, "pace": null, "stop_after_steps": 3},
        "machine": "rig",
    });
    let every_stream = serde_json::json!({ "machine": "rig", "streams": [one_stream.clone()] });

    let read_one: GraphToolResult = serde_json::from_value(one_stream.clone()).unwrap();
    let GraphToolResult::OneStream(graph) = &read_one else {
        panic!("one stream's graph reads as one stream: {read_one:?}");
    };
    let inputs = &graph.nodes[0].ports.inputs;
    let comes_from: Vec<Option<InputValueComesFromOnTheWire>> = inputs
        .iter()
        .map(|input| {
            input
                .value_read
                .as_ref()
                .and_then(|read| read.value_comes_from)
        })
        .collect();
    assert_eq!(
        comes_from,
        [
            Some(InputValueComesFromOnTheWire::Live),
            Some(InputValueComesFromOnTheWire::Saved),
            Some(InputValueComesFromOnTheWire::Default),
            Some(InputValueComesFromOnTheWire::Wire),
            None,
            None,
            None,
        ]
    );
    assert_eq!(
        inputs[4].value_read,
        Some(InputValueReadOnTheWire {
            value: Some(serde_json::Value::Null),
            value_comes_from: None,
            member_values: None,
        }),
        "an input reading nothing reads a null value"
    );
    assert_eq!(
        (
            &inputs[5].value_read,
            &graph.nodes[0].ports.outputs[0].value_read
        ),
        (&None, &None),
        "an input with neither key, and an output, read no value"
    );
    assert_eq!(
        inputs[6].value_read,
        Some(InputValueReadOnTheWire {
            value: None,
            value_comes_from: None,
            member_values: Some(vec![
                BundleMemberValueReadOnTheWire {
                    member: "level".to_owned(),
                    value: Some(serde_json::json!(1.0)),
                    value_comes_from: Some(InputValueComesFromOnTheWire::Live),
                },
                BundleMemberValueReadOnTheWire {
                    member: "label".to_owned(),
                    value: Some(serde_json::Value::Null),
                    value_comes_from: None,
                },
            ]),
        }),
        "a bundle input reads each member alone, a member reading nothing a null value"
    );
    assert_eq!(
        inputs
            .iter()
            .map(|input| input.pin_default.clone())
            .collect::<Vec<_>>(),
        [
            None,
            None,
            Some(serde_json::json!(0.0)),
            None,
            Some(serde_json::Value::Null),
            None,
            None
        ],
        "a declared null default reads apart from no default"
    );
    assert!(inputs[0].pin.is_some() && inputs[1].pin.is_none());
    let link = &graph.links[0];
    assert!(
        link.marks.free_conversion,
        "a link that converts for free says so: {link:?}"
    );
    assert_eq!(
        link.marks.warnings,
        [PinLinkWarningOnTheWire::VectorReadAsAColor {
            words: "a Vector is read as a Color".to_owned()
        }],
        "a warned link carries its warnings and their words"
    );
    assert_eq!(
        graph.nodes[0].components.state,
        Some(NodeStateOnTheWire::Running)
    );
    assert_eq!(serde_json::to_value(&read_one).unwrap(), one_stream);

    let read_every: GraphToolResult = serde_json::from_value(every_stream.clone()).unwrap();
    assert!(
        matches!(read_every, GraphToolResult::EveryStream(_)),
        "every stream's graph reads as every stream: {read_every:?}"
    );
    assert_eq!(serde_json::to_value(&read_every).unwrap(), every_stream);
}

/// A link not wired is recovered on the link: the runtime wires it again by itself, and a
/// reconnect tries again at once.
///
/// Mental-revert: mapping it to another recovery sends the person away from the link the stream
/// recovers in by itself.
#[test]
fn a_link_not_wired_is_spelled_as_the_wire_carries_it_and_recovered_on_the_link() {
    let diagnostic = DiagnosticOnTheWire::of(
        DiagnosticKindOnTheWire::LinkNotWired,
        DiagnosticPlaceOnTheWire::Link {
            from_node: "Camera".to_owned(),
            from_port: "video".to_owned(),
            to_node: "Blur".to_owned(),
            to_port: "video".to_owned(),
            comp: None,
        },
        "its input `video` reads nothing: the link into it is not wired".to_owned(),
    );
    assert_eq!(
        serde_json::to_value(&diagnostic).unwrap(),
        serde_json::json!({
            "kind": "link_not_wired",
            "place": {
                "on": "link",
                "from_node": "Camera",
                "from_port": "video",
                "to_node": "Blur",
                "to_port": "video",
            },
            "words": "its input `video` reads nothing: the link into it is not wired",
            "recovery": "fix_the_link",
        })
    );
}

#[test]
fn each_computed_value_kind_is_spelled_as_the_wire_carries_it_with_its_own_recovery() {
    let spelled = [
        (
            DiagnosticKindOnTheWire::ComputedValueNotYetBuilt,
            "computed_value_not_yet_built",
            "wait_for_the_node",
        ),
        (
            DiagnosticKindOnTheWire::ComputedValueBuildFailed,
            "computed_value_build_failed",
            "change_an_input_the_build_read",
        ),
        (
            DiagnosticKindOnTheWire::ComputedValueBuildPanicked,
            "computed_value_build_panicked",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::ComputedValueComparisonPanicked,
            "computed_value_comparison_panicked",
            "fix_the_code",
        ),
    ];
    for (kind, kind_spelled, recovery_spelled) in spelled {
        let diagnostic = DiagnosticOnTheWire::of(
            kind,
            DiagnosticPlaceOnTheWire::Node {
                node_id: "n-1".to_owned(),
                node_name: "blur".to_owned(),
                comp: None,
            },
            "its words".to_owned(),
        );
        let wire = serde_json::to_value(&diagnostic).unwrap();
        assert_eq!(wire["kind"], kind_spelled);
        assert_eq!(wire["recovery"], recovery_spelled);
        let read: DiagnosticOnTheWire = serde_json::from_value(wire).unwrap();
        assert_eq!(read, diagnostic);
    }
}

#[test]
fn each_node_kind_and_language_is_named_as_it_is_written() {
    for kind in GraphNodeKindOnTheWire::EVERY_KIND {
        assert_eq!(serde_json::to_value(kind).unwrap(), kind.name());
    }
    for language in FunctionNodeLanguageOnTheWire::EVERY_LANGUAGE {
        assert_eq!(serde_json::to_value(language).unwrap(), language.name());
    }
}

/// A node a newer runtime inserted for a reason this client does not know still reads as
/// inserted, its node type kept, the reason read as `for_another_reason`.
///
/// Mental-revert: a reason read only among the ones this client knows fails the flattened
/// `inserted`, which then reads as absent, the node as one an operation added.
#[test]
fn a_node_inserted_for_a_reason_this_client_does_not_know_still_reads_as_inserted() {
    let added: GraphTransactionAddedNode = serde_json::from_value(serde_json::json!({
        "stream": "main-1a2b3c",
        "node": "7f3e2d1c-0000-4000-8000-000000000001",
        "name": "splitbundle",
        "node_type": "tatolab.stream:SplitBundle",
        "inserted_because": "splits_a_bundle",
    }))
    .unwrap();

    assert_eq!(
        added.inserted,
        Some(InsertedNodeOnTheWire {
            node_type: "tatolab.stream:SplitBundle".to_owned(),
            inserted_because: GraphTransactionNodeInsertedBecause::ForAnotherReason,
        })
    );
}

#[test]
fn a_condition_value_this_client_does_not_know_reads_as_its_sets_fallback() {
    let read: StreamConditionOnTheWire = serde_json::from_value(serde_json::json!({
        "load": "resident",
        "health": "wobbly",
        "diagnostics": [{
            "kind": "gpu_lost",
            "place": { "on": "stream" },
            "words": "the GPU was lost",
            "recovery": "replace_the_gpu",
        }],
    }))
    .unwrap();
    assert_eq!(read.load, StreamLoadOnTheWire::NotLoaded);
    assert_eq!(read.health, StreamHealthOnTheWire::Failed);
    assert_eq!(read.diagnostics[0].kind, DiagnosticKindOnTheWire::Other);
    assert_eq!(read.diagnostics[0].words, "the GPU was lost");
    assert_eq!(
        read.diagnostics[0].recovery,
        DiagnosticRecoveryOnTheWire::RetryTheLoad
    );
    assert_eq!(
        serde_json::from_value::<NodeHealthOnTheWire>(serde_json::json!("flickering")).unwrap(),
        NodeHealthOnTheWire::Failed
    );
}

#[test]
fn an_audio_capture_device_kind_this_client_does_not_know_reads_as_other() {
    let read: ListAudioCaptureDevicesToolResult = serde_json::from_value(serde_json::json!({
        "audio_backend": "pipewire",
        "devices": [
            { "id": "mic", "name": "Mic", "kind": "input" },
            { "id": "sink.monitor", "name": "Monitor of Sink", "kind": "output_monitor" },
            { "id": "bus", "name": "Bus", "kind": "network_bus" },
        ],
    }))
    .unwrap();
    let kinds: Vec<AudioCaptureDeviceKindOnTheWire> =
        read.devices.iter().map(|device| device.kind).collect();
    assert_eq!(
        kinds,
        [
            AudioCaptureDeviceKindOnTheWire::Input,
            AudioCaptureDeviceKindOnTheWire::OutputMonitor,
            AudioCaptureDeviceKindOnTheWire::Other,
        ]
    );
}

#[test]
fn a_listing_from_a_runtime_before_conditions_reads_with_none() {
    let listed: ListStreamsToolResultStream = serde_json::from_value(serde_json::json!({
        "stream": "main", "display_name": "main", "location": null, "state": "running",
        "node_count": 1, "failed_because": null,
        "capture_devices_whose_access_was_never_asked_for": [], "action": null, "step": null,
    }))
    .unwrap();
    assert_eq!(listed.condition, None);
}

#[test]
fn stream_facts_are_tagged_by_the_pin_type_they_describe_alone_and_read_back() {
    use streamlib_node_schema::pin_type::{PinFlow, PinType, ResolvedPin};
    use streamlib_node_schema::{ImageStreamFacts, ImageStreamFrameRate, PacketsStreamFacts};

    let thirty_frames_a_second = streamlib_node_schema::PortStreamFacts::from(ImageStreamFacts {
        frame_rate: Some(ImageStreamFrameRate {
            numerator: 30,
            denominator: 1,
        }),
        ..ImageStreamFacts::default()
    });
    let texture = ResolvedPin {
        pin_type: PinType::Texture {
            pixel_formats: Vec::new(),
        },
        flow: PinFlow::Stream,
    };
    let named = PortStreamFactsOnTheWire::of_the_facts_on_a_port_of(
        thirty_frames_a_second.clone(),
        Some(&texture),
    )
    .unwrap();
    let rendered = serde_json::to_value(&named).unwrap();
    assert_eq!(
        rendered,
        serde_json::json!({
            "type": "texture",
            "frame_rate": {"numerator": 30, "denominator": 1},
        })
    );
    assert_eq!(
        serde_json::from_value::<PortStreamFactsOnTheWire>(rendered).unwrap(),
        named
    );

    let opus = streamlib_node_schema::PortStreamFacts::from(PacketsStreamFacts {
        rfc6381_codec: Some("opus".to_string()),
        ..PacketsStreamFacts::default()
    });
    let encoded_audio = ResolvedPin {
        pin_type: PinType::EncodedAudio { codecs: Vec::new() },
        flow: PinFlow::Stream,
    };
    assert_eq!(
        serde_json::to_value(
            PortStreamFactsOnTheWire::of_the_facts_on_a_port_of(opus.clone(), Some(&encoded_audio))
                .unwrap()
        )
        .unwrap(),
        serde_json::json!({"type": "encoded_audio", "rfc6381_codec": "opus"})
    );

    assert_eq!(
        PortStreamFactsOnTheWire::of_the_facts_on_a_port_of(opus.clone(), None),
        None,
        "a port with no pin type serves no facts"
    );
    assert_eq!(
        PortStreamFactsOnTheWire::of_the_facts_on_a_port_of(opus, Some(&texture)),
        None,
        "facts its pin type does not describe are not served"
    );
    assert!(
        serde_json::from_value::<PortStreamFactsOnTheWire>(
            serde_json::json!({"type": "texture", "fps": 30})
        )
        .is_err(),
        "a key the facts do not have is still refused"
    );
    assert!(
        serde_json::from_value::<PortStreamFactsOnTheWire>(
            serde_json::json!({"family": "image", "frame_rate": {"numerator": 30, "denominator": 1}})
        )
        .is_err(),
        "facts tagged by their family alone are no longer read"
    );
}

#[test]
fn an_open_viewer_answer_names_the_ports_pin_type_and_a_port_with_none_answers_as_before() {
    use streamlib_node_schema::pin_type::PinType;

    let untyped = OpenViewerToolResult {
        viewer: "main/1c1c1c1c-1c1c-4c1c-8c1c-1c1c1c1c1c1c/audio".to_string(),
        stream: "main".to_string(),
        node_id: "1c1c1c1c-1c1c-4c1c-8c1c-1c1c1c1c1c1c".to_string(),
        node_name: "tone".to_string(),
        port: "audio".to_string(),
        iceoryx2_domain_root: "/run/user/1000/streamlib/iceoryx2".to_string(),
        channel: "tone/audio".to_string(),
        wake_service: "tone/audio/wake".to_string(),
        pin_type: None,
        viewer_reads: OutputPortViewerReads::EveryMessage,
        surface_share_address: None,
        display_view: None,
    };
    let rendered = serde_json::to_value(&untyped).unwrap();
    assert!(rendered.get("pin_type").is_none(), "{rendered}");
    assert_eq!(
        serde_json::from_value::<OpenViewerToolResult>(rendered).unwrap(),
        untyped
    );

    let audio = OpenViewerToolResult {
        pin_type: Some(PinType::Audio {}),
        ..untyped
    };
    let rendered = serde_json::to_value(&audio).unwrap();
    assert_eq!(rendered["pin_type"], serde_json::json!({"type": "audio"}));
    assert_eq!(rendered["viewer_reads"], "every_message");
    assert_eq!(
        serde_json::from_value::<OpenViewerToolResult>(rendered).unwrap(),
        audio
    );
}

#[test]
fn an_open_viewer_answer_names_the_display_view_it_was_taken_through_and_one_with_none_omits_it() {
    let through_the_view = OpenViewerToolResult {
        viewer: "main/1c1c1c1c-1c1c-4c1c-8c1c-1c1c1c1c1c1c/scene_linear".to_string(),
        stream: "main".to_string(),
        node_id: "1c1c1c1c-1c1c-4c1c-8c1c-1c1c1c1c1c1c".to_string(),
        node_name: "render".to_string(),
        port: "scene_linear".to_string(),
        iceoryx2_domain_root: "/run/user/1000/streamlib/iceoryx2".to_string(),
        channel: "view/displayed".to_string(),
        wake_service: "view/displayed/wake".to_string(),
        pin_type: None,
        viewer_reads: OutputPortViewerReads::LatestMessage,
        surface_share_address: None,
        display_view: Some(DisplayViewOfAViewer {
            display: "sRGB - Display".to_string(),
            view: "ACES 2.0 - SDR 100 nits (Rec.709)".to_string(),
            color_space: "sRGB - Display".to_string(),
        }),
    };
    let rendered = serde_json::to_value(&through_the_view).unwrap();
    assert_eq!(rendered["display_view"]["color_space"], "sRGB - Display");
    assert_eq!(
        serde_json::from_value::<OpenViewerToolResult>(rendered).unwrap(),
        through_the_view
    );
    let as_written = OpenViewerToolResult {
        display_view: None,
        ..through_the_view
    };
    assert!(
        serde_json::to_value(&as_written)
            .unwrap()
            .get("display_view")
            .is_none()
    );
}

#[test]
fn a_display_listed_without_the_color_space_of_each_view_reads_as_naming_none() {
    let listed: DisplayInAnOcio =
        serde_json::from_value(serde_json::json!({"name": "sRGB - Display", "views": ["Raw"]}))
            .unwrap();
    assert!(listed.color_space_of_each_view.is_empty());
}
