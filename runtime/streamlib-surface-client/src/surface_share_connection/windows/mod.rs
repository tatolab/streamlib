// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface-share connection over a named pipe.
//!
//! A message is a big-endian `u32` count of JSON bytes, a big-endian `u32` count of handles, each
//! handle as a big-endian `u64`, then the JSON. A handle on the wire is always the client's: the
//! service, which alone opens the other process, duplicates a request's handles out of the client
//! and a reply's handles into it. A client therefore keeps the handles it sent open until the
//! reply, and owns those it reads.

use std::borrow::Borrow;
use std::io::{Read as _, Write as _};
use std::os::windows::io::{
    AsHandle as _, AsRawHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle, RawHandle,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

use streamlib_runtime_client_contract::windows_named_pipe::NamedPipeInstance;
use streamlib_runtime_client_contract::windows_named_pipe_stream::NamedPipeStream;
use windows_sys::Win32::Foundation::{
    DUPLICATE_CLOSE_SOURCE, DUPLICATE_SAME_ACCESS, DuplicateHandle,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};

use super::{
    MAX_SURFACE_SHARE_HANDLES, ReceivedSurfaceShareRequest, refuse_a_message_too_long_to_read,
};

/// How long a client waits for the service to take its connection.
const LONGEST_WAIT_FOR_THE_SERVICE_TO_TAKE_A_CONNECTION: Duration = Duration::from_secs(5);

/// A handle this process owns, as it crosses the connection.
pub type OwnedSurfaceShareHandle = OwnedHandle;

/// A handle lent to one request.
pub type BorrowedSurfaceShareHandle<'handle> = BorrowedHandle<'handle>;

/// Lend `handle` to a request.
pub fn lend_a_surface_share_handle(
    handle: &OwnedSurfaceShareHandle,
) -> BorrowedSurfaceShareHandle<'_> {
    handle.as_handle()
}

/// A client's connection to the surface-share service.
pub type SurfaceShareConnection = NamedPipeStream;

/// Connect to the surface-share service at `service_path`.
pub fn connect_to_surface_share(service_path: &Path) -> std::io::Result<SurfaceShareConnection> {
    NamedPipeStream::connect_once_an_instance_is_free(
        service_path,
        LONGEST_WAIT_FOR_THE_SERVICE_TO_TAKE_A_CONNECTION,
    )
}

pub(super) fn send_request_with_handles(
    connection: &SurfaceShareConnection,
    request: &serde_json::Value,
    handles: &[BorrowedSurfaceShareHandle<'_>],
    most_reply_handles: usize,
) -> std::io::Result<(serde_json::Value, Vec<OwnedSurfaceShareHandle>)> {
    let json = serde_json::to_vec(request)?;
    let sent_handles = handles
        .iter()
        .map(BorrowedHandle::try_clone_to_owned)
        .collect::<std::io::Result<Vec<_>>>()?;
    let values_sent: Vec<HandleValueOnTheWire> = sent_handles
        .iter()
        .map(|handle| HandleValueOnTheWire::of(handle.as_raw_handle()))
        .collect();
    let mut stream = connection.try_clone()?;
    let exchanged = stream
        .write_all(&message_bytes(&json, &values_sent))
        .and_then(|()| read_a_message(&mut stream, most_reply_handles));
    let Some(reply) = exchanged.inspect_err(|failure| {
        if may_the_service_yet_read_the_request_after(failure) {
            // A value closed by then could name something else, so the handles stay open for the
            // life of this process.
            sent_handles.into_iter().for_each(std::mem::forget);
        }
    })?
    else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "the surface-share service closed the connection without a reply",
        ));
    };
    let reply_handles = reply
        .handle_values
        .into_iter()
        // SAFETY: the service opened each in this process for this reply alone.
        .map(|value| unsafe { OwnedHandle::from_raw_handle(value.as_raw_handle()) })
        .collect();
    let reply = serde_json::from_slice(&reply.json).map_err(|failure| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Invalid JSON response: {failure}"),
        )
    })?;
    Ok((reply, reply_handles))
}

/// Whether an exchange that ended in `failure` left the service able to read its request: not once
/// the service closed its end, or answered with what no reply is.
fn may_the_service_yet_read_the_request_after(failure: &std::io::Error) -> bool {
    !matches!(
        failure.kind(),
        std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::InvalidData
    )
}

/// A handle's value in the client's process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HandleValueOnTheWire(u64);

impl HandleValueOnTheWire {
    const BYTES: usize = size_of::<u64>();

    fn of(handle: RawHandle) -> Self {
        Self(handle.expose_provenance() as u64)
    }

