# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A real-time project whose clock names its camera as the beat source runs on the camera's
frames: a continuous node on the beat runs once on each tick a frame brings and reads that very
frame, a reactive node following the camera reads it on the same tick, and the frames the camera
drops are counted as ticks skipped, never caught up.

The camera is `vivid` at 1280x720 NV12 and 60 frames a second, dropping a share of its frames,
which advances its sequence past each frame it drops."""

from __future__ import annotations

import json
import shutil
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest

from camera_under_test import reason_this_rig_has_no_camera, the_camera_under_test
from helper_placement_observation import StartTatolabdRunningProject
from project_runs_on_tatolabd import PROJECT_FILE_NAME, write_a_hand_written_graph_project

#: The runs of each probe the test reads once frames reach it.
RUNS_READ = 300

#: The share of its frames, in percent, the camera drops, so some ticks are skipped.
PERCENT_OF_FRAMES_THE_CAMERA_DROPS = 5

#: The share, in percent, of the ticks the camera's frames bring that the continuous node may
#: pass over: a helper woken late runs on the newest tick published, counting the one before it
#: skipped.
PERCENT_OF_TICKS_A_LATE_WAKE_MAY_PASS_OVER = 2

#: A real clock on a beat of 60 ticks a second, driven by the frames of the node `camera`.
CLOCK_DRIVEN_BY_THE_CAMERA = {
    "mode": "real",
    "beat": {"frames": 60, "per_seconds": 1},
    "beat_source": {"node": "camera"},
}


def graph_of_a_camera_driving_the_beat(camera_device: str) -> "dict[str, object]":
    """The camera, a continuous node reading its newest frame on each tick, and a reactive node
    following it."""
    return {
        "comp": "main",
        "nodes": [
            {
                "name": "camera",
                "type": "tatolab.camera.camera_source:CameraSource",
                "input_values": {
                    "device_id": camera_device,
                    "max_width": 1280,
                    "max_height": 720,
                },
            },
            {
                "name": "on_each_tick",
                "type": "camera_beat_source_probe_nodes:ReportsTheFrameEachTickReads",
            },
            {
                "name": "follower",
                "type": "camera_beat_source_probe_nodes:ReportsTheFrameItFollows",
            },
        ],
        "links": [
            {
                "source": {"node": "camera", "port": "video"},
                "target": {"node": "on_each_tick", "port": "frames"},
            },
            {
                "source": {"node": "camera", "port": "video"},
                "target": {"node": "follower", "port": "frames"},
            },
        ],
    }


def v4l2_ctl(camera_device: str, *arguments: str) -> None:
    subprocess.run(["v4l2-ctl", "-d", camera_device, *arguments], check=True)


@pytest.fixture
def vivid_at_720p_60_dropping_frames() -> Iterator[str]:
    """The `vivid` camera at 1280x720 NV12, 60 frames a second, dropping a share of its frames;
    its drops set back to none after."""
    no_camera = reason_this_rig_has_no_camera()
    if no_camera:
        pytest.skip(no_camera)
    if shutil.which("v4l2-ctl") is None:
        pytest.skip("v4l2-ctl, which sets the virtual camera's format and rate, is not installed")
    camera_device = the_camera_under_test()
    assert camera_device is not None
    controls = subprocess.run(
        ["v4l2-ctl", "-d", camera_device, "--list-ctrls"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    if "percentage_of_dropped_buffers" not in controls:
        pytest.skip(
            f"{camera_device} has no percentage_of_dropped_buffers control to drop frames by; "
            "name a vivid camera"
        )
    v4l2_ctl(
        camera_device,
        "--set-fmt-video=width=1280,height=720,pixelformat=NV12",
        "--set-parm=60",
        f"--set-ctrl=percentage_of_dropped_buffers={PERCENT_OF_FRAMES_THE_CAMERA_DROPS}",
    )
    try:
        yield camera_device
    finally:
        v4l2_ctl(camera_device, "--set-ctrl=percentage_of_dropped_buffers=0")


def the_reads_once_frames_arrive(reads: "list[dict]") -> "list[dict]":
    """The reads from the first that read a frame on: the beat anchors on the camera's first
    frame, and a run before it, on the timer or on the tick before the anchor, has none."""
    first = next(
        (index for index, read in enumerate(reads) if read["frame_tick"] is not None), None
    )
    assert first is not None, f"no run read a frame on a tick: {reads[:10]}"
    return reads[first:]


def assert_each_run_reads_the_frame_of_its_own_tick(name: str, reads: "list[dict]") -> None:
    ticks = [read["tick"] for read in reads]
    assert all(tick is not None for tick in ticks), f"every {name} run is on a tick: {reads}"
    assert all(earlier < later for earlier, later in zip(ticks, ticks[1:])), (
        f"{name} runs once on each tick, never twice on one: {ticks}"
    )
    not_on_their_own_tick = [
        (read["tick"], read["frame_tick"]) for read in reads if read["frame_tick"] != read["tick"]
    ]
    assert not not_on_their_own_tick, (
        f"{name} reads, on each tick, the frame written on that tick: {not_on_their_own_tick}"
    )


@pytest.mark.requires_gpu
@pytest.mark.rig_only_capability(reason="a camera")
def test_a_camera_drives_the_beat_so_frame_n_is_read_on_tick_n_and_its_drops_are_counted(
    start_tatolabd_running_project: StartTatolabdRunningProject,
    vivid_at_720p_60_dropping_frames: str,
    tmp_path: Path,
):
    """Mental-revert: a helper that waits on its timer instead of the published ticks runs on
    ticks no frame brought and reads a frame written on another; one that does not wake on each
    tick published runs on only some of the ticks the frames bring; a camera that writes outside
    the beat writes frames on no tick at all."""
    project = write_a_hand_written_graph_project(
        tmp_path / "project", graph_of_a_camera_driving_the_beat(vivid_at_720p_60_dropping_frames)
    )
    project_file = project.project_directory / PROJECT_FILE_NAME
    written = json.loads(project_file.read_text(encoding="utf-8"))
    project_file.write_text(
        json.dumps({**written, "clock": CLOCK_DRIVEN_BY_THE_CAMERA}), encoding="utf-8"
    )

    tatolabd = start_tatolabd_running_project(project.tatolab_run)
    tatolabd.await_the_latest_project_loaded()
    tatolabd.await_marker("FOLLOWER_READ", occurrence=RUNS_READ * 2)
    tatolabd.await_marker("CONTINUOUS_READ", occurrence=RUNS_READ * 2)
    continuous_reads = the_reads_once_frames_arrive(tatolabd.marker_payloads("CONTINUOUS_READ"))
    follower_reads = the_reads_once_frames_arrive(tatolabd.marker_payloads("FOLLOWER_READ"))
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    continuous_reads = continuous_reads[:RUNS_READ]
    follower_reads = follower_reads[:RUNS_READ]
    assert_each_run_reads_the_frame_of_its_own_tick("the continuous node", continuous_reads)
    assert_each_run_reads_the_frame_of_its_own_tick("the follower", follower_reads)

    # The follower reads each frame the camera writes, so the ticks it ran on are the ticks the
    # camera's frames brought; the continuous node runs on each of them, not on some.
    first_tick = max(continuous_reads[0]["tick"], follower_reads[0]["tick"])
    last_tick = min(continuous_reads[-1]["tick"], follower_reads[-1]["tick"])
    ticks_frames_brought = {
        read["tick"] for read in follower_reads if first_tick <= read["tick"] <= last_tick
    }
    ticks_the_continuous_node_ran_on = {read["tick"] for read in continuous_reads}
    ran_on = ticks_frames_brought & ticks_the_continuous_node_ran_on
    assert ticks_frames_brought and len(ran_on) * 100 >= len(ticks_frames_brought) * (
        100 - PERCENT_OF_TICKS_A_LATE_WAKE_MAY_PASS_OVER
    ), (
        f"the continuous node runs on each tick a frame brings: it ran on {len(ran_on)} of "
        f"{len(ticks_frames_brought)}, missing {sorted(ticks_frames_brought - ran_on)[:20]}"
    )

    skips_counted = 0
    for earlier, later in zip(continuous_reads, continuous_reads[1:]):
        passed_over = later["tick"] - earlier["tick"] - 1
        assert later["ticks_skipped"] == passed_over, (
            f"a run counts the ticks passed over since the one before: {earlier} then {later}"
        )
        skips_counted += passed_over
    assert skips_counted > 0, (
        f"the camera drops {PERCENT_OF_FRAMES_THE_CAMERA_DROPS}% of its frames, so ticks are "
        f"skipped: {[read['tick'] for read in continuous_reads]}"
    )
