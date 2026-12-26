// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every COM interface the engine uses needs of the process.

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoIncrementMTAUsage, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::PWSTR;

/// Keep the process's multithreaded apartment, which every thread that called no `CoInitialize` is
/// in, for as long as the process runs: the cookie that would end it is let go on purpose.
pub(crate) fn keep_the_multithreaded_apartment_for_the_process() -> windows::core::Result<()> {
    // SAFETY: no arguments.
    unsafe { CoIncrementMTAUsage() }.map(|_cookie| ())
}

/// This thread's own single-threaded apartment, left when this drops.
pub(crate) struct SingleThreadedApartmentOfThisThread {
    /// The thread that entered must be the one that leaves.
    _stays_on_its_thread: std::marker::PhantomData<*const ()>,
}

impl SingleThreadedApartmentOfThisThread {
    /// Refused on a thread already in the multithreaded apartment. Every interface made in it is to
    /// be let go before this drops.
    pub(crate) fn enter() -> windows::core::Result<Self> {
        // SAFETY: paired with the call in `drop`.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
        Ok(Self {
            _stays_on_its_thread: std::marker::PhantomData,
        })
    }
}

impl Drop for SingleThreadedApartmentOfThisThread {
    fn drop(&mut self) {
        // SAFETY: pairs the call in `enter`, on the same thread, as this is not `Send`.
        unsafe { CoUninitialize() };
    }
}

/// The text COM allocated, which this frees; `None` where it is not UTF-16.
///
/// # Safety
///
/// `allocated` must be a null-terminated string from COM's task allocator, freed by nothing else.
pub(crate) unsafe fn text_taken_from_com(allocated: PWSTR) -> Option<String> {
    // SAFETY: the caller's.
    unsafe {
        let text = allocated.to_string().ok();
        CoTaskMemFree(Some(allocated.as_ptr().cast()));
        text
    }
}
