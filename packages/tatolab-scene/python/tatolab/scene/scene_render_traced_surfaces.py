# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the rays finding Scene Render's bounced light and reflections know of the surfaces they meet
(`scene_render_what_rays_meet`).

What a ray meets is known by its triangle. Its normal, in its mesh's own space, and where on its
material's image its corners lie are written into a texture when the vertices change, a texel a
triangle, and each placed mesh into another when what is placed changes. A bent mesh's normal is that
of the triangle as `scene_render_bent_meshes_posed` left its corners.
"""

from __future__ import annotations

import struct
from typing import Any

import numpy

from . import _native
from .scene_render_occlusion import rays_of
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE, TexelsCopiedInOnTheGpu
from .scene_render_traced_scene import TracedScene
from .scene_render_what_rays_meet import (
    LEAST_DOUBLINGS,
    MET_VIEW_FORMAT,
    MOST_DOUBLINGS,
    NORMAL_STEPS,
    PACKED_STEPS,
    RAYS_PLACED_BINDING,
    RAYS_POSED_BINDING,
    RAYS_TRIANGLES_BINDING,
    RAYS_VIEW_FORMAT,
)

_FLOATS_FORMAT = "rgba32_float"
_WIDTH = _native.DrawingTextures.DATA_TEXTURE_WIDTH
_FLOATS_PER_CORNER = _native.DrawingTextures.FLOATS_PER_CORNER
#: Where a corner's texture coordinates and its triangle's normal lie among its floats.
_COORDINATES, _FACE_NORMAL = slice(7, 9), slice(9, 12)
#: How many triangles are laid out at once, so a scene of millions takes little memory beside its own.
_TRIANGLES_AT_ONCE = 1 << 18
#: After how many frames the numbers the rays are turned by begin again, well inside a float's reach.
_FRAMES_NUMBERED = 4096


def triangles_told(vertices: bytes) -> "numpy.ndarray":
    """For each triangle of `vertices`, four floats: its normal as the two numbers of an octahedron's
    face with how large the part of its image it covers is, and the place on that part of each of its
    corners."""
    corners = numpy.frombuffer(vertices, dtype="<f4").reshape(-1, 3, _FLOATS_PER_CORNER)
    told = numpy.zeros((len(corners), 4), dtype="<f4")
    for first in range(0, len(corners), _TRIANGLES_AT_ONCE):
        some = corners[first : first + _TRIANGLES_AT_ONCE]
        normals = some[:, 0, _FACE_NORMAL].astype(numpy.float64)
        normals /= numpy.maximum(numpy.abs(normals).sum(axis=1, keepdims=True), 1e-12)
        folded = (1.0 - numpy.abs(normals[:, 1::-1])) * numpy.where(normals[:, :2] >= 0.0, 1.0, -1.0)
        flat = numpy.where(normals[:, 2:] < 0.0, folded, normals[:, :2]) * 0.5 + 0.5
        places = numpy.nan_to_num(some[:, :, _COORDINATES].astype(numpy.float64), posinf=0.0, neginf=0.0)
        # Whole images off the middle one, which an image that repeats shows the same. One that ends at
        # its edges is left where it is while the triangle lies on it.
        lowest = places.min(axis=1)
        lies_on_it = (lowest >= 0.0).all(axis=1) & (places <= 1.0).all(axis=(1, 2))
        places -= numpy.where(lies_on_it[:, None], 0.0, numpy.floor(lowest))[:, None]
        doublings = numpy.ceil(numpy.log2(numpy.maximum(places.max(axis=(1, 2)), 1e-9)))
        doublings = numpy.clip(doublings + LEAST_DOUBLINGS, 0, MOST_DOUBLINGS)
        steps = numpy.rint(numpy.clip(places / numpy.exp2(doublings - LEAST_DOUBLINGS)[:, None, None], 0.0, 1.0) * PACKED_STEPS)
        normal_steps = numpy.rint(numpy.clip(flat, 0.0, 1.0) * NORMAL_STEPS)
        into = told[first : first + len(some)]
        into[:, 0] = normal_steps[:, 0] + normal_steps[:, 1] * (NORMAL_STEPS + 1) + doublings * (NORMAL_STEPS + 1) ** 2
        into[:, 1:] = steps[:, :, 0] + steps[:, :, 1] * (PACKED_STEPS + 1)
    return told


def rays_view(view: Any, extent: "tuple[int, int]", pixels_each_way: int, frame: int, phase: int = 0, checkered: int = 0) -> bytes:
    """The numbers the rays' passes read, for a picture `extent` pixels drawn through `view` of which
    one traced stands for `pixels_each_way`, in the frame numbered `frame`, the reflections' ways drawn
    in `phase`, `checkered` being the color of the squares traced, 1 or 2, or 0 for every pixel."""
    origins, directions = rays_of(view)
    _, _, _, near, far, orthographic = view
    firsts = (0.0 if orthographic else 1.0, 0.0, 0.0, 0.0, 0.0, 0.0)
    seen = [float(number) for row, fourth in zip([*origins, *directions], firsts) for number in (*row, fourth)]
    return struct.pack(
        RAYS_VIEW_FORMAT, *seen, float(extent[0]), float(extent[1]), float(pixels_each_way),
        float(frame % _FRAMES_NUMBERED), 1.0 / near, 1.0 / far, float(phase), float(checkered),
    )


def met_view(
    seen: bytes,
    view: Any,
    viewed_before: Any,
    most_sent: float,
    lights_cast: bool,
    haze: "tuple[float, tuple[float, float, float]]" = (0.0, (0.0, 0.0, 0.0)),
) -> bytes:
    """`seen`, `rays_view`'s numbers, with where the picture drawn through `view` shows what the rays
    meet, where the one before, drawn through `viewed_before`, did, the `most_sent` by a surface, whether the
    `lights_cast` shadows, and the `haze` their light comes back through, as the haze's passes take it."""
    clip = numpy.array(view[0], numpy.float64).reshape(4, 4)
    clip_before = numpy.array((viewed_before if viewed_before is not None else view)[0], numpy.float64)
    return struct.pack(
        MET_VIEW_FORMAT, *struct.unpack(RAYS_VIEW_FORMAT, seen), *clip_before.reshape(-1).tolist(),
        *clip[[0, 1, 3]].reshape(-1).tolist(), most_sent, float(lights_cast), 0.0, 0.0,
        *haze[1], haze[0],
    )


