# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's bounced light: the light the surfaces around a pixel send it, so a lit wall
brightens and tints the floor beside it and a corner no light reaches is lit by the room.

Six passes after the depth and normals pass find it. The first, at half the picture's size each
way, scans the picture around every other pixel along slices of the hemisphere above its surface,
as the ambient occlusion does, but out to a room's reach: each point the scan meets sends the light
the frame before shows of it, and the directions of each slice it fills are marked in a bitmask of
sectors, so light from behind a nearer surface is not counted twice (Therrien, Levesque and Gilet,
"Screen Space Indirect Lighting with Visibility Bitmask", 2023). What the surfaces met fill of the
hemisphere they take from the dome, which would otherwise light the surface through them. The light
of the frame before already holds the bounce found then, so the light bounces once more with each
frame. A glowing object sends its light from all of it, seen or not, as `scene_render_glowing_objects`
works out; one that bends, or whose glow is an image, sends what the picture shows of it, as any
other surface does; one a rect or disk light stands on is left to that light, so it lights
nothing twice, and hides nothing. One whose light the picture does not hold sends none and hides nothing. The slices turn by a fixed 8x8 pattern of the
pixel's place on the picture, never by the frame, so a still scene bounces the same light every
frame, and the next passes average each 8x8 block of pixels that lie on one surface, twice over, so
neither the pattern nor the edges of the blocks show. No point sends light past `BRIGHTEST_BOUNCED`: what is brighter in a picture
is the highlight of a shiny surface, which it sends the eye and not all around, and one pixel of it
met by the scan would show as a bright square. A glowing surface does send its light all around, and
may send up to `BRIGHTEST_GLOW`. The last takes the light to the picture's size, each pixel from the four
around it that lie on its surface, so none crosses an edge. The surfaces add the result,
scattered by each surface's color.

A picture of more than `MOST_PIXELS_SCANNED` is first taken to half its size each way, as often as
it takes, and the scan and averages read that: light from a room away is as smooth in a larger
picture, and points read far apart across one cost the GPU several times what its pixels do.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from typing import Any

import numpy

from tatolab.sdk import log

from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    HDR_BRIGHTEST,
    NEARNESS,
    NORMALS,
    NORMALS_FORMAT,
    SURFACE_ALPHA_SLANG,
    FramePass,
    ProgramTargets,
)
from .scene_render_frame_program import Choice, ExtentOf, PerFrame
from .scene_render_glowing_objects import GLOWING_OBJECTS_SLANG, GLOWING_PARTS_BINDING, GlowingObjects
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_occlusion import rays_of
from .scene_render_targets import DEPTH_TEXTURE_FORMAT
from .scene_render_texels_copied_in_on_the_gpu import CopiesSubmittedTogether

#: Each pixel's bounced light, linear and unscaled by exposure, in rgb, and in alpha the share of
#: its hemisphere the surfaces sending it leave to the dome. Below 0 where that share shows a darker
#: part of the dome's image than the average the surface takes of it.
BOUNCE_FORMAT = "rgba16_float"
#: The names the bounce's `ProgramTargets` hold it under: as the scan gathers it and averaged over
#: each block, both at half the picture's size, and spread over the whole picture.
BOUNCE_GATHERED = "bounce gathered"
BOUNCE_AVERAGED = "bounce averaged"
BOUNCE = "bounce"
#: The names of the light of the glowing objects each pixel's surface reflects to the eye, held and
#: averaged beside the bounced light: linear and unscaled by exposure.
SHINE_GATHERED = "glow shine gathered"
SHINE_AVERAGED = "glow shine averaged"
SHINE = "glow shine"
#: Those held at half the picture's size.
HALF_SIZE_KINDS = (BOUNCE_GATHERED, BOUNCE_AVERAGED, SHINE_GATHERED, SHINE_AVERAGED)

#: The names it holds the smaller picture under that a large one's bounce is found in.
SMALLER_NEARNESS = "bounce nearness"
SMALLER_NORMALS = "bounce normals"
SMALLER_LIGHT = "bounce light the frame before"
#: The most pixels of a picture the scan reads as it is: 2560x1440's.
MOST_PIXELS_SCANNED = 2560 * 1440

#: The bindings the surfaces read the bounced light through, and the nearness of the surface
#: each pixel's was found for.
BOUNCED_LIGHT_BINDING = "bounced_light"
BOUNCED_LIGHT_NEARNESS_BINDING = "bounced_light_nearness"
GLOW_SHINE_BINDING = "glow_shine"
#: The bindings the passes read the depth and normals pass's targets, the frame before's light, the
#: light the pass before drew and their block of numbers through.
BOUNCE_NEARNESS_BINDING = "bounce_nearness"
BOUNCE_NORMALS_BINDING = "bounce_normals"
BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING = "bounce_light_the_frame_before"
BOUNCE_FOUND_BINDING = "bounce_found"
BOUNCE_SHINE_FOUND_BINDING = "bounce_shine_found"
BOUNCE_VIEW_BINDING = "bounce_view"

#: What the node says its bounced light setting does.
BOUNCED_LIGHT_DESCRIPTION = (
    "Let the light the surfaces in the picture send bounce onto the surfaces facing them, so a lit "
    "wall brightens and tints the floor beside it."
)

