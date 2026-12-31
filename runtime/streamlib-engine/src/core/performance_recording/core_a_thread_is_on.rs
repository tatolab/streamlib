// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::num::NonZeroU32;

/// The cores a run began and ended on, where the platform said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) struct CoresOfARun {
    pub(super) it_began_on: Option<u16>,
    pub(super) it_ended_on: Option<u16>,
}

/// The number of the processor core the calling thread is on, which it may leave at any moment;
/// `None` where the platform does not say.
#[cfg(target_os = "linux")]
pub(super) fn core_this_thread_is_on() -> Option<u16> {
    // SAFETY: takes nothing and answers a number, below 0 where it fails.
    u16::try_from(unsafe { libc::sched_getcpu() }).ok()
}

/// The number of the processor core the calling thread is on, which it may leave at any moment;
/// `None` where the platform does not say.
#[cfg(target_vendor = "apple")]
pub(super) fn core_this_thread_is_on() -> Option<u16> {
    let mut core = 0;
    // SAFETY: `core` is a valid stack slot for the call to write.
    let answered = unsafe { libc::pthread_cpu_number_np(&mut core) };
    (answered == 0).then(|| u16::try_from(core).ok()).flatten()
}

/// The number of the processor core the calling thread is on, which it may leave at any moment;
/// `None` where the platform does not say.
#[cfg(windows)]
pub(super) fn core_this_thread_is_on() -> Option<u16> {
    use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
    use windows_sys::Win32::System::Threading::GetCurrentProcessorNumberEx;

    const CORES_IN_A_GROUP: u16 = 64;
    let mut core = PROCESSOR_NUMBER {
        Group: 0,
        Number: 0,
        Reserved: 0,
    };
    // SAFETY: `core` is a valid stack slot for the call to write.
    unsafe { GetCurrentProcessorNumberEx(&mut core) };
    core.Group
        .checked_mul(CORES_IN_A_GROUP)?
        .checked_add(core.Number.into())
}

/// The kernel's number of the calling thread, by which another sees it on its core.
#[cfg(target_os = "linux")]
pub(crate) fn number_of_this_thread() -> Option<NonZeroU32> {
    thread_local! {
        static NUMBER: Option<NonZeroU32> =
            u32::try_from(crate::linux::rtkit::current_tid()).ok().and_then(NonZeroU32::new);
    }
    NUMBER.try_with(|number| *number).ok().flatten()
}

/// None: a thread is seen on its core on Linux alone.
#[cfg(not(target_os = "linux"))]
pub(crate) fn number_of_this_thread() -> Option<NonZeroU32> {
    None
}
