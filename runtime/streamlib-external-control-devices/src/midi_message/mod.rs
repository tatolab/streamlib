// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The control a MIDI message moves, and the message that shows a position on a control.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, MidiControlMessageKind,
};

use crate::ExternalControlMove;

/// The bytes of one channel message: its status and two data bytes, the second 0 where the
/// message has one.
pub type MidiMessageBytes = [u8; 3];

const NOTE_OFF: u8 = 0x80;
const NOTE_ON: u8 = 0x90;
const CONTROL_CHANGE: u8 = 0xB0;
const PROGRAM_CHANGE: u8 = 0xC0;
const PITCH_BEND: u8 = 0xE0;

/// The first controller number that names a channel mode message, such as all notes off, and no
/// control.
const FIRST_CHANNEL_MODE_CONTROLLER: u8 = 120;

const HIGHEST_DATA_BYTE: f64 = 127.0;
const HIGHEST_PITCH_BEND: f64 = 16_383.0;

/// The control of `device` that `message` moves, and where to; `None` for a message of no control,
/// such as a clock tick, and for one cut short.
pub(crate) fn the_move_a_midi_message_makes(
    device: &str,
    message: &[u8],
) -> Option<ExternalControlMove> {
    let (&status, data) = message.split_first()?;
    let first = *data.first()?;
    let second = data.get(1).copied();
    let (kind, number, position) = match status & 0xF0 {
        NOTE_ON => (
            MidiControlMessageKind::Note,
            Some(first),
            f64::from(second?) / HIGHEST_DATA_BYTE,
        ),
        NOTE_OFF => (MidiControlMessageKind::Note, Some(first), 0.0),
        CONTROL_CHANGE if first < FIRST_CHANNEL_MODE_CONTROLLER => (
            MidiControlMessageKind::ControlChange,
            Some(first),
            f64::from(second?) / HIGHEST_DATA_BYTE,
        ),
        PROGRAM_CHANGE => (MidiControlMessageKind::ProgramChange, Some(first), 1.0),
        PITCH_BEND => (
            MidiControlMessageKind::PitchBend,
            None,
            f64::from(u16::from(first) | (u16::from(second?) << 7)) / HIGHEST_PITCH_BEND,
        ),
        _ => return None,
    };
    Some(ExternalControlMove {
        control: ExternalControl::Midi {
            device: Some(device.to_owned()),
            channel: (status & 0x0F) + 1,
            message: kind,
            number,
        },
        position,
        is_a_press_with_no_release: kind == MidiControlMessageKind::ProgramChange,
        source: None,
    })
}

/// The message that shows `position`, from 0 to 1, on `control`, as a motor fader or a lit pad
/// takes it; `None` for a control no message shows a position on.
pub fn the_midi_message_showing(
    control: &ExternalControl,
    position: f64,
) -> Option<MidiMessageBytes> {
    let ExternalControl::Midi {
        channel,
        message,
        number,
        ..
    } = control
    else {
        return None;
    };
    let channel = channel.checked_sub(1).filter(|channel| *channel < 16)?;
    let position = position.clamp(0.0, 1.0);
    let data_byte = the_nearest_whole_number(position * HIGHEST_DATA_BYTE);
    match message {
        MidiControlMessageKind::ControlChange => {
            Some([CONTROL_CHANGE | channel, (*number)?, data_byte])
        }
        MidiControlMessageKind::Note => Some([NOTE_ON | channel, (*number)?, data_byte]),
        MidiControlMessageKind::PitchBend => {
            let bend = the_nearest_pitch_bend(position);
            Some([
                PITCH_BEND | channel,
                the_low_seven_bits(bend),
                the_low_seven_bits(bend >> 7),
            ])
        }
        MidiControlMessageKind::ProgramChange => None,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a position from 0 to 1 times 127 rounds to 0 to 127"
)]
fn the_nearest_whole_number(scaled: f64) -> u8 {
    scaled.round() as u8
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a position from 0 to 1 times 16383 rounds to 0 to 16383"
)]
fn the_nearest_pitch_bend(position: f64) -> u16 {
    (position * HIGHEST_PITCH_BEND).round() as u16
}

fn the_low_seven_bits(number: u16) -> u8 {
    u8::try_from(number & 0x7F).unwrap_or_default()
}

#[cfg(test)]
mod tests;
