// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A build of a computed value its device refused, or a value its device or the runtime ended, is
//! built again by the worker on its own, a second after the first refusal and twice as long after
//! each refusal in a row, up to thirty seconds, with the [`DoublingWait`] the runtime makes anew a
//! node its device refused with; a write of a value it read builds it at once, and a build that
//! ends any other way ends the waits. A value ended before it has served for the longest wait
//! counts as a refusal in a row, so a device that opens and stops at once is not opened again
//! every second.

use std::time::Instant;

use crate::{BuildFailure, DoublingWait, LONGEST_DOUBLING_WAIT};

/// When a computed value a failure from outside the graph ended is built again, and the wait
/// after the next such failure.
#[derive(Default)]
pub(crate) struct BuiltAgainAfterAFailureOutsideTheGraph {
    wait: DoublingWait,
    due: Option<Instant>,
    /// When the value it holds was built, while one is.
    built_at: Option<Instant>,
}

impl BuiltAgainAfterAFailureOutsideTheGraph {
    /// Record how a build went at `now`: a refusal by its device sets when it is built again and
    /// doubles the wait after it; a value built is built again only on a write or once its device
    /// ends it; any other end leaves it to be built again only on a write, and the next refusal
    /// waits the first wait again.
    pub(crate) fn after_a_build(&mut self, built: &Result<impl Sized, BuildFailure>, now: Instant) {
        match built {
            Err(BuildFailure::DeviceRefused(_)) => self.after_a_failure_outside_the_graph(now),
            Ok(_) => {
                self.due = None;
                self.built_at = Some(now);
            }
            Err(_) => *self = Self::default(),
        }
    }

    /// Record a failure from outside the graph at `now`: its device refused it, at a build or by
    /// ending the value it built, or the runtime ended the device stream the value held. It is
    /// built again after the wait, and the wait after it doubles. A value that served for the
    /// longest wait before it was ended waits the first wait again.
    pub(crate) fn after_a_failure_outside_the_graph(&mut self, now: Instant) {
        let served_for_the_longest_wait = self.built_at.take().is_some_and(|built_at| {
            now.saturating_duration_since(built_at) >= LONGEST_DOUBLING_WAIT
        });
        if served_for_the_longest_wait {
            self.wait = DoublingWait::new();
        }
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

#[cfg(test)]
mod tests;
