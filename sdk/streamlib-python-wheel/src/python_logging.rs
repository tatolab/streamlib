// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::OnceLock;
use std::time::Duration;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use streamlib::sdk::logging::{
    self as engine_logging, EngineLogRecordForTheParentProcess, HelperProcessEngineLogRecordRing,
};
use streamlib::sdk::media_clock::MediaClock;

use crate::python_bag_conversion::json_value_to_python_object;

/// The ring this helper's captured engine records queue in, waiting for the
/// thread that forwards them. Set once: one process holds one `tracing`
/// subscriber, so a second capture has nothing to install.
static THE_RING_THIS_HELPERS_ENGINE_LOG_RECORDS_QUEUE_IN: OnceLock<
    HelperProcessEngineLogRecordRing,
> = OnceLock::new();

#[pyfunction]
pub(crate) fn capture_this_helper_processes_engine_log_records(python: Python<'_>) -> PyResult<()> {
    let ring = python
        .detach(engine_logging::capture_this_helper_processes_engine_log_records)
        .map_err(|capture_failure| PyRuntimeError::new_err(capture_failure.to_string()))?;
    THE_RING_THIS_HELPERS_ENGINE_LOG_RECORDS_QUEUE_IN
        .set(ring)
        .map_err(|_| {
            PyRuntimeError::new_err("this process is already capturing the engine's log records")
        })
}

#[pyfunction]
pub(crate) fn drain_the_engine_log_records_this_helper_captured(
    python: Python<'_>,
    wait_seconds: f64,
) -> PyResult<(Py<PyList>, u64)> {
    let ring = THE_RING_THIS_HELPERS_ENGINE_LOG_RECORDS_QUEUE_IN
        .get()
        .ok_or_else(|| {
            PyRuntimeError::new_err(
                "this process is not capturing the engine's log records, so there are none to \
                 drain",
            )
        })?;
    // A wait that is not a duration — infinite, or past what `Duration` holds
    // — waits no time at all rather than panicking through the binding.
    let wait_for_the_first_record =
        Duration::try_from_secs_f64(wait_seconds).unwrap_or(Duration::ZERO);
    let drained = python.detach(|| ring.drain_waiting_at_most(wait_for_the_first_record));
    let records = PyList::empty(python);
    for record in drained.records {
        records.append(engine_log_record_as_python_mapping(python, record)?)?;
    }
    Ok((
        records.unbind(),
        drained.records_dropped_since_the_last_drain,
    ))
}

/// One captured record as the mapping the forwarding thread reads its columns
/// off.
fn engine_log_record_as_python_mapping<'py>(
    python: Python<'py>,
    record: EngineLogRecordForTheParentProcess,
) -> PyResult<Bound<'py, PyDict>> {
    let attrs = PyDict::new(python);
    for (key, value) in record.attrs.iter() {
        attrs.set_item(key, json_value_to_python_object(python, value)?)?;
    }
    let mapping = PyDict::new(python);
    mapping.set_item("level", record.level.as_str())?;
    mapping.set_item("target", record.target)?;
    mapping.set_item("message", record.message)?;
    mapping.set_item("pipeline_id", record.pipeline_id)?;
    mapping.set_item("node_run_id", record.node_run_id)?;
    mapping.set_item("rhi_op", record.rhi_op)?;
    mapping.set_item("attrs", attrs)?;
    mapping.set_item(
        "emitted_at_wall_clock_nanoseconds",
        record.emitted_at_wall_clock_nanoseconds,
    )?;
    mapping.set_item(
        "emitted_at_monotonic_nanoseconds",
        record.emitted_at_monotonic_nanoseconds,
    )?;
    Ok(mapping)
}

/// Current monotonic time in nanoseconds, on the engine's `MediaClock`.
///
/// `CLOCK_MONOTONIC` on Linux and `mach_absolute_time` on macOS, so a value is
/// comparable with every bag stamp the engine takes on this machine.
#[pyfunction]
pub(crate) fn monotonic_now_ns() -> u64 {
    monotonic_clock_now_ns()
}

/// [`MediaClock::now`] in nanoseconds, shared by the clock binding,
/// `MonotonicTimer`'s deadlines, and the project clock a helper reads.
pub(crate) fn monotonic_clock_now_ns() -> u64 {
    MediaClock::now().as_nanos() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two reads never go backwards — the monotonic contract.
    #[test]
    fn monotonic_clock_never_goes_backwards() {
        let first = monotonic_clock_now_ns();
        let second = monotonic_clock_now_ns();
        assert!(second >= first, "clock went backwards: {first} -> {second}");
    }

    /// The kernel clock the plan names for this platform, read without going
    /// through [`MediaClock`] so the domain check cannot agree with itself.
    #[cfg(unix)]
    fn platform_media_clock_read_directly_ns() -> u64 {
        #[cfg(target_os = "macos")]
        let clock_id = libc::CLOCK_UPTIME_RAW;
        #[cfg(not(target_os = "macos"))]
        let clock_id = libc::CLOCK_MONOTONIC;
        let mut timespec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `timespec` is a valid stack slot and the clock exists on
        // the platform it is selected for.
        unsafe { libc::clock_gettime(clock_id, &mut timespec) };
        timespec.tv_sec as u64 * 1_000_000_000 + timespec.tv_nsec as u64
    }

    #[cfg(windows)]
    fn platform_media_clock_read_directly_ns() -> u64 {
        use windows_sys::Win32::System::Performance::{
            QueryPerformanceCounter, QueryPerformanceFrequency,
        };
        let (mut ticks, mut ticks_per_second) = (0, 0);
        // SAFETY: both are valid stack slots, and neither call fails since Windows XP.
        unsafe {
            QueryPerformanceCounter(&mut ticks);
            QueryPerformanceFrequency(&mut ticks_per_second);
        }
        (ticks as u128 * 1_000_000_000 / ticks_per_second as u128) as u64
    }

    /// `CLOCK_MONOTONIC` on Linux, the performance counter on Windows, and on macOS
    /// `CLOCK_UPTIME_RAW`, which is `mach_absolute_time` in nanoseconds and stops across sleep.
    #[test]
    fn monotonic_clock_reads_the_kernel_clock_the_plan_names_for_this_platform() {
        let before = platform_media_clock_read_directly_ns();
        let binding = monotonic_clock_now_ns();
        let after = platform_media_clock_read_directly_ns();
        // `mach_absolute_time` ticks are coarser than a nanosecond, and the
        // kernel and `MediaClock` round a tick to nanoseconds separately.
        const TICK_ROUNDING_SLACK_NS: u64 = 1_000;
        assert!(
            before.saturating_sub(TICK_ROUNDING_SLACK_NS) <= binding
                && binding <= after + TICK_ROUNDING_SLACK_NS,
            "the wheel's clock ({binding}) fell outside the kernel bracket [{before}, {after}]"
        );
    }

    /// A wheel stamp and an engine stamp taken back to back are one clock.
    #[test]
    fn a_wheel_stamp_and_an_engine_stamp_taken_back_to_back_differ_by_microseconds() {
        let engine_before = MediaClock::now().as_nanos() as u64;
        let wheel = monotonic_clock_now_ns();
        let engine_after = MediaClock::now().as_nanos() as u64;
        assert!(
            engine_before <= wheel && wheel <= engine_after,
            "wheel stamp {wheel} fell outside engine bracket [{engine_before}, {engine_after}]"
        );
        assert!(
            engine_after - engine_before < 1_000_000,
            "back-to-back reads spanned {}ns",
            engine_after - engine_before
        );
    }
}
