# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The meshes a skeleton or blend shapes bend, in the scene a Scene Render traces its rays through at
the pose of the very picture drawn: a dispatch writes where their corners are, bent as the vertex
stage bends them, and those meshes are built again over what it wrote, ahead of the frame's other
passes. A picture whose poses are the one before's does neither.

Their corners are written in the space their records place, so a copy of an instanced object stands
where its placing says.
"""

from __future__ import annotations

import struct
from operator import is_
from typing import Any

import numpy

from . import _native
from .scene_render_deformations import DEFORMATIONS_SLANG
from .scene_render_frame_passes import FramePass
from .scene_render_shaders import TEXELS_HELD_SLANG
from .scene_render_traced_scene import TRACED_USAGE, Casters

#: The pass the graph times both under.
BENT_MESHES_PASS = "bent meshes"
_FLOATS_PER_CORNER = _native.DrawingTextures.FLOATS_PER_CORNER
#: Of a corner's floats, those its pose is worked out from: its position, its mesh and its point.
_READ_OF_A_CORNER = numpy.array([0, 1, 2, 3, 13])
#: What the pass posing them reads of what the draws of the scene do.
_READ_OF_THE_SCENE = ("records", "deformations")
_POSITION_BYTES = 12
_CORNERS_IN_A_GROUP = 64
#: The most groups a row of a dispatch holds, inside what every GPU runs.
_GROUPS_ACROSS = 1 << 15

BENT_MESHES_SLANG = (
    TEXELS_HELD_SLANG
    + f"""
[[vk::binding(0, 0)]] Sampler2D records;
[[vk::binding(1, 0)]] Sampler2D deformations;
// Of each corner of the bent meshes, one after another: its position, its mesh and its point.
[[vk::binding(2, 0)]] StructuredBuffer<float> corners_at_rest;
[[vk::binding(3, 0)]] RWStructuredBuffer<float> corners_posed;
struct CornersToPose {{
    uint corner_count;
}};
[[vk::push_constant]] ConstantBuffer<CornersToPose> posing;
{DEFORMATIONS_SLANG}
[shader("compute")]
[numthreads({_CORNERS_IN_A_GROUP}, 1, 1)]
void main(uint3 group : SV_GroupID, uint within : SV_GroupIndex) {{
    uint corner = (group.y * {_GROUPS_ACROSS}u + group.x) * {_CORNERS_IN_A_GROUP}u + within;
    if (corner >= posing.corner_count) return;
    uint at = corner * {len(_READ_OF_A_CORNER)}u;
    float3 position = float3(corners_at_rest[at], corners_at_rest[at + 1u], corners_at_rest[at + 2u]);
    uint record = uint(corners_at_rest[at + 3u] + 0.5) * TEXELS_PER_MESH;
    uint point = uint(corners_at_rest[at + 4u]);
    float3 normal = float3(0.0, 0.0, 0.0), front = normal, tangent = normal, bitangent = normal;
    apply_the_blend_shapes(records, record, point, position, normal);
    apply_the_skin(records, record, point, position, normal, front, tangent, bitangent);
    corners_posed[corner * 3u] = position.x;
    corners_posed[corner * 3u + 1u] = position.y;
    corners_posed[corner * 3u + 2u] = position.z;
}}
"""
)


def corners_at_rest(vertices: bytes, casters: Casters) -> bytes:
    """What the pose of each corner of the bent meshes of `casters` is worked out from, one mesh after
    another as `Casters.first_posed` lays them out, out of the drawing's `vertices`."""
    corners = numpy.frombuffer(vertices, dtype="<f4").reshape(-1, _FLOATS_PER_CORNER)
    ranges = zip(casters.first_corners[casters.bent].tolist(), casters.counts[casters.bent].tolist())
    return numpy.concatenate([corners[first : first + count][:, _READ_OF_A_CORNER] for first, count in ranges]).tobytes()


