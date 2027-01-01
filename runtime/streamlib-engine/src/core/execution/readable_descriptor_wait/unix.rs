// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::fd::RawFd;
use std::time::Duration;

use super::ReadableDescriptorsFound;

pub(super) fn readable_within(
    waited: &[RawFd],
    longest_wait: Duration,
) -> std::io::Result<ReadableDescriptorsFound> {
    let mut poll_descriptors: Vec<libc::pollfd> = waited
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    // Rounded up, so a wait shorter than `poll` counts never spins.
    let timeout_ms = libc::c_int::try_from(longest_wait.as_nanos().div_ceil(1_000_000))
        .unwrap_or(libc::c_int::MAX);
    // SAFETY: the array is exclusively borrowed for the call, and its length is its count.
    let ready_count = unsafe {
        libc::poll(
            poll_descriptors.as_mut_ptr(),
            poll_descriptors.len() as libc::nfds_t,
            timeout_ms,
        )
    };
    if ready_count < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut found = ReadableDescriptorsFound::default();
    for (index, descriptor) in poll_descriptors.iter().enumerate() {
        // A descriptor whose other end closed is readable too: a read of it answers that.
        if descriptor.revents != 0 {
            found.insert(index);
        }
    }
    Ok(found)
}
