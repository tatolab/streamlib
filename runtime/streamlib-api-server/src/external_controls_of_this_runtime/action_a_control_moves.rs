// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A named action a control presses and pushes: each node of an open project that carries its
//! name, whatever its type.

use serde_json::{Value, json};
use streamlib::sdk::descriptors::PinType;
use streamlib::sdk::graph::input_values::InputValueToSetLive;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlBehavior, ExternalControlBinding, GraphNodeOnTheWire, GraphNodePortOnTheWire,
};
use uuid::Uuid;

use super::input_a_control_moves::{HALFWAY, is_fed_by_a_wire, the_value_in};
use super::what_a_control_did::{HoldOfATarget, PressOrRelease, WhatAControlDid};

/// The input that holds the action's name.
pub(super) const ACTION_INPUT: &str = "action";
const PRESS_INPUT: &str = "press";
const RELEASE_INPUT: &str = "release";
const MOVE_TO_INPUT: &str = "move_to";

/// One node that carries the action's name.
#[derive(Debug)]
struct NodeOfTheAction {
    node: Uuid,
    /// Whether it has a `move_to` no wire feeds.
    is_pushed: bool,
}

/// An action as one binding moves it.
#[derive(Debug)]
pub(super) struct ActionAControlMoves {
    nodes: Vec<NodeOfTheAction>,
    low: f64,
    high: f64,
    /// How far it is pushed now.
    amount: f64,
    /// How far the project last said it is pushed.
    amount_announced: f64,
}

impl ActionAControlMoves {
    /// The action `action` of `nodes` as `binding` moves it, or why nothing carries its name.
    pub(super) fn find(
        nodes: &[GraphNodeOnTheWire],
        binding: &ExternalControlBinding,
        action: &str,
    ) -> Result<Self, String> {
        let end = |end: &Option<Value>, otherwise| {
            end.as_ref().and_then(Value::as_f64).unwrap_or(otherwise)
        };
        let mut found = Self {
            nodes: Vec::new(),
            low: end(&binding.low, 0.0),
            high: end(&binding.high, 1.0),
            amount: 0.0,
            amount_announced: 0.0,
        };
        found.take_each_node_carrying(action, nodes);
        if found.nodes.is_empty() {
            return Err(format!(
                "no node of the project carries the action `{action}`"
            ));
        }
        Ok(found)
    }

    fn take_each_node_carrying(&mut self, action: &str, nodes: &[GraphNodeOnTheWire]) {
        for held in nodes {
            if let Some(fragment) = &held.fragment {
                self.take_each_node_carrying(action, &fragment.nodes);
            }
            let Ok(node) = held.id.parse() else {
                continue;
            };
            let reads =
                |port: &GraphNodePortOnTheWire| port.value_read.as_ref().and_then(the_value_in);
            let input = |name| held.ports.inputs.iter().find(|port| port.name == name);
            let is_a_trigger = |name| {
                input(name)
                    .and_then(|port| port.pin.as_ref())
                    .is_some_and(|pin| matches!(pin.pin_type, PinType::Trigger {}))
            };
            let carries_the_name = input(ACTION_INPUT)
                .and_then(reads)
                .is_some_and(|name| name == action);
            if !carries_the_name || !is_a_trigger(PRESS_INPUT) || !is_a_trigger(RELEASE_INPUT) {
                continue;
            }
            let move_to = input(MOVE_TO_INPUT).filter(|port| !is_fed_by_a_wire(port, None));
            if let Some(amount) = move_to.and_then(reads).and_then(|amount| amount.as_f64()) {
                self.amount = amount;
                self.amount_announced = amount;
            }
            self.nodes.push(NodeOfTheAction {
                node,
                is_pushed: move_to.is_some(),
            });
        }
    }

    /// Each set that presses, lets go or pushes the action, in order, after `did`.
    pub(super) fn the_sets_after(
        &mut self,
        behavior: ExternalControlBehavior,
        did: WhatAControlDid,
    ) -> Vec<InputValueToSetLive> {
        let pressed = matches!(
            did.press,
            Some(PressOrRelease::Pressed | PressOrRelease::PressedWithNoRelease)
        );
        match behavior {
            ExternalControlBehavior::Follow => {
                self.pushed_to(self.low + (self.high - self.low) * did.position)
            }
            ExternalControlBehavior::Fire if pressed => {
                let mut sets = self.fires_of(PRESS_INPUT);
                sets.extend(self.fires_of(RELEASE_INPUT));
                sets
            }
            ExternalControlBehavior::Toggle if pressed => {
                if self.position_shown() >= HALFWAY {
                    self.let_go()
                } else {
                    self.pressed()
                }
            }
            ExternalControlBehavior::Hold => match did.hold {
                Some(HoldOfATarget::Begins) => self.pressed(),
                Some(HoldOfATarget::Ends) => self.let_go(),
                Some(HoldOfATarget::BeginsAndEnds) => {
                    let mut sets = self.pressed();
                    sets.extend(self.let_go());
                    sets
                }
                None => Vec::new(),
            },
            ExternalControlBehavior::Fire | ExternalControlBehavior::Toggle => Vec::new(),
        }
    }

    fn pressed(&mut self) -> Vec<InputValueToSetLive> {
        let mut sets = self.fires_of(PRESS_INPUT);
        sets.extend(self.pushed_to(self.high));
        sets
    }

    fn let_go(&mut self) -> Vec<InputValueToSetLive> {
        let mut sets = self.fires_of(RELEASE_INPUT);
        sets.extend(self.pushed_to(self.low));
        sets
    }

    fn fires_of(&self, trigger: &str) -> Vec<InputValueToSetLive> {
        self.nodes
            .iter()
            .map(|held| a_set(held.node, trigger, None))
            .collect()
    }

    fn pushed_to(&mut self, amount: f64) -> Vec<InputValueToSetLive> {
        self.amount = amount;
        self.nodes
            .iter()
            .filter(|held| held.is_pushed)
            .map(|held| a_set(held.node, MOVE_TO_INPUT, Some(json!(amount))))
            .collect()
    }

    /// Whether `input` of `node` holds how far the action is pushed.
    pub(super) fn is_pushed_by(&self, node: Uuid, input: &str) -> bool {
        input == MOVE_TO_INPUT
            && self
                .nodes
                .iter()
                .any(|held| held.is_pushed && held.node == node)
    }

    pub(super) fn take_the_amount(&mut self, amount: &Value) {
        if let Some(amount) = amount.as_f64() {
            self.amount = amount;
        }
    }

    pub(super) fn take_the_amount_announced(&mut self, amount: &Value) {
        if let Some(amount) = amount.as_f64() {
            self.amount_announced = amount;
        }
    }

    pub(super) fn go_back_to_the_amount_announced(&mut self) {
        self.amount = self.amount_announced;
    }

    /// How far from its low end, 0, to its high end, 1, the amount puts a control.
    pub(super) fn position_shown(&self) -> f64 {
        if self.low == self.high {
            return 0.0;
        }
        ((self.amount - self.low) / (self.high - self.low)).clamp(0.0, 1.0)
    }
}

fn a_set(node: Uuid, input: &str, value: Option<Value>) -> InputValueToSetLive {
    InputValueToSetLive {
        node,
        input: input.to_owned(),
        member: None,
        value,
    }
}
