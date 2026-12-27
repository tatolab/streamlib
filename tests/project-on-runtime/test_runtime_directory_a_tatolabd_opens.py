# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The runtime directory a running `tatolabd` opens, and the one socket every `tatolab` verb reaches.

The machine has one runtime and so one local API socket, at a fixed path in
the runtime directory: no registry, no per-runtime name, nothing to discover.
`tatolabd` opens the directory owner-only and the socket for its owner alone,
its iceoryx2 domain and surface socket beside it, and holds the machine lock
for its life. A test build keeps all of it under the test's machine root, so
every check here reads `<root>/run/` — the directory the client contract places
there — with no device.
"""

from __future__ import annotations

import http.client
import json
import os
import socket
import stat
import subprocess
import sys
import time
from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import PrivateMachineDirectories, TatolabdUnderTest
from platform_the_suite_runs_on import (
    RUNS_ON_WINDOWS,
    account_this_process_runs_as,
    another_process_listening_at,
    assert_only_its_owner_can_open,
    iceoryx2_file_name_prefix_of_this_user,
)

RUNTIME_DIRECTORY_MODE = 0o700
LOCAL_API_SOCKET_FILE_MODE = 0o600

#: How a runtime refuses a local API another process serves.
LOCAL_API_HELD_BY_ANOTHER_PROCESS = (
    "another process already serves it" if RUNS_ON_WINDOWS else "live process"
)

#: The directory the retired node registry kept, which no runtime writes now.
RETIRED_NODE_REGISTRY_DIRECTORY_NAME = "nodes"

#: How every verb refuses when nothing answers at the socket, before it names the socket.
NO_RUNTIME_REFUSAL_PREFIX = "no runtime is running on this machine: nothing answers at "

#: The loopback HTTP route a runtime answers its pid on, which names it as the macOS lock's holder.
MACHINE_RUNTIME_LOCK_HOLDER_ROUTE_PATH = "/machine-runtime-lock-holder"

LOCK_HOLDER_ROUTE_ANSWER_TIMEOUT_SECONDS = 30.0


def await_the_lock_holder_route_on(loopback_http_port: int) -> None:
    """Wait until a runtime answers its pid on `127.0.0.1:loopback_http_port`, which it serves
    after its local API."""
    deadline = time.monotonic() + LOCK_HOLDER_ROUTE_ANSWER_TIMEOUT_SECONDS
    while True:
        connection = http.client.HTTPConnection("127.0.0.1", loopback_http_port, timeout=2.0)
        try:
            connection.request("GET", MACHINE_RUNTIME_LOCK_HOLDER_ROUTE_PATH)
            if connection.getresponse().status == 200:
                return
        except OSError:
            pass
        finally:
            connection.close()
        assert time.monotonic() < deadline, (
            f"nothing answered {MACHINE_RUNTIME_LOCK_HOLDER_ROUTE_PATH} on "
            f"127.0.0.1:{loopback_http_port} within {LOCK_HOLDER_ROUTE_ANSWER_TIMEOUT_SECONDS} s"
        )
        time.sleep(0.05)


def iceoryx2_node_details_in(runtime_directory: Path) -> "set[Path]":
    return set((runtime_directory / "iox2" / "nodes").glob("*/*node.details"))


def surface_sockets_in(runtime_directory: Path) -> "set[Path]":
    return set(runtime_directory.glob("surface-share-*.sock"))


def test_tatolabd_serves_its_local_api_at_the_fixed_socket_in_an_owner_only_runtime_directory(
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    run_tatolab_observation_verb: "Callable[..., subprocess.CompletedProcess[str]]",
):
    tatolabd = start_tatolabd()
    machine_directories = tatolabd.machine_directories
    runtime_directory = machine_directories.runtime_directory
    local_api_socket_path = machine_directories.local_api_socket_path

    assert runtime_directory.is_dir() and not runtime_directory.is_symlink()
    assert_only_its_owner_can_open(runtime_directory, RUNTIME_DIRECTORY_MODE)
    if RUNS_ON_WINDOWS:
        # A named pipe carries its access list where no path reads it.
        assert local_api_socket_path.exists(), local_api_socket_path
    else:
        assert stat.S_ISSOCK(os.lstat(local_api_socket_path).st_mode), local_api_socket_path
        assert_only_its_owner_can_open(local_api_socket_path, LOCAL_API_SOCKET_FILE_MODE)
    assert not (runtime_directory / RETIRED_NODE_REGISTRY_DIRECTORY_NAME).exists(), (
        sorted(path.name for path in runtime_directory.iterdir())
    )
    assert [details.name for details in iceoryx2_node_details_in(runtime_directory)] == [
        f"{iceoryx2_file_name_prefix_of_this_user()}node.details"
    ], f"tatolabd's iceoryx2 node must be in {runtime_directory / 'iox2'}"
    if sys.platform == "linux":
        assert len(surface_sockets_in(runtime_directory)) == 1, (
            f"tatolabd's surface socket must be in {runtime_directory}"
        )

    graph = run_tatolab_observation_verb("graph")
    assert graph.returncode == 0, graph.stdout + graph.stderr
    machine_graph = json.loads(graph.stdout)
    assert machine_graph["projects"] == [], machine_graph
    assert machine_graph["machine"], machine_graph
    listed = run_tatolab_observation_verb("projects")
    assert listed.returncode == 0, listed.stdout + listed.stderr
    assert listed.stdout.strip() == "No projects in this runtime."

    tatolabd.interrupt()
    assert tatolabd.await_exit() == 0, tatolabd.recent_stderr()
    assert not local_api_socket_path.exists(), "a clean stop removes the local API socket"


def test_every_verb_with_no_runtime_refuses_naming_the_socket_and_how_to_start_one(
    private_machine_directories: PrivateMachineDirectories,
    run_tatolab_observation_verb: "Callable[..., subprocess.CompletedProcess[str]]",
):
    local_api_socket_path = private_machine_directories.machine_directories.local_api_socket_path

    for verb_arguments in (("graph",), ("projects",), ("close",), ("mcp",)):
        refused = run_tatolab_observation_verb(*verb_arguments)

        assert refused.returncode == 1, (verb_arguments, refused.stdout, refused.stderr)
        assert f"{NO_RUNTIME_REFUSAL_PREFIX}{local_api_socket_path}." in refused.stderr, (
            verb_arguments,
            refused.stderr,
        )
        assert "`tatolabd` in a terminal" in refused.stderr, (verb_arguments, refused.stderr)


def test_a_second_tatolabd_is_refused_naming_the_one_holding_the_machine(
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    private_machine_directories: PrivateMachineDirectories,
):
    first_tatolabd = start_tatolabd()
    if private_machine_directories.loopback_http_port_on_macos is not None:
        await_the_lock_holder_route_on(private_machine_directories.loopback_http_port_on_macos)

    second_tatolabd = start_tatolabd(wait_until_serving=False)
    assert second_tatolabd.await_exit() == 1, second_tatolabd.recent_stderr()

    refusal = second_tatolabd.refusal()
    assert refusal is not None, second_tatolabd.recent_stderr()
    assert "another runtime holds this machine" in refusal, refusal
    assert account_this_process_runs_as() in refusal, refusal
    assert f"pid {first_tatolabd.pid}" in refusal, refusal
    assert "tatolabd" in refusal, refusal
    first_tatolabd.local_api_client().health()


def test_a_live_listener_at_the_local_api_socket_refuses_tatolabd_naming_the_socket(
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    private_machine_directories: PrivateMachineDirectories,
):
    """A live process already listening at the fixed socket keeps it: the
    runtime nobody could reach over its local API refuses to run, and leaves
    the listener's socket alone."""
    machine_directories = private_machine_directories.machine_directories
    if not RUNS_ON_WINDOWS:
        machine_directories.runtime_directory.mkdir(mode=RUNTIME_DIRECTORY_MODE)
    local_api_socket_path = machine_directories.local_api_socket_path
    with another_process_listening_at(local_api_socket_path):
        tatolabd = start_tatolabd(wait_until_serving=False)

        assert tatolabd.await_exit() == 1, tatolabd.recent_stderr()
        refusal = tatolabd.refusal()
        assert refusal is not None, tatolabd.recent_stderr()
        assert str(local_api_socket_path) in refusal, refusal
        assert LOCAL_API_HELD_BY_ANOTHER_PROCESS in refusal, refusal
        assert local_api_socket_path.exists(), "a refused bind must leave the live socket alone"


@pytest.mark.skipif(RUNS_ON_WINDOWS, reason="a named pipe leaves no file behind")
def test_a_stale_local_api_socket_file_is_replaced(
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    private_machine_directories: PrivateMachineDirectories,
):
    machine_directories = private_machine_directories.machine_directories
    machine_directories.runtime_directory.mkdir(mode=RUNTIME_DIRECTORY_MODE)
    local_api_socket_path = machine_directories.local_api_socket_path
    crashed_runtimes_listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    crashed_runtimes_listener.bind(str(local_api_socket_path))
    crashed_runtimes_listener.close()
    assert local_api_socket_path.exists(), "a closed listener leaves its file, as a crash does"

    tatolabd = start_tatolabd()

    local_api_socket_status = os.lstat(local_api_socket_path)
    assert stat.S_ISSOCK(local_api_socket_status.st_mode)
    assert stat.S_IMODE(local_api_socket_status.st_mode) == LOCAL_API_SOCKET_FILE_MODE
    assert tatolabd.local_api_client().graph()["projects"] == []
    tatolabd.interrupt()
    assert tatolabd.await_exit() == 0, tatolabd.recent_stderr()
    assert not local_api_socket_path.exists()
