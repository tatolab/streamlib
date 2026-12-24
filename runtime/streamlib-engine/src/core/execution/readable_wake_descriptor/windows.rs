// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wake as a Windows event that stays signaled until it is reset.

use std::os::windows::io::{AsHandle as _, AsRawHandle as _, BorrowedHandle, FromRawHandle as _};

use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

/// What a scheduling loop waits on, owned: the handle of an object a thread can wait for.
pub(crate) type OwnedWaitedDescriptor = std::os::windows::io::OwnedHandle;
/// What a scheduling loop waits on, by the handle the system names it by.
pub type RawWaitedDescriptor = std::os::windows::io::RawHandle;

/// The handle the system names `waited` by, valid for as long as its owner lives.
pub(crate) fn raw_waited_descriptor_of(
    waited: &impl std::os::windows::io::AsRawHandle,
) -> RawWaitedDescriptor {
    waited.as_raw_handle()
}

pub(crate) struct ReadableWakeDescriptor {
    event: OwnedWaitedDescriptor,
}

impl ReadableWakeDescriptor {
    pub(crate) fn create() -> std::io::Result<Self> {
        const STAYS_SIGNALED_UNTIL_RESET: i32 = 1;
        const NOT_SIGNALED_AT_FIRST: i32 = 0;
        // SAFETY: null attributes and a null name are allowed: the event is unnamed and no
        // child inherits it. The handle returned is checked below.
        let event = unsafe {
            CreateEventW(
                std::ptr::null(),
                STAYS_SIGNALED_UNTIL_RESET,
                NOT_SIGNALED_AT_FIRST,
                std::ptr::null(),
            )
        };
        if event.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the handle was just made, and nothing else owns it.
        Ok(Self {
            event: unsafe { OwnedWaitedDescriptor::from_raw_handle(event) },
        })
    }

    pub(crate) fn make_readable(&self) -> std::io::Result<()> {
        // SAFETY: the event is owned by Self for the duration of this call.
        if unsafe { SetEvent(self.event.as_raw_handle()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    /// Leave the event not signaled until the next [`Self::make_readable`].
    pub(crate) fn drain(&self) {
        // SAFETY: the event is owned by Self for the duration of this call.
        unsafe { ResetEvent(self.event.as_raw_handle()) };
    }

    /// The event to wait on, borrowed for as long as `self` lives.
    pub(crate) fn readable_end(&self) -> BorrowedHandle<'_> {
        self.event.as_handle()
    }

    pub(crate) fn try_clone_readable_end(&self) -> std::io::Result<OwnedWaitedDescriptor> {
        self.event.try_clone()
    }
}
