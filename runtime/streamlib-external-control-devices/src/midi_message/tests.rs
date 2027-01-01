// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn control(channel: u8, message: MidiControlMessageKind, number: Option<u8>) -> ExternalControl {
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