#: How far, in the scene's units, the light of a surface is gathered from: a room's reach.
BOUNCE_RADIUS = 4.0
#: The most pixels the scan reaches, as a share of the picture's height.
WIDEST_BOUNCE_SHARE = 0.5
#: The most light a point sends in its brightest color, after exposure, 1 being white.
BRIGHTEST_BOUNCED = 2.0
#: The same for a point of a glowing surface, which is a lamp and no highlight.
BRIGHTEST_GLOW = 16.0
#: How many slices of the hemisphere one pixel scans, and how many steps along each side.
BOUNCE_SLICES = 2
BOUNCE_STEPS = 12
#: How foreshortened a surface may be seen for two points the scan meets in turn to be taken as
#: points of one surface, which fills what lies between them.
JOINED_STEPS = 4

#: `float4 origin, origin_x, origin_y, direction, direction_x, direction_y; float4 before_row[4];
#: float2 picture_size; float radius; float widest_reach; float4 now_x, now_y, now_w;`, std140: where
#: each pixel's ray starts and which way it runs, each affine in the pixel's place on the picture from
#: -1 to 1, as the occlusion reads them, with, in the fourth numbers of `origin` to `direction_y` in
#: turn, the most light a point sends, the near and the far depth, whether the view is a perspective
#: one, how many pixels of the picture each way one of those the bounce is found in stands for, and
#: whether the light rays find goes on from the frame before's; the frame before's clip matrix, row by
#: row, its light is read through; the picture's width and height; how far light is gathered from, in
#: the scene's units; the most pixels the scan reaches, of those it is found in; and the rows of this
#: frame's clip matrix for x, y and w.
BOUNCE_VIEW_FORMAT = "<56f"


def halvings_to_scan(extent: "tuple[int, int]") -> int:
    """How many times a picture `extent` pixels is halved each way for its bounce to be found in."""
    halvings = 0
    while (extent[0] >> halvings) * (extent[1] >> halvings) > MOST_PIXELS_SCANNED:
        halvings += 1
    return halvings


def bounce_view(view: Any, before: Any, extent: "tuple[int, int]", exposure: float, goes_on: bool = False) -> bytes:
    """The block the bounce's passes read for a picture `extent` pixels drawn through `view` and
    shown by `exposure`, after one drawn through `before`, whose rays the average over the frames
    `goes_on` from."""
    pixels_each_way = 1 << halvings_to_scan(extent)
    origins, directions = rays_of(view)
    _, _, _, near, far, orthographic = view
    brightest = min(BRIGHTEST_BOUNCED / max(exposure, 1e-6), HDR_BRIGHTEST)
    fourths = ((brightest, near, far), (0.0 if orthographic else 1.0, float(pixels_each_way), float(goes_on)))
    numbers: "list[float]" = []
    for row, fourth in zip(origins, fourths[0]):
        numbers += [*row, fourth]
    for row, fourth in zip(directions, fourths[1]):
        numbers += [*row, fourth]
    numbers += [float(number) for number in numpy.array(before[0], numpy.float64).reshape(16)]
    numbers += [float(extent[0]), float(extent[1]), BOUNCE_RADIUS]
    numbers += [WIDEST_BOUNCE_SHARE * extent[1] / pixels_each_way]
    clip = numpy.array(view[0], numpy.float64).reshape(4, 4)
    numbers += [float(number) for number in clip[[0, 1, 3]].reshape(-1)]
    return struct.pack(BOUNCE_VIEW_FORMAT, *numbers)


_BOUNCE_VIEW_SLANG = f"""
// The bounced light, and the light of the glowing objects the surface reflects to the eye.
struct Found {{
    float4 bounced : SV_Target0;
    float4 shine : SV_Target1;
}};
Found found_of(float4 bounced, float3 shine) {{
    Found found;
    found.bounced = bounced;
    found.shine = float4(shine, 1.0);
    return found;
}}
[[vk::binding(0, 0)]] cbuffer {BOUNCE_VIEW_BINDING} {{
    float4 origin;
    float4 origin_x;
    float4 origin_y;
    float4 direction;
    float4 direction_x;
    float4 direction_y;
    float4 before_row[4];
    float2 picture_size;
    float radius;
    float widest_reach;
    float4 now_x;
    float4 now_y;
    float4 now_w;
}};
[[vk::binding(1, 0)]] Sampler2D {BOUNCE_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {BOUNCE_NORMALS_BINDING};

{SURFACE_ALPHA_SLANG}
// The most light a point of a surface with `surface_alpha` among the normals sends.
float brightest_sent(float surface_alpha) {{
    if (is_lit_for(surface_alpha) || is_told_apart(surface_alpha)) return 0.0;
    return min(glows(surface_alpha) ? origin.w * {BRIGHTEST_GLOW / BRIGHTEST_BOUNCED!r} : origin.w, {HDR_BRIGHTEST!r});
}}

// How many pixels of the picture each way one of those the bounce is found in stands for: the
// first of them, whose surface it holds.
int pixels_each_way() {{
    return int(direction_x.w);
}}

// How many pixels the bounce is found in, each way.
int2 found_in_size() {{
    return max(int2(picture_size) / pixels_each_way(), 1);
}}

// The pixel, of those the bounce is found in, whose surface a pixel of the light at half their
// size stands for.
int2 stands_for(int2 pixel) {{
    return min(pixel * 2, found_in_size() - 1);
}}
"""


def bounce_shared_slang(over_the_whole_picture: bool = False) -> str:
    """What the passes reading the scene's surfaces share, each `pixel` one of those the bounce is
    found in, or of the picture where a pass draws `over_the_whole_picture`."""
    return _BOUNCE_VIEW_SLANG + _BOUNCE_SURFACES_SLANG.replace(
        "THE_PIXELS_EACH_WAY", "1.0" if over_the_whole_picture else "direction_x.w"
    )


