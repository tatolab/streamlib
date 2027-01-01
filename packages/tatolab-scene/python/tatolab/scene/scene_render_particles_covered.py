# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Finds which of the particles, splashes and ripples that fall have something standing over them, by a
ray from each up the way it falls: as far as the sky, or as the top of a box that stays where it is.

A dispatch takes only push constants from frame to frame, so those hold the view and the time, and a
texture what the nodes' inputs say, filled again as one changes.
"""

from __future__ import annotations

import re
import struct
from typing import Any

import numpy

from tatolab.sdk import log

from .scene_render_frame_passes import FramePass
from .scene_render_frame_program import Groups, PerFrame, ProgramTexture
from .scene_render_particles_numbers import (
    MOST_CLOUDS,
    MOST_PARTICLES,
    ParticlesOfAFrame,
    falls_in_the_open,
    numbers_of,
    ripples_alive,
    splashes_alive,
)
from .scene_render_particles_shaders import (
    PARTICLE_TO_FRAGMENT_SLANG,
    PARTICLES_FIELDS,
    PARTICLES_NEARNESS_BINDING,
    PARTICLES_OWN_FORMAT,
    TOLD_AT_SLANG,
    WHERE_THEY_ARE_SLANG,
    WHERE_THEY_FALL_SLANG,
)
from .scene_render_pass_names import FINDING_THE_COVERED_PARTICLES_PASS
from .scene_render_shaders import FLAG_Z_UP
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE, TexelsCopiedInOnTheGpu
from .scene_render_what_rays_meet import RAYS_VIEW_FIELDS, SURFACE_OF_A_PIXEL_SLANG

COVERED_WRITTEN_BINDING = "particles_covered_written"
COVERED_RAYS_SCENE_BINDING = "particles_rays_scene"
COVERED_NUMBERS_BINDING = "particles_numbers"
#: How many particles one group of the dispatch looks at.
PARTICLES_IN_A_GROUP = 64
#: Those of `PARTICLES_OWN_FORMAT`'s numbers that the time alone changes, and where the first is told.
_OF_THE_TIME = (40, 41, 44, 47, 49, 50, 55)
_NUMBERS = struct.calcsize("<" + PARTICLES_OWN_FORMAT) // 4
#: The view's columns; the eye and one over how near it sees; its way and one over how far; how far the
#: time is into a lifetime, a splash's and a ripple's, and where the first is told; how many of each have
#: gone by, and the node's row among the numbers.
COVERED_PUSH_CONSTANT_FORMAT = "<28f4I"


def _as_statics(fields: str) -> str:
    """The fields `fields` of a block, each a variable of the shader's own by the same name."""
    return re.sub(r"(?m)^(\s*)(\w+ \w+(?:\[\d\])?);", r"\1static \2 = {};", fields)


