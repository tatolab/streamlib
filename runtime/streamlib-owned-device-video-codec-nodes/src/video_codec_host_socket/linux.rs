// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::{self, Read as _};
use std::os::fd::{AsFd as _, BorrowedFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use streamlib_surface_client::{read_with_fds_attached, write_all_with_fds_attached};

/// One end of a node's connection to the host.
pub type VideoCodecHostSocket = UnixStream;

/// A handle lent to one message.
pub type BorrowedMemoryHandle<'handle> = BorrowedFd<'handle>;

pub(crate) fn lend_a_memory_handle(handle: &OwnedFd) -> BorrowedMemoryHandle<'_> {
    handle.as_fd()
}

/// Connect to the video codec host listening at `endpoint`.
pub fn connect_to_the_video_codec_host(endpoint: &Path) -> io::Result<VideoCodecHostSocket> {
    UnixStream::connect(endpoint)
}

/// The host's end, taking connections at one socket path.
pub struct VideoCodecHostListener(UnixListener);

impl VideoCodecHostListener {
    /// Listen at `endpoint`, replacing a socket file an earlier host left there.
    pub fn bind(endpoint: &Path) -> io::Result<Self> {
        let _ = std::fs::remove_file(endpoint);
        UnixListener::bind(endpoint).map(Self)
    }

    /// The next node's connection.
    pub fn accept(&mut self) -> io::Result<VideoCodecHostSocket> {
        self.0.accept().map(|(connection, _)| connection)
    }
}

/// Write `message`, a length prefix and what it announces, with `handles`.
pub(crate) fn write_a_message_with_handles(
    socket: &mut VideoCodecHostSocket,
    message: &[u8],
    handles: &[BorrowedMemoryHandle<'_>],
) -> io::Result<()> {
    write_all_with_fds_attached(socket, message, handles)
}

/// The file descriptors a message brought.
pub(crate) struct HandlesOfAMessageBeingRead(Vec<OwnedFd>);

impl HandlesOfAMessageBeingRead {
    /// Take them, the message they came with read whole.
    pub(crate) fn owned_once_the_message_is_read(self) -> Vec<OwnedFd> {
        self.0
    }
}

/// Read the next message's length prefix and at most `most_handles` handles
/// that came with it, or `None` when the other end closed between messages.
pub(crate) fn read_a_length_prefix_and_the_handles_with_it(
    socket: &mut VideoCodecHostSocket,
    most_handles: usize,
) -> io::Result<Option<([u8; 4], HandlesOfAMessageBeingRead)>> {
    let mut length_prefix = [0u8; 4];
    let (bytes_read, fds) = read_with_fds_attached(socket, &mut length_prefix, most_handles)?;
    if bytes_read == 0 {
        return Ok(None);
    }
    socket.read_exact(&mut length_prefix[bytes_read..])?;
    Ok(Some((length_prefix, HandlesOfAMessageBeingRead(fds))))
}
