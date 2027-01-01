// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a move of a bound control means, whatever the binding moves: how far along it is, and
//! whether it was pressed or let go.

use std::collections::{HashMap, HashSet};

use streamlib_external_control_devices::ExternalControlMove;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget,
    MidiControlMessageKind,
};
use uuid::Uuid;

/// How far along a knob or a fader counts as pressed.
const PRESSED_FROM: f64 = 0.5;

/// A change of whether a control is pressed, by one source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PressOrRelease {
    Pressed,
    LetGo,
    /// Pressed, by a control that never says it was let go.
    PressedWithNoRelease,
}

/// A change of whether anyone holds a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HoldOfATarget {
    Begins,
    Ends,
    /// Held for no time, by a control that never says it was let go.
    BeginsAndEnds,
}

/// What one move of a bound control did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WhatAControlDid {
    /// How far the control is from its low end, 0, to its high end, 1.
    pub(super) position: f64,
    pub(super) press: Option<PressOrRelease>,
    /// What the move changes of the hold on what a `hold` binding moves.
    pub(super) hold: Option<HoldOfATarget>,
}

/// One that presses a control: a source, on one of its MIDI devices.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WhoPresses {
    source: Option<String>,
    midi_device: Option<String>,
}

impl WhoPresses {
    fn the_one_that(moved: &ExternalControlMove) -> Self {
        Self {
            source: moved.source.clone(),
            midi_device: match &moved.control {
                ExternalControl::Midi { device, .. } => device.clone(),
                ExternalControl::Osc { .. }
                | ExternalControl::Key { .. }
                | ExternalControl::Event { .. } => None,
            },
        }
    }
}

/// Who pressed the control of one binding and has not let go.
#[derive(Debug, Default)]
pub(super) struct WhoPressesAControl {
    pressed_by: HashSet<WhoPresses>,
}

impl WhoPressesAControl {
    /// What `moved` does to the control of `binding`, `held` holding who holds each target of its
    /// project.
    pub(super) fn what_it_did(
        &mut self,
        binding: &ExternalControlBinding,
        moved: &ExternalControlMove,
        held: &mut WhoHoldsEachTarget,
    ) -> WhatAControlDid {
        let position = how_far_along(binding, moved.position);
        let who = WhoPresses::the_one_that(moved);
        let press = self.the_press_in(moved, &who, position);
        WhatAControlDid {
            position,
            press,
            hold: press
                .filter(|_| binding.behavior == ExternalControlBehavior::Hold)
                .and_then(|press| held.the_hold_after(binding, who, press)),
        }
    }

    /// What the MIDI device `unplugged`, of this computer, does to the hold of `binding` by
    /// letting go of its control.
    pub(super) fn let_go_of(
        &mut self,
        binding: &ExternalControlBinding,
        unplugged: &str,
        held: &mut WhoHoldsEachTarget,
    ) -> Option<HoldOfATarget> {
        let who = WhoPresses {
            source: None,
            midi_device: Some(unplugged.to_owned()),
        };
        (self.pressed_by.remove(&who) && binding.behavior == ExternalControlBehavior::Hold)
            .then(|| held.the_hold_after(binding, who, PressOrRelease::LetGo))
            .flatten()
    }

    fn the_press_in(
        &mut self,
        moved: &ExternalControlMove,
        who: &WhoPresses,
        position: f64,
    ) -> Option<PressOrRelease> {
        if moved.is_a_press_with_no_release {
            return Some(PressOrRelease::PressedWithNoRelease);
        }
        let is_pressed = match &moved.control {
            // A pad sends how hard it was struck.
            ExternalControl::Midi {
                message: MidiControlMessageKind::Note,
                ..
            } => moved.position > 0.0,
            ExternalControl::Midi { .. }
            | ExternalControl::Osc { .. }
            | ExternalControl::Key { .. }
            | ExternalControl::Event { .. } => position >= PRESSED_FROM,
        };
        if is_pressed {
            self.pressed_by
                .insert(who.clone())
                .then_some(PressOrRelease::Pressed)
        } else {
            self.pressed_by.remove(who).then_some(PressOrRelease::LetGo)
        }
    }
}

/// One holding one binding's control.
type Holder = (Uuid, WhoPresses);

/// Who holds each target of a project, over every binding and source, so one letting go ends no
/// other's hold.
#[derive(Debug, Default)]
pub(super) struct WhoHoldsEachTarget {
    holders: HashMap<ExternalControlTarget, HashSet<Holder>>,
}

impl WhoHoldsEachTarget {
    fn the_hold_after(
        &mut self,
        binding: &ExternalControlBinding,
        who: WhoPresses,
        press: PressOrRelease,
    ) -> Option<HoldOfATarget> {
        let holder = (binding.binding, who);
        let holders = self.holders.entry(binding.target.clone()).or_default();
        let was_held = !holders.is_empty();
        match press {
            PressOrRelease::Pressed => {
                holders.insert(holder);
                (!was_held).then_some(HoldOfATarget::Begins)
            }
            PressOrRelease::LetGo => {
                (holders.remove(&holder) && holders.is_empty()).then_some(HoldOfATarget::Ends)
            }
            PressOrRelease::PressedWithNoRelease => {
                (!was_held).then_some(HoldOfATarget::BeginsAndEnds)
            }
        }
    }

    /// Forget every hold of a binding `is_kept` does not hold for.
    pub(super) fn keep_the_holds_of(&mut self, is_kept: impl Fn(Uuid) -> bool) {
        self.holders.retain(|_, holders| {
            holders.retain(|(binding, _)| is_kept(*binding));
            !holders.is_empty()
        });
    }
}

/// How far `sent` is from the low end of the control of `binding`, 0, to its high end, 1.
fn how_far_along(binding: &ExternalControlBinding, sent: f64) -> f64 {
    let low = binding.control_low.unwrap_or(0.0);
    let high = binding.control_high.unwrap_or(1.0);
    ((sent - low) / (high - low)).clamp(0.0, 1.0)
}

/// What the control of `binding` sends `position` of the way from its low end, 0, to its high
/// end, 1.
pub(super) fn what_it_sends_at(binding: &ExternalControlBinding, position: f64) -> f64 {
    let low = binding.control_low.unwrap_or(0.0);
    let high = binding.control_high.unwrap_or(1.0);
    low + (high - low) * position
}

/// Whether `moved` is a move of the control `bound`. A binding naming no MIDI device is on any. A
/// key is pressed with at least the modifiers the binding names, so W still walks while Shift is
/// held, and is let go whichever are held by then.
pub(super) fn is_the_control_moved(bound: &ExternalControl, moved: &ExternalControlMove) -> bool {
    match (bound, &moved.control) {
        (
            ExternalControl::Key {
                code,
                ctrl,
                shift,
                alt,
                meta,
            },
            ExternalControl::Key {
                code: moved_code,
                ctrl: ctrl_held,
                shift: shift_held,
                alt: alt_held,
                meta: meta_held,
            },
        ) => {
            let is_let_go = moved.position == 0.0;
            let held_as_named = [
                (ctrl, ctrl_held),
                (shift, shift_held),
                (alt, alt_held),
                (meta, meta_held),
            ]
            .into_iter()
            .all(|(named, held)| !named || *held);
            code == moved_code && (is_let_go || held_as_named)
        }
        (
            ExternalControl::Midi {
                device: None,
                channel,
                message,
                number,
            },
            ExternalControl::Midi {
                channel: moved_channel,
                message: moved_message,
                number: moved_number,
                ..
            },
        ) => (channel, message, number) == (moved_channel, moved_message, moved_number),
        (bound, moved) => bound == moved,
    }
}
