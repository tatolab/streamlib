// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Value, json};
use streamlib_external_control_devices::ExternalControlMove;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget,
    GraphNodeOnTheWire, MidiControlMessageKind,
};
use uuid::Uuid;

use super::action_a_control_moves::ActionAControlMoves;
use super::input_a_control_moves::{InputAControlMoves, InputNamed};
use super::what_a_control_did::{
    HoldOfATarget, PressOrRelease, WhatAControlDid, WhoHoldsEachTarget, WhoPressesAControl,
    is_the_control_moved,
};

const NODE: Uuid = Uuid::from_u128(1);

fn a_pad(device: Option<&str>) -> ExternalControl {
    ExternalControl::Midi {
        device: device.map(str::to_owned),
        channel: 10,
        message: MidiControlMessageKind::Note,
        number: Some(36),
    }
}

pub(super) fn a_binding(behavior: ExternalControlBehavior) -> ExternalControlBinding {
    ExternalControlBinding {
        binding: Uuid::new_v4(),
        control: a_pad(None),
        target: ExternalControlTarget::Input {
            node: NODE,
            input: "value".to_owned(),
            member: None,
            component: None,
        },
        behavior,
        low: None,
        high: None,
        control_low: None,
        control_high: None,
    }
}

pub(super) fn a_press_of_the_pad(how_hard: f64, source: Option<&str>) -> ExternalControlMove {
    ExternalControlMove {
        control: a_pad(Some("a controller")),
        position: how_hard,
        is_a_press_with_no_release: false,
        source: source.map(str::to_owned),
    }
}

/// The input `value` of a node, of the type `pin_type`, reading `value`, as `binding` moves it.
pub(super) fn the_input(
    pin_type: Value,
    value: Value,
    component: Option<&str>,
    binding: &ExternalControlBinding,
) -> Result<InputAControlMoves, String> {
    let mut port = json!({
        "name": "value",
        "annotations": { "range": { "minimum": 10.0, "maximum": 20.0 } },
        "flow": "value",
        "value": value,
        "value_comes_from": "saved",
    });
    port["pin_type"] = pin_type;
    let node: GraphNodeOnTheWire = serde_json::from_value(json!({
        "id": NODE, "name": "a node", "type": "nodes:ANode",
        "ports": { "inputs": [port], "outputs": [] }, "components": {},
    }))
    .expect("the node reads");
    InputAControlMoves::find(
        &[node],
        binding,
        InputNamed {
            node: NODE,
            input: "value",
            member: None,
            component,
        },
    )
}

fn moved_to(position: f64) -> WhatAControlDid {
    WhatAControlDid {
        position,
        press: None,
        hold: None,
    }
}

#[test]
fn a_followed_input_goes_from_its_low_value_to_its_high_value() {
    let follow = a_binding(ExternalControlBehavior::Follow);
    let reversed = ExternalControlBinding {
        low: Some(json!(1.0)),
        high: Some(json!(-1.0)),
        ..follow.clone()
    };
    let menu = json!({ "type": "menu", "option_names": ["day", "dusk", "night"] });
    for (pin_type, reads, component, binding, position, reaches) in [
        (
            json!({ "type": "float" }),
            json!(0.0),
            None,
            &follow,
            0.5,
            json!(15.0),
        ),
        (
            json!({ "type": "float" }),
            json!(0.0),
            None,
            &reversed,
            0.75,
            json!(-0.5),
        ),
        (
            json!({ "type": "integer" }),
            json!(0),
            None,
            &follow,
            0.26,
            json!(13),
        ),
        (
            json!({ "type": "boolean" }),
            json!(false),
            None,
            &follow,
            0.5,
            json!(true),
        ),
        (menu, json!("day"), None, &follow, 0.4, json!("dusk")),
        (
            json!({ "type": "color" }),
            json!({ "red": 1.0, "green": 0.25, "blue": 0.5, "alpha": 1.0 }),
            Some("green"),
            &follow,
            1.0,
            json!({ "red": 1.0, "green": 20.0, "blue": 0.5, "alpha": 1.0 }),
        ),
    ] {
        let mut input =
            the_input(pin_type, reads, component, binding).expect("the input is followed");
        assert_eq!(
            input.the_sets_after(ExternalControlBehavior::Follow, moved_to(position)),
            [Some(reaches)]
        );
        assert_eq!(
            input.the_sets_after(ExternalControlBehavior::Follow, moved_to(position)),
            [],
            "a value it holds is not set again"
        );
    }
}

