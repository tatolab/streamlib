// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What moves a project's inputs from outside it, before any project is asked: the MIDI devices of
//! this machine, heard, sent to and followed as they come and go, and the messages an OSC packet
//! holds.

use streamlib_runtime_client_contract::local_api_wire_contract::ExternalControl;

mod midi_devices;
mod midi_message;
mod osc_packet;

pub use midi_devices::{
    HeardOfTheMidiDevices, MidiDevicesOpen, MidiDevicesUnavailable, the_midi_devices_connected,
};
pub use midi_message::{MidiMessageBytes, the_midi_message_showing};
pub use osc_packet::{OscPacketRefused, the_moves_an_osc_packet_holds};

/// One control moved or pressed.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalControlMove {
    /// The control.
    pub control: ExternalControl,
    /// Where it is: from 0 to 1 on a MIDI device, the number sent to an OSC address.
    pub position: f64,
    /// Whether it says nothing when let go, so each move is a press.
    pub is_a_press_with_no_release: bool,
    /// Who or what moved it; `None`, someone at this computer.
    pub source: Option<String>,
}
