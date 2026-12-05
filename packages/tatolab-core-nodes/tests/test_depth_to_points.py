# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Depth to points samples at most a set number of depth pixels, packs what its inputs state into
the draw's push constants, and draws once per depth frame from the newest colour and mask."""

from __future__ import annotations

import math
import struct
from types import SimpleNamespace
from typing import Any

import pytest

from core_nodes import depth_to_points
from core_nodes.depth_to_points import (
    MOST_POINTS_A_FRAME_DRAWS,
    DepthToPoints,
    PointGrid,
    PointsCamera,
    draw_parameters_of,
    point_grid_of,
)

A_CAMERA = PointsCamera(
    near=0.5,
    far=3.0,
    field_of_view_degrees=60.0,
    orbit_degrees=-31.0,
    tilt_degrees=8.0,
    point_size=4.2,
    edge_cut=0.05,
)


@pytest.mark.parametrize(
    ("width", "height", "step"),
    [(1920, 1080, 3), (1280, 720, 2), (640, 480, 1), (3840, 2160, 5), (1, 1, 1)],
)
def test_a_depth_picture_draws_at_most_the_set_number_of_points(width, height, step):
    grid = point_grid_of(width, height)

    assert grid.step == step
    assert grid.point_count <= MOST_POINTS_A_FRAME_DRAWS
    assert (grid.columns - 1) * grid.step < width <= grid.columns * grid.step
    assert (grid.rows - 1) * grid.step < height <= grid.rows * grid.step


def test_the_draw_parameters_carry_each_input_in_the_shaders_order():
    packed = draw_parameters_of(
        A_CAMERA,
        PointGrid(columns=640, rows=360, step=3),
        depth_extent=(1920, 1080),
        colour_extent=(1280, 720),
        mask_extent=(960, 540),
        points_extent=(1920, 1080),
    )

    assert len(packed) == 76
    values = struct.unpack("<6f10I3f", packed)
    assert values[:6] == pytest.approx(
        (0.5, 3.0, math.tan(math.radians(30.0)), math.radians(-31.0), math.radians(8.0), 4.2)
    )
    assert values[6:16] == (640, 360, 3, 1920, 1080, 1280, 720, 960, 540, 1)
    assert values[16:18] == (1920.0, 1080.0)
    assert values[18] == pytest.approx(0.05)


def test_without_a_mask_the_draw_is_told_none_is_bound():
    packed = draw_parameters_of(
        A_CAMERA, PointGrid(1, 1, 1), (4, 4), (4, 4), mask_extent=None, points_extent=(4, 4)
    )

    assert struct.unpack("<6f10I3f", packed)[13:16] == (1, 1, 0)


def test_near_is_kept_short_of_far():
    crossed = PointsCamera(
        near=2.0,
        far=1.0,
        field_of_view_degrees=60.0,
        orbit_degrees=0.0,
        tilt_degrees=0.0,
        point_size=1.0,
    )
    near, far = struct.unpack(
        "<6f10I3f", draw_parameters_of(crossed, PointGrid(1, 1, 1), (1, 1), (1, 1), None, (1, 1))
    )[:2]

    assert far > near == pytest.approx(2.0)


class PictureInputPin:
    """An input pin holding the next frame a read gives."""

    def __init__(self) -> None:
        self.next_frame: Any = None

    def read(self) -> Any:
        frame, self.next_frame = self.next_frame, None
        return frame


class ValueInput:
    def __init__(self, value: float) -> None:
        self.value = value

    def get(self) -> float:
        return self.value


class RecordingOutputPin:
    def __init__(self) -> None:
        self.writes: "list[tuple[Any, int | None]]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None) -> None:
        self.writes.append((value, timestamp_ns))


class RecordingGraphicsKernel:
    def __init__(self) -> None:
        self.draws: "list[dict[str, Any]]" = []

    def draw(self, **arguments: Any) -> None:
        self.draws.append(arguments)


class RecordingGpu:
    """The GPU capabilities the node calls, recording each copy and texture it hands out."""

    def __init__(self) -> None:
        self.kernel = RecordingGraphicsKernel()
        self.kernel_arguments: "dict[str, Any]" = {}
        self.copies: "list[tuple[str, str]]" = []
        self.acquired: "list[tuple[int, int, str, list[str]]]" = []

    def create_graphics_kernel(self, **arguments: Any) -> RecordingGraphicsKernel:
        self.kernel_arguments = arguments
        return self.kernel

    def copy_surface_to_surface(self, source_surface_id: str, destination: str) -> None:
        self.copies.append((source_surface_id, destination))

    def acquire_texture(self, width: int, height: int, texture_format: str, usage: list[str]):
        self.acquired.append((width, height, texture_format, usage))
        return f"depth-target-{len(self.acquired)}"


