# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How the glass of a Preview Surface shows what is behind it: bent through its thickness, tinted
by its base color, and with the dome reflected inside it.

Glass is a Preview Surface whose opacity is one number, below 1, letting light through as its
`transparent` opacity mode has it; one whose opacity a texture feeds is a coverage, laid over what
is behind it as it is. A glTF file's material is glass where it transmits light, whatever its alpha,
and bends it where it bounds a volume. A ray through a pixel of the glass is bent where it enters, crosses the
glass, whose thickness is that of its mesh's box along its narrowest axis, or of the pane leaning in
it, and is bent again where
it leaves, by a far side as curved as the near one: exact for a ball and for a flat pane. It is
then followed through the picture drawn so far, by the depth of what the picture holds, to what it
meets, or to the dome. A flat sheet has no thickness, and bends nothing. Rough glass scatters the
light on its way, so what is behind it blurs, the farther from the glass the more: the picture is
averaged there over the cone of ways the light comes from.

Glass opaque enough for the picture's depth to be its own hides the depth of what is behind it there:
that depth is drawn ahead of the picture's, without the glass, in the frames that hold such glass.

What is behind the glass is a copy of the picture's light, taken ahead of the see-through draws and
again between them, so nearer glass shows farther glass. In front of a camera card or background,
whose video the tone map tells apart from the set's light, glass is laid over as a sheet.
"""

from __future__ import annotations

import re
from typing import Any, NamedTuple

from .materialx_shaders import MaterialXShaderNotGenerated
from .scene_render_environment import SPECULAR_BINDING, SPECULAR_LEVELS
from .scene_render_frame_passes import (
    BEHIND_THE_GLASS,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    SHOWN_BEHIND_THE_GLASS,
    FramePass,
)
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_color_pass_bindings import BOUNCED_LIGHT_BINDING_NUMBER, SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER
from .scene_render_pass_names import LIGHT_BEHIND_THE_GLASS_PASS

#: The bindings a see-through surface reads the light behind it, the nearness of what the picture
#: holds and the share of it shown as it arrives through.
BEHIND_THE_GLASS_BINDING = "behind_the_glass"
BEHIND_THE_GLASS_NEARNESS_BINDING = "behind_the_glass_nearness"
BEHIND_THE_GLASS_VIDEO_BINDING = "behind_the_glass_video"
BEHIND_THE_GLASS_BINDING_NUMBER = SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER + 1
#: The bindings it reads the far side of the glass through: the light it sends beside the share of it
#: letting none through, and its nearness.
FAR_SIDES_BINDING = "far_sides_of_the_glass"
FAR_SIDES_NEARNESS_BINDING = "far_sides_nearness"
#: How far from where light leaves the glass its far side may be found and still be the one it leaves
#: by, as a share of its thickness: a mesh is no ball of the near side's curve all over.
_FAR_SIDE_FOUND_WITHIN = 0.5
_FAR_SIDE_TAPS = 8

#: The most copies of the light behind the glass one frame takes: glass drawn after a copy does not show the glass drawn since it.
MOST_COPIES_BEHIND_THE_GLASS = 8

#: The steps a ray leaving the glass is followed through the picture in, each longer than the one
#: before, and the halvings that close in on where it meets the scene.
MOST_STEPS_BEHIND_THE_GLASS = 20
HALVINGS_BEHIND_THE_GLASS = 6

#: How far behind what the picture holds a ray may be where it goes behind it and still meet it, as
#: a share of the glass's own depth: a pixel of a floor seen edge on spans much depth.
DEPTH_TAKEN_AS_MET = 0.03

#: How many places on the picture the light scattered by rough glass is averaged from, and the
#: widest it is averaged over, as a share of the picture's height.
SCATTERED_LIGHT_TAPS = 32
WIDEST_SCATTER = 0.15

#: The opacity from which the depth pass draws a surface rather than what shows through it.
DRAWN_AT_ITS_DEPTH = 0.5

#: What says how thick the glass of a fragment is.
GLASS_THICKNESS_SLANG = """
// How thick the glass of the fragment's mesh is: its box's width along its narrowest axis, or
// the share of it a pane that leans in its box fills, 0 for a sheet.
float glass_thickness(VertexToFragment fragment) {
    if (fragment.mesh < 0.5) return 0.0;
    uint record = uint(fragment.mesh - 0.5) * TEXELS_PER_MESH;
    float4 extents = texel_of(records, record + 11u);
    float3 widths = float3(extents.x * length(texel_of(records, record).xyz),
                           extents.y * length(texel_of(records, record + 1u).xyz),
                           extents.z * length(texel_of(records, record + 2u).xyz));
    return extents.w * min(widths.x, min(widths.y, widths.z));
}
"""

#: What `glass_shows` is declared by, ahead of MaterialX's own source.
GLASS_SLANG = f"""
[[vk::binding({BEHIND_THE_GLASS_BINDING_NUMBER}, 0)]] Sampler2D {BEHIND_THE_GLASS_BINDING};
[[vk::binding({BEHIND_THE_GLASS_BINDING_NUMBER + 1}, 0)]] Sampler2D {BEHIND_THE_GLASS_NEARNESS_BINDING};
[[vk::binding({BEHIND_THE_GLASS_BINDING_NUMBER + 2}, 0)]] Sampler2D {BEHIND_THE_GLASS_VIDEO_BINDING};
[[vk::binding({BOUNCED_LIGHT_BINDING_NUMBER + 2}, 0)]] Sampler2D {FAR_SIDES_BINDING};
[[vk::binding({BOUNCED_LIGHT_BINDING_NUMBER + 3}, 0)]] Sampler2D {FAR_SIDES_NEARNESS_BINDING};

