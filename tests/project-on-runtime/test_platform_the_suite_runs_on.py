# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The suite's own HTTP client reports a runtime that hangs up over its named pipe as
`ConnectionError`: a wait for a starting runtime retries on nothing else."""

from __future__ import annotations

import asyncio
import contextlib
import socket
import threading
from collections.abc import Iterator

import pytest

import local_api_client
import platform_the_suite_runs_on


@contextlib.contextmanager
def a_server_that_answers(answer: bytes) -> "Iterator[int]":
    """A loopback port whose one connection is sent `answer` and closed."""
    with socket.create_server(("127.0.0.1", 0)) as listener:

        def serve() -> None:
            connection, _ = listener.accept()
            with connection:
                connection.recv(65536)
                connection.sendall(answer)

        serving = threading.Thread(target=serve, daemon=True)
        serving.start()
        yield listener.getsockname()[1]
        serving.join(timeout=5)


@pytest.mark.parametrize(
    "answer",
    [b"", b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\ncut"],
    ids=["no answer", "a body cut short"],
)
def test_a_runtime_that_hangs_up_over_a_named_pipe_is_a_connection_error(
    answer: bytes, monkeypatch: pytest.MonkeyPatch
):
    with a_server_that_answers(answer) as port:

        async def connect_to_the_server_instead(loop, protocol_factory, _named_pipe):
            return await loop.create_connection(protocol_factory, "127.0.0.1", port)

        loop_class = (
            asyncio.ProactorEventLoop
            if platform_the_suite_runs_on.RUNS_ON_WINDOWS
            else asyncio.BaseEventLoop
        )
        monkeypatch.setattr(
            loop_class, "create_pipe_connection", connect_to_the_server_instead, raising=False
        )
        monkeypatch.setattr(
            local_api_client,
            "http_transport_over_the_local_api",
            lambda path: platform_the_suite_runs_on._HttpTransportOverANamedPipe(str(path)),
        )
        with pytest.raises(ConnectionError):
            local_api_client.LocalApiClient("the-runtimes-pipe").health()
