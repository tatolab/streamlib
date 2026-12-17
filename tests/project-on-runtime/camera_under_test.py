# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which camera a camera-gated test drives, on either floor.

One answer for the app that opens the camera and the test that gates on it:
`STREAMLIB_CAMERA_DEVICE` when set; on Linux, otherwise, the `vivid` virtual
camera, never a camera someone plugged in, so a test run never takes the
machine's own camera; and on macOS the first built-in camera, what
`tatolab.camera.CameraSource` opens with no `device_id`.
"""

import os
import subprocess
import sys
from pathlib import Path


CAMERA_DEVICE_ENVIRONMENT_VARIABLE = "STREAMLIB_CAMERA_DEVICE"

#: Where Linux names each video4linux node, one directory per `/dev/videoN`.
VIDEO4LINUX_CLASS_DIRECTORY = Path("/sys/class/video4linux")

#: How `vivid` names its capture node: `vivid-000-vid-cap` for its first instance.
VIVID_CAPTURE_NODE_NAME_PREFIX = "vivid-"
VIVID_CAPTURE_NODE_NAME_SUFFIX = "-vid-cap"

#: The one command, run once as root, that gives a Linux machine the `vivid` capture node.
LOAD_THE_VIRTUAL_CAMERA_COMMAND = "sudo modprobe vivid n_devs=1 node_types=0x1"


def the_virtual_camera() -> "str | None":
    """The `/dev/videoN` of the first `vivid` capture node, by node number, or None without one."""
    if not VIDEO4LINUX_CLASS_DIRECTORY.is_dir():
        return None
    for node in sorted(
        VIDEO4LINUX_CLASS_DIRECTORY.glob("video*"),
        key=lambda node: int(node.name.removeprefix("video") or -1),
    ):
        try:
            name = (node / "name").read_text().strip()
        except OSError:
            continue
        if name.startswith(VIVID_CAPTURE_NODE_NAME_PREFIX) and name.endswith(
            VIVID_CAPTURE_NODE_NAME_SUFFIX
        ):
            return f"/dev/{node.name}"
    return None


def the_camera_under_test() -> "str | None":
    """The camera a test opens by path: the one named, else on Linux the virtual camera; None on
    macOS without one named, where the built-in camera is opened by leaving `device_id` unset, and
    on Linux without either."""
    named = os.environ.get(CAMERA_DEVICE_ENVIRONMENT_VARIABLE)
    if named:
        return named
    if sys.platform == "darwin":
        return None
    return the_virtual_camera()


def camera_source_config() -> "dict[str, object]":
    """The `CameraSource` input values that open this rig's camera under test."""
    camera = the_camera_under_test()
    return {"device_id": camera} if camera else {}


def reason_this_rig_has_no_camera() -> "str | None":
    """Why the camera tests cannot run here, or None when a camera is present."""
    named = os.environ.get(CAMERA_DEVICE_ENVIRONMENT_VARIABLE)
    if sys.platform == "darwin":
        if named:
            return None
        cameras = subprocess.run(
            ["system_profiler", "SPCameraDataType"],
            capture_output=True,
            text=True,
            check=False,
        ).stdout
        if "Unique ID" not in cameras:
            return "no camera on this Mac"
        return None
    if named:
        return None if Path(named).exists() else f"no camera at {named} on this rig"
    if the_virtual_camera() is None:
        return (
            f"no vivid virtual camera on this rig and no {CAMERA_DEVICE_ENVIRONMENT_VARIABLE} "
            f"named; load it with `{LOAD_THE_VIRTUAL_CAMERA_COMMAND}`"
        )
    return None