class NamingTextureRing:
    """A texture ring that names each texture by its format and extent."""

    def __init__(self, texture_format: str, usage: list[str], depth: int = 2) -> None:
        del usage, depth
        self.texture_format = texture_format

    def next_texture_for_this_frame(self, gpu: Any, width: int, height: int) -> str:
        del gpu
        return f"{self.texture_format}-{width}x{height}"


def a_frame(surface_id: str, width: int, height: int, timestamp_ns: int = 0) -> Any:
    return SimpleNamespace(
        surface_id=surface_id, width=width, height=height, timestamp_ns=timestamp_ns
    )


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch) -> SimpleNamespace:
    """Depth to points' per-frame function, its body run with recording pins and GPU."""
    monkeypatch.setattr(depth_to_points, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(
        depth_to_points.TextureToWrite, "of_texture", staticmethod(lambda texture, _: texture)
    )
    gpu = RecordingGpu()
    pins = SimpleNamespace(
        colour=PictureInputPin(), depth=PictureInputPin(), mask=PictureInputPin()
    )
    points = RecordingOutputPin()
    each_frame = DepthToPoints.__wrapped__(
        colour=pins.colour,
        depth=pins.depth,
        mask=pins.mask,
        near=ValueInput(A_CAMERA.near),
        far=ValueInput(A_CAMERA.far),
        field_of_view=ValueInput(A_CAMERA.field_of_view_degrees),
        orbit=ValueInput(A_CAMERA.orbit_degrees),
        tilt=ValueInput(A_CAMERA.tilt_degrees),
        point_size=ValueInput(A_CAMERA.point_size),
        edge_cut=ValueInput(A_CAMERA.edge_cut),
        points=points,
        ctx=SimpleNamespace(gpu_full_access=gpu),
    )
    return SimpleNamespace(
        each_frame=lambda: each_frame(SimpleNamespace(gpu_limited_access=gpu)),
        gpu=gpu,
        pins=pins,
        points=points,
    )


def test_the_kernel_tests_depth_so_near_points_hide_far_ones(running_node):
    arguments = running_node.gpu.kernel_arguments

    assert arguments["depth_test"] == "less"
    assert arguments["depth_write"] is True
    assert arguments["push_constant_size"] == 76


def test_no_picture_is_drawn_before_a_colour_frame_arrives(running_node):
    running_node.pins.depth.next_frame = a_frame("depth-1", 1920, 1080)
    running_node.each_frame()

    assert running_node.gpu.kernel.draws == []
    assert running_node.points.writes == []


def test_a_depth_frame_draws_from_the_newest_colour_and_mask(running_node):
    running_node.pins.colour.next_frame = a_frame("colour-1", 1280, 720)
    running_node.pins.mask.next_frame = a_frame("mask-1", 960, 540)
    running_node.each_frame()
    running_node.pins.depth.next_frame = a_frame("depth-1", 1920, 1080, timestamp_ns=42)
    running_node.each_frame()

    [draw] = running_node.gpu.kernel.draws
    assert draw["bindings"] == {
        "depth": "depth-1",
        "colour": "rgba8_unorm-1280x720",
        "mask": "r8_unorm-960x540",
    }
    assert draw["color_targets"] == ["rgba8_unorm-1920x1080"]
    assert draw["extent"] == (1920, 1080)
    assert draw["vertex_count"] == 6
    assert draw["instance_count"] == point_grid_of(1920, 1080).point_count
    assert draw["depth_target"] == "depth-target-1"
    assert struct.unpack("<6f10I3f", draw["push_constants"])[11:16] == (1280, 720, 960, 540, 1)
    assert running_node.gpu.copies == [
        ("colour-1", "rgba8_unorm-1280x720"),
        ("mask-1", "r8_unorm-960x540"),
    ]
    assert running_node.points.writes == [("rgba8_unorm-1920x1080", 42)]


def test_without_a_mask_every_point_is_drawn(running_node):
    running_node.pins.colour.next_frame = a_frame("colour-1", 640, 480)
    running_node.pins.depth.next_frame = a_frame("depth-1", 640, 480)
    running_node.each_frame()

    [draw] = running_node.gpu.kernel.draws
    assert draw["bindings"]["mask"] == draw["bindings"]["colour"]
    assert struct.unpack("<6f10I3f", draw["push_constants"])[15] == 0


def test_the_depth_target_is_acquired_again_only_when_the_picture_outgrows_it(running_node):
    running_node.pins.colour.next_frame = a_frame("colour-1", 640, 480)
    for extent in [(640, 480), (640, 480), (320, 240), (1280, 720)]:
        running_node.pins.depth.next_frame = a_frame("depth", *extent)
        running_node.each_frame()

    assert running_node.gpu.acquired == [
        (640, 480, "depth32_float", ["depth_attachment"]),
        (1280, 720, "depth32_float", ["depth_attachment"]),
    ]
    assert [draw["depth_target"] for draw in running_node.gpu.kernel.draws] == [
        "depth-target-1",
        "depth-target-1",
        "depth-target-1",
        "depth-target-2",
    ]
