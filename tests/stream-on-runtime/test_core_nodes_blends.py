# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' blends on `tatolabd`, with a see-through a: a white dot on transparent black, and
a b that is a gray halo around it on transparent black, as a blurred copy of the dot is;
and a patch where both are half see-through and colored.

Blend Add, Screen and Difference lay the halo's light where a is see-through, turning those
pixels as opaque as the light laid there, so the halo shows around the dot over black; Multiply
only darkens what a shows, so the halo leaves a see-through a as it was.
"""

import json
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

BLENDS_READ_TIMEOUT_SECONDS = 180.0

BLENDS_READ_MARKER = "BLENDS_READ"

SIDE = 32
DOT = (12, 20)
HALO = (8, 24)
HALO_GRAY = 100
#: A patch away from the halo where both pictures are half see-through and colored, so a blend
#: that reads a's color without its alpha lands on another pixel.
HALF_SEEN = (26, 30)
HALF_SEEN_A = (128, 64, 0, 128)
HALF_SEEN_B = (64, 128, 192, 128)

#: Where the reader looks, as (row, column).
PROBES = {
    "on_the_dot": (16, 16),
    "in_the_halo": (10, 10),
    "far_from_both": (2, 2),
    "half_seen": (28, 28),
}

#: An 8-bit store rounds once; a reference worked in floats can sit one step away.
CHANNEL_TOLERANCE = 1

WHITE = [255, 255, 255, 255]
TRANSPARENT = [0, 0, 0, 0]
#: The halo's light laid on transparent black: white, as opaque as the gray is bright, so it
#: shows the halo's gray over black.
HALO_LAID_ON_NOTHING = [255, 255, 255, HALO_GRAY]

EXPECTED = {
    "BlendAdd": {
        "on_the_dot": WHITE,
        "in_the_halo": HALO_LAID_ON_NOTHING,
        "far_from_both": TRANSPARENT,
        "half_seen": [140, 140, 140, 176],
    },
    "BlendScreen": {
        "on_the_dot": WHITE,
        "in_the_halo": HALO_LAID_ON_NOTHING,
        "far_from_both": TRANSPARENT,
        "half_seen": [128, 128, 140, 176],
    },
    "BlendDifference": {
        "on_the_dot": [255 - HALO_GRAY] * 3 + [255],
        "in_the_halo": HALO_LAID_ON_NOTHING,
        "far_from_both": TRANSPARENT,
        "half_seen": [47, 93, 140, 176],
    },
    "BlendMultiply": {
        "on_the_dot": [HALO_GRAY] * 3 + [255],
        "in_the_halo": TRANSPARENT,
        "far_from_both": TRANSPARENT,
        "half_seen": [80, 48, 0, 128],
    },
}

#: The reader's input each blend's result is linked into.
PORT_OF_EACH_BLEND = {
    "BlendAdd": "blend_add",
    "BlendScreen": "blend_screen",
    "BlendDifference": "blend_difference",
    "BlendMultiply": "blend_multiply",
}

PYPROJECT = """\
[project]
name = "blends-over-a-see-through-picture"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["tatolab-stream", "numpy>=2.1"]
"""

NODES_OF_THE_PROJECT = f"""\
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
DOT = slice({DOT[0]}, {DOT[1]})
HALO = slice({HALO[0]}, {HALO[1]})
HALF_SEEN = slice({HALF_SEEN[0]}, {HALF_SEEN[1]})
PROBES = {json.dumps({name: list(spot) for name, spot in PROBES.items()})}
BLENDS = {json.dumps(list(EXPECTED))}
FRAMES_BEFORE_REPORTING = 5


def written(ctx, ring, pin, pixels):
    slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, SIDE, SIDE)
    slot.lock(read_only=False)
    try:
        slot.as_numpy()[:] = pixels
    finally:
        slot.unlock()
    pin.write(TextureToWrite.of_texture(slot, ColorInfo()))


