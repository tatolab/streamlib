# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang of Scene Render's haze: air that scatters the scene's lights towards the eye and dims what
is seen through it, alike everywhere and every way.

Each pixel's way through the air is walked at a few points a light, laid where that light is brightest
along it (Kulla and Fajardo, "Importance Sampling Techniques for Path Tracing in Participating Media",
2012): for a light in the scene evenly by the angle it sees the way under, for a distant one evenly by
the light the air takes. A point's light is what its light sends there, dimmed on the way from it, in
the shadow the shadow atlas holds. A light gets as many points as the share it could send of the haze's
light, so one far off or dim, as most are along any one way, costs one. Each pixel of four by four lays
its points between its neighbors', and laying the haze over the picture averages them, so a few points
do for sixteen times as many.
"""

from __future__ import annotations

from .scene_render_area_lights_reaching import AREA_LIGHTS_REACHING_SLANG
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_color_pass_bindings import AREA_LIGHT_TABLE_BINDING_NUMBER, ENVIRONMENT_FIRST_BINDING
from .scene_render_environment import IRRADIANCE_BINDING
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_shaders import SCENE_RENDER_SHADOW_READ_SLANG, SCENE_RENDER_SHARED_SLANG
from .scene_render_shadows import FIRST_TILE_AFTER_THE_LIGHTS, SHADOW_VIEWS_BINDING
from .scene_render_traced_shadow_shaders import FIRST_BINDING_PAST_THE_SURFACES
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG
from .scene_render_what_rays_meet import RAYS_VIEW_FIELDS, RAYS_VIEW_FORMAT, SURFACE_OF_A_PIXEL_SLANG

HAZE_BINDING = "haze_of_the_air"
HAZE_NEARNESS_BINDING = "haze_nearness"
#: The light the air sends towards the eye, with in alpha the nearness of the surface it ends at.
HAZE_SCATTERED_BINDING = "haze_scattered"

#: `rays_view`'s numbers, then the share of the light the air takes that it sends on, by color, and how
#: much of the light it takes in each unit of the scene's length, as the exponent of its falling off.
HAZE_FORMAT = RAYS_VIEW_FORMAT + "4f"

#: The most points a light's haze is found at along a pixel's way, and how many the lights share, each
#: getting one at least.
MOST_POINTS_A_LIGHT = 6
POINTS_SHARED = 24
#: The share of the light all could send that a light must reach to be looked at.
LEAST_SHARE_LOOKED_AT = 1e-4

_AIR_SLANG = (
    f"cbuffer {HAZE_BINDING} {{{RAYS_VIEW_FIELDS}    float4 sent_on_and_density;\n}};\n"
    + SURFACE_OF_A_PIXEL_SLANG
    + """
// The way from the eye, or in an orthographic picture from its plane, to what `pixel` shows, as far as
// the picture reaches where it shows nothing.
float3 way_through_the_air(int2 pixel, float nearness, out float3 from) {
    from = point_at(pixel, 0.0);
    return point_at(pixel, depth_of(max(nearness, 0.0))) - from;
}

// The share of the light the air leaves over `length`.
float left_by_the_air(float length) {
    return exp(-min(sent_on_and_density.w * length, 80.0));
}
"""
)

_FIRST = FIRST_BINDING_PAST_THE_SURFACES

#: What a light sends a point of the air, or a particle in it, and whether it reaches there: read after
#: the lights' records, the shadows and the area lights' faces.
LIGHT_IN_THE_AIR_SLANG = f"""
// Whether the light `light` at `light_position` reaches the point `p` of the air: one read of the shadow
// atlas, whose edges the points around it soften.
float reaches_the_air(uint light, float3 p, float3 light_position) {{
    float4 entry = texel_of({SHADOW_VIEWS_BINDING}, light);
    if (entry.x < 0.0) return 1.0;
    uint tile = tile_toward(entry, p, light_position);
    uint first = view.light_count + {FIRST_TILE_AFTER_THE_LIGHTS}u + tile * TEXELS_PER_SHADOW_TILE;
    float4 at = float4(p, 1.0);
    float w = dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 3u));
    if (w <= 0.0) return 1.0;
    float2 st = float2(dot(at, texel_of({SHADOW_VIEWS_BINDING}, first)), dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 1u)))
              / w * 0.5 + 0.5;
    if (any(st < 0.0) || any(st > 1.0)) return 1.0;
    float2 origin = float2(float(tile % SHADOW_ATLAS_TILES), float(tile / SHADOW_ATLAS_TILES)) * SHADOW_TILE_SIZE;
    float depth = dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 4u));
    return caster_at(false, int2(origin + st * (SHADOW_TILE_SIZE - 1.0))) >= depth ? 1.0 : 0.0;
}}

