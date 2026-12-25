// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One bounded wait for any of a few descriptors to turn readable: `poll` on Linux and macOS,
//! and a wait on their event objects on Windows.

use std::time::Duration;

use super::readable_wake_descriptor::RawWaitedDescriptor;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::readable_within;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::readable_within;

#[cfg(test)]
mod tests;

/// Which of the descriptors one wait covered it found readable, each named by its index there.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReadableDescriptorsFound {
    one_bit_per_index: u64,
}

impl ReadableDescriptorsFound {
    pub fn is_empty(self) -> bool {
        self.one_bit_per_index == 0
    }

    pub fn contains(self, index: usize) -> bool {
        index < MOST_DESCRIPTORS_ONE_WAIT_COVERS && self.one_bit_per_index & (1 << index) != 0
    }

    fn insert(&mut self, index: usize) {
        self.one_bit_per_index |= 1 << index;
    }
}

/// How many descriptors one wait may cover. Windows waits on 64 objects at most, one of which
/// is the timer that bounds the wait.
const MOST_DESCRIPTORS_ONE_WAIT_COVERS: usize = 63;

/// Wait up to `longest_wait` for any of `waited` to turn readable, and answer every one that is
/// then; none when the time passed. A signal ends the wait with
/// [`std::io::ErrorKind::Interrupted`] on Linux and macOS; on Windows a signal ends no wait.
///
/// Each descriptor must stay open until this returns.
pub fn wait_until_any_is_readable(
    waited: &[RawWaitedDescriptor],
    longest_wait: Duration,
) -> std::io::Result<ReadableDescriptorsFound> {
    if waited.len() > MOST_DESCRIPTORS_ONE_WAIT_COVERS {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "one wait covers at most {MOST_DESCRIPTORS_ONE_WAIT_COVERS} descriptors, not {}",
                waited.len()
            ),
        ));
    }
    readable_within(waited, longest_wait)
}
