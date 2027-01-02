# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's screen-space reflections: the rest of the scene seen in a shiny surface, in
place of the dome's light where the picture holds what the surface reflects.

One pass after the depth and normals pass finds them. Each pixel's ray is drawn from its
surface's GGX lobe, a different way each frame while the picture is anti-aliased, so the scene
takes the share of the dome's highlight it fills of the lobe and no more; it is marched across
the picture through this frame's depth until it passes behind
a surface, as McGuire and Mara march it ("Efficient GPU Screen-Space Ray Tracing", 2014). In a
picture of more than `MOST_PIXELS_MARCHED_WHOLE`, a march whose steps are `SPARSE_PICTURE_PIXELS` or more apart looks through every so many'th pixel of the
depth, kept in a small picture of their own that far fewer of the GPU's reads miss its caches in,
and reads the whole picture's only where that says the ray is behind something. The
point it meets is found again in the frame before's light, as EEVEE reads its reflections from the
frame before (Hoarau, "Screen Space Reflections in EEVEE", 2017), and read there blurred by the
surface's roughness over the length of the ray. Each pixel's march starts at its own offset
between its first two steps, so the steps' bands break into grain; a second pass smooths that
grain over the pixels around each one that lie on its surface, more widely the rougher it is,
and the anti-aliasing averages the rest as the offsets move from frame to frame. Its share fades
out where the ray leaves the picture, runs back towards the camera, reaches past the scene drawn
or meets a surface glowing with one color a rect or disk light stands on, whose reflection is that light's;
the surfaces take the dome's light for the rest. A first frame, with no frame before, takes
the dome's light alone. On a GPU that traces rays from a dispatch they find the rest of the scene
where the march does not (`scene_render_traced_reflections`), between the two passes.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from typing import Any, Protocol

import numpy

from tatolab.sdk import log

from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    HDR_BRIGHTEST,
    NEARNESS,
    NORMALS,
    SURFACE_ALPHA_SLANG,
    FramePass,
    ProgramTargets,
)
from .scene_render_frame_program import Choice, ExtentOf, PerFrame
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_occlusion import rays_of
from .scene_render_targets import DEPTH_TEXTURE_FORMAT

#: Each pixel's reflected light, linear and unscaled by exposure, in rgb, and the share of the
#: dome's reflected light it takes the place of in alpha, 0 where the scene reflects nothing.
REFLECTIONS_FORMAT = "rgba16_float"

REFLECTIONS_DESCRIPTION = (
    "Let shiny surfaces reflect the rest of the scene the picture shows, sharp when "
    "smooth and blurred when rough, and the dome where it shows nothing to reflect."
)
#: The most pixels of a picture whose marches read its whole depth: 2560x1440's. A smaller
#: picture's points lie near enough each other for the GPU's caches, and the reads a sparse
#: picture adds cost more than they save.
MOST_PIXELS_MARCHED_WHOLE = 2560 * 1440
#: How many times the picture is halved for the pixels a long march looks through, each standing
#: for the whole picture's pixel in the middle of those it takes the place of.
SPARSE_PICTURE_SHIFT = 2
SPARSE_PICTURE_PIXELS = 1 << SPARSE_PICTURE_SHIFT

#: The names the reflections' `ProgramTargets` holds them under: as the trace finds them, and
#: smoothed over each pixel's surface.
REFLECTIONS_TRACED = "reflections traced"
REFLECTIONS = "reflections"
#: The depth of every `SPARSE_PICTURE_PIXELS`'th pixel, in a `ProgramTargets` of its own size.
SPARSE_NEARNESS = "reflections sparse nearness"
SPARSE_TARGETS = {SPARSE_NEARNESS: (DEPTH_TEXTURE_FORMAT, DRAWN_AND_READ_USAGE)}
REFLECTIONS_TARGETS = {
    REFLECTIONS_TRACED: (REFLECTIONS_FORMAT, DRAWN_AND_READ_USAGE),
    REFLECTIONS: (REFLECTIONS_FORMAT, DRAWN_AND_READ_USAGE),
}

#: The bindings the surfaces read the reflections through, and the nearness of the surface
#: each pixel's reflections were traced for.
SCENE_REFLECTIONS_BINDING = "scene_reflections"
SCENE_REFLECTIONS_NEARNESS_BINDING = "scene_reflections_nearness"
#: The bindings the trace reads the depth and normals pass's targets, the frame before's light and
#: its block of numbers through.
REFLECTIONS_NEARNESS_BINDING = "reflections_nearness"
REFLECTIONS_NORMALS_BINDING = "reflections_normals"
REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING = "reflections_light_the_frame_before"
REFLECTIONS_VIEW_BINDING = "reflections_view"
REFLECTIONS_SPARSE_NEARNESS_BINDING = "reflections_sparse_nearness"
#: The binding the smoothing reads the traced reflections through.
REFLECTIONS_TRACED_BINDING = "reflections_traced"

