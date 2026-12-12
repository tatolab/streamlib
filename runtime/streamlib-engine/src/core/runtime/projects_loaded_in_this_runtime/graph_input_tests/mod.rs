// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A comp's graph inputs: the `value` input of each top-level `GraphInput`, a setting read
//! each run, set live or saved like any input, published on its `value` output at the project's
//! start and on each change, and kept across a close and a restart, or reset at the close, as its
//! `lifetime` says.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use serial_test::serial;
use streamlib_ipc_types::{
    ArrayFrameAttributeResidency, ArrayFrameDescriptorBody, DataChannelPayloadDescriptorKind,
    MessageReadFromAReservedSlot, OutputPortViewerReader, array_frame_attribute_table_of,
};
use streamlib_project_repository::{
    CompGraphOperation, PROJECT_FILE_NAME, ProjectStore, ProjectStoreTableName, TatolabProjectFile,
};
use uuid::Uuid;

use crate::core::context::{LIVE_INPUT_VALUES_TABLE, key_of_the_node};
use crate::core::error::Error;
use crate::core::graph::graph_interface_resolution::GRAPH_INPUT_NODE_TYPE;
use crate::core::graph::graph_snapshot::GraphSnapshot;
use crate::core::graph::input_values::{
    InputValueToSetLive, InputValuesSetLive, LiveInputValueSetRefusal,
};
use crate::core::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use crate::core::runtime::{
    LoadedProjectInThisRuntime, OutputPortViewerHeldOpen, Runner, RuntimeOperations,
};
use crate::core::test_support::{
    MockOutputOnlyNode, a_temporary_directory_at_owner_only_mode, ensure_test_mocks_registered,
};
use crate::core::{InputLinkPortRef, NodeRunId, OutputLinkPortRef};

mod graph_input_pin_type_tests;
mod graph_input_port_takes_no_wire_tests;
mod graph_input_relink_lifetime_and_range_tests;

const ARRIVES_WITHIN: Duration = Duration::from_secs(5);

/// The input of a `GraphInput` its value is set on, and the output it is published on.
const VALUE: &str = "value";

fn a_project_on_disk() -> tempfile::TempDir {
    let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    std::fs::write(
        project_directory.path().join(PROJECT_FILE_NAME),
        TatolabProjectFile::of_a_new_project("acme-show")
            .canonical_bytes()
            .unwrap(),
    )
    .unwrap();
    project_directory
}

fn an_async_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// A project `acme-show` on disk, its project `a` loaded in a runner of its own.
fn a_runner_holding_the_project_of_the_project_at(
    project_directory: &Path,
) -> (Arc<Runner>, Arc<LoadedProjectInThisRuntime>) {
    ensure_test_mocks_registered();
    let runner = Runner::new().expect("the engine builds");
    let project = runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory,
            "a",
        ))
        .expect("the project loads");
    (runner, project)
}

/// A top-level `GraphInput` named `name` with the UUID `node`, as a comp document holds it.
fn a_graph_input_in_a_document(node: Uuid, name: &str, input_values: Value) -> Value {
    json!({ "id": node, "name": name, "type": GRAPH_INPUT_NODE_TYPE, "input_values": input_values })
}

fn load_the_graph_inputs(project: &LoadedProjectInThisRuntime, graph_inputs: Vec<Value>) {
    project
        .load_graph_snapshot_into_this_comp(
            &GraphSnapshot::from_graph_document(json!({ "nodes": graph_inputs })).unwrap(),
            None,
        )
        .expect("the graph loads");
}

fn run(project: &Arc<LoadedProjectInThisRuntime>) {
    project.start().expect("the project starts");
    project
        .wait_until_every_node_is_running(Duration::from_secs(30))
        .expect("the GraphInput runs");
}

