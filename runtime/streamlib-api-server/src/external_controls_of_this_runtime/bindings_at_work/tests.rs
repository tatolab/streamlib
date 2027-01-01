// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;

use super::*;
use crate::external_controls_of_this_runtime::bindings_tests::{
    a_binding, a_node_of_the_action, a_press_of_the_pad, the_input,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlTarget, MidiControlMessageKind,
};

/// A binding of `control` at work on a Float from 0 to 1 that reads 0.
fn a_binding_at_work(control: ExternalControl, behavior: ExternalControlBehavior) -> BindingAtWork {
    let saved = ExternalControlBinding {
        control,
        low: Some(json!(0.0)),
        high: Some(json!(1.0)),
        ..a_binding(behavior)
    };
    BindingAtWork {
        moves: the_input_moved(json!({ "type": "float" }), json!(0.0), &saved),
        ..BindingAtWork::of(saved)
    }
}

/// The input `saved` moves, of the type `pin_type` and reading `value`.
fn the_input_moved(
    pin_type: Value,
    value: Value,
    saved: &ExternalControlBinding,
) -> Result<WhatABindingMoves, String> {
    let ExternalControlTarget::Input {
        node,
        input,
        component,
        ..
    } = &saved.target
    else {
        panic!("{saved:?} moves no input");
    };
    Ok(WhatABindingMoves::Input {
        node: *node,
        input: input.clone(),
        member: None,
        moves: Box::new(the_input(pin_type, value, component.as_deref(), saved)?),
    })
}

fn a_fader(device: &str) -> ExternalControl {
    ExternalControl::Midi {
        device: Some(device.to_owned()),
        channel: 1,
        message: MidiControlMessageKind::ControlChange,
        number: Some(7),
    }
}

fn moved_to(control: &ExternalControl, sent: u8) -> ExternalControlMove {
    ExternalControlMove {
        control: control.clone(),
        position: f64::from(sent) / 127.0,
        is_a_press_with_no_release: false,
        source: None,
    }
}

fn the_last_byte_shown(at_work: &mut BindingAtWork) -> Option<u8> {
    at_work
        .the_message_to_show()
        .map(|(_, [_, _, shown])| shown)
}

#[test]
fn a_motor_fader_goes_where_the_value_goes_and_never_back_to_a_value_it_sent() {
    let control = a_fader("a mixer");
    let moved = |sent| moved_to(&control, sent);
    let mut held = WhoHoldsEachTarget::default();
    let mut fader = a_binding_at_work(control.clone(), ExternalControlBehavior::Follow);
    assert_eq!(the_last_byte_shown(&mut fader), Some(0));
    assert_eq!(the_last_byte_shown(&mut fader), None);

    for sent in [60, 90] {
        assert_eq!(fader.take_a_move(&moved(sent), &mut held).len(), 1);
        fader.own_sets_unheard += 1;
    }
    fader.take_a_value_read(Some(json!(60.0 / 127.0)));
    assert_eq!(the_last_byte_shown(&mut fader), None);
    fader.take_a_value_read(Some(json!(90.0 / 127.0)));
    assert_eq!(the_last_byte_shown(&mut fader), None);

    fader.take_a_value_read(Some(json!(1.0)));
    assert_eq!(the_last_byte_shown(&mut fader), Some(127));
    assert!(fader.take_a_move(&moved(127), &mut held).is_empty());
}

#[test]
fn a_value_announced_while_a_later_one_waits_to_be_set_brings_nothing_back() {
    let control = a_fader("a mixer");
    let fader = a_binding_at_work(control.clone(), ExternalControlBehavior::Follow);
    let mut at_work = BindingsAtWork {
        bindings: vec![fader],
        ..BindingsAtWork::default()
    };
    let moves_to = |at_work: &mut BindingsAtWork, sent| {
        let sets = at_work.take_a_move(&moved_to(&control, sent)).pop();
        let set = sets.expect("the move sets a value").set;
        at_work.know_that_it_waits(&set);
        set
    };
    let earlier = moves_to(&mut at_work, 60);
    at_work.know_that_it_was_set(&earlier, false);

    moves_to(&mut at_work, 90);
    at_work.bindings[0].take_a_value_read(earlier.value.clone());
    assert_eq!(the_last_byte_shown(&mut at_work.bindings[0]), None);
    let back = moves_to(&mut at_work, 60);
    assert_eq!(back.value, earlier.value);

    at_work.know_that_it_was_set(&back, false);
    at_work.bindings[0].take_a_value_read(back.value);
    at_work.bindings[0].take_a_value_read(Some(json!(1.0)));
    assert_eq!(the_last_byte_shown(&mut at_work.bindings[0]), Some(127));
}

