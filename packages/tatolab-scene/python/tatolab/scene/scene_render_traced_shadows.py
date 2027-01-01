# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shadows Scene Render traces for its rect and disk lights, however many the scene holds.

The shadow atlas has tiles for a few lights alone, each seen from its middle. On a GPU that traces
rays from a dispatch, each pixel instead sends two rays a frame, picked among every rect and disk
light by what each sends it, one to a point of the face of a light its surface scatters and one for
the light it mirrors, so a shadow is as soft as the light's face makes it. What is found is the
share of those lights' light that arrives, averaged over the frames before and the pixels around
(`scene_render_traced_shadow_shaders`), which the surfaces take their light by.

Elsewhere, in the editor view, and behind see-through surfaces, the lights keep the atlas's shadows.
Where the scene holds what rays cannot be traced through as it is drawn (`scene_render_traced_scene`),
the lights with tiles keep them everywhere, and the rest are traced through what can be.

A picture of more than `MOST_PIXELS_TRACED` is traced at half its size each way,
or at half of that and so on: the smoothing keeps the shadows' edges to the surfaces they fall on.
"""

from __future__ import annotations

import functools
import struct
from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, NEARNESS, NORMALS, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, Groups, PerFrame, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_occlusion import rays_of
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_lights_worth_adding import LANDED_FRAGMENT_SLANG, WORTH_FRAGMENT_SLANG
from .scene_render_area_lights_reaching import TRIAL_LIGHTS
from .scene_render_lights_casting_shadows import DISK, RECT, lights_of
from .scene_render_traced_scene import TracedScene
from .scene_render_traced_shadow_shaders import (
    ARRIVES_BINDING,
    AVERAGE_FRAGMENT_SLANG,
    COLOR_BINDINGS,
    FOUND_BEFORE_BINDINGS,
    FOUND_BINDINGS,
    PICKS_FRAGMENT_SLANG,
    RAY_BINDINGS,
    RAYS_GROUP,
    RAYS_PUSH_CONSTANT_FORMAT,
    RAYS_SLANG,
    SMOOTHING_STEPS,
    SPREAD_FRAGMENT_SLANG,
    TRACED_MOTION_BINDING,
    TRACED_NEARNESS_BINDING,
    TRACED_NORMALS_BINDING,
    TRACED_SCENE_BINDING,
    TRACED_VIEW_BINDING,
    TRACED_VIEW_FORMAT,
    smoothing_fragment_slang,
)
from .scene_render_traced_shadows_read import MIRRORED_SHARE_BINDING, REST_BINDINGS, SCATTERED_SHARE_BINDING, WORTH_BINDINGS

#: What the pass finding the lights worth adding up is timed as.
WORTH_PART = "lights worth adding"
#: The most pixels a picture is traced at as it is: 1280x720's.
MOST_PIXELS_TRACED = 1280 * 720
#: How many frames after something moved its shadow is still taken to be moving.
FRAMES_A_MOVE_IS_FOLLOWED = 16
#: After how many frames the numbers the rays are picked by begin again, well inside a float's reach.
_FRAMES_NUMBERED = 4096

_SHARE_FORMAT = "rgba16_float"
_ARRIVES_FORMAT = "rgba8_unorm"
_WORTH_FORMAT = "rgba32_float"
_SHARES = (SCATTERED_SHARE_BINDING, MIRRORED_SHARE_BINDING)
#: A measurement's: the targets what lands on each pixel is drawn into.
_LANDED = ("lamps landed scattered", "lamps landed mirrored") if TRIAL_LIGHTS == "landed" else ()


def halvings_to_trace(extent: "tuple[int, int]") -> int:
    """How many times a picture of `extent` is halved each way for its rays."""
    halvings = 0
    while (extent[0] >> halvings) * (extent[1] >> halvings) > MOST_PIXELS_TRACED:
        halvings += 1
    return halvings


class _Held:
    """What the program holds for a picture halved so many times: each pixel's two rays and their
    colors, which the smoothing draws over once they are averaged, which rays arrive, and the average
    of the frames so far."""

    def __init__(self, halvings: int) -> None:
        def pair(name: str, history: bool = False) -> "tuple[ProgramTexture, ...]":
            return tuple(
                ProgramTexture(f"traced {what} {name}", _SHARE_FORMAT, tuple(DRAWN_AND_READ_USAGE), halvings, history)
                for what in ("scattered", "mirrored")
            )

        self.rays, self.colors, self.found = pair("rays"), pair("colors"), pair("shares found", True)
        self.worth = tuple(
            ProgramTexture(name, format, tuple(DRAWN_AND_READ_USAGE), halvings, False)
            for names, format in ((WORTH_BINDINGS, _WORTH_FORMAT), (REST_BINDINGS, _SHARE_FORMAT))
            for name in names
        )
        self.arrives = ProgramTexture(
            "traced rays arriving", _ARRIVES_FORMAT, ("storage_binding", "texture_binding"), halvings
        )


@functools.cache
def _names_of_those_held() -> "tuple[str, ...]":
    held = _Held(0)
    return tuple(texture.name for texture in (*held.rays, *held.colors, *held.found, *held.worth, held.arrives))


class TracedShadows:
    """The kernels tracing the lights' shadows, the scene they are traced through, and the one-texel
    stand-ins a picture without them binds in their place."""

    #: The part of the frame the shadows' targets belong to, which a refusal of them names.
    PART = "traced shadows"

    def __init__(self, gpu: Any, frame_gpu: Any, scene: TracedScene) -> None:
        """The rays are traced through `scene`. The graphics kernels come from the full access `gpu`,
        and the compute kernel from the limited access `frame_gpu`, which alone creates one."""
        self._scene = scene
        self._nothing_traced: "dict[str, Any] | None" = None
        self._refused_at: "tuple[int, int] | None" = None
        self._lights_to_trace = False
        self._extent_before: "tuple[int, int] | None" = None
        self._extent_planned: "tuple[int, int] | None" = None
        self._frame = 0
        self._frames_since_it_moved = 0
        self._drawing: Any = None
        self._held: "dict[int, _Held]" = {}
        self._targets = ProgramTargets({name: (_SHARE_FORMAT, DRAWN_AND_READ_USAGE) for name in (*_SHARES, *_LANDED)})
        #: Whether the GPU traces rays from a dispatch.
        self.served = True
        try:
            self._rays = frame_gpu.create_compute_kernel(
                source=RAYS_SLANG, push_constant_size=struct.calcsize(RAYS_PUSH_CONSTANT_FORMAT)
            )
        except RuntimeError:
            # As on a Mac: the lights keep the atlas's shadows, which are how it always drew them.
            self.served = False
            return

        def kernel(label: str, fragment: str, targets: int = 2, **arguments: Any) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=[_SHARE_FORMAT] * targets,
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                label=f"scene-render-traced-{label}",
                **arguments,
            )

        self._picks = kernel("picks", PICKS_FRAGMENT_SLANG, 4, push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE)
        self._worth = gpu.create_graphics_kernel(
            color_attachment_formats=[_WORTH_FORMAT, _WORTH_FORMAT, _SHARE_FORMAT, _SHARE_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=WORTH_FRAGMENT_SLANG,
            label="scene-render-lights-worth-adding",
            push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
        )
        self._landed = kernel("landed", LANDED_FRAGMENT_SLANG, push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE) if _LANDED else None
        self._average = kernel("average", AVERAGE_FRAGMENT_SLANG)
        self._smoothing = [kernel(f"smoothing-{step}", smoothing_fragment_slang(step)) for step in SMOOTHING_STEPS]
        self._spread = kernel("spread", SPREAD_FRAGMENT_SLANG)

    def names(self) -> "list[str]":
        """The name the program holds each of the shadows' textures under."""
        return [*_names_of_those_held(), *self._targets.names()]

    def has_lights_to_trace(self, textures: Any) -> bool:
        """Whether a light of `textures`, which is drawn this frame, casts a shadow rays find."""
        if textures is not self._drawing:
            self._drawing = textures
            self._frames_since_it_moved = -1
            self._lights_to_trace = any(
                light.kind in (RECT, DISK) and light.casts_shadow and light.intensity > 0.0 for light in lights_of(textures)
            )
        return self._lights_to_trace

    @property
    def finds_every_shadow(self) -> bool:
        """Whether the rays find the shadow of every rect and disk light, and none is left to the atlas."""
        return self._scene.holds_every_caster

    def follow(self, moved: bool) -> None:
        """This frame's rays are traced, through a scene of which something `moved` since the frame
        before."""
        self._frames_since_it_moved = 0 if moved else self._frames_since_it_moved + 1

    def passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        motion: Any,
        goes_on: bool,
        scene_bindings: "dict[str, Any]",
        constants: Any,
    ) -> "list[FramePass]":
        """The passes finding how much of the lights' light arrives at each pixel of a picture
        `extent` pixels drawn through `view`, from the depth and normals pass's targets in `drawn`
        and how each pixel moved, `motion`, since the frame before, which this one goes on from where
        `goes_on` says; `scene_bindings` what the surfaces read of the scene and its lights, and
        `constants` the block they read."""
        halvings = halvings_to_trace(extent)
        held = self._held.setdefault(halvings, _Held(halvings))
        origins, directions = rays_of(view)
        _, _, _, near, far, orthographic = view
        rows = [*origins, *directions]
        firsts = (0.0 if orthographic else 1.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        seen = [float(number) for row, fourth in zip(rows, firsts) for number in (*row, fourth)]
        pixels_each_way = float(1 << halvings)
        size = [float(extent[0]), float(extent[1]), pixels_each_way]
        depths = [1.0 / near, 1.0 / far]
        block = PerFrame(
            struct.pack(
                TRACED_VIEW_FORMAT,
                *seen,
                *size,
                float(self._frame % _FRAMES_NUMBERED),
                *depths,
                float(goes_on and self._extent_before == extent),
                float(self._frames_since_it_moved >= FRAMES_A_MOVE_IS_FOLLOWED),
                float(self._scene.holds_every_caster),
                0.0, 0.0, 0.0,
            )
        )
        self.seen = {TRACED_VIEW_BINDING: block}
        self._extent_planned = extent
        nearness, normals = drawn[NEARNESS], drawn[NORMALS]
        surfaces = {TRACED_VIEW_BINDING: block, TRACED_NORMALS_BINDING: normals}

        # Timed together, under one name.
        def drawing(kernel: Any, bindings: "dict[str, Any]", targets: "tuple[Any, ...]", **arguments: Any) -> FramePass:
            # Only what its shader reads, as the kernel refuses the rest.
            read = set(kernel.binding_names)
            return FramePass(
                self.PART,
                kernel,
                {
                    "bindings": {name: bound for name, bound in bindings.items() if name in read},
                    "color_targets": list(targets),
                    "extent": ExtentOf(halvings),
                    "vertex_count": 3,
                    **arguments,
                },
            )

        def read(names: "tuple[str, str]", from_: "tuple[Any, ...]") -> "dict[str, Any]":
            return dict(zip(names, from_))

        found_now = tuple(texture.current for texture in held.found)
        drawn_in_turn = [found_now, *(held.rays if step % 2 == 0 else held.colors for step in range(len(SMOOTHING_STEPS)))]
        across, down = (max(side >> halvings, 1) for side in extent)
        self._worth_now = held.worth
        return [
            FramePass(
                WORTH_PART,
                self._worth,
                {
                    "bindings": {
                        name: bound
                        for name, bound in {**scene_bindings, **surfaces, TRACED_NEARNESS_BINDING: nearness}.items()
                        if name in set(self._worth.binding_names)
                    },
                    "color_targets": list(held.worth),
                    "extent": ExtentOf(halvings),
                    "vertex_count": 3,
                    "push_constants": constants,
                },
            ),
            drawing(
                self._picks,
                {**scene_bindings, **surfaces, TRACED_NEARNESS_BINDING: nearness},
                (*held.rays, *held.colors),
                push_constants=constants,
            ),
            FramePass(
                self.PART,
                self._rays,
                {
                    "bindings": {
                        TRACED_SCENE_BINDING: self._scene.structure,
                        TRACED_NEARNESS_BINDING: nearness,
                        TRACED_NORMALS_BINDING: normals,
                        **read(RAY_BINDINGS, held.rays),
                        ARRIVES_BINDING: held.arrives,
                    },
                    "group_count": Groups((-(-across // RAYS_GROUP), -(-down // RAYS_GROUP), 1)),
                    "push_constants": PerFrame(
                        struct.pack(RAYS_PUSH_CONSTANT_FORMAT, *seen, *size, 0.0, *depths, 0.0, 0.0)
                    ),
                },
            ),
            drawing(
                self._average,
                {
                    TRACED_VIEW_BINDING: block,
                    TRACED_NEARNESS_BINDING: nearness,
                    TRACED_MOTION_BINDING: motion,
                    ARRIVES_BINDING: held.arrives,
                    **read(COLOR_BINDINGS, held.colors),
                    **read(FOUND_BEFORE_BINDINGS, tuple(texture.previous for texture in held.found)),
                },
                found_now,
            ),
            *(
                drawing(kernel, {**surfaces, **read(FOUND_BINDINGS, from_)}, into)
                for kernel, from_, into in zip(self._smoothing, drawn_in_turn, drawn_in_turn[1:])
            ),
            drawing(
                self._spread,
                {**surfaces, TRACED_NEARNESS_BINDING: nearness, **read(FOUND_BINDINGS, drawn_in_turn[-1])},
                tuple(self._targets[name] for name in _SHARES),
                extent=ExtentOf(),
            ),
            *(
                [
                    FramePass(
                        "lamps landing",
                        self._landed,
                        {
                            "bindings": {
                                name: bound
                                for name, bound in {
                                    **scene_bindings, **surfaces, TRACED_NEARNESS_BINDING: nearness,
                                    **{name: self._targets[name] for name in _SHARES},
                                    **{texture.name: texture for texture in held.worth},
                                }.items()
                                if name in set(self._landed.binding_names)
                            },
                            "color_targets": [self._targets[name] for name in _LANDED],
                            "extent": ExtentOf(),
                            "vertex_count": 3,
                            "push_constants": constants,
                        },
                    )
                ]
                if self._landed is not None
                else []
            ),
        ]

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the shadows' targets at `extent`, for `reason`: warned about
        once for the size, and the picture is drawn with the atlas's alone."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render draws without traced shadows at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self, with_them: bool) -> None:
        """A frame was drawn, `with_them` or without, and is the one before the next."""
        self._extent_before = self._extent_planned if with_them else None
        # Counted from the first frame with them, as the bounced light's are.
        self._frame = self._frame + 1 if with_them else 0
        if with_them:
            self._refused_at = None

    def binding(self, gpu: Any, traced: bool) -> "dict[str, Any]":
        """What the surfaces bind: the shares found where they are `traced` this frame, and
        otherwise the stand-ins that leave each light the atlas's shadow."""
        if traced:
            return {**{name: self._targets[read] for name, read in zip(_SHARES, _LANDED or _SHARES)}, **{texture.name: texture for texture in self._worth_now}}
        if self._nothing_traced is None:
            self._nothing_traced = {
                name: gpu.acquire_texture(1, 1, _SHARE_FORMAT, DRAWN_AND_READ_USAGE, stays_in_the_node=True)
                for name in (*_SHARES, *WORTH_BINDINGS, *REST_BINDINGS)
            }
        return self._nothing_traced