fn a_reader_of_the_value_of(
    project: &LoadedProjectInThisRuntime,
    async_runtime: &tokio::runtime::Runtime,
    node: Uuid,
) -> (OutputPortViewerHeldOpen, OutputPortViewerReader) {
    let viewer = async_runtime
        .block_on(project.open_a_viewer_of_an_output_port(
            node.to_string(),
            VALUE.to_string(),
            None,
        ))
        .expect("a running GraphInput's value opens a viewer");
    let hand_off = viewer.hand_off().clone();
    let reader = OutputPortViewerReader::subscribe(
        &hand_off.iceoryx2_domain_root,
        &hand_off.channel_service_name,
        &hand_off.wake_service_name,
        "a-reader",
        hand_off.viewer_reads,
    )
    .expect("the reader subscribes to the port's channel");
    (viewer, reader)
}

fn the_next_message_read(reader: &mut OutputPortViewerReader) -> MessageReadFromAReservedSlot {
    let gave_up_at = Instant::now() + ARRIVES_WITHIN;
    loop {
        if let Some(message) = reader.read_the_latest_message().expect("the reader reads") {
            return message;
        }
        assert!(Instant::now() < gave_up_at, "no message reached the reader");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The numbers the one attribute of the array frame `message` holds.
fn the_numbers_an_array_frame_holds(message: &MessageReadFromAReservedSlot) -> Vec<f64> {
    let rows = array_frame_attribute_table_of(
        ArrayFrameDescriptorBody::from_descriptor_body(&message.payload_descriptor.body),
        &message.payload,
    )
    .expect("an array frame reads");
    let ArrayFrameAttributeResidency::Cpu {
        payload_byte_offset,
        byte_len,
    } = rows[0].residency
    else {
        panic!("a CPU attribute");
    };
    message.payload[payload_byte_offset as usize..(payload_byte_offset + byte_len) as usize]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|element| f64::from_le_bytes(*element))
        .collect()
}

fn the_value_read(reader: &mut OutputPortViewerReader) -> Value {
    rmp_serde::from_slice(&the_next_message_read(reader).payload).unwrap()
}

/// Read `reader` until it reads `expected`, failing when it does not within the wait.
fn read_until_it_reads(reader: &mut OutputPortViewerReader, expected: &Value) {
    let gave_up_at = Instant::now() + ARRIVES_WITHIN;
    loop {
        if let Some(message) = reader.read_the_latest_message().expect("the reader reads") {
            let read_back: Value = rmp_serde::from_slice(&message.payload).unwrap();
            if &read_back == expected {
                return;
            }
        }
        assert!(
            Instant::now() < gave_up_at,
            "{expected} never reached the reader"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn the_value_a_new_reader_is_handed(
    project: &LoadedProjectInThisRuntime,
    async_runtime: &tokio::runtime::Runtime,
    node: Uuid,
) -> Value {
    let (_viewer, mut reader) = a_reader_of_the_value_of(project, async_runtime, node);
    the_value_read(&mut reader)
}

fn set_live(
    project: &LoadedProjectInThisRuntime,
    node: Uuid,
    value: Value,
) -> std::result::Result<InputValuesSetLive, LiveInputValueSetRefusal> {
    project.set_input_values_live(&[InputValueToSetLive {
        member: None,
        node,
        input: VALUE.to_owned(),
        value: Some(value),
    }])
}

fn set_the_saved_input(
    project: &LoadedProjectInThisRuntime,
    async_runtime: &tokio::runtime::Runtime,
    node: Uuid,
    input: &str,
    value: Value,
) {
    async_runtime
        .block_on(project.apply_a_comp_graph_operation_live(
            CompGraphOperation::SetNodeInputValue {
                member: None,
                node,
                input: input.to_owned(),
                from: None,
                to: Some(value),
            },
        ))
        .unwrap_or_else(|refusal| panic!("`{input}` is saved: {refusal}"));
}

fn the_rendered_node(project: &LoadedProjectInThisRuntime, node: Uuid) -> Value {
    let rendered = project.to_json().unwrap();
    rendered["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|rendered_node| rendered_node["id"] == node.to_string())
        .unwrap_or_else(|| panic!("`graph` renders {node}: {rendered}"))
        .clone()
}

/// The value the `GraphInput` `node` saves on its `value` input, beside its settings.
fn the_saved_value_of(project: &LoadedProjectInThisRuntime, node: Uuid) -> Option<Value> {
    project.compiler.scope_reading(|graph| {
        graph
            .node_by_uuid(node)
            .expect("the graph holds it")
            .input_values
            .get("value")
            .cloned()
    })
}

fn the_live_value_of(project: &LoadedProjectInThisRuntime, node: Uuid) -> Option<Value> {
    project
        .compiler
        .scope_reading(|graph| graph.live_input_values().value_of(node, VALUE))
}

fn the_project_store_of(
    project: &LoadedProjectInThisRuntime,
    project_directory: &Path,
) -> Arc<ProjectStore> {
    project
        .engine_resources_shared_by_every_project()
        .project_stores_open_in_this_runtime
        .the_store_of_the_project_at(project_directory)
        .expect("the project's store opens")
}

fn the_value_the_project_store_keeps_live(
    project_store: &ProjectStore,
    node: Uuid,
) -> Option<Value> {
    project_store
        .read(LIVE_INPUT_VALUES_TABLE, &key_of_the_node(node, VALUE))
        .unwrap()
}

/// A value set live on a `GraphInput`'s `value` input reaches each reader of its `value` output,
/// and `graph` renders it as the value the input reads while the saved value stays the
/// document's `default`.
///
/// Mental-revert: a node that does not publish the values it is handed leaves both readers at
/// the `default`.
#[test]
#[serial]
fn a_value_set_live_on_a_graph_input_reaches_each_reader_and_leaves_the_saved_value() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let cue = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            cue,
            "cue",
            json!({ "port": "cue", "pin_type": { "type": "bundle", "members": [{ "name": "track", "member_type": { "type": "string" } }] }, "default": { "track": "intro" } }),
        )],
    );
    run(&project);
    let (_left_viewer, mut left_reader) = a_reader_of_the_value_of(&project, &async_runtime, cue);
    let (_right_viewer, mut right_reader) = a_reader_of_the_value_of(&project, &async_runtime, cue);

    for record in [json!({ "track": "drop" }), json!({ "track": "outro" })] {
        assert!(matches!(
            set_live(&project, cue, record.clone()).expect("the value is set live"),
            InputValuesSetLive::ApartFromTheGraph(_)
        ));
        for reader in [&mut left_reader, &mut right_reader] {
            read_until_it_reads(reader, &record);
        }
    }

    let rendered = the_rendered_node(&project, cue);
    assert_eq!(
        rendered["components"]["graph_interface"]["current_value"],
        json!({ "track": "outro" }),
        "{rendered}"
    );
    assert_eq!(
        rendered["input_values"][VALUE],
        json!({ "track": "intro" }),
        "{rendered}"
    );
    assert_eq!(
        the_saved_value_of(&project, cue),
        Some(json!({ "track": "intro" }))
    );
    project.stop().expect("the project ends");
}

/// A document's `default`, a `GraphInput`'s `value` before it was an input, opens as the saved
/// value of `value`, which a reader opened after the start is handed with no further publish, and
/// a saved value set later reaches it and renders as the `default`.
///
/// Mental-revert: publishing the start value on a schedule rather than keeping it for a late
/// reader leaves it reading nothing until the schedule fires, and one that never fires leaves it
/// reading nothing at all.
#[test]
#[serial]
fn a_graph_inputs_saved_value_reaches_a_reader_opened_after_it_was_published() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let fader = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            fader,
            "fader",
            json!({ "port": "fader", "pin_type": { "type": "bundle", "members": [{ "name": "level", "member_type": { "type": "float" } }] }, "default": { "level": 0.5 } }),
        )],
    );
    assert_eq!(
        the_saved_value_of(&project, fader),
        Some(json!({ "level": 0.5 }))
    );
    run(&project);
    assert_eq!(
        the_value_a_new_reader_is_handed(&project, &async_runtime, fader),
        json!({ "level": 0.5 })
    );

    set_the_saved_input(
        &project,
        &async_runtime,
        fader,
        VALUE,
        json!({ "level": 0.75 }),
    );

    assert_eq!(
        the_value_a_new_reader_is_handed(&project, &async_runtime, fader),
        json!({ "level": 0.75 })
    );
    let rendered = the_rendered_node(&project, fader);
    assert_eq!(
        rendered["input_values"][VALUE],
        json!({ "level": 0.75 }),
        "a saved edit renders on the `value` input: {rendered}"
    );
    let value_input = rendered["ports"]["inputs"]
        .as_array()
        .and_then(|inputs| inputs.iter().find(|input| input["name"] == VALUE))
        .unwrap_or_else(|| panic!("the running `GraphInput` keeps its `value` input: {rendered}"));
    assert_eq!(
        value_input["member_values"],
        json!([{ "member": "level", "value": 0.75, "value_comes_from": "saved" }]),
        "{rendered}"
    );
    assert_eq!(
        rendered["components"]["graph_interface"]["current_value"],
        json!({ "level": 0.75 }),
        "{rendered}"
    );
    project.stop().expect("the project ends");
}

