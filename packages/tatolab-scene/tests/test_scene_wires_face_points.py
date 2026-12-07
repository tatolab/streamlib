# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene node drives a float3[] attribute with the points of a Tensor wired into an element's
`points`, as Face landmarks' face points drive a face anchor's `facePoints`, sends them in its
stage, and a Scene Render's head occluder hides what is behind the face they draw."""

from __future__ import annotations

from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path

import numpy
from tatolab.stream import Asset

import tatolab.scene
from tatolab.scene import PrimInput, SceneState, points_of

from test_scene_node import (  # noqa: F401 — `logged` is a fixture
    PointsPin,
    PrimInputs,
    ProjectContext,
    RecordingOutputPin,
    a_scene_node,
    logged,
)

A_FACE_FILTER_USDA = """#usda 1.0
def Xform "World"
{
    def Camera "Shot"
    {
    }

    def FaceAnchor "Face"
    {
        def HeadOccluder "Head"
        {
        }
    }
}
"""

FACE_FILTER_ASSET = Asset("7a1e4c93-2b8d-4f60-9c35-d0e6b2a8f417")


class GpuPoints:
    """A GPU attribute of a Tensor, which a node reads through a copy on the CPU."""

    def __init__(self, rows: numpy.ndarray) -> None:
        self.rows = rows

    @contextmanager
    def cpu(self) -> Iterator[numpy.ndarray]:
        yield self.rows


def face_points() -> numpy.ndarray:
    """A face's points round the middle of the frame, as Face landmarks writes them."""
    around = numpy.linspace(0.0, 2.0 * numpy.pi, 24, endpoint=False)
    ring = numpy.stack([0.5 + 0.07 * numpy.cos(around), 0.5 + 0.1 * numpy.sin(around), numpy.full(24, -0.05)], 1)
    return numpy.vstack([ring, [[0.5, 0.5, -0.07]]]).astype(numpy.float32)


def test_points_are_read_from_a_gpu_or_a_cpu_attribute_three_numbers_each():
    rows = face_points()
    expected = tuple(tuple(float(number) for number in row) for row in rows)

    assert points_of({"points": GpuPoints(rows)}) == expected
    assert points_of({"points": rows}) == expected
    assert points_of({"boxes": rows}) is None
    assert points_of({"points": numpy.zeros(4, numpy.float32)}) is None


def test_wired_points_drive_a_face_anchor_and_a_scene_render_hides_behind_the_face(tmp_path: Path, logged: "list[str]"):
    face = tmp_path / "face.usda"
    face.write_text(A_FACE_FILTER_USDA)
    ctx = ProjectContext({FACE_FILTER_ASSET.asset: face})
    wired, stage = PrimInputs(), RecordingOutputPin()
    each_frame, _, _, _ = a_scene_node(FACE_FILTER_ASSET, prim_inputs=wired, stage=stage)
    each_frame(ctx)
    without_a_face = tatolab.scene.scene_render._OpenedStage(stage.writes[-1])
    ellipsoid = without_a_face.stage.drawing_textures().corner_count

    rows = face_points()
    wired.elements = [
        PrimInput(prim="/World/Face", attribute="facePoints", value=0.5, points=PointsPin({"points": GpuPoints(rows)}))
    ]
    each_frame(ctx)
    each_frame(ctx)

    sent = stage.writes[-1]
    ((prim, attribute, points),) = sent.driven
    assert (prim, attribute) == ("/World/Face", "facePoints")
    assert points == points_of({"points": rows}), "the last points drive it, over the number, until new ones come"
    assert SceneState.from_bytes(sent.to_bytes()) == sent
    opened = tatolab.scene.scene_render._OpenedStage(sent)
    opened.follow(sent)
    assert opened.stage.drawing_textures().corner_count > ellipsoid, "the face's surface is drawn"
    assert not [line for line in logged if "drives no" in line], logged
