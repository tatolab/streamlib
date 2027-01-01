// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2_pal_posix::posix;

/// More sockets than iceoryx2 has room for in one Windows process, were none given back.
const SOCKETS_OPENED_ONE_AFTER_ANOTHER: usize = 20_000;

/// Every listener and notifier opens one of these, so a runtime that opens and closes projects
/// for long opens any number of them.
#[test]
fn a_closed_datagram_socket_gives_its_descriptor_back() {
    for opened_before in 0..SOCKETS_OPENED_ONE_AFTER_ANOTHER {
        // SAFETY: the calls take no pointer, and the descriptor is this loop's own.
        let descriptor = unsafe { posix::socket(posix::AF_UNIX as i32, posix::SOCK_DGRAM, 0) };
        assert_ne!(descriptor, -1, "after {opened_before} sockets");
        // SAFETY: as above.
        assert_eq!(unsafe { posix::close(descriptor) }, 0);
    }
}
