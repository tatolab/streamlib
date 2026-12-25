// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A message with handles has [`HANDLES_FOLLOW_THE_LENGTH_PREFIX`] set in its
//! length prefix, then a little-endian `u32` count of handles and each one's
//! value in the node's process as a little-endian `u64`, then what the length
//! prefix announced. Only the host sends handles: it alone opens the other
//! process.

use std::io::{self, Read as _, Write as _};
use std::os::windows::io::{AsHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle};
use std::path::Path;
use std::time::Duration;

use streamlib_runtime_client_contract::windows_named_pipe_stream::{
    NamedPipeListener, NamedPipeStream,
};
use streamlib_surface_client::windows_handles_shared_with_a_client_process::{
    ClientProcessHandlesAreSharedWith, HandleValueInTheClient, HandlesNotSharedWithTheClient,
};

/// The bit of a length prefix no message is long enough to set.
const HANDLES_FOLLOW_THE_LENGTH_PREFIX: u32 = 1 << 31;

/// How long a node waits for the host to take its connection.
const LONGEST_WAIT_FOR_THE_HOST_TO_TAKE_A_CONNECTION: Duration = Duration::from_secs(5);

/// How long one wait for a node lasts before the host waits again.
const ONE_WAIT_FOR_A_NODE: Duration = Duration::from_secs(60 * 60);

/// One end of a node's connection to the host.
pub type VideoCodecHostSocket = NamedPipeStream;

/// A handle lent to one message.
pub type BorrowedMemoryHandle<'handle> = BorrowedHandle<'handle>;

pub(crate) fn lend_a_memory_handle(handle: &OwnedHandle) -> BorrowedMemoryHandle<'_> {
    handle.as_handle()
}

/// Connect to the video codec host listening at `endpoint`.
pub fn connect_to_the_video_codec_host(endpoint: &Path) -> io::Result<VideoCodecHostSocket> {
    NamedPipeStream::connect_once_an_instance_is_free(
        endpoint,
        LONGEST_WAIT_FOR_THE_HOST_TO_TAKE_A_CONNECTION,
    )
}

/// The host's end, taking connections at one pipe path on the thread that
/// bound it.
pub struct VideoCodecHostListener(NamedPipeListener);

impl VideoCodecHostListener {
    /// Listen at `endpoint`, where nodes may still be connected to a host that ended.
    pub fn bind(endpoint: &Path) -> io::Result<Self> {
        NamedPipeListener::bind_in_the_place_of_a_server_that_ended(endpoint).map(Self)
    }

    /// The next node's connection.
    pub fn accept(&mut self) -> io::Result<VideoCodecHostSocket> {
        loop {
            if let Some(connection) = self.0.accept_within(ONE_WAIT_FOR_A_NODE)? {
                return Ok(connection);
            }
        }
    }
}

/// Write `message`, a length prefix and what it announces, with `handles`
/// opened in the node's process.
pub(crate) fn write_a_message_with_handles(
    socket: &mut VideoCodecHostSocket,
    message: &[u8],
    handles: &[BorrowedMemoryHandle<'_>],
) -> io::Result<()> {
    let Some((length_prefix, announced)) = message.split_first_chunk::<4>() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    if handles.is_empty() {
        return socket.write_all(message);
    }
    ClientProcessHandlesAreSharedWith::at_the_other_end_of(socket)
        .open_each_in_the_client_and(handles.iter().copied(), |values| {
            let mut with_handles = Vec::with_capacity(
                message.len() + 4 + values.len() * HandleValueInTheClient::BYTES,
            );
            let length_prefix =
                u32::from_le_bytes(*length_prefix) | HANDLES_FOLLOW_THE_LENGTH_PREFIX;
            with_handles.extend(length_prefix.to_le_bytes());
            with_handles.extend((values.len() as u32).to_le_bytes());
            for value in values {
                with_handles.extend(value.to_bits().to_le_bytes());
            }
            with_handles.extend(announced);
            socket.write_all(&with_handles)
        })
        .map_err(|not_shared| match not_shared {
            HandlesNotSharedWithTheClient::NotSent(failure) => failure,
            HandlesNotSharedWithTheClient::OneDidNotOpen(failure) => io::Error::other(format!(
                "a picture buffer's handle did not open in the node's process: {failure}"
            )),
        })
}

/// The handles a message brought, which this process owns once it has read the
/// message whole: until then the host closes them itself where its write fails.
pub(crate) struct HandlesOfAMessageBeingRead(Vec<HandleValueInTheClient>);

impl HandlesOfAMessageBeingRead {
    /// Take them, the message they came with read whole.
    pub(crate) fn owned_once_the_message_is_read(self) -> Vec<OwnedHandle> {
        self.0
            .into_iter()
            // SAFETY: the host opened each in this process for this message alone, and it wrote
            // the message whole, so it no longer closes them.
            .map(|value| unsafe { OwnedHandle::from_raw_handle(value.as_raw_handle()) })
            .collect()
    }
}

/// Read the next message's length prefix and at most `most_handles` handles
/// that came with it, or `None` when the other end closed between messages.
pub(crate) fn read_a_length_prefix_and_the_handles_with_it(
    socket: &mut VideoCodecHostSocket,
    most_handles: usize,
) -> io::Result<Option<([u8; 4], HandlesOfAMessageBeingRead)>> {
    let mut length_prefix = [0u8; 4];
    let bytes_read = socket.read(&mut length_prefix)?;
    if bytes_read == 0 {
        return Ok(None);
    }
    socket.read_exact(&mut length_prefix[bytes_read..])?;
    let flagged_length = u32::from_le_bytes(length_prefix);
    if flagged_length & HANDLES_FOLLOW_THE_LENGTH_PREFIX == 0 {
        return Ok(Some((
            length_prefix,
            HandlesOfAMessageBeingRead(Vec::new()),
        )));
    }
    let mut handle_count = [0u8; 4];
    socket.read_exact(&mut handle_count)?;
    let handle_count = u32::from_le_bytes(handle_count) as usize;
    if handle_count > most_handles {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a message carries {handle_count} handles where at most {most_handles} fit"),
        ));
    }
    let mut handles = Vec::with_capacity(handle_count);
    for _ in 0..handle_count {
        let mut value = [0u8; HandleValueInTheClient::BYTES];
        socket.read_exact(&mut value)?;
        handles.push(HandleValueInTheClient::from_bits(u64::from_le_bytes(value)));
    }
    let length = flagged_length & !HANDLES_FOLLOW_THE_LENGTH_PREFIX;
    Ok(Some((
        length.to_le_bytes(),
        HandlesOfAMessageBeingRead(handles),
    )))
}