// How curved the glass is at the fragment, 1 over the radius of the ball it is part of: 0 where it
// is flat or hollow. Taken from how its normal changes from one pixel to the next, at the top of
// the stage, where every pixel of a quad runs.
static float glass_curvature;

float curvature_of(float3 across, float3 down, float3 turned_across, float3 turned_down) {{
    float moved = dot(across, across) + dot(down, down);
    return moved > 0.0 ? max((dot(across, turned_across) + dot(down, turned_down)) / moved, 0.0) : 0.0;
}}

{GLASS_THICKNESS_SLANG}
// The roughness of the glass at the fragment, how far from the way the light comes straight along
// it is scattered, as the tangent of the angle, and the pixel's own turn of the taps it is averaged
// from: the top of `glass_shows` sets them.
static float glass_roughness;
static float glass_scatter;
static float glass_turn;

float3 dome_through_the_glass(float3 way) {{
    if (!THE_SURROUNDINGS_LIGHT) return float3(0.0, 0.0, 0.0);
    float level = glass_scatter > 0.0 ? {SPECULAR_LEVELS - 1}.0 * glass_roughness * (2.0 - glass_roughness) : 0.0;
    return {SPECULAR_BINDING}.SampleLevel(way, level).rgb * from_the_domes_images.rgb + from_every_way.rgb;
}}

// The share of light a boundary between two clear materials reflects: `cosine` of the angle on
// the side the light comes from and `eta`, that side's index of refraction over the other's.
float clear_fresnel(float cosine, float eta) {{
    float sine_squared = eta * eta * (1.0 - cosine * cosine);
    if (sine_squared >= 1.0) return 1.0;
    float beyond = sqrt(1.0 - sine_squared);
    float across = (eta * cosine - beyond) / (eta * cosine + beyond);
    float along = (cosine - eta * beyond) / (cosine + eta * beyond);
    return 0.5 * (across * across + along * along);
}}