_BOUNCE_SURFACES_SLANG = f"""

// The depth along the view a nearness stands for, as the depth and normals pass wrote it.
float depth_of(float nearness) {{
    return 1.0 / (nearness * (1.0 / origin_x.w - 1.0 / origin_y.w) + 1.0 / origin_y.w);
}}

float2 place_of(float2 pixel) {{
    return (pixel * THE_PIXELS_EACH_WAY + 0.5) / picture_size * 2.0 - 1.0;
}}

float3 point_at(float2 pixel, float depth) {{
    float2 at = place_of(pixel);
    float3 starts = origin.xyz + at.x * origin_x.xyz + at.y * origin_y.xyz;
    float3 runs = direction.xyz + at.x * direction_x.xyz + at.y * direction_y.xyz;
    return starts + depth * runs;
}}

// How far the surface at `there` is the one at `p`, `depth` ahead facing `n`, 0 to 1: one whose
// point lies in its plane, within 2% of its depth, and that faces its way, however foreshortened
// it is seen; a corner's two walls are two.
float on_the_same_surface(int2 there, float3 p, float depth, float3 n) {{
    float nearness_there = {BOUNCE_NEARNESS_BINDING}.Load(int3(there, 0)).r;
    if (nearness_there <= 0.0) return 0.0;
    float off_the_plane = abs(dot(point_at(float2(there), depth_of(nearness_there)) - p, n));
    float facing = saturate(dot(normalize({BOUNCE_NORMALS_BINDING}.Load(int3(there, 0)).xyz), n));
    float facing_squared = facing * facing;
    return saturate(1.0 - off_the_plane / (0.02 * depth)) * facing_squared * facing_squared;
}}
"""

#: The picture the bounce is found in, for one too large to scan as it is: of each block of its
#: pixels, the first one's surface, and the average of the light the frame before shows of them,
#: none past the most its surface sends, so a highlight counts no more for being averaged first.
BOUNCE_SMALLER_FRAGMENT_SLANG = (
    _BOUNCE_VIEW_SLANG
    + f"""
[[vk::binding(3, 0)]] Sampler2D {BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING};

struct Smaller {{
    float4 nearness : SV_Target0;
    float4 normal_and_roughness : SV_Target1;
    float4 light : SV_Target2;
}};

Smaller main(float4 position : SV_Position) {{
    int2 first = int2(position.xy) * pixels_each_way();
    Smaller smaller;
    smaller.nearness = {BOUNCE_NEARNESS_BINDING}.Load(int3(first, 0));
    smaller.normal_and_roughness = {BOUNCE_NORMALS_BINDING}.Load(int3(first, 0));
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    int2 last = int2(picture_size) - 1;
    // The light kept is larger where the scene is drawn smaller than the picture.
    uint width, height;
    {BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING}.GetDimensions(width, height);
    bool as_large_as_the_picture = int(width) == int(picture_size.x) && int(height) == int(picture_size.y);
    for (int y = 0; y < pixels_each_way(); y++) {{
        for (int x = 0; x < pixels_each_way(); x++) {{
            int2 at = min(first + int2(x, y), last);
            float4 shown = max(as_large_as_the_picture
                ? {BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING}.Load(int3(at, 0))
                : {BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING}.SampleLevel((float2(at) + 0.5) / picture_size, 0.0), 0.0);
            float most = brightest_sent({BOUNCE_NORMALS_BINDING}.Load(int3(at, 0)).w);
            float brightest = max(shown.r, max(shown.g, shown.b));
            shown.rgb *= min(1.0, most * shown.a / max(brightest, 1e-6));
            sum += shown;
        }}
    }}
    smaller.light = sum / float(pixels_each_way() * pixels_each_way());
    return smaller;
}}
"""
)

#: `GLOWING_OBJECTS_SLANG` reading the depth and normals the bounce's passes do.
GLOWING_OBJECTS_READ_SLANG = GLOWING_OBJECTS_SLANG.replace("BOUNCE_NEARNESS", BOUNCE_NEARNESS_BINDING).replace(
    "BOUNCE_NORMALS", BOUNCE_NORMALS_BINDING
)

#: `order_in_its_block(pixel)`, the turn the pixel takes among those of its 8x8 block.
ORDER_IN_ITS_BLOCK_SLANG = """
// The order the pixels of an 8x8 block take their slices' turn in, 0 to 63, so neighbors differ
// the most: Bayer's, the bits of the pixel's place interleaved from the lowest up.
uint order_in_its_block(uint2 pixel) {
    uint across = pixel.x ^ pixel.y;
    uint order = 0u;
    for (uint bit = 0u; bit < 3u; bit++) {
        order |= ((across >> bit) & 1u) << (5u - 2u * bit);
        order |= ((pixel.y >> bit) & 1u) << (4u - 2u * bit);
    }
    return order;
}
"""

