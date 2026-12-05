// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;
use streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalCode;

use super::*;

fn the_scene() -> Uuid {
    Uuid::from_u128(0x5ce)
}

fn moving_the_chair(level: Vec<Uuid>, node: String) -> StreamGraphAction {
    StreamGraphAction::EditNodeContents {
        stream: Uuid::from_u128(0x57),
        level,
        node,
        edit: json!({ "path": "/World/Chair", "properties": { "translate": [4, 5, 6] } })
            .as_object()
            .unwrap()
            .clone(),
    }
}

fn made(applied: Result<StreamGraphAction, GraphTransactionRefusal>) -> StreamGraphAction {
    applied.unwrap_or_else(|refusal| panic!("refused: {}", refusal.refusal.runtime_words()))
}

fn the_values(values: Value) -> Map<String, Value> {
    values.as_object().unwrap().clone()
}

#[test]
fn a_contents_edit_comes_to_the_value_set_of_the_input_its_node_keeps_it_in() {
    let mut asked = None;

    let set = made(the_value_set_a_contents_edit_comes_to(
        0,
        moving_the_chair(Vec::new(), the_scene().to_string()),
        |node, edit| {
            asked = Some((node, edit.clone()));
            Ok(the_values(
                json!({ "overrides": "#usda 1.0\nover \"World\" {}\n" }),
            ))
        },
    ));

    assert_eq!(
        set,
        StreamGraphAction::SetNodeInputValue {
            stream: Uuid::from_u128(0x57),
            level: Vec::new(),
            node: the_scene().to_string(),
            input: "overrides".to_owned(),
            member: None,
            value: Some(json!("#usda 1.0\nover \"World\" {}\n")),
        }
    );
    let (node, edit) = asked.unwrap();
    assert_eq!(node, the_scene());
    assert_eq!(edit["path"], json!("/World/Chair"));
}

#[test]
fn every_other_action_is_left_as_it_is_and_asks_no_node() {
    let rename = StreamGraphAction::RenameNode {
        stream: Uuid::from_u128(0x57),
        level: Vec::new(),
        node: the_scene().to_string(),
        name: "room".to_owned(),
    };

    let left = made(the_value_set_a_contents_edit_comes_to(
        0,
        rename.clone(),
        |_, _| panic!("no node is asked for an action that edits no contents"),
    ));

    assert_eq!(left, rename);
}

#[test]
fn a_node_refusing_the_edit_refuses_the_operation_in_its_own_words() {
    let refusal = the_value_set_a_contents_edit_comes_to(
        3,
        moving_the_chair(Vec::new(), the_scene().to_string()),
        |_, _| {
            Err(streamlib::sdk::error::Error::Runtime(
                "`scene` refused the edit: the stage holds no prim /World/Sofa".to_owned(),
            ))
        },
    )
    .unwrap_err();

    assert_eq!(refusal.refused_operation_index, Some(3));
    assert!(
        refusal
            .refusal
            .runtime_words()
            .contains("no prim /World/Sofa"),
        "{}",
        refusal.refusal.runtime_words()
    );
}

#[test]
fn a_contents_edit_of_a_node_named_by_a_label_or_inside_a_placed_stream_is_refused() {
    let named_by_a_label = the_value_set_a_contents_edit_comes_to(
        0,
        moving_the_chair(Vec::new(), "scene".to_owned()),
        |_, _| panic!("no node is asked when none is named by its UUID"),
    )
    .unwrap_err();
    let inside_a_placed_stream = the_value_set_a_contents_edit_comes_to(
        0,
        moving_the_chair(vec![Uuid::from_u128(0xf4a)], the_scene().to_string()),
        |_, _| panic!("no node is asked inside a placed stream"),
    )
    .unwrap_err();

    assert_eq!(
        named_by_a_label.refusal.code_and_place.refusal_code,
        ControlOperationRefusalCode::NodeNotFound
    );
    assert!(
        inside_a_placed_stream
            .refusal
            .runtime_words()
            .contains("stream's own level")
    );
}

#[test]
fn an_answer_naming_other_than_one_input_is_refused() {
    let refusal = the_value_set_a_contents_edit_comes_to(
        0,
        moving_the_chair(Vec::new(), the_scene().to_string()),
        |_, _| Ok(the_values(json!({ "overrides": "", "scene": null }))),
    )
    .unwrap_err();

    assert!(
        refusal.refusal.runtime_words().contains("2 inputs"),
        "{}",
        refusal.refusal.runtime_words()
    );
}