// The light `light` sends the point `p` of the air from all of itself, before its shadow and what the
// air takes: a light's intensity over the square of how far it is, or its radiance times the solid angle
// its face is seen under.
float3 sent_to_the_air<Records : LightRecords>(uint light, float4 kind_intensity_cone_size, float3 p) {{
    float4 center_and_softness = Records::texel(light, 2u);
    float3 to_the_light = center_and_softness.xyz - p;
    float distance_squared = max(dot(to_the_light, to_the_light), 1e-8);
    float3 l = to_the_light * rsqrt(distance_squared);
    if (shines_from_a_face(kind_intensity_cone_size)) {{
        lit_position = p;
        float3 radiance = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
        if (all(radiance <= 0.0)) return float3(0.0, 0.0, 0.0);
        float3 t1, t2;
        fitted_frame(l, l, t1, t2);
        // The form factor of a surface turned to it, which small and far is its solid angle over pi.
        return PI * radiance * light_off(face_seen<Records>(light, kind_intensity_cone_size.x > 2.5, p, t1, t2, l), SCATTERED);
    }}
    float radius = kind_intensity_cone_size.w;
    float3 radiance = Records::texel(light, 1u).rgb * kind_intensity_cone_size.y / max(distance_squared, radius * radius);
    if (kind_intensity_cone_size.z > -1.5) {{
        float fade = max((1.0 - kind_intensity_cone_size.z) * center_and_softness.w, 1e-4);
        radiance *= smoothstep(kind_intensity_cone_size.z, kind_intensity_cone_size.z + fade, dot(-l, Records::texel(light, 3u).xyz));
    }}
    return radiance;
}}
"""

#: Finds the light the air sends towards the eye along the way of each pixel traced.
HAZE_SCATTERED_FRAGMENT_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"[[vk::binding({_FIRST}, 0)]] {_AIR_SLANG}"
    + f"""
[[vk::binding({_FIRST + 1}, 0)]] Sampler2D {HAZE_NEARNESS_BINDING};
[[vk::binding({ENVIRONMENT_FIRST_BINDING + 1}, 0)]] SamplerCube {IRRADIANCE_BINDING};
{LIGHT_RECORDS_SLANG}
{SCENE_RENDER_SHADOW_READ_SLANG}
"""
    + AREA_LIGHT_FACES_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", str(AREA_LIGHT_TABLE_BINDING_NUMBER))
    + AREA_LIGHTS_REACHING_SLANG.replace(TRACED_SHADOWS_READ_SLANG, "")
    + LIGHT_IN_THE_AIR_SLANG
    + f"""
