# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surfaces of a Scene Render drawn without a GPU: one whose kernels are built when a test says
so, a drawing holding one MaterialX document's material, and the passes a frame draws them with."""

from __future__ import annotations

import struct
import time
from collections.abc import Callable, Mapping
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
from tatolab.scene.scene_render_frame_passes import (
    BEHIND_THE_GLASS,
    DEPTH_ATTACHMENT,
    HDR_COLOR,
    NEARNESS,
    NEARNESS_BEHIND_THE_GLASS,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_BEHIND_THE_GLASS,
    VIDEO_LIGHT,
)
from tatolab.scene.scene_render_frame_program import plainly
from tatolab.scene.scene_render_instances import CopiesOfAnObject
from tatolab.scene.scene_render_materialx import MaterialXMaterials


class StandInKernel:
    def __init__(self, label: str = "") -> None:
        self.label = label
        self.binding_names = [
            "records",
            "images",
            "clamped_images",
            "environment_specular",
            "environment_irradiance",
            "shadow_views",
            "shadow_atlas",
            "card_shadow_atlas",
            "ambient_occlusion",
            "behind_the_glass",
            "behind_the_glass_nearness",
            "behind_the_glass_video",
            "far_sides_of_the_glass",
            "far_sides_nearness",
            "pixelCB",
        ]


#: The most pictures the engine lets one kernel draw into.
MOST_COLOR_TARGETS = 4


class StandInRequest:
    def __init__(self, arguments: "dict[str, Any]") -> None:
        assert len(arguments.get("color_attachment_formats", ())) <= MOST_COLOR_TARGETS, "the engine refuses more"
        self.arguments = arguments
        self.state = "building"
        self.refusal: "str | None" = None
        self.built = StandInKernel(arguments["label"])

    def kernel(self) -> StandInKernel:
        assert self.state == "ready"
        return self.built


class StandInBuffer:
    def __init__(self, data: bytes) -> None:
        self.data = bytearray(data)
        self.byte_size = len(data)

    def write(self, data: bytes, offset: int = 0) -> None:
        assert offset + len(data) <= self.byte_size
        self.data[offset : offset + len(data)] = data

    def indices(self, first: int, count: int) -> "tuple[int, ...]":
        return struct.unpack_from(f"<{count}I", self.data, 4 * first)


class StandInGpu:
    """A GPU building the matte kernels at once and each surface's own when a test says so."""

    def __init__(self) -> None:
        #: Every surface's kernel asked for.
        self.requests: "list[StandInRequest]" = []
        self.index_buffers: "list[StandInBuffer]" = []
        #: The arguments of the matte kernels.
        self.matte: "list[dict[str, Any]]" = []

    def create_graphics_kernel(self, **arguments: Any) -> StandInKernel:
        self.matte.append(arguments)
        return StandInKernel(arguments["label"])

    def request_graphics_kernel(self, **arguments: Any) -> StandInRequest:
        if arguments["label"] == "scene-render-behind-the-glass":
            self.behind_the_glass = StandInRequest(arguments)
            self.behind_the_glass.state = "ready"
            return self.behind_the_glass
        if arguments["label"] == "scene-render-far-sides":
            self.far_sides = StandInRequest(arguments)
            self.far_sides.state = "ready"
            return self.far_sides
        self.requests.append(StandInRequest(arguments))
        return self.requests[-1]

    def acquire_texture(self, width: int, height: int, texture_format: str, usage: "list[str]", **_more: Any) -> Any:
        return SimpleNamespace(size=(width, height), format=texture_format)

    def create_geometry_buffer(self, data: bytes, usage: "list[str]") -> StandInBuffer:
        assert usage == ["index"]
        self.index_buffers.append(StandInBuffer(data))
        return self.index_buffers[-1]

    def build_all(self) -> None:
        for request in self.requests:
            request.state = "ready"


#: Every corner of a drawing one mesh's, shown anywhere, as `DrawingTextures.meshes_shown` hands it on.
SHOWN_ANYWHERE = [bytes(4), bytes([1]), bytes(48), bytes(8), b""]
#: What a drawing whose corners are each a vertex of their own says of them.
NO_VERTEX_SHARED = {"vertices_generation": 1, "vertex_of_each_corner": numpy.arange(4096, dtype="<u4").tobytes()}


def a_document_s_row(document: Path, **changed: Any) -> "dict[str, Any]":
    """The material of `document` on two opaque meshes, as the drawing hands it on."""
    return {
        "index": 3,
        "path": "/World/Looks/Parquet",
        "document": str(document),
        "material": "parquet",
        "images": [("./parquet_diff.jpg", 2), ("./parquet_nor_gl.jpg", 5)],
        "given": [],
        "opaque": [(0, 6), (12, 6)],
        "see_through": [],
        "copied": [],
        **changed,
    }


#: What a drawing of a scene without lights says of them: each one's path and kind, the corners of
#: its cards' shadows' casters and its dome's image.
NO_LIGHTS: "dict[str, Any]" = {"lights": [], "card_shadow_casters": (0, 0), "environment": None}


class StandInTextures:
    """A drawing holding the material of `document` alone."""

    def __init__(self, document: Path, **changed: Any) -> None:
        self.materialx_materials = [a_document_s_row(document, **changed)]
        self.preview_surface_materials: "list[dict[str, Any]]" = []
        #: The images each material's record names, by its index, then those the lights' name.
        self.images_read: "tuple[list[list[int]], list[int]]" = ([[], [], [], [2, 5]], [])
        self.see_through = [mesh for row in self.materialx_materials for mesh in row["see_through"]]
        self.meshes_shown = SHOWN_ANYWHERE
        self.__dict__.update(NO_VERTEX_SHARED)
        self.__dict__.update(NO_LIGHTS)


