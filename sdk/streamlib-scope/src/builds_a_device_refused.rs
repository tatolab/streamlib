// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A build of a computed value its device refused, or a value its device ended, is built again by
//! the worker on its own, a second after the first refusal and twice as long after each refusal in
//! a row, up to thirty seconds, with the [`DoublingWait`] the runtime makes anew a node its device
//! refused with; a write of a value it read builds it at once, and a build that ends any other way
//! ends the waits.

use std::time::Instant;

use crate::{BuildFailure, DoublingWait};

/// When a computed value its device refused is built again, and the wait after the next refusal.
#[derive(Default)]
pub(crate) struct BuiltAgainAfterItsDeviceRefused {
    wait: DoublingWait,
    due: Option<Instant>,
}

impl BuiltAgainAfterItsDeviceRefused {
    /// Record how a build went at `now`: a refusal by its device sets when it is built again and
    /// doubles the wait after it; any other end leaves it to be built again only on a write, and
    /// the next refusal waits the first wait again.
    pub(crate) fn after_a_build(&mut self, built: &Result<impl Sized, BuildFailure>, now: Instant) {
        match built {
            Err(BuildFailure::DeviceRefused(_)) => self.after_its_device_refused(now),
            _ => *self = Self::default(),
        }
    }

    /// Record that its device refused it at `now`, at a build or by ending the value it built:
    /// it is built again after the wait, and the wait after it doubles.
    pub(crate) fn after_its_device_refused(&mut self, now: Instant) {
        self.due = Some(now + self.wait.take());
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
