// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use parking_lot::Mutex;
use pyo3::prelude::*;
use streamlib::sdk::execution::readable_descriptor_wait::wait_until_any_is_readable;

use super::PythonMonotonicTimer;
use super::monotonic_timer_absolute_deadline_grid::MonotonicTimerAbsoluteDeadlineGrid;
use crate::python_logging::monotonic_clock_now_ns;

/// Starts a [`PythonMonotonicTimer`]'s schedule, its first deadline one interval from now.
pub(super) fn open_python_monotonic_timer(interval_ns: i64) -> PyResult<PythonMonotonicTimer> {
    Ok(PythonMonotonicTimer {
        timer_interval_ns: interval_ns,
        absolute_deadline_grid: Mutex::new(Some(MonotonicTimerAbsoluteDeadlineGrid {
            first_deadline_ns: monotonic_clock_now_ns().saturating_add(interval_ns as u64),
            interval_ns: interval_ns as u64,
            deadlines_reported_count: 0,
        })),
    })
}

/// Waits up to `timeout_ms` for the next deadline, then counts what passed, as
/// `PythonMonotonicTimer::wait` reports it.
pub(super) fn wait_on_python_monotonic_timer(
    timer: &PythonMonotonicTimer,
    python: Python<'_>,
    timeout_ms: u64,
) -> i64 {
    let expirations_by_now = || {
        let now_ns = monotonic_clock_now_ns();
        let mut absolute_deadline_grid = timer.absolute_deadline_grid.lock();
        let (expiration_count, next_deadline_ns) =
            absolute_deadline_grid.as_mut()?.take_expirations_at(now_ns);
        Some((
            expiration_count.min(i64::MAX as u64) as i64,
            Duration::from_nanos(next_deadline_ns.saturating_sub(now_ns)),
        ))
    };
    let until_the_next_deadline = match expirations_by_now() {
        None => return -1,
        Some((0, until_the_next_deadline)) => until_the_next_deadline,
        Some((expiration_count, _)) => return expiration_count,
    };
    let longest_wait = until_the_next_deadline.min(Duration::from_millis(timeout_ms));
    // Not held through the wait: a close() racing it must not block behind the timeout.
    if python
        .detach(|| wait_until_any_is_readable(&[], longest_wait))
        .is_err()
    {
        return -1;
    }
    expirations_by_now().map_or(-1, |(expiration_count, _)| expiration_count)
}

/// Ends the timer's schedule, once.
pub(super) fn close_python_monotonic_timer(timer: &PythonMonotonicTimer) {
    *timer.absolute_deadline_grid.lock() = None;
}
