// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a person moves or presses outside a project, as the local API carries it: a control of a
//! MIDI device or an OSC address, the devices connected, and whether OSC is listened for.

use serde::{Deserialize, Serialize};

/// The UDP port OSC messages are listened for on when none was named.
pub const DEFAULT_OSC_PORT: u16 = 9000;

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
        #[cfg_attr(feature = "json-schema", schemars(range(min = 1, max = 16)))]
        channel: u8,
        /// The kind of message it sends.
        message: MidiControlMessageKind,
        /// The controller, note or program number, 0 to 127; absent for `pitch_bend`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "json-schema", schemars(range(max = 127)))]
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
    pub port: u16,
    /// Whether it takes messages from other machines on the network; otherwise only programs on
    /// this one are heard.
    pub from_other_machines: bool,
    /// Why nothing is heard though it was turned on, such as a port another program holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_listening_because: Option<String>,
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

/// The result of `set_osc_listening`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct SetOscListeningToolResult {
    /// Whether and where OSC messages are listened for now.
    pub osc: OscListeningOnTheWire,
}
