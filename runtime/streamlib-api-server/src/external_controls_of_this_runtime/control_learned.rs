// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which control a person moved on purpose, among everything heard while they were asked to.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use streamlib_external_control_devices::ExternalControlMove;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, LearnExternalControlToolResult, MidiControlMessageKind,
};
use tokio::sync::mpsc;
use uuid::Uuid;

/// How far a control moves from where it was first heard before it counts as moved on purpose:
/// three steps of the 127 a MIDI knob has.
const FURTHEST_A_CONTROL_TREMBLES: f64 = 2.5 / 127.0;

/// The most controls one learn follows, so a flood of OSC addresses takes no more than this.
const MOST_CONTROLS_FOLLOWED_BY_ONE_LEARN: usize = 1024;

/// What was heard of every control since a learn began.
#[derive(Default)]
pub(super) struct ControlsHeardSinceALearnBegan {
    first_and_last_heard_at: HashMap<ExternalControl, (f64, f64)>,
    /// The modifier key pressed last, by its code, until another key is pressed with it.
    modifier_pressed_alone: Option<String>,
}

impl ControlsHeardSinceALearnBegan {
    /// What the learn answers once `moved` is heard, when it was moved or pressed on purpose.
    pub(super) fn the_control_learned_from(
        &mut self,
        moved: &ExternalControlMove,
    ) -> Option<LearnExternalControlToolResult> {
        let acted_as_a_button = self.acted_on_purpose_as_a_button(moved)?;
        Some(LearnExternalControlToolResult {
            control: Some(moved.control.clone()),
            acted_as_a_button,
            sent: Some(moved.position),
        })
    }

    fn acted_on_purpose_as_a_button(&mut self, moved: &ExternalControlMove) -> Option<bool> {
        if moved.is_a_press_with_no_release {
            return Some(true);
        }
        if let ExternalControl::Midi {
            message: MidiControlMessageKind::Note,
            ..
        } = &moved.control
        {
            return (moved.position > 0.0).then_some(true);
        }
        if let ExternalControl::Key { code, .. } = &moved.control {
            return self
                .is_a_key_pressed_on_purpose(code, moved.position > 0.0)
                .then_some(true);
        }
        let heard = &mut self.first_and_last_heard_at;
        let Some((first, last)) = heard.get_mut(&moved.control) else {
            if moved.position == 1.0 {
                return Some(true);
            }
            if heard.len() < MOST_CONTROLS_FOLLOWED_BY_ONE_LEARN {
                heard.insert(moved.control.clone(), (moved.position, moved.position));
            }
            return None;
        };
        let was_let_go_and_is_pressed = *last == 0.0 && moved.position == 1.0;
        *last = moved.position;
        ((moved.position - *first).abs() > FURTHEST_A_CONTROL_TREMBLES)
            .then_some(was_let_go_and_is_pressed)
    }

    /// A modifier is learned once let go, as it may be held for the key pressed next.
    fn is_a_key_pressed_on_purpose(&mut self, code: &str, is_pressed: bool) -> bool {
        if !is_pressed {
            return self.modifier_pressed_alone.as_deref() == Some(code);
        }
        let is_a_modifier = MODIFIER_KEY_CODES.contains(&code);
        self.modifier_pressed_alone = is_a_modifier.then(|| code.to_owned());
        !is_a_modifier
    }
}

/// The modifier keys, by `KeyboardEvent.code`.
const MODIFIER_KEY_CODES: [&str; 8] = [
    "ControlLeft",
    "ControlRight",
    "ShiftLeft",
    "ShiftRight",
    "AltLeft",
    "AltRight",
    "MetaLeft",
    "MetaRight",
];

struct OneLearn {
    /// The project whose keys and events alone are heard; `None` hears every project's.
    in_project: Option<Uuid>,
    heard: ControlsHeardSinceALearnBegan,
    answers: mpsc::Sender<LearnExternalControlToolResult>,
}

/// Every learn waiting for a control.
#[derive(Default)]
pub(super) struct ControlsBeingLearned {
    learns: Mutex<Vec<OneLearn>>,
}

impl ControlsBeingLearned {
    /// Follow every control heard from now on until one is moved on purpose, and of the keys and
    /// events told to a project only those of `in_project`, when it names one.
    pub(super) fn learn_one(self: &Arc<Self>, in_project: Option<Uuid>) -> ControlBeingLearned {
        let (answers, answer) = mpsc::channel(1);
        self.learns.lock().push(OneLearn {
            in_project,
            heard: ControlsHeardSinceALearnBegan::default(),
            answers,
        });
        ControlBeingLearned {
            answer,
            among: Arc::clone(self),
        }
    }

    /// Answer each learn that `moved` is the first deliberate move of. `told_to` is the one project
    /// it was told to, `None` for a control every project hears.
    pub(super) fn take_a_move(&self, moved: &ExternalControlMove, told_to: Option<Uuid>) {
        self.learns.lock().retain_mut(|learn| {
            if let (Some(in_project), Some(told_to)) = (learn.in_project, told_to)
                && in_project != told_to
            {
                return true;
            }
            match learn.heard.the_control_learned_from(moved) {
                Some(learned) => {
                    let _ = learn.answers.try_send(learned);
                    false
                }
                None => true,
            }
        });
    }

    /// Whether a learn that names `project` waits for a control now.
    pub(super) fn is_one_waiting_in(&self, project: Uuid) -> bool {
        self.learns
            .lock()
            .iter()
            .any(|learn| learn.in_project == Some(project))
    }

    #[cfg(test)]
    pub(super) fn how_many(&self) -> usize {
        self.learns.lock().len()
    }
}

/// One learn, ended when this is dropped.
pub(super) struct ControlBeingLearned {
    answer: mpsc::Receiver<LearnExternalControlToolResult>,
    among: Arc<ControlsBeingLearned>,
}

impl ControlBeingLearned {
    pub(super) async fn learned(&mut self) -> Option<LearnExternalControlToolResult> {
        self.answer.recv().await
    }
}

impl Drop for ControlBeingLearned {
    fn drop(&mut self) {
        self.answer.close();
        self.among
            .learns
            .lock()
            .retain(|learn| !learn.answers.is_closed());
    }
}
