// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a thread waits on for an iceoryx2 listener's next notification beside its other
//! descriptors: the listener's own socket on Linux and macOS, and on Windows an event its
//! socket signals.

use iceoryx2::port::listener::{Listener, ListenerWaitError};
use iceoryx2::prelude::*;

use crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor;

/// A listener and what a thread waits on for it, which stays readable while a notification
/// waits to be taken.
pub(crate) struct ListenerAThreadCanWaitOn {
    listener: Listener<ipc_threadsafe::Service>,
    #[cfg(windows)]
    a_notification_arrived:
        crate::core::execution::readable_wake_descriptor::ReadableWakeDescriptor,
}

impl ListenerAThreadCanWaitOn {
    #[cfg(unix)]
    pub(crate) fn new(listener: Listener<ipc_threadsafe::Service>) -> std::io::Result<Self> {
        Ok(Self { listener })
    }

    /// The listener's socket signals the event for as long as the listener lives.
    #[cfg(windows)]
    pub(crate) fn new(listener: Listener<ipc_threadsafe::Service>) -> std::io::Result<Self> {
        use iceoryx2_pal_posix::posix;
        use windows_sys::Win32::Networking::WinSock::{FD_READ, WSAEventSelect, WSAGetLastError};

        use crate::core::execution::readable_wake_descriptor::{
            ReadableWakeDescriptor, raw_waited_descriptor_of,
        };

        let a_notification_arrived = ReadableWakeDescriptor::create()?;
        let mut sockets = posix::fd_set {
            fd_count: 0,
            fd_array: [0; 64],
        };
        // iceoryx2 names its sockets by an index into a table of its own, and putting one in a
        // `select` set is what its public API reads the socket out of the table for.
        // SAFETY: the listener owns the descriptor, and the set is exclusively borrowed.
        unsafe { posix::FD_SET(listener.file_descriptor().native_handle(), &mut sockets) };
        if sockets.fd_count != 1 {
            return Err(std::io::Error::other("an iceoryx2 listener has no socket"));
        }
        // SAFETY: both the socket and the event are open.
        let refused = unsafe {
            WSAEventSelect(
                sockets.fd_array[0],
                raw_waited_descriptor_of(&a_notification_arrived.readable_end()) as isize,
                FD_READ as i32,
            )
        };
        if refused != 0 {
            // SAFETY: the call reads this thread's last socket error.
            return Err(std::io::Error::from_raw_os_error(unsafe {
                WSAGetLastError()
            }));
        }
        Ok(Self {
            listener,
            a_notification_arrived,
        })
    }

    /// Valid for as long as `self` lives.
    pub(crate) fn waited_descriptor(&self) -> RawWaitedDescriptor {
        #[cfg(unix)]
        // SAFETY: the descriptor is the listener's own, which `self` holds.
        unsafe {
            self.listener.file_descriptor().native_handle()
        }
        #[cfg(windows)]
        crate::core::execution::readable_wake_descriptor::raw_waited_descriptor_of(
            &self.a_notification_arrived.readable_end(),
        )
    }

    /// Take every notification so far, so the descriptor waits for the next.
    pub(crate) fn take_every_notification(&self) -> Result<(), ListenerWaitError> {
        // Reset before the socket is read: the socket signals the event again for what it still
        // holds after a read, and for what arrives later.
        #[cfg(windows)]
        self.a_notification_arrived.drain();
        self.listener.try_wait(|_notification| {}).map(drop)
    }
}