// The place on the picture of a point of the scene, from 0 to 1, and its depth along the view: 0
// where the point is behind the eye.
float3 on_the_picture(float3 at) {{
    float4 placed = float4(at, 1.0);
    float4 clip = float4(dot(placed, view.clip_column_0), dot(placed, view.clip_column_1),
                         dot(placed, view.clip_column_2), dot(placed, view.clip_column_3));
    if (clip.w <= 0.0) return float3(0.0, 0.0, 0.0);
    float depth = (view.flags & FLAG_ORTHOGRAPHIC) != 0u ? view.near + clip.z * (view.far - view.near) : clip.w;
    return float3(clip.xy / clip.w * 0.5 + 0.5, depth);
}}

float depth_at_a_nearness(float nearness) {{
    return nearness > 0.0 ? 1.0 / (nearness * (1.0 / view.near - 1.0 / view.far) + 1.0 / view.far) : 0.0;
}}

// The depth of what the picture holds at a place on it: 0 where it holds nothing.
float depth_behind_the_glass(float2 uv) {{
    uint width, height;
    {BEHIND_THE_GLASS_NEARNESS_BINDING}.GetDimensions(width, height);
    int2 pixel = clamp(int2(uv * float2(float(width), float(height))), int2(0, 0), int2(int(width) - 1, int(height) - 1));
    return depth_at_a_nearness({BEHIND_THE_GLASS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
}}

// How much of the picture at a place on it is a camera card's or background's video.
float video_behind_the_glass(float2 uv) {{
    uint width, height;
    {BEHIND_THE_GLASS_VIDEO_BINDING}.GetDimensions(width, height);
    int2 pixel = clamp(int2(uv * float2(float(width), float(height))), int2(0, 0), int2(int(width) - 1, int(height) - 1));
    return {BEHIND_THE_GLASS_VIDEO_BINDING}.Load(int3(pixel, 0)).r;
}}

// The picture's light around a place on it, averaged over what rough glass at `depth` scatters
// from a surface `apart` from it: a disc on the picture, of taps on a spiral, less what stands in
// front of the glass and what of it is video, which the glass is laid over instead.
float4 light_scattered_from(float2 uv, float apart, float depth) {{
    float4 light = {BEHIND_THE_GLASS_BINDING}.SampleLevel(uv, 0.0);
    float away = (view.flags & FLAG_ORTHOGRAPHIC) != 0u ? 1.0 : max(depth + apart, view.near);
    float2 per_unit = 0.5 * float2(length(view.clip_column_0.xyz), length(view.clip_column_1.xyz)) / away;
    float2 widest = glass_scatter * apart * per_unit;
    widest *= min(1.0, {WIDEST_SCATTER} / max(widest.y, 1e-6));
    uint width, height;
    {BEHIND_THE_GLASS_BINDING}.GetDimensions(width, height);
    if (widest.y * float(height) < 0.75) return light;
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    float weights = 0.0;
    for (uint tap = 0u; tap < {SCATTERED_LIGHT_TAPS}u; ++tap) {{
        float out_to = sqrt((float(tap) + 0.5) / {SCATTERED_LIGHT_TAPS}.0);
        float angle = float(tap) * 2.39996323 + glass_turn;
        float2 at = saturate(uv + float2(cos(angle), sin(angle)) * out_to * widest);
        float held = depth_behind_the_glass(at);
        if (held > 0.0 && held < depth) continue;
        float weight = exp(-2.0 * out_to * out_to) * (1.0 - saturate(video_behind_the_glass(at)));
        sum += {BEHIND_THE_GLASS_BINDING}.SampleLevel(at, 0.0) * weight;
        weights += weight;
    }}
    return weights > 0.0 ? sum / weights : light;
}}

// The picture's light at a place on it, `apart` from the glass at `depth`, over the dome's along
// `way` where the picture is not covered: the tone map lays the dome there only once the glass is
// drawn.
float3 light_behind_the_glass(float2 uv, float3 way, float apart, float depth) {{
    float4 light = light_scattered_from(uv, apart, depth);
    return light.rgb + (1.0 - saturate(light.a)) * dome_through_the_glass(way);
}}

// Where a ray from `from` along `way`, in front of the picture's things farther than `past` at
// `near_end` along it and behind one at `far_end`, goes behind it: how far along, its place on the
// picture and its own depth, and how far behind that thing it is there.
float where_it_goes_behind(float3 from, float3 way, float past, float near_end, float far_end,
                           out float3 there, out float behind) {{
    there = on_the_picture(from + way * far_end);
    behind = there.z - depth_behind_the_glass(there.xy);
    for (uint halving = 0u; halving < {HALVINGS_BEHIND_THE_GLASS}u; ++halving) {{
        float middle = 0.5 * (near_end + far_end);
        float3 halfway = on_the_picture(from + way * middle);
        float held = depth_behind_the_glass(halfway.xy);
        if (held > past && halfway.z >= held) {{
            far_end = middle;
            there = halfway;
            behind = halfway.z - held;
        }} else {{
            near_end = middle;
        }}
    }}
    return far_end;
}}

// The light reaching `from` along `way`, seen from `way`'s far end: what the picture holds where
// the ray meets it. A ray that leaves the picture, or passes behind all it holds, takes what the
// picture shows where the ray last was, and the dome where that is nothing. `depth` is that of the
// glass's near side: a thing the glass is sunk into is met inside it, where the ray starts. What the
// ray meets while something nearer hides it is shown by the picture just past that thing's edge.
float3 light_met_behind_the_glass(float3 from, float3 way, float depth) {{
    float3 started = on_the_picture(from);
    if (started.z <= 0.0) return dome_through_the_glass(way);
    float held_at_start = depth_behind_the_glass(saturate(started.xy));
    if (held_at_start > depth && started.z >= held_at_start) return light_behind_the_glass(saturate(started.xy), way, 0.0, depth);
    float farthest = 4.0 * depth;
    float before = 0.0;
    bool was_behind = false;
    // Halfway from the last thing whose edge the ray went behind to the ray there.
    float past_the_edge = 0.0;
    float2 last_seen = saturate(started.xy);
    for (uint taken = 1u; taken <= {MOST_STEPS_BEHIND_THE_GLASS}u; ++taken) {{
        float share = float(taken) / {MOST_STEPS_BEHIND_THE_GLASS}.0;
        float along = farthest * share * share;
        float3 at = on_the_picture(from + way * along);
        if (at.z <= 0.0 || any(at.xy < 0.0) || any(at.xy > 1.0)) break;
        last_seen = at.xy;
        float held = depth_behind_the_glass(at.xy);
        bool is_behind = held > 0.0 && at.z >= held;
        float hidden_from = before;
        float3 there;
        float behind;
        if (is_behind && !was_behind) {{
            float met = where_it_goes_behind(from, way, 0.0, before, along, there, behind);
            // Still well behind where it first is behind, the ray passed behind an edge of what
            // the picture holds, and goes on.
            if (behind <= (along - before) * {0.5**HALVINGS_BEHIND_THE_GLASS} + {DEPTH_TAKEN_AS_MET} * depth) return light_behind_the_glass(there.xy, way, met, depth);
            hidden_from = met;
            past_the_edge = there.z - 0.5 * behind;
        }}
        // Behind another thing, farther than the one whose edge it went behind, it met it while hidden.
        if (is_behind && held > past_the_edge) {{
            float met = where_it_goes_behind(from, way, past_the_edge, hidden_from, along, there, behind);
            return light_behind_the_glass(there.xy, way, met, depth);
        }}
        was_behind = is_behind;
        before = along;
    }}
    // Farther glass lights the picture there and is nowhere in its depth, as a video behind the
    // scene is, which is not the scene's light.
    bool is_the_scenes = depth_behind_the_glass(last_seen) > 0.0 || video_behind_the_glass(last_seen) <= 0.0;
    return is_the_scenes ? light_behind_the_glass(last_seen, way, before, depth) : dome_through_the_glass(way);
}}

// How far the ray from the eye, `toward` it, runs inside glass `thickness` thick and `curvature`
// curved where it meets it at `n`, the way it runs there, `inside`, and the way the far side faces
// where it leaves, `out_of`. The far side is part of a ball as curved as the near one, facing the
// other way, `thickness` behind it: the same ball where the glass is one.
float across_the_glass(float3 n, float3 toward, float thickness, float curvature, float ior,
                       out float3 inside, out float3 out_of) {{
    inside = refract(-toward, n, 1.0 / ior);
    float cosine = max(-dot(inside, n), 1e-3);
    float curved = min(curvature, 2.0 / thickness);
    float crossed = thickness * lerp(1.0 / cosine, cosine, 0.5 * curved * thickness);
    out_of = normalize(curved * (inside * crossed + n * thickness) - n);
    return crossed;
}}

// What the far side of glass `thickness` thick holds where light leaves by it, `at`, having run
// `crossed` inside: the light it sends the way that light came, beside the share of it letting none
// through, and in `found` how surely it is the one that is there, 0 where none is drawn. Rough glass
// scatters what is seen of it by half of what both its sides scatter.
float4 far_side_of_the_glass(float3 at, float crossed, float thickness, out float found) {{
    found = 0.0;
    float3 seen = on_the_picture(at);
    if (seen.z <= 0.0 || any(seen.xy < 0.0) || any(seen.xy > 1.0)) return float4(0.0, 0.0, 0.0, 0.0);
    uint width, height;
    {FAR_SIDES_NEARNESS_BINDING}.GetDimensions(width, height);
    int2 pixel = min(int2(seen.xy * float2(float(width), float(height))), int2(int(width) - 1, int(height) - 1));
    float held = depth_at_a_nearness({FAR_SIDES_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
    if (held <= 0.0) return float4(0.0, 0.0, 0.0, 0.0);
    found = saturate(2.0 - 2.0 * abs(held - seen.z) / ({_FAR_SIDE_FOUND_WITHIN} * thickness));
    float away = (view.flags & FLAG_ORTHOGRAPHIC) != 0u ? 1.0 : seen.z;
    float2 per_unit = 0.5 * float2(length(view.clip_column_0.xyz), length(view.clip_column_1.xyz)) / away;
    float2 widest = 0.5 * glass_scatter * crossed * per_unit;
    if (widest.y * float(height) < 0.75) return {FAR_SIDES_BINDING}.SampleLevel(seen.xy, 0.0) * found;
    float4 sum = float4(0.0, 0.0, 0.0, 0.0);
    for (uint tap = 0u; tap < {_FAR_SIDE_TAPS}u; ++tap) {{
        float out_to = sqrt((float(tap) + 0.5) / {_FAR_SIDE_TAPS}.0);
        float angle = float(tap) * 2.39996323 + glass_turn;
        sum += {FAR_SIDES_BINDING}.SampleLevel(saturate(seen.xy + float2(cos(angle), sin(angle)) * out_to * widest), 0.0);
    }}
    return sum * (found / {_FAR_SIDE_TAPS}.0);
}}

// The way light the far side keeps in the glass goes on once its near side lets it out, after it runs
// `crossed` from the far side at `left_at`, `kept_in` its way there, and where it is let out,
// `let_out_at`. The near side is part of a ball `curvature` curved facing `n` at `met_at`. Light the
// near side keeps in too goes on as it runs inside.
float3 let_out_of_the_near_side(float3 met_at, float3 n, float3 left_at, float3 kept_in, float crossed,
                                float thickness, float curvature, float ior, out float3 let_out_at) {{
    let_out_at = left_at + kept_in * crossed;
    float3 faces = normalize(n + min(curvature, 2.0 / thickness) * (let_out_at - met_at));
    float3 way = refract(kept_in, -faces, ior);
    return dot(way, way) > 0.0 ? way : kept_in;
}}

// The light passing through the glass to the eye at the fragment, before its tint and the share
// its near side lets in. A shell too thin to bend light, `ior` 1, shows its far side straight behind,
// whose own color, `shell`, what comes through both is tinted by once more.
float3 light_through_the_glass(VertexToFragment fragment, float ior, float3 shell) {{
    float3 toward = towards_the_eye(fragment);
    float2 here = on_the_picture(fragment.world_position).xy;
    float thickness = glass_thickness(fragment);
    if (thickness <= 0.0 || ior <= 1.0) {{
        float held = depth_behind_the_glass(here);
        float apart = held > 0.0 ? max(held - fragment.camera_depth, 0.0) : 0.0;
        float3 straight_behind = light_behind_the_glass(here, -toward, apart, fragment.camera_depth);
        if (thickness <= 0.0) return straight_behind;
        float3 faces = normalize(fragment.world_normal);
        float3 as_it_came, faces_away;
        float across = across_the_glass(dot(faces, toward) < 0.0 ? -faces : faces, toward, thickness, glass_curvature,
                                        1.0, as_it_came, faces_away);
        float found;
        float4 far_shell = far_side_of_the_glass(fragment.world_position - toward * across, across, thickness, found);
        return far_shell.rgb + (1.0 - far_shell.a) * lerp(float3(1.0, 1.0, 1.0), shell, found) * straight_behind;
    }}
    float3 n = normalize(fragment.world_normal);
    n = dot(n, toward) < 0.0 ? -n : n;
    float3 inside, out_of;
    float crossed = across_the_glass(n, toward, thickness, glass_curvature, ior, inside, out_of);
    float3 left_at = fragment.world_position + inside * crossed;
    float far_side_found;
    float4 far_side = far_side_of_the_glass(left_at, crossed, thickness, far_side_found);
    if (far_side.a >= 0.999) return far_side.rgb;
    float leaving = saturate(dot(inside, out_of));
    float3 kept_in = reflect(inside, -out_of);
    float reflected = clear_fresnel(leaving, ior);
    float3 let_out_at;
    float3 let_out = let_out_of_the_near_side(fragment.world_position, n, left_at, kept_in, crossed, thickness,
                                              glass_curvature, ior, let_out_at);
    // Only where the far side keeps in much of the light is what it meets worth looking for.
    float looked_for = smoothstep(0.05, 0.2, reflected);
    float3 kept = float3(0.0, 0.0, 0.0);
    if (looked_for < 1.0) kept += (1.0 - looked_for) * dome_through_the_glass(let_out);
    if (looked_for > 0.0) kept += looked_for * light_met_behind_the_glass(let_out_at, let_out, fragment.camera_depth);
    float3 light = reflected * kept;
    if (reflected < 1.0) {{
        light += (1.0 - reflected)
               * light_met_behind_the_glass(left_at, refract(inside, -out_of, ior), fragment.camera_depth);
    }}
    return far_side.rgb + (1.0 - far_side.a) * light;
}}

// What the fragment draws, light premultiplied by its coverage in alpha: `reflected`, the light
// the surface itself sends, with `let_through` of the light behind it. Laid over it as a sheet,
// `sheet` its coverage, in front of a camera card's or background's video. The light is bent by
// `ior` and scattered by `roughness`: one of GGX's facets, leaning by about its alpha, turns light
// going out of glass of index `scattering_ior` by one less than that, and the two sides do so apart.
float4 glass_shows(VertexToFragment fragment, float3 reflected, float sheet, float3 let_through, float3 tint,
                   float3 shell, float ior, float roughness, float scattering_ior) {{
    glass_roughness = saturate(roughness);
    glass_scatter = 2.0 * 1.41421356 * abs(scattering_ior - 1.0) * glass_roughness * glass_roughness;
    float2 pixel = fragment.clip_position.xy;
    glass_turn = 6.2831853 * frac(52.9829189 * frac(dot(floor(pixel), float2(0.06711056, 0.00583715))));
    float video = {BEHIND_THE_GLASS_VIDEO_BINDING}.Load(int3(int2(fragment.clip_position.xy), 0)).r;
    float4 solid = float4(reflected + let_through * tint * light_through_the_glass(fragment, ior, shell), 1.0);
    return lerp(solid, float4(reflected, sheet), saturate(video));
}}
"""

#: The copy of the picture's light the glass reads, and of how much of it is video.
_COPIED_BINDING = "light_so_far"
_COPIED_SHOWN_BINDING = "shown_so_far"
_COPY_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {_COPIED_BINDING};
[[vk::binding(1, 0)]] Sampler2D {_COPIED_SHOWN_BINDING};
struct Copied {{
    float4 light : SV_Target0;
    float4 shown_as_it_arrives : SV_Target1;
}};
Copied main(float4 position : SV_Position) {{
    int3 at = int3(int2(position.xy), 0);
    Copied copied;
    copied.light = {_COPIED_BINDING}.Load(at);
    copied.shown_as_it_arrives = {_COPIED_SHOWN_BINDING}.Load(at);
    return copied;
}}
"""


class _GlassOf(NamedTuple):
    """How one of MaterialX's surface nodes says it is glass, in the Slang its implementation's
    arguments, `{name}` each, make."""

    #: Whether the fragment lets light through as glass, rather than being laid over what is behind.
    lets_light_through: str
    #: What tints the light passing through past what the surface itself lets through.
    tint: str
    #: What the far side of a thin shell of it tints that light by once more.
    shell: str
    #: The index of refraction the light is bent by, 1 where it is not bent.
    ior: str
    #: The index of refraction a rough surface scatters the light by, bent or not.
    scattering_ior: str = "{ior}"


#: A Preview Surface tints the light passing through it by its base color, which MaterialX's
#: `gltf_pbr` has already done, and a glTF surface bounding no volume is a thin sheet.
_GLASS_OF = {
    "IMP_UsdPreviewSurface_surfaceshader": _GlassOf(
        "{opacityMode} == 0 && {opacityThreshold} <= 0.0", "{diffuseColor_untinted} * surface_tint",
        "float3(1.0, 1.0, 1.0)", "{ior}"
    ),
    "IMPL_gltf_pbr_surfaceshader": _GlassOf(
        "{transmission} > 0.0", "float3(1.0, 1.0, 1.0)", "{base_color_untinted} * surface_tint",
        "({thickness} > 0.0 ? {ior} : 1.0)"
    ),
}

_SURFACE_NAMES = "|".join(_GLASS_OF)
_SURFACE_CALL = re.compile(rf"({_SURFACE_NAMES})\(([^;]*)\);")
_SURFACE_PARAMETERS = re.compile(rf"void (?:{_SURFACE_NAMES})\(([^)]*)\)")
_COVERAGE_LAID_OVER = re.compile(r"    out1 = float4\((\w+)\.color, outAlpha\);\n")
_DROPS = "    discard_what_is_not_drawn(fragment);\n"


def hides_its_depth(row: "dict[str, Any]") -> bool:
    """Whether the see-through meshes of `row`, a Preview Surface as
    `DrawingTextures.preview_surface_materials` names it, copies included, are glass the depth pass draws in place
    of what is behind it. One of opacity mode `presence` bends no light, so it is not. Glass whose
    transmission a texture says may be, wherever the texture lets little enough light through."""
    shows_through = row["see_through"] or any(copies_show_through for *_, copies_show_through in row["copied"])
    if not shows_through or row["opacity_mode"] != "transparent":
        return False
    if row["opacity"] is None:
        return row["glass"]
    return row["opacity"] >= DRAWN_AT_ITS_DEPTH


def showing_what_is_behind_it(source: str) -> str:
    """`source`, the Scene Render fragment stage of a see-through surface declaring
    `GLASS_SLANG`, drawing what `glass_shows` where the surface lets light through it as
    glass, and laid over what is behind it as before where it does not. Raises
    `MaterialXShaderNotGenerated` where the generator wrote its entry point otherwise than this
    expects."""
    declared, entered = _SURFACE_PARAMETERS.search(source), source.rfind("float4 main(VertexToFragment fragment)")
    called = _SURFACE_CALL.search(source, max(entered, 0))
    if entered < 0 or declared is None or called is None:
        raise MaterialXShaderNotGenerated("the generated shader's entry point does not shade one surface")
    names = [parameter.split()[-1] for parameter in declared.group(1).split(",")]
    given = dict(zip(names, (argument.strip() for argument in called.group(2).split(","))))
    laid_over = _COVERAGE_LAID_OVER.search(source, called.end())
    if laid_over is None or source.count(_DROPS, entered) != 1:
        raise MaterialXShaderNotGenerated("the generated shader lays its surface over what is behind it otherwise")
    surface = laid_over.group(1)
    says = _GLASS_OF[called.group(1)]
    lets_light_through, tint, shell, ior, scattering_ior = (said.format_map(given) for said in says)
    source = (
        source[: laid_over.end()]
        + f"    if ({lets_light_through})\n"
        + f"        out1 = glass_shows(fragment, {surface}.color, outAlpha, saturate({surface}.transparency), "
        + f"{tint}, {shell}, {ior}, {given['roughness']}, {scattering_ior});\n"
        + source[laid_over.end() :]
    )
    curvature = (
        "    glass_curvature = curvature_of(ddx(fragment.world_position), ddy(fragment.world_position), "
        "ddx(normalize(fragment.world_normal)), ddy(normalize(fragment.world_normal)));\n"
    )
    dropped = source.index(_DROPS, entered)
    return source[:dropped] + curvature + source[dropped:]


class LightBehindTheGlass:
    """The kernel copying the picture's light for the glass drawn over it, asked for with the
    first glass a Scene Render draws."""

    def __init__(self) -> None:
        self._request: Any = None

    def ready(self, gpu: Any) -> bool:
        """Whether the kernel is built, asking for it the first time. Raises `RuntimeError` where
        the engine refused it."""
        if self._request is None:
            self._request = gpu.request_graphics_kernel(
                color_attachment_formats=[HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT],
                vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=_COPY_SLANG,
                label="scene-render-behind-the-glass",
            )
        if self._request.state == "refused":
            raise RuntimeError(self._request.refusal)
        return self._request.state == "ready"

    @staticmethod
    def bindings(targets: Any, nearness: Any) -> "dict[str, Any]":
        """What a see-through surface reads what is behind it through: the light and the video
        in `targets`, at the depths `nearness` holds."""
        return {
            BEHIND_THE_GLASS_BINDING: targets[BEHIND_THE_GLASS],
            BEHIND_THE_GLASS_NEARNESS_BINDING: nearness,
            BEHIND_THE_GLASS_VIDEO_BINDING: targets[SHOWN_BEHIND_THE_GLASS],
        }

    def copied(self, targets: Any, extent: Any) -> FramePass:
        """The pass copying `targets`' light, as drawn so far, for the glass drawn next."""
        return FramePass(
            LIGHT_BEHIND_THE_GLASS_PASS,
            self._request.kernel(),
            {
                "bindings": {_COPIED_BINDING: targets[HDR_COLOR], _COPIED_SHOWN_BINDING: targets[SHOWN_AS_IT_ARRIVES]},
                "color_targets": [targets[BEHIND_THE_GLASS], targets[SHOWN_BEHIND_THE_GLASS]],
                "extent": extent,
                "vertex_count": 3,
            },
        )


def copies_before(glass: "list[bool]", copies: int = MOST_COPIES_BEHIND_THE_GLASS) -> "list[bool]":
    """Whether each of the see-through draws, farthest first, takes a new copy of the light behind
    it: `copies` over those that are `glass`, or one each where they are fewer, shared evenly
    between them."""
    shared = sum(glass)
    copies = min(copies, shared)
    starts = {-(-shared * copy // copies) for copy in range(copies)}
    seen, taken = 0, []
    for is_one in glass:
        taken.append(is_one and seen in starts)
        seen += is_one
    return taken
