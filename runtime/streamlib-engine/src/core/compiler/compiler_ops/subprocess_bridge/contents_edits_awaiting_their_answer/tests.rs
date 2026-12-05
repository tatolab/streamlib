// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use super::*;

fn the_overrides(text: &str) -> serde_json::Map<String, serde_json::Value> {
    json!({ "overrides": text }).as_object().unwrap().clone()
}

#[test]
fn an_answer_reaches_the_caller_of_the_command_it_names_and_only_once() {
    let awaiting = ContentsEditsAwaitingTheirAnswer::default();
    let (first, first_answered) = std::sync::mpsc::sync_channel(1);
    let (second, second_answered) = std::sync::mpsc::sync_channel(1);
    awaiting.await_the_answer_to(OutOfProcessCommandId::from_the_wire(1), first);
    awaiting.await_the_answer_to(OutOfProcessCommandId::from_the_wire(2), second);

    let noted = awaiting.note_the_answer_to(
        OutOfProcessCommandId::from_the_wire(2),
        Ok(the_overrides("#usda 1.0")),
    );
    let noted_again = awaiting.note_the_answer_to(
        OutOfProcessCommandId::from_the_wire(2),
        Ok(the_overrides("#usda 1.0")),
    );

    assert_eq!(noted, ContentsEditAnswerNoted::HandedToItsCaller);
    assert_eq!(
        noted_again,
        ContentsEditAnswerNoted::DroppedAsTheAnswerToNoEditAwaited
    );
    assert_eq!(
        second_answered.try_recv().unwrap(),
        Ok(the_overrides("#usda 1.0"))
    );
    assert!(first_answered.try_recv().is_err());
}

#[test]
fn a_helper_given_up_on_answers_every_edit_it_owed_with_why() {
    let awaiting = ContentsEditsAwaitingTheirAnswer::default();
    let (answer, answered) = std::sync::mpsc::sync_channel(1);
    awaiting.await_the_answer_to(OutOfProcessCommandId::from_the_wire(7), answer);

    awaiting.refuse_every_edit_still_awaiting_an_answer("its helper process is gone");

    assert_eq!(
        answered.try_recv().unwrap(),
        Err("its helper process is gone".to_owned())
    );
}

#[test]
fn an_answer_frame_carries_the_input_values_of_an_edit_made_or_why_it_was_refused() {
    assert_eq!(
        the_contents_edit_answer_a_frame_carries(&json!({
            "rpc": "contents_edited", "command_id": 3, "input_values": { "overrides": "#usda 1.0" }
        })),
        Some(Ok(the_overrides("#usda 1.0")))
    );
    assert_eq!(
        the_contents_edit_answer_a_frame_carries(&json!({
            "rpc": "contents_edit_refused", "command_id": 3, "reason": "no prim /World/Sofa"
        })),
        Some(Err("no prim /World/Sofa".to_owned()))
    );
    assert_eq!(
        the_contents_edit_answer_a_frame_carries(&json!({ "rpc": "link_wired" })),
        None
    );
}
