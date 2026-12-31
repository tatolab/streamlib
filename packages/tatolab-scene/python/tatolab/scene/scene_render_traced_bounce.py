# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's bounced light found with rays, in place of the scan of the picture: on a GPU that
traces rays from a dispatch, a surface is lit by all the surfaces around it, also those outside the
picture or hidden in it (`scene_render_traced_bounce_shaders`). What the rays find takes the place of
the scan's own first pass, and the averages after it stay as they are.

A scene holding a mesh rays cannot be traced through as it is drawn (`scene_render_traced_scene`)
keeps the scan, as does a GPU that traces no rays. The rays go through camera cards, which are cut out
by a video's mask: they send the surfaces around them no light, and hide none from them.

What a ray meets is known by its triangle. Its normal, in its mesh's own space, and where on its
material's image it lies are written into a texture when the vertices change, two triangles a texel,
and each placed mesh into another when what is placed changes. A bent mesh's normal is that of the
triangle as `scene_render_bent_meshes_posed` left its corners.
"""

from __future__ import annotations

import struct
from typing import Any

import numpy

from . import _native
from .scene_render_bounce import BOUNCE_FORMAT, BRIGHTEST_BOUNCED, BouncedLight, LightTheRaysFound, halvings_to_scan
from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, HDR_BRIGHTEST, NEARNESS, NORMALS, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, Groups, PerFrame, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_occlusion import rays_of
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE, TexelsCopiedInOnTheGpu
from .scene_render_traced_bounce_shaders import (
    BOUNCE_BROUGHT_BACK_BINDING,
    BOUNCE_LIGHT_RAYS_SLANG,
    BOUNCE_LIGHT_SEEN_BINDING,
    BOUNCE_MET_BINDING,
    BOUNCE_MET_FRAGMENT_SLANG,
    BOUNCE_MET_VIEW_FORMAT,
    BOUNCE_MOTION_BINDING,
    BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG,
    BOUNCE_PLACED_BINDING,
    BOUNCE_POSED_BINDING,
    BOUNCE_RAYS_GROUP,
    BOUNCE_RAYS_NEARNESS_BINDING,
    BOUNCE_RAYS_NORMALS_BINDING,
    BOUNCE_RAYS_SLANG,
    BOUNCE_RAYS_VIEW_BINDING,
    BOUNCE_RAYS_VIEW_FORMAT,
    BOUNCE_SCENE_BINDING,
    BOUNCE_SENT_BINDING,
    BOUNCE_SO_FAR_BINDINGS,
    BOUNCE_TRIANGLES_BINDING,
    BOUNCE_WAY_BINDING,
    PACKED_STEPS,
)
from .scene_render_traced_scene import TracedScene

_FLOATS_FORMAT = "rgba32_float"
_WIDTH = _native.DrawingTextures.DATA_TEXTURE_WIDTH
_FLOATS_PER_CORNER = _native.DrawingTextures.FLOATS_PER_CORNER
#: Where a corner's texture coordinates and its triangle's normal lie among its floats.
_COORDINATES, _FACE_NORMAL = slice(7, 9), slice(9, 12)
#: How many triangles are laid out at once, so a scene of millions takes little memory beside its own.
_TRIANGLES_AT_ONCE = 1 << 18
#: After how many frames the numbers the rays are turned by begin again, well inside a float's reach.
_FRAMES_NUMBERED = 4096


def _packed(first: "numpy.ndarray", second: "numpy.ndarray") -> "numpy.ndarray":
    """Two numbers from 0 to 1 in one that a 32-bit float holds exactly."""
    steps = numpy.rint(numpy.clip([first, second], 0.0, 1.0) * PACKED_STEPS)
    return steps[0] + steps[1] * (PACKED_STEPS + 1)


def triangles_told(vertices: bytes) -> "numpy.ndarray":
    """For each triangle of `vertices`, its normal as the two numbers of an octahedron's face and the
    place on its image its middle lies at, two floats a triangle."""
    corners = numpy.frombuffer(vertices, dtype="<f4").reshape(-1, 3, _FLOATS_PER_CORNER)
    told = numpy.zeros((len(corners), 2), dtype="<f4")
    for first in range(0, len(corners), _TRIANGLES_AT_ONCE):
        some = corners[first : first + _TRIANGLES_AT_ONCE]
        normals = some[:, 0, _FACE_NORMAL].astype(numpy.float64)
        normals /= numpy.maximum(numpy.abs(normals).sum(axis=1, keepdims=True), 1e-12)
        folded = (1.0 - numpy.abs(normals[:, 1::-1])) * numpy.where(normals[:, :2] >= 0.0, 1.0, -1.0)
        flat = numpy.where(normals[:, 2:] < 0.0, folded, normals[:, :2]) * 0.5 + 0.5
        middles = some[:, :, _COORDINATES].astype(numpy.float64).mean(axis=1)
        within = numpy.where((middles >= 0.0) & (middles <= 1.0), middles, middles - numpy.floor(middles))
        within = numpy.nan_to_num(within)
        told[first : first + len(some), 0] = _packed(flat[:, 0], flat[:, 1])
        told[first : first + len(some), 1] = _packed(within[:, 0], within[:, 1])
    return told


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


class _Held:
    """What the program holds for a picture halved so many times for its rays."""

    def __init__(self, halvings: int) -> None:
        def held(name: str, texture_format: str, usage: "list[str]", history: bool = False) -> ProgramTexture:
            return ProgramTexture(f"bounce {name}", texture_format, tuple(usage), halvings, history)

        stored = ["storage_binding", "texture_binding"]
        self.met = held("rays met", _FLOATS_FORMAT, stored)
        self.way = held("ways to a light", _FLOATS_FORMAT, DRAWN_AND_READ_USAGE)
        self.sent = held("light sent", BOUNCE_FORMAT, DRAWN_AND_READ_USAGE)
        self.brought_back = held("light brought back", BOUNCE_FORMAT, stored)
        self.so_far = (
            held("light so far", BOUNCE_FORMAT, DRAWN_AND_READ_USAGE, True),
            held("frames so far", _FLOATS_FORMAT, DRAWN_AND_READ_USAGE, True),
        )

    def names(self) -> "list[str]":
        return [each.name for each in (self.met, self.way, self.sent, self.brought_back, *self.so_far)]


class TracedBounce:
    """The kernels finding the bounced light with rays, and the surfaces they meet."""

    def __init__(self, gpu: Any, frame_gpu: Any) -> None:
        """The graphics kernels come from the full access `gpu`, and the compute kernels from the
        limited access `frame_gpu`, which alone creates them."""
        self._triangles, self._placed = _TexelsHeld(), _TexelsHeld()
        self._scene: "TracedScene | None" = None
        self._posed_corners: Any = None
        self._held: "dict[int, _Held]" = {}
        self._frame = 0
        # The size of the picture whose rays the average holds, and of the one laid out.
        self._extent_before: "tuple[int, int] | None" = None
        self._extent_planned: "tuple[int, int] | None" = None
        #: Whether the GPU traces rays from a dispatch.
        self.served = True
        size = struct.calcsize(BOUNCE_RAYS_VIEW_FORMAT)
        try:
            self._rays = frame_gpu.create_compute_kernel(source=BOUNCE_RAYS_SLANG, push_constant_size=size)
            self._light_rays = frame_gpu.create_compute_kernel(source=BOUNCE_LIGHT_RAYS_SLANG, push_constant_size=size)
        except RuntimeError:
            self.served = False
            return
        self._met = gpu.create_graphics_kernel(
            color_attachment_formats=[_FLOATS_FORMAT, BOUNCE_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=BOUNCE_MET_FRAGMENT_SLANG,
            label="scene-render-bounce-met",
            push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
        )
        self._over_the_frames = gpu.create_graphics_kernel(
            color_attachment_formats=[BOUNCE_FORMAT, BOUNCE_FORMAT, BOUNCE_FORMAT, _FLOATS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG,
            label="scene-render-bounce-over-the-frames",
        )

    def names(self) -> "list[str]":
        """The name the program holds each of its textures under."""
        return _Held(0).names()

    def let_go(self) -> None:
        """Find no bounced light until the scene is followed again."""
        self._scene = self._posed_corners = None

    def follow(self, gpu: Any, textures: Any, scene: TracedScene, posed_corners: Any) -> None:
        """Have this frame's rays know what they meet in `scene`, which holds what `textures`
        draws, its bent meshes' corners in the geometry buffer `posed_corners`, and find the bounced light where that is every mesh that casts a shadow. Raises
        `RuntimeError` when the GPU has no room for it."""
        if scene.structure is None or not scene.holds_every_mesh:
            return
        if not self._triangles.holds(textures.vertices_generation):
            self._triangles.fill(gpu, textures.vertices_generation, triangles_told(textures.vertices))
        written = scene.placed_told.tobytes()
        if not self._placed.holds(written):
            self._placed.fill(gpu, written, scene.placed_told)
        self._scene, self._posed_corners = scene, posed_corners

    @property
    def finds_it(self) -> bool:
        """Whether this frame's rays find the bounced light."""
        return self._scene is not None

    def passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        before: "tuple[Any, Any]",
        exposure: float,
        motion: Any,
        scene_bindings: "dict[str, Any]",
        constants: Any,
    ) -> "LightTheRaysFound | None":
        """The passes finding what light this frame's rays bring back to a picture `extent` pixels
        drawn through `view`, from the depth and normals pass's targets in `drawn` and the frame
        before's light and view `before`, and what averages it over the frames, each pixel having
        moved by `motion`; `scene_bindings` is what the surfaces read of the scene and its lights, and
        `constants` the block they read. `None` where rays do not find it, or no light of a frame
        before is held to read."""
        scene = self._scene
        if scene is None or before[0] is None:
            return None
        # One ray for every other pixel each way of those the averages run over.
        halvings = halvings_to_scan(extent) + 1
        held = self._held.setdefault(halvings, _Held(halvings))
        light_before, viewed_before = before
        origins, directions = rays_of(view)
        _, _, _, near, far, orthographic = view
        firsts = (0.0 if orthographic else 1.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        seen = [float(number) for row, fourth in zip([*origins, *directions], firsts) for number in (*row, fourth)]
        numbers = [
            *seen, float(extent[0]), float(extent[1]), float(1 << halvings), float(self._frame % _FRAMES_NUMBERED),
            1.0 / near, 1.0 / far, 0.0, 0.0,
        ]
        rays_view = PerFrame(struct.pack(BOUNCE_RAYS_VIEW_FORMAT, *numbers))
        clip = numpy.array(view[0], numpy.float64).reshape(4, 4)
        clip_before = numpy.array((viewed_before if viewed_before is not None else view)[0], numpy.float64)
        most_sent = min(BRIGHTEST_BOUNCED / max(exposure, 1e-6), HDR_BRIGHTEST)
        met_view = PerFrame(
            struct.pack(
                BOUNCE_MET_VIEW_FORMAT, *numbers, *clip_before.reshape(-1).tolist(),
                *clip[[0, 1, 3]].reshape(-1).tolist(), most_sent, 0.0, 0.0, 0.0,
            )
        )
        surfaces = {BOUNCE_RAYS_NEARNESS_BINDING: drawn[NEARNESS], BOUNCE_RAYS_NORMALS_BINDING: drawn[NORMALS]}
        across, down = (max(side >> halvings, 1) for side in extent)
        groups = Groups((-(-across // BOUNCE_RAYS_GROUP), -(-down // BOUNCE_RAYS_GROUP), 1))

        def dispatched(kernel: Any, bindings: "dict[str, Any]") -> FramePass:
            return FramePass(
                BouncedLight.PART,
                kernel,
                {
                    "bindings": {BOUNCE_SCENE_BINDING: scene.structure, **surfaces, **bindings},
                    "group_count": groups,
                    "push_constants": rays_view,
                },
                BouncedLight.FLAG,
            )

        read = set(self._met.binding_names)
        met_bindings = {
            **scene_bindings,
            **surfaces,
            BOUNCE_RAYS_VIEW_BINDING: met_view,
            BOUNCE_LIGHT_SEEN_BINDING: light_before,
            BOUNCE_MET_BINDING: held.met,
            BOUNCE_TRIANGLES_BINDING: self._triangles.texture,
            BOUNCE_PLACED_BINDING: self._placed.texture,
            BOUNCE_POSED_BINDING: self._posed_corners,
        }
        passes = [
            dispatched(self._rays, {BOUNCE_MET_BINDING: held.met}),
            FramePass(
                BouncedLight.PART,
                self._met,
                {
                    # Only what its shader reads, as the kernel refuses the rest.
                    "bindings": {each: bound for each, bound in met_bindings.items() if each in read},
                    "color_targets": [held.way, held.sent],
                    "extent": ExtentOf(halvings),
                    "vertex_count": 3,
                    "push_constants": constants,
                },
                BouncedLight.FLAG,
            ),
            dispatched(
                self._light_rays,
                {
                    BOUNCE_MET_BINDING: held.met,
                    BOUNCE_WAY_BINDING: held.way,
                    BOUNCE_SENT_BINDING: held.sent,
                    BOUNCE_BROUGHT_BACK_BINDING: held.brought_back,
                },
            ),
        ]
        self._extent_planned = extent if viewed_before is not None else None
        return LightTheRaysFound(
            passes=passes,
            averaged_by=self._over_the_frames,
            averaged_from={
                BOUNCE_BROUGHT_BACK_BINDING: held.brought_back,
                BOUNCE_MOTION_BINDING: motion,
                **dict(zip(BOUNCE_SO_FAR_BINDINGS, (each.previous for each in held.so_far))),
            },
            kept=[each.current for each in held.so_far],
            goes_on=self._extent_before == extent,
        )

    def drawn(self, with_it: bool) -> None:
        """A frame was drawn, `with_it` bounced light or without, and is the one before the next."""
        self._extent_before = self._extent_planned if with_it and self.finds_it else None
        self._extent_planned = None
        self._frame += 1