#: The scan, gathering the light bounced onto every other pixel from its slices of the hemisphere.
BOUNCE_GATHER_FRAGMENT_SLANG = (
    bounce_shared_slang()
    + f"""
[[vk::binding(3, 0)]] Sampler2D {BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING};

THE_GLOWING_OBJECTS
static const float PI = 3.14159265;
static const float HALF_PI = 1.57079633;
static const uint SLICES = {BOUNCE_SLICES}u;
static const uint STEPS = {BOUNCE_STEPS}u;
static const uint SECTORS = 32u;
static const float BRIGHTEST = {HDR_BRIGHTEST!r};
{ORDER_IN_ITS_BLOCK_SLANG}
float4 clipped_before(float3 p) {{
    float4 p1 = float4(p, 1.0);
    return float4(dot(before_row[0], p1), dot(before_row[1], p1), dot(before_row[2], p1), dot(before_row[3], p1));
}}

// The sectors from `low` to `high`, each a share of the slice's half circle from 0 to 1, whose
// middles lie between them: as many too few as too many, over a block of pixels.
uint sectors_between(float low, float high) {{
    uint first = uint(round(saturate(low) * float(SECTORS)));
    uint count = uint(round(saturate(high) * float(SECTORS))) - first;
    return count == 0u ? 0u : (count >= 32u ? 0xFFFFFFFFu : ((1u << count) - 1u) << first);
}}

Found main(float4 position : SV_Position) : SV_Target0 {{
    int2 at_half = int2(position.xy);
    int2 pixel = stands_for(at_half);
    float nearness_here = {BOUNCE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness_here <= 0.0) return found_of(float4(0.0, 0.0, 0.0, 1.0), float3(0.0, 0.0, 0.0));
    float depth = depth_of(nearness_here);
    float3 p = point_at(float2(pixel), depth);
    float4 normal_and_roughness_here = {BOUNCE_NORMALS_BINDING}.Load(int3(pixel, 0));
    float3 n = normalize(normal_and_roughness_here.xyz);
    bool perspective = direction.w > 0.5;
    float3 v = perspective ? normalize(origin.xyz - p) : -normalize(direction.xyz);
    float3 step_x = (origin_x.xyz + depth * direction_x.xyz) * (2.0 * direction_x.w / picture_size.x);
    float3 step_y = (origin_y.xyz + depth * direction_y.xyz) * (2.0 * direction_x.w / picture_size.y);
    uint order = order_in_its_block(uint2(at_half));
    float3 shine;
    float3 glow = light_of_the_glowing_objects(p, n, v, roughness_held(normal_and_roughness_here.w), depth, order, shine);
    shine = min(shine, BRIGHTEST);
    float reach = min(radius / max(length(step_x), 1e-8), widest_reach);
    if (reach < 2.0) return found_of(float4(min(glow, BRIGHTEST), 1.0), shine);
    // How thick a surface the scan meets is taken to be, behind its face.
    float thickness = 0.1 + 0.02 * depth;
    float shift = float((order * 37u) & 63u) / 64.0 + 1.0 / 128.0;
    float3 gathered = float3(0.0, 0.0, 0.0);
    float filled = 0.0;
    for (uint slice = 0u; slice < SLICES; slice++) {{
        float angle = (float(order) + 64.0 * float(slice)) / (64.0 * float(SLICES)) * PI;
        float2 across = float2(cos(angle), sin(angle));
        float3 t = across.x * step_x + across.y * step_y;
        float3 along = normalize(t - dot(t, v) * v);
        float3 axis = normalize(cross(along, v));
        float3 projected = n - axis * dot(n, axis);
        float projected_length = length(projected);
        if (projected_length < 1e-4) continue;
        float cos_n = saturate(dot(projected, v) / projected_length);
        float n_angle = (dot(along, projected) >= 0.0 ? 1.0 : -1.0) * acos(cos_n);
        uint hidden = 0u;
        for (uint side = 0u; side < 2u; side++) {{
            float sign = side == 0u ? 1.0 : -1.0;
            // The point met last on this side, first the surface itself, and where its direction
            // lies on the slice's half circle: the surface's own plane fills none of it.
            float3 met_last = p;
            float front_last = side == 0u ? 1.0 : 0.0;
            float offset_last = 0.0;
            for (uint index = 0u; index < STEPS; index++) {{
                float s = (float(index) + shift) / float(STEPS);
                float out_to = max(s * s * reach, float(index) + 1.0);
                float2 at = float2(pixel) + sign * round(across * out_to);
                if (any(at < 0.0) || any(at >= float2(found_in_size()))) break;
                float nearness_there = {BOUNCE_NEARNESS_BINDING}.Load(int3(int2(at), 0)).r;
                if (nearness_there <= 0.0) continue;
                float4 normal_and_roughness = {BOUNCE_NORMALS_BINDING}.Load(int3(int2(at), 0));
                if (is_lit_for(normal_and_roughness.w) || is_told_apart(normal_and_roughness.w)) continue;
                float depth_there = depth_of(nearness_there);
                float3 met = point_at(at, depth_there);
                float3 towards = met - p;
                float apart = length(towards);
                if (apart < 1e-4 || apart > radius) continue;
                float3 to_it = towards / apart;
                float3 behind = normalize(met - v * thickness - p);
                // The angles from the view, in the slice, of the met surface's face and back,
                // taken to the slice's half circle about the projected normal, 0 to 1.
                float front = saturate((sign * acos(clamp(dot(to_it, v), -1.0, 1.0)) - n_angle + HALF_PI) / PI);
                float back = saturate((sign * acos(clamp(dot(behind, v), -1.0, 1.0)) - n_angle + HALF_PI) / PI);
                // What lies between two points of one surface, or of two that meet, is them: two are
                // taken to be when no farther apart than one seen {JOINED_STEPS} times foreshortened over
                // the step. One behind the plane of the surface met is seen past its edge, but for
                // as much as a round surface bends away.
                float stepped = (out_to - offset_last) * length(perspective ? t * (depth_there / depth) : t);
                float3 back_to_the_last = met_last - met;
                float between = length(back_to_the_last);
                bool joined = between < {JOINED_STEPS}.0 * stepped + thickness
                           && dot(normal_and_roughness.xyz, back_to_the_last) > -0.1 * between;
                float low = min(min(front, back), joined ? front_last : 1.0);
                float high = max(max(front, back), joined ? front_last : 0.0);
                uint covered = sectors_between(low, high);
                uint newly = covered & ~hidden;
                // One whose light the frame before does not hold hides nothing either. The light
                // kept is premultiplied by how much of each pixel the scene covers.
                float4 met_before = clipped_before(met);
                if (met_before.w <= 1e-6) continue;
                float2 uv_before = met_before.xy / met_before.w * 0.5 + 0.5;
                if (any(uv_before < 0.0) || any(uv_before > 1.0)) continue;
                float4 shown = newly == 0u ? 1.0 : {BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING}.SampleLevel(uv_before, 0.0);
                if (shown.a <= 0.0) continue;
                met_last = met;
                front_last = front;
                offset_last = out_to;
                hidden |= covered;
                // The back of a surface lights nothing.
                if (newly == 0u || dot(normal_and_roughness.xyz, -to_it) <= 0.0) continue;
                float3 sent = max(shown.rgb / shown.a, 0.0);
                sent *= min(1.0, brightest_sent(normal_and_roughness.w) / max(max(sent.r, max(sent.g, sent.b)), 1e-6));
                // The share of the light a surface scatters that comes through the sectors, taken
                // at their middle: a slice's directions spread with the sine of their angle from
                // the view and land by their cosine with the surface, so a hemisphere sending L
                // all round sums to L. The light a surface sends is the same every way it is seen
                // from, and one near the end of the reach fades out of it.
                float middle = 0.5 * float(firstbitlow(newly) + firstbithigh(newly) + 1u) / float(SECTORS);
                float from_normal = (middle - 0.5) * PI;
                float share = float(countbits(newly)) * PI / float(SECTORS) * projected_length * cos(from_normal)
                            * abs(sin(from_normal + n_angle)) * saturate((radius - apart) / (0.25 * radius));
                gathered += sent * share;
                filled += share;
            }}
        }}
    }}
    return found_of(float4(min(gathered / float(SLICES) + glow, BRIGHTEST), saturate(1.0 - filled / float(SLICES))), shine);
}}
"""
).replace(
    "THE_GLOWING_OBJECTS",
    GLOWING_OBJECTS_READ_SLANG,
)