/// An array set on a `GraphInput` reaches its reader as an array frame.
#[test]
#[serial]
fn an_array_set_on_a_graph_input_reaches_its_reader_as_an_array_frame() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let fader = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            fader,
            "fader",
            json!({ "port": "Fader", "pin_type": {"type": "tensor"}, "range": [0, 1], "default": 0 }),
        )],
    );
    run(&project);
    let (_viewer, mut reader) = a_reader_of_the_value_of(&project, &async_runtime, fader);

    set_live(&project, fader, json!(0.25)).expect("the value is set live");

    let gave_up_at = Instant::now() + ARRIVES_WITHIN;
    loop {
        if let Some(message) = reader.read_the_latest_message().expect("the reader reads") {
            assert_eq!(
                message.payload_descriptor.known_kind().ok(),
                Some(DataChannelPayloadDescriptorKind::ArrayFrame)
            );
            if the_numbers_an_array_frame_holds(&message) == [0.25] {
                break;
            }
        }
        assert!(Instant::now() < gave_up_at, "0.25 never reached the reader");
        std::thread::sleep(Duration::from_millis(5));
    }
    project.stop().expect("the project ends");
}

/// A value the pin type of a `GraphInput` does not take, or a number outside its `range`, is
/// refused naming why, and leaves the value it reads as it was.
#[test]
#[serial]
fn a_value_a_graph_input_does_not_carry_is_refused_naming_why() {
    let project_directory = a_project_on_disk();
    let cue = Uuid::new_v4();
    let fader = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![
            a_graph_input_in_a_document(
                cue,
                "cue",
                json!({ "port": "cue", "pin_type": { "type": "string" } }),
            ),
            a_graph_input_in_a_document(
                fader,
                "fader",
                json!({ "port": "fader", "pin_type": {"type": "tensor"}, "range": [0, 1] }),
            ),
        ],
    );
    run(&project);

    for (node, value, words) in [
        (cue, json!(3), ["`cue`", "takes text"]),
        (fader, json!(2), ["`fader`", "from 0 to 1"]),
    ] {
        match set_live(&project, node, value) {
            Err(LiveInputValueSetRefusal::TheInputDoesNotTakeIt { refusal, .. }) => {
                assert!(
                    words.iter().all(|word| refusal.words.contains(word)),
                    "{}",
                    refusal.words
                );
            }
            other => panic!("the value is refused: {other:?}"),
        }
        assert_eq!(the_live_value_of(&project, node), None);
    }
    project.stop().expect("the project ends");
}