#: The most steps a ray takes across the picture, and the halvings that then close in on the
#: surface it passed behind.
MOST_MARCH_STEPS = 96
#: The most where rays find what the march steps over, in a picture no larger than is marched whole.
MOST_MARCH_STEPS_BEFORE_RAYS = 48
CLOSING_IN_HALVINGS = 5
#: How far, in the scene's units, a ray is followed before the dome is taken instead.
FARTHEST_REFLECTED = 30.0
#: The roughness from which a surface's reflection fades towards the dome's alone, and past which
#: the dome's prefiltered light is all it reflects: a rougher surface's lobe takes in far more of
#: the room than the picture around the point met holds.
ROUGHNESS_FADING_FROM = 0.25
ROUGHNESS_FADED_BY = 0.45
#: The roughness below which a surface reflects along its mirror direction alone.
MIRROR_ROUGHNESS = 0.05
#: About how many rays each pixel's reflection averages: the smoothing's pixels around it and
#: the anti-aliasing's frames. Each ray reads the frame before's light over its own share of the
#: lobe, the cone this many rays split.
RAYS_AVERAGED = 16.0
#: The widest blur, in pixels, a rough surface reads the frame before's light with.
WIDEST_BLUR_PIXELS = 48.0
#: How many taps the blur reads the frame before's light with.
BLUR_TAP_COUNT = 16
#: The tangent of the half-angle of a GGX lobe's reflected cone, per unit of its alpha (the
#: roughness squared): EEVEE's cone from roughness, `exp2(-3.32193 * alpha * alpha)` as its cosine,
#: is about this across the roughness the reflections reach.
LOBE_TANGENT_PER_ALPHA = 2.1

#: How many frames the march's starting offsets run through before they repeat, while they move
#: from frame to frame.
DITHER_PHASES = 8

#: `float4 clip_row[4]; float4 origin, origin_x, origin_y, direction, direction_x,
#: direction_y; float4 before_row[4]; float2 picture_size; float farthest_reflected; float
#: march_offset_phase; float most_steps;`, std140, padded to 64 floats: this frame's clip matrix, row by row; where
#: each pixel's ray starts and which way it runs, each affine in the pixel's place on the picture
#: from -1 to 1, as the occlusion reads them, with the near and far depths in the fourth numbers
#: of `origin_x` and `origin_y` and whether the view is a perspective one in `direction`'s; the
#: frame before's clip matrix, row by row; the picture's width and height; how far a ray is
#: followed; the phase the march's starting offsets are moved by this frame; and the most steps it takes.
REFLECTIONS_VIEW_FORMAT = "<64f"


def reflections_view(view: Any, before: Any, extent: "tuple[int, int]", march_offset_phase: int = 0, most_steps: int = MOST_MARCH_STEPS) -> bytes:
    """The block the trace reads for a picture `extent` pixels drawn through `view`, after one
    drawn through `before`, its march's starting offsets moved by `march_offset_phase`, of `most_steps`."""
    origins, directions = rays_of(view)
    clip_columns, _, _, near, far, orthographic = view
    clip = numpy.array(clip_columns, numpy.float64).reshape(4, 4)
    clip_before = numpy.array(before[0], numpy.float64).reshape(4, 4)
    fourths = ((0.0, near, far), (0.0 if orthographic else 1.0, 0.0, 0.0))
    numbers: "list[float]" = [float(number) for number in clip.reshape(16)]
    for row, fourth in zip(origins, fourths[0]):
        numbers += [*row, fourth]
    for row, fourth in zip(directions, fourths[1]):
        numbers += [*row, fourth]
    numbers += [float(number) for number in clip_before.reshape(16)]
    numbers += [float(extent[0]), float(extent[1]), FARTHEST_REFLECTED, float(march_offset_phase % DITHER_PHASES)]
    numbers += [float(most_steps), 0.0, 0.0, 0.0]
    return struct.pack(REFLECTIONS_VIEW_FORMAT, *numbers)


#: The depth and normals pass's nearness at every `SPARSE_PICTURE_PIXELS`'th pixel each way.
REFLECTIONS_SPARSE_NEARNESS_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {REFLECTIONS_NEARNESS_BINDING};

