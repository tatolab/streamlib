// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn text(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

fn message(address: &str, type_tags: &str, arguments: &[&[u8]]) -> Vec<u8> {
    let mut bytes = text(address);
    bytes.extend(text(type_tags));
    bytes.extend(arguments.concat());
    bytes
}

fn bundle(elements: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"#bundle\0\0\0\0\0\0\0\0\x01".to_vec();
    for element in elements {
        bytes.extend(u32::try_from(element.len()).unwrap().to_be_bytes());
        bytes.extend(element);
    }
    bytes
}

fn moved(address: &str, argument: usize, position: f64) -> ExternalControlMove {
    ExternalControlMove {
        control: ExternalControl::Osc {
            address: address.to_owned(),
            argument,
        },
        position,
        is_a_press_with_no_release: false,
        source: None,
    }
}

#[test]
fn each_number_of_a_message_moves_a_control_of_its_own() {
    let packet = message(
        "/xy/pad",
        ",fsiT",
        &[
            &0.25_f32.to_be_bytes(),
            &text("name"),
            &100_i32.to_be_bytes(),
        ],
    );
    assert_eq!(
        the_moves_an_osc_packet_holds(&packet).unwrap(),
        [
            moved("/xy/pad", 0, 0.25),
            moved("/xy/pad", 2, 100.0),
            moved("/xy/pad", 3, 1.0)
        ]
    );
}

#[test]
fn a_message_with_no_number_is_a_press() {
    let pressed = [ExternalControlMove {
        is_a_press_with_no_release: true,
        source: None,
        ..moved("/go", 0, 1.0)
    }];
    for packet in [
        text("/go"),
        message("/go", ",", &[]),
        message("/go", ",s", &[&text("now")]),
    ] {
        assert_eq!(the_moves_an_osc_packet_holds(&packet).unwrap(), pressed);
    }
}

#[test]
fn a_bundle_moves_what_each_message_in_it_moves() {
    let packet = bundle(&[
        message("/a", ",f", &[&1.0_f32.to_be_bytes()]),
        bundle(&[message("/b", ",F", &[])]),
    ]);
    assert_eq!(
        the_moves_an_osc_packet_holds(&packet).unwrap(),
        [moved("/a", 0, 1.0), moved("/b", 0, 0.0)]
    );
}

#[test]
fn a_number_that_is_no_position_is_left_out() {
    let packet = message(
        "/a",
        ",ff",
        &[&f32::NAN.to_be_bytes(), &0.5_f32.to_be_bytes()],
    );
    assert_eq!(
        the_moves_an_osc_packet_holds(&packet).unwrap(),
        [moved("/a", 1, 0.5)]
    );
    let only_that = message("/a", ",f", &[&f32::NAN.to_be_bytes()]);
    assert_eq!(the_moves_an_osc_packet_holds(&only_that).unwrap(), []);
}

#[test]
fn a_packet_that_does_not_read_is_refused() {
    let nested_deeper_than_read = (0..1000).fold(text("/go"), |nested, _| {
        bundle(std::slice::from_ref(&nested))
    });
    for (packet, refused) in [
        (Vec::new(), OscPacketRefused::CutShort),
        (b"/no/zero".to_vec(), OscPacketRefused::CutShort),
        (text("no/slash"), OscPacketRefused::NotAnAddressOrTypeTags),
        (message("/a", ",f", &[]), OscPacketRefused::CutShort),
        (
            message("/a", ",b", &[&u32::MAX.to_be_bytes()]),
            OscPacketRefused::CutShort,
        ),
        (
            message("/a", ",q", &[]),
            OscPacketRefused::UnknownArgumentType,
        ),
        (nested_deeper_than_read, OscPacketRefused::BundlesTooDeep),
    ] {
        assert_eq!(the_moves_an_osc_packet_holds(&packet), Err(refused));
    }
}

#[test]
fn every_way_to_cut_a_packet_short_is_read_or_refused_without_a_panic() {
    let packet = bundle(&[message(
        "/a",
        ",fbs",
        &[
            &0.5_f32.to_be_bytes(),
            &3_u32.to_be_bytes(),
            &[1, 2, 3, 0],
            &text("end"),
        ],
    )]);
    for length in 0..packet.len() {
        for flipped in 0..length {
            let mut cut = packet.get(..length).unwrap().to_vec();
            cut[flipped] ^= 0xFF;
            drop(the_moves_an_osc_packet_holds(&cut));
        }
    }
}
