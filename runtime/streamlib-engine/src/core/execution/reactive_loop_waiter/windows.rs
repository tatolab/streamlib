// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The reactive loop's readiness queue on Windows: the event objects one wait covers.

use std::cell::RefCell;
use std::os::windows::io::{AsRawHandle as _, BorrowedHandle, OwnedHandle};
use std::time::Duration;

use super::{ReactiveLoopFdRegistration, ReactiveLoopReadableRegistrations};
use crate::core::execution::readable_descriptor_wait::wait_until_any_is_readable;
use crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor;

pub(super) struct ReactiveLoopReadinessQueue {
    /// Handles of the queue's own, so a listener dropped before the loop comes round again
    /// leaves the queue no handle another object may have been given since.
    watched: RefCell<Vec<(OwnedHandle, ReactiveLoopFdRegistration)>>,
}

impl ReactiveLoopReadinessQueue {
    pub(super) fn create() -> std::io::Result<Self> {
        Ok(Self {
            watched: RefCell::default(),
        })
    }

    pub(super) fn register_readable_fd(
        &self,
        watched: RawWaitedDescriptor,
        registration: ReactiveLoopFdRegistration,
    ) -> std::io::Result<()> {
        // SAFETY: the handle's owner keeps it open while it is registered.
        let watched = unsafe { BorrowedHandle::borrow_raw(watched) }.try_clone_to_owned()?;
        self.watched.borrow_mut().push((watched, registration));
        Ok(())
    }

    pub(super) fn wait_for_readable(
        &self,
        wait_bound: Duration,
    ) -> std::io::Result<ReactiveLoopReadableRegistrations> {
        let watched = self.watched.borrow();
        let handles: Vec<RawWaitedDescriptor> = watched
            .iter()
            .map(|(handle, _)| handle.as_raw_handle())
            .collect();
        let found = wait_until_any_is_readable(&handles, wait_bound)?;
        let mut readable = ReactiveLoopReadableRegistrations::default();
        for (index, (_, registration)) in watched.iter().enumerate() {
            if found.contains(index) {
                readable.mark_readable(*registration);
            }
        }
        Ok(readable)
    }
}
