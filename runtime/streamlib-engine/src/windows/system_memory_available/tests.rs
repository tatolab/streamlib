// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::read_the_system_memory_available_bytes;

#[test]
fn a_running_machine_has_memory_available() {
    assert!(read_the_system_memory_available_bytes().expect("Windows reports its memory") > 0);
}
