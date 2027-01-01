// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `snd_seq_event_t`, as `<alsa/seq_event.h>` lays it out, and the MIDI messages it carries.

use crate::MidiMessageBytes;

/// `SND_SEQ_EVENT_NOTEON`.
const NOTE_ON: u8 = 6;
/// `SND_SEQ_EVENT_NOTEOFF`.
const NOTE_OFF: u8 = 7;
/// `SND_SEQ_EVENT_CONTROLLER`.
const CONTROLLER: u8 = 10;
/// `SND_SEQ_EVENT_PGMCHANGE`.
const PROGRAM_CHANGE: u8 = 11;
/// `SND_SEQ_EVENT_PITCHBEND`.
const PITCH_BEND: u8 = 13;
/// `SND_SEQ_EVENT_CLIENT_START` to `SND_SEQ_EVENT_PORT_CHANGE`.
const A_CLIENT_OR_PORT_CAME_WENT_OR_CHANGED: std::ops::RangeInclusive<u8> = 60..=65;

/// `SND_SEQ_EVENT_CLIENT_EXIT`.
const A_CLIENT_WENT: u8 = 61;
/// `SND_SEQ_EVENT_PORT_EXIT`.
const A_PORT_WENT: u8 = 64;

/// `SND_SEQ_QUEUE_DIRECT`: delivered at once, through no queue.
const QUEUE_DIRECT: u8 = 253;

/// What a pitch bend of 0 means on the wheel: the sequencer counts from its middle.
const PITCH_BEND_MIDDLE: i32 = 8192;

/// `snd_seq_addr_t`: a client and one of its ports.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct SequencerAddress {
    pub(super) client: u8,
    pub(super) port: u8,
}

/// `snd_seq_event_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SequencerEvent {
    kind: u8,
    flags: u8,
    tag: u8,
    queue: u8,
    time: [u32; 2],
    pub(super) source: SequencerAddress,
    pub(super) destination: SequencerAddress,
    /// The union `data`. A note holds its channel, number and velocity in its first three bytes; a
    /// controller, program or pitch bend holds its channel in the first, its number in the second
    /// word and its value, signed, in the third.
    data: [u32; 3],
}

impl SequencerEvent {
    /// The event that carries `message` at once; `None` for a message this sends none of.
    pub(super) fn carrying(message: MidiMessageBytes) -> Option<Self> {
        let [status, first, second] = message;
        let channel = status & 0x0F;
        let controller_data = |number: u8, value: i32| {
            [
                u32::from_ne_bytes([channel, 0, 0, 0]),
                u32::from(number),
                value.cast_unsigned(),
            ]
        };
        let (kind, data) = match status & 0xF0 {
            0x90 => (
                NOTE_ON,
                [u32::from_ne_bytes([channel, first, second, 0]), 0, 0],
            ),
            0xB0 => (CONTROLLER, controller_data(first, i32::from(second))),
            0xE0 => (
                PITCH_BEND,
                controller_data(
                    0,
                    (i32::from(first) | (i32::from(second) << 7)) - PITCH_BEND_MIDDLE,
                ),
            ),
            _ => return None,
        };
        Some(Self {
            kind,
            queue: QUEUE_DIRECT,
            data,
            ..Self::default()
        })
    }

    /// The MIDI message this carries; `None` when it carries none that moves a control.
    pub(super) fn midi_message(&self) -> Option<MidiMessageBytes> {
        let [first_word, number, value] = self.data;
        let [channel, note, velocity, _] = first_word.to_ne_bytes();
        let channel = channel & 0x0F;
        let seven_bits = |number: i32| u8::try_from(number & 0x7F).unwrap_or_default();
        let value = value.cast_signed();
        Some(match self.kind {
            NOTE_ON => [0x90 | channel, note, velocity],
            NOTE_OFF => [0x80 | channel, note, 0],
            CONTROLLER => [
                0xB0 | channel,
                u8::try_from(number).ok().filter(|number| *number < 128)?,
                seven_bits(value),
            ],
            PROGRAM_CHANGE => [0xC0 | channel, seven_bits(value), 0],
            PITCH_BEND => {
                let bend = value.saturating_add(PITCH_BEND_MIDDLE).clamp(0, 16_383);
                [0xE0 | channel, seven_bits(bend), seven_bits(bend >> 7)]
            }
            _ => return None,
        })
    }

    /// Whether the announce port says a client or a port came, went or changed.
    pub(super) fn tells_of_a_port(&self) -> bool {
        A_CLIENT_OR_PORT_CAME_WENT_OR_CHANGED.contains(&self.kind)
    }

    /// Whether the announce port says that `port`, or the client it is of, went.
    pub(super) fn tells_of_the_end_of(&self, port: SequencerAddress) -> bool {
        let [client, client_port, ..] = self.data[0].to_ne_bytes();
        match self.kind {
            A_CLIENT_WENT => client == port.client,
            A_PORT_WENT => (client, client_port) == (port.client, port.port),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    #[test]
    fn an_event_is_laid_out_as_alsa_lays_it_out() {
        assert_eq!(size_of::<SequencerEvent>(), 28);
        assert_eq!(offset_of!(SequencerEvent, queue), 3);
        assert_eq!(offset_of!(SequencerEvent, source), 12);
        assert_eq!(offset_of!(SequencerEvent, destination), 14);
        assert_eq!(offset_of!(SequencerEvent, data), 16);
    }

    #[test]
    fn an_event_carries_its_message_there_and_back() {
        for message in [
            [0x95, 36, 100],
            [0x90, 36, 0],
            [0xB3, 21, 64],
            [0xE8, 0, 0],
            [0xE8, 0, 64],
            [0xE8, 127, 127],
        ] {
            let event = SequencerEvent::carrying(message).unwrap();
            assert_eq!(event.midi_message(), Some(message));
        }
    }

    #[test]
    fn a_port_that_comes_or_goes_is_no_message() {
        let port_start = SequencerEvent {
            kind: 63,
            ..SequencerEvent::default()
        };
        assert!(port_start.tells_of_a_port());
        assert_eq!(port_start.midi_message(), None);
    }

    #[test]
    fn a_port_ends_with_itself_or_its_client() {
        let went = |kind, client, port| SequencerEvent {
            kind,
            data: [u32::from_ne_bytes([client, port, 0, 0]), 0, 0],
            ..SequencerEvent::default()
        };
        let pads = SequencerAddress {
            client: 24,
            port: 1,
        };
        assert!(went(A_PORT_WENT, 24, 1).tells_of_the_end_of(pads));
        assert!(went(A_CLIENT_WENT, 24, 0).tells_of_the_end_of(pads));
        assert!(!went(A_PORT_WENT, 24, 0).tells_of_the_end_of(pads));
        assert!(!went(A_CLIENT_WENT, 20, 0).tells_of_the_end_of(pads));
        assert!(!went(63, 24, 1).tells_of_the_end_of(pads));
    }
}
