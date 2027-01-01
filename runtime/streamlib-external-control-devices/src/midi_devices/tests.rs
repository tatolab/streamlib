// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_device_with_a_port_each_way_is_one_device() {
    let named =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
    let devices = the_devices_named(named(&["pads", "knobs"]), named(&["pads", "synth"]));
    let listed: Vec<(&str, bool, bool)> = devices
        .iter()
        .map(|device| (device.name.as_str(), device.sends, device.takes))
        .collect();
    assert_eq!(
        listed,
        [
            ("knobs", true, false),
            ("pads", true, true),
            ("synth", false, true)
        ]
    );
}
