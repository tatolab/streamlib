// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::bytes_read_from_mapped_memory::bytes_read_from_mapped_memory;

/// Every byte is read, and none beside them, wherever the bytes start and however many they are.
#[test]
fn every_byte_is_read_wherever_they_start() {
    let held: Vec<u8> = (0..1024u32).map(|at| (at * 7 % 251) as u8).collect();
    for start in 0..70 {
        for count in (0..200).chain([500, 640, 954]) {
            // SAFETY: `held` holds `start + count` bytes.
            let read = unsafe { bytes_read_from_mapped_memory(held.as_ptr().add(start), count) };
            assert_eq!(read, held[start..start + count], "{count} from {start}");
        }
    }
}
