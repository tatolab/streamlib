// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One client's connection over the local API's named pipe.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use streamlib_runtime_client_contract::windows_named_pipe::EMPTY_WRITES_THAT_END_A_LOCAL_API_CLIENTS_INPUT;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::NamedPipeServer;

/// The served end of one client's connection, whose input ends once the client has closed its end
/// or written nothing [`EMPTY_WRITES_THAT_END_A_LOCAL_API_CLIENTS_INPUT`] times in a row.
#[derive(Debug)]
pub(super) struct LocalApiNamedPipeStream {
    pipe_instance: NamedPipeServer,
    empty_reads_in_a_row: usize,
}

impl LocalApiNamedPipeStream {
    pub(super) fn over(pipe_instance: NamedPipeServer) -> Self {
        Self {
            pipe_instance,
            empty_reads_in_a_row: 0,
        }
    }
}

impl AsyncRead for LocalApiNamedPipeStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        read_into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if read_into.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let bytes_read_before = read_into.filled().len();
        // A closed pipe reads as empty every time, so it reaches the count at once.
        while self.empty_reads_in_a_row < EMPTY_WRITES_THAT_END_A_LOCAL_API_CLIENTS_INPUT {
            ready!(Pin::new(&mut self.pipe_instance).poll_read(context, read_into))?;
            if read_into.filled().len() > bytes_read_before {
                self.empty_reads_in_a_row = 0;
                return Poll::Ready(Ok(()));
            }
            self.empty_reads_in_a_row += 1;
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for LocalApiNamedPipeStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.pipe_instance).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe_instance).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe_instance).poll_shutdown(context)
    }
}