float4 main(float4 position : SV_Position) : SV_Target0 {{
    uint width, height;
    {REFLECTIONS_NEARNESS_BINDING}.GetDimensions(width, height);
    int2 pixel = int2(position.xy) * {SPARSE_PICTURE_PIXELS} + {SPARSE_PICTURE_PIXELS // 2};
    pixel = min(pixel, int2(int(width), int(height)) - 1);
    return float4({REFLECTIONS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r, 0.0, 0.0, 0.0);
}}
"""

#: `march_offset(pixel)`, for a stage that declares `march_offset_phase`.
MARCH_OFFSET_SLANG = """
// Where between its first two steps a pixel's march starts, from 0 to 1: interleaved gradient
// noise (Jimenez, "Next Generation Post Processing in Call of Duty: Advanced Warfare", 2014), so
// neighbors' steps fall between each other's and the steps' bands break into noise the
// anti-aliasing averages away as the phase moves.
float march_offset(float2 pixel) {
    float2 moved = pixel + 5.588238 * march_offset_phase;
    return frac(52.9829189 * frac(dot(moved, float2(0.06711056, 0.00583715))));
}
"""

#: `way_reflected(pixel, n, v, roughness)`, for a stage that declares `march_offset_phase`.
WAY_REFLECTED_SLANG = MARCH_OFFSET_SLANG + """
// The way a pixel's ray leaves a surface of GGX alpha `alpha` about `n`, seen from `v`: drawn
// from the normals the eye sees (Heitz, "Sampling the GGX Distribution of Visible Normals",
// 2018) by the pixel's own two numbers, which move with the march's phase. A ray meets the scene
// for the share of the lobe the scene fills and the dome for the rest, so a thin piece in a rough
// surface's reflection takes as little of its highlight as it covers of its lobe. The drawn way
// may still dip below the surface at a grazing view; the trace takes the dome for that ray.
float3 drawn_from_the_lobe(float2 pixel, float3 n, float3 v, float alpha) {
    float3 up = abs(n.z) < 0.999 ? float3(0.0, 0.0, 1.0) : float3(1.0, 0.0, 0.0);
    float3 tangent = normalize(cross(up, n));
    float3 bitangent = cross(n, tangent);
    float3 seen = float3(dot(v, tangent), dot(v, bitangent), max(dot(v, n), 1e-4));
    float3 stretched = normalize(float3(alpha * seen.x, alpha * seen.y, seen.z));
    float across = stretched.x * stretched.x + stretched.y * stretched.y;
    float3 first = across > 0.0 ? float3(-stretched.y, stretched.x, 0.0) * rsqrt(across) : float3(1.0, 0.0, 0.0);
    float3 second = cross(stretched, first);
    // The march's noise read across a swapped and a turned grid: neither number is a shift of
    // the march's offsets, nor of the other.
    // The lobe's outermost ways are left out: so few rays take them that each would show as a speck.
    float radius = sqrt(0.85 * march_offset(pixel.yx + float2(13.0, 7.0)));
    float phi = 6.2831853 * march_offset(float2(pixel.x + pixel.y + 29.0, pixel.y - pixel.x + 4137.0));
    float t1 = radius * cos(phi);
    float t2 = radius * sin(phi);
    float lean = 0.5 * (1.0 + stretched.z);
    t2 = (1.0 - lean) * sqrt(max(1.0 - t1 * t1, 0.0)) + lean * t2;
    float3 visible = t1 * first + t2 * second + sqrt(max(1.0 - t1 * t1 - t2 * t2, 0.0)) * stretched;
    float3 h_local = normalize(float3(alpha * visible.x, alpha * visible.y, max(visible.z, 0.0)));
    float3 h = tangent * h_local.x + bitangent * h_local.y + n * h_local.z;
    return reflect(-v, h);
}

// The way the light a surface at `pixel` of `roughness`, facing `n`, reflects towards `v` comes from.
float3 way_reflected(float2 pixel, float3 n, float3 v, float roughness) {
    return roughness < THE_MIRROR_ROUGHNESS ? reflect(-v, n) : drawn_from_the_lobe(pixel, n, v, roughness * roughness);
}
""".replace("THE_MIRROR_ROUGHNESS", repr(MIRROR_ROUGHNESS))

#: The trace: each pixel's reflected light and its share, its march reading the whole depth.
_TRACE_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {REFLECTIONS_NEARNESS_BINDING};
[[vk::binding(1, 0)]] Sampler2D {REFLECTIONS_NORMALS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING};
[[vk::binding(3, 0)]] cbuffer {REFLECTIONS_VIEW_BINDING} {{
    float4 clip_row[4];
    float4 origin;
    float4 origin_x;
    float4 origin_y;
    float4 direction;
    float4 direction_x;
    float4 direction_y;
    float4 before_row[4];
    float2 picture_size;
    float farthest_reflected;
    float march_offset_phase;
    float most_steps;
}};

static const uint HALVINGS = {CLOSING_IN_HALVINGS}u;
static const float FADED_BY = {ROUGHNESS_FADED_BY};
static const float WIDEST_BLUR = {WIDEST_BLUR_PIXELS};
static const uint BLUR_TAPS = {BLUR_TAP_COUNT}u;
static const float LOBE_TANGENT_PER_ALPHA = {LOBE_TANGENT_PER_ALPHA};
static const float RAYS_AVERAGED = {RAYS_AVERAGED};
static const float BRIGHTEST = {HDR_BRIGHTEST!r};
static const float GOLDEN_ANGLE = 2.39996323;
static const float PI = 3.14159265;
{SURFACE_ALPHA_SLANG}
float depth_of(float nearness) {{
    float near = origin_x.w;
    float far = origin_y.w;
    return 1.0 / (nearness * (1.0 / near - 1.0 / far) + 1.0 / far);
}}

bool perspective() {{ return direction.w > 0.5; }}

float3 point_at(float2 pixel, float depth) {{
    float2 at = pixel / picture_size * 2.0 - 1.0;
    float3 starts = origin.xyz + at.x * origin_x.xyz + at.y * origin_y.xyz;
    float3 runs = direction.xyz + at.x * direction_x.xyz + at.y * direction_y.xyz;
    return starts + depth * runs;
}}

float4 clipped(float4 rows[4], float3 p) {{
    float4 p1 = float4(p, 1.0);
    return float4(dot(rows[0], p1), dot(rows[1], p1), dot(rows[2], p1), dot(rows[3], p1));
}}

// The depth along the view the passes measure at a clip position.
float depth_of_clip(float4 c) {{
    return perspective() ? c.w : origin_x.w + c.z * (origin_y.w - origin_x.w);
}}

float2 pixel_of_clip(float4 c) {{
    return (c.xy / c.w * 0.5 + 0.5) * picture_size;
}}

// The scene's depth at a place on the picture: 0 where nothing is drawn.
float scene_depth_at(float2 pixel) {{
    float nearness_there = {REFLECTIONS_NEARNESS_BINDING}.Load(int3(int2(pixel), 0)).r;
    return nearness_there > 0.0 ? depth_of(nearness_there) : 0.0;
}}

THE_SPARSE_PICTURE{WAY_REFLECTED_SLANG}
float fade_at_the_edge(float2 uv) {{
    float2 inside = min(uv, 1.0 - uv);
    return saturate(min(inside.x, inside.y) / 0.08);
}}

THE_ENTRY_POINT {{
THE_START_OF_HOW_FAR    float2 pixel = position.xy;
    float nearness_here = {REFLECTIONS_NEARNESS_BINDING}.Load(int3(int2(pixel), 0)).r;
    float4 normal_and_roughness = {REFLECTIONS_NORMALS_BINDING}.Load(int3(int2(pixel), 0));
    float roughness = roughness_held(normal_and_roughness.w);
    // Nothing drawn, or a surface too rough to reflect more than the dome.
    if (nearness_here <= 0.0 || roughness >= FADED_BY) {{
        return float4(0.0, 0.0, 0.0, 0.0);
    }}
    float depth = depth_of(nearness_here);
    float3 p = point_at(pixel, depth);
    float3 n = normalize(normal_and_roughness.xyz);
    float3 v = perspective() ? normalize(origin.xyz - p) : -normalize(direction.xyz);
    float alpha = roughness * roughness;
    float3 r = way_reflected(pixel, n, v, roughness);
    // A way drawn below the surface leaves nothing the surface can see: the dome stands for it.
    if (dot(r, n) <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    // A ray running back towards the camera soon leaves what the picture holds.
    float facing_away = 1.0 - smoothstep(0.55, 0.9, dot(r, v));
    if (facing_away <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    // Followed no farther than it stays ahead of the near plane.
    float length_followed = farthest_reflected;
    float4 clip_start = clipped(clip_row, p);
    float4 clip_step = clipped(clip_row, p + r) - clip_start;
    float near = origin_x.w;
    if (perspective() && clip_step.w < 0.0) {{
        length_followed = min(length_followed, (clip_start.w - near * 1.01) / -clip_step.w);
    }}
    if (length_followed <= 1e-4) return float4(0.0, 0.0, 0.0, 0.0);
    float4 clip_end = clip_start + clip_step * length_followed;
    float2 start = pixel_of_clip(clip_start);
    float2 across = pixel_of_clip(clip_end) - start;
    // Cut short where it leaves the picture.
    float reach = 1.0;
    for (uint axis = 0u; axis < 2u; axis++) {{
        if (across[axis] > 1e-4) reach = min(reach, (picture_size[axis] - 0.5 - start[axis]) / across[axis]);
        if (across[axis] < -1e-4) reach = min(reach, (0.5 - start[axis]) / across[axis]);
    }}
    reach = max(reach, 0.0);
    float pixels_across = length(across) * reach;
    if (pixels_across < 1.0) return float4(0.0, 0.0, 0.0, 0.0);
    uint steps = min(uint(most_steps), uint(ceil(pixels_across)));
    // Perspective-correct: 1 / depth runs straight across the picture, depth itself does not.
    float start_key = perspective() ? 1.0 / depth_of_clip(clip_start) : depth_of_clip(clip_start);
    float end_key = perspective() ? 1.0 / depth_of_clip(clip_end) : depth_of_clip(clip_end);
    float offset = march_offset(pixel);
    float behind_at = -1.0;
    float in_front_at = 0.0;
    float ahead_before = 0.0;
    float ray_depth_before = depth;
    for (uint step = 1u; step <= steps; step++) {{
        float t = reach * (float(step) - offset) / float(steps);
        float2 there = start + across * t;
        float key = lerp(start_key, end_key, t);
        float ray_depth = perspective() ? 1.0 / key : key;
THE_LOOK_THROUGH_THE_SPARSE_PICTURE        float scene_depth = scene_depth_at(there);
        float ahead = scene_depth > 0.0 ? ray_depth - scene_depth : -1.0;
        // Behind a surface by no more than the ray moved in depth since the step before, or a
        // little past the surface's own depth: it went behind that surface, not past its edge.
        float thickness = max(abs(ray_depth - ray_depth_before) * 1.5, 0.02 * scene_depth + 0.02);
        // Two pixels out at least, so the ray does not meet the surface it leaves.
        bool clear_of_its_surface = pixels_across * t >= 2.0;
        if (clear_of_its_surface && ahead > 0.002 * scene_depth && ahead < thickness && ahead_before <= 0.0) {{
            behind_at = t;
            break;
        }}
        in_front_at = t;
        ahead_before = ahead;
        ray_depth_before = ray_depth;
    }}
    if (behind_at < 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    for (uint halving = 0u; halving < HALVINGS; halving++) {{
        float t = 0.5 * (in_front_at + behind_at);
        float2 there = start + across * t;
        float key = lerp(start_key, end_key, t);
        float ray_depth = perspective() ? 1.0 / key : key;
        float scene_depth = scene_depth_at(there);
        if (scene_depth > 0.0 && ray_depth > scene_depth) behind_at = t; else in_front_at = t;
    }}
    float2 hit = start + across * behind_at;
    float hit_key = lerp(start_key, end_key, behind_at);
    float hit_ray_depth = perspective() ? 1.0 / hit_key : hit_key;
    float hit_scene_depth = scene_depth_at(hit);
    // Closed in on a surface the ray does not reach: it passed behind an edge, not into a face.
    if (hit_scene_depth <= 0.0 || abs(hit_ray_depth - hit_scene_depth) > 0.02 * hit_scene_depth + 0.03) {{
        return float4(0.0, 0.0, 0.0, 0.0);
    }}
    float4 hit_normal_and_roughness = {REFLECTIONS_NORMALS_BINDING}.Load(int3(int2(hit), 0));
THE_WAY_TO_WHAT_IS_MET    // The light standing on a glowing surface is reflected by itself, but where the glow is an image,
    // which the light gives way to.
    if (is_lit_for(hit_normal_and_roughness.w) && !shows_its_own_picture(hit_normal_and_roughness.w)) return float4(0.0, 0.0, 0.0, 0.0);
    // The back of a surface is not what the ray meets.
    if (dot(normalize(hit_normal_and_roughness.xyz), r) > 0.2) return float4(0.0, 0.0, 0.0, 0.0);
    float3 met = point_at(hit, hit_scene_depth);
    float4 met_before = clipped(before_row, met);
    if (met_before.w <= 1e-6) return float4(0.0, 0.0, 0.0, 0.0);
    float2 uv_before = met_before.xy / met_before.w * 0.5 + 0.5;
    float share = fade_at_the_edge(uv_before) * fade_at_the_edge(hit / picture_size) * facing_away
                * (1.0 - smoothstep(0.75, 1.0, behind_at * length_followed / farthest_reflected));
    if (share <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    // The ray's share of the lobe's cone, which widens over the ray's length as wide as GGX's
    // alpha makes it, split between the rays the pixel's reflection averages.
    float traveled = length(hit - start);
    float blur_pixels = min(traveled * LOBE_TANGENT_PER_ALPHA * alpha / sqrt(RAYS_AVERAGED), WIDEST_BLUR);
    // Taps on a golden-angle spiral filling the blur's disc, turned by the pixel's march offset so
    // neighbors' taps fall between each other's. The light kept is premultiplied by how much of
    // each pixel the scene covers: where a tap falls on the dome behind the scene, which the
    // light holds none of, the share thins and the surfaces take the dome there instead, as
    // it does over clear glass that covers nothing.
    float turn = offset * 2.0 * PI;
    float4 light = float4(0.0, 0.0, 0.0, 0.0);
    float weights = 0.0;
    uint taps = blur_pixels >= 0.75 ? BLUR_TAPS : 1u;
    for (uint tap = 0u; tap < taps; tap++) {{
        float from_center = taps == 1u ? 0.0 : sqrt((float(tap) + 0.5) / float(taps));
        float angle = float(tap) * GOLDEN_ANGLE + turn;
        float2 offset = float2(cos(angle), sin(angle)) * from_center * blur_pixels / picture_size;
        float weight = exp(-2.0 * from_center * from_center);
        light += {REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING}.SampleLevel(uv_before + offset, 0.0) * weight;
        weights += weight;
    }}
    float covered = saturate(light.a / weights);
    if (covered <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    return float4(min(max(light.rgb / light.a, 0.0), BRIGHTEST), share * covered);
}}
"""

_KEEPING_HOW_FAR = {
    "THE_ENTRY_POINT": "float4 marched(float4 position, out float how_far)",
    "THE_START_OF_HOW_FAR": "    how_far = 0.0;\n",
    # Also where the light met is left to another pass to find, or faded: it is as far away.
    "THE_WAY_TO_WHAT_IS_MET": "    if (dot(normalize(hit_normal_and_roughness.xyz), r) <= 0.2) how_far = length(point_at(hit, hit_scene_depth) - p);\n",
}


# Both targets in one struct: slangc numbers an `out` parameter's before the one returned, whatever they say.
_MARCHED_AND_HOW_FAR_SLANG = """
struct Kept {
    float4 light : SV_Target0;
    float how_far : SV_Target1;
};

Kept main(float4 position : SV_Position) {
    Kept kept;
    kept.light = marched(position, kept.how_far);
    return kept;
}
"""


def _trace(slang: str, keeping_how_far: bool) -> str:
    """The trace `slang`, writing how far from its surface what each pixel's march met is, 0 where it met
    nothing, into a second target where it is `keeping_how_far`."""
    without = {"THE_ENTRY_POINT": "float4 main(float4 position : SV_Position) : SV_Target0"}
    for name, kept in _KEEPING_HOW_FAR.items():
        slang = slang.replace(name, kept if keeping_how_far else without.get(name, ""))
    return slang + _MARCHED_AND_HOW_FAR_SLANG if keeping_how_far else slang


_WHOLE_TRACE_SLANG = _TRACE_SLANG.replace("THE_LOOK_THROUGH_THE_SPARSE_PICTURE", "").replace("THE_SPARSE_PICTURE", "")
REFLECTIONS_TRACE_FRAGMENT_SLANG = _trace(_WHOLE_TRACE_SLANG, False)
REFLECTIONS_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG = _trace(_WHOLE_TRACE_SLANG, True)

#: The same trace, long marches looking through the sparse picture first.
_SPARSE_TRACE_SLANG = _TRACE_SLANG.replace(
    "THE_LOOK_THROUGH_THE_SPARSE_PICTURE",
    f"""        // In front of all that is drawn there: no surface to go behind.
        [branch]
        if (pixels_across >= {float(SPARSE_PICTURE_PIXELS)!r} * float(steps)) {{
            float ahead_nearby = ahead_of_the_sparse_scene(there, ray_depth);
            if (ahead_nearby <= 0.0) {{
                in_front_at = t;
                ahead_before = ahead_nearby;
                ray_depth_before = ray_depth;
                continue;
            }}
        }}
""",
).replace(
    "THE_SPARSE_PICTURE",
    f"""[[vk::binding(4, 0)]] Sampler2D {REFLECTIONS_SPARSE_NEARNESS_BINDING};

// How far a ray at `ray_depth` is behind what is drawn, by the scene's depth near `pixel`, up to
// half a sparse picture's pixel off; -1 where nothing is drawn.
float ahead_of_the_sparse_scene(float2 pixel, float ray_depth) {{
    int2 last = max(int2(picture_size) / {SPARSE_PICTURE_PIXELS}, 1) - 1;
    int2 at = min(int2(pixel) / {SPARSE_PICTURE_PIXELS}, last);
    float nearness_there = {REFLECTIONS_SPARSE_NEARNESS_BINDING}.Load(int3(at, 0)).r;
    return nearness_there > 0.0 ? ray_depth - depth_of(nearness_there) : -1.0;
}}

""",
)
REFLECTIONS_SPARSE_TRACE_FRAGMENT_SLANG = _trace(_SPARSE_TRACE_SLANG, False)
REFLECTIONS_SPARSE_TRACE_KEEPING_HOW_FAR_FRAGMENT_SLANG = _trace(_SPARSE_TRACE_SLANG, True)

#: The smoothing: each pixel's reflections averaged with those of the pixels around it on its
#: surface, by a Gaussian as wide as its roughness asks, weighed by how near each lies to its
#: depth and how alike their normals are; light weighed by its share, so where the trace found
#: nothing the share thins instead of the light darkening.
REFLECTIONS_SMOOTHING_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {REFLECTIONS_NEARNESS_BINDING};
[[vk::binding(1, 0)]] Sampler2D {REFLECTIONS_NORMALS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {REFLECTIONS_TRACED_BINDING};
static const float FADED_BY = {ROUGHNESS_FADED_BY};
{SURFACE_ALPHA_SLANG}
float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float nearness_here = {REFLECTIONS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float4 normal_and_roughness = {REFLECTIONS_NORMALS_BINDING}.Load(int3(pixel, 0));
    float roughness = roughness_held(normal_and_roughness.w);
    // Nothing drawn, or a surface too rough to show any of what is traced beside it.
    if (nearness_here <= 0.0 || roughness >= FADED_BY) return float4(0.0, 0.0, 0.0, 0.0);
    float3 n = normalize(normal_and_roughness.xyz);
    float spread = 1.0 + 6.0 * roughness;
    uint width, height;
    {REFLECTIONS_TRACED_BINDING}.GetDimensions(width, height);
    int2 size = int2(int(width), int(height));
    float3 light = float3(0.0, 0.0, 0.0);
    float shares = 0.0;
    float weights = 0.0;
    for (int y = -3; y <= 3; y++) {{
        for (int x = -3; x <= 3; x++) {{
            int2 at = clamp(pixel + int2(x, y), int2(0, 0), size - 1);
            float nearness_there = {REFLECTIONS_NEARNESS_BINDING}.Load(int3(at, 0)).r;
            if (nearness_there <= 0.0) continue;
            float3 normal_there = {REFLECTIONS_NORMALS_BINDING}.Load(int3(at, 0)).xyz;
            // Nearness is inverse depth: alike within 2% means the same surface.
            float same_depth = saturate(1.0 - abs(nearness_there - nearness_here) / (0.02 * nearness_here));
            float same_facing = pow(saturate(dot(normalize(normal_there), n)), 8.0);
            float weight = exp(-float(x * x + y * y) / (2.0 * spread * spread)) * same_depth * same_facing;
            float4 traced = {REFLECTIONS_TRACED_BINDING}.Load(int3(at, 0));
            light += traced.rgb * traced.a * weight;
            shares += traced.a * weight;
            weights += weight;
        }}
    }}
    if (shares <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    return float4(light / shares, shares / weights);
}}
"""

SHARE_SHOWN_SLANG = f"""
// How much of what was traced one of the surface's reflections shows, by its own `roughness`: a
// smooth coat shows the scene and the rough surface below it the dome.
float share_shown_by(float roughness) {{
    return 1.0 - smoothstep({ROUGHNESS_FADING_FROM}, {ROUGHNESS_FADED_BY}, roughness);
}}
"""

#: The surfaces' reading of the reflections at its pixel, inserted with its bindings' first
#: number in place of `THE_SCENE_REFLECTIONS_BINDING_NUMBER`.
SCENE_REFLECTIONS_READ_SLANG = f"""
[[vk::binding(THE_SCENE_REFLECTIONS_BINDING_NUMBER, 0)]] Sampler2D {SCENE_REFLECTIONS_BINDING};
[[vk::binding(THE_SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER, 0)]] Sampler2D {SCENE_REFLECTIONS_NEARNESS_BINDING};

// The scene's light a surface at `position` of the picture, `depth` ahead along the view,
// reflects, and the share of the dome's reflected light it takes the place of: none where the
// reflections were not found for the picture, or were traced for another surface at the pixel,
// as one behind a see-through surface the depth and normals pass kept, or one beside an edge the
// anti-aliasing's jitter moves the color pass across.
float4 scene_reflection_reaching(float4 position, float depth) {{
    uint width, height;
    {SCENE_REFLECTIONS_BINDING}.GetDimensions(width, height);
    if (width <= 1u) return float4(0.0, 0.0, 0.0, 0.0);
    int3 at = int3(int2(position.xy), 0);
    float traced_for = {SCENE_REFLECTIONS_NEARNESS_BINDING}.Load(at).r;
    if (traced_for <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    float traced_depth = 1.0 / (traced_for * (1.0 / view.near - 1.0 / view.far) + 1.0 / view.far);
    if (abs(traced_depth - depth) > 0.02 * depth + 1e-3) return float4(0.0, 0.0, 0.0, 0.0);
    return {SCENE_REFLECTIONS_BINDING}.Load(at);
}}
{SHARE_SHOWN_SLANG}"""


class ReflectionsTheRaysFind(Protocol):
    """What finds with rays the reflections the march across the picture does not."""

    def fill(self, marched: Any, phase: int) -> "tuple[list[FramePass], Any]":
        """The passes adding to what the march found, `marched`, the ways drawn in `phase`, and the texture
        that then holds both."""
        ...


@dataclass(frozen=True)
class HowFarTheMarchMet:
    """The texture a frame's march writes how far away what it met is into, and the kernels that do,
    marching through the whole picture's depth and through the sparse one's first."""

    texture: Any
    whole: Any
    sparse: Any


class SceneReflections:
    """The trace's and the smoothing's kernels and the targets the frame program holds for them
    while the reflections are drawn, and the one-texel stand-ins a picture without them binds in
    their place. The frame before's light they read is the one the picture's finish keeps."""

    #: The part of the frame the reflections' targets belong to, which a refusal of them names.
    PART = "reflections"
    #: The enable flag that runs the trace and its smoothing in a frame with a frame before.
    FLAG = "reflections"

    def __init__(self, gpu: Any) -> None:
        self.trace_kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[REFLECTIONS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=REFLECTIONS_TRACE_FRAGMENT_SLANG,
            label="scene-render-reflections",
        )
        self.sparse_trace_kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[REFLECTIONS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=REFLECTIONS_SPARSE_TRACE_FRAGMENT_SLANG,
            label="scene-render-reflections-sparse",
        )
        self.sparse_nearness_kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[DEPTH_TEXTURE_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=REFLECTIONS_SPARSE_NEARNESS_FRAGMENT_SLANG,
            label="scene-render-reflections-sparse-nearness",
        )
        self.smoothing_kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[REFLECTIONS_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=REFLECTIONS_SMOOTHING_FRAGMENT_SLANG,
            label="scene-render-reflections-smoothing",
        )
        self.targets = ProgramTargets(REFLECTIONS_TARGETS)
        self.sparse_targets = ProgramTargets(SPARSE_TARGETS, shift=SPARSE_PICTURE_SHIFT)
        #: The stand-ins, held once they are first bound, which every camera of the node binds.
        self.nothing_reflected: "dict[str, Any]" = {}
        self._refused_at: "tuple[int, int] | None" = None
        self._frames_traced = 0
        # Whether this frame's passes trace, which the next frame counts once this one is drawn.
        self._tracing = False

    def names(self) -> "list[str]":
        """The name the program holds each of the reflections' textures under."""
        return [*self.targets.names(), *self.sparse_targets.names()]

    def passes(
        self,
        drawn: ProgramTargets,
        extent: "tuple[int, int]",
        view: Any,
        before: "tuple[Any, Any]",
        anti_aliased: bool,
        by_rays: "ReflectionsTheRaysFind | None" = None,
        how_far: "HowFarTheMarchMet | None" = None,
    ) -> "tuple[list[FramePass], bool]":
        """The trace and its smoothing for a picture `extent` pixels drawn through `view`, from
        the depth and normals pass's targets in `drawn` and the frame before's light and view
        `before`, as the picture's finish keeps them, and whether they trace this frame: run
        while the flag `FLAG` is on, which is off on a first frame, with no frame before; none
        where no light of a frame before is held to read. The march's starting offsets move from
        frame to frame while the picture is `anti_aliased`, which averages them, and hold still
        otherwise. What rays find `by_rays` goes in where the march found nothing. How far away
        what the march met is goes into `how_far`, where it is given."""
        light_before, viewed_before = before
        self._tracing = light_before is not None and viewed_before is not None
        if light_before is None:
            return [], False
        phase = self._frames_traced + 1 if anti_aliased else 0
        surface = {REFLECTIONS_NEARNESS_BINDING: drawn[NEARNESS], REFLECTIONS_NORMALS_BINDING: drawn[NORMALS]}
        marched = self.targets[REFLECTIONS_TRACED]
        filling, filled = by_rays.fill(marched, phase % DITHER_PHASES) if by_rays is not None else ([], marched)
        # Timed together, under one name.
        passes: "list[FramePass]" = []
        trace_kernel, marched_through = self.trace_kernel if how_far is None else how_far.whole, {}
        most_steps = MOST_MARCH_STEPS if by_rays is None else MOST_MARCH_STEPS_BEFORE_RAYS
        if extent[0] * extent[1] > MOST_PIXELS_MARCHED_WHOLE:
            most_steps = MOST_MARCH_STEPS
            sparse_nearness = self.sparse_targets[SPARSE_NEARNESS]
            trace_kernel = self.sparse_trace_kernel if how_far is None else how_far.sparse
            marched_through = {REFLECTIONS_SPARSE_NEARNESS_BINDING: sparse_nearness}
            passes.append(
                FramePass(
                    "reflections",
                    self.sparse_nearness_kernel,
                    {
                        "bindings": {REFLECTIONS_NEARNESS_BINDING: drawn[NEARNESS]},
                        "color_targets": [sparse_nearness],
                        "extent": ExtentOf(SPARSE_PICTURE_SHIFT),
                        "vertex_count": 3,
                    },
                    self.FLAG,
                )
            )
        return [
            *passes,
            FramePass(
                "reflections",
                trace_kernel,
                {
                    "bindings": {
                        **surface,
                        **marched_through,
                        REFLECTIONS_LIGHT_THE_FRAME_BEFORE_BINDING: light_before,
                        REFLECTIONS_VIEW_BINDING: PerFrame(
                            reflections_view(view, viewed_before if viewed_before is not None else view, extent, phase, most_steps)
                        ),
                    },
                    "color_targets": [marched, *([] if how_far is None else [how_far.texture])],
                    "extent": ExtentOf(),
                    "vertex_count": 3,
                },
                self.FLAG,
            ),
            *filling,
            FramePass(
                "reflections",
                self.smoothing_kernel,
                {
                    "bindings": {**surface, REFLECTIONS_TRACED_BINDING: filled},
                    "color_targets": [self.targets[REFLECTIONS]],
                    "extent": ExtentOf(),
                    "vertex_count": 3,
                },
                self.FLAG,
            ),
        ], self._tracing

    def refused(self, extent: "tuple[int, int]", reason: str) -> None:
        """The engine could not hold the reflections' targets at `extent`, for `reason`: warned
        about once for the size, and the picture is drawn without them."""
        if self._refused_at != extent:
            self._refused_at = extent
            log.warning(f"Scene Render draws without reflections at {extent[0]}x{extent[1]}: {reason}")

    def drawn(self) -> None:
        """A frame was drawn with the reflections: a later refusal is warned about again, and a
        frame that traced moves the march's offsets on."""
        self._refused_at = None
        if self._tracing:
            self._frames_traced += 1
        self._tracing = False

    def binding(self, gpu: Any, traced_for: Any = None, traced: bool = False) -> "dict[str, Any]":
        """What the surfaces bind: while the program holds the reflections, traced for the
        nearness `traced_for`, a choice each frame of the reflections and that nearness, where
        they are `traced`,
        or of the stand-ins that leave the dome's reflected light whole; the stand-ins alone
        otherwise."""
        if not self.nothing_reflected:
            self.nothing_reflected.update({
                name: gpu.acquire_texture(1, 1, texture_format, DRAWN_AND_READ_USAGE, stays_in_the_node=True)
                for name, texture_format in (
                    (SCENE_REFLECTIONS_BINDING, REFLECTIONS_FORMAT),
                    (SCENE_REFLECTIONS_NEARNESS_BINDING, DEPTH_TEXTURE_FORMAT),
                )
            })
        if traced_for is None:
            return self.nothing_reflected
        return {
            SCENE_REFLECTIONS_BINDING: Choice(
                (self.targets[REFLECTIONS], self.nothing_reflected[SCENE_REFLECTIONS_BINDING]), 0 if traced else 1
            ),
            SCENE_REFLECTIONS_NEARNESS_BINDING: Choice(
                (traced_for, self.nothing_reflected[SCENE_REFLECTIONS_NEARNESS_BINDING]),
                0 if traced else 1,
            ),
        }
