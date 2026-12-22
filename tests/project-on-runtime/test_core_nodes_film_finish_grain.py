# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Core Nodes' `FilmFinish` on `tatolabd`: its grain is seeded from each frame's own time, so it
never repeats between two frames at a rate of 60, and at 24 it changes on film's cadence.

A source writes a flat gray picture about 59 times a second. One Film Finish draws its grain at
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
from project_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there

pytestmark = pytest.mark.requires_gpu

CORE_NODES_IMPORT_FOLDER = "imports/core-nodes"
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
FRAMES_READ_TIMEOUT_SECONDS = 180.0
FRAMES_READ_MARKER = "FILM_GRAIN_FRAMES_READ"

SIDE = 64
#: A little over 16.7 ms, so two frames never share one sixtieth of a second.
SOURCE_INTERVAL_MS = 17
#: Three seconds of frames.
FRAMES_TO_READ = 180

PYPROJECT = """\
[project]
name = "a-grained-picture"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["tatolab-sdk", "numpy>=2.1"]
"""

NODES_OF_THE_PROJECT = f'''\
import hashlib
import json
from typing import Annotated, Callable

import numpy

from tatolab.sdk import (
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


@node.meta(description="Writes a flat gray picture.")
@node(execution="continuous", interval_ms={SOURCE_INTERVAL_MS})
def WritesGray(
    *, gray: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]]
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
        gray.write(TextureToWrite.of_texture(slot, ColorInfo()), timestamp_ns=ctx.time)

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


def a_project_of_grain_at_two_rates() -> "dict[str, Any]":
    nodes = [
        a_node("gray", "nodes.grain:WritesGray"),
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
            link("gray", "gray", "at_60", "image"),
            link("gray", "gray", "at_24", "image"),
            link("at_60", "result", "report", "at_60"),
            link("at_24", "result", "report", "at_24"),
        ],
    }


def write_the_project(project_directory: Path) -> None:
    (project_directory / "comps").mkdir(parents=True)
    (project_directory / "nodes").mkdir()
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(PYPROJECT, encoding="utf-8")
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    (project_directory / "nodes" / "grain.py").write_text(NODES_OF_THE_PROJECT, encoding="utf-8")
    (project_directory / "comps" / "main.comp.json").write_text(
        json.dumps(a_project_of_grain_at_two_rates(), indent=2) + "\n", encoding="utf-8"
    )


def grain_changes(frames: "list[list[Any]]") -> "list[bool]":
    return [later[1] != earlier[1] for earlier, later in zip(frames, frames[1:])]


def changes_at_steps_from(frames: "list[list[Any]]", *, start_ns: int, steps_a_second: int) -> "list[bool]":
    """Whether a step of `steps_a_second` a second, the first at `start_ns`, lies between each frame
    and the one before it: where a grain drawn at that rate changes. A grain that fits steps at any
    start fits them at one starting on a frame's own time, so the frames' times are the only starts
    to try."""

    def step_of(timestamp_ns: int) -> int:
        return (timestamp_ns - start_ns) * steps_a_second // 1_000_000_000

    return [step_of(later[0]) != step_of(earlier[0]) for earlier, later in zip(frames, frames[1:])]


def test_film_finish_grain_never_repeats_at_60_and_changes_on_films_cadence_at_24(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Fail-without-fix: grain seeded from a Timer's value, read as the newest number when a frame
    arrives, repeats on about one frame pair in six at 60; at 24 it then changes at irregular
    frames rather than where 24 changes a second land on the frames' times."""
    project_directory = tmp_path / "a-grained-picture"
    write_the_project(project_directory)

    tatolabd = start_tatolabd_running_project(TatolabRunOfAProject(working_directory=project_directory))
    ended_load = tatolabd.project_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    [listed] = tatolabd.local_api_client().list_open_projects()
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

    # At 24, the grain changes once every twenty-fourth of a second of the frames' own times, counted
    # from the node's first frame: two frames show the same grain exactly when no step lies between
    # their times. The node's first frame may come before the reader's, so the check asks whether
    # the changes fit steps at some start; the source's frames come unevenly, and a late frame
    # followed by a prompt one puts two changes less than a step apart.
    changes = grain_changes(at_24)
    assert any(changes), "the grain at 24 never changed"
    assert any(
        changes == changes_at_steps_from(at_24, start_ns=frame[0], steps_a_second=24) for frame in at_24
    ), f"the grain at 24 changes off its cadence: frames {[frame[0] for frame in at_24]}, changes {changes}"
