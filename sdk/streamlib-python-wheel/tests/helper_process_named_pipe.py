# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The named pipe a real helper opens on Windows, its bytes carried to and from a stand-in
parent's socket."""

import socket
import sys
import threading
import uuid

if sys.platform == "win32":
    import _winapi

    _BYTES_CARRIED_AT_ONCE = 65536
    _ONE_CLIENT = 1

    def a_named_pipe_carried_to_and_from(helper_end: socket.socket) -> str:
        """The path of a new pipe whose one client speaks to the other end of `helper_end`. It
        closes once that end does, as a parent's own pipe closes with the parent."""
        path = rf"\\.\pipe\streamlib-test-{uuid.uuid4().hex}"
        pipe = _winapi.CreateNamedPipe(
            path,
            _winapi.PIPE_ACCESS_DUPLEX
            | _winapi.FILE_FLAG_OVERLAPPED
            | _winapi.FILE_FLAG_FIRST_PIPE_INSTANCE,
            _winapi.PIPE_WAIT,
            _ONE_CLIENT,
            _BYTES_CARRIED_AT_ONCE,
            _BYTES_CARRIED_AT_ONCE,
            _winapi.NMPWAIT_WAIT_FOREVER,
            _winapi.NULL,
        )
        threading.Thread(target=_carry_until_an_end_closes, args=(pipe, helper_end), daemon=True).start()
        return path

    def _carry_until_an_end_closes(pipe: int, helper_end: socket.socket) -> None:
        _winapi.ConnectNamedPipe(pipe, overlapped=True).GetOverlappedResult(True)
        threading.Thread(
            target=_carry_from_the_helper, args=(pipe, helper_end), daemon=True
        ).start()
        try:
            while carried := helper_end.recv(_BYTES_CARRIED_AT_ONCE):
                write, _ = _winapi.WriteFile(pipe, carried, overlapped=True)
                write.GetOverlappedResult(True)
        except OSError:
            pass
        finally:
            _winapi.CloseHandle(pipe)

    def _carry_from_the_helper(pipe: int, helper_end: socket.socket) -> None:
        try:
            while True:
                read, _ = _winapi.ReadFile(pipe, _BYTES_CARRIED_AT_ONCE, overlapped=True)
                read.GetOverlappedResult(True)
                helper_end.sendall(bytes(read.getbuffer()))
        except OSError:
            pass
