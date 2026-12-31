# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' `Bloom` on `tatolabd`: two bright squares bloomed on the GPU and read back. The
squares glow alike around themselves, in a picture of light and in an 8-bit one, what a mask
covers does not glow, streaks run along the rows alone, halation is red, and with no strength the
picture comes back bit for bit."""

import json
import shutil
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

import numpy
import pytest

import bloom_probe_nodes as probes
from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there
from test_core_nodes_color_grade import a_node

pytestmark = pytest.mark.requires_gpu

BLOOM = "imports/core-nodes/core_nodes.bloom:Bloom"
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
PICTURES_READ_TIMEOUT_SECONDS = 180.0

#: Each bloom's inputs and the source output it blooms, by the marker its picture is reported under.
BLOOMS = {
    "BLOOMED_LIGHT": ({"strength": 0.4, "threshold": 3.0}, "light"),
    "BLOOMED_UNDER_A_MASK": ({"strength": 0.4, "threshold": 3.0}, "light"),
    "BLOOMED_SRGB": ({"strength": 2.0, "threshold": 0.8}, "srgb"),
    "STREAKED_LIGHT": ({"strength": 0.0, "threshold": 3.0, "streaks": 1.0}, "light"),
    "HALATED_LIGHT": ({"strength": 0.0, "threshold": 3.0, "halation": 1.0}, "light"),
    "NOT_BLOOMED_LIGHT": ({"strength": 0.0}, "light"),
    "NOT_BLOOMED_SRGB": ({"strength": 0.0}, "srgb"),
}


def the_comp() -> "dict[str, Any]":
    source = a_node("squares", "nodes.bloom_probe_nodes:TwoBrightSquares")
    nodes, links = [source], []

    def link(from_node: "dict[str, Any]", from_port: str, to_node: "dict[str, Any]", to_port: str) -> None:
        links.append(
            {
                "source": {"node": from_node["id"], "port": from_port},
                "target": {"node": to_node["id"], "port": to_port},
            }
        )

    for marker, (input_values, bloomed_output) in BLOOMS.items():
        bloom = a_node(marker.lower(), BLOOM, input_values)
        report = a_node(f"{marker.lower()}_report", "nodes.bloom_probe_nodes:ReportsPixels", {"marker": marker})
        nodes += [bloom, report]
        link(source, bloomed_output, bloom, "picture")
        if marker == "BLOOMED_UNDER_A_MASK":
            link(source, "mask", bloom, "mask")
        link(bloom, "bloomed", report, "picture")
    return {"asset": str(uuid.uuid4()), "display_name": "Main", "nodes": nodes, "links": links}


def write_the_project(project_directory: Path) -> TatolabRunOfAProject:
    for folder in ("comps", "nodes"):
        (project_directory / folder).mkdir(parents=True)
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(
        '[project]\nname = "two-squares-bloomed"\nversion = "0.1.0"\nrequires-python = ">=3.12"\n'
        'dependencies = ["tatolab-sdk", "numpy>=2.1"]\n',
        encoding="utf-8",
    )
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    shutil.copy(Path(probes.__file__), project_directory / "nodes")
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(the_comp(), indent=2) + "\n", encoding="utf-8"
    )
    return TatolabRunOfAProject(working_directory=project_directory)


def test_bright_squares_glow_alike_but_for_what_a_mask_covers_and_no_strength_changes_nothing(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    """Fail-without-fix: a chain with a level drawn at another's size glows off to one side, a mask
    that is not read glows on both, and an sRGB picture taken through light and back at no
    strength may round off its levels."""
    tatolabd = start_tatolabd_running_project(write_the_project(tmp_path / "two-squares-bloomed"))
    ended_load = tatolabd.project_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    reported = tatolabd.await_every_marker(*BLOOMS, timeout=PICTURES_READ_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    for marker, observation in reported.items():
        assert "failure" not in observation, f"{marker}: {observation['failure']}"
    picture = {marker: numpy.asarray(observation["pixels"]) for marker, observation in reported.items()}

    light, srgb = probes.the_light().astype(numpy.float64), probes.the_srgb().astype(numpy.float64)
    assert reported["NOT_BLOOMED_LIGHT"]["format"] == reported["BLOOMED_LIGHT"]["format"] == "rgba16_float"
    assert reported["NOT_BLOOMED_SRGB"]["format"] == reported["BLOOMED_SRGB"]["format"] == "rgba8_unorm"
    assert numpy.array_equal(picture["NOT_BLOOMED_LIGHT"], light)
    assert numpy.array_equal(picture["NOT_BLOOMED_SRGB"], srgb)

    row = probes.SQUARE_TOP + probes.SQUARE_SIDE // 2
    left_of_the_left_square = (row, probes.LEFT_SQUARE_LEFT - 3)
    right_of_the_right_square = (row, probes.RIGHT_SQUARE_LEFT + probes.SQUARE_SIDE + 2)
    for marker, before in (("BLOOMED_LIGHT", light), ("BLOOMED_SRGB", srgb)):
        glow = (picture[marker] - before)[..., 0]
        assert glow[left_of_the_left_square] > max(0.1 * float(glow.max()), 0.1), f"{marker}: the square does not glow"
        assert glow[row, probes.LEFT_SQUARE_LEFT - 3] > glow[row, 2], f"{marker}: the glow does not fade"
        largest = float(numpy.abs(glow - glow[:, ::-1]).max())
        assert largest <= max(1.0 if marker == "BLOOMED_SRGB" else 0.0, 0.01 * float(glow.max())), (
            f"{marker}: a picture that is its own mirror image glows {largest} unlike its mirror image"
        )
        assert numpy.array_equal(picture[marker][..., 3], before[..., 3]), f"{marker}: its alpha changed"

    masked_glow = (picture["BLOOMED_UNDER_A_MASK"] - light)[..., 0]
    unmasked_glow = (picture["BLOOMED_LIGHT"] - light)[..., 0]
    assert masked_glow[left_of_the_left_square] > 0.9 * unmasked_glow[left_of_the_left_square]
    assert masked_glow[right_of_the_right_square] < 0.1 * unmasked_glow[right_of_the_right_square]

    streaks, halo = picture["STREAKED_LIGHT"] - light, picture["HALATED_LIGHT"] - light
    middle = probes.LEFT_SQUARE_LEFT + probes.SQUARE_SIDE // 2
    away = probes.SQUARE_SIDE + 10
    assert streaks[row, middle - away, 2] > 0.0, "no streak runs along the row"
    assert streaks[row, middle - away, 2] > 5.0 * streaks[row - away, middle, 2], "the streaks spread up"
    assert streaks[row, middle - away, 2] > streaks[row, middle - away, 0], "a streak is not in its color"
    assert halo[(*left_of_the_left_square, 0)] > 4.0 * halo[row, probes.LEFT_SQUARE_LEFT - 3, 1] > 0.0, "the halo is not red"
