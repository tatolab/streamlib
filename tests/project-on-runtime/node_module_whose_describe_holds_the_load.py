# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A node module whose import, in the interpreter describing it, parks the load until released.

The module connects back over loopback, sends the describing
interpreter's pid, and waits for one byte, bounded so a test that never
releases it fails the describe rather than hanging. While it is parked,
`tatolabd` is mid-load: alive, its graph not yet loaded.
"""

from __future__ import annotations

import contextlib
import socket
from pathlib import Path

#: How long the parked import waits for its release, and the test for the park.
HELD_DESCRIBE_DEADLINE_SECONDS = 20.0

#: The module the held one's node classes are copied from.
DESCRIBED_NODE_SOURCE = Path(__file__).with_name("runtime_load_nodes.py")


class NodeModuleWhoseDescribeHoldsTheLoad:
    """`runtime_load_nodes.py` as `name` in a project directory of its own, its describe parked."""

    def __init__(self, project_directory: Path, held_module_name: str) -> None:
        self.name = held_module_name
        self.project_directory = project_directory
        self._listener = socket.create_server(("127.0.0.1", 0), backlog=1)
        self._listener.settimeout(HELD_DESCRIBE_DEADLINE_SECONDS)
        self._describing_interpreter_connection: "socket.socket | None" = None
        #: The pid of the interpreter whose describe reached the import, once it has.
        self.describing_interpreter_process_id: "int | None" = None
        (project_directory / f"{held_module_name}.py").write_text(
            "import os\n"
            "import socket\n"
            f"_held_load = socket.create_connection({self._listener.getsockname()!r}, "
            f"timeout={HELD_DESCRIBE_DEADLINE_SECONDS})\n"
            "_held_load.sendall(f'{os.getpid()}\\n'.encode())\n"
            "_held_load.recv(1)\n"
            "_held_load.close()\n" + DESCRIBED_NODE_SOURCE.read_text()
        )

    def wait_until_the_load_reaches_the_import(self) -> bool:
        """Whether the describing interpreter reached the import within the deadline."""
        try:
            self._describing_interpreter_connection, _ = self._listener.accept()
            self._describing_interpreter_connection.settimeout(HELD_DESCRIBE_DEADLINE_SECONDS)
            with self._describing_interpreter_connection.makefile("rb") as pid_line_reader:
                self.describing_interpreter_process_id = int(pid_line_reader.readline())
        except TimeoutError:
            return False
        return True

    def release_the_load(self) -> None:
        """Let the parked import finish."""
        if self._describing_interpreter_connection is not None:
            # A describing interpreter already killed has nothing left to release.
            with contextlib.suppress(BrokenPipeError, ConnectionResetError):
                self._describing_interpreter_connection.sendall(b"r")
            self._describing_interpreter_connection.close()
            self._describing_interpreter_connection = None

    def close(self) -> None:
        """Release the load and stop listening for it."""
        self.release_the_load()
        self._listener.close()
