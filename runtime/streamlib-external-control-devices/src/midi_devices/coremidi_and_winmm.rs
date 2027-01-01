// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! CoreMIDI and WinMM, through `midir`. Neither tells `midir` of a device that comes or goes, so
//! the ports are listed again every second.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use midir::{Ignore, MidiIO, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use streamlib_runtime_client_contract::local_api_wire_contract::MidiDeviceOnTheWire;

use super::{
    HeardOfTheMidiDevices, HearsTheMidiDevices, MidiDevicesUnavailable, the_devices_named,
};
use crate::MidiMessageBytes;
use crate::midi_message::the_move_a_midi_message_makes;

const CLIENT_NAME: &str = "Tatolab";
const PORTS_LISTED_AGAIN_EVERY: Duration = Duration::from_secs(1);

/// The devices `midir` has open: those that send, held by a thread that follows them, and those
/// sent to, each opened as it is first sent to.
pub(super) struct OpenedMidiDevices {
    _stops_following_when_dropped: mpsc::Sender<()>,
    sent_to: Arc<Mutex<HashMap<String, MidiOutputConnection>>>,
}

impl OpenedMidiDevices {
    pub(super) fn open(hears: HearsTheMidiDevices) -> Result<Self, MidiDevicesUnavailable> {
        let sent_to = Arc::new(Mutex::new(HashMap::new()));
        let sent_to_while_connected = Arc::clone(&sent_to);
        let (stops_following_when_dropped, stopped) = mpsc::channel();
        let (opened_or_not, whether_opened) = mpsc::channel();
        std::thread::Builder::new()
            .name("midi-devices".to_owned())
            .spawn(move || {
                follow_the_devices(&hears, &sent_to_while_connected, &stopped, &opened_or_not);
            })
            .map_err(|not_started| unavailable(&not_started))?;
        whether_opened
            .recv()
            .map_err(|thread_ended| unavailable(&thread_ended))??;
        Ok(Self {
            _stops_following_when_dropped: stops_following_when_dropped,
            sent_to,
        })
    }

    pub(super) fn send(&self, device: &str, message: MidiMessageBytes) {
        let mut sent_to = self.sent_to.lock().unwrap_or_else(PoisonError::into_inner);
        if !sent_to.contains_key(device) {
            let Some(connection) = a_connection_sending_to(device) else {
                return;
            };
            sent_to.insert(device.to_owned(), connection);
        }
        let not_sent = sent_to
            .get_mut(device)
            .and_then(|connection| connection.send(&message).err());
        if let Some(not_sent) = not_sent {
            tracing::debug!(device, %not_sent, "a MIDI device was not sent a message");
            sent_to.remove(device);
        }
    }
}

pub(super) fn the_midi_devices_connected()
-> Result<Vec<MidiDeviceOnTheWire>, MidiDevicesUnavailable> {
    let input = MidiInput::new(CLIENT_NAME).map_err(|refused| unavailable(&refused))?;
    let output = MidiOutput::new(CLIENT_NAME).map_err(|refused| unavailable(&refused))?;
    Ok(the_devices_named(port_names(&input), port_names(&output)))
}

fn unavailable(why: &dyn std::fmt::Display) -> MidiDevicesUnavailable {
    MidiDevicesUnavailable(format!("this machine's MIDI system did not open: {why}"))
}

fn port_names<Ports: MidiIO>(ports: &Ports) -> Vec<String> {
    ports
        .ports()
        .iter()
        .filter_map(|port| ports.port_name(port).ok())
        .collect()
}

fn a_connection_sending_to(device: &str) -> Option<MidiOutputConnection> {
    let output = MidiOutput::new(CLIENT_NAME).ok()?;
    let port = output
        .ports()
        .into_iter()
        .find(|port| output.port_name(port).is_ok_and(|name| name == device))?;
    output.connect(&port, CLIENT_NAME).ok()
}

/// Hold a connection to each port that sends, by its id, made as the port comes and dropped as it
/// goes, until `stopped` hangs up.
fn follow_the_devices(
    hears: &HearsTheMidiDevices,
    sent_to: &Mutex<HashMap<String, MidiOutputConnection>>,
    stopped: &mpsc::Receiver<()>,
    opened_or_not: &mpsc::Sender<Result<(), MidiDevicesUnavailable>>,
) {
    // The first client on macOS, so its run loop is the one CoreMIDI tells of a device that comes.
    let lists_the_ports = match MidiInput::new(CLIENT_NAME) {
        Ok(lists_the_ports) => lists_the_ports,
        Err(refused) => {
            drop(opened_or_not.send(Err(unavailable(&refused))));
            return;
        }
    };
    drop(opened_or_not.send(Ok(())));
    let mut heard_from = HashMap::<String, MidiInputConnection<()>>::new();
    let mut names_connected = None;
    loop {
        let ports = lists_the_ports.ports();
        heard_from.retain(|id, _| ports.iter().any(|port| port.id() == *id));
        for port in &ports {
            if heard_from.contains_key(&port.id()) {
                continue;
            }
            if let Some(connection) = a_connection_hearing(port, hears) {
                heard_from.insert(port.id(), connection);
            }
        }
        let connected = the_midi_devices_connected().unwrap_or_default();
        if names_connected.as_ref() != Some(&connected) {
            sent_to
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|name, _| {
                    connected
                        .iter()
                        .any(|device| device.takes && device.name == *name)
                });
            names_connected = Some(connected);
            hears(HeardOfTheMidiDevices::TheDevicesChanged);
        }
        #[cfg(target_os = "macos")]
        take_what_coremidi_tells_of_the_devices();
        match stopped.recv_timeout(PORTS_LISTED_AGAIN_EVERY) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn a_connection_hearing(
    port: &midir::MidiInputPort,
    hears: &HearsTheMidiDevices,
) -> Option<MidiInputConnection<()>> {
    let mut input = MidiInput::new(CLIENT_NAME).ok()?;
    input.ignore(Ignore::All);
    let device = input.port_name(port).ok()?;
    let hears = Arc::clone(hears);
    let named = device.clone();
    input
        .connect(
            port,
            CLIENT_NAME,
            move |_, message, ()| {
                if let Some(moved) = the_move_a_midi_message_makes(&named, message) {
                    hears(HeardOfTheMidiDevices::Moved(moved));
                }
            },
            (),
        )
        .inspect_err(|refused| {
            tracing::warn!(device, %refused, "a MIDI device was not opened");
        })
        .ok()
}

/// Run this thread's run loop once without waiting, through which CoreMIDI learns that a device
/// came or went.
#[cfg(target_os = "macos")]
fn take_what_coremidi_tells_of_the_devices() {
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};

    // SAFETY: a constant CoreFoundation sets as it loads.
    let default_mode = unsafe { kCFRunLoopDefaultMode };
    CFRunLoop::run_in_mode(default_mode, 0.0, false);
}