#: The dispatch. What the drawing's shaders read by name of their block and the view is set by name here,
#: so the three place a particle by the same lines.
COVERED_SLANG = f"""
struct Pushed {{
    float4 clip_columns[4];
    float4 eye_and_near_reciprocal;
    float4 forward_and_far_reciprocal;
    float4 times_and_told_from;
    uint4 gone_by_and_row;
}};
[[vk::push_constant]] ConstantBuffer<Pushed> pushed;
[[vk::binding(0, 0)]] RaytracingAccelerationStructure {COVERED_RAYS_SCENE_BINDING};
[[vk::binding(1, 0)]] Sampler2D {PARTICLES_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {COVERED_NUMBERS_BINDING};
[[vk::binding(3, 0)]] [format("rgba8")] RWTexture2D<float4> {COVERED_WRITTEN_BINDING};

static const float PI = 3.14159265358979;
static const uint FLAG_Z_UP = {FLAG_Z_UP}u;
struct Viewed {{
    float4 clip_column_0;
    float4 clip_column_1;
    float4 clip_column_2;
    float4 clip_column_3;
    float3 eye;
    float3 forward;
    uint flags;
}};
static Viewed view = {{}};
{_as_statics(RAYS_VIEW_FIELDS)}
{_as_statics(PARTICLES_FIELDS)}
{SURFACE_OF_A_PIXEL_SLANG}
{PARTICLE_TO_FRAGMENT_SLANG}
{WHERE_THEY_ARE_SLANG}
{WHERE_THEY_FALL_SLANG}
{TOLD_AT_SLANG}

float4 number_at(int texel) {{
    return {COVERED_NUMBERS_BINDING}.Load(int3(texel, int(pushed.gone_by_and_row.w & 0xffu), 0));
}}

void read_the_numbers() {{
    view.clip_column_0 = pushed.clip_columns[0];
    view.clip_column_1 = pushed.clip_columns[1];
    view.clip_column_2 = pushed.clip_columns[2];
    view.clip_column_3 = pushed.clip_columns[3];
    view.eye = pushed.eye_and_near_reciprocal.xyz;
    view.forward = pushed.forward_and_far_reciprocal.xyz;
    view.flags = pushed.gone_by_and_row.w >> 8u;
    near_reciprocal = pushed.eye_and_near_reciprocal.w;
    far_reciprocal = pushed.forward_and_far_reciprocal.w;
    uint width, height;
    {PARTICLES_NEARNESS_BINDING}.GetDimensions(width, height);
    picture_size = float2(width, height);
    for (int row = 0; row < 4; row++) placed[row] = number_at(row);
    area_and_lifetime = number_at(4);
    velocity_and_spread = number_at(5);
    pull_and_swirl = number_at(6);
    times_and_splash = float4(pushed.times_and_told_from.xy, number_at(10).zw);
    ripple = float4(pushed.times_and_told_from.z, number_at(11).yz, pushed.times_and_told_from.w);
    counts = uint4(number_at(12));
    counts.yz = pushed.gone_by_and_row.xy;
    splashes_and_seed = uint4(number_at(13));
    splashes_and_seed.w = pushed.gone_by_and_row.z;
}}

// Where the particle, splash or ripple `number` is, and whether it is anywhere the eye may see.
bool is_at(uint number, float3 up, out float3 p) {{
    if (number < counts.x) {{
        p = particle_now(number).p;
        return depth_along_the_view(p) > 0.0;
    }}
    number -= counts.x;
    bool splash = number < splashes_and_seed.x;
    if (!splash) number -= splashes_and_seed.x;
    float share;
    uint life = splash ? life_of_a_splash(number, share) : life_of_a_ripple(number, share);
    int2 pixel;
    return falls_on(random3(number, life, splash ? 5u : 8u), up, p, pixel);
}}

[shader("compute")]
[numthreads({PARTICLES_IN_A_GROUP}, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    read_the_numbers();
    uint number = invocation.x, wide, high;
    {COVERED_WRITTEN_BINDING}.GetDimensions(wide, high);
    int2 at = told_at(number, wide).xy;
    if (number >= counts.x + splashes_and_seed.x + splashes_and_seed.z || at.y >= int(high)) return;
    float3 up = up_of_the_scene(), p;
    bool covered = false;
    if (is_at(number, up, p)) {{
        float3 falls = turned_as_placed(velocity_and_spread.xyz + 0.5 * pull_and_swirl.xyz * area_and_lifetime.w);
        RayDesc ray;
        ray.Origin = p;
        ray.Direction = -normalize(falls);
        // What a splash fell on does not cover it.
        ray.TMin = 0.02 + 1e-3 * depth_along_the_view(p);
        ray.TMax = 1e30;
        if (counts.w == 0u) {{
            float top = dot(placed[3].xyz, up);
            for (int side = 0; side < 3; side++) top += 0.5 * abs(dot(placed[side].xyz, up)) * area_and_lifetime[side];
            ray.TMax = max((top - dot(p, up)) / max(dot(ray.Direction, up), 1e-3), ray.TMin);
        }}
        RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
        query.TraceRayInline({COVERED_RAYS_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
        query.Proceed();
        covered = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
    }}
    {COVERED_WRITTEN_BINDING}[at] = float4(covered ? 1.0 : 0.0, 0.0, 0.0, 0.0);
}}
"""