#[test]
fn a_motor_fader_answering_late_for_a_value_sent_before_moves_nothing() {
    let control = a_fader("a mixer");
    let mut held = WhoHoldsEachTarget::default();
    let mut fader = a_binding_at_work(control.clone(), ExternalControlBehavior::Follow);
    for (read, sent) in [(60.0, 60), (90.0, 90)] {
        fader.take_a_value_read(Some(json!(read / 127.0)));
        assert_eq!(the_last_byte_shown(&mut fader), Some(sent));
    }
    for answered in [60, 90] {
        assert!(
            fader
                .take_a_move(&moved_to(&control, answered), &mut held)
                .is_empty()
        );
    }
    assert_eq!(
        fader.take_a_move(&moved_to(&control, 60), &mut held).len(),
        1
    );
}

#[test]
fn a_motor_fader_bound_upside_down_is_shown_the_value_upside_down() {
    let mut fader = a_binding_at_work(a_fader("a mixer"), ExternalControlBehavior::Follow);
    fader.saved.control_low = Some(1.0);
    fader.saved.control_high = Some(0.0);
    assert_eq!(the_last_byte_shown(&mut fader), Some(127));
    fader.take_a_value_read(Some(json!(1.0)));
    assert_eq!(the_last_byte_shown(&mut fader), Some(0));
}

#[test]
fn two_controls_of_one_color_each_move_their_own_number_of_it() {
    let follow = |number, component: &str| {
        let saved = ExternalControlBinding {
            control: ExternalControl::Osc {
                address: "/xy".to_owned(),
                argument: number,
            },
            target: ExternalControlTarget::Input {
                node: Uuid::from_u128(1),
                input: "value".to_owned(),
                member: None,
                component: Some(component.to_owned()),
            },
            low: Some(json!(0.0)),
            high: Some(json!(1.0)),
            ..a_binding(ExternalControlBehavior::Follow)
        };
        let reads = json!({ "red": 0.0, "green": 0.0, "blue": 0.5, "alpha": 1.0 });
        BindingAtWork {
            moves: the_input_moved(json!({ "type": "color" }), reads, &saved),
            ..BindingAtWork::of(saved)
        }
    };
    let mut at_work = BindingsAtWork {
        bindings: vec![follow(0, "red"), follow(1, "green")],
        ..BindingsAtWork::default()
    };
    let mut last = None;
    for (argument, position) in [(0, 0.25), (1, 0.75)] {
        let moved = ExternalControlMove {
            control: ExternalControl::Osc {
                address: "/xy".to_owned(),
                argument,
            },
            position,
            is_a_press_with_no_release: false,
            source: None,
        };
        last = at_work
            .take_a_move(&moved)
            .pop()
            .and_then(|sets| sets.set.value);
    }
    assert_eq!(
        last,
        Some(json!({ "red": 0.25, "green": 0.75, "blue": 0.5, "alpha": 1.0 }))
    );
}

/// A binding of the event `name` at work on the action `jump` of one node, whose amount is fed by a
/// wire.
fn an_event_that_moves_jump(name: &str, behavior: ExternalControlBehavior) -> BindingAtWork {
    let nodes =
        [serde_json::from_value(a_node_of_the_action(1, "jump", true)).expect("the node reads")];
    let saved = ExternalControlBinding {
        control: ExternalControl::Event {
            name: name.to_owned(),
        },
        target: ExternalControlTarget::Action {
            action: "jump".to_owned(),
        },
        ..a_binding(behavior)
    };
    BindingAtWork {
        moves: WhatABindingMoves::find(&nodes, &saved),
        ..BindingAtWork::of(saved)
    }
}

/// The inputs set as the event `name` is at `position`, held until it is at 0.
fn set_by_the_event(at_work: &mut BindingsAtWork, name: &str, position: f64) -> Vec<String> {
    at_work
        .take_a_move(&ExternalControlMove {
            control: ExternalControl::Event {
                name: name.to_owned(),
            },
            position,
            is_a_press_with_no_release: false,
            source: None,
        })
        .into_iter()
        .map(|sets| sets.set.input)
        .collect()
}

