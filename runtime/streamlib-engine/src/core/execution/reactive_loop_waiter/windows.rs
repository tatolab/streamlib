// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The reactive loop's readiness queue on Windows: the event objects one wait covers.

use std::cell::RefCell;
use std::time::Duration;

use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, WaitForSingleObject};

use super::{ReactiveLoopFdRegistration, ReactiveLoopReadableRegistrations};
use crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor;

pub(super) struct ReactiveLoopReadinessQueue {
    watched: RefCell<Vec<(RawWaitedDescriptor, ReactiveLoopFdRegistration)>>,
}

impl ReactiveLoopReadinessQueue {
    pub(super) fn create() -> std::io::Result<Self> {
        Ok(Self {
            watched: RefCell::default(),
        })
    }

    /// Refused: a listener here is a socket iceoryx2 keeps to itself, which no wait covers.
    pub(super) fn register_input_listener(&self, _listener_fd: i32) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "waiting for a message another node sent is not supported on Windows yet",
        ))
    }

    pub(super) fn register_readable_fd(
        &self,
        watched: RawWaitedDescriptor,
        registration: ReactiveLoopFdRegistration,
    ) -> std::io::Result<()> {
        self.watched.borrow_mut().push((watched, registration));
        Ok(())
    }

    pub(super) fn wait_for_readable(
        &self,
        wait_bound: Duration,
    ) -> std::io::Result<ReactiveLoopReadableRegistrations> {
        const WAKE_ON_ANY_ONE: i32 = 0;

        let watched = self.watched.borrow();
        let handles: Vec<RawWaitedDescriptor> = watched.iter().map(|(handle, _)| *handle).collect();
        let timeout_ms = wait_bound.as_millis().min(i32::MAX as u128) as u32;
        // SAFETY: each handle's owner outlives the waiter, and the count is the array's length.
        let woken = unsafe {
            WaitForMultipleObjects(
                handles.len() as u32,
                handles.as_ptr(),
                WAKE_ON_ANY_ONE,
                timeout_ms,
            )
        };
        let mut readable = ReactiveLoopReadableRegistrations::default();
        match woken {
            WAIT_FAILED => return Err(std::io::Error::last_os_error()),
            WAIT_TIMEOUT => {}
            // The wait names only the first signaled, so each is asked in turn.
            _ => {
                for (handle, registration) in watched.iter() {
                    // SAFETY: as above.
                    if unsafe { WaitForSingleObject(*handle, 0) } == WAIT_OBJECT_0 {
                        readable.mark_readable(*registration);
                    }
                }
            }
        }
        Ok(readable)
    }
}