def covered_kernel(frame_gpu: Any) -> Any:
    """The kernel of `COVERED_SLANG`, made by the limited access `frame_gpu` ahead of the frames."""
    return frame_gpu.create_compute_kernel(source=COVERED_SLANG, push_constant_size=struct.calcsize(COVERED_PUSH_CONSTANT_FORMAT))


class CoveredParticles:
    """What tells the particles' shaders which something stands over."""

    PART = "particles"

    def __init__(self) -> None:
        #: The texture each is told in, and by the name of the node adding each that this frame's rays look
        #: over, the texel its first is told at.
        self.told = ProgramTexture("particles covered", "rgba8_unorm", ("storage_binding", "texture_binding"), 1)
        self.told_from: "dict[str, int]" = {}
        self._no_room = False
        self._numbers: Any = None
        self._filled_through = TexelsCopiedInOnTheGpu()
        self._filled_with: "bytes | None" = None

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """Draw the covered particles too from here on, as the engine could not hold what tells them for
        `reason`, warning."""
        self._no_room = True
        log.warning(f"Scene Render draws particles under roofs too at {extent[0]}x{extent[1]}: {reason}")

    def passes(
        self, gpu: Any, kernel: Any, frame: ParticlesOfAFrame, structure: Any, nearness: Any, view: Any, drawn_through: bytes
    ) -> "list[FramePass]":
        """The passes finding which of `frame`'s falling particles, their splashes and ripples something
        stands over, by `kernel` with rays through `structure`, ahead of every pass drawing them; none where
        that is `None`. The picture, drawn through `view` by the push constants `drawn_through`, shows
        surfaces as near as `nearness`."""
        self.told_from = {}
        falling = [each for each in frame.added[:MOST_CLOUDS] if falls_in_the_open(each, frame.z_up)]
        if structure is None or self._no_room or not falling:
            return []
        rows = numpy.zeros((MOST_CLOUDS, _NUMBERS), dtype="<f4")
        found, told_from = [], 0
        for row, each in enumerate(falling):
            self.told_from[each.name] = told_from
            numbers = struct.unpack("<" + PARTICLES_OWN_FORMAT, numbers_of(each, frame.time_ns, b"", 0.0, frame.z_up))
            rows[row] = numbers
            pushed = PerFrame(
                struct.pack(
                    COVERED_PUSH_CONSTANT_FORMAT,
                    *struct.unpack_from("<19f", drawn_through), 1.0 / view[3],
                    *struct.unpack_from("<3f", drawn_through, 80), 1.0 / view[4],
                    numbers[40], numbers[41], numbers[44], float(told_from),
                    numbers[49], numbers[50], numbers[55], row | (FLAG_Z_UP if frame.z_up else 0) << 8,
                )
            )  # fmt: skip
            held = min(each.count, MOST_PARTICLES) + splashes_alive(each, frame.z_up) + ripples_alive(each, frame.z_up)
            told_from += held
            found.append(
                FramePass(
                    FINDING_THE_COVERED_PARTICLES_PASS,
                    kernel,
                    {
                        "bindings": {
                            COVERED_RAYS_SCENE_BINDING: structure,
                            PARTICLES_NEARNESS_BINDING: nearness,
                            COVERED_NUMBERS_BINDING: self._numbers_texture(gpu),
                            COVERED_WRITTEN_BINDING: self.told,
                        },
                        "group_count": Groups((-(-held // PARTICLES_IN_A_GROUP), 1, 1)),
                        "push_constants": pushed,
                    },
                )
            )
        rows[:, _OF_THE_TIME] = 0.0
        if rows.tobytes() != self._filled_with:
            # Filled again next frame, whatever keeps this fill from the GPU.
            self._filled_with = None
            self._filled_through.fill(gpu, self._numbers, rows.tobytes(), numpy.float32)
            self._filled_with = rows.tobytes()
        return found

    def _numbers_texture(self, gpu: Any) -> Any:
        """The texture of what the nodes' inputs say, a row for each node."""
        if self._numbers is None:
            self._numbers = gpu.acquire_texture(
                _NUMBERS // 4, MOST_CLOUDS, "rgba32_float", COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True
            )
        return self._numbers
