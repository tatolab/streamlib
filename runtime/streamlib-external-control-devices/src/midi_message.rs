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
mod tests {
    use super::*;

    fn control(
        channel: u8,
        message: MidiControlMessageKind,
        number: Option<u8>,
    ) -> ExternalControl {
        ExternalControl::Midi {
            device: Some("pads".to_owned()),
            channel,
            message,
            number,
        }
    }

    fn the_move(message: &[u8]) -> Option<(ExternalControl, f64)> {
        the_move_a_midi_message_makes("pads", message).map(|heard| (heard.control, heard.position))
    }

    #[test]
    fn each_kind_of_control_is_named_with_where_it_is() {
        assert_eq!(
            the_move(&[0xB0, 21, 127]),
            Some((
                control(1, MidiControlMessageKind::ControlChange, Some(21)),
                1.0
            ))
        );
        assert_eq!(
            the_move(&[0x9F, 36, 127]),
            Some((control(16, MidiControlMessageKind::Note, Some(36)), 1.0))
        );
        assert_eq!(
            the_move(&[0xE2, 0x7F, 0x7F]),
            Some((control(3, MidiControlMessageKind::PitchBend, None), 1.0))
        );
        assert_eq!(
            the_move(&[0xC0, 5]),
            Some((
                control(1, MidiControlMessageKind::ProgramChange, Some(5)),
                1.0
            ))
        );
    }

    #[test]
    fn a_pad_let_go_is_at_0_whichever_way_its_device_says_it() {
        let released = Some((control(1, MidiControlMessageKind::Note, Some(36)), 0.0));
        assert_eq!(the_move(&[0x90, 36, 0]), released);
        assert_eq!(the_move(&[0x80, 36, 64]), released);
    }

    #[test]
    fn a_message_of_no_control_moves_nothing() {
        for message in [
            &[][..],
            &[0xF8],
            &[0xFE],
            &[0xB0, 21],
            &[0xB0, 123, 0],
            &[0xF0, 1, 2],
        ] {
            assert_eq!(the_move(message), None, "{message:?}");
        }
    }

    #[test]
    fn the_message_showing_a_position_moves_its_control_to_it() {
        for (shown_on, positions) in [
            (
                control(4, MidiControlMessageKind::ControlChange, Some(7)),
                127,
            ),
            (control(10, MidiControlMessageKind::Note, Some(40)), 127),
            (control(9, MidiControlMessageKind::PitchBend, None), 16_383),
        ] {
            for step in 0..=positions {
                let position = f64::from(step) / f64::from(positions);
                let message = the_midi_message_showing(&shown_on, position).unwrap();
                assert_eq!(the_move(&message), Some((shown_on.clone(), position)));
            }
        }
    }

    #[test]
    fn a_program_and_an_osc_address_show_no_position() {
        assert_eq!(
            the_midi_message_showing(
                &control(1, MidiControlMessageKind::ProgramChange, Some(1)),
                1.0
            ),
            None
        );
        assert_eq!(
            the_midi_message_showing(
                &ExternalControl::Osc {
                    address: "/fader".to_owned(),
                    argument: 0
                },
                1.0
            ),
            None
        );
    }
}
