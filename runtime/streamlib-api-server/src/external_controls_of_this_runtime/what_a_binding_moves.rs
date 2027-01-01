// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What one binding moves in an open project: an input, or every node that carries an action.

use serde_json::Value;
use streamlib::sdk::graph::input_values::InputValueToSetLive;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget, GraphNodeOnTheWire,
};
use uuid::Uuid;

use super::action_a_control_moves::ActionAControlMoves;
use super::input_a_control_moves::{InputAControlMoves, InputNamed};
use super::what_a_control_did::WhatAControlDid;

#[derive(Debug)]
pub(super) enum WhatABindingMoves {
    Input {
        node: Uuid,
        input: String,
        member: Option<String>,
        moves: Box<InputAControlMoves>,
    },
    Action(ActionAControlMoves),
}

impl WhatABindingMoves {
    /// What `binding` moves among `nodes`, or why it moves nothing.
    pub(super) fn find(
        nodes: &[GraphNodeOnTheWire],
        binding: &ExternalControlBinding,
    ) -> Result<Self, String> {
        match &binding.target {
            ExternalControlTarget::Input {
                node,
                input,
                member,
                component,
            } => {
                let named = InputNamed {
                    node: *node,
                    input,
                    member: member.as_deref(),
                    component: component.as_deref(),
                };
                Ok(Self::Input {
                    node: *node,
                    input: input.clone(),
                    member: member.clone(),
                    moves: Box::new(InputAControlMoves::find(nodes, binding, named)?),
                })
            }
            ExternalControlTarget::Action { action } => {
                ActionAControlMoves::find(nodes, binding, action).map(Self::Action)
            }
        }
    }

    /// Each value to set live, in order, after `did`.
    pub(super) fn the_sets_after(
        &mut self,
        behavior: ExternalControlBehavior,
        did: WhatAControlDid,
    ) -> Vec<InputValueToSetLive> {
        match self {
            Self::Input {
                node,
                input,
                member,
                moves,
            } => moves
                .the_sets_after(behavior, did)
                .into_iter()
                .map(|value| InputValueToSetLive {
                    node: *node,
                    input: input.clone(),
                    member: member.clone(),
                    value,
                })
                .collect(),
            Self::Action(moves) => moves.the_sets_after(behavior, did),
        }
    }

    /// Each set that lets go of the action it presses; `None` for an input, which keeps its value.
    pub(super) fn the_sets_that_let_go(&mut self) -> Option<Vec<InputValueToSetLive>> {
        match self {
            Self::Input { .. } => None,
            Self::Action(moves) => Some(moves.let_go()),
        }
    }

    /// Whether `input` of `node`, or its member `member`, holds the value a control shows.
    pub(super) fn holds_its_value_in(&self, node: Uuid, input: &str, member: Option<&str>) -> bool {
        match self {
            Self::Input {
                node: held_node,
                input: held_input,
                member: held_member,
                ..
            } => (*held_node, held_input.as_str(), held_member.as_deref()) == (node, input, member),
            Self::Action(moves) => member.is_none() && moves.is_pushed_by(node, input),
        }
    }

    /// Hold `value`, which the input is set to or reads.
    pub(super) fn take_the_value(&mut self, value: &Value) {
        match self {
            Self::Input { moves, .. } => moves.value = Some(value.clone()),
            Self::Action(moves) => moves.take_the_amount(value),
        }
    }

    /// Take in `value`, which the project announced the input reads, and hold it when it
    /// `is_the_latest`.
    pub(super) fn take_a_value_announced(&mut self, value: &Value, is_the_latest: bool) {
        match self {
            Self::Input { moves, .. } => moves.value_announced = Some(value.clone()),
            Self::Action(moves) => moves.take_the_amount_announced(value),
        }
        if is_the_latest {
            self.take_the_value(value);
        }
    }

    /// Hold the value the project last announced, as the last set was refused.
    pub(super) fn go_back_to_the_value_announced(&mut self) {
        match self {
            Self::Input { moves, .. } => moves.value.clone_from(&moves.value_announced),
            Self::Action(moves) => moves.go_back_to_the_amount_announced(),
        }
    }

    /// How far from its low end, 0, to its high end, 1, the value read now puts a control.
    pub(super) fn position_shown(&self) -> f64 {
        match self {
            Self::Input { moves, .. } => moves.position_shown(),
            Self::Action(moves) => moves.position_shown(),
        }
    }
}
