// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a person moves or presses outside a project, as the local API carries it: a control of a
//! MIDI device, an OSC address, a key or a named event, the bindings of one to an input or a named
//! action that a project saves, the devices connected, and whether OSC is listened for.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The UDP port OSC messages are listened for on when none was named.
pub const DEFAULT_OSC_PORT: u16 = 9000;

/// The TCP port a project's events are taken on from other programs when none was named.
pub const DEFAULT_REMOTE_EVENTS_PORT: u16 = 9010;

/// What a MIDI control sends, by the kind of its messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MidiControlMessageKind {
    /// A knob, a fader or a button, by its controller number.
    ControlChange,
    /// A key or a pad, by its note number.
    Note,
    /// A pitch wheel or a motor fader, of which a channel has one.
    PitchBend,
    /// A foot switch or a button that picks a program, by its program number; it sends nothing
    /// when let go.
    ProgramChange,
}

/// One control outside a project, as `learn_external_control` answers it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExternalControl {
    /// A control of a MIDI device.
    Midi {
        /// The device by the name its system gives it; absent, any device.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        /// The MIDI channel, 1 to 16.
        #[cfg_attr(feature = "json-schema", schemars(with = "u32", range(min = 1)))]
        channel: u8,
        /// The kind of message it sends.
        message: MidiControlMessageKind,
        /// The controller, note or program number, 0 to 127; absent for `pitch_bend`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "json-schema", schemars(with = "Option<u32>"))]
        number: Option<u8>,
    },
    /// The messages sent to one OSC address.
    Osc {
        /// The address, such as `/mixer/fader/1`.
        address: String,
        /// Which of the message's arguments is read, from 0.
        #[serde(default)]
        argument: usize,
    },
    /// A key of a keyboard, reported by the program that hears it. A binding's modifiers are the
    /// ones held as it is pressed, whatever else is held; a modifier's own key is a key too.
    Key {
        /// Where the key is on the keyboard, whatever it types there, as `KeyboardEvent.code`
        /// names it, such as `Space`, `KeyW` or `ArrowUp`.
        code: String,
        /// Whether Ctrl is held.
        #[serde(default, skip_serializing_if = "is_not_held")]
        ctrl: bool,
        /// Whether Shift is held.
        #[serde(default, skip_serializing_if = "is_not_held")]
        shift: bool,
        /// Whether Alt, or Option on macOS, is held.
        #[serde(default, skip_serializing_if = "is_not_held")]
        alt: bool,
        /// Whether Command on macOS, or the Windows key, is held.
        #[serde(default, skip_serializing_if = "is_not_held")]
        meta: bool,
    },
    /// An event another program sends, each time a press that is let go at once.
    Event {
        /// Its name, such as `goal`.
        name: String,
    },
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands a field by reference"
)]
fn is_not_held(held: &bool) -> bool {
    !held
}

/// What a binding moves.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExternalControlTarget {
    /// An input of a node, at any level of the project.
    Input {
        /// The node, by the `id` `graph` lists it under.
        node: Uuid,
        /// The input, by name.
        input: String,
        /// The member of a bundle input, by name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member: Option<String>,
        /// Which number of a value made of several is moved, by its key, such as `y` of a vector or
        /// `red` of a color; the others keep what they are.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        component: Option<String>,
    },
    /// A named action: every node, at any level, whose input `action` reads the name and that has
    /// the Trigger inputs `press` and `release`, as an Action node has. Its input `move_to`, when
    /// it has one, is how far the action is pushed.
    Action {
        /// The action's name, such as `jump`.
        action: String,
    },
}

/// What a binding does as its control moves. An action is pressed where an input would be set to
/// `high`, and let go where it would be set to `low`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExternalControlBehavior {
    /// The input is as far between `low` and `high` as the control is between its ends.
    Follow,
    /// Each press changes the input from `low` to `high`, or back.
    Toggle,
    /// The input is `high` while the control is pressed, and `low` once everyone pressing it lets
    /// go.
    Hold,
    /// Each press fires the Trigger input, or presses the action and lets it go at once.
    Fire,
}

/// One control bound to what it moves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ExternalControlBinding {
    /// The binding's UUID.
    pub binding: Uuid,
    /// The control.
    pub control: ExternalControl,
    /// What it moves.
    pub target: ExternalControlTarget,
    /// What a move or a press does.
    pub behavior: ExternalControlBehavior,
    /// The input's value at the control's low end, or while it is off; absent, the low end of the
    /// range the input declares, `false`, or a menu's first option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<Value>,
    /// The input's value at the control's high end, or while it is on; absent, the high end of the
    /// range the input declares, `true`, or a menu's last option. Less than `low`, the input falls
    /// as the control rises.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<Value>,
    /// The number the control sends at its low end; absent, 0. A MIDI control sends from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_low: Option<f64>,
    /// The number the control sends at its high end; absent, 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_high: Option<f64>,
}