class _TexelsHeld:
    """A texture of floats made again when it must be larger, and filled when what it holds changes."""

    def __init__(self) -> None:
        self.texture: Any = None
        self._filled_through = TexelsCopiedInOnTheGpu()
        self._written: Any = None

    def fill(self, gpu: Any, stands_for: Any, texels: "numpy.ndarray") -> None:
        """Have the texture hold `texels`, floats four to a texel, which `stands_for` names."""
        rows = max(-(-texels.size // (4 * _WIDTH)), 1)
        if self.texture is None or self.texture.height != rows:
            held, self.texture = self.texture, None
            if held is not None:
                held.close()
            self.texture = gpu.acquire_texture(
                _WIDTH, rows, _FLOATS_FORMAT, COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True
            )
        # Filled again next frame, whatever keeps this fill from the GPU.
        self._written = None
        whole = numpy.zeros(rows * _WIDTH * 4, dtype="<f4")
        whole[: texels.size] = texels.reshape(-1)
        self._filled_through.fill(gpu, self.texture, whole.tobytes(), numpy.float32)
        self._written = stands_for

    def holds(self, stands_for: Any) -> bool:
        return self.texture is not None and self._written is not None and self._written == stands_for


class TracedSurfaces:
    """The surfaces of the scene the rays meet, kept in step with what is drawn."""

    def __init__(self) -> None:
        self._triangles, self._placed = _TexelsHeld(), _TexelsHeld()
        self._scene: "TracedScene | None" = None
        self._posed_corners: Any = None
        #: Whether the scene's lights cast shadows this frame, on what the rays meet too.
        self.lights_cast = True

    def follow(self, gpu: Any, textures: Any, scene: TracedScene, posed_corners: Any) -> bool:
        """Have the rays know what they meet in `scene`, which holds what `textures` draws, its
        bent meshes' corners in the geometry buffer `posed_corners`; whether that is every mesh that
        casts a shadow. Raises `RuntimeError` when the GPU has no room for it."""
        self._scene = self._posed_corners = None
        if scene.structure is None or not scene.holds_every_mesh:
            return False
        if not self._triangles.holds(textures.vertices_generation):
            self._triangles.fill(gpu, textures.vertices_generation, triangles_told(textures.vertices))
        written = scene.placed_told.tobytes()
        if not self._placed.holds(written):
            self._placed.fill(gpu, written, scene.placed_told)
        self._scene, self._posed_corners = scene, posed_corners
        return True

    @property
    def structure(self) -> Any:
        """What the rays are traced through."""
        assert self._scene is not None
        return self._scene.structure

    @property
    def bindings(self) -> "dict[str, Any]":
        """What `WHAT_RAYS_MEET_SLANG` reads of the surfaces."""
        return {
            RAYS_TRIANGLES_BINDING: self._triangles.texture,
            RAYS_PLACED_BINDING: self._placed.texture,
            RAYS_POSED_BINDING: self._posed_corners,
        }
