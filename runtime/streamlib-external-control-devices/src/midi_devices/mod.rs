// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The MIDI devices of this machine, through its own MIDI system: ALSA's sequencer on Linux,
//! CoreMIDI on macOS and WinMM on Windows. A device plugged in while they are open is heard from
//! then on.

use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::MidiDeviceOnTheWire;

use crate::{ExternalControlMove, MidiMessageBytes};

#[cfg(target_os = "linux")]
mod alsa_sequencer;
#[cfg(any(target_os = "macos", windows))]
mod coremidi_and_winmm;

#[cfg(target_os = "linux")]
use alsa_sequencer as midi_system;
#[cfg(any(target_os = "macos", windows))]
use coremidi_and_winmm as midi_system;

/// What is heard while the MIDI devices are open.
#[derive(Debug, Clone, PartialEq)]
pub enum HeardOfTheMidiDevices {
    /// A control of one was moved or pressed.
    Moved(ExternalControlMove),
    /// One was plugged in or unplugged.
    TheDevicesChanged {
        /// The names of those unplugged, one plugged back in at once among them.
        unplugged: Vec<String>,
    },
}

/// Called with each thing heard, on a thread of the MIDI system that must not be held up.
pub(crate) type HearsTheMidiDevices = Arc<dyn Fn(HeardOfTheMidiDevices) + Send + Sync>;

/// Why this machine's MIDI devices cannot be used, in words a person reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct MidiDevicesUnavailable(pub(crate) String);

/// Every MIDI device that sends messages, open and heard, until this is dropped.
pub struct MidiDevicesOpen(midi_system::OpenedMidiDevices);

impl MidiDevicesOpen {
    /// Open every device that sends messages, now and as each is plugged in, telling `hears` of
    /// each move.
    pub fn open(
        hears: impl Fn(HeardOfTheMidiDevices) + Send + Sync + 'static,
    ) -> Result<Self, MidiDevicesUnavailable> {
        midi_system::OpenedMidiDevices::open(Arc::new(hears)).map(Self)
    }

    /// Send `message` to each device named `device` that takes messages; one that is not
    /// connected is sent nothing.
    pub fn send(&self, device: &str, message: MidiMessageBytes) {
        self.0.send(device, message);
    }
}

/// The MIDI devices connected now, by name.
pub fn the_midi_devices_connected() -> Result<Vec<MidiDeviceOnTheWire>, MidiDevicesUnavailable> {
    midi_system::the_midi_devices_connected()
}

/// The devices whose ports that send are named `sending` and whose ports that take messages are
/// named `taking`, by name, each once.
fn the_devices_named(
    sending: impl IntoIterator<Item = String>,
    taking: impl IntoIterator<Item = String>,
) -> Vec<MidiDeviceOnTheWire> {
    let mut devices = std::collections::BTreeMap::<String, MidiDeviceOnTheWire>::new();
    let mut device_named = |name: String, sends: bool| {
        let device = devices
            .entry(name.clone())
            .or_insert_with(|| MidiDeviceOnTheWire {
                name,
                sends: false,
                takes: false,
            });
        if sends {
            device.sends = true;
        } else {
            device.takes = true;
        }
    };
    for name in sending {
        device_named(name, true);
    }
    for name in taking {
        device_named(name, false);
    }
    devices.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_with_a_port_each_way_is_one_device() {
        let named = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let devices = the_devices_named(named(&["pads", "knobs"]), named(&["pads", "synth"]));
        let listed: Vec<(&str, bool, bool)> = devices
            .iter()
            .map(|device| (device.name.as_str(), device.sends, device.takes))
            .collect();
        assert_eq!(
            listed,
            [
                ("knobs", true, false),
                ("pads", true, true),
                ("synth", false, true)
            ]
        );
    }
}