/// A comp's input is found by the port its top-level `GraphInput` declares, compared as an
/// exposed name is cast; one none declares is refused naming the inputs the project has.
#[test]
#[serial]
fn a_stream_input_is_found_by_the_port_its_graph_input_declares() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let cue = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            cue,
            "cue",
            json!({ "port": "Cue", "pin_type": { "type": "string" } }),
        )],
    );
    let found_before_the_start = async_runtime
        .block_on(project.read_the_top_level_graph_input_declaring("cue".to_string(), None))
        .expect("the input is found");
    assert_eq!(found_before_the_start.node, cue);
    assert_eq!(
        found_before_the_start.pin_type,
        Some(crate::core::descriptors::PinType::String {})
    );
    assert!(
        found_before_the_start
            .refusal_while_its_node_does_not_run
            .is_some()
    );
    run(&project);
    assert!(
        async_runtime
            .block_on(project.read_the_top_level_graph_input_declaring("cue".to_string(), None))
            .expect("the input is found")
            .refusal_while_its_node_does_not_run
            .is_none()
    );

    match async_runtime
        .block_on(project.read_the_top_level_graph_input_declaring("fader".to_string(), None))
        .expect_err("an input no GraphInput declares is refused")
    {
        Error::CompHasNoInputNamed {
            input,
            inputs_the_project_has,
            ..
        } => {
            assert_eq!(input, "fader");
            assert_eq!(inputs_the_project_has, ["Cue"]);
        }
        other => panic!("the refusal names the project's inputs: {other}"),
    }
    project.stop().expect("the project ends");
}