def average_fragment_slang(first: int, step: int, taps: int) -> str:
    """The fragment averaging the half-size light over `taps` pixels each way, `step` apart from
    `first`, of the pixels on the surface of the one drawn."""
    return (
        bounce_shared_slang()
        + f"""
[[vk::binding(3, 0)]] Sampler2D {BOUNCE_FOUND_BINDING};
[[vk::binding(4, 0)]] Sampler2D {BOUNCE_SHINE_FOUND_BINDING};

Found main(float4 position : SV_Position) : SV_Target0 {{
    int2 at_half = int2(position.xy);
    int2 pixel = stands_for(at_half);
    float nearness_here = {BOUNCE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness_here <= 0.0) return found_of(float4(0.0, 0.0, 0.0, 1.0), float3(0.0, 0.0, 0.0));
    float depth = depth_of(nearness_here);
    float3 p = point_at(float2(pixel), depth);
    float3 n = normalize({BOUNCE_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    uint width, height;
    {BOUNCE_FOUND_BINDING}.GetDimensions(width, height);
    int2 last = int2(int(width), int(height)) - 1;
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    float3 shine = float3(0.0, 0.0, 0.0);
    float weights = 0.0;
    for (int y = 0; y < {taps}; y++) {{
        for (int x = 0; x < {taps}; x++) {{
            int2 at = clamp(at_half + int2(x, y) * {step} + ({first}), int2(0, 0), last);
            float weight = on_the_same_surface(stands_for(at), p, depth, n);
            sum += {BOUNCE_FOUND_BINDING}.Load(int3(at, 0)) * weight;
            shine += {BOUNCE_SHINE_FOUND_BINDING}.Load(int3(at, 0)).rgb * weight;
            weights += weight;
        }}
    }}
    int3 here = int3(at_half, 0);
    if (weights <= 0.0) return found_of({BOUNCE_FOUND_BINDING}.Load(here), {BOUNCE_SHINE_FOUND_BINDING}.Load(here).rgb);
    return found_of(sum / weights, shine / weights);
}}
"""
    )


#: The average over the whole 8x8 block around each pixel of the half-size light, in two steps:
#: over 4x4 pixels, then over the four of those that make up the block.
BOUNCE_AVERAGE_FRAGMENTS_SLANG = (average_fragment_slang(-2, 1, 4), average_fragment_slang(-2, 4, 2))
#: How many times the light is averaged over its blocks. A small lamp is met by the scan of one
#: pixel here and there: averaged once, each shows as a square as wide as the block; averaged
#: again, as light fading out evenly around it.
TIMES_AVERAGED = 2