class BentMeshesPosed:
    """The bent meshes of the scene the rays are traced through, posed anew where their pose changed."""

    #: The flag of the frame program its passes run by.
    FLAG = "bent meshes posed"

    def __init__(self, frame_gpu: Any) -> None:
        self._kernel = frame_gpu.create_compute_kernel(
            source=BENT_MESHES_SLANG, push_constant_size=struct.calcsize("<I")
        )
        self._laid_out: "tuple[Any, ...] | None" = None
        self._at_rest: Any = None
        self._posed: Any = None
        self._no_corners: Any = None
        self._corner_count = 0
        self._structure: Any = None
        self._meshes: "list[tuple[int, int]]" = []
        # The scene, the corners and the pose they hold once this frame ran, and those they held
        # after the last one drawn.
        self._planned: "tuple[Any, ...] | None" = None
        self._drawn: "tuple[Any, ...] | None" = None
        # The passes last handed on, and what they were made with.
        self._passes: "tuple[tuple[Any, ...], list[FramePass]] | None" = None

    def follow(self, gpu: Any, textures: Any, casters: Casters, structure: Any) -> bool:
        """Have this frame pose the bent meshes of `casters`, those of `textures`, in the scene
        `structure`; whether any moved since the frame before. Raises `RuntimeError` where the GPU has
        no room for them."""
        if structure is None or not casters.posed_corner_count:
            self.let_go()
            return False
        laid_out = (textures.vertices_generation, casters.laid_out_as)
        if laid_out != self._laid_out:
            self.let_go()
            at_rest = gpu.create_geometry_buffer(corners_at_rest(textures.vertices, casters), ["vertex", "storage"])
            self._posed = gpu.create_geometry_buffer(
                None, ["storage", TRACED_USAGE], casters.posed_corner_count * _POSITION_BYTES
            )
            self._at_rest, self._corner_count, self._laid_out = at_rest, casters.posed_corner_count, laid_out
            meshes = numpy.flatnonzero(casters.bent)
            self._meshes = list(zip(meshes.tolist(), casters.first_posed[meshes].tolist()))
        self._structure = structure
        self._planned = (structure, self._posed, textures.deformations_generation, casters.pose)
        return self._planned != self._drawn

    def let_go(self) -> None:
        """Pose nothing, and hold no corners."""
        self._laid_out = self._at_rest = self._posed = self._structure = self._planned = self._drawn = None
        self._meshes, self._corner_count, self._passes = [], 0, None

    def corners(self, gpu: Any) -> Any:
        """The posed corners for a shader to bind, or ones nothing reads where no mesh is bent."""
        if self._posed is not None:
            return self._posed
        if self._no_corners is None:
            self._no_corners = gpu.create_geometry_buffer(bytes(_POSITION_BYTES), ["vertex", "storage"])
        return self._no_corners

    @property
    def enabled(self) -> "dict[str, bool]":
        """Whether this frame's passes run."""
        return {} if self._planned is None else {self.FLAG: self._planned != self._drawn}

    def passes(self, scene_bindings: "dict[str, Any]") -> "list[FramePass]":
        """The passes posing the bent meshes and building them again, from what the draws of the scene
        read, `scene_bindings`: the ones of the frame before while they are made with the same."""
        if self._planned is None:
            return []
        made_with = (self._structure, self._posed, *(scene_bindings[name] for name in _READ_OF_THE_SCENE))
        if self._passes is None or not all(map(is_, made_with, self._passes[0])):
            self._passes = (made_with, self._passes_made(scene_bindings))
        return [*self._passes[1]]

    def _passes_made(self, scene_bindings: "dict[str, Any]") -> "list[FramePass]":
        groups = -(-self._corner_count // _CORNERS_IN_A_GROUP)
        return [
            FramePass(
                BENT_MESHES_PASS,
                self._kernel,
                {
                    "bindings": {
                        **{name: scene_bindings[name] for name in _READ_OF_THE_SCENE},
                        "corners_at_rest": self._at_rest,
                        "corners_posed": self._posed,
                    },
                    "group_count": (min(groups, _GROUPS_ACROSS), -(-groups // _GROUPS_ACROSS), 1),
                    "push_constants": struct.pack("<I", self._corner_count),
                },
                self.FLAG,
            ),
            # No kernel's: the program declares it as the build of a scene's meshes.
            FramePass(
                BENT_MESHES_PASS,
                None,
                {"structure": self._structure, "corners": self._posed, "meshes": self._meshes},
                self.FLAG,
            ),
        ]

    def drawn(self) -> None:
        """A frame was drawn, and is the one before the next."""
        self._drawn = self._planned