/// A `kept` `GraphInput`'s live value is handed to a new reader after a restart of the runtime,
/// from the project's store.
///
/// Mental-revert: a `GraphInput` whose `value` follows the lifetime of a node type's input,
/// rather than its own `lifetime`, keeps nothing in the store and starts from its `default`.
#[test]
#[serial]
fn a_kept_graph_input_reaches_a_new_reader_with_its_value_after_a_restart() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let lights = Uuid::new_v4();
    let the_lights_input = || {
        a_graph_input_in_a_document(
            lights,
            "lights",
            json!({ "port": "lights", "pin_type": { "type": "bundle", "members": [{ "name": "level", "member_type": { "type": "float" } }] }, "default": { "level": 0.0 } }),
        )
    };
    let written = json!({ "level": 0.8 });
    {
        let (_runner, project) =
            a_runner_holding_the_project_of_the_project_at(project_directory.path());
        load_the_graph_inputs(&project, vec![the_lights_input()]);
        run(&project);
        set_live(&project, lights, written.clone()).expect("the value is set live");
        project.stop().expect("the project ends");
        the_project_store_of(&project, project_directory.path())
            .commit_every_waiting_write_now()
            .expect("the store commits");
    }
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(&project, vec![the_lights_input()]);
    run(&project);
    assert_eq!(
        the_value_a_new_reader_is_handed(&project, &async_runtime, lights),
        written
    );
    project.stop().expect("the project ends");
}

