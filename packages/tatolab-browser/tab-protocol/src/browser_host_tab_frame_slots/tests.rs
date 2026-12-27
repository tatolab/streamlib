// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn what_the_host_writes_in_a_slot_the_node_reads() {
    let host_side = BrowserHostTabFrameSlots::create(3, 4, 2).unwrap();
    // SAFETY: no node holds any slot yet.
    unsafe { host_side.slot_for_writing(1).unwrap() }.fill(0x7F);
    let handed_over = shared_memory_handed_over_by(&host_side);
    let node_side = BrowserHostTabFrameSlots::map_handed_over(handed_over, 3, 4, 2).unwrap();
    // SAFETY: the host wrote slot 1 before handing it over.
    let slot = unsafe { node_side.slot(1).unwrap() };
    assert_eq!(slot.len(), 4 * 2 * 4);
    assert!(slot.iter().all(|byte| *byte == 0x7F));
    // SAFETY: as above.
    assert!(
        unsafe { node_side.slot(0).unwrap() }
            .iter()
            .all(|byte| *byte == 0)
    );
    assert!(unsafe { node_side.slot(3) }.is_none());
}

/// A slot a whole page long, since macOS rounds a shared memory object
/// up to its page size.
#[test]
fn slots_short_of_the_extent_are_refused() {
    let (width, height) = (128, 64);
    let host_side = BrowserHostTabFrameSlots::create(1, width, height).unwrap();
    let handed_over = shared_memory_handed_over_by(&host_side);
    let refusal = BrowserHostTabFrameSlots::map_handed_over(handed_over, 2, width, height)
        .err()
        .unwrap();
    assert!(refusal.to_string().contains("short of"), "{refusal}");
}

#[test]
fn an_empty_tab_is_refused() {
    assert!(BrowserHostTabFrameSlots::create(0, 1920, 1080).is_err());
}

#[cfg(unix)]
fn shared_memory_handed_over_by(host_side: &BrowserHostTabFrameSlots) -> SharedMemoryHandedOver {
    use std::os::fd::BorrowedFd;
    // SAFETY: `host_side` keeps the descriptor open for the length of the call.
    unsafe { BorrowedFd::borrow_raw(host_side.shared_memory_descriptor()) }
        .try_clone_to_owned()
        .unwrap()
}

#[cfg(windows)]
fn shared_memory_handed_over_by(host_side: &BrowserHostTabFrameSlots) -> SharedMemoryHandedOver {
    host_side.shared_memory_name().to_string()
}
