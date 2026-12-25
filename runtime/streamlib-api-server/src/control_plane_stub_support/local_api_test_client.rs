// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A test's own connection to a served local API: a Unix socket's stream, a named pipe's on
//! Windows.

use std::path::{Path, PathBuf};

#[cfg(unix)]
pub(crate) type LocalApiTestClientStream = tokio::net::UnixStream;
#[cfg(windows)]
pub(crate) type LocalApiTestClientStream = tokio::net::windows::named_pipe::NamedPipeClient;

pub(crate) type LocalApiTestClientReadHalf = tokio::io::ReadHalf<LocalApiTestClientStream>;
pub(crate) type LocalApiTestClientWriteHalf = tokio::io::WriteHalf<LocalApiTestClientStream>;

/// Where a test whose own directory is `directory` serves a local API no other test serves.
pub(crate) fn local_api_socket_path_of_the_test_in(directory: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        directory.join("local-api.sock")
    }
    #[cfg(windows)]
    {
        let directory_name = directory
            .file_name()
            .expect("a test's directory has a name")
            .to_string_lossy();
        PathBuf::from(format!(r"\\.\pipe\tatolab-local-api-test-{directory_name}"))
    }
}

/// Connect to the local API served at `local_api_socket_path`.
pub(crate) async fn connect_to_the_local_api_at(
    local_api_socket_path: &Path,
) -> std::io::Result<LocalApiTestClientStream> {
    #[cfg(unix)]
    {
        tokio::net::UnixStream::connect(local_api_socket_path).await
    }
    #[cfg(windows)]
    {
        use streamlib_runtime_client_contract::windows_named_pipe::every_instance_of_the_named_pipe_is_busy;

        let give_up_at = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match tokio::net::windows::named_pipe::ClientOptions::new().open(local_api_socket_path)
            {
                Err(failure)
                    if every_instance_of_the_named_pipe_is_busy(&failure)
                        && tokio::time::Instant::now() < give_up_at =>
                {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                connected => return connected,
            }
        }
    }
}

/// End what the client writes on the upgraded MCP stdio stream `write_half`, as `tatolab mcp` does once its stdin ends.
pub(crate) async fn end_the_clients_input(write_half: &mut LocalApiTestClientWriteHalf) {
    use tokio::io::AsyncWriteExt as _;

    #[cfg(unix)]
    write_half.shutdown().await.unwrap();
    #[cfg(windows)]
    write_half
        .write_all(&[streamlib_runtime_client_contract::local_api_wire_contract::MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE])
        .await
        .unwrap();
}
