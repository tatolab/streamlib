// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One connection to the runtime's local API: a Unix socket's stream, a named pipe's on Windows.

use std::io;
use std::path::Path;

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

/// The writing half of a [`LocalApiConnectedStream`]; dropping it ends the runtime's input on
/// Unix.
#[cfg(unix)]
pub(crate) type LocalApiStreamWriteHalf = tokio::net::unix::OwnedWriteHalf;
/// The writing half of a [`LocalApiConnectedStream`]. A named pipe has no half-close, so the
/// runtime reads the end of its input only once both halves are gone.
#[cfg(windows)]
pub(crate) type LocalApiStreamWriteHalf = tokio::io::WriteHalf<LocalApiConnectedStream>;

/// Connect to the local API at `local_api_socket_path`. Must run inside a tokio runtime.
#[cfg(unix)]
pub(crate) async fn connect_to_the_local_api(
    local_api_socket_path: &Path,
) -> io::Result<LocalApiConnectedStream> {
    tokio::net::UnixStream::connect(local_api_socket_path).await
}

/// Connect to the local API's named pipe at `local_api_socket_path`. Must run inside a tokio
/// runtime.
#[cfg(windows)]
pub(crate) async fn connect_to_the_local_api(
    local_api_socket_path: &Path,
) -> io::Result<LocalApiConnectedStream> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(local_api_socket_path)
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
