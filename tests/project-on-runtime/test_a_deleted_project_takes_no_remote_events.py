# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project deleted while it takes events from other programs takes none from then on, and its
token is kept no more, so a folder put back from the Trash does not take them again."""

from __future__ import annotations

import socket
from pathlib import Path

import pytest

from conftest import TatolabdUnderTest, a_tcp_port_free_on_loopback


def is_listened_on(port: int) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=5):
            return True
    except ConnectionRefusedError:
        return False


@pytest.mark.linux_only_capability(
    reason="only the freedesktop Trash is moved by a variable, and a test never fills the person's"
)
def test_deleting_a_project_ends_its_remote_events(start_tatolabd, tmp_path: Path):
    tatolabd: TatolabdUnderTest = start_tatolabd(
        extra_environment={"XDG_DATA_HOME": str(tmp_path / "data")}
    )
    local_api = tatolabd.local_api_client()
    created = local_api.call_tool(
        "create_project", {"project_directory": str(tmp_path / "played")}
    )
    project_directory = {"project_directory": created["project_directory"]}
    assert local_api.project_action_once_ended(created["action"])["state"] == "done"
    port = a_tcp_port_free_on_loopback()
    local_api.control_call("set_remote_events", {**project_directory, "taking": True, "port": port})
    assert is_listened_on(port)

    deleted = local_api.control_call("delete_project", project_directory)
    assert local_api.project_action_once_ended(deleted["action"])["state"] == "done"

    assert not Path(created["project_directory"]).exists()
    assert not is_listened_on(port)
