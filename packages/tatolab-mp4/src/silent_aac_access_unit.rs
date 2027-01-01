// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Silence, as an AAC-LC access unit.

/// The access unit that decodes to silence in `channel_count` channels, or `None` for a layout
/// this holds none of.
pub fn silent_aac_access_unit(channel_count: u16) -> Option<&'static [u8]> {
    match channel_count {
        1 => Some(&[0x00, 0xC8, 0x00, 0x80, 0x23, 0x80]),
        2 => Some(&[0x21, 0x00, 0x49, 0x90, 0x02, 0x19, 0x00, 0x23, 0x80]),
        _ => None,
    }
}
