// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface-share connection over a Unix socket.
//!
//! A message is a big-endian `u32` count of JSON bytes, then the JSON, whose `sendmsg` carries the
//! handles as `SCM_RIGHTS` file descriptors.

use std::borrow::Borrow;
use std::io::Read as _;
use std::os::fd::{AsFd as _, AsRawFd as _, BorrowedFd, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

use super::{
    MAX_SURFACE_SHARE_HANDLES, ReceivedSurfaceShareRequest, refuse_a_message_too_long_to_read,
};
use crate::linux::{recv_message_with_fds, send_message_with_fds, send_request_with_fds};

/// A handle this process owns, as it crosses the connection.
pub type OwnedSurfaceShareHandle = OwnedFd;

/// A handle lent to one request.
pub type BorrowedSurfaceShareHandle<'handle> = BorrowedFd<'handle>;

/// Lend `handle` to a request.
pub fn lend_a_surface_share_handle(
    handle: &OwnedSurfaceShareHandle,
) -> BorrowedSurfaceShareHandle<'_> {
    handle.as_fd()
}

/// A client's connection to the surface-share service.
pub type SurfaceShareConnection = UnixStream;

/// Connect to the surface-share service at `service_path`.
pub fn connect_to_surface_share(service_path: &Path) -> std::io::Result<SurfaceShareConnection> {
    UnixStream::connect(service_path)
}

pub(super) fn send_request_with_handles(
    connection: &SurfaceShareConnection,
    request: &serde_json::Value,
    handles: &[BorrowedSurfaceShareHandle<'_>],
    most_reply_handles: usize,
) -> std::io::Result<(serde_json::Value, Vec<OwnedSurfaceShareHandle>)> {
    let raw_handles: Vec<RawFd> = handles.iter().map(|handle| handle.as_raw_fd()).collect();
    let (reply, reply_handles) =
        send_request_with_fds(connection, request, &raw_handles, most_reply_handles)?;
    Ok((reply, own_the_received(reply_handles)))
}

fn own_the_received(received: Vec<RawFd>) -> Vec<OwnedSurfaceShareHandle> {
    received
        .into_iter()
        // SAFETY: the kernel just installed each in this process's table with a message, and
        // nothing else holds it.
        .map(|raw_handle| unsafe { OwnedFd::from_raw_fd(raw_handle) })
        .collect()
}

/// The service's end, taking connections at one path.
pub struct SurfaceShareListener {
    listener: UnixListener,
}

impl SurfaceShareListener {
    /// Listen at `service_path`, where nothing is bound yet.
    pub fn bind(service_path: &Path) -> std::io::Result<Self> {
        let listener = UnixListener::bind(service_path)?;
        listener.set_nonblocking(true)?;
        Ok(Self { listener })
    }

    /// The next connection, `None` when none came within `longest_wait`.
    pub fn accept_within(
        &mut self,
        longest_wait: Duration,
    ) -> std::io::Result<Option<AcceptedSurfaceShareConnection>> {
        let mut listener_readiness = libc::pollfd {
            fd: self.listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let longest_wait_ms = libc::c_int::try_from(longest_wait.as_millis()).unwrap_or(-1);
        // SAFETY: one valid pollfd for the call's duration, over the open listener. Its result is
        // not inspected: `accept` says which of readiness, the timeout, EINTR and an error it was.
        unsafe { libc::poll(&mut listener_readiness, 1, longest_wait_ms) };
        match self.listener.accept() {
            Ok((stream, _address)) => {
                stream.set_nonblocking(false)?;
                Ok(Some(AcceptedSurfaceShareConnection {
                    client_process_id: process_id_of_the_peer(&stream),
                    stream,
                }))
            }
            Err(failure) if failure.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(failure) => Err(failure),
        }
    }
}

/// One client's connection, as the service holds it.
pub struct AcceptedSurfaceShareConnection {
    stream: UnixStream,
    client_process_id: Option<u32>,
}

impl AcceptedSurfaceShareConnection {
    /// The client's process, `None` where the system would not name it.
    pub fn client_process_id(&self) -> Option<u32> {
        self.client_process_id
    }

    /// The client's next request, `None` once it has closed the connection.
    pub fn next_request(&mut self) -> std::io::Result<Option<ReceivedSurfaceShareRequest>> {
        let mut length = [0u8; 4];
        match self.stream.read_exact(&mut length) {
            Ok(()) => {}
            Err(failure) if failure.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(None);
            }
            Err(failure) => return Err(failure),
        }
        let request_bytes = u32::from_be_bytes(length) as usize;
        refuse_a_message_too_long_to_read(request_bytes)?;
        let (json, received) =
            recv_message_with_fds(&self.stream, request_bytes, MAX_SURFACE_SHARE_HANDLES)?;
        Ok(Some(ReceivedSurfaceShareRequest {
            json,
            handles: own_the_received(received),
            bytes_read: (length.len() + request_bytes) as u64,
        }))
    }

    /// Answer the last request with `reply_json`, opening each of `handles` in the client too.
    pub fn reply(
        &mut self,
        reply_json: &[u8],
        handles: &[impl Borrow<OwnedSurfaceShareHandle>],
    ) -> std::io::Result<()> {
        let raw_handles: Vec<RawFd> = handles
            .iter()
            .map(|handle| handle.borrow().as_raw_fd())
            .collect();
        send_message_with_fds(&self.stream, reply_json, &raw_handles)
    }

    /// Have a client still there read the end of the connection rather than wait for a reply.
    /// What it sent already is left to be read.
    pub fn answer_nothing_more(&self) {
        // Refused only where the client is gone, and nothing waits.
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

fn process_id_of_the_peer(stream: &UnixStream) -> Option<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut credentials_bytes = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a valid socket and an out-parameter sized to `ucred`.
    let answered = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut credentials).cast(),
            &mut credentials_bytes,
        )
    };
    (answered == 0).then_some(credentials.pid as u32)
}
