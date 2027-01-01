// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the time between a project's pictures is read against: how long its clock's tick is, and
//! when its time was held.

use std::collections::VecDeque;

use super::{
    ProjectClock, a_published_clock_runs_behind_the_step_barrier, beat_of_a_published_clock,
    pace_of_a_published_clocks_steps,
};

/// How many of the last stretches a clock keeps: more than a person holds a project in a minute.
const STRETCHES_KEPT: usize = 64;

/// One stretch a project's time was held, on the machine's monotonic clock.
#[derive(Debug, Clone, Copy)]
struct StretchHeld {
    from_ns: i64,
    /// `None` while it is still held.
    until_ns: Option<i64>,
}

/// The last stretches a project's time was held, the oldest first.
#[derive(Debug, Default)]
pub(super) struct StretchesHeld(VecDeque<StretchHeld>);

impl StretchesHeld {
    pub(super) fn begin(&mut self, from_ns: i64) {
        if self.0.len() == STRETCHES_KEPT {
            self.0.pop_front();
        }
        self.0.push_back(StretchHeld {
            from_ns,
            until_ns: None,
        });
    }

    pub(super) fn end(&mut self, until_ns: i64) {
        if let Some(stretch) = self.0.back_mut() {
            stretch.until_ns.get_or_insert(until_ns);
        }
    }
}

impl ProjectClock {
    /// How much of the machine's time passes between two of its ticks, in nanoseconds; `None` for
    /// steps that open as fast as they are done, or faster than real time.
    pub(crate) fn machine_ns_between_ticks(&self) -> Option<f64> {
        let published = self.published();
        if a_published_clock_runs_behind_the_step_barrier(&published) {
            return pace_of_a_published_clocks_steps(&published)
                .filter(|pace| *pace > 0.0 && *pace <= 1.0)
                .map(|pace| published.step_ns as f64 / pace);
        }
        let scale = f64::from_bits(published.scale_f64_bits);
        (scale > 0.0)
            .then(|| beat_of_a_published_clock(&published).period_ns_rounded() as f64 / scale)
    }

    /// Whether the project's time was held at `machine_ns`, lately.
    pub(crate) fn was_held_at(&self, machine_ns: i64) -> bool {
        self.stretches_held.lock().0.iter().any(|stretch| {
            stretch.from_ns <= machine_ns
                && stretch
                    .until_ns
                    .is_none_or(|until_ns| machine_ns < until_ns)
        })
    }
}
