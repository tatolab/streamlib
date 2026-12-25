// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wake as a Windows event that stays signaled until it is reset.

use std::os::windows::io::{AsHandle as _, BorrowedHandle};

use streamlib_runtime_client_contract::windows_event::{
    create_an_event_signaled_until_reset, reset_the_event, signal_the_event,
};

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
        Ok(Self {
            event: create_an_event_signaled_until_reset()?,
        })
    }

    pub(crate) fn make_readable(&self) -> std::io::Result<()> {
        signal_the_event(&self.event)
    }

    /// Leave the event not signaled until the next [`Self::make_readable`].
    pub(crate) fn drain(&self) {
        // An event this owns is always open to be reset.
        let _ = reset_the_event(&self.event);
    }

    /// The event to wait on, borrowed for as long as `self` lives.
    pub(crate) fn readable_end(&self) -> BorrowedHandle<'_> {
        self.event.as_handle()
    }

    pub(crate) fn try_clone_readable_end(&self) -> std::io::Result<OwnedWaitedDescriptor> {
        self.event.try_clone()
    }
}
