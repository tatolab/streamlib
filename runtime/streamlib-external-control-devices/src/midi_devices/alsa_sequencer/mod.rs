// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! ALSA's sequencer, reached by opening `libasound.so.2` at run time. Each device is a port of
//! another sequencer client; the system's announce port tells of one that comes or goes.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;

use streamlib_runtime_client_contract::local_api_wire_contract::MidiDeviceOnTheWire;

use super::{
    HeardOfTheMidiDevices, HearsTheMidiDevices, MidiDevicesUnavailable, the_devices_named,
};
use crate::midi_message::the_move_a_midi_message_makes;
use crate::{ExternalControlMove, MidiMessageBytes};

mod alsa_sequencer_client;
mod sequencer_event;

use alsa_sequencer_client::{AlsaSequencerClient, NextEvent, SequencerPort};
use sequencer_event::{SequencerAddress, SequencerEvent};

/// The system client's port that announces each client and port that comes or goes.
const ANNOUNCE_PORT: SequencerAddress = SequencerAddress { client: 0, port: 1 };

/// The client hearing every device on its own thread, and a second one sending, since a client is
/// used by one thread at a time.
pub(super) struct OpenedMidiDevices {
    sends: Mutex<AlsaSequencerClient>,
    stop_hearing: OwnedFd,
    hearing: Option<JoinHandle<()>>,
}

impl OpenedMidiDevices {
    pub(super) fn open(hears: HearsTheMidiDevices) -> Result<Self, MidiDevicesUnavailable> {
        let heard_on = AlsaSequencerClient::open()?;
        let sends = AlsaSequencerClient::open()?;
        // Subscribed to before the devices are listed, so one plugged in meanwhile is not missed.
        heard_on.hear(ANNOUNCE_PORT)?;
        // SAFETY: takes no pointer, and the descriptor it answers is this call's alone to own.
        let stop_hearing = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if stop_hearing < 0 {
            return Err(MidiDevicesUnavailable(format!(
                "hearing MIDI devices could not be made to stop: {}",
                std::io::Error::last_os_error()
            )));
        }
        // SAFETY: a descriptor just made, checked above, that nothing else owns.
        let stop_hearing = unsafe { OwnedFd::from_raw_fd(stop_hearing) };
        let stopped = stop_hearing.as_raw_fd();
        let hearing = std::thread::Builder::new()
            .name("midi-devices".to_owned())
            .spawn(move || hear_the_devices_until(stopped, &heard_on, &hears))
            .map_err(|not_started| {
                MidiDevicesUnavailable(format!(
                    "the thread hearing MIDI devices did not start: {not_started}"
                ))
            })?;
        Ok(Self {
            sends: Mutex::new(sends),
            stop_hearing,
            hearing: Some(hearing),
        })
    }

    pub(super) fn send(&self, device: &str, message: MidiMessageBytes) {
        let Some(event) = SequencerEvent::carrying(message) else {
            return;
        };
        let sends = self.sends.lock().unwrap_or_else(PoisonError::into_inner);
        for port in sends
            .ports_of_devices()
            .into_iter()
            .filter(|port| port.takes && port.name == device)
        {
            if let Err(not_sent) = sends.send_now(&event, port.address) {
                tracing::debug!(device, %not_sent, "a MIDI device was not sent a message");
            }
        }
    }
}

impl Drop for OpenedMidiDevices {
    fn drop(&mut self) {
        let one = 1_u64.to_ne_bytes();
        // SAFETY: eight readable bytes, to a descriptor this holds open.
        unsafe {
            libc::write(
                self.stop_hearing.as_raw_fd(),
                one.as_ptr().cast(),
                one.len(),
            )
        };
        if let Some(hearing) = self.hearing.take()
            && hearing.join().is_err()
        {
            tracing::error!("the thread hearing MIDI devices panicked");
        }
    }
}

pub(super) fn the_midi_devices_connected()
-> Result<Vec<MidiDeviceOnTheWire>, MidiDevicesUnavailable> {
    let ports = AlsaSequencerClient::open()?.ports_of_devices();
    let names_of_those = |can: fn(&SequencerPort) -> bool| -> Vec<String> {
        ports
            .iter()
            .filter(|port| can(port))
            .map(|port| port.name.clone())
            .collect()
    };
    Ok(the_devices_named(
        names_of_those(|port| port.sends),
        names_of_those(|port| port.takes),
    ))
}

/// Hear `client` and every device on it, telling `hears` of each move, until `stopped` can be
/// read.
fn hear_the_devices_until(
    stopped: libc::c_int,
    client: &AlsaSequencerClient,
    hears: &HearsTheMidiDevices,
) {
    let mut connected = Vec::new();
    follow_the_devices(client, &mut connected);
    hears(HeardOfTheMidiDevices::TheDevicesChanged {
        unplugged: Vec::new(),
    });
    let mut waited_for = client.poll_descriptors();
    waited_for.push(libc::pollfd {
        fd: stopped,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        // SAFETY: as many entries as it is told of, held for the call.
        let woken = unsafe {
            libc::poll(
                waited_for.as_mut_ptr(),
                waited_for.len() as libc::nfds_t,
                -1,
            )
        };
        if woken < 0 {
            let refused = std::io::Error::last_os_error();
            if refused.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            tracing::error!(%refused, "MIDI devices are no longer heard");
            return;
        }
        if waited_for
            .last()
            .is_some_and(|stopped| stopped.revents != 0)
        {
            return;
        }
        let mut a_port_came_or_went = false;
        let mut unplugged = Vec::new();
        while let Some(event) = client.take_the_next_event() {
            let event = match event {
                NextEvent::Delivered(event) => event,
                NextEvent::SomeWereLost => {
                    tracing::warn!(
                        "MIDI messages came faster than they were read, and some were lost"
                    );
                    a_port_came_or_went = true;
                    // Any of them may have told that a device went.
                    unplugged.extend(connected.drain(..).map(|port| port.name));
                    continue;
                }
            };
            if event.tells_of_a_port() {
                a_port_came_or_went = true;
                unplugged.extend(
                    connected
                        .extract_if(.., |port| event.tells_of_the_end_of(port.address))
                        .map(|port| port.name),
                );
            } else if let Some(moved) = the_move_of(&event, &connected) {
                hears(HeardOfTheMidiDevices::Moved(moved));
            }
        }
        if a_port_came_or_went
            && (follow_the_devices(client, &mut connected) || !unplugged.is_empty())
        {
            hears(HeardOfTheMidiDevices::TheDevicesChanged { unplugged });
        }
    }
}

fn the_move_of(event: &SequencerEvent, connected: &[SequencerPort]) -> Option<ExternalControlMove> {
    let device = connected.iter().find(|port| port.address == event.source)?;
    the_move_a_midi_message_makes(&device.name, &event.midi_message()?)
}

/// Hear each port that sends and is not heard yet, and keep in `connected` every port of a device
/// there is now but those that could not be heard; whether that changed.
fn follow_the_devices(client: &AlsaSequencerClient, connected: &mut Vec<SequencerPort>) -> bool {
    let mut ports = client.ports_of_devices();
    ports.retain(|port| {
        if !port.sends || connected.contains(port) {
            return true;
        }
        client
            .hear(port.address)
            .inspect_err(|refused| {
                tracing::warn!(device = port.name, %refused, "a MIDI device was not opened");
            })
            .is_ok()
    });
    if ports == *connected {
        return false;
    }
    *connected = ports;
    true
}
