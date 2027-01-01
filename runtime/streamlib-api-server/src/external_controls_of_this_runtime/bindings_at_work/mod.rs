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

use super::action_a_control_moves::ActionAControlMoves;
use super::what_a_binding_moves::WhatABindingMoves;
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
    pub(super) moves: Result<WhatABindingMoves, String>,
    pub(super) pressed_by: WhoPressesAControl,
    /// What the device was last told to show, or last said itself.
    pub(super) shown: Option<MidiMessageBytes>,
    /// The last messages that told the device what to show, each with when.
    pub(super) sent_lately: VecDeque<(MidiMessageBytes, Instant)>,
    /// How many of its own sets the project has not announced back yet, whose values are older than
    /// the one it holds.
    pub(super) own_sets_unheard: usize,
    /// Whether the value it holds still waits to be set, so whatever the project announces is older.
    its_value_waits_to_be_set: bool,
    /// Why the input did not take the last value.
    pub(super) refused_because: Option<String>,
}

impl BindingAtWork {
    pub(super) fn of(saved: ExternalControlBinding) -> Self {
        Self {
            saved,
            moves: Err("the project's graph is not read yet".to_owned()),
            pressed_by: WhoPressesAControl::default(),
            shown: None,
            sent_lately: VecDeque::new(),
            own_sets_unheard: 0,
            its_value_waits_to_be_set: false,
            refused_because: None,
        }
    }

    /// Find what it moves in `graph`, answering what it moved before.
    fn find_what_it_moves(
        &mut self,
        graph: &Result<GraphOnTheWire, String>,
    ) -> Result<WhatABindingMoves, String> {
        self.refused_because = None;
        let moves = match graph {
            Ok(graph) => WhatABindingMoves::find(&graph.nodes, &self.saved),
            Err(why) => Err(why.clone()),
        };
        std::mem::replace(&mut self.moves, moves)
    }

