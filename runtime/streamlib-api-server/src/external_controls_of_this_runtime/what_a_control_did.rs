// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a move of a bound control means, whatever the binding moves: how far along it is, and
//! whether it was pressed or let go.

use std::collections::HashSet;

use streamlib_external_control_devices::ExternalControlMove;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBinding, MidiControlMessageKind,
};

/// How far along a knob or a fader counts as pressed.
const PRESSED_FROM: f64 = 0.5;

/// A change of whether a control is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PressOrRelease {
    Pressed,
    /// Let go by everyone who pressed it.
    LetGo,
    /// Pressed, by a control that never says it was let go.
    PressedWithNoRelease,
}

/// What one move of a bound control did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WhatAControlDid {
    /// How far the control is from its low end, 0, to its high end, 1.
    pub(super) position: f64,
    pub(super) press: Option<PressOrRelease>,
}

/// Who holds a bound control pressed, each source apart, so one letting go ends no other's press.
#[derive(Debug, Default)]
pub(super) struct WhoHoldsAControl {
    sources: HashSet<Option<String>>,
}

impl WhoHoldsAControl {
    /// What `moved` does to the control of `binding`.
    pub(super) fn what_it_did(
        &mut self,
        binding: &ExternalControlBinding,
        moved: &ExternalControlMove,
    ) -> WhatAControlDid {
        let position = how_far_along(binding, moved.position);
        if moved.is_a_press_with_no_release {
            return WhatAControlDid {
                position,
                press: Some(PressOrRelease::PressedWithNoRelease),
            };
        }
        let is_pressed = match &moved.control {
            // A pad sends how hard it was struck.
            ExternalControl::Midi {
                message: MidiControlMessageKind::Note,
                ..
            } => moved.position > 0.0,
            ExternalControl::Midi { .. } | ExternalControl::Osc { .. } => position >= PRESSED_FROM,
        };
        let press = if is_pressed {
            let was_held = !self.sources.is_empty();
            let pressed_now = self.sources.insert(moved.source.clone());
            (pressed_now && !was_held).then_some(PressOrRelease::Pressed)
        } else {
            (self.sources.remove(&moved.source) && self.sources.is_empty())
                .then_some(PressOrRelease::LetGo)
        };
        WhatAControlDid { position, press }
    }
}

/// How far `sent` is from the low end of the control of `binding`, 0, to its high end, 1.
fn how_far_along(binding: &ExternalControlBinding, sent: f64) -> f64 {
    let low = binding.control_low.unwrap_or(0.0);
    let high = binding.control_high.unwrap_or(1.0);
    ((sent - low) / (high - low)).clamp(0.0, 1.0)
}

/// Whether the control `bound` is the one `moved`, which a binding naming no MIDI device is on
/// any.
pub(super) fn is_the_control_moved(bound: &ExternalControl, moved: &ExternalControl) -> bool {
    match (bound, moved) {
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
        _ => bound == moved,
    }
}
