# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' `ColourGrade` on `tatolabd`: a colour ramp graded on the GPU three ways and read
back. Left at neutral, the ramp comes back pixel for pixel. Graded with every primary and tone
control moved, it matches OCIO's own CPU result for the same settings. With a `.cube` look from
the project's assets at part strength, it matches OCIO's CPU result for the look mixed with the
graded picture by that strength.

The project places three `ColourGrade`s from the copy of Core Nodes the runtime unit carries,
beside nodes of its own that write the ramp and read each grade back.
"""

import hashlib
import json
import sys
import uuid
from collections.abc import Callable
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest

from conftest import TatolabdUnderTest
from stream_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there

# The grade's own transforms and settings, from the Core Nodes project, make the CPU reference.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "packages" / "tatolab-core-nodes"))
import PyOpenColorIO as OCIO  # noqa: E402
from core_nodes import colour_grade  # noqa: E402

pytestmark = pytest.mark.requires_gpu

CORE_NODES_IMPORT_FOLDER = "imports/core-nodes"
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
GRADES_READ_TIMEOUT_SECONDS = 180.0
GRADES_READ_MARKER = "COLOUR_GRADES_READ"

WIDTH = 32
HEIGHT = 24

#: Every primary and tone control moved off neutral.
GRADED = colour_grade.GradeControls(
    exposure=0.4,
    temperature=0.5,
    tint=-0.3,
    contrast=1.3,
    saturation=1.4,
    lift=0.03,
    gamma=1.2,
    gain=0.9,
    shadows=0.8,
    midtones=1.15,
    highlights=0.9,
)
#: A look at part strength, after a primary control.
LOOKED = colour_grade.GradeControls(saturation=0.7, look_strength=0.6)

#: How far a graded channel may be from OCIO's CPU result: the picture is held in 16-bit float
#: between passes, and each pass rounds there.
CHANNEL_TOLERANCE = 1


def colour_ramp() -> numpy.ndarray:
    """A `(HEIGHT, WIDTH, 4)` 8-bit picture whose pixels spread over the colour cube."""
    y, x = numpy.mgrid[0:HEIGHT, 0:WIDTH]
    return numpy.stack(
        [(x * 8 + 3) % 256, (y * 11) % 256, ((x + y) * 5 + 40) % 256, numpy.full_like(x, 255)], axis=-1
    ).astype(numpy.uint8)


def a_cube_text(size: int = 17) -> str:
    """A 3D LUT that swaps red and blue and squares green."""
    lines = [f"LUT_3D_SIZE {size}"]
    for blue in range(size):
        for green in range(size):
            for red in range(size):
                lines.append(f"{blue / (size - 1):.6f} {(green / (size - 1)) ** 2:.6f} {red / (size - 1):.6f}")
    return "\n".join(lines) + "\n"


PYPROJECT = """\
[project]
name = "a-graded-ramp"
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

WIDTH = {WIDTH}
HEIGHT = {HEIGHT}
FRAMES_BEFORE_REPORTING = 5


def colour_ramp():
    y, x = numpy.mgrid[0:HEIGHT, 0:WIDTH]
    return numpy.stack(
        [(x * 8 + 3) % 256, (y * 11) % 256, ((x + y) * 5 + 40) % 256, numpy.full_like(x, 255)], axis=-1
    ).astype(numpy.uint8)


@node.meta(description="Writes a colour ramp.")
@node(execution="continuous", interval_ms=30)
def WritesARamp(
    *, ramp: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"], depth=2)
    pixels = colour_ramp()

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, WIDTH, HEIGHT)
        slot.lock(read_only=False)
        try:
            slot.as_numpy()[:HEIGHT, :WIDTH] = pixels
        finally:
            slot.unlock()
        ramp.write(TextureToWrite.of_texture(slot, ColorInfo()))

    return each_frame


@node.meta(description="Reports the pixels of each grade it reads.")
@node(execution="reactive")
def ReportsTheGrades(
    *,
    neutral: InputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("newest")]],
    graded: InputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("newest")]],
    looked: InputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    pins = {{"neutral": neutral, "graded": graded, "looked": looked}}
    frames_read = {{name: 0 for name in pins}}
    report = {{}}
    reported = False

    def pixels_of(ctx, picture):
        with ctx.gpu_limited_access.resolve_surface(picture.surface_id) as surface:
            surface.lock(read_only=True)
            pixels = surface.as_numpy()[: picture.height, : picture.width].copy()
            surface.unlock()
        return pixels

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
            report[name] = {{"extent": [picture.width, picture.height], "pixels": pixels_of(ctx, picture).tolist()}}
        if len(report) == len(pins):
            reported = True
            log.info("MARKER:{GRADES_READ_MARKER} " + json.dumps(report))

    return each_frame
