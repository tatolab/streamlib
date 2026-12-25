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
    AsHandle as _, AsRawHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle,
};
use std::path::Path;
use std::time::Duration;

use streamlib_runtime_client_contract::windows_named_pipe_stream::{
    NamedPipeListener, NamedPipeStream,
};

use super::{
    MAX_SURFACE_SHARE_HANDLES, ReceivedSurfaceShareRequest, refuse_a_message_too_long_to_read,
};
use crate::windows_handles_shared_with_a_client_process::{
    ClientProcessHandlesAreSharedWith, HandleValueInTheClient, HandlesNotSharedWithTheClient,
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
    let values_sent: Vec<HandleValueInTheClient> = sent_handles
        .iter()
        .map(|handle| HandleValueInTheClient::of(handle.as_raw_handle()))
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

struct MessageRead {
    json: Vec<u8>,
    handle_values: Vec<HandleValueInTheClient>,
}

fn bytes_of_a_message(json_bytes: usize, handle_count: usize) -> usize {
    2 * size_of::<u32>() + handle_count * HandleValueInTheClient::BYTES + json_bytes
}

fn message_bytes(json: &[u8], handle_values: &[HandleValueInTheClient]) -> Vec<u8> {
    let mut message = Vec::with_capacity(bytes_of_a_message(json.len(), handle_values.len()));
    message.extend((json.len() as u32).to_be_bytes());
    message.extend((handle_values.len() as u32).to_be_bytes());
    for value in handle_values {
        message.extend(value.to_bits().to_be_bytes());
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
        let mut value = [0u8; HandleValueInTheClient::BYTES];
        stream.read_exact(&mut value)?;
        handle_values.push(HandleValueInTheClient::from_bits(u64::from_be_bytes(value)));
    }
    let mut json = vec![0u8; json_bytes];
    stream.read_exact(&mut json)?;
    Ok(Some(MessageRead {
        json,
        handle_values,
    }))
}

/// The service's end, taking connections at one pipe path.
pub struct SurfaceShareListener(NamedPipeListener);

impl SurfaceShareListener {
    /// Listen at `service_path`, refused while any process serves a pipe of that name.
    ///
    /// The calling thread must be the one that accepts, as Windows gives up on a connection with
    /// the thread that began waiting for it.
    pub fn bind(service_path: &Path) -> std::io::Result<Self> {
        NamedPipeListener::bind(service_path).map(Self)
    }

    /// The next connection, `None` when none came within `longest_wait`.
    pub fn accept_within(
        &mut self,
        longest_wait: Duration,
    ) -> std::io::Result<Option<AcceptedSurfaceShareConnection>> {
        let accepted = self.0.accept_within(longest_wait)?;
        Ok(accepted.map(AcceptedSurfaceShareConnection::of))
    }
}

/// One client's connection, as the service holds it.
pub struct AcceptedSurfaceShareConnection {
    stream: NamedPipeStream,
    client_process: ClientProcessHandlesAreSharedWith,
}

impl AcceptedSurfaceShareConnection {
    fn of(stream: NamedPipeStream) -> Self {
        Self {
            client_process: ClientProcessHandlesAreSharedWith::at_the_other_end_of(&stream),
            stream,
        }
    }

    /// The client's process, `None` where the system would not name it.
    pub fn client_process_id(&self) -> Option<u32> {
        self.client_process.process_id()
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
                .map(|value| self.client_process.duplicate_out_of_the_client(value))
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
        let stream = &mut self.stream;
        let sent = self.client_process.open_each_in_the_client_and(
            handles.iter().map(|handle| handle.borrow().as_handle()),
            |opened_in_the_client| {
                stream.write_all(&message_bytes(reply_json, opened_in_the_client))
            },
        );
        match sent {
            Ok(()) => Ok(()),
            Err(HandlesNotSharedWithTheClient::NotSent(failure)) => Err(failure),
            Err(HandlesNotSharedWithTheClient::OneDidNotOpen(failure)) => self.refuse(&format!(
                "a handle of the reply could not be opened in the client: {failure}"
            )),
        }
    }

    /// Have a client still there read the end of the connection rather than wait for a reply.
    /// What it sent already is left to be read.
    ///
    /// A reply is refused here only once the client has closed its end, so none is still there.
    pub fn answer_nothing_more(&self) {}
}

#[cfg(test)]
mod tests;
