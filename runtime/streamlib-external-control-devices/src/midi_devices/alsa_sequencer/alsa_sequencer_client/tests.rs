// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_port_is_named_after_its_client_once() {
    assert_eq!(
        the_name_of_a_port("nanoKONTROL2", "nanoKONTROL2 _ CTRL"),
        "nanoKONTROL2 _ CTRL"
    );
    assert_eq!(
        the_name_of_a_port("Launchpad X", "LPX MIDI"),
        "Launchpad X LPX MIDI"
    );
}

#[test]
fn a_machine_with_no_sequencer_says_why_or_lists_its_ports() {
    match AlsaSequencerClient::open() {
        Ok(client) => assert!(
            client
                .ports_of_devices()
                .iter()
                .all(|port| port.sends || port.takes)
        ),
        Err(unavailable) => assert!(unavailable.to_string().contains("ALSA"), "{unavailable}"),
    }
}
