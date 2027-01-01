// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The MCP stdio stream of a client whose connection cannot be closed in one direction.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use streamlib_runtime_client_contract::local_api_wire_contract::MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// `upgraded_stream`, whose input ends at the first
/// [`MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE`] while its output stays open.
#[derive(Debug)]
pub(crate) struct McpStdioStreamEndedByAByte<UpgradedStream> {
    upgraded_stream: UpgradedStream,
    has_the_clients_input_ended: bool,
}

impl<UpgradedStream> McpStdioStreamEndedByAByte<UpgradedStream> {
    pub(crate) fn over(upgraded_stream: UpgradedStream) -> Self {
        Self {
            upgraded_stream,
            has_the_clients_input_ended: false,
        }
    }
}

impl<UpgradedStream: AsyncRead + Unpin> AsyncRead for McpStdioStreamEndedByAByte<UpgradedStream> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        read_into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.has_the_clients_input_ended {
            return Poll::Ready(Ok(()));
        }
        let filled_before = read_into.filled().len();
        ready!(Pin::new(&mut self.upgraded_stream).poll_read(context, read_into))?;
        let end_of_input = read_into.filled()[filled_before..]
            .iter()
            .position(|&byte| byte == MCP_STDIO_END_OF_INPUT_BYTE_OVER_A_WINDOWS_NAMED_PIPE);
        if let Some(bytes_before_the_end) = end_of_input {
            read_into.set_filled(filled_before + bytes_before_the_end);
            self.has_the_clients_input_ended = true;
        }
        Poll::Ready(Ok(()))
    }
}

impl<UpgradedStream: AsyncWrite + Unpin> AsyncWrite for McpStdioStreamEndedByAByte<UpgradedStream> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.upgraded_stream).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.upgraded_stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.upgraded_stream).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests;