// About the most the air along `way` from `from`, `reach` long and leaving `left` of the light, could send back of
// the light `light`, by its brightest color: with nothing in its way, and as though it shone alike every way. 0 for
// one whose face the whole way is behind.
float most_haze_of<Records : LightRecords>(uint light, float3 from, float3 way, float reach, float left) {{
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    if (kind_intensity_cone_size.x > 3.5) return 0.0;
    float3 power = Records::texel(light, 1u).rgb * kind_intensity_cone_size.y;
    if (kind_intensity_cone_size.x < 0.5) return max(power.r, max(power.g, power.b)) * (1.0 - left);
    float3 center = Records::texel(light, 2u).xyz;
    float size = kind_intensity_cone_size.w;
    if (shines_from_a_face(kind_intensity_cone_size)) {{
        float3 facing = Records::texel(light, 3u).xyz;
        if (max(dot(from - center, facing), dot(from + way * reach - center, facing)) <= 0.0) return 0.0;
        // A rect's size is half the square root of its area, and a disk's its radius.
        power = face_radiance<Records>(light) * size * size * (kind_intensity_cone_size.x > 2.5 ? PI : 4.0);
    }}
    float nearest = dot(center - from, way);
    float apart = max(length(center - from - way * nearest), max(0.5 * size, 1e-4));
    float across = atan((reach - nearest) / apart) - atan(-nearest / apart);
    float left_of_it = left_by_the_air(clamp(nearest, 0.0, reach) + apart);
    return max(power.r, max(power.g, power.b)) * sent_on_and_density.w * across / apart * left_of_it;
}}

// How many points a light that could send `most` of the `all` the lights could is found at.
uint points_for(float most, float all) {{
    if (most <= all * {LEAST_SHARE_LOOKED_AT}) return 0u;
    return clamp(uint(ceil(most / all * {POINTS_SHARED}.0)), 1u, {MOST_POINTS_A_LIGHT}u);
}}

