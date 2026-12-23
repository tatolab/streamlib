# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`OutputTransform`, `ColorTransform`, `ColorGrade` and `AlphaOverCompositor` draw identical
pictures for identical steps of a stepped clock.

One project takes a cycle of scene-linear pictures through each node, the compositor laying a
mask a quarter as fast and a second picture over the graded one, and hashes a whole cycle of what
each hands on. Two runs on one device draw the same pictures. On a device and host CPU
`stepped_color_and_composite_picture_hashes.json` records, they are also the recorded pictures, so
a change to how a node's work reaches the GPU that changes a picture fails here; on one it does not
record, the test is skipped once the two runs agree.
"""

import hashlib
import json
import os
import shutil
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_clock_of_a_suite_comp import stepped_project_clock
from project_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there
from stepped_color_and_composite_nodes import HEIGHT, PICTURES_IN_A_CYCLE, STEP_MS, WIDTH
from test_core_nodes_color_grade import a_cube_text, a_node
from test_scene_render_stepped_pictures import SELECTED_DEVICE_LOG_LINE, host_cpu_model

pytestmark = pytest.mark.requires_gpu

SUITE_DIRECTORY = Path(__file__).resolve().parent
COMPOSITOR_PACKAGE = SUITE_DIRECTORY.parents[1] / "packages" / "tatolab-compositor"
NODES_MODULE = "stepped_color_and_composite_nodes"
CORE_NODES = "imports/core-nodes/core_nodes"
RECORDED_HASHES = SUITE_DIRECTORY / "stepped_color_and_composite_picture_hashes.json"
#: Set to 1 to record this device's pictures in `RECORDED_HASHES` once two runs agree, as a
#: change that means to change what a node draws does.
RECORD_ENVIRONMENT_VARIABLE = "STREAMLIB_RECORD_STEPPED_COLOR_AND_COMPOSITE_PICTURES"
#: The project's first load makes its venv.
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
PICTURES_HASHED_TIMEOUT_SECONDS = 300.0

#: The output each hasher reads, as the node and its port, by the marker it reports under.
HASHED_OUTPUT_BY_MARKER = {
    "OUTPUT_TRANSFORM_PICTURES": ("output_transform", "displayed"),
    "COLOR_TRANSFORM_PICTURES": ("color_transform", "changed"),
    "COLOR_GRADE_PICTURES": ("color_grade", "graded"),
    "COMPOSITOR_PICTURES": ("compositor", "video"),
}


def the_comp(look_asset: str) -> "dict[str, Any]":
    nodes = [
        a_node("source", f"nodes.{NODES_MODULE}:LightAndItsSlowerMask"),
        a_node("output_transform", f"{CORE_NODES}.output_transform:OutputTransform"),
        a_node("color_transform", f"{CORE_NODES}.color_transform:ColorTransform"),
        a_node(
            "color_grade",
            f"{CORE_NODES}.color_grade:ColorGrade",
            {"saturation": 1.4, "shadows": 0.8, "look": {"asset": look_asset}, "look_strength": 0.6},
        ),
        a_node(
            "compositor",
            "tatolab.compositor.alpha_over_compositor:AlphaOverCompositor",
            {
                "width": WIDTH,
                "height": HEIGHT,
                "layers.1.x": 9,
                "layers.1.y": 4,
                "layers.1.opacity": 0.75,
                "layers.2.x": -40,
                "layers.2.y": 11,
                "layers.2.opacity": 0.5,
            },
        ),
        *(
            a_node(f"hashes_{node}", f"nodes.{NODES_MODULE}:HashesOneCycle", {"marker": marker})
            for marker, (node, _) in HASHED_OUTPUT_BY_MARKER.items()
        ),
    ]
    id_of = {placed["name"]: placed["id"] for placed in nodes}
    links = [
        ("source", "light", "output_transform", "picture"),
        ("source", "light", "color_transform", "picture"),
        ("output_transform", "displayed", "color_grade", "video"),
        ("color_grade", "graded", "compositor", "layers.0.picture"),
        ("source", "mask", "compositor", "layers.1.picture"),
        ("output_transform", "displayed", "compositor", "layers.2.picture"),
        *((node, port, f"hashes_{node}", "picture") for node, port in HASHED_OUTPUT_BY_MARKER.values()),
    ]
    return {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": nodes,
        "links": [
            {
                "source": {"node": id_of[source], "port": source_port},
                "target": {"node": id_of[target], "port": target_port},
            }
            for source, source_port, target, target_port in links
        ],
    }


def write_the_project(project_directory: Path) -> TatolabRunOfAProject:
    for folder in ("comps", "nodes", "looks"):
        (project_directory / folder).mkdir(parents=True)
    write_the_project_file_unless_there(
        project_directory, clock=stepped_project_clock(step_ns=STEP_MS * 1_000_000)
    )
    (project_directory / "pyproject.toml").write_text(
        "[project]\n"
        'name = "stepped-color-and-composite"\n'
        'version = "0.1.0"\n'
        'requires-python = ">=3.12"\n'
        'dependencies = ["tatolab-sdk", "tatolab-compositor", "numpy>=2.1"]\n\n'
        "[tool.uv.sources]\n"
        f"tatolab-compositor = {{ path = {json.dumps(str(COMPOSITOR_PACKAGE))}, editable = true }}\n",
        encoding="utf-8",
    )
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    shutil.copy(SUITE_DIRECTORY / f"{NODES_MODULE}.py", project_directory / "nodes")
    look = a_cube_text().encode("utf-8")
    look_asset = str(uuid.uuid4())
    (project_directory / "looks" / "swap.cube").write_bytes(look)
    (project_directory / "looks" / "swap.cube.asset.json").write_text(
        json.dumps(
            {
                "asset": look_asset,
                "content_byte_len": len(look),
                "content_sha256": hashlib.sha256(look).hexdigest(),
                "import_settings": {},
                "kind": "data",
            }
        ),
        encoding="utf-8",
    )
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(the_comp(look_asset), indent=2) + "\n", encoding="utf-8"
    )
    return TatolabRunOfAProject(working_directory=project_directory)


def pictures_of_one_run(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", project_directory: Path
) -> "tuple[str, dict[str, list[str]]]":
    """The device a run drew on, and by marker the hash of each picture of a cycle."""
    tatolabd = start_tatolabd_running_project(write_the_project(project_directory))
    ended_load = tatolabd.project_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    reported = tatolabd.await_every_marker(*HASHED_OUTPUT_BY_MARKER, timeout=PICTURES_HASHED_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    for marker, observation in reported.items():
        assert "failure" not in observation, f"{marker}: {observation['failure']}"
    devices = set(SELECTED_DEVICE_LOG_LINE.findall(tatolabd.stderr_text))
    assert len(devices) == 1, f"one run draws on one device, and this one named {sorted(devices)}"
    return devices.pop(), {marker: observation["sha256_by_place"] for marker, observation in reported.items()}


def test_identical_steps_draw_identical_color_and_composite_pictures(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    """Mental-revert: have the compositor lay a mask of another step, a grade skip a pass or a
    transform read the picture before, and that output's hashes differ from the recorded ones."""
    device, first = pictures_of_one_run(start_tatolabd_running_project, tmp_path / "first-run")
    device_again, second = pictures_of_one_run(start_tatolabd_running_project, tmp_path / "second-run")

    assert device_again == device
    for marker, hashes in first.items():
        differing = [place for place in range(PICTURES_IN_A_CYCLE) if hashes[place] != second[marker][place]]
        assert not differing, f"{marker}: places {differing} of the cycle differ between two runs on {device}"
        assert len(set(hashes)) == PICTURES_IN_A_CYCLE, f"{marker}: the light moves, so each picture is its own"

    recorded_document = json.loads(RECORDED_HASHES.read_text(encoding="utf-8"))
    recorded_by_device = recorded_document["pictures_by_device"]
    device_on_this_host = f"{device} on {host_cpu_model()}"
    if os.environ.get(RECORD_ENVIRONMENT_VARIABLE) == "1":
        recorded_by_device[device_on_this_host] = first
        RECORDED_HASHES.write_text(json.dumps(recorded_document, indent=2) + "\n", encoding="utf-8")
        return
    if device_on_this_host not in recorded_by_device:
        pytest.skip(
            f"{RECORDED_HASHES.name} records no pictures for {device_on_this_host}: two runs drew the "
            f"same ones, compared with no recorded ones; set {RECORD_ENVIRONMENT_VARIABLE}=1 to record them"
        )
    recorded = recorded_by_device[device_on_this_host]
    changed = [marker for marker in first if first[marker] != recorded.get(marker)]
    assert not changed, (
        f"{device_on_this_host} draws other pictures than {RECORDED_HASHES.name} records for {changed}; "
        f"if the change means to change them, set {RECORD_ENVIRONMENT_VARIABLE}=1 to record them"
    )