/// A `reset` `GraphInput` starts from its saved value at the next open of its project, though
/// its live value lasted while the project ran.
///
/// Mental-revert: keeping a `reset` input's live value in the project's store hands the new
/// reader `{ "on": true }`.
#[test]
#[serial]
fn a_reset_graph_input_starts_from_its_saved_value_at_the_next_open() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let trigger = Uuid::new_v4();
    let the_trigger_input = || {
        a_graph_input_in_a_document(
            trigger,
            "trigger",
            json!({ "port": "trigger", "pin_type": { "type": "bundle", "members": [{ "name": "on", "member_type": { "type": "boolean" } }] }, "default": { "on": false },
                    "lifetime": "reset" }),
        )
    };
    {
        let (_runner, project) =
            a_runner_holding_the_project_of_the_project_at(project_directory.path());
        load_the_graph_inputs(&project, vec![the_trigger_input()]);
        run(&project);
        set_live(&project, trigger, json!({ "on": true })).expect("the value is set live");
        assert_eq!(
            the_value_a_new_reader_is_handed(&project, &async_runtime, trigger),
            json!({ "on": true })
        );
        project.stop().expect("the project ends");
        the_project_store_of(&project, project_directory.path())
            .commit_every_waiting_write_now()
            .expect("the store commits");
    }
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(&project, vec![the_trigger_input()]);
    run(&project);
    assert_eq!(
        the_value_a_new_reader_is_handed(&project, &async_runtime, trigger),
        json!({ "on": false })
    );
    project.stop().expect("the project ends");
}

/// The value a top-level `GraphInput` kept in its own store before its value was an input is
/// carried, once, into the live values of the project's store as the project loads: the input
/// reads it, a reader is handed it, and the old key is gone.
///
/// Mental-revert: no carry leaves the input at its `default` and the old key in place.
#[test]
#[serial]
fn the_value_a_graph_input_kept_under_its_old_key_is_carried_into_its_live_value() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let lights = Uuid::new_v4();
    let kept_before = json!({ "level": 0.4 });
    let old_key = format!("{lights}/value");
    let node_store = ProjectStoreTableName::named("node_store");
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    let project_store = the_project_store_of(&project, project_directory.path());
    project_store
        .write(node_store, &old_key, &kept_before)
        .unwrap();

    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            lights,
            "lights",
            json!({ "port": "lights", "pin_type": { "type": "bundle", "members": [{ "name": "level", "member_type": { "type": "float" } }] }, "default": { "level": 0.0 } }),
        )],
    );

    assert_eq!(
        the_live_value_of(&project, lights),
        Some(kept_before.clone())
    );
    assert_eq!(
        the_value_the_project_store_keeps_live(&project_store, lights),
        Some(kept_before.clone())
    );
    assert_eq!(project_store.read(node_store, &old_key).unwrap(), None);
    run(&project);
    assert_eq!(
        the_value_a_new_reader_is_handed(&project, &async_runtime, lights),
        kept_before
    );
    project.stop().expect("the project ends");
}

/// A running `GraphInput` whose `lifetime` changes holds its live value under the new one: kept
/// in the project's store once `kept`, forgotten there once `reset`.
#[test]
#[serial]
fn a_running_graph_input_takes_a_new_lifetime_from_a_change_of_its_config() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let fader = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            fader,
            "fader",
            json!({ "port": "fader", "pin_type": {"type": "tensor"}, "default": 0.0, "lifetime": "reset" }),
        )],
    );
    run(&project);
    let project_store = the_project_store_of(&project, project_directory.path());
    set_live(&project, fader, json!(0.3)).expect("the value is set live");
    assert_eq!(
        the_value_the_project_store_keeps_live(&project_store, fader),
        None
    );

    set_the_saved_input(&project, &async_runtime, fader, "lifetime", json!("kept"));
    assert_eq!(
        the_value_the_project_store_keeps_live(&project_store, fader),
        Some(json!(0.3))
    );
    set_live(&project, fader, json!(0.6)).expect("the value is set live");
    assert_eq!(
        the_value_the_project_store_keeps_live(&project_store, fader),
        Some(json!(0.6))
    );

    set_the_saved_input(&project, &async_runtime, fader, "lifetime", json!("reset"));
    assert_eq!(
        the_value_the_project_store_keeps_live(&project_store, fader),
        None
    );
    assert_eq!(the_live_value_of(&project, fader), Some(json!(0.6)));
    project.stop().expect("the project ends");
}