    fn as_raw_handle(self) -> RawHandle {
        std::ptr::with_exposed_provenance_mut(self.0 as usize)
    }

    /// Whether this names no handle but, as Windows reads it, the process or thread that uses it:
    /// `GetCurrentProcess` is -1 and the last of its kind, `GetCurrentThreadEffectiveToken`, -6.
    fn is_a_pseudo_handle(self) -> bool {
        (-6..=-1).contains(&self.0.cast_signed())
    }
}

struct MessageRead {
    json: Vec<u8>,
    handle_values: Vec<HandleValueOnTheWire>,
}

fn bytes_of_a_message(json_bytes: usize, handle_count: usize) -> usize {
    2 * size_of::<u32>() + handle_count * HandleValueOnTheWire::BYTES + json_bytes
}

fn message_bytes(json: &[u8], handle_values: &[HandleValueOnTheWire]) -> Vec<u8> {
    let mut message = Vec::with_capacity(bytes_of_a_message(json.len(), handle_values.len()));
    message.extend((json.len() as u32).to_be_bytes());
    message.extend((handle_values.len() as u32).to_be_bytes());
    for value in handle_values {
        message.extend(value.0.to_be_bytes());
    }
    message.extend(json);
    message
}

/// The next message on `stream`, `None` when the other end closed instead of sending one.
fn read_a_message(
    stream: &mut NamedPipeStream,
    most_handles: usize,
) -> std::io::Result<Option<MessageRead>> {
    let mut json_bytes = [0u8; size_of::<u32>()];
    match stream.read_exact(&mut json_bytes) {
        Ok(()) => {}
        Err(failure) if failure.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(failure) => return Err(failure),
    }
    let json_bytes = u32::from_be_bytes(json_bytes) as usize;
    refuse_a_message_too_long_to_read(json_bytes)?;
    let mut handle_count = [0u8; size_of::<u32>()];
    stream.read_exact(&mut handle_count)?;
    let handle_count = u32::from_be_bytes(handle_count) as usize;
    if handle_count > most_handles {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("a message carries {handle_count} handles where at most {most_handles} fit"),
        ));
    }
    let mut handle_values = Vec::with_capacity(handle_count);
    for _ in 0..handle_count {
        let mut value = [0u8; HandleValueOnTheWire::BYTES];
        stream.read_exact(&mut value)?;
        handle_values.push(HandleValueOnTheWire(u64::from_be_bytes(value)));
    }
    let mut json = vec![0u8; json_bytes];
    stream.read_exact(&mut json)?;
    Ok(Some(MessageRead {
        json,
        handle_values,
    }))
}

/// The service's end, taking connections at one pipe path.
pub struct SurfaceShareListener {
    service_path: PathBuf,
    awaiting_the_next_client: NamedPipeStream,
}

impl SurfaceShareListener {
    /// Listen at `service_path`, refused while any process serves a pipe of that name.
    ///
    /// The calling thread must be the one that accepts, as Windows gives up on a connection with
    /// the thread that began waiting for it.
    pub fn bind(service_path: &Path) -> std::io::Result<Self> {
        Ok(Self {
            service_path: service_path.to_path_buf(),
            awaiting_the_next_client: NamedPipeStream::serve_one_client_at(
                service_path,
                NamedPipeInstance::TheFirst,
            )?,
        })
    }

    /// The next connection, `None` when none came within `longest_wait`.
    pub fn accept_within(
        &mut self,
        longest_wait: Duration,
    ) -> std::io::Result<Option<AcceptedSurfaceShareConnection>> {
        match self
            .awaiting_the_next_client
            .wait_until_the_client_connects(longest_wait)
        {
            Ok(()) => {}
            Err(failure) if failure.kind() == std::io::ErrorKind::TimedOut => return Ok(None),
            Err(failure) => return Err(failure),
        }
        let next_instance =
            NamedPipeStream::serve_one_client_at(&self.service_path, NamedPipeInstance::OneMore)?;
        let stream = std::mem::replace(&mut self.awaiting_the_next_client, next_instance);
        Ok(Some(AcceptedSurfaceShareConnection::of(stream)))
    }
}

/// One client's connection, as the service holds it.
pub struct AcceptedSurfaceShareConnection {
    stream: NamedPipeStream,
    client_process_id: Option<u32>,
    /// Open for duplicating handles alone, or why Windows would not open it, as for a client run as
    /// administrator beside a service that is not.
    client_process: Result<OwnedHandle, String>,
}

