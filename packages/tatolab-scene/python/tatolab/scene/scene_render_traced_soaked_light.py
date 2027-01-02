# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light that soaks into a thin part of a Scene Render's skin, wax and the like from behind and
comes out on the side the picture shows, as an ear's lit from behind, on a GPU that traces rays from a
dispatch.

From each pixel of a surface light soaks into, a ray goes straight into it to where it comes out at
the back, which tells how thick it is there. One of the lights reaching the back is picked by what each
sends it, and a second ray finds whether it arrives. What arrives is dimmed by what Christensen and
Burley's profile (`scene_render_soaked_light`) leaves of it through that thickness, each color by its
own, and joins the light soaked in from the front before that is spread and colored.
"""

from __future__ import annotations

import struct
from typing import Any

from tatolab.sdk import log

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, HDR_BRIGHTEST, HDR_COLOR_FORMAT, NEARNESS, NORMALS, FramePass
from .scene_render_frame_program import ExtentOf, Groups, PerFrame, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_soaked_light import ADDED, BRIGHTEST_OF_EACH, LIGHT_SOAKED_IN, REACH, WHERE_LIGHT_SOAKED_IN, SoakedLight
from .scene_render_traced_shadow_shaders import FIRST_BINDING_PAST_THE_SURFACES
from .scene_render_traced_surfaces import TracedSurfaces, met_view, rays_view
from .scene_render_what_rays_meet import (
    RAYS_BROUGHT_BACK_BINDING,
    RAYS_GROUP,
    RAYS_MET_BINDING,
    RAYS_NEARNESS_BINDING,
    RAYS_NORMALS_BINDING,
    RAYS_SCENE_BINDING,
    RAYS_SENT_BINDING,
    RAYS_VIEW_BINDING,
    RAYS_VIEW_FORMAT,
    RAYS_WAY_BINDING,
    SURFACE_OF_A_PIXEL_SLANG,
    WHAT_RAYS_MEET_SLANG,
    light_rays_slang,
    of_the_push_constants,
    rays_slang,
)

_FLOATS_FORMAT = "rgba32_float"
_LIGHT_BINDING, _PLACE_BINDING = "soaked_light_drawn", "soaked_place"

#: How far under the surface the ray starts, by the depth of the surface: as far as the shadows' rays
#: start over it, which is past where a simpler mesh is drawn off the one the rays meet
#: (`scene_render_in_view`), so the ray never meets the front of the surface it goes into.
_UNDER_THE_SURFACE_SLANG = "static const float UNDER_THE_SURFACE = 7e-4;"

#: The ray that goes into the surface each pixel shows.
_GOES_IN_SLANG = of_the_push_constants(SURFACE_OF_A_PIXEL_SLANG) + """
static const float RAYS_START_AT = 0.0;
""" + _UNDER_THE_SURFACE_SLANG + """

bool leaves(int2 traced, int2 pixel, float depth, float4 normal_and_roughness, out float3 from, out float3 way) {
    way = -normalize(normal_and_roughness.xyz);
    // Under the surface, so it does not meet itself.
    from = point_at(pixel, depth) + way * depth * UNDER_THE_SURFACE;
    return true;
}
"""
#: Traces each pixel's ray to the back of the surface.
THICKNESS_RAYS_SLANG = rays_slang(
    _GOES_IN_SLANG,
    declared=f"[[vk::binding(4, 0)]] Sampler2D {_LIGHT_BINDING};",
    no_ray=f"{_LIGHT_BINDING}.Load(int3(pixel, 0)).a <= 0.0",
)
#: Traces the ray from the back of the surface to the light picked there.
LIGHT_BEHIND_RAYS_SLANG = light_rays_slang(_GOES_IN_SLANG, from_the_far_side=True)

#: Picks a light reaching the back of the surface each pixel shows, and what of it comes through.
LIGHT_BEHIND_FRAGMENT_SLANG = (
    WHAT_RAYS_MEET_SLANG
    + _UNDER_THE_SURFACE_SLANG
    + f"""
[[vk::binding({FIRST_BINDING_PAST_THE_SURFACES + 8}, 0)]] Sampler2D {_LIGHT_BINDING};
[[vk::binding({FIRST_BINDING_PAST_THE_SURFACES + 9}, 0)]] Sampler2D {_PLACE_BINDING};

struct Met {{
    float4 way : SV_Target0;
    float4 sent : SV_Target1;
}};