#[test]
fn a_toggle_starts_from_the_value_read_and_shows_it_on_its_pad() {
    let toggle = a_binding(ExternalControlBehavior::Toggle);
    let mut input = the_input(json!({ "type": "boolean" }), json!(true), None, &toggle)
        .expect("the input is toggled");
    let pressed = WhatAControlDid {
        press: Some(PressOrRelease::Pressed),
        ..moved_to(1.0)
    };
    assert!((input.position_shown() - 1.0).abs() < f64::EPSILON);
    assert_eq!(
        input.the_sets_after(ExternalControlBehavior::Toggle, pressed),
        [Some(json!(false))]
    );
    assert!(input.position_shown().abs() < f64::EPSILON);
    input.value = Some(json!(true));
    assert_eq!(
        input.the_sets_after(ExternalControlBehavior::Toggle, pressed),
        [Some(json!(false))]
    );
}

#[test]
fn only_fire_fires_a_trigger() {
    let trigger = || json!({ "type": "trigger" });
    let fire = a_binding(ExternalControlBehavior::Fire);
    let mut input = the_input(trigger(), Value::Null, None, &fire).expect("the trigger is fired");
    let pressed = WhatAControlDid {
        press: Some(PressOrRelease::Pressed),
        ..moved_to(1.0)
    };
    for _ in 0..2 {
        assert_eq!(
            input.the_sets_after(ExternalControlBehavior::Fire, pressed),
            [None]
        );
    }
    let hold = a_binding(ExternalControlBehavior::Hold);
    assert!(the_input(trigger(), Value::Null, None, &hold).is_err());
    assert!(the_input(json!({ "type": "float" }), json!(0.0), None, &fire).is_err());
}

#[test]
fn a_target_is_held_until_the_last_binding_and_source_holding_it_lets_go() {
    let first = a_binding(ExternalControlBehavior::Hold);
    let second = ExternalControlBinding {
        binding: Uuid::new_v4(),
        ..first.clone()
    };
    let (mut of_the_first, mut of_the_second) =
        (WhoPressesAControl::default(), WhoPressesAControl::default());
    let mut held = WhoHoldsEachTarget::default();
    let here = |how_hard| a_press_of_the_pad(how_hard, None);
    let a_player = |how_hard| a_press_of_the_pad(how_hard, Some("a player"));

    let mut hold_after = |binding, pressed_by: &mut WhoPressesAControl, moved| {
        pressed_by.what_it_did(binding, &moved, &mut held).hold
    };
    assert_eq!(
        hold_after(&first, &mut of_the_first, here(0.1)),
        Some(HoldOfATarget::Begins)
    );
    assert_eq!(hold_after(&first, &mut of_the_first, a_player(1.0)), None);
    assert_eq!(hold_after(&second, &mut of_the_second, here(1.0)), None);
    assert_eq!(hold_after(&first, &mut of_the_first, here(0.0)), None);
    assert_eq!(hold_after(&first, &mut of_the_first, here(0.0)), None);
    assert_eq!(hold_after(&first, &mut of_the_first, a_player(0.0)), None);
    assert_eq!(
        hold_after(&second, &mut of_the_second, here(0.0)),
        Some(HoldOfATarget::Ends)
    );
}

#[test]
fn a_binding_naming_no_device_follows_any() {
    let moved = ExternalControlMove {
        control: a_pad(Some("one")),
        ..a_press_of_the_pad(1.0, None)
    };
    assert!(is_the_control_moved(&a_pad(None), &moved));
    assert!(is_the_control_moved(&a_pad(Some("one")), &moved));
    assert!(!is_the_control_moved(&a_pad(Some("two")), &moved));
}

fn a_key(code: &str, shift: bool) -> ExternalControl {
    ExternalControl::Key {
        code: code.to_owned(),
        ctrl: false,
        shift,
        alt: false,
        meta: false,
    }
}

#[test]
fn a_key_is_pressed_with_the_modifiers_its_binding_names_and_let_go_with_any() {
    let moved = |shift, position| ExternalControlMove {
        control: a_key("KeyW", shift),
        ..a_press_of_the_pad(position, None)
    };
    let (walk, run) = (a_key("KeyW", false), a_key("KeyW", true));
    assert!(is_the_control_moved(&walk, &moved(false, 1.0)));
    assert!(
        is_the_control_moved(&walk, &moved(true, 1.0)),
        "a key still walks while Shift is held"
    );
    assert!(is_the_control_moved(&run, &moved(true, 1.0)));
    assert!(!is_the_control_moved(&run, &moved(false, 1.0)));
    assert!(
        is_the_control_moved(&run, &moved(false, 0.0)),
        "Shift let go first leaves the key held"
    );
    assert!(!is_the_control_moved(
        &a_key("KeyS", false),
        &moved(false, 1.0)
    ));
}