impl AcceptedSurfaceShareConnection {
    fn of(stream: NamedPipeStream) -> Self {
        let client_process_id = stream.process_id_of_the_client();
        let client_process = client_process_id
            .as_ref()
            .map_err(|failure| format!("the client's process is not known: {failure}"))
            .and_then(|&process_id| {
                open_for_duplicating_handles(process_id).map_err(|failure| {
                    format!("the client's process {process_id} did not open: {failure}")
                })
            });
        Self {
            stream,
            client_process_id: client_process_id.ok(),
            client_process,
        }
    }

    /// The client's process, `None` where the system would not name it.
    pub fn client_process_id(&self) -> Option<u32> {
        self.client_process_id
    }

    /// The client's next request, `None` once it has closed the connection.
    ///
    /// A request with a handle that would not open here is answered with a refusal, and the next one
    /// read.
    pub fn next_request(&mut self) -> std::io::Result<Option<ReceivedSurfaceShareRequest>> {
        loop {
            let Some(request) = read_a_message(&mut self.stream, MAX_SURFACE_SHARE_HANDLES)? else {
                return Ok(None);
            };
            let bytes_read = bytes_of_a_message(request.json.len(), request.handle_values.len());
            let handles = request
                .handle_values
                .into_iter()
                .map(|value| self.duplicate_out_of_the_client(value))
                .collect::<Result<Vec<_>, _>>();
            match handles {
                Ok(handles) => {
                    return Ok(Some(ReceivedSurfaceShareRequest {
                        json: request.json,
                        handles,
                        bytes_read: bytes_read as u64,
                    }));
                }
                Err(failure) => self.refuse(&format!(
                    "a handle of the request could not be opened in the service: {failure}"
                ))?,
            }
        }
    }

    fn refuse(&mut self, refusal: &str) -> std::io::Result<()> {
        let refusal = serde_json::json!({ "error": refusal }).to_string();
        self.stream
            .write_all(&message_bytes(refusal.as_bytes(), &[]))
    }

    /// Answer the last request with `reply_json`, opening each of `handles` in the client too, or
    /// with a refusal where Windows would not open one of them there.
    pub fn reply(
        &mut self,
        reply_json: &[u8],
        handles: &[impl Borrow<OwnedSurfaceShareHandle>],
    ) -> std::io::Result<()> {
        let mut opened_in_the_client = Vec::with_capacity(handles.len());
        let every_handle_opened = handles.iter().try_for_each(|handle| {
            opened_in_the_client.push(self.duplicate_into_the_client(handle.borrow())?);
            Ok::<_, String>(())
        });
        if let Err(failure) = every_handle_opened {
            self.close_each_in_the_client(opened_in_the_client);
            return self.refuse(&format!(
                "a handle of the reply could not be opened in the client: {failure}"
            ));
        }
        self.stream
            .write_all(&message_bytes(reply_json, &opened_in_the_client))
            .inspect_err(|_| self.close_each_in_the_client(opened_in_the_client))
    }

    /// Have a client still there read the end of the connection rather than wait for a reply.
    /// What it sent already is left to be read.
    ///
    /// A reply is refused here only once the client has closed its end, so none is still there.
    pub fn answer_nothing_more(&self) {}

    fn duplicate_out_of_the_client(
        &self,
        value: HandleValueOnTheWire,
    ) -> Result<OwnedSurfaceShareHandle, String> {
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

    fn duplicate_into_the_client(
        &self,
        handle: &OwnedSurfaceShareHandle,
    ) -> Result<HandleValueOnTheWire, String> {
        let client_process = self.client_process.as_ref().map_err(String::clone)?;
        // SAFETY: both process handles and `handle` are open.
        unsafe {
            duplicate_a_handle_between_processes(
                GetCurrentProcess(),
                handle.as_raw_handle(),
                client_process.as_raw_handle(),
            )
        }
        .map(HandleValueOnTheWire::of)
        .map_err(|failure| failure.to_string())
    }

    /// Close handles opened in the client for a reply it never got.
    fn close_each_in_the_client(&self, opened_in_the_client: Vec<HandleValueOnTheWire>) {
        let Ok(client_process) = &self.client_process else {
            return;
        };
        for value in opened_in_the_client {
            // SAFETY: this service opened the handle in the client, which was never told its
            // value. It is refused only where the client is gone, its handles with it.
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

fn open_for_duplicating_handles(process_id: u32) -> std::io::Result<OwnedHandle> {
    // SAFETY: the call takes a process id and answers a fresh handle or null.
    let process = unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, process_id) };
    if process.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the call above just opened this handle and nothing else holds it.
    Ok(unsafe { OwnedHandle::from_raw_handle(process) })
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

#[cfg(test)]
mod tests;
