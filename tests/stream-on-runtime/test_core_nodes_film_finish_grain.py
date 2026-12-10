# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' `FilmFinish` on `tatolabd`: its grain is seeded from each frame's own time, so it
never repeats between two frames at a rate of 60, and at 24 it changes on film's cadence.

A source writes a flat grey picture about 59 times a second. One Film Finish draws its grain at
`grain_rate` 60 and another at 24, and a reader hashes every frame of each and the frame's
timestamp. Each frame's grain at 60 differs from the frame before it. At 24, the grain changes as
often as 24 changes a second land on the frames' own times.
"""

import json
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from stream_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there

pytestmark = pytest.mark.requires_gpu

CORE_NODES_IMPORT_FOLDER = "imports/core-nodes"
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
FRAMES_READ_TIMEOUT_SECONDS = 180.0
FRAMES_READ_MARKER = "FILM_GRAIN_FRAMES_READ"

SIDE = 64
#: A little over 16.7 ms, so two frames never share one sixtieth of a second.
SOURCE_INTERVAL_MS = 17
#: Three seconds of frames, as the issue's proof reads.
FRAMES_TO_READ = 180

PYPROJECT = """\
[project]
name = "a-grained-picture"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["tatolab-stream", "numpy>=2.1"]
"""

NODES_OF_THE_PROJECT = f'''\
import hashlib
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
FRAMES_TO_READ = {FRAMES_TO_READ}


@node.meta(description="Writes a flat grey picture.")
@node(execution="continuous", interval_ms={SOURCE_INTERVAL_MS})
def WritesGrey(
    *, grey: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"], depth=3)
    pixels = numpy.full((SIDE, SIDE, 4), 128, dtype=numpy.uint8)
    pixels[..., 3] = 255

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, SIDE, SIDE)
        slot.lock(read_only=False)
        try:
            slot.as_numpy()[:SIDE, :SIDE] = pixels
        finally:
            slot.unlock()
        grey.write(TextureToWrite.of_texture(slot, ColorInfo()), timestamp_ns=ctx.time)

    return each_frame


@node.meta(description="Reports a hash and the timestamp of every frame of each grain it reads.")
@node(execution="reactive")
def ReportsEachGrainFrame(
    *,
    at_60: InputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("ordered")]],
    at_24: InputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm"), StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    pins = {{"at_60": at_60, "at_24": at_24}}
    frames = {{name: [] for name in pins}}
    reported = False

    def hash_of(ctx, picture):
        with ctx.gpu_limited_access.resolve_surface(picture.surface_id) as surface:
            surface.lock(read_only=True)
            digest = hashlib.sha1(surface.as_numpy()[: picture.height, : picture.width].tobytes()).hexdigest()
            surface.unlock()
        return digest

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        if reported:
            return
        for name, pin in pins.items():
            while (picture := pin.read()) is not None:
                if len(frames[name]) < FRAMES_TO_READ:
                    frames[name].append([picture.timestamp_ns, hash_of(ctx, picture)])
        if all(len(read) >= FRAMES_TO_READ for read in frames.values()):
            reported = True
            log.info("MARKER:{FRAMES_READ_MARKER} " + json.dumps(frames))

    return each_frame
'''


def a_node(name: str, node_type: str, input_values: "dict[str, Any] | None" = None) -> "dict[str, Any]":
    placed: "dict[str, Any]" = {"id": str(uuid.uuid4()), "name": name, "type": node_type, "config": {}}
    if input_values is not None:
        placed["input_values"] = input_values
    return placed


def a_film_finish(name: str, grain_rate: float) -> "dict[str, Any]":
    return a_node(
        name,
        f"{CORE_NODES_IMPORT_FOLDER}/core_nodes.filters:FilmFinish",
        {"grain_amount": 0.4, "grain_size": 1.0, "grain_rate": grain_rate},
    )


def a_stream_of_grain_at_two_rates() -> "dict[str, Any]":
    nodes = [
        a_node("grey", "nodes.grain:WritesGrey"),
        a_film_finish("at_60", 60.0),
        a_film_finish("at_24", 24.0),
        a_node("report", "nodes.grain:ReportsEachGrainFrame"),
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
            link("grey", "grey", "at_60", "image"),
            link("grey", "grey", "at_24", "image"),
            link("at_60", "result", "report", "at_60"),
            link("at_24", "result", "report", "at_24"),
        ],
    }


def write_the_project(project_directory: Path) -> None:
    (project_directory / "streams").mkdir(parents=True)
    (project_directory / "nodes").mkdir()
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(PYPROJECT, encoding="utf-8")
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    (project_directory / "nodes" / "grain.py").write_text(NODES_OF_THE_PROJECT, encoding="utf-8")
    (project_directory / "streams" / "main.graph.json").write_text(
        json.dumps(a_stream_of_grain_at_two_rates(), indent=2) + "\n", encoding="utf-8"
    )


def grain_changes(frames: "list[list[Any]]") -> "list[bool]":
    return [later[1] != earlier[1] for earlier, later in zip(frames, frames[1:])]


def test_film_finish_grain_never_repeats_at_60_and_changes_on_films_cadence_at_24(
    start_tatolabd_running_stream: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Fail-without-fix: grain seeded from a Timer's value, read as the newest number when a frame
    arrives, repeats on about one frame pair in six at 60; at 24 it then changes at irregular
    frames rather than where 24 changes a second land on the frames' times."""
    project_directory = tmp_path / "a-grained-picture"
    write_the_project(project_directory)

    tatolabd = start_tatolabd_running_stream(TatolabRunOfAProject(working_directory=project_directory))
    ended_load = tatolabd.stream_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    [listed] = tatolabd.local_api_client().list_streams()
    assert listed["failed_because"] is None, listed

    read = tatolabd.await_marker(FRAMES_READ_MARKER, timeout=FRAMES_READ_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    at_60, at_24 = read["at_60"], read["at_24"]
    assert len(at_60) == len(at_24) == FRAMES_TO_READ, read
    # At 60, each frame's grain is new unless two frames' own times are less than a sixtieth of a
    # second apart, which only the source's own jitter makes.
    repeated_gaps_s = [
        (later[0] - earlier[0]) * 1e-9
        for earlier, later, changed in zip(at_60, at_60[1:], grain_changes(at_60))
        if not changed
    ]
    assert all(gap < 1.0 / 60.0 for gap in repeated_gaps_s), (
        f"the grain at 60 repeats between frames a sixtieth of a second or more apart: {repeated_gaps_s}"
    )

    # At 24, the grain changes once every twenty-fourth of a second of the frames' own times: a
    # change lands on the first frame past each step, so two changes are a step apart, give or
    # take one frame's interval.
    changed_at = [later[0] for later, changed in zip(at_24[1:], grain_changes(at_24)) if changed]
    frame_interval_s = (at_24[-1][0] - at_24[0][0]) * 1e-9 / (len(at_24) - 1)
    step_s = 1.0 / 24.0
    gaps_s = [(later - earlier) * 1e-9 for earlier, later in zip(changed_at, changed_at[1:])]
    assert gaps_s, "the grain at 24 never changed"
    assert all(step_s - frame_interval_s - 1e-3 <= gap <= step_s + frame_interval_s + 1e-3 for gap in gaps_s), (
        f"the grain at 24 changes off its cadence: gaps {gaps_s}"
    )
    assert sum(gaps_s) / len(gaps_s) == pytest.approx(step_s, rel=0.05), gaps_s
    frames_per_change = (len(at_24) - 1) / len(changed_at)
    assert frames_per_change == pytest.approx(step_s / frame_interval_s, rel=0.1), frames_per_change
