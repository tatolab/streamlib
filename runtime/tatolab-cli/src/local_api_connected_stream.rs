// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One connection to the runtime's local API: a Unix socket's stream, a named pipe's on Windows.

use std::io;
use std::path::Path;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use streamlib_runtime_client_contract::local_api_wire_contract::MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE;
#[cfg(windows)]
use streamlib_runtime_client_contract::windows_named_pipe::{
    every_instance_of_the_named_pipe_is_busy, refuse_a_named_pipe_another_user_owns,
};

/// How long a connect waits for an instance of the local API's named pipe to come free.
#[cfg(windows)]
const LONGEST_WAIT_FOR_A_FREE_PIPE_INSTANCE: Duration = Duration::from_secs(5);
#[cfg(windows)]
const PAUSE_BETWEEN_TRIES_FOR_A_FREE_PIPE_INSTANCE: Duration = Duration::from_millis(10);

/// A connected byte stream to the runtime's local API.
#[cfg(unix)]
pub(crate) type LocalApiConnectedStream = tokio::net::UnixStream;
/// A connected byte stream to the runtime's local API.
#[cfg(windows)]
pub(crate) type LocalApiConnectedStream = tokio::net::windows::named_pipe::NamedPipeClient;

/// The reading half of a [`LocalApiConnectedStream`].
#[cfg(unix)]
pub(crate) type LocalApiStreamReadHalf = tokio::net::unix::OwnedReadHalf;
/// The reading half of a [`LocalApiConnectedStream`].
#[cfg(windows)]
pub(crate) type LocalApiStreamReadHalf = tokio::io::ReadHalf<LocalApiConnectedStream>;

/// The writing half of a [`LocalApiConnectedStream`], which
/// [`end_the_input_of_the_mcp_stdio_stream`] ends.
#[cfg(unix)]
pub(crate) type LocalApiStreamWriteHalf = tokio::net::unix::OwnedWriteHalf;
/// The writing half of a [`LocalApiConnectedStream`], which
/// [`end_the_input_of_the_mcp_stdio_stream`] ends.
#[cfg(windows)]
pub(crate) type LocalApiStreamWriteHalf = tokio::io::WriteHalf<LocalApiConnectedStream>;

/// Connect to the local API at `local_api_socket_path`. Must run inside a tokio runtime.
#[cfg(unix)]
pub(crate) async fn connect_to_the_local_api(
    local_api_socket_path: &Path,
) -> io::Result<LocalApiConnectedStream> {
    tokio::net::UnixStream::connect(local_api_socket_path).await
}

/// Connect to the local API's named pipe at `local_api_socket_path`, waiting out the moment
/// between one client and the next in which no instance of it is free, and refusing a pipe another
/// user serves. Must run inside a tokio runtime.
#[cfg(windows)]
pub(crate) async fn connect_to_the_local_api(
    local_api_socket_path: &Path,
) -> io::Result<LocalApiConnectedStream> {
    let give_up_at = tokio::time::Instant::now() + LONGEST_WAIT_FOR_A_FREE_PIPE_INSTANCE;
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(local_api_socket_path) {
            Err(failure)
                if every_instance_of_the_named_pipe_is_busy(&failure)
                    && tokio::time::Instant::now() < give_up_at =>
            {
                tokio::time::sleep(PAUSE_BETWEEN_TRIES_FOR_A_FREE_PIPE_INSTANCE).await;
            }
            Err(failure) => return Err(failure),
            Ok(connected) => {
                refuse_a_named_pipe_another_user_owns(&connected)?;
                return Ok(connected);
            }
        }
    }
}

/// Tell the runtime this client writes nothing more, while its answers are still read.
#[cfg(unix)]
pub(crate) async fn end_the_input_of_the_mcp_stdio_stream(
    local_api_stream_write_half: LocalApiStreamWriteHalf,
) -> io::Result<()> {
    drop(local_api_stream_write_half);
    Ok(())
}

/// Tell the runtime this client writes nothing more, while its answers are still read.
#[cfg(windows)]
pub(crate) async fn end_the_input_of_the_mcp_stdio_stream(
    mut local_api_stream_write_half: LocalApiStreamWriteHalf,
) -> io::Result<()> {
    use tokio::io::AsyncWriteExt as _;

    local_api_stream_write_half
        .write_all(&[MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE])
        .await
}

/// Split `local_api_stream` into halves each owned by its own copy loop.
pub(crate) fn split_the_local_api_stream(
    local_api_stream: LocalApiConnectedStream,
) -> (LocalApiStreamReadHalf, LocalApiStreamWriteHalf) {
    #[cfg(unix)]
    {
        local_api_stream.into_split()
    }
    #[cfg(windows)]
    {
        tokio::io::split(local_api_stream)
    }
}