@node.meta(description="Writes a white dot on transparent black, and a gray halo around it on transparent black.")
@node(execution="continuous", interval_ms=30)
def WritesADotAndItsHalo(
    *,
    dot: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    halo: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    dot_ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"], depth=2)
    halo_ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"], depth=2)
    dot_pixels = numpy.zeros((SIDE, SIDE, 4), dtype=numpy.uint8)
    dot_pixels[DOT, DOT] = (255, 255, 255, 255)
    halo_pixels = numpy.zeros((SIDE, SIDE, 4), dtype=numpy.uint8)
    halo_pixels[HALO, HALO] = ({HALO_GRAY}, {HALO_GRAY}, {HALO_GRAY}, 255)
    dot_pixels[HALF_SEEN, HALF_SEEN] = {HALF_SEEN_A}
    halo_pixels[HALF_SEEN, HALF_SEEN] = {HALF_SEEN_B}

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        written(ctx, dot_ring, dot, dot_pixels)
        written(ctx, halo_ring, halo, halo_pixels)

    return each_frame


@node.meta(description="Reports the pixels each blend's result holds at the probes.")
@node(execution="reactive")
def ReportsEachBlend(
    *,
    blend_add: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    blend_screen: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    blend_difference: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    blend_multiply: InputPin[Annotated[Texture, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    pins = {{"BlendAdd": blend_add, "BlendScreen": blend_screen, "BlendDifference": blend_difference, "BlendMultiply": blend_multiply}}
    frames_read = {{name: 0 for name in pins}}
    report = {{}}
    reported = False

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        if reported:
            return
        for name, pin in pins.items():
            picture = pin.read()
            if picture is None or name in report:
                continue
            frames_read[name] += 1
            if frames_read[name] < FRAMES_BEFORE_REPORTING:
                continue
            with ctx.gpu_limited_access.resolve_surface(picture.surface_id) as surface:
                surface.lock(read_only=True)
                pixels = surface.as_numpy().copy()
                surface.unlock()
            report[name] = {{probe: pixels[row, column].tolist() for probe, (row, column) in PROBES.items()}}
        if len(report) == len(pins):
            reported = True
            log.info("MARKER:{BLENDS_READ_MARKER} " + json.dumps(report))

    return each_frame
"""


def a_node(name: str, node_type: str) -> "dict[str, Any]":
    return {"id": str(uuid.uuid4()), "name": name, "type": node_type, "config": {}}


def a_stream_of_each_blend_over_a_see_through_dot() -> "dict[str, Any]":
    blends = [
        a_node(blend, f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.composite:{blend}")
        for blend in EXPECTED
    ]
    nodes = [
        a_node("pictures", "nodes.pictures:WritesADotAndItsHalo"),
        *blends,
        a_node("report", "nodes.pictures:ReportsEachBlend"),
    ]
    id_of = {placed["name"]: placed["id"] for placed in nodes}

    def link(
        source: str, source_port: str, target: str, target_port: str
    ) -> "dict[str, Any]":
        return {
            "source": {"node": id_of[source], "port": source_port},
            "target": {"node": id_of[target], "port": target_port},
        }

    links = []
    for blend in EXPECTED:
        links += [
            link("pictures", "dot", blend, "a"),
            link("pictures", "halo", blend, "b"),
            link(blend, "result", "report", PORT_OF_EACH_BLEND[blend]),
        ]
    return {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": nodes,
        "links": links,
    }


def test_the_lighting_blends_lay_b_s_light_where_a_is_see_through_and_multiply_keeps_a_s_alpha(
    start_tatolabd_running_stream: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Fail-without-fix: keeping a's alpha leaves the halo's pixels of Add, Screen and Difference
    at alpha 0, so none of the halo shows around the dot."""
    project_directory = tmp_path / "blends-over-a-see-through-picture"
    (project_directory / "streams").mkdir(parents=True)
    (project_directory / "nodes").mkdir()
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(PYPROJECT, encoding="utf-8")
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    (project_directory / "nodes" / "pictures.py").write_text(
        NODES_OF_THE_PROJECT, encoding="utf-8"
    )
    (project_directory / "streams" / "main.graph.json").write_text(
        json.dumps(a_stream_of_each_blend_over_a_see_through_dot(), indent=2) + "\n",
        encoding="utf-8",
    )

    tatolabd = start_tatolabd_running_stream(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    ended_load = tatolabd.stream_runs[-1].action_once_ended(
        timeout=PROJECT_LOAD_TIMEOUT_SECONDS
    )
    assert ended_load["state"] == "done", ended_load
    [listed] = tatolabd.local_api_client().list_open_projects()
    assert listed["failed_because"] is None, listed

    read = tatolabd.await_marker(
        BLENDS_READ_MARKER, timeout=BLENDS_READ_TIMEOUT_SECONDS
    )
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    for blend, probes in EXPECTED.items():
        for probe, expected in probes.items():
            pixel = read[blend][probe]
            assert all(
                abs(got - want) <= CHANNEL_TOLERANCE
                for got, want in zip(pixel, expected, strict=True)
            ), (
                blend,
                probe,
                pixel,
                expected,
                read,
            )
