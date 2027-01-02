// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
