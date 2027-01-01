# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' `Motion Blur` on `tatolabd`: two bright squares moving right are blurred on the GPU
and read back. Each smears by half its motion at 180 degrees, evenly both ways and with its light
kept, what a mask covers stays sharp, a slow post before a fast bar keeps its own smear, and with no motion or a shut shutter the picture comes back bit
for bit."""

import json
import shutil
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

import numpy
import pytest

import motion_blur_probe_nodes as probes
from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there
from test_core_nodes_color_grade import a_node

pytestmark = pytest.mark.requires_gpu

MOTION_BLUR = "imports/core-nodes/core_nodes.motion_blur:MotionBlur"
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
PICTURES_READ_TIMEOUT_SECONDS = 180.0

#: Each blur's shutter angle, the output of its source it blurs and what goes with it, by the marker
#: its picture is reported under.
BLURS = {
    "BLURRED_LIGHT": (180.0, "light", ("motion", "depth")),
    "BLURRED_WITHOUT_DEPTH": (180.0, "light", ("motion",)),
    "BLURRED_UNDER_A_MASK": (180.0, "light", ("motion", "depth", "mask")),
    "BLURRED_SRGB": (180.0, "srgb", ("motion", "depth")),
    "SHUT_LIGHT": (0.0, "light", ("motion", "depth")),
    "SHUT_SRGB": (0.0, "srgb", ("motion", "depth")),
    "NO_MOTION_LIGHT": (180.0, "light", ()),
    "POSTS_BEFORE_A_BAR": (180.0, "light", ("motion", "depth")),
}


def the_comp() -> "dict[str, Any]":
    source = a_node("squares", "nodes.motion_blur_probe_nodes:TwoMovingSquares")
    posts = a_node("posts", "nodes.motion_blur_probe_nodes:SlowPostsBeforeAFastBar")
    nodes, links = [source, posts], []

    def link(from_node: "dict[str, Any]", from_port: str, to_node: "dict[str, Any]", to_port: str) -> None:
        links.append(
            {
                "source": {"node": from_node["id"], "port": from_port},
                "target": {"node": to_node["id"], "port": to_port},
            }
        )

    for marker, (shutter_angle, blurred_output, companions) in BLURS.items():
        blur = a_node(marker.lower(), MOTION_BLUR, {"shutter_angle": shutter_angle})
        report = a_node(f"{marker.lower()}_report", "nodes.motion_blur_probe_nodes:ReportsPixels", {"marker": marker})
        nodes += [blur, report]
        blurred = posts if marker == "POSTS_BEFORE_A_BAR" else source
        link(blurred, blurred_output, blur, "picture")
        for companion in companions:
            link(blurred, companion, blur, companion)
        link(blur, "blurred", report, "picture")
    return {"asset": str(uuid.uuid4()), "display_name": "Main", "nodes": nodes, "links": links}


def write_the_project(project_directory: Path) -> TatolabRunOfAProject:
    for folder in ("comps", "nodes"):
        (project_directory / folder).mkdir(parents=True)
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(
        '[project]\nname = "two-squares-blurred"\nversion = "0.1.0"\nrequires-python = ">=3.12"\n'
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


def test_moving_squares_smear_by_the_shutter_but_for_what_a_mask_covers_and_a_shut_one_changes_nothing(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    """Fail-without-fix: a gather off by a tile or with a sign turned over smears to one side or not
    at all, a mask that is not read smears both squares, a gather that takes the nearer of two
    samples for the farther smears a post as far as the bar behind it, and a picture taken through
    light and back with the shutter shut may round off its levels."""
    tatolabd = start_tatolabd_running_project(write_the_project(tmp_path / "two-squares-blurred"))
    ended_load = tatolabd.project_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    reported = tatolabd.await_every_marker(*BLURS, timeout=PICTURES_READ_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    for marker, observation in reported.items():
        assert "failure" not in observation, f"{marker}: {observation['failure']}"
    picture = {marker: numpy.asarray(observation["pixels"]) for marker, observation in reported.items()}

    light, srgb = probes.the_light().astype(numpy.float64), probes.the_srgb().astype(numpy.float64)
    assert numpy.array_equal(picture["SHUT_LIGHT"], light)
    assert numpy.array_equal(picture["NO_MOTION_LIGHT"], light)
    assert numpy.array_equal(picture["SHUT_SRGB"], srgb)

    rows = slice(probes.SQUARE_TOP + 4, probes.SQUARE_TOP + probes.SQUARE_SIDE - 4)

    def across_the_square_at(marker: str, left: int) -> numpy.ndarray:
        """The light from 12 pixels left of a square to 12 right of it, averaged down its rows."""
        return picture[marker][rows, left - 12 : left + probes.SQUARE_SIDE + 12, 0].mean(axis=0)

    # Half of `MOVED` is smeared over, so half of that each way.
    reach = int(probes.MOVED / 4)
    for marker in ("BLURRED_LIGHT", "BLURRED_WITHOUT_DEPTH"):
        for left in (probes.LEFT_SQUARE_LEFT, probes.RIGHT_SQUARE_LEFT):
            smeared = across_the_square_at(marker, left) / probes.SQUARE_LIGHT
            assert smeared[: 12 - reach - 1].max() == 0.0 and smeared[12 + probes.SQUARE_SIDE + reach + 1 :].max() == 0.0
            assert 0.05 < smeared[12 - 2] < 0.5 < smeared[12 + 2] < 0.95, f"{marker}: {smeared}"
            assert 0.05 < smeared[-12 + 1] < 0.5 < smeared[-12 - 3] < 0.95, f"{marker}: {smeared}"
            assert smeared.sum() == pytest.approx(probes.SQUARE_SIDE, rel=0.04), f"{marker}: its light is not kept"

    masked = picture["BLURRED_UNDER_A_MASK"]
    assert numpy.array_equal(masked[:, probes.WIDTH // 2 + 8 :], light[:, probes.WIDTH // 2 + 8 :])
    assert numpy.allclose(masked[:, :80], picture["BLURRED_LIGHT"][:, :80])

    smeared_srgb = across_the_square_at("BLURRED_SRGB", probes.LEFT_SQUARE_LEFT) / 255.0
    in_light = across_the_square_at("BLURRED_LIGHT", probes.LEFT_SQUARE_LEFT) / probes.SQUARE_LIGHT
    assert smeared_srgb[12 - 2] > in_light[12 - 2], "blurred in light, an edge is brighter once encoded"
    assert reported["BLURRED_SRGB"]["format"] == "rgba8_unorm" and reported["BLURRED_LIGHT"]["format"] == "rgba16_float"

    posts = picture["POSTS_BEFORE_A_BAR"]
    posts_reach = int(probes.POSTS_MOVED / 4)
    around_the_posts = numpy.ones(posts.shape[:2], dtype=bool)
    for rows, columns in probes.POSTS:
        around_the_posts[rows, columns.start - posts_reach - 1 : columns.stop + posts_reach + 1] = False
    assert posts[around_the_posts, 0].max() == 0.0, "a post smears no farther than its own motion"
    drawn = probes.the_posts_light().astype(numpy.float64)
    for color in (0, 2):
        assert posts[..., color].sum() == pytest.approx(drawn[..., color].sum(), rel=0.01), "each keeps its light"
    assert numpy.array_equal(posts[..., 1], drawn[..., 1]), "what does not move beside what does stays sharp"
