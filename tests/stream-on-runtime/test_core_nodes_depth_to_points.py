# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' `DepthToPoints` on `tatolabd`: a colour picture, its depth and a mask drawn as a
cloud of points, seen straight on, where every point lands back on its own pixel; turned by
Orbit and Tilt; and straight on with its depth edges cut.

The scene is a near red square in the upper right of a far blue background, with the mask's left
strip black. Straight on, the points are drawn large, so each dot spills onto its neighbours:
past the square's lower and right edges a far blue dot is drawn after the near red one that
spills there, and only the depth test keeps the red. Turned, only the square is drawn, and it
lands where the same lift, turn and projection, worked here, put it. With the edges cut, the
points either side of a depth jump are left out.

The project places `DepthToPoints` from the copy of Core Nodes the runtime unit carries, beside
nodes of its own that write the three pictures and read the points back.
"""

import json
import math
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from stream_runs_on_tatolabd import (
    TatolabRunOfAProject,
    write_the_project_file_unless_there,
)

pytestmark = pytest.mark.requires_gpu

CORE_NODES_IMPORT_FOLDER = "imports/core-nodes"

#: The project's first load makes its venv.
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0

POINTS_READ_TIMEOUT_SECONDS = 180.0

POINTS_READ_MARKER = "DEPTH_TO_POINTS_READ"

SIDE = 64
SQUARE_ROWS = (12, 27)
SQUARE_COLUMNS = (36, 51)
MASKED_COLUMNS = 8
POINT_SIZE = 9.0

NEAR = 0.5
FAR = 3.0
FIELD_OF_VIEW_DEGREES = 60.0
TURNED_ORBIT_DEGREES = -60.0
TURNED_TILT_DEGREES = 20.0
TURNED_POINT_SIZE = 3.0

#: Where the reader looks in the picture seen straight on, as (row, column), and the colour each
#: pixel must hold. The square is off centre both ways, so a picture flipped either way fails.
PROBES = {
    "inside_the_square": ((20, 44), "red"),
    "below_the_square": ((SQUARE_ROWS[1] + 3, 44), "red"),
    "right_of_the_square": ((20, SQUARE_COLUMNS[1] + 3), "red"),
    "above_the_square": ((SQUARE_ROWS[0] - 3, 44), "red"),
    "far_background": ((50, 20), "blue"),
    "where_a_flip_would_put_the_square": ((63 - 20, 63 - 44), "blue"),
    "inside_the_mask_strip": ((32, 1), "transparent"),
}


def where_a_pixel_at_nearness_lands(row: int, column: int, nearness: float) -> "tuple[float, float]":
    """The (row, column) the turned picture draws the point of a depth pixel at, worked as the
    node's vertex stage works it: lifted along its ray, turned about Near by Orbit then Tilt, and
    projected through the same field of view."""
    tan_half = math.tan(math.radians(FIELD_OF_VIEW_DEGREES) / 2.0)
    metres = 1.0 / (1.0 / FAR + (1.0 / NEAR - 1.0 / FAR) * nearness)
    u, v = (column + 0.5) / SIDE, (row + 0.5) / SIDE
    x, y, z = (u * 2 - 1) * tan_half * metres, (1 - v * 2) * tan_half * metres, -metres
    z += NEAR
    orbit, tilt = math.radians(TURNED_ORBIT_DEGREES), math.radians(TURNED_TILT_DEGREES)
    x, z = x * math.cos(orbit) + z * math.sin(orbit), -x * math.sin(orbit) + z * math.cos(orbit)
    y, z = y * math.cos(tilt) - z * math.sin(tilt), y * math.sin(tilt) + z * math.cos(tilt)
    ahead = -(z - NEAR)
    ndc_x, ndc_y = x / (tan_half * ahead), -y / (tan_half * ahead)
    return (ndc_y + 1) / 2 * SIDE - 0.5, (ndc_x + 1) / 2 * SIDE - 0.5


def turned_probes() -> "dict[str, tuple[tuple[int, int], str]]":
    """In the turned picture: the square's middle lands red where the turn puts it, and the
    pixel it stood on straight on, past every turned dot, is left transparent."""
    landed = [
        where_a_pixel_at_nearness_lands(row, column, 1.0)
        for row in SQUARE_ROWS
        for column in SQUARE_COLUMNS
    ]
    middle_row, middle_column = where_a_pixel_at_nearness_lands(20, 44, 1.0)
    reach = TURNED_POINT_SIZE / 2 + 1
    rows = (min(r for r, _ in landed) - reach, max(r for r, _ in landed) + reach)
    columns = (min(c for _, c in landed) - reach, max(c for _, c in landed) + reach)
    left_behind = (20, SQUARE_COLUMNS[1])
    assert not (
        rows[0] <= left_behind[0] <= rows[1] and columns[0] <= left_behind[1] <= columns[1]
    ), "the turn must move the square off the pixel the probe reads"
    return {
        "the_turned_square": ((round(middle_row), round(middle_column)), "red"),
        "where_the_square_stood": (left_behind, "transparent"),
    }


TURNED_PROBES = turned_probes()

#: In the picture whose edges are cut, seen straight on with one-pixel points: the square's
#: inside and the far background stay, and the points either side of its lower edge, where depth
#: jumps from near to far, are left out.
EDGES_CUT_PROBES = {
    "inside_the_square": ((20, 44), "red"),
    "the_squares_lower_edge": ((SQUARE_ROWS[1], 44), "transparent"),
    "just_below_the_square": ((SQUARE_ROWS[1] + 1, 44), "transparent"),
    "far_background": ((50, 20), "blue"),
}

PROBES_OF_EACH_PICTURE = {
    "straight_on": PROBES,
    "turned": TURNED_PROBES,
    "edges_cut": EDGES_CUT_PROBES,
}

PYPROJECT = """\
[project]
name = "a-point-cloud"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["tatolab-stream", "numpy>=2.1"]
"""

NODES_OF_THE_PROJECT = f'''\
import json
from typing import Annotated, Callable

import numpy

from tatolab.stream import (
    ColorInfo,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

SIDE = {SIDE}
SQUARE = (slice({SQUARE_ROWS[0]}, {SQUARE_ROWS[1] + 1}), slice({SQUARE_COLUMNS[0]}, {SQUARE_COLUMNS[1] + 1}))
PROBES_OF_EACH_PICTURE = {json.dumps({
    picture: {name: list(spot) for name, (spot, _) in probes.items()}
    for picture, probes in PROBES_OF_EACH_PICTURE.items()
})}
FRAMES_BEFORE_REPORTING = 5


def colour_pixels():
    pixels = numpy.zeros((SIDE, SIDE, 4), dtype=numpy.uint8)
    pixels[:, :] = (0, 0, 255, 255)
    pixels[SQUARE] = (255, 0, 0, 255)
    return pixels


def depth_values():
    values = numpy.zeros((SIDE, SIDE), dtype=numpy.float32)
    values[SQUARE] = 1.0
    return values


def mask_values():
    values = numpy.full((SIDE, SIDE), 255, dtype=numpy.uint8)
    values[:, :{MASKED_COLUMNS}] = 0
    return values


def square_mask_values():
    values = numpy.zeros((SIDE, SIDE), dtype=numpy.uint8)
    values[SQUARE] = 255
    return values


def written(ctx, ring, pin, values):
    slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, SIDE, SIDE)
    slot.lock(read_only=False)
    try:
        slot.as_numpy()[:] = values
    finally:
        slot.unlock()
    pin.write(TextureToWrite.of_texture(slot, ColorInfo()))


@node.meta(description="Writes a red square on blue, its depth and a mask with a black strip.")
@node(execution="continuous", interval_ms=30)
def WritesASceneWithItsDepthAndMask(
    *,
    colour: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    depth: OutputPin[Annotated[Texture, TexturePixelFormats("r32_float")]],
    mask: OutputPin[Annotated[Texture, TexturePixelFormats("r8_unorm")]],
    square_mask: OutputPin[Annotated[Texture, TexturePixelFormats("r8_unorm")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    colour_ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"], depth=2)
    depth_ring = NodeOutputTextureRing("r32_float", ["texture_binding"], depth=2)
    mask_ring = NodeOutputTextureRing("r8_unorm", ["texture_binding"], depth=2)
    square_mask_ring = NodeOutputTextureRing("r8_unorm", ["texture_binding"], depth=2)

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        written(ctx, colour_ring, colour, colour_pixels())
        written(ctx, mask_ring, mask, mask_values())
        written(ctx, square_mask_ring, square_mask, square_mask_values())
        written(ctx, depth_ring, depth, depth_values())

    return each_frame


@node.meta(description="Reports the pixels each points picture holds at its probes.")
@node(execution="reactive")
def ReportsThePointsItReads(
    *,
    straight_on: InputPin[
        Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("newest")]
    ],
    turned: InputPin[
        Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("newest")]
    ],
    edges_cut: InputPin[
        Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("newest")]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    pins = {{"straight_on": straight_on, "turned": turned, "edges_cut": edges_cut}}
    frames_read = {{name: 0 for name in pins}}
    report = {{}}
    reported = False

    def pixels_of(ctx, picture):
        with ctx.gpu_limited_access.resolve_surface(picture.surface_id) as surface:
            surface.lock(read_only=True)
            pixels = surface.as_numpy().copy()
            surface.unlock()
        return pixels

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        if reported:
            return
        for name, pin in pins.items():
            probes = PROBES_OF_EACH_PICTURE[name]
            picture = pin.read()
            if picture is None or name in report:
                continue
            frames_read[name] += 1
            if frames_read[name] < FRAMES_BEFORE_REPORTING:
                continue
            pixels = pixels_of(ctx, picture)
            report[name] = {{
                "extent": [picture.width, picture.height],
                "probes": {{
                    probe: pixels[row, column].tolist() for probe, (row, column) in probes.items()
                }},
                "drawn_in_the_mask_strip": int((pixels[:, :3, 3] > 0).sum()),
            }}
        if len(report) == len(pins):
            reported = True
            log.info("MARKER:{POINTS_READ_MARKER} " + json.dumps(report))

    return each_frame
'''

EXPECTED_PIXEL = {
    "red": [255, 0, 0, 255],
    "blue": [0, 0, 255, 255],
    "transparent": [0, 0, 0, 0],
}


def a_node(name: str, node_type: str, input_values: "dict[str, Any] | None" = None) -> "dict[str, Any]":
    placed: "dict[str, Any]" = {"id": str(uuid.uuid4()), "name": name, "type": node_type, "config": {}}
    if input_values is not None:
        placed["input_values"] = input_values
    return placed


def a_depth_to_points(name: str, **input_values: float) -> "dict[str, Any]":
    return a_node(
        name,
        f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.depth_to_points:DepthToPoints",
        {"near": NEAR, "far": FAR, "field_of_view": FIELD_OF_VIEW_DEGREES, **input_values},
    )


def a_stream_of_a_scene_drawn_as_points() -> "dict[str, Any]":
    nodes = [
        a_node("scene", "nodes.scene:WritesASceneWithItsDepthAndMask"),
        a_depth_to_points(
            "straight_on", orbit=0.0, tilt=0.0, point_size=POINT_SIZE, edge_cut=1.0
        ),
        a_depth_to_points(
            "turned",
            orbit=TURNED_ORBIT_DEGREES,
            tilt=TURNED_TILT_DEGREES,
            point_size=TURNED_POINT_SIZE,
            edge_cut=1.0,
        ),
        a_depth_to_points("edges_cut", orbit=0.0, tilt=0.0, point_size=1.0),
        a_node("report", "nodes.scene:ReportsThePointsItReads"),
    ]
    id_of = {placed["name"]: placed["id"] for placed in nodes}

    def link(source: str, source_port: str, target: str, target_port: str) -> "dict[str, Any]":
        return {
            "source": {"node": id_of[source], "port": source_port},
            "target": {"node": id_of[target], "port": target_port},
        }

    return {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": nodes,
        "links": [
            link("scene", "colour", "straight_on", "colour"),
            link("scene", "depth", "straight_on", "depth"),
            link("scene", "mask", "straight_on", "mask"),
            link("scene", "colour", "turned", "colour"),
            link("scene", "depth", "turned", "depth"),
            link("scene", "square_mask", "turned", "mask"),
            link("scene", "colour", "edges_cut", "colour"),
            link("scene", "depth", "edges_cut", "depth"),
            link("scene", "mask", "edges_cut", "mask"),
            link("straight_on", "points", "report", "straight_on"),
            link("edges_cut", "points", "report", "edges_cut"),
            link("turned", "points", "report", "turned"),
        ],
    }


def test_near_points_hide_far_ones_a_black_mask_draws_none_orbit_turns_the_cloud_and_edges_cut(
    start_tatolabd_running_stream: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Fail-without-fix: with no depth test the far blue dots drawn after the near red ones
    cover the square's lower and right edges; with no mask the strip is drawn blue; a picture
    flipped either way puts the square where the background should be; a turn about any other
    point or by other signs lands the square away from where the probe reads it; with no edge
    cut the points either side of the square's lower edge are drawn."""
    project_directory = tmp_path / "a-point-cloud"
    (project_directory / "streams").mkdir(parents=True)
    (project_directory / "nodes").mkdir()
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(PYPROJECT, encoding="utf-8")
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    (project_directory / "nodes" / "scene.py").write_text(NODES_OF_THE_PROJECT, encoding="utf-8")
    (project_directory / "streams" / "main.graph.json").write_text(
        json.dumps(a_stream_of_a_scene_drawn_as_points(), indent=2) + "\n",
        encoding="utf-8",
    )

    tatolabd = start_tatolabd_running_stream(TatolabRunOfAProject(working_directory=project_directory))
    ended_load = tatolabd.stream_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    [listed] = tatolabd.local_api_client().list_streams()
    assert listed["failed_because"] is None, listed

    read = tatolabd.await_marker(POINTS_READ_MARKER, timeout=POINTS_READ_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    for name, probes in PROBES_OF_EACH_PICTURE.items():
        picture = read[name]
        assert picture["extent"] == [SIDE, SIDE], read
        assert picture["probes"] == {
            probe: EXPECTED_PIXEL[colour] for probe, (_, colour) in probes.items()
        }, (name, read)
        assert picture["drawn_in_the_mask_strip"] == 0, (name, read)
