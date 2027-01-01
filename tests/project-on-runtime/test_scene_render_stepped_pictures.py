# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render draws identical pictures for identical steps of a stepped clock.

The stand-in scene is drawn by Scene Render on an unpaced stepped clock. Once it draws every surface
through the shader it builds behind the picture, its camera moves through its time samples, with
anti-aliasing, reflections, bounced light and shadows on, and every picture from there on is hashed
by the project time it carries. Two runs on one device draw the same pictures at the same project
times. On a device and host CPU `scene_render_stepped_picture_hashes.json` records, they are also
the recorded pictures, so a change to how Scene Render's work reaches the GPU that changes a
picture fails here. The host CPU is part of the key because lavapipe compiles its shaders for the
CPU it runs on.
"""

import json
import os
import platform
import re
import warnings
from collections.abc import Callable
from pathlib import Path
from typing import TypeVar

import pytest

from conftest import TatolabdUnderTest
from scene_render_frame_program_waits import await_a_steady_picture_drawn_through_every_kernel
from scene_render_stepped_probes import PICTURES_HASHED
from scene_render_stepped_stand_in_scene import write_the_stand_in_scene
from scene_render_stepped_projects import (
    INPUT_VALUES_STARTING_THE_CAMERA,
    the_stand_in_scene_drawn_on_a_stepped_clock,
)
from project_runs_on_tatolabd import write_a_one_comp_project_of_a_suite_comp_function
from test_moq_gateway_nodes import set_input_values_while_playing

pytestmark = pytest.mark.requires_gpu

PICTURES_REPORTED_TIMEOUT_SECONDS = 600.0
RECORDED_HASHES = Path(__file__).with_name("scene_render_stepped_picture_hashes.json")
#: Set to 1 to record this device's pictures in `RECORDED_HASHES` once two runs agree, as a
#: change that means to change what Scene Render draws does.
RECORD_ENVIRONMENT_VARIABLE = "STREAMLIB_RECORD_STEPPED_SCENE_RENDER_PICTURES"
SELECTED_DEVICE_LOG_LINE = re.compile(r"Selected Vulkan device: (.+?) \(type:")
#: How the Vulkan device that draws on the CPU, lavapipe, names itself.
DEVICE_DRAWING_ON_THE_CPU = "llvmpipe"
#: What a node's log says of a tick that outlasted the engine's wait for it.
A_TICK_WAS_NOT_ANSWERED = re.compile(r"tick \d+ was not answered: ")

Drawn = TypeVar("Drawn")


def host_cpu_model() -> str:
    """The model of the CPU this test, and the runtime it starts, run on."""
    cpu_information = Path("/proc/cpuinfo")
    if cpu_information.is_file():
        for line in cpu_information.read_text(encoding="utf-8").splitlines():
            name, _, value = line.partition(":")
            if name.strip() == "model name":
                return value.strip()
    return platform.processor() or platform.machine()


def await_every_surface_drawn_through_its_shader(tatolabd: TatolabdUnderTest) -> str:
    """The id of a run's project of `the_stand_in_scene_drawn_on_a_stepped_clock`, once it draws
    every surface through its shader, its camera standing still."""
    project_id = tatolabd.await_the_latest_project_loaded()
    await_a_steady_picture_drawn_through_every_kernel(tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS)
    return project_id


def pictures_hashed_once_the_camera_moves(tatolabd: TatolabdUnderTest, project_id: str) -> "list[dict]":
    """Start the camera of the project `project_id`, which draws every surface through its shader,
    and answer the pictures hashed from there on."""
    set_input_values_while_playing(
        tatolabd.local_api_client(),
        project_id,
        INPUT_VALUES_STARTING_THE_CAMERA,
        each_node_takes_its_own_at_once=True,
    )
    reported = tatolabd.await_marker("PROBE_RESULT", timeout=PICTURES_REPORTED_TIMEOUT_SECONDS)
    assert "failure" not in reported, reported["failure"]
    return reported["pictures"]


def of_a_run_with_every_tick_answered(
    drawn_by_a_run: "Callable[[Path], tuple[TatolabdUnderTest, Drawn]]", project_directory: Path
) -> "tuple[TatolabdUnderTest, Drawn]":
    """What `drawn_by_a_run` answers of a run in `project_directory`, or of a second one where a tick
    of the first was not answered on lavapipe: it compiles the kernels tracing the bounced light as
    the first tick runs them, which can outlast the engine's wait, and keeps them for the next run.
    Any other device, and a second run, is answered as it drew."""
    tatolabd, drawn = drawn_by_a_run(project_directory)
    on_the_cpu = any(
        device.startswith(DEVICE_DRAWING_ON_THE_CPU)
        for device in SELECTED_DEVICE_LOG_LINE.findall(tatolabd.stderr_text)
    )
    if on_the_cpu and A_TICK_WAS_NOT_ANSWERED.search(tatolabd.stderr_text):
        return drawn_by_a_run(project_directory.with_name(f"{project_directory.name}-again"))
    return tatolabd, drawn


def pictures_of_one_run(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", project_directory: Path
) -> "tuple[str, list[dict]]":
    """The device a run drew on and each picture it hashed: its project time after the first
    picture's, its shape and its SHA-256. A stepped clock starts at the machine's time, so only
    project time between pictures repeats from run to run."""

    def drawn_by_a_run(directory: Path) -> "tuple[TatolabdUnderTest, list[dict]]":
        run = write_a_one_comp_project_of_a_suite_comp_function(
            directory, the_stand_in_scene_drawn_on_a_stepped_clock
        )
        write_the_stand_in_scene(directory)
        tatolabd = start_tatolabd_running_project(run)
        project_id = await_every_surface_drawn_through_its_shader(tatolabd)
        pictures = pictures_hashed_once_the_camera_moves(tatolabd, project_id)
        tatolabd.interrupt()
        tatolabd.await_clean_exit()
        return tatolabd, pictures

    tatolabd, pictures = of_a_run_with_every_tick_answered(drawn_by_a_run, project_directory)
    devices = set(SELECTED_DEVICE_LOG_LINE.findall(tatolabd.stderr_text))
    assert len(devices) == 1, f"one run draws on one device, and this one named {sorted(devices)}"
    first_project_time_ns = pictures[0]["project_time_ns"]
    return devices.pop(), [
        {
            "since_the_first_picture_ns": picture["project_time_ns"] - first_project_time_ns,
            "shape": picture["shape"],
            "sha256": picture["sha256"],
        }
        for picture in pictures
    ]


def test_identical_steps_of_a_stepped_clock_draw_identical_pictures(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    device, first = pictures_of_one_run(start_tatolabd_running_project, tmp_path / "first-run")
    device_again, second = pictures_of_one_run(start_tatolabd_running_project, tmp_path / "second-run")

    assert device_again == device
    assert len(first) == len(second) == PICTURES_HASHED
    differing = [
        (earlier, later) for earlier, later in zip(first, second, strict=True) if earlier != later
    ]
    assert not differing, (
        f"{len(differing)} of {PICTURES_HASHED} pictures differ between two runs on {device}; "
        f"the first: {differing[0]}"
    )
    drawn = {picture["sha256"] for picture in first}
    assert len(drawn) > PICTURES_HASHED // 2, (
        f"the moving camera draws a new picture each step, and only {len(drawn)} of "
        f"{PICTURES_HASHED} differ"
    )

    recorded_document = json.loads(RECORDED_HASHES.read_text(encoding="utf-8"))
    recorded_pictures_by_device = recorded_document["pictures_by_device"]
    device_on_this_host = f"{device} on {host_cpu_model()}"
    if os.environ.get(RECORD_ENVIRONMENT_VARIABLE) == "1":
        recorded_pictures_by_device[device_on_this_host] = first
        RECORDED_HASHES.write_text(json.dumps(recorded_document, indent=2) + "\n", encoding="utf-8")
        return
    if device_on_this_host not in recorded_pictures_by_device:
        warnings.warn(
            f"{RECORDED_HASHES.name} records no pictures for {device_on_this_host}, so only the two "
            f"runs were compared; set {RECORD_ENVIRONMENT_VARIABLE}=1 to record them",
            stacklevel=1,
        )
        return
    assert first == recorded_pictures_by_device[device_on_this_host], (
        f"{device_on_this_host} draws other pictures than {RECORDED_HASHES.name} records for it; "
        f"if the change means to change them, set {RECORD_ENVIRONMENT_VARIABLE}=1 to record them"
    )
