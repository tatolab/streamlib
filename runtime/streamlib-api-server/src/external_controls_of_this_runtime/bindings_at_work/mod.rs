// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bindings of one project as its controls move them: what each was last handed, showed and set,
//! and who holds what.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde_json::Value;
use streamlib::sdk::graph::input_values::InputValueToSetLive;
use streamlib_external_control_devices::{
    ExternalControlMove, MidiMessageBytes, the_midi_message_showing,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget,
    GraphOnTheWire,
};
use uuid::Uuid;

use super::input_a_control_moves::{InputAControlMoves, InputNamed};
use super::what_a_control_did::{
    WhatAControlDid, WhoHoldsEachTarget, WhoPressesAControl, is_the_control_moved, what_it_sends_at,
};
/// How long a motor fader may take to say it reached where it was sent, after it was sent on.
const A_MOTOR_ANSWERS_WITHIN: Duration = Duration::from_millis(250);
/// How many messages sent to one control are remembered to tell its answers from a hand.
const MOST_MESSAGES_SENT_REMEMBERED: usize = 32;

/// One binding of an open project.
pub(super) struct BindingAtWork {
    pub(super) saved: ExternalControlBinding,
    pub(super) input: Result<InputAControlMoves, String>,
    pub(super) pressed_by: WhoPressesAControl,
    /// What the device was last told to show, or last said itself.
    pub(super) shown: Option<MidiMessageBytes>,
    /// The last messages that told the device what to show, each with when.
    pub(super) sent_lately: VecDeque<(MidiMessageBytes, Instant)>,
    /// How many of its own sets the project has not announced back yet, whose values are older than
    /// the one it holds.
    pub(super) own_sets_unheard: usize,
    /// Whether the value it holds still waits to be set, so whatever the project announces is older.
    pub(super) its_value_waits_to_be_set: bool,
    /// Why the input did not take the last value.
    pub(super) refused_because: Option<String>,
}

impl BindingAtWork {
    pub(super) fn of(saved: ExternalControlBinding) -> Self {
        Self {
            saved,
            input: Err("the project's graph is not read yet".to_owned()),
            pressed_by: WhoPressesAControl::default(),
            shown: None,
            sent_lately: VecDeque::new(),
            own_sets_unheard: 0,
            its_value_waits_to_be_set: false,
            refused_because: None,
        }
    }

    pub(super) fn find_what_it_moves(&mut self, graph: &Result<GraphOnTheWire, String>) {
        self.refused_because = None;
        let graph = match graph {
            Ok(graph) => graph,
            Err(why) => {
                self.input = Err(why.clone());
                return;
            }
        };
        self.input = InputAControlMoves::find(
            &graph.nodes,
            &self.saved,
            the_input_named_by(&self.saved.target),
        );
    }

    /// Each value to set on the input, in order, now that its control `moved`, `held` holding who
    /// holds each target of its project.
    pub(super) fn take_a_move(
        &mut self,
        moved: &ExternalControlMove,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<Option<Value>> {
        let behavior = self.saved.behavior;
        let said = the_midi_message_showing(&moved.control, moved.position);
        if behavior == ExternalControlBehavior::Follow
            && let Some(said) = said
            && self.is_the_answer_of_its_motor(said)
        {
            return Vec::new();
        }
        let did = self.pressed_by.what_it_did(&self.saved, moved, held);
        let Ok(moves) = &mut self.input else {
            return Vec::new();
        };
        let sets = moves.the_sets_after(behavior, did);
        if behavior == ExternalControlBehavior::Follow {
            // Its motor stays where the hand put it, whatever step the value took.
            self.shown = the_midi_message_showing(
                &moved.control,
                what_it_sends_at(&self.saved, moves.position_shown()),
            );
        } else if did.press.is_some() {
            // A pad lights and darkens by itself as it is pressed and let go.
            self.shown = None;
        }
        sets
    }

    /// Whether `said` is a motor fader saying it reached where it was sent, last or lately.
    pub(super) fn is_the_answer_of_its_motor(&mut self, said: MidiMessageBytes) -> bool {
        self.sent_lately
            .retain(|(_, sent_at)| sent_at.elapsed() < A_MOTOR_ANSWERS_WITHIN);
        if let Some(place) = self.sent_lately.iter().position(|(sent, _)| *sent == said) {
            self.sent_lately.drain(..=place);
            return true;
        }
        self.shown == Some(said)
    }

    /// Each value to set on the input now that the MIDI device `unplugged` let go of it.
    pub(super) fn take_an_unplugged_device(
        &mut self,
        unplugged: &str,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<Option<Value>> {
        let hold = self.pressed_by.let_go_of(&self.saved, unplugged, held);
        let Ok(moves) = &mut self.input else {
            return Vec::new();
        };
        let did = WhatAControlDid {
            position: 0.0,
            press: None,
            hold,
        };
        match self.saved.behavior {
            ExternalControlBehavior::Hold => moves.the_sets_after(self.saved.behavior, did),
            _ => Vec::new(),
        }
    }

    /// Take in `value`, which the project announced the input reads.
    pub(super) fn take_a_value_read(&mut self, value: Option<Value>) {
        self.own_sets_unheard = self.own_sets_unheard.saturating_sub(1);
        if let Ok(moves) = &mut self.input
            && value.is_some()
        {
            moves.value_announced.clone_from(&value);
            if self.own_sets_unheard == 0 && !self.its_value_waits_to_be_set {
                moves.value = value;
            }
        }
    }

    /// The message that shows the input's value on its control, when it shows another now.
    pub(super) fn the_message_to_show(&mut self) -> Option<(String, MidiMessageBytes)> {
        let ExternalControl::Midi {
            device: Some(device),
            ..
        } = &self.saved.control
        else {
            return None;
        };
        if self.saved.behavior == ExternalControlBehavior::Fire {
            return None;
        }
        let position = what_it_sends_at(&self.saved, self.input.as_ref().ok()?.position_shown());
        let message = the_midi_message_showing(&self.saved.control, position)?;
        if self.shown.replace(message) == Some(message) {
            return None;
        }
        if self.sent_lately.len() == MOST_MESSAGES_SENT_REMEMBERED {
            self.sent_lately.pop_front();
        }
        self.sent_lately.push_back((message, Instant::now()));
        Some((device.clone(), message))
    }
}

pub(super) fn the_input_named_by(target: &ExternalControlTarget) -> InputNamed<'_> {
    match target {
        ExternalControlTarget::Input {
            node,
            input,
            member,
            component,
        } => InputNamed {
            node: *node,
            input,
            member: member.as_deref(),
            component: component.as_deref(),
        },
    }
}

/// The bindings of one project, and who holds what they move.
#[derive(Default)]
pub(super) struct BindingsAtWork {
    pub(super) bindings: Vec<BindingAtWork>,
    pub(super) held: WhoHoldsEachTarget,
}

impl BindingsAtWork {
    /// Each value to set, in order, now that a control `moved`.
    pub(super) fn take_a_move(&mut self, moved: &ExternalControlMove) -> Vec<WhatABindingSets> {
        let mut to_set = Vec::new();
        for place in 0..self.bindings.len() {
            let binding = &mut self.bindings[place];
            if is_the_control_moved(&binding.saved.control, &moved.control) {
                let values = binding.take_a_move(moved, &mut self.held);
                to_set.extend(self.what_it_sets(place, values));
            }
        }
        to_set
    }