#: The averaged light over the whole picture: each pixel's between the four of the half-size light
#: around it, by how near each lies and whether it lies on its surface.
BOUNCE_SPREAD_FRAGMENT_SLANG = (
    bounce_shared_slang(over_the_whole_picture=True)
    + f"""
[[vk::binding(3, 0)]] Sampler2D {BOUNCE_FOUND_BINDING};
[[vk::binding(4, 0)]] Sampler2D {BOUNCE_SHINE_FOUND_BINDING};

Found main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float nearness_here = {BOUNCE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness_here <= 0.0) return found_of(float4(0.0, 0.0, 0.0, 1.0), float3(0.0, 0.0, 0.0));
    float depth = depth_of(nearness_here);
    float3 p = point_at(float2(pixel), depth);
    float3 n = normalize({BOUNCE_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    uint width, height;
    {BOUNCE_FOUND_BINDING}.GetDimensions(width, height);
    int2 last = int2(int(width), int(height)) - 1;
    int apart_each_way = 2 * pixels_each_way();
    int2 first = min(pixel / apart_each_way, last);
    float2 past = float2(pixel % apart_each_way) / float(apart_each_way);
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    float3 shine = float3(0.0, 0.0, 0.0);
    float weights = 0.0;
    for (int y = 0; y < 2; y++) {{
        for (int x = 0; x < 2; x++) {{
            int2 at = min(first + int2(x, y), last);
            float2 between = lerp(1.0 - past, past, float2(x, y));
            float weight = between.x * between.y * on_the_same_surface(stands_for(at) * pixels_each_way(), p, depth, n);
            sum += {BOUNCE_FOUND_BINDING}.Load(int3(at, 0)) * weight;
            shine += {BOUNCE_SHINE_FOUND_BINDING}.Load(int3(at, 0)).rgb * weight;
            weights += weight;
        }}
    }}
    if (weights > 0.05) return found_of(sum / weights, max(shine / weights, 0.0));
    // An edge or a thing thinner than the light's pixels may have none of its own beside it: it
    // takes that of the pixels a step farther out on its surface, as along the edge, and where
    // there are none, that of the one most like it in depth and facing.
    float4 likest = float4(0.0, 0.0, 0.0, 1.0);
    float3 likest_shine = float3(0.0, 0.0, 0.0);
    float least_unlike = 1e30;
    for (int y = -1; y < 3; y++) {{
        for (int x = -1; x < 3; x++) {{
            int2 at = clamp(first + int2(x, y), int2(0, 0), last);
            int2 drawn_at = stands_for(at) * pixels_each_way();
            float4 found = {BOUNCE_FOUND_BINDING}.Load(int3(at, 0));
            float3 shone = {BOUNCE_SHINE_FOUND_BINDING}.Load(int3(at, 0)).rgb;
            float weight = on_the_same_surface(drawn_at, p, depth, n);
            sum += found * weight;
            shine += shone * weight;
            weights += weight;
            float nearness_there = {BOUNCE_NEARNESS_BINDING}.Load(int3(drawn_at, 0)).r;
            float facing = dot(normalize({BOUNCE_NORMALS_BINDING}.Load(int3(drawn_at, 0)).xyz), n);
            float unlike = abs(nearness_there - nearness_here) / nearness_here + 0.1 * (1.0 - facing);
            if (nearness_there > 0.0 && unlike < least_unlike) {{
                least_unlike = unlike;
                likest = found;
                likest_shine = shone;
            }}
        }}
    }}
    if (weights <= 0.05) return found_of(likest, max(likest_shine, 0.0));
    return found_of(sum / weights, max(shine / weights, 0.0));
}}
"""
)

#: How far from a surface in depth, as a share of it, the bounce along its edge may have been found: a
#: round one bends away by that much over a pixel.
UNLIKE_ALONG_AN_EDGE = 0.06