#[test]
fn an_action_one_binding_toggles_on_is_toggled_off_by_another() {
    let toggle = ExternalControlBehavior::Toggle;
    let mut at_work = BindingsAtWork {
        bindings: vec![
            an_event_that_moves_jump("one", toggle),
            an_event_that_moves_jump("two", toggle),
        ],
        ..BindingsAtWork::default()
    };
    assert_eq!(set_by_the_event(&mut at_work, "one", 1.0), ["press"]);
    assert_eq!(set_by_the_event(&mut at_work, "two", 1.0), ["release"]);
    assert_eq!(set_by_the_event(&mut at_work, "two", 0.0), [""; 0]);
    assert_eq!(set_by_the_event(&mut at_work, "two", 1.0), ["press"]);
}

#[test]
fn an_action_held_is_let_go_by_no_other_control_and_by_its_binding_being_taken_away() {
    let mut at_work = BindingsAtWork {
        bindings: vec![
            an_event_that_moves_jump("held", ExternalControlBehavior::Hold),
            an_event_that_moves_jump("fired", ExternalControlBehavior::Fire),
        ],
        ..BindingsAtWork::default()
    };
    assert_eq!(
        set_by_the_event(&mut at_work, "fired", 1.0),
        ["press", "release"]
    );
    set_by_the_event(&mut at_work, "fired", 0.0);
    assert_eq!(set_by_the_event(&mut at_work, "held", 1.0), ["press"]);
    assert_eq!(set_by_the_event(&mut at_work, "fired", 1.0), [""; 0]);

    let fired = at_work.bindings[1].saved.clone();
    let sets = at_work.take_the_saved(vec![fired]);
    let inputs: Vec<_> = sets.into_iter().map(|sets| sets.set.input).collect();
    assert_eq!(inputs, ["release"]);
    assert!(at_work.take_the_saved(Vec::new()).is_empty());
}

/// A graph of the nodes 1 and 2, each carrying its action of `actions`.
fn a_graph_of_two(actions: [&str; 2]) -> Result<GraphOnTheWire, String> {
    let nodes = [(1, actions[0]), (2, actions[1])]
        .map(|(node, action)| a_node_of_the_action(node, action, true));
    Ok(
        serde_json::from_value(json!({ "nodes": nodes, "links": [], "machine": "here" }))
            .expect("the graph reads"),
    )
}

#[test]
fn a_node_that_carries_a_held_action_no_longer_is_let_go_alone() {
    let let_go = |sets: Vec<WhatABindingSets>| -> Vec<(u128, String)> {
        sets.into_iter()
            .map(|sets| (sets.set.node.as_u128(), sets.set.input))
            .collect()
    };
    let hold = ExternalControlBehavior::Hold;
    let mut at_work = BindingsAtWork {
        bindings: vec![
            an_event_that_moves_jump("one", hold),
            an_event_that_moves_jump("two", hold),
        ],
        ..BindingsAtWork::default()
    };
    at_work.find_what_each_moves(&a_graph_of_two(["jump", "jump"]));
    assert!(at_work.bindings.iter().all(|at_work| at_work.moves.is_ok()));
    set_by_the_event(&mut at_work, "one", 1.0);
    assert_eq!(
        let_go(at_work.find_what_each_moves(&a_graph_of_two(["jump", "jump"]))),
        []
    );
    assert_eq!(
        let_go(at_work.find_what_each_moves(&a_graph_of_two(["jump", "walk"]))),
        [(2, "release".to_owned())]
    );
    assert_eq!(
        let_go(at_work.find_what_each_moves(&a_graph_of_two(["walk", "walk"]))),
        [(1, "release".to_owned())]
    );
}

#[test]
fn an_action_toggled_while_no_node_carries_it_is_toggled_on_once_one_does() {
    let mut at_work = BindingsAtWork {
        bindings: vec![an_event_that_moves_jump(
            "one",
            ExternalControlBehavior::Toggle,
        )],
        ..BindingsAtWork::default()
    };
    let press = |at_work: &mut BindingsAtWork| {
        let sets = set_by_the_event(at_work, "one", 1.0);
        set_by_the_event(at_work, "one", 0.0);
        sets
    };
    assert_eq!(press(&mut at_work), ["press"]);
    at_work.find_what_each_moves(&a_graph_of_two(["walk", "walk"]));
    at_work.find_what_each_moves(&a_graph_of_two(["jump", "walk"]));
    assert_eq!(press(&mut at_work), ["press"], "it left as it was on");
    assert_eq!(press(&mut at_work), ["release"]);

    at_work.find_what_each_moves(&a_graph_of_two(["walk", "walk"]));
    assert_eq!(press(&mut at_work), [""; 0]);
    at_work.find_what_each_moves(&a_graph_of_two(["jump", "walk"]));
    assert_eq!(press(&mut at_work), ["press"]);
}