    /// Each value to set, in order, now that the MIDI devices `unplugged` let go of all they held.
    /// Those there are now are shown every value anew.
    pub(super) fn take_the_unplugged(&mut self, unplugged: &[String]) -> Vec<WhatABindingSets> {
        let mut to_set = Vec::new();
        for place in 0..self.bindings.len() {
            let binding = &mut self.bindings[place];
            binding.shown = None;
            binding.sent_lately.clear();
            let values = unplugged
                .iter()
                .flat_map(|device| binding.take_an_unplugged_device(device, &mut self.held))
                .collect();
            to_set.extend(self.what_it_sets(place, values));
        }
        to_set
    }

    /// Have each binding of the input `set` is for know that it waits to be set.
    pub(super) fn know_that_it_waits(&mut self, set: &InputValueToSetLive) {
        for at_work in self.those_that_move(set.node, &set.input, set.member.as_deref()) {
            at_work.its_value_waits_to_be_set = true;
        }
    }

    /// Have each binding of the input `set` is for know that it was set, or `refused`.
    pub(super) fn know_that_it_was_set(&mut self, set: &InputValueToSetLive, refused: bool) {
        for at_work in self.those_that_move(set.node, &set.input, set.member.as_deref()) {
            at_work.its_value_waits_to_be_set = false;
            if !refused {
                at_work.own_sets_unheard += 1;
            } else if let Ok(moves) = &mut at_work.input {
                moves.value.clone_from(&moves.value_announced);
            }
        }
    }

    /// Each of its bindings that moves the input `named`, or another number of its value.
    pub(super) fn those_that_move(
        &mut self,
        node: Uuid,
        input: &str,
        member: Option<&str>,
    ) -> impl Iterator<Item = &mut BindingAtWork> {
        self.bindings.iter_mut().filter(move |at_work| {
            let named = the_input_named_by(&at_work.saved.target);
            (named.node, named.input, named.member) == (node, input, member)
        })
    }

    /// The `values` to set that the binding at `place` leads to, each known from now on to every
    /// binding of the same input.
    pub(super) fn what_it_sets(
        &mut self,
        place: usize,
        values: Vec<Option<Value>>,
    ) -> Vec<WhatABindingSets> {
        let Some(at_work) = self.bindings.get(place) else {
            return Vec::new();
        };
        let replaced = match at_work.saved.behavior {
            ExternalControlBehavior::Follow => WhetherALaterValueReplacesIt::Yes,
            _ => WhetherALaterValueReplacesIt::No,
        };
        let named = the_input_named_by(&at_work.saved.target);
        let (node, input, member) = (
            named.node,
            named.input.to_owned(),
            named.member.map(str::to_owned),
        );
        if let Some(last @ Some(_)) = values.last() {
            for other in self.those_that_move(node, &input, member.as_deref()) {
                if let Ok(moves) = &mut other.input {
                    moves.value.clone_from(last);
                }
            }
        }
        values
            .into_iter()
            .map(|value| WhatABindingSets {
                set: InputValueToSetLive {
                    node,
                    input: input.clone(),
                    member: member.clone(),
                    value,
                },
                place,
                replaced,
            })
            .collect()
    }
}

/// A value to set live, and the place among the project's of the binding that sets it.
pub(super) struct WhatABindingSets {
    pub(super) set: InputValueToSetLive,
    pub(super) place: usize,
    pub(super) replaced: WhetherALaterValueReplacesIt,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WhetherALaterValueReplacesIt {
    /// A knob's, of which only the last matters.
    Yes,
    /// A press's, which the node is handed whatever follows.
    No,
}

#[cfg(test)]
mod tests;