// The share of the light landing all over the back of a slab `thick` that comes out of its front, where
// each color travels `d`: what the profile comes to over a plane that far from where it comes out.
float3 comes_through(float thick, float3 d) {{
    float3 e = exp(-thick / (3.0 * max(d, 1e-6 * max(d.r, max(d.g, d.b)))));
    return 0.25 * e * e * e + 0.75 * e;
}}

Met main(float4 position : SV_Position) {{
    Met result;
    result.way = float4(0.0, 0.0, 0.0, 0.0);
    result.sent = float4(0.0, 0.0, 0.0, 0.0);
    int2 pixel = int2(position.xy);
    float4 met = {RAYS_MET_BINDING}.Load(int3(pixel, 0));
    if (met.x <= 0.0) return result;
    float depth = depth_of({RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
    float thick = met.x + depth * UNDER_THE_SURFACE;
    float3 d = {_LIGHT_BINDING}.Load(int3(pixel, 0)).a * float3(1.0, {_PLACE_BINDING}.Load(int3(pixel, 0)).zw);
    if (thick >= {REACH!r} * max(d.r, max(d.g, d.b))) return result;
    float3 into = -normalize({RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    float3 n = -surface_met(met, into, 1.0 / 32.0).n;
    PickedLight picked = a_light_of(point_at(pixel, depth) + into * thick, n, uint2(pixel), result.way.xyz);
    result.sent.rgb = no_brighter_than(picked.color * picked.weight * comes_through(thick, d), most_sent);
    return result;
}}
"""
)

#: Adds the light that came through to the light soaked in from the front.
LIGHT_THROUGH_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {RAYS_BROUGHT_BACK_BINDING};

float4 main(float4 position : SV_Position) : SV_Target {{
    return float4(min({RAYS_BROUGHT_BACK_BINDING}.Load(int3(int2(position.xy), 0)).rgb, {BRIGHTEST_OF_EACH!r}), 0.0);
}}
"""


class TracedSoakedLight:
    """The kernels finding with rays the light that soaks into surfaces from behind, those that draw asked
    for with the first such surface a Scene Render draws."""

    #: What the passes are timed under, and the part of the frame a Scene Render may draw without.
    PART = "light from behind"

    def __init__(self, frame_gpu: Any) -> None:
        """The compute kernels come from the limited access `frame_gpu`, which alone creates them, and
        never while a frame is drawn."""
        size = struct.calcsize(RAYS_VIEW_FORMAT)
        #: Whether the GPU traces rays from a dispatch.
        self.served = True
        try:
            self._thickness_rays = frame_gpu.create_compute_kernel(source=THICKNESS_RAYS_SLANG, push_constant_size=size)
            self._light_rays = frame_gpu.create_compute_kernel(source=LIGHT_BEHIND_RAYS_SLANG, push_constant_size=size)
        except RuntimeError:
            self.served = False
        self._requests: "list[Any]" = []
        self._surfaces: "TracedSurfaces | None" = None
        self._frame = 0
        self._refused_at: "tuple[int, int] | None" = None
        stored = ("storage_binding", "texture_binding")
        self._met = ProgramTexture("light from behind rays met", _FLOATS_FORMAT, stored)
        self._way = ProgramTexture("light from behind ways to a light", _FLOATS_FORMAT, tuple(DRAWN_AND_READ_USAGE))
        self._sent = ProgramTexture("light from behind sent", HDR_COLOR_FORMAT, tuple(DRAWN_AND_READ_USAGE))
        self._came_through = ProgramTexture("light from behind come through", HDR_COLOR_FORMAT, stored)

    def names(self) -> "list[str]":
        """The name the program holds each of its textures under."""
        return [each.name for each in (self._met, self._way, self._sent, self._came_through)]

    @property
    def surfaces(self) -> "TracedSurfaces | None":
        """What this frame's rays meet, where they are traced."""
        return self._surfaces

    def follow(self, surfaces: "TracedSurfaces | None") -> None:
        """Find this frame's light from behind on `surfaces`, or where that is `None` none of it."""
        self._surfaces = surfaces

    def _ready(self, gpu: Any) -> bool:
        """Whether the kernels that draw are built, asking for them the first time. One the engine
        refused is warned about, and no light from behind is found again."""
        if not self._requests:
            self._requests = [
                gpu.request_graphics_kernel(
                    color_attachment_formats=formats, vertex_source=FULL_SCREEN_TRIANGLE_SLANG, fragment_source=source, label=label, **more
                )
                for source, label, formats, more in (
                    (
                        LIGHT_BEHIND_FRAGMENT_SLANG, "scene-render-light-behind", [_FLOATS_FORMAT, HDR_COLOR_FORMAT],
                        {"push_constant_size": SCENE_RENDER_PUSH_CONSTANT_SIZE},
                    ),
                    (LIGHT_THROUGH_FRAGMENT_SLANG, "scene-render-light-through", [HDR_COLOR_FORMAT], {"color_blend": ADDED}),
                )
            ]
        for request in self._requests:
            if request.state == "refused":
                self.served = False
                log.warning(f"Scene Render draws without light from behind: {request.refusal}")
                return False
        return all(request.state == "ready" for request in self._requests)

    def passes(
        self, gpu: Any, targets: Any, extent: "tuple[int, int]", view: Any, scene_bindings: "dict[str, Any]", constants: Any
    ) -> "list[FramePass]":
        """The passes adding the light from behind to what soaked into the picture `extent` pixels drawn
        through `view` into `targets`, run after the surfaces light soaks into are drawn and before that
        light is spread, none until the kernels asked of `gpu` are built; `scene_bindings` is what the surfaces read of the scene and its lights, and
        `constants` the block they read."""
        surfaces_met = self._surfaces
        if surfaces_met is None or not self._ready(gpu):
            return []
        behind, through = (request.kernel() for request in self._requests)
        seen = rays_view(view, extent, 1, self._frame)
        numbers, whole = PerFrame(seen), ExtentOf()
        surfaces = {RAYS_NEARNESS_BINDING: targets[NEARNESS], RAYS_NORMALS_BINDING: targets[NORMALS]}
        soaked = {_LIGHT_BINDING: targets[LIGHT_SOAKED_IN]}
        groups = Groups((-(-extent[0] // RAYS_GROUP), -(-extent[1] // RAYS_GROUP), 1))

        def passed(kernel: Any, arguments: "dict[str, Any]") -> FramePass:
            return FramePass(self.PART, kernel, arguments, SoakedLight.FLAG)

        def dispatched(kernel: Any, bindings: "dict[str, Any]") -> FramePass:
            bindings = {RAYS_SCENE_BINDING: surfaces_met.structure, **surfaces, **bindings}
            return passed(kernel, {"bindings": bindings, "group_count": groups, "push_constants": numbers})

        read = set(behind.binding_names)
        behind_bindings = {
            **scene_bindings,
            **surfaces,
            **soaked,
            _PLACE_BINDING: targets[WHERE_LIGHT_SOAKED_IN],
            RAYS_VIEW_BINDING: PerFrame(met_view(seen, view, None, HDR_BRIGHTEST, surfaces_met.lights_cast)),
            RAYS_MET_BINDING: self._met,
            **surfaces_met.bindings,
        }
        return [
            dispatched(self._thickness_rays, {RAYS_MET_BINDING: self._met, **soaked}),
            passed(
                behind,
                {
                    # Only what its shader reads, as the kernel refuses the rest.
                    "bindings": {each: bound for each, bound in behind_bindings.items() if each in read},
                    "color_targets": [self._way, self._sent],
                    "extent": whole,
                    "vertex_count": 3,
                    "push_constants": constants,
                },
            ),
            dispatched(
                self._light_rays,
                {
                    RAYS_MET_BINDING: self._met,
                    RAYS_WAY_BINDING: self._way,
                    RAYS_SENT_BINDING: self._sent,
                    RAYS_BROUGHT_BACK_BINDING: self._came_through,
                },
            ),
            passed(
                through,
                {
                    "bindings": {RAYS_BROUGHT_BACK_BINDING: self._came_through},
                    "color_targets": [targets[LIGHT_SOAKED_IN]],
                    "keep": [targets[LIGHT_SOAKED_IN]],
                    "extent": whole,
                    "vertex_count": 3,
                },
            ),
        ]

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the light's targets at `extent`, for `reason`: warned about once
        for the size, and the picture is drawn without it."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render draws without light from behind at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self, with_it: bool) -> None:
        """A frame was drawn, `with_it` or without, and is the one before the next."""
        # Counted from the first frame with it, as the bounced light's are.
        self._frame = self._frame + 1 if with_it else 0
        if with_it:
            self._refused_at = None