    /// Each value to set live, in order, now that its control `moved`, `held` holding who
    /// holds each target of its project.
    pub(super) fn take_a_move(
        &mut self,
        moved: &ExternalControlMove,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<InputValueToSetLive> {
        let behavior = self.saved.behavior;
        let said = the_midi_message_showing(&moved.control, moved.position);
        if behavior == ExternalControlBehavior::Follow
            && let Some(said) = said
            && self.is_the_answer_of_its_motor(said)
        {
            return Vec::new();
        }
        let did = self.pressed_by.what_it_did(&self.saved, moved, held);
        let is_a_key_let_go =
            matches!(moved.control, ExternalControl::Key { .. }) && moved.position == 0.0;
        if is_a_key_let_go && did.press.is_none() {
            // A key is let go whichever modifiers are held, pressed with these or not.
            return Vec::new();
        }
        let Ok(moves) = &mut self.moves else {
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

    /// Each value to set live now that the MIDI device `unplugged` let go of it.
    pub(super) fn take_an_unplugged_device(
        &mut self,
        unplugged: &str,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<InputValueToSetLive> {
        let hold = self.pressed_by.let_go_of(&self.saved, unplugged, held);
        let Ok(moves) = &mut self.moves else {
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
        if let Ok(moves) = &mut self.moves
            && let Some(value) = value
        {
            let is_the_latest = self.own_sets_unheard == 0 && !self.its_value_waits_to_be_set;
            moves.take_a_value_announced(&value, is_the_latest);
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
        let position = what_it_sends_at(&self.saved, self.moves.as_ref().ok()?.position_shown());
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

/// The bindings of one project, and who holds what they move.
#[derive(Default)]
pub(super) struct BindingsAtWork {
    pub(super) bindings: Vec<BindingAtWork>,
    pub(super) held: WhoHoldsEachTarget,
}

impl BindingsAtWork {
    /// Have `saved` for its bindings, each that is unchanged as it was. Each action that only a
    /// binding no longer there pressed is let go, by the sets answered.
    pub(super) fn take_the_saved(
        &mut self,
        saved: Vec<ExternalControlBinding>,
    ) -> Vec<WhatABindingSets> {
        let unchanged: Vec<&ExternalControlBinding> = self
            .bindings
            .iter()
            .map(|at_work| &at_work.saved)
            .filter(|before| saved.contains(before))
            .collect();
        let ended = self.held.keep_the_holds_of(&unchanged);
        let sets_that_let_go = ended
            .iter()
            .filter_map(|target| {
                self.bindings
                    .iter_mut()
                    .filter(|at_work| at_work.saved.target == *target)
                    .find_map(|at_work| at_work.moves.as_mut().ok()?.the_sets_that_let_go())
            })
            .flatten()
            .map(WhatABindingSets::by_no_binding)
            .collect();
        let mut before = std::mem::take(&mut self.bindings);
        self.bindings = saved
            .into_iter()
            .map(
                |saved| match before.iter().position(|at_work| at_work.saved == saved) {
                    Some(place) => before.swap_remove(place),
                    None => BindingAtWork::of(saved),
                },
            )
            .collect();
        sets_that_let_go
    }

    /// Find what each binding moves in `graph`. Each node that carries a held action no longer is
    /// let go, by the sets answered.
    pub(super) fn find_what_each_moves(
        &mut self,
        graph: &Result<GraphOnTheWire, String>,
    ) -> Vec<WhatABindingSets> {
        let mut let_go: Vec<ExternalControlTarget> = Vec::new();
        let mut to_set = Vec::new();
        for at_work in &mut self.bindings {
            let before = at_work.find_what_it_moves(graph);
            let target = &at_work.saved.target;
            let Ok(WhatABindingMoves::Action(before)) = before else {
                continue;
            };
            // A graph that does not read says nothing of what left it.
            if graph.is_err() || !self.held.is_held(target) || let_go.contains(target) {
                continue;
            }
            let_go.push(target.clone());
            let now = match &at_work.moves {
                Ok(WhatABindingMoves::Action(now)) => Some(now),
                Ok(WhatABindingMoves::Input { .. }) | Err(_) => None,
            };
            to_set.extend(ActionAControlMoves::let_go_of_those_it_left(before, now));
        }
        to_set
            .into_iter()
            .map(WhatABindingSets::by_no_binding)
            .collect()
    }

    /// Have the action the binding at `place` toggles stay off, as no node took its press.
    pub(super) fn take_back_the_toggle_of(&mut self, place: usize) {
        if let Some(at_work) = self.bindings.get(place)
            && at_work.saved.behavior == ExternalControlBehavior::Toggle
        {
            self.held.forget_the_toggle_of(&at_work.saved.target);
        }
    }

    /// Each value to set, in order, now that a control `moved`.
    pub(super) fn take_a_move(&mut self, moved: &ExternalControlMove) -> Vec<WhatABindingSets> {
        let mut to_set = Vec::new();
        for place in 0..self.bindings.len() {
            let binding = &mut self.bindings[place];
            if is_the_control_moved(&binding.saved.control, moved) {
                let sets = binding.take_a_move(moved, &mut self.held);
                to_set.extend(self.what_it_sets(place, sets));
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
            let sets = unplugged
                .iter()
                .flat_map(|device| binding.take_an_unplugged_device(device, &mut self.held))
                .collect();
            to_set.extend(self.what_it_sets(place, sets));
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
            } else if let Ok(moves) = &mut at_work.moves {
                moves.go_back_to_the_value_announced();
            }
        }
    }

    /// Each of its bindings that holds the value of `input` of `node`, or of its member `member`,
    /// whichever number of it it moves.
    pub(super) fn those_that_move(
        &mut self,
        node: Uuid,
        input: &str,
        member: Option<&str>,
    ) -> impl Iterator<Item = &mut BindingAtWork> {
        self.bindings.iter_mut().filter(move |at_work| {
            at_work
                .moves
                .as_ref()
                .is_ok_and(|moves| moves.holds_its_value_in(node, input, member))
        })
    }

    /// The `sets` that the binding at `place` leads to, each value known from now on to every
    /// binding of the same input.
    pub(super) fn what_it_sets(
        &mut self,
        place: usize,
        sets: Vec<InputValueToSetLive>,
    ) -> Vec<WhatABindingSets> {
        let Some(at_work) = self.bindings.get(place) else {
            return Vec::new();
        };
        let replaced = match at_work.saved.behavior {
            ExternalControlBehavior::Follow => WhetherALaterValueReplacesIt::Yes,
            _ => WhetherALaterValueReplacesIt::No,
        };
        for set in &sets {
            let Some(value) = &set.value else {
                continue;
            };
            for other in self.those_that_move(set.node, &set.input, set.member.as_deref()) {
                if let Ok(moves) = &mut other.moves {
                    moves.take_the_value(value);
                }
            }
        }
        sets.into_iter()
            .map(|set| WhatABindingSets {
                set,
                place: Some(place),
                replaced,
            })
            .collect()
    }
}

/// A value to set live, and the place among the project's of the binding that sets it.
pub(super) struct WhatABindingSets {
    pub(super) set: InputValueToSetLive,
    /// Absent once the binding is gone.
    pub(super) place: Option<usize>,
    pub(super) replaced: WhetherALaterValueReplacesIt,
}

impl WhatABindingSets {
    /// `set`, which lets go of an action its binding presses no more.
    fn by_no_binding(set: InputValueToSetLive) -> Self {
        Self {
            set,
            place: None,
            replaced: WhetherALaterValueReplacesIt::No,
        }
    }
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