/// A node that carries the action `action`, whose amount is fed by a wire when `is_wired`.
pub(super) fn a_node_of_the_action(node: u128, action: &str, is_wired: bool) -> Value {
    let input = |name: &str, pin_type: &str, value: Value, comes_from: &str| {
        json!({
            "name": name, "pin_type": { "type": pin_type }, "annotations": {}, "flow": "value",
            "value": value, "value_comes_from": comes_from,
        })
    };
    let amount_comes_from = if is_wired { "wire" } else { "default" };
    json!({
        "id": Uuid::from_u128(node), "name": format!("node-{node}"), "type": "nodes:AnAction",
        "ports": {
            "inputs": [
                input("action", "string", json!(action), "saved"),
                input("press", "trigger", Value::Null, "default"),
                input("release", "trigger", Value::Null, "default"),
                input("move_to", "float", json!(0.0), amount_comes_from),
            ],
            "outputs": [],
        },
        "components": {},
    })
}

fn the_action_jump(
    behavior: ExternalControlBehavior,
    high: Option<Value>,
    nodes: &[Value],
) -> Result<ActionAControlMoves, String> {
    let nodes: Vec<GraphNodeOnTheWire> = nodes
        .iter()
        .map(|node| serde_json::from_value(node.clone()).expect("the node reads"))
        .collect();
    let binding = ExternalControlBinding {
        target: ExternalControlTarget::Action {
            action: "jump".to_owned(),
        },
        high,
        ..a_binding(behavior)
    };
    ActionAControlMoves::find(&nodes, &binding, "jump")
}

/// Each node, input and value the action sets after `did`.
fn the_sets(
    action: &mut ActionAControlMoves,
    behavior: ExternalControlBehavior,
    did: WhatAControlDid,
) -> Vec<(u128, String, Option<Value>)> {
    action
        .the_sets_after(behavior, did)
        .into_iter()
        .map(|set| (set.node.as_u128(), set.input, set.value))
        .collect()
}

#[test]
fn an_action_held_is_pressed_and_let_go_on_every_node_that_carries_it() {
    let hold = ExternalControlBehavior::Hold;
    let mut in_a_placed_comp = a_node_of_the_action(9, "walk", false);
    in_a_placed_comp["fragment"] = json!({
        "nodes": [a_node_of_the_action(3, "jump", true)], "links": [],
    });
    let nodes = [
        a_node_of_the_action(1, "jump", false),
        a_node_of_the_action(2, "walk", false),
        in_a_placed_comp,
    ];
    let mut jump = the_action_jump(hold, None, &nodes).expect("two nodes carry it");
    let held = |hold| WhatAControlDid {
        hold: Some(hold),
        ..moved_to(1.0)
    };
    let fired = |node, input: &str| (node, input.to_owned(), None);
    let pushed = |amount: f64| (1, "move_to".to_owned(), Some(json!(amount)));
    assert_eq!(
        the_sets(&mut jump, hold, held(HoldOfATarget::Begins)),
        [fired(1, "press"), fired(3, "press"), pushed(1.0)]
    );
    assert_eq!(
        the_sets(&mut jump, hold, held(HoldOfATarget::Ends)),
        [fired(1, "release"), fired(3, "release"), pushed(0.0)]
    );
    assert!(the_action_jump(hold, None, &nodes[1..2]).is_err());
}

#[test]
fn an_action_is_toggled_by_each_press_and_only_pushed_by_a_fader() {
    let (toggle, follow) = (
        ExternalControlBehavior::Toggle,
        ExternalControlBehavior::Follow,
    );
    let nodes = [a_node_of_the_action(1, "jump", false)];
    let mut jump = the_action_jump(toggle, None, &nodes).expect("a node carries it");
    let (on, off) = (HoldOfATarget::Begins, HoldOfATarget::Ends);
    for (hold, input) in [(on, "press"), (off, "release"), (on, "press")] {
        let pressed = WhatAControlDid {
            hold: Some(hold),
            ..moved_to(1.0)
        };
        assert_eq!(the_sets(&mut jump, toggle, pressed)[0].1, input);
    }
    let mut throttle =
        the_action_jump(follow, Some(json!(2.0)), &nodes).expect("a node carries it");
    assert_eq!(
        the_sets(&mut throttle, follow, moved_to(0.25)),
        [(1, "move_to".to_owned(), Some(json!(0.5)))]
    );
}
