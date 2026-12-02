# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A helper's answer to a `setup()` its device refused."""

import pytest

from helper_process_test_support import PROBE_MODULE, drive_lifecycle_on_a_thread
from tatolab.runtime._node_interpreter_bootstrap import (
    ParentProcessBridge,
    load_node_class,
)

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_a_node_whose_device_refuses_its_setup_reports_why_the_device_refused(stand_in_parent):
    """A `DeviceRefused` out of `setup` carries its reason to the parent beside its words, so
    the node shows the device's kind rather than a refused setup.

    Mental revert: answer it as any other raise, and the parent sees `node_setup_refused`."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:RefusedByItsDeviceAtSetupProbe")
    )

    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
    refusal = stand_in_parent.receive()
    assert refusal["rpc"] == "error"
    assert refusal["device_refused"] == "busy"
    assert refusal["device_refused_words"] == "/dev/video0 is held by another program"
    assert "/dev/video0 is held by another program" in refusal["error"]

    stand_in_parent.send({"cmd": "teardown", "capability": "full"})
    assert stand_in_parent.receive()["rpc"] == "done"
    lifecycle_thread.join(timeout=5.0)