/// A MIDI device connected to this machine.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct MidiDeviceOnTheWire {
    /// The name its system gives it, which its controls name it by.
    pub name: String,
    /// Whether it sends messages, so its controls are heard.
    pub sends: bool,
    /// Whether it takes messages, so a motor fader or a light of it can show a value.
    pub takes: bool,
}

/// Whether this runtime listens for OSC messages, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct OscListeningOnTheWire {
    /// Whether it was turned on. It is off until someone turns it on, and stays as it was left
    /// when the runtime starts again.
    pub listening: bool,
    /// The UDP port.
    #[cfg_attr(feature = "json-schema", schemars(with = "u32"))]
    pub port: u16,
    /// Whether it takes messages from other machines on the network; otherwise only programs on
    /// this one are heard.
    pub from_other_machines: bool,
    /// Why nothing is heard though it was turned on, such as a port another program holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_listening_because: Option<String>,
}

/// Whether a project takes events from other programs, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RemoteEventsOnTheWire {
    /// Whether it was turned on for the project. It is off until someone turns it on, and stays as
    /// it was left when the runtime starts again.
    pub taking: bool,
    /// The TCP port, the same for every project.
    #[cfg_attr(feature = "json-schema", schemars(with = "u32"))]
    pub port: u16,
    /// Whether programs on other machines on the network reach it; otherwise only ones on this
    /// machine do. The same for every project.
    pub from_other_machines: bool,
    /// Why no event is taken though it was turned on, such as a port another program holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_taking_because: Option<String>,
}

/// The result of `set_remote_events`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct SetRemoteEventsToolResult {
    /// Whether and where the project takes events from other programs now.
    pub remote_events: RemoteEventsOnTheWire,
    /// The token a program sends with each event, as a password; `null` once turned off.
    pub token: Option<String>,
}

/// Without the token, so no log holds it.
impl std::fmt::Debug for SetRemoteEventsToolResult {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SetRemoteEventsToolResult")
            .field("remote_events", &self.remote_events)
            .finish_non_exhaustive()
    }
}

/// One binding a project saves, and whether it works now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ExternalControlBindingListed {
    /// The binding, as the project saves it.
    #[serde(flatten)]
    pub saved: ExternalControlBinding,
    /// Whether its control can be heard now: its MIDI device is connected, or OSC is listened for.
    /// A key and an event always can, from the program that reports them.
    pub control_is_heard: bool,
    /// Why the input does not follow the control, such as an input the project no longer has or one
    /// a wire feeds, or a project that is not open; absent while it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_does_not_follow_because: Option<String>,
}

/// The result of `list_external_controls`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListExternalControlsToolResult {
    /// The MIDI devices connected now, by name.
    pub midi_devices: Vec<MidiDeviceOnTheWire>,
    /// Why this machine's MIDI devices cannot be read; absent when they can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_unavailable_because: Option<String>,
    /// Whether and where OSC messages are listened for.
    pub osc: OscListeningOnTheWire,
    /// Whether and where the project asked for takes events from other programs; absent when none
    /// was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_events: Option<RemoteEventsOnTheWire>,
    /// The bindings of the project asked for, in the order they were made; empty when none was.
    pub bindings: Vec<ExternalControlBindingListed>,
}

/// The result of `learn_external_control`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LearnExternalControlToolResult {
    /// The control that was moved or pressed; `null` when none was in the time given.
    pub control: Option<ExternalControl>,
    /// Whether it acted as a button or a pad rather than a knob or a fader.
    pub acted_as_a_button: bool,
    /// The number it sent last: from 0 to 1 for a MIDI control, as sent for an OSC address.
    pub sent: Option<f64>,
}

/// The result of `set_external_control_binding` and `remove_external_control_binding`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ExternalControlBindingTransactionToolResult {
    /// The binding as the project saves it now; `null` once removed.
    pub binding: Option<ExternalControlBinding>,
    /// The transaction's UUID.
    pub transaction: String,
    /// The commit on the project history's `main` that records it.
    pub commit: String,
}

/// The result of `report_external_control_move`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReportExternalControlMoveToolResult {
    /// The project the move was taken for.
    pub project_id: String,
}

/// The result of `set_osc_listening`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct SetOscListeningToolResult {
    /// Whether and where OSC messages are listened for now.
    pub osc: OscListeningOnTheWire,
}
