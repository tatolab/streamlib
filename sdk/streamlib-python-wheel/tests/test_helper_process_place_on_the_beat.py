# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The setup command and the lifecycle commands telling a helper's node its place on its project's
beat reach the engine extension, which the node's scheduling loop reads."""

import pytest

from helper_process_test_support import PROBE_MODULE, drive_lifecycle_on_a_thread
from tatolab.runtime import _place_on_the_beat
from tatolab.runtime._node_interpreter_bootstrap import ParentProcessBridge, load_node_class

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_the_beat_inbound_links_the_setup_command_carries_are_set_before_it_is_answered(
    stand_in_parent, monkeypatch
):
    """The node follows the beat from its first frame: the links the setup command's `ports`
    carry are the node's by the time the helper answers `ready`."""
    beat_inbound_links_set: "list[list[str]]" = []
    monkeypatch.setattr(
        _place_on_the_beat,
        "set_the_beat_inbound_links_of_this_helpers_node",
        beat_inbound_links_set.append,
    )
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:PassThroughProbe")
    )
    ports = {"input_values": {"tag": "probe"}, "beat_inbound_link_ids": ["L-scene"]}
    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": ports})
    assert stand_in_parent.receive() == {"rpc": "ready"}
    assert beat_inbound_links_set == [["L-scene"]]

    stand_in_parent.send({"cmd": "teardown", "capability": "full"})
    assert stand_in_parent.receive()["rpc"] == "done"
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()


def test_the_place_told_on_the_beat_reaches_the_engine_extension(stand_in_parent, monkeypatch):
    """`set_beat_inbound_links` and `set_depth_in_each_step`, sent after
    `setup`, are handed to the extension as the node's beat inbound links and
    its depth, and answered with nothing."""
    beat_inbound_links_set: "list[list[str]]" = []
    depths_set: "list[int]" = []
    monkeypatch.setattr(
        _place_on_the_beat,
        "set_the_beat_inbound_links_of_this_helpers_node",
        beat_inbound_links_set.append,
    )
    monkeypatch.setattr(
        _place_on_the_beat,
        "set_the_depth_of_this_helpers_node_in_each_step",
        depths_set.append,
    )
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:PassThroughProbe")
    )
    ports = {"input_values": {"tag": "probe"}}
    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": ports})
    assert stand_in_parent.receive() == {"rpc": "ready"}

    stand_in_parent.send({"cmd": "set_beat_inbound_links", "link_ids": ["L-scene", "L-mask"]})
    stand_in_parent.send({"cmd": "set_depth_in_each_step", "depth": 2})
    stand_in_parent.send({"cmd": "set_beat_inbound_links", "link_ids": []})
    assert stand_in_parent.receive(timeout_seconds=0.5) is None

    stand_in_parent.send({"cmd": "teardown", "capability": "full"})
    assert stand_in_parent.receive()["rpc"] == "done"
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()
    assert beat_inbound_links_set == [["L-scene", "L-mask"], []]
    assert depths_set == [2]