#[test]
fn a_key_let_go_puts_a_followed_input_back_whatever_ends_its_binding_gives_it() {
    let key = ExternalControl::Key {
        code: "KeyW".to_owned(),
        ctrl: false,
        shift: false,
        alt: false,
        meta: false,
    };
    let mut held = WhoHoldsEachTarget::default();
    let mut at_work = a_binding_at_work(key.clone(), ExternalControlBehavior::Follow);
    at_work.saved.control_high = Some(4.0);
    for (sent, value) in [(127, 0.25), (0, 0.0)] {
        let sets = at_work.take_a_move(&moved_to(&key, sent), &mut held);
        let values: Vec<_> = sets.into_iter().map(|set| set.value).collect();
        assert_eq!(values, [Some(json!(value))]);
    }
}

#[test]
fn a_key_let_go_moves_no_binding_it_was_not_pressed_for() {
    let key = |shift| ExternalControl::Key {
        code: "KeyW".to_owned(),
        ctrl: false,
        shift,
        alt: false,
        meta: false,
    };
    let at = |shift, position| ExternalControlMove {
        control: key(shift),
        position,
        is_a_press_with_no_release: false,
        source: None,
    };
    let with_shift = a_binding_at_work(key(true), ExternalControlBehavior::Follow);
    let mut at_work = BindingsAtWork {
        bindings: vec![with_shift],
        ..BindingsAtWork::default()
    };
    for (shift, position, sets) in [
        (false, 1.0, 0),
        (false, 0.0, 0),
        (true, 1.0, 1),
        (false, 0.0, 1),
    ] {
        assert_eq!(at_work.take_a_move(&at(shift, position)).len(), sets);
    }
}

#[test]
fn a_pad_unplugged_while_held_lets_go_of_its_own_hold_alone() {
    let held_by = |device: &str, how_hard| {
        let mut moved = a_press_of_the_pad(how_hard, None);
        if let ExternalControl::Midi { device: named, .. } = &mut moved.control {
            *named = Some(device.to_owned());
        }
        moved
    };
    let mut any_pad = a_press_of_the_pad(1.0, None).control;
    if let ExternalControl::Midi { device, .. } = &mut any_pad {
        *device = None;
    }
    let mut at_work = BindingsAtWork {
        bindings: vec![a_binding_at_work(any_pad, ExternalControlBehavior::Hold)],
        ..BindingsAtWork::default()
    };
    let values = |sets: Vec<WhatABindingSets>| -> Vec<Option<Value>> {
        sets.into_iter().map(|sets| sets.set.value).collect()
    };
    assert_eq!(
        values(at_work.take_a_move(&held_by("one", 1.0))),
        [Some(json!(1.0))]
    );
    assert_eq!(values(at_work.take_a_move(&held_by("two", 1.0))), []);
    assert_eq!(values(at_work.take_the_unplugged(&["one".to_owned()])), []);
    assert_eq!(
        values(at_work.take_the_unplugged(&["two".to_owned()])),
        [Some(json!(0.0))]
    );
    assert_eq!(
        values(at_work.take_a_move(&held_by("one", 1.0))),
        [Some(json!(1.0))]
    );
}

#[test]
fn a_toggled_pad_stays_lit_after_it_is_let_go() {
    let mut held = WhoHoldsEachTarget::default();
    let mut pad = a_binding_at_work(
        a_press_of_the_pad(1.0, None).control,
        ExternalControlBehavior::Toggle,
    );
    assert_eq!(the_last_byte_shown(&mut pad), Some(0));
    for (how_hard, sets, lit) in [(1.0, 1, 127), (0.0, 0, 127), (1.0, 1, 0), (0.0, 0, 0)] {
        let moved = a_press_of_the_pad(how_hard, None);
        assert_eq!(pad.take_a_move(&moved, &mut held).len(), sets);
        assert_eq!(the_last_byte_shown(&mut pad), Some(lit));
    }
}
