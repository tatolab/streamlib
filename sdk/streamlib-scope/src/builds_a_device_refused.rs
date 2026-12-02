// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A build of a computed value its device refused is built again by the worker on its own, a
//! second after the first refusal and twice as long after each refusal in a row, up to thirty
//! seconds, as the runtime makes anew a node its device refused; a write of a value it read
//! builds it at once, and a build that lands ends the waits.

use std::time::{Duration, Instant};

use crate::BuildFailure;

/// The wait before the first build again after a refusal.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// The longest the wait grows to, doubling after each refusal in a row.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// When a computed value its device refused is built again, and the wait after the next refusal.
pub(crate) struct BuiltAgainAfterItsDeviceRefused {
    next_wait: Duration,
    due: Option<Instant>,
}

impl Default for BuiltAgainAfterItsDeviceRefused {
    fn default() -> Self {
        Self {
            next_wait: FIRST_WAIT,
            due: None,
        }
    }
}

impl BuiltAgainAfterItsDeviceRefused {
    /// Record how a build went at `now`: a refusal by its device sets when it is built again and
    /// doubles the wait after it; any other end leaves it to be built again only on a write.
    pub(crate) fn after_a_build(&mut self, built: &Result<impl Sized, BuildFailure>, now: Instant) {
        match built {
            Err(BuildFailure::DeviceRefused(_)) => {
                self.due = Some(now + self.next_wait);
                self.next_wait = (self.next_wait * 2).min(LONGEST_WAIT);
            }
            Ok(_) => *self = Self::default(),
            Err(_) => self.due = None,
        }
    }

    /// Whether its wait has passed at `now`.
    pub(crate) fn is_due(&self, now: Instant) -> bool {
        self.due.is_some_and(|due| due <= now)
    }

    /// When it is built again, `None` unless its device refused its last build.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.due
    }
}
