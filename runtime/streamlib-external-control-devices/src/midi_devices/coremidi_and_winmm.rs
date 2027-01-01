// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! CoreMIDI and WinMM, through `midir`. Neither tells `midir` of a device that comes or goes, so
//! the ports are listed again every second.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use midir::{Ignore, MidiIO, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use streamlib_runtime_client_contract::local_api_wire_contract::MidiDeviceOnTheWire;

use super::{
    HeardOfTheMidiDevices, HearsTheMidiDevices, MidiDevicesUnavailable, the_devices_named,
};
use crate::MidiMessageBytes;
use crate::midi_message::the_move_a_midi_message_makes;

const CLIENT_NAME: &str = "Tatolab";
const PORTS_LISTED_AGAIN_EVERY: Duration = Duration::from_secs(1);
const A_DEVICE_NOT_OPENED_IS_TRIED_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// The devices `midir` has open: those that send, held by a thread that follows them, and those
/// sent to, each opened as it is first sent to.
pub(super) struct OpenedMidiDevices {
    _stops_following_when_dropped: mpsc::Sender<()>,
    sent_to: Arc<Mutex<DevicesSentTo>>,
}

/// The devices sent to, by name.
#[derive(Default)]
struct DevicesSentTo {
    open: HashMap<String, MidiOutputConnection>,
    /// When each was last not connected, or kept by another program.
    not_opened: HashMap<String, Instant>,
}

impl OpenedMidiDevices {
    pub(super) fn open(hears: HearsTheMidiDevices) -> Result<Self, MidiDevicesUnavailable> {
        #[cfg(target_os = "macos")]
        have_coremidi_tell_of_the_devices();
        let sent_to = Arc::new(Mutex::new(DevicesSentTo::default()));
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
        if !sent_to.open.contains_key(device) {
            let was_just_tried = sent_to
                .not_opened
                .get(device)
                .is_some_and(|tried| tried.elapsed() < A_DEVICE_NOT_OPENED_IS_TRIED_AGAIN_AFTER);
            if was_just_tried {
                return;
            }
            let Some(connection) = a_connection_sending_to(device) else {
                sent_to.not_opened.insert(device.to_owned(), Instant::now());
                return;
            };
            sent_to.open.insert(device.to_owned(), connection);
        }
        let not_sent = sent_to
            .open
            .get_mut(device)
            .and_then(|connection| connection.send(&message).err());
        if let Some(not_sent) = not_sent {
            tracing::debug!(device, %not_sent, "a MIDI device was not sent a message");
            sent_to.open.remove(device);
        }
    }
}

pub(super) fn the_midi_devices_connected()
-> Result<Vec<MidiDeviceOnTheWire>, MidiDevicesUnavailable> {
    #[cfg(target_os = "macos")]
    have_coremidi_tell_of_the_devices();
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
    sent_to: &Mutex<DevicesSentTo>,
    stopped: &mpsc::Receiver<()>,
    opened_or_not: &mpsc::Sender<Result<(), MidiDevicesUnavailable>>,
) {
    let lists_the_ports = match MidiInput::new(CLIENT_NAME) {
        Ok(lists_the_ports) => lists_the_ports,
        Err(refused) => {
            drop(opened_or_not.send(Err(unavailable(&refused))));
            return;
        }
    };
    drop(opened_or_not.send(Ok(())));
    let mut heard_from = HashMap::<String, (String, MidiInputConnection<()>)>::new();
    let mut not_opened = HashSet::new();
    let mut names_connected = None;
    loop {
        let ports = lists_the_ports.ports();
        let is_connected = |id: &String| ports.iter().any(|port| port.id() == *id);
        not_opened.retain(is_connected);
        let unplugged: Vec<String> = heard_from
            .extract_if(|id, _| !is_connected(id))
            .map(|(_, (device, _))| device)
            .collect();
        for port in &ports {
            let id = port.id();
            if heard_from.contains_key(&id) {
                continue;
            }
            match a_connection_hearing(port, hears) {
                Ok(heard) => {
                    not_opened.remove(&id);
                    heard_from.insert(id, heard);
                }
                Err(refused) => {
                    if not_opened.insert(id) {
                        tracing::warn!(%refused, "a MIDI device was not opened");
                    }
                }
            }
        }
        let connected = the_midi_devices_connected().unwrap_or_default();
        if names_connected.as_ref() != Some(&connected) || !unplugged.is_empty() {
            let mut sent_to = sent_to.lock().unwrap_or_else(PoisonError::into_inner);
            sent_to.not_opened.clear();
            sent_to.open.retain(|name, _| {
                connected
                    .iter()
                    .any(|device| device.takes && device.name == *name)
            });
            drop(sent_to);
            names_connected = Some(connected);
            hears(HeardOfTheMidiDevices::TheDevicesChanged { unplugged });
        }
        match stopped.recv_timeout(PORTS_LISTED_AGAIN_EVERY) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The name of the device at `port`, and a connection telling `hears` of each of its moves.
fn a_connection_hearing(
    port: &midir::MidiInputPort,
    hears: &HearsTheMidiDevices,
) -> Result<(String, MidiInputConnection<()>), MidiDevicesUnavailable> {
    let mut input = MidiInput::new(CLIENT_NAME).map_err(|refused| unavailable(&refused))?;
    input.ignore(Ignore::All);
    let device = input
        .port_name(port)
        .map_err(|refused| unavailable(&refused))?;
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
        .map_err(|refused| MidiDevicesUnavailable(format!("{device}: {refused}")))
        .map(|connection| (device, connection))
}

/// Have CoreMIDI learn of each device that comes or goes, which it does on the run loop of the
/// thread that made the process's first client: one made here, before any other, and kept for as
/// long as the process runs.
#[cfg(target_os = "macos")]
fn have_coremidi_tell_of_the_devices() {
    use objc2_core_foundation::{CFRunLoop, CFRunLoopRunResult, kCFRunLoopDefaultMode};

    const RUN_AT_A_TIME_SECONDS: f64 = 3600.0;
    static STARTED: std::sync::Once = std::sync::Once::new();

    STARTED.call_once(|| {
        let (made, is_made) = mpsc::channel::<()>();
        let started = std::thread::Builder::new()
            .name("coremidi-devices".to_owned())
            .spawn(move || {
                let first_client = MidiInput::new(CLIENT_NAME);
                drop(made);
                if let Err(refused) = &first_client {
                    tracing::warn!(%refused, "a MIDI device plugged in later is not heard");
                    return;
                }
                // SAFETY: a constant CoreFoundation sets as it loads.
                let default_mode = unsafe { kCFRunLoopDefaultMode };
                loop {
                    let ran = CFRunLoop::run_in_mode(default_mode, RUN_AT_A_TIME_SECONDS, false);
                    if ran == CFRunLoopRunResult::Finished {
                        std::thread::sleep(PORTS_LISTED_AGAIN_EVERY);
                    }
                }
            });
        match started {
            // Hangs up once the client is made.
            Ok(_) => drop(is_made.recv()),
            Err(not_started) => {
                tracing::warn!(%not_started, "a MIDI device plugged in later is not heard");
            }
        }
    });
}
