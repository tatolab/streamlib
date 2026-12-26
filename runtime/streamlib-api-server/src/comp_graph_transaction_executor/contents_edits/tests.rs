// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;
use streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalCode;

use super::*;

fn the_scene() -> Uuid {
    Uuid::from_u128(0x5ce)
}

fn moving_the_chair(level: Vec<Uuid>, node: String) -> CompGraphAction {
    CompGraphAction::EditNodeContents {
        comp: Uuid::from_u128(0x57),
        level,
        node,
        edit: json!({ "path": "/World/Chair", "properties": { "translate": [4, 5, 6] } })
            .as_object()
            .unwrap()
            .clone(),
    }
}

fn made(applied: Result<CompGraphAction, GraphTransactionRefusal>) -> CompGraphAction {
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
        CompGraphAction::SetNodeInputValue {
            comp: Uuid::from_u128(0x57),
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
    let rename = CompGraphAction::RenameNode {
        comp: Uuid::from_u128(0x57),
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
fn a_contents_edit_inside_a_comp_is_made_by_its_node_and_set_at_the_same_level() {
    let level = vec![Uuid::from_u128(0xc0), Uuid::from_u128(0xf4a)];

    let set = made(the_value_set_a_contents_edit_comes_to(
        0,
        moving_the_chair(level.clone(), the_scene().to_string()),
        |node, _| {
            assert_eq!(node, the_scene());
            Ok(the_values(json!({ "overrides": "" })))
        },
    ));

    assert_eq!(set.level(), level);
    assert!(matches!(set, CompGraphAction::SetNodeInputValue { .. }));
}

#[test]
fn a_contents_edit_of_a_node_named_by_a_label_is_refused() {
    let named_by_a_label = the_value_set_a_contents_edit_comes_to(
        0,
        moving_the_chair(Vec::new(), "scene".to_owned()),
        |_, _| panic!("no node is asked when none is named by its UUID"),
    )
    .unwrap_err();

    assert_eq!(
        named_by_a_label.refusal.code_and_place.refusal_code,
        ControlOperationRefusalCode::NodeNotFound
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

fn setting_the_overrides_of(node: String) -> CompGraphAction {
    CompGraphAction::SetNodeInputValue {
        comp: Uuid::from_u128(0x57),
        level: Vec::new(),
        node,
        input: "overrides".into(),
        member: None,
        value: Some(json!("")),
    }
}

#[test]
fn a_contents_edit_after_another_operation_on_its_node_is_refused_in_any_spelling_of_its_uuid() {
    let projects = vec!["main".to_owned(), "main".to_owned()];
    let spelled_upper = the_scene().to_string().to_uppercase();

    let refusal = refuse_a_contents_edit_following_another_operation_on_its_node(
        &[
            setting_the_overrides_of(spelled_upper),
            moving_the_chair(Vec::new(), the_scene().to_string()),
        ],
        &projects,
    )
    .expect_err("the edit is refused");

    assert_eq!(refusal.refused_operation_index, Some(1));
    assert!(
        refusal
            .refusal
            .runtime_words()
            .contains("cannot follow another operation on that node"),
        "{}",
        refusal.refusal.runtime_words()
    );
}

#[test]
fn a_contents_edit_before_another_operation_or_on_another_project_is_left_alone() {
    let first_the_edit = refuse_a_contents_edit_following_another_operation_on_its_node(
        &[
            moving_the_chair(Vec::new(), the_scene().to_string()),
            setting_the_overrides_of(the_scene().to_string()),
        ],
        &["main".to_owned(), "main".to_owned()],
    );
    let on_another_project = refuse_a_contents_edit_following_another_operation_on_its_node(
        &[
            setting_the_overrides_of(the_scene().to_string()),
            moving_the_chair(Vec::new(), the_scene().to_string()),
        ],
        &["main".to_owned(), "other".to_owned()],
    );

    assert!(first_the_edit.is_ok());
    assert!(on_another_project.is_ok());
}