// What the air along `way` from `from`, `reach` long and leaving `left` of the light, sends back of the light `light`,
// at `points` points `offset` of the way from one to the next.
float3 haze_of<Records : LightRecords>(
    uint light, uint points, float3 from, float3 way, float reach, float left, float offset
) {{
    float3 sent = float3(0.0, 0.0, 0.0);
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    if (kind_intensity_cone_size.x > 3.5) return sent;
    float density = sent_on_and_density.w;
    float3 center = Records::texel(light, 2u).xyz;
    if (kind_intensity_cone_size.x < 0.5) {{
        for (uint point = 0u; point < points; point++) {{
            float share = (float(point) + offset) / float(points);
            float along = min(-log(1.0 - share * (1.0 - left)) / density, reach);
            sent += reaches_the_air(light, from + way * along, center);
        }}
        return Records::texel(light, 1u).rgb * kind_intensity_cone_size.y * sent * ((1.0 - left) / float(points));
    }}
    float nearest = dot(center - from, way);
    // No nearer than a part of its own size, short of which its light no longer grows.
    float apart = max(length(center - from - way * nearest), max(0.5 * kind_intensity_cone_size.w, 1e-4));
    float first = atan(-nearest / apart);
    float across = atan((reach - nearest) / apart) - first;
    for (uint point = 0u; point < points; point++) {{
        float past = apart * tan(first + across * (float(point) + offset) / float(points));
        float along = clamp(nearest + past, 0.0, reach);
        float3 p = from + way * along;
        float3 arrives = sent_to_the_air<Records>(light, kind_intensity_cone_size, p);
        if (all(arrives <= 0.0)) continue;
        sent += arrives * reaches_the_air(light, p, center) * left_by_the_air(along + length(center - p))
              * (apart * apart + past * past);
    }}
    return sent * (density * across / (apart * float(points)));
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 traced = int2(position.xy);
    int2 pixel = stands_for(traced);
    float nearness = {HAZE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float3 from;
    float3 way = way_through_the_air(pixel, nearness, from);
    float reach = max(length(way), 1e-6);
    way /= reach;
    float left = left_by_the_air(reach);
    // One of sixteen steps, each once in every four by four pixels.
    uint2 within = uint2(traced) & 3u;
    uint mixed = within.x ^ within.y;
    uint step = ((mixed & 1u) << 3u) | ((within.y & 1u) << 2u) | (mixed & 2u) | (within.y >> 1u);
    float offset = (float(step) + 0.5) / 16.0;
    find_the_live_lights();
    // A light's image is read blurred by how far the air is from it, not by how fast it passes.
    st_slopes = float4(0.0, 0.0, 0.0, 0.0);
    float most_sent = 0.0;
    for (uint light = 0u; light < min(view.light_count, MOST_LIGHTS_AT_HAND); light++) {{
        most_sent += most_haze_of<LightsAtHand>(light, from, way, reach, left);
    }}
    for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {{
        most_sent += most_haze_of<LightsInTheTexture>(light, from, way, reach, left);
    }}
    float3 sent = float3(0.0, 0.0, 0.0);
    for (uint light = 0u; light < min(view.light_count, MOST_LIGHTS_AT_HAND); light++) {{
        uint points = points_for(most_haze_of<LightsAtHand>(light, from, way, reach, left), most_sent);
        if (points == 0u) continue;
        sent += haze_of<LightsAtHand>(light, points, from, way, reach, left, frac(offset + 0.61803399 * float(light)));
    }}
    for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {{
        uint points = points_for(most_haze_of<LightsInTheTexture>(light, from, way, reach, left), most_sent);
        if (points == 0u) continue;
        sent += haze_of<LightsInTheTexture>(light, points, from, way, reach, left, frac(offset + 0.61803399 * float(light)));
    }}
    // Alike every way, over the whole sphere of ways.
    sent /= 4.0 * PI;
    float3 around = float3(0.0, 0.0, 0.0);
    if (any(from_the_domes_images.rgb > 0.0)) {{
        for (uint side = 0u; side < 6u; side++) {{
            float3 facing = float3(0.0, 0.0, 0.0);
            facing[side >> 1u] = (side & 1u) == 0u ? 1.0 : -1.0;
            around += {IRRADIANCE_BINDING}.SampleLevel(facing, 0.0).rgb / 6.0;
        }}
    }}
    sent += (from_every_way.rgb + from_the_domes_images.rgb * around) * (1.0 - left);
    return float4(clamp(sent * sent_on_and_density.rgb, 0.0, 60000.0), nearness);
}}
"""
)

#: Lays the haze over the picture, and over the camera cards' video in it.
HAZE_LAID_OVER_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] {_AIR_SLANG}
[[vk::binding(1, 0)]] Sampler2D {HAZE_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {HAZE_SCATTERED_BINDING};

// The light, the share shown as it arrives and the video's light, each blended over as light that covers
// as much of the pixel as the air takes.
struct Hazed {{
    float4 light : SV_Target0;
    float4 shown_as_it_arrives : SV_Target1;
    float4 video : SV_Target2;
}};

Hazed main(float4 position : SV_Position) {{
    int2 pixel = int2(position.xy);
    float nearness = {HAZE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float3 from;
    float taken = 1.0 - left_by_the_air(length(way_through_the_air(pixel, nearness, from)));
    uint width, height;
    {HAZE_SCATTERED_BINDING}.GetDimensions(width, height);
    int2 last = int2(int(width), int(height)) - 1;
    int2 first = pixel / int(pixels_each_way) - 1;
    float3 sent = float3(0.0, 0.0, 0.0);
    float weights = 0.0;
    // Any four by four hold every step once.
    for (int beside = 0; beside < 16; beside++) {{
        float4 there = {HAZE_SCATTERED_BINDING}.Load(int3(clamp(first + int2(beside & 3, beside >> 2), 0, last), 0));
        float apart = abs(there.a - nearness) / max(max(there.a, nearness), 1e-30);
        float weight = max(1.0 - 8.0 * apart, 1e-3);
        sent += there.rgb * weight;
        weights += weight;
    }}
    Hazed hazed;
    hazed.light = float4(sent / weights, taken);
    hazed.shown_as_it_arrives = float4(0.0, 0.0, 0.0, taken);
    hazed.video = float4(0.0, 0.0, 0.0, taken);
    return hazed;
}}
"""