'''


def a_node(name: str, node_type: str, input_values: "dict[str, Any] | None" = None) -> "dict[str, Any]":
    placed: "dict[str, Any]" = {"id": str(uuid.uuid4()), "name": name, "type": node_type, "config": {}}
    if input_values is not None:
        placed["input_values"] = input_values
    return placed


def a_colour_grade(name: str, input_values: "dict[str, Any]") -> "dict[str, Any]":
    return a_node(name, f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.colour_grade:ColourGrade", input_values)


def moved_controls(controls: colour_grade.GradeControls) -> "dict[str, float]":
    neutral = colour_grade.GradeControls()
    return {
        name: value
        for name, value in vars(controls).items()
        if value != getattr(neutral, name)
    }


def a_stream_of_a_ramp_graded_three_ways(look_asset: str) -> "dict[str, Any]":
    nodes = [
        a_node("ramp", "nodes.grades:WritesARamp"),
        a_colour_grade("neutral", {}),
        a_colour_grade("graded", moved_controls(GRADED)),
        a_colour_grade("looked", {**moved_controls(LOOKED), "look": {"asset": look_asset}}),
        a_node("report", "nodes.grades:ReportsTheGrades"),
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
            *(link("ramp", "ramp", grade, "video") for grade in ("neutral", "graded", "looked")),
            *(link(grade, "graded", "report", grade) for grade in ("neutral", "graded", "looked")),
        ],
    }


def cpu_graded(controls: colour_grade.GradeControls, look_path: "str | None") -> numpy.ndarray:
    """The ramp graded by OCIO's CPU processors, pass by pass, as the node draws it on the GPU."""
    raw = OCIO.Config.CreateRaw()
    pixels = (colour_ramp().astype(numpy.float32) / 255.0).reshape(-1, 4).copy()
    if not controls.primary_is_neutral:
        processor = raw.getProcessor(colour_grade.primary_transform()).getDefaultCPUProcessor()
        colour_grade.set_primary_values(SimpleNamespace(dynamic_property=processor.getDynamicProperty), controls)
        processor.applyRGBA(pixels)
    if not controls.tone_is_neutral:
        processor = raw.getProcessor(colour_grade.tone_transform()).getDefaultCPUProcessor()
        colour_grade.set_tone_values(SimpleNamespace(dynamic_property=processor.getDynamicProperty), controls)
        processor.applyRGBA(pixels)
    if look_path is not None:
        looked = pixels.copy()
        raw.getProcessor(colour_grade.look_transform(look_path)).getDefaultCPUProcessor().applyRGBA(looked)
        pixels = pixels + (looked - pixels) * controls.look_strength
    return numpy.rint(numpy.clip(pixels, 0.0, 1.0) * 255.0).reshape(HEIGHT, WIDTH, 4).astype(numpy.int32)


def write_the_project(project_directory: Path) -> "tuple[str, Path]":
    """The project, with the look as an asset; the look's asset id and its file."""
    (project_directory / "streams").mkdir(parents=True)
    (project_directory / "nodes").mkdir()
    (project_directory / "looks").mkdir()
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(PYPROJECT, encoding="utf-8")
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    (project_directory / "nodes" / "grades.py").write_text(NODES_OF_THE_PROJECT, encoding="utf-8")
    look = project_directory / "looks" / "swap.cube"
    content = a_cube_text().encode("utf-8")
    look.write_bytes(content)
    look_asset = str(uuid.uuid4())
    (project_directory / "looks" / "swap.cube.asset.json").write_text(
        json.dumps(
            {
                "asset": look_asset,
                "content_byte_len": len(content),
                "content_sha256": hashlib.sha256(content).hexdigest(),
                "import_settings": {},
                "kind": "data",
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    (project_directory / "streams" / "main.graph.json").write_text(
        json.dumps(a_stream_of_a_ramp_graded_three_ways(look_asset), indent=2) + "\n", encoding="utf-8"
    )
    return look_asset, look


def test_a_neutral_grade_is_the_ramp_and_a_grade_and_a_look_match_ocios_cpu_result(
    start_tatolabd_running_stream: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Fail-without-fix: a neutral grade drawn through a pass rounds some levels off the ramp;
    a control wired into the wrong live value, or a pass drawn out of order, strays from OCIO's
    result; a look not mixed by its strength comes back as the whole look."""
    project_directory = tmp_path / "a-graded-ramp"
    _, look = write_the_project(project_directory)

    tatolabd = start_tatolabd_running_stream(TatolabRunOfAProject(working_directory=project_directory))
    ended_load = tatolabd.stream_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    [listed] = tatolabd.local_api_client().list_streams()
    assert listed["failed_because"] is None, listed

    read = tatolabd.await_marker(GRADES_READ_MARKER, timeout=GRADES_READ_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    for picture in read.values():
        assert picture["extent"] == [WIDTH, HEIGHT], read
    neutral = numpy.asarray(read["neutral"]["pixels"], dtype=numpy.int32)
    assert numpy.array_equal(neutral, colour_ramp().astype(numpy.int32)), "a neutral grade changes the picture"

    for name, controls, look_path in (("graded", GRADED, None), ("looked", LOOKED, str(look))):
        got = numpy.asarray(read[name]["pixels"], dtype=numpy.int32)[..., :3]
        want = cpu_graded(controls, look_path)[..., :3]
        largest = int(numpy.abs(got - want).max())
        assert largest <= CHANNEL_TOLERANCE, f"the {name} ramp strays {largest} from OCIO's CPU result"
        assert int(numpy.abs(got - colour_ramp()[..., :3].astype(numpy.int32)).max()) > 10, f"{name} left the ramp"
    looked = numpy.asarray(read["looked"]["pixels"], dtype=numpy.int32)[..., :3]
    whole_look = cpu_graded(colour_grade.GradeControls(saturation=0.7, look_strength=1.0), str(look))[..., :3]
    assert int(numpy.abs(looked - whole_look).max()) > 10, "the look shows at full strength"
