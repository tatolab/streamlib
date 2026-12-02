// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one doubling wait the runtime retries a cause outside the graph with: a child process, a
//! link an end refused, a failed node and a build its device refused alike.

use std::time::Duration;

/// The first wait, before the first try again.
pub const FIRST_DOUBLING_WAIT: Duration = Duration::from_secs(1);

/// The longest the wait grows to, doubling each time it is taken.
pub const LONGEST_DOUBLING_WAIT: Duration = Duration::from_secs(30);

/// A wait that starts at [`FIRST_DOUBLING_WAIT`] and doubles each time it is taken, up to
/// [`LONGEST_DOUBLING_WAIT`].
#[derive(Debug, Clone)]
pub struct DoublingWait {
    next: Duration,
}

impl Default for DoublingWait {
    fn default() -> Self {
        Self::new()
    }
}

impl DoublingWait {
    /// A wait not taken yet, so the first taken is the first wait.
    pub fn new() -> Self {
        Self {
            next: FIRST_DOUBLING_WAIT,
        }
    }

    /// The wait to take now, doubling the one after it.
    pub fn take(&mut self) -> Duration {
        let wait = self.next;
        self.next = (wait * 2).min(LONGEST_DOUBLING_WAIT);
        wait
    }
}
