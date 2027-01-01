# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A picture effect made from the runtime's own starting file, edited and saved on `tatolabd`: the
picture shows the shader as saved, and the project's other nodes run on in the processes they had."""

import json
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject, write_the_project_file_unless_there
from test_core_nodes_color_grade import a_node

pytestmark = pytest.mark.requires_gpu

TEMPLATE = Path(__file__).resolve().parents[2] / "sdk/tatolab-sdk/node_file_template/new_picture_effect.py"
PROJECT_LOAD_TIMEOUT_SECONDS = 900.0
PIXEL_TIMEOUT_SECONDS = 120.0
#: The 8-bit color the source draws, and its brightness as the template's shader weighs it.
RED, GREEN, BLUE = 200, 100, 40
BRIGHTNESS = 0.2126 * RED + 0.7152 * GREEN + 0.0722 * BLUE
HALF_FADED = [round((channel + BRIGHTNESS) / 2) for channel in (RED, GREEN, BLUE)]

NODES_OF_THE_PROJECT = f'''\
import json
import os
from typing import Annotated, Callable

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


@node.meta(description="Draws one color.")
@node(execution="continuous", interval_ms=30)
def OneColor(
    *, picture: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    ring = NodeOutputTextureRing("rgba8_unorm", ["texture_binding"])
    log.info("MARKER:SOURCE_STARTED " + json.dumps({{"pid": os.getpid()}}))

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, 32, 32)
        slot.lock(read_only=False)
        try:
            slot.as_numpy()[:32, :32] = [{RED}, {GREEN}, {BLUE}, 255]
        finally:
            slot.unlock()
        picture.write(TextureToWrite.of_texture(slot, ColorInfo()))

    return each_frame


@node.meta(description="Reports each new color it sees.")
@node(execution="reactive")
def ReportsTheColor(
    *, picture: InputPin[Annotated[Texture, StreamDelivery("newest")]]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    seen = []

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        del ctx
        frame = picture.read()
        if frame is None:
            return
        with frame.cpu() as pixels:
            color = [int(channel) for channel in pixels[16, 16][:3]]
        if color in seen or color == [0, 0, 0]:
            return
        seen.append(color)
        log.info(f"MARKER:COLOR_{{len(seen)}} " + json.dumps({{"color": color, "pid": os.getpid()}}))

    return each_frame
'''


def write_the_project(project_directory: Path) -> "tuple[TatolabRunOfAProject, Path]":
    """The project, and the file of its picture effect."""
    for folder in ("comps", "nodes"):
        (project_directory / folder).mkdir(parents=True)
    write_the_project_file_unless_there(project_directory)
    (project_directory / "pyproject.toml").write_text(
        '[project]\nname = "a-saved-effect"\nversion = "0.1.0"\nrequires-python = ">=3.12"\n'
        'dependencies = ["tatolab-sdk", "numpy>=2.1"]\n',
        encoding="utf-8",
    )
    (project_directory / ".python-version").write_text("3.12\n", encoding="utf-8")
    (project_directory / "nodes" / "__init__.py").write_text("", encoding="utf-8")
    (project_directory / "nodes" / "one_color.py").write_text(NODES_OF_THE_PROJECT, encoding="utf-8")
    effect_file = project_directory / "nodes" / "faded.py"
    effect_file.write_text(TEMPLATE.read_text(encoding="utf-8").replace("NewPictureEffect", "Faded"), encoding="utf-8")
    nodes = [
        a_node("source", "nodes.one_color:OneColor"),
        a_node("effect", "nodes.faded:Faded"),
        a_node("report", "nodes.one_color:ReportsTheColor"),
    ]
    source, effect, report = (placed["id"] for placed in nodes)

    def link(source_node: str, source_port: str, target_node: str, target_port: str) -> "dict[str, Any]":
        return {
            "source": {"node": source_node, "port": source_port},
            "target": {"node": target_node, "port": target_port},
        }

    comp = {
        "asset": str(uuid.uuid4()),
        "display_name": "Main",
        "nodes": nodes,
        "links": [link(source, "picture", effect, "image"), link(effect, "result", report, "picture")],
    }
    (project_directory / "comps" / "main.comp.json").write_text(json.dumps(comp, indent=2) + "\n", encoding="utf-8")
    return TatolabRunOfAProject(working_directory=project_directory), effect_file


def is_within_one_step(color: "list[int]", expected: "list[int]") -> bool:
    return all(abs(channel - wanted) <= 1 for channel, wanted in zip(color, expected, strict=True))


def test_a_saved_shader_shows_with_the_rest_of_the_project_running_on(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    """Fail-without-fix: load the project again on any edit of its node code, and the source and
    the report start in processes of their own again."""
    project_run, effect_file = write_the_project(tmp_path / "a-saved-effect")
    tatolabd = start_tatolabd_running_project(project_run)
    ended_load = tatolabd.project_runs[-1].action_once_ended(timeout=PROJECT_LOAD_TIMEOUT_SECONDS)
    assert ended_load["state"] == "done", ended_load
    before = tatolabd.await_marker("COLOR_1", timeout=PIXEL_TIMEOUT_SECONDS)
    assert is_within_one_step(before["color"], HALF_FADED), before

    shader = effect_file.read_text(encoding="utf-8")
    inverted = shader.replace("lerp(image.pixel.rgb, brightness.xxx, amount)", "1.0 - image.pixel.rgb")
    assert inverted != shader
    effect_file.write_text(inverted, encoding="utf-8")
    local_api = tatolabd.local_api_client()
    local_api.call_tool("reload_project", {"project_directory": str(effect_file.parents[1])})

    after = tatolabd.await_marker("COLOR_2", timeout=PIXEL_TIMEOUT_SECONDS)
    stderr_text = tatolabd.stderr_text
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert is_within_one_step(after["color"], [255 - RED, 255 - GREEN, 255 - BLUE]), after
    assert after["pid"] == before["pid"], "the report runs on in its process"
    assert stderr_text.count("MARKER:SOURCE_STARTED ") == 1, "the source runs on"
