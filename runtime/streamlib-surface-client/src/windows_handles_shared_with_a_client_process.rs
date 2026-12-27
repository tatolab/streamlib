// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The handles a service shares with the client at the other end of its named pipe: a value on the
//! pipe is always the client's, and the service, which alone opens the other process, duplicates it
//! out of the client or into it.

use std::os::windows::io::{
    AsRawHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle, RawHandle,
};

use streamlib_runtime_client_contract::windows_named_pipe_stream::NamedPipeStream;
use streamlib_runtime_client_contract::windows_process::open_the_process;
use windows_sys::Win32::Foundation::{
    DUPLICATE_CLOSE_SOURCE, DUPLICATE_SAME_ACCESS, DuplicateHandle,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, PROCESS_DUP_HANDLE};

/// A handle's value in the client's process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandleValueInTheClient(u64);

impl HandleValueInTheClient {
    /// How many bytes a value takes in a message.
    pub const BYTES: usize = size_of::<u64>();

    /// The value a message carries.
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// The value as a message carries it.
    pub const fn to_bits(self) -> u64 {
        self.0
    }

    /// The value of `handle`, open in this process or, once duplicated there, in the client.
    pub fn of(handle: RawHandle) -> Self {
        Self(handle.expose_provenance() as u64)
    }

    /// The handle this names in the process it is a value of.
    pub fn as_raw_handle(self) -> RawHandle {
        std::ptr::with_exposed_provenance_mut(self.0 as usize)
    }

    /// Whether this names no handle but, as Windows reads it, the process or thread that uses it:
    /// `GetCurrentProcess` is -1 and the last of its kind, `GetCurrentThreadEffectiveToken`, -6.
    fn is_a_pseudo_handle(self) -> bool {
        (-6..=-1).contains(&self.0.cast_signed())
    }
}

/// The client's process, as the service shares handles with it.
pub struct ClientProcessHandlesAreSharedWith {
    process_id: Option<u32>,
    /// Open for duplicating handles alone, or why Windows would not open it, as for a client run as
    /// administrator beside a service that is not.
    client_process: Result<OwnedHandle, String>,
}

impl ClientProcessHandlesAreSharedWith {
    /// The process at the client's end of `stream`, whose server this is.
    pub fn at_the_other_end_of(stream: &NamedPipeStream) -> Self {
        let process_id = stream.process_id_of_the_client();
        let client_process = process_id
            .as_ref()
            .map_err(|failure| format!("the client's process is not known: {failure}"))
            .and_then(|&process_id| {
                open_the_process(process_id, PROCESS_DUP_HANDLE).map_err(|failure| {
                    format!("the client's process {process_id} did not open: {failure}")
                })
            });
        Self {
            process_id: process_id.ok(),
            client_process,
        }
    }

    /// The client's process id, `None` where the system would not name it.
    pub fn process_id(&self) -> Option<u32> {
        self.process_id
    }

    /// A handle of this process, to what `value` names in the client.
    pub fn duplicate_out_of_the_client(
        &self,
        value: HandleValueInTheClient,
    ) -> Result<OwnedHandle, String> {
        if value.is_a_pseudo_handle() {
            return Err("the client sent the value of a pseudo-handle".into());
        }
        let client_process = self.client_process.as_ref().map_err(String::clone)?;
        // SAFETY: both process handles are open, and Windows refuses a value that names no handle
        // of the client.
        let duplicate = unsafe {
            duplicate_a_handle_between_processes(
                client_process.as_raw_handle(),
                value.as_raw_handle(),
                GetCurrentProcess(),
            )
        }
        .map_err(|failure| failure.to_string())?;
        // SAFETY: the call above just opened this handle here and nothing else holds it.
        Ok(unsafe { OwnedHandle::from_raw_handle(duplicate) })
    }

    /// Open each of `handles` in the client, and have `send` tell it their values. The client owns
    /// them once it has read the whole of what `send` wrote, and must close none before. Each is
    /// closed there again where one does not open or `send` fails.
    pub fn open_each_in_the_client_and<'handle, SendFailure>(
        &self,
        handles: impl IntoIterator<Item = BorrowedHandle<'handle>>,
        send: impl FnOnce(&[HandleValueInTheClient]) -> Result<(), SendFailure>,
    ) -> Result<(), HandlesNotSharedWithTheClient<SendFailure>> {
        let mut opened_in_the_client = Vec::new();
        let sent = handles
            .into_iter()
            .try_for_each(|handle| {
                opened_in_the_client.push(self.duplicate_into_the_client(handle)?);
                Ok(())
            })
            .map_err(HandlesNotSharedWithTheClient::OneDidNotOpen)
            .and_then(|()| {
                send(&opened_in_the_client).map_err(HandlesNotSharedWithTheClient::NotSent)
            });
        if sent.is_err() {
            self.close_each_in_the_client(opened_in_the_client);
        }
        sent
    }

    /// A handle opened in the client, its to close, to what `handle` names here.
    fn duplicate_into_the_client(
        &self,
        handle: BorrowedHandle<'_>,
    ) -> Result<HandleValueInTheClient, String> {
        let client_process = self.client_process.as_ref().map_err(String::clone)?;
        // SAFETY: both process handles and `handle` are open.
        unsafe {
            duplicate_a_handle_between_processes(
                GetCurrentProcess(),
                handle.as_raw_handle(),
                client_process.as_raw_handle(),
            )
        }
        .map(HandleValueInTheClient::of)
        .map_err(|failure| failure.to_string())
    }

    /// Close handles opened in the client for a message it did not get whole.
    fn close_each_in_the_client(&self, opened_in_the_client: Vec<HandleValueInTheClient>) {
        let Ok(client_process) = &self.client_process else {
            return;
        };
        for value in opened_in_the_client {
            // SAFETY: this service opened the handle in the client, which owns a message's handles
            // only once it has read the whole message, and it cannot have. It is refused only where
            // the client is gone, its handles with it.
            unsafe {
                DuplicateHandle(
                    client_process.as_raw_handle(),
                    value.as_raw_handle(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                    0,
                    DUPLICATE_CLOSE_SOURCE,
                );
            }
        }
    }
}

/// Why the client was sent no handles.
#[derive(Debug)]
pub enum HandlesNotSharedWithTheClient<SendFailure = std::io::Error> {
    /// One did not open in the client's process, so nothing was sent.
    OneDidNotOpen(String),
    /// The client did not take the message.
    NotSent(SendFailure),
}

/// A new handle in `target_process`, its to close, to what `handle` names in `source_process`.
///
/// # Safety
///
/// Both processes are open for duplicating handles, and `handle` is a value of `source_process`.
unsafe fn duplicate_a_handle_between_processes(
    source_process: RawHandle,
    handle: RawHandle,
    target_process: RawHandle,
) -> std::io::Result<RawHandle> {
    let mut duplicate: RawHandle = std::ptr::null_mut();
    // SAFETY: the caller's; the out-pointer is to a live local.
    let duplicated = unsafe {
        DuplicateHandle(
            source_process,
            handle,
            target_process,
            &mut duplicate,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if duplicated == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(duplicate)
}
