// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One client's connection over the local API's named pipe.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use streamlib_runtime_client_contract::windows_named_pipe::is_the_named_pipe_closed_and_drained;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::NamedPipeServer;

/// The served end of one client's connection, whose input ends once the client has closed its end.
///
/// A client's write of no bytes, such as Node.js makes at the end of an HTTP request, can reach the
/// server as a read of none, which is not that end.
#[derive(Debug)]
pub(super) struct LocalApiNamedPipeStream {
    pipe_instance: NamedPipeServer,
    has_the_client_closed_its_end: bool,
}

impl LocalApiNamedPipeStream {
    pub(super) fn over(pipe_instance: NamedPipeServer) -> Self {
        Self {
            pipe_instance,
            has_the_client_closed_its_end: false,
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
        loop {
            ready!(Pin::new(&mut self.pipe_instance).poll_read(context, read_into))?;
            if read_into.filled().len() > bytes_read_before || self.has_the_client_closed_its_end {
                return Poll::Ready(Ok(()));
            }
            // One read more, because tokio may already have taken the client's last bytes.
            self.has_the_client_closed_its_end =
                is_the_named_pipe_closed_and_drained(&self.pipe_instance);
        }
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