#: The surfaces' reading of the bounced light at its pixel, inserted with its bindings' numbers
#: in place of `THE_BOUNCED_LIGHT_BINDING_NUMBER`, `THE_BOUNCED_LIGHT_NEARNESS_BINDING_NUMBER` and
#: `THE_GLOW_SHINE_BINDING_NUMBER`.
BOUNCED_LIGHT_READ_SLANG = f"""
[[vk::binding(THE_BOUNCED_LIGHT_BINDING_NUMBER, 0)]] Sampler2D {BOUNCED_LIGHT_BINDING};
[[vk::binding(THE_BOUNCED_LIGHT_NEARNESS_BINDING_NUMBER, 0)]] Sampler2D {BOUNCED_LIGHT_NEARNESS_BINDING};
[[vk::binding(THE_GLOW_SHINE_BINDING_NUMBER, 0)]] Sampler2D {GLOW_SHINE_BINDING};

// How far, along the view, a surface `depth` ahead lies from the one the bounce at the pixel `at` was
// found for.
float unlike_what_the_bounce_was_found_for(int2 at, float depth) {{
    float found_for = {BOUNCED_LIGHT_NEARNESS_BINDING}.Load(int3(at, 0)).r;
    if (found_for <= 0.0) return 1e30;
    return abs(1.0 / (found_for * (1.0 / view.near - 1.0 / view.far) + 1.0 / view.far) - depth);
}}

// Whether the bounce was found for the surface at `position` of the picture, `depth` ahead along the
// view, rather than for no picture, or for another surface at the pixel, and the pixel it was found
// at: along an edge, where the pixel holds what is beside the surface, the one of those around it
// most like the surface in depth.
bool look_for_the_bounce(float4 position, float depth, out int2 at) {{
    at = int2(position.xy);
    uint width, height;
    {BOUNCED_LIGHT_BINDING}.GetDimensions(width, height);
    if (width <= 1u) return false;
    float unlike = unlike_what_the_bounce_was_found_for(at, depth);
    if (unlike <= 0.02 * depth + 1e-3) return true;
    int2 pixel = at;
    int2 last = int2(int(width), int(height)) - 1;
    for (int beside = 0; beside < 9; beside++) {{
        int2 there = clamp(pixel + int2(beside % 3, beside / 3) - 1, int2(0, 0), last);
        float unlike_there = unlike_what_the_bounce_was_found_for(there, depth);
        if (unlike_there >= unlike) continue;
        unlike = unlike_there;
        at = there;
    }}
    return unlike <= {UNLIKE_ALONG_AN_EDGE} * depth;
}}

// The same, looked for once however often a fragment asks.
static float bounce_looked_for_at_depth = -1.0;
static int2 bounce_found_at;
static bool bounce_is_found;

bool bounce_was_found_for(float4 position, float depth, out int2 at) {{
    if (bounce_looked_for_at_depth != depth) {{
        bounce_is_found = look_for_the_bounce(position, depth, bounce_found_at);
        bounce_looked_for_at_depth = depth;
    }}
    at = bounce_found_at;
    return bounce_is_found;
}}

// The light bounced onto that surface, and in alpha the share of its hemisphere the surfaces
// sending it leave to the dome: no light, and all of it, where none was found. It may be below 0,
// and is light only together with the dome's.
float4 bounced_light_reaching(float4 position, float depth) {{
    int2 at;
    if (!bounce_was_found_for(position, depth, at)) return float4(0.0, 0.0, 0.0, 1.0);
    return {BOUNCED_LIGHT_BINDING}.Load(int3(at, 0));
}}

// The light of the glowing objects that surface reflects to the eye.
float3 glow_shine_reaching(float4 position, float depth) {{
    int2 at;
    if (!bounce_was_found_for(position, depth, at)) return float3(0.0, 0.0, 0.0);
    return {GLOW_SHINE_BINDING}.Load(int3(at, 0)).rgb;
}}
"""


SMALLER_KINDS = {
    SMALLER_NEARNESS: (DEPTH_TEXTURE_FORMAT, DRAWN_AND_READ_USAGE),
    SMALLER_NORMALS: (NORMALS_FORMAT, DRAWN_AND_READ_USAGE),
    SMALLER_LIGHT: (BOUNCE_FORMAT, DRAWN_AND_READ_USAGE),
}


@dataclass
class LightTheRaysFound:
    """What finds the bounced light with rays in place of the scan: the `passes` ahead of the kernel
    `averaged_by` averaging it over the frames, which reads `averaged_from` beside what the scan does and
    draws into `kept` beside its targets, and whether it `goes_on` from the frame before."""

    passes: "list[FramePass]"
    averaged_by: Any
    averaged_from: "dict[str, Any]"
    kept: "list[Any]"
    goes_on: bool