DRAW_ARGUMENTS = {
    "bindings": {
        "records": "records-texture",
        "images": ["image"],
        "clamped_images": ["image"],
        "deformations": "deformations-texture",
    },
    "vertex_buffers": ["vertices"],
    "index_buffer": "indices",
    "index_type": "uint32",
    "index_count": 18,
}
TARGETS = {
    HDR_COLOR: "hdr",
    DEPTH_ATTACHMENT: "depth",
    BEHIND_THE_GLASS: "behind",
    NEARNESS_BEHIND_THE_GLASS: "nearness behind",
    NEARNESS: "nearness",
    SHOWN_AS_IT_ARRIVES: "shown",
    SHOWN_BEHIND_THE_GLASS: "shown behind",
    VIDEO_LIGHT: "video",
}
LIT_BY = {
    "environment_specular": "specular-cube",
    "environment_irradiance": "irradiance-cube",
    "shadow_views": "views",
    "shadow_atlas": "atlas",
    "card_shadow_atlas": "card-atlas",
    "ambient_occlusion": "occlusion",
    "area_light_table": "table",
}


def view_from(eye: "tuple[float, float, float]") -> Any:
    """The view of a camera at `eye` facing -Z, as `DrawingTextures.view` hands one back."""
    return ((0.0,) * 16, eye, (0.0, 0.0, -1.0), 0.1, 100.0, False)


VIEW = view_from((0.0, 0.0, 5.0))


def a_scene_render_s_materials(gpu: StandInGpu) -> MaterialXMaterials:
    return MaterialXMaterials(
        gpu,
        "",
        {
            "vertex_source": "vertex",
            "push_constant_size": 4,
            "vertex_input": [],
            "depth_test": "greater",
            "cull_mode": "none",
            "samplers": {"images": {"filter": "linear"}, "clamped_images": {}},
        },
    )


def drawn_by(
    materials: MaterialXMaterials,
    gpu: StandInGpu,
    textures: Any,
    view: Any = VIEW,
    copies: "Mapping[int, CopiesOfAnObject]" = {},
) -> "list[Any]":
    """Every pass a frame draws the surfaces of `textures` with, seen through `view`, without those
    whose flag is off."""
    passes = every_pass(materials, gpu, textures, view, copies)
    enabled = materials.in_the_picture.enabled
    return [each for each in passes if each.enabled_by is None or enabled[each.enabled_by]]


def every_pass(
    materials: MaterialXMaterials,
    gpu: StandInGpu,
    textures: Any,
    view: Any = VIEW,
    copies: "Mapping[int, CopiesOfAnObject]" = {},
) -> "list[Any]":
    """Every pass a frame's program holds to draw the surfaces of `textures`, seen through `view`."""
    seen = materials.in_the_picture
    materials.plan(gpu, seen, textures, view, copies)
    return seen.passes(
        gpu, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, view[1], copies, "nearness", lambda cards: []
    )


def corners_drawn(drawn: Any) -> "list[int]":
    """The corners `drawn` draws this frame, in order, through the ranges it names where it does."""
    arguments = plainly(drawn.arguments)
    held, window = arguments["index_buffer"], (arguments["first_index"], arguments["index_count"])
    if "index_ranges" not in arguments:
        return [*held.indices(*window)]
    read = arguments["index_ranges"].indices(2 * arguments["first_range"], 2 * arguments["range_count"])
    ranges = [*zip(read[::2], read[1::2])]
    end = sum(window)
    assert all(window[0] <= first and first + count <= end for first, count in ranges if count), "as the engine asks"
    return [corner for first, count in ranges for corner in held.indices(first, count)]


def values_of_the_draw(drawn: Any) -> bytes:
    """The bytes of the uniform buffer `drawn` draws its surfaces with this frame."""
    return plainly(drawn.arguments["bindings"]["pixelCB"])


def is_matte(drawn: Any) -> bool:
    return drawn.kernel.label.startswith("scene-render-matte")


def draws_solid_parts(drawn: Any) -> bool:
    """Whether `drawn` draws the depth of cut-out surfaces' solid parts rather than a surface."""
    return drawn.kernel.label == "scene-render-cut-outs"


def draws_far_sides(drawn: Any) -> bool:
    """Whether `drawn` draws the far sides of the glass rather than a surface of the picture."""
    return drawn.kernel.label == "scene-render-far-sides"


def copies_what_is_behind(drawn: Any) -> bool:
    """Whether `drawn` copies the light behind the glass rather than drawing a surface."""
    return drawn.arguments["color_targets"] == [TARGETS[BEHIND_THE_GLASS], TARGETS[SHOWN_BEHIND_THE_GLASS]]


def passes_until(
    materials: MaterialXMaterials, gpu: StandInGpu, textures: Any, done: "Callable[[list[Any]], object]", **seen: Any
) -> "list[Any]":
    """The passes of the first frame `done` says is the one waited for."""
    deadline = time.monotonic() + 30.0
    while True:
        drawn = drawn_by(materials, gpu, textures, **seen)
        if done(drawn):
            return drawn
        assert time.monotonic() < deadline, "the surfaces never reached what the test waits for"
        time.sleep(0.01)


def ready_passes(materials: MaterialXMaterials, gpu: StandInGpu, textures: Any, **seen: Any) -> "list[Any]":
    """The passes drawing the surfaces' light once every kernel they ask for is built."""

    def none_matte(drawn: "list[Any]") -> bool:
        gpu.build_all()
        return not any(map(is_matte, drawn))

    drawn = passes_until(materials, gpu, textures, none_matte, **seen)
    return [each for each in drawn if not (copies_what_is_behind(each) or draws_solid_parts(each) or draws_far_sides(each))]