#[test]
#[serial]
fn a_graph_input_declaring_a_lifetime_that_is_neither_kept_nor_reset_is_refused() {
    let refusal =
        crate::core::graph::graph_interface_resolution::the_value_lifetime_a_graph_input_config_declares(
            Some(&json!({ "lifetime": "forever" })),
        )
        .unwrap_err();
    assert!(
        refusal.contains("\"forever\"") && refusal.contains("\"kept\""),
        "{refusal}"
    );
}

/// A project saved in one map of input values renders that map as `input_values` and none of
/// the keys `graph` rendered before contract 4 derived from it: a node's `config`, `pins` and
/// `exposed_config_fields`, and a port's `family`; a `GraphInput` still renders its
/// `graph_interface.current_value`.
#[test]
#[serial]
fn a_project_saved_with_one_map_of_input_values_renders_that_map_and_no_older_key() {
    let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    std::fs::write(
        project_directory.path().join(PROJECT_FILE_NAME),
        TatolabProjectFile::of_a_new_project("acme-show")
            .canonical_bytes()
            .unwrap(),
    )
    .unwrap();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    let source_type =
        crate::core::test_support::MockSourceTakingOneSetting::node_class_import_path();
    let sink_type = crate::core::test_support::MockInputOnlyNode::node_class_import_path();
    let graph = crate::core::graph::graph_snapshot::GraphSnapshot::from_graph_document(json!({
        "nodes": [
            {"name": "front", "type": source_type.as_str(),
             "input_values": {"frame_width": 640}},
            {"name": "sink", "type": sink_type.as_str(), "input_values": {"in1": {"level": 1}}},
            {"name": "lights",
             "type": crate::core::graph::graph_interface_resolution::GRAPH_INPUT_NODE_TYPE,
             "input_values": {"port": "lights", "pin_type": { "type": "bundle", "members": [{ "name": "level", "member_type": { "type": "float" } }] }, "default": {"level": 0.0}}},
        ]
    }))
    .unwrap();
    project
        .load_graph_snapshot_into_this_comp(&graph, None)
        .expect("the graph loads");

    let rendered = project.to_json().unwrap();
    let node_named = |name: &str| {
        rendered["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == name)
            .unwrap_or_else(|| panic!("`graph` renders {name}: {rendered}"))
            .clone()
    };
    let front = node_named("front");
    assert_eq!(front["input_values"], json!({"frame_width": 640}));
    let sink = node_named("sink");
    assert_eq!(sink["input_values"], json!({"in1": {"level": 1}}));
    assert!(sink["ports"]["inputs"][0].get("family").is_none(), "{sink}");
    let lights = node_named("lights");
    assert_eq!(
        lights["input_values"],
        json!({"port": "lights", "pin_type": { "type": "bundle", "members": [{ "name": "level", "member_type": { "type": "float" } }] }, "value": {"level": 0.0}}),
        "a `GraphInput` holds its saved value on its `value` input"
    );
    assert_eq!(
        lights["components"]["graph_interface"]["current_value"],
        json!({"level": 0.0})
    );
    for node in [&front, &sink, &lights] {
        for key in ["config", "pins", "exposed_config_fields"] {
            assert!(
                node.get(key).is_none(),
                "`graph` renders no `{key}`: {node}"
            );
        }
    }
    project.stop().expect("the project ends");
}

/// A value the project's store keeps live for a `GraphInput` whose pin type no longer takes it is
/// dropped as the project loads: the input reads its saved value, a reader is handed that, and
/// the store keeps nothing for it.
///
/// Mental-revert: holding every kept value without asking the input whether it takes it leaves
/// the string live on a Float input.
#[test]
#[serial]
fn a_kept_value_a_graph_inputs_pin_type_no_longer_takes_is_dropped_at_load() {
    let project_directory = a_project_on_disk();
    let async_runtime = an_async_runtime();
    let fader = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    let project_store = the_project_store_of(&project, project_directory.path());
    project_store
        .write(
            LIVE_INPUT_VALUES_TABLE,
            &key_of_the_node(fader, VALUE),
            &json!("not a number"),
        )
        .unwrap();

    load_the_graph_inputs(
        &project,
        vec![a_graph_input_in_a_document(
            fader,
            "fader",
            json!({ "port": "fader", "pin_type": {"type": "float"}, "default": 0.25 }),
        )],
    );

    assert_eq!(the_live_value_of(&project, fader), None);
    assert_eq!(
        the_value_the_project_store_keeps_live(&project_store, fader),
        None
    );
    run(&project);
    let (_viewer, mut reader) = a_reader_of_the_value_of(&project, &async_runtime, fader);
    let message = the_next_message_read(&mut reader);
    assert_eq!(
        message.payload_descriptor.known_kind().ok(),
        Some(DataChannelPayloadDescriptorKind::ChannelsBlock)
    );
    project.stop().expect("the project ends");
}

/// The run id of the node `node` of `project`.
fn the_run_id_of(project: &LoadedProjectInThisRuntime, node: Uuid) -> NodeRunId {
    project.compiler.scope_reading(|graph| {
        graph
            .node_by_uuid(node)
            .expect("the graph holds it")
            .id
            .clone()
    })
}

/// A link into the `value` of a `GraphInput`, a setting, is refused naming it, and the graph
/// holds no link.
///
/// Mental-revert: without the rule refusing a link into a setting, the link is made.
#[test]
#[serial]
fn a_link_into_the_value_of_a_graph_input_is_refused() {
    let project_directory = a_project_on_disk();
    let cue = Uuid::new_v4();
    let echo = Uuid::new_v4();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    load_the_graph_inputs(
        &project,
        vec![
            a_graph_input_in_a_document(
                cue,
                "cue",
                json!({ "port": "cue", "pin_type": { "type": "string" } }),
            ),
            a_graph_input_in_a_document(
                echo,
                "echo",
                json!({ "port": "echo", "pin_type": { "type": "string" } }),
            ),
        ],
    );

    let refusal = project
        .connect(
            OutputLinkPortRef::new(the_run_id_of(&project, cue), VALUE),
            InputLinkPortRef::new(the_run_id_of(&project, echo), VALUE),
        )
        .expect_err("a link into a setting is refused")
        .to_string();

    assert!(
        refusal.contains("input `value` of `echo`, which takes no wire"),
        "{refusal}"
    );
    assert_eq!(project.to_json().unwrap()["links"], json!([]));
}

/// A comp document holding a link into the `value` of a top-level `GraphInput` is refused as
/// it is validated, naming the setting, before the load adds any node.
///
/// Mental-revert: without the setting rule in the document's validation, the link is refused at
/// its connect, after the load added the graph's nodes.
#[test]
#[serial]
fn a_document_linking_into_the_value_of_a_graph_input_is_refused_at_load() {
    let project_directory = a_project_on_disk();
    let (_runner, project) =
        a_runner_holding_the_project_of_the_project_at(project_directory.path());
    let document = json!({
        "nodes": [
            { "name": "cues", "type": MockOutputOnlyNode::node_class_import_path().as_str() },
            a_graph_input_in_a_document(
                Uuid::new_v4(), "echo", json!({ "port": "echo", "pin_type": { "type": "string" } }),
            ),
        ],
        "links": [{
            "source": { "node": "cues", "port": "out1" },
            "target": { "node": "echo", "port": VALUE },
        }],
    });

    let refusal = project
        .load_graph_snapshot_into_this_comp(
            &GraphSnapshot::from_graph_document(document).unwrap(),
            None,
        )
        .expect_err("a document linking into a setting is refused")
        .to_string();

    assert!(
        refusal.contains("input `value` of `echo`, which takes no wire"),
        "{refusal}"
    );
    assert_eq!(project.node_count(), 0, "the refused load added no node");
}