class BouncedLight:
    """The bounce's kernels and the targets the frame program holds for them while the bounce is
    drawn, and the one-texel stand-ins a picture without it binds in their place."""

    #: The part of the frame the bounce's targets belong to, which a refusal of them names.
    PART = "bounced light"
    #: The enable flag that runs the bounce's passes in a frame with a frame before.
    FLAG = "bounced light"

    def __init__(self, gpu: Any, copies: "CopiesSubmittedTogether | None" = None) -> None:
        def kernel(label: str, fragment: str, formats: "tuple[str, ...]" = (BOUNCE_FORMAT,)) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=list(formats),
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                label=label,
            )

        self.smaller_kernel = kernel(
            "scene-render-bounce-smaller",
            BOUNCE_SMALLER_FRAGMENT_SLANG,
            (DEPTH_TEXTURE_FORMAT, NORMALS_FORMAT, BOUNCE_FORMAT),
        )
        # The bounced light and the glowing objects' shine.
        both = (BOUNCE_FORMAT, BOUNCE_FORMAT)
        self.gather_kernel = kernel("scene-render-bounce", BOUNCE_GATHER_FRAGMENT_SLANG, both)
        self.average_kernels = [
            kernel(f"scene-render-bounce-average-{step}", fragment, both)
            for step, fragment in enumerate(BOUNCE_AVERAGE_FRAGMENTS_SLANG)
        ]
        self.spread_kernel = kernel("scene-render-bounce-spread", BOUNCE_SPREAD_FRAGMENT_SLANG, both)
        # Each by how many times the picture is halved for it, kept, since the program knows its
        # textures by which they are.
        self._half_size: "dict[int, ProgramTargets]" = {}
        self._smaller: "dict[int, ProgramTargets]" = {}
        self.targets = ProgramTargets({name: (BOUNCE_FORMAT, DRAWN_AND_READ_USAGE) for name in (BOUNCE, SHINE)})
        self.glowing_objects = GlowingObjects(copies)
        #: The stand-ins, held once they are first bound, which every camera of the node binds.
        self.nothing_bounced: "dict[str, Any]" = {}
        self._refused_at: "tuple[int, int] | None" = None

    def names(self) -> "list[str]":
        """The name the program holds each of the bounce's textures under."""
        return [*HALF_SIZE_KINDS, *SMALLER_KINDS, *self.targets.names()]

    def passes(
        self, drawn: ProgramTargets, extent: "tuple[int, int]", view: Any, before: "tuple[Any, Any]", exposure: float,
        glowing_parts: Any, by_rays: "LightTheRaysFound | None" = None,
    ) -> "tuple[list[FramePass], bool]":
        """The gathering, its average and its spread for a picture `extent` pixels drawn through
        `view`, from the depth and normals pass's targets in `drawn` and the frame before's light
        and view `before`, a picture shown by `exposure`, and the texture `glowing_parts` of
        `GlowingObjects`; the light found `by_rays` in place of the scan's where there is any; and whether they run this frame: while the flag `FLAG` is on, which is
        off on a first frame, with no frame before; none where no light of a frame before is held
        to read."""
        light_before, viewed_before = before
        if light_before is None:
            return [], False
        halvings = halvings_to_scan(extent)
        block = PerFrame(bounce_view(view, viewed_before if viewed_before is not None else view, extent, exposure, by_rays is not None and by_rays.goes_on))
        whole = {
            BOUNCE_VIEW_BINDING: block,
            BOUNCE_NEARNESS_BINDING: drawn[NEARNESS],
            BOUNCE_NORMALS_BINDING: drawn[NORMALS],
        }

        # Timed together, under one name.
        def bounce_pass(kernel: Any, bindings: "dict[str, Any]", targets: "list[Any]", shift: int) -> FramePass:
            return FramePass(
                "bounced light",
                kernel,
                {"bindings": bindings, "color_targets": targets, "extent": ExtentOf(shift), "vertex_count": 3},
                self.FLAG,
            )

        passes: "list[FramePass]" = []
        seen, light = whole, light_before
        if halvings:
            smaller = self._smaller.setdefault(halvings, ProgramTargets(SMALLER_KINDS, shift=halvings))
            passes.append(
                bounce_pass(
                    self.smaller_kernel,
                    {**whole, BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING: light_before},
                    [smaller[name] for name in SMALLER_KINDS],
                    halvings,
                )
            )
            seen = {
                BOUNCE_VIEW_BINDING: block,
                BOUNCE_NEARNESS_BINDING: smaller[SMALLER_NEARNESS],
                BOUNCE_NORMALS_BINDING: smaller[SMALLER_NORMALS],
            }
            light = smaller[SMALLER_LIGHT]
        half = halvings + 1
        half_size = self._half_size.setdefault(
            half,
            ProgramTargets(
                {name: (BOUNCE_FORMAT, DRAWN_AND_READ_USAGE) for name in HALF_SIZE_KINDS}, shift=half
            ),
        )
        gathered = [half_size[BOUNCE_GATHERED], half_size[SHINE_GATHERED]]
        averaged = [half_size[BOUNCE_AVERAGED], half_size[SHINE_AVERAGED]]

        def read(found: "list[Any]") -> "dict[str, Any]":
            return dict(zip((BOUNCE_FOUND_BINDING, BOUNCE_SHINE_FOUND_BINDING), found))

        lit = {**seen, GLOWING_PARTS_BINDING: glowing_parts}
        if by_rays is None:
            passes.append(bounce_pass(self.gather_kernel, {**lit, BOUNCE_LIGHT_THE_FRAME_BEFORE_BINDING: light}, gathered, half))
        else:
            passes += by_rays.passes
            passes.append(bounce_pass(by_rays.averaged_by, {**lit, **by_rays.averaged_from}, [*gathered, *by_rays.kept], half))
        return [
            *passes,
            *(
                bounce_pass(kernel, {**seen, **read(found)}, target, half)
                for _ in range(TIMES_AVERAGED)
                # Back into the gathered light's texture, which nothing reads after the first step.
                for kernel, found, target in zip(self.average_kernels, (gathered, averaged), (averaged, gathered))
            ),
            bounce_pass(self.spread_kernel, {**whole, **read(gathered)}, [self.targets[BOUNCE], self.targets[SHINE]], 0),
        ], viewed_before is not None

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the bounce's targets at `extent`, for `reason`: warned about
        once for the size, and the picture is drawn without it."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render draws without bounced light at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self) -> None:
        """A frame was drawn with the bounce, so a later refusal is warned about again."""
        self._refused_at = None

    def binding(self, gpu: Any, found_for: Any = None, found: bool = False) -> "dict[str, Any]":
        """What the surfaces bind: while the program holds the bounce, found for the nearness
        `found_for`, a choice each frame of the bounce and that nearness, where it is `found`, or
        of the stand-ins that add no light; the stand-ins alone otherwise."""
        if not self.nothing_bounced:
            self.nothing_bounced.update({
                name: gpu.acquire_texture(1, 1, texture_format, DRAWN_AND_READ_USAGE, stays_in_the_node=True)
                for name, texture_format in (
                    (BOUNCED_LIGHT_BINDING, BOUNCE_FORMAT),
                    (BOUNCED_LIGHT_NEARNESS_BINDING, DEPTH_TEXTURE_FORMAT),
                    (GLOW_SHINE_BINDING, BOUNCE_FORMAT),
                )
            })
        nothing = self.nothing_bounced
        if found_for is None:
            return nothing
        chosen = 0 if found else 1
        return {
            GLOW_SHINE_BINDING: Choice((self.targets[SHINE], nothing[GLOW_SHINE_BINDING]), chosen),
            BOUNCED_LIGHT_BINDING: Choice((self.targets[BOUNCE], nothing[BOUNCED_LIGHT_BINDING]), chosen),
            BOUNCED_LIGHT_NEARNESS_BINDING: Choice((found_for, nothing[BOUNCED_LIGHT_NEARNESS_BINDING]), chosen),
        }
