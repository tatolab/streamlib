// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// The processor time the calling thread has spent, in nanoseconds.
#[cfg(unix)]
pub(super) fn processor_time_of_this_thread_ns() -> Option<u64> {
    nanoseconds_on_the_clock(libc::CLOCK_THREAD_CPUTIME_ID)
}

/// None: Windows counts a thread's processor time in steps of about 15.6 ms, longer than a run.
#[cfg(windows)]
pub(super) fn processor_time_of_this_thread_ns() -> Option<u64> {
    None
}

/// The time since the machine booted, its sleep included, in nanoseconds.
#[cfg(target_os = "linux")]
pub(super) fn time_since_boot_ns() -> Option<u64> {
    nanoseconds_on_the_clock(libc::CLOCK_BOOTTIME)
}

/// None: the platform has no clock of it that a recording ties its own to.
#[cfg(not(target_os = "linux"))]
pub(super) fn time_since_boot_ns() -> Option<u64> {
    None
}

#[cfg(unix)]
fn nanoseconds_on_the_clock(clock: libc::clockid_t) -> Option<u64> {
    let mut timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `timespec` is a valid stack slot for the call to write.
    let answered = unsafe { libc::clock_gettime(clock, &mut timespec) };
    (answered == 0).then(|| {
        std::time::Duration::new(timespec.tv_sec as u64, timespec.tv_nsec as u32).as_nanos() as u64
    })
}
