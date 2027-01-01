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

/// The processor time Windows has counted of the calling thread, in nanoseconds: in steps of about
/// 15.6 ms, so it tells of a second and not of a run.
#[cfg(windows)]
pub(crate) fn processor_time_this_thread_was_counted_ns() -> Option<u64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

    const NANOSECONDS_IN_A_FILETIME_STEP: u64 = 100;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut in_the_kernel, mut in_its_program) = (zero, zero, zero, zero);
    // SAFETY: each is a valid stack slot for the call to write, and the handle names this thread.
    let answered = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut in_the_kernel,
            &mut in_its_program,
        )
    };
    let steps =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (answered != 0)
        .then(|| (steps(in_the_kernel) + steps(in_its_program)) * NANOSECONDS_IN_A_FILETIME_STEP)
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
