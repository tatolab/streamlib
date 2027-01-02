# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang that finds with rays the rest of the scene a shiny surface reflects where the march across
the picture does not: what is outside the picture, hidden in it, or behind the eye.

Each pixel's ray leaves its surface the way its march did. Where it meets a surface the picture
shows, the light is what the frame before shows of it. Where it meets one the picture does not show,
all the scene's lights are added up there as though nothing were in their way, and a second ray to one
picked by what each sends finds whether that arrives: only a shadow is left to be averaged, by the
smoothing after it and the anti-aliasing. A ray that meets nothing leaves the dome's light.
"""

from __future__ import annotations

from .scene_render_frame_passes import HDR_BRIGHTEST, SURFACE_ALPHA_SLANG
from .scene_render_reflections import ROUGHNESS_FADED_BY, WAY_REFLECTED_SLANG
from .scene_render_what_rays_meet import (
    RAYS_BROUGHT_BACK_BINDING,
    RAYS_MET_BINDING,
    RAYS_NEARNESS_BINDING,
    RAYS_NORMALS_BINDING,
    RAYS_VIEW_FIELDS,
    SURFACE_OF_A_PIXEL_SLANG,
    WHAT_RAYS_MEET_SLANG,
    light_rays_slang,
    of_the_push_constants,
    rays_slang,
)

#: What the march across the picture found.
REFLECTIONS_MARCHED_BINDING = "reflections_marched"
#: The numbers the filling reads, as the rays do.
REFLECTIONS_RAYS_VIEW_BINDING = "reflections_rays_view"

_LEAVES = """
bool leaves(int2 traced, int2 pixel, float depth, float4 normal_and_roughness, out float3 from, out float3 way) {
    float3 n = normalize(normal_and_roughness.xyz);
    float3 p = point_at(pixel, depth);
    from = p + n * depth * 7e-4;
    way = n;
    float roughness = roughness_held(normal_and_roughness.w);
    if (roughness >= THE_ROUGHNESS_FADED_BY) return false;
    float3 v = ray_origin.w > 0.5 ? normalize(ray_origin.xyz - p) : -normalize(ray_direction.xyz);
    way = way_reflected(float2(pixel) + 0.5, n, v, roughness);
    return dot(way, n) > 0.0;
}
""".replace("THE_ROUGHNESS_FADED_BY", repr(ROUGHNESS_FADED_BY))

_LEAVES_SLANG = SURFACE_ALPHA_SLANG + of_the_push_constants(SURFACE_OF_A_PIXEL_SLANG + WAY_REFLECTED_SLANG + _LEAVES) + """
// A bump's reflected ray may dip into the flat surface it is drawn on, which is no reflection.
static const float RAYS_START_AT = 4e-3;
"""

#: Traces each pixel's ray where the march left it some of the dome's light.
REFLECTIONS_RAYS_SLANG = rays_slang(
    _LEAVES_SLANG,
    f"[[vk::binding(4, 0)]] Sampler2D {REFLECTIONS_MARCHED_BINDING};",
    f"{REFLECTIONS_MARCHED_BINDING}.Load(int3(pixel, 0)).a > 0.99",
)
#: Traces the ray from what each pixel's met to the light picked there.
REFLECTIONS_LIGHT_RAYS_SLANG = light_rays_slang(_LEAVES_SLANG)

#: Finds the light what each pixel's ray met sends back along it, and the way to one light it is of.
REFLECTIONS_MET_FRAGMENT_SLANG = (
    WHAT_RAYS_MEET_SLANG
    + WAY_REFLECTED_SLANG
    + _LEAVES
    + f"""
struct Met {{
    float4 way : SV_Target0;
    float4 sent : SV_Target1;
}};

Met main(float4 position : SV_Position) {{
    Met result;
    result.way = float4(0.0, 0.0, 0.0, 0.0);
    result.sent = float4(0.0, 0.0, 0.0, 0.0);
    int2 traced = int2(position.xy);
    if (!is_traced(traced)) return result;
    float4 met = {RAYS_MET_BINDING}.Load(int3(traced, 0));
    if (met.x <= 0.0) return result;
    result.sent.a = 1.0;
    int2 pixel = stands_for(traced);
    float depth = depth_of({RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
    float4 normal_and_roughness = {RAYS_NORMALS_BINDING}.Load(int3(pixel, 0));
    float3 from, along;
    leaves(traced, pixel, depth, normal_and_roughness, from, along);
    float3 p = from + along * met.x;
    // An image without the grain a rough surface's reflection would not show.
    SurfaceMet surface = surface_met(met, along, lerp(1.0 / 512.0, 1.0 / 32.0, saturate(roughness_held(normal_and_roughness.w) / 0.3)));
    // The light standing on a glowing surface is reflected by itself, but where the glow is an image.
    if (any(surface.glow > 0.0) && a_light_stands_on(p, surface.n) && !the_light_gives_way(p, surface.n, surface.material)) return result;
    float2 at;
    float3 light;
    if (the_picture_shows(p, surface.n, at) && light_the_frame_before(p, light)) {{
        // The haze from the eye to it is in that light, and stands for the haze from here to it.
        result.sent.rgb = min(light, {HDR_BRIGHTEST!r});
        return result;
    }}
    float left_by_the_air = exp(-min(haze_and_density.w * met.x, 80.0));
    if (any(surface.glow > 0.0)) {{
        result.sent.rgb = min(surface.glow * left_by_the_air, {HDR_BRIGHTEST!r});
        return result;
    }}
    PickedLight picked = a_light_of(p, surface.n, uint2(traced), result.way.xyz);
    // The air on the way sends light on every way alike. It is lit as what the ray met is: from about half of
    // all ways, so a point of it sends half of what a white surface there would.
    float3 sent_by_the_air = 0.5 * haze_and_density.rgb * (1.0 - left_by_the_air);
    result.sent.rgb = min((surface.color * left_by_the_air + sent_by_the_air) * picked.sent, {HDR_BRIGHTEST!r});
    return result;
}}
"""
)

#: The roughness below which a surface shows thin things sharply: a pixel without a ray goes on with what
#: crosses it there, where on a rougher surface it takes the rays beside it alike.
SHARP_BELOW = 0.1
#: How bright both rays on one side of a pixel are where a glowing line, as a neon tube, crosses it: as
#: bright as a white surface in full light, which little lit by the lamps is.
GLOWS_FROM = 1.0

#: Adds what the rays brought back where the march left some of the dome's light, from the pixels
#: traced around each on its surface where it has no ray of its own.
REFLECTIONS_FILLED_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] cbuffer {REFLECTIONS_RAYS_VIEW_BINDING} {{{RAYS_VIEW_FIELDS}}};
[[vk::binding(1, 0)]] Sampler2D {REFLECTIONS_MARCHED_BINDING};
[[vk::binding(2, 0)]] Sampler2D {RAYS_BROUGHT_BACK_BINDING};
[[vk::binding(3, 0)]] Sampler2D {RAYS_NEARNESS_BINDING};
[[vk::binding(4, 0)]] Sampler2D {RAYS_NORMALS_BINDING};
{SURFACE_ALPHA_SLANG}
{SURFACE_OF_A_PIXEL_SLANG}
// What the ray of the pixel `at` brought back to a surface `nearness` near, facing `n` and of `roughness`:
// the light times its share, and the share; and how much that counts there, 0 where it is another surface's.
float4 brought_from(int2 at, float nearness, float3 n, float roughness, out float weight) {{
    weight = 0.0;
    if (any(at < int2(0, 0)) || any(at >= int2(picture_size))) return float4(0.0, 0.0, 0.0, 0.0);
    float4 normal_there = {RAYS_NORMALS_BINDING}.Load(int3(at, 0));
    float roughness_there = roughness_held(normal_there.w);
    if (roughness_there >= {ROUGHNESS_FADED_BY}) return float4(0.0, 0.0, 0.0, 0.0);
    float same_depth = saturate(1.0 - abs({RAYS_NEARNESS_BINDING}.Load(int3(at, 0)).r - nearness) / (0.02 * nearness));
    float facing = saturate(dot(normalize(normal_there.xyz), n));
    weight = same_depth * facing * facing;
    // One of a mirror shows a rough surface too sharp a light, as one of it does a mirror too blurred
    // a one, and is better than none.
    if ((roughness_there < {SHARP_BELOW}) != (roughness < {SHARP_BELOW})) weight *= 0.05;
    // One whose march found all its light has no ray, and that light.
    float4 there = {REFLECTIONS_MARCHED_BINDING}.Load(int3(at, 0));
    if (there.a <= 0.99) there = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(traced_near(at), 0));
    there.rgb *= there.a;
    return there;
}}

// What the rays around `pixel` brought back to its rough surface, facing `n`, as `brought_from` tells it, its
// own among them where it `has_one`. They lie apart from those the smoothing after this takes up for the
// pixels beside it, so that half the rays show as little grain as a ray for each pixel does, for a blur of
// about 2.4 pixels instead of 1.7. The share is below 0 where too few are on its surface.
float4 brought_around(int2 pixel, float3 n, float roughness, bool has_one) {{
    float nearness = {RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float4 brought = float4(0.0, 0.0, 0.0, 0.0);
    float weights = 0.0;
    if (has_one) {{
        brought = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(traced_near(pixel), 0));
        brought.rgb *= brought.a;
        weights = 1.0;
    }}
    int2 step = has_one ? int2(3, 1) : int2(1, 2);
    for (int turn = 0; turn < 4; turn++) {{
        float weight;
        float4 there = brought_from(pixel + step, nearness, n, roughness, weight);
        brought += there * weight;
        weights += weight;
        step = int2(-step.y, step.x);
    }}
    if (weights < 0.5) return float4(0.0, 0.0, 0.0, -1.0);
    return brought / weights;
}}

// What the rays of the four pixels beside `pixel`, each of which has one where it has none, brought back to
// its surface, facing `n`, as `brought_from` tells it, the share below 0 where none is on its surface.
float4 brought_beside(int2 pixel, float3 n, float roughness) {{
    float nearness = {RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    // Left and right, then above and below.
    float4 brought[2] = {{ float4(0.0, 0.0, 0.0, 0.0), float4(0.0, 0.0, 0.0, 0.0) }};
    float weights[2] = {{ 0.0, 0.0 }};
    float least[2] = {{ 1e30, 1e30 }};
    float most[2] = {{ 0.0, 0.0 }};
    bool whole = true;
    for (int place = 0; place < 4; place++) {{
        int pair = place >> 1;
        int step = (place & 1) * 2 - 1;
        int2 at = pixel + (pair == 0 ? int2(step, 0) : int2(0, step));
        float weight;
        float4 there = brought_from(at, nearness, n, roughness, weight);
        float brightness = dot(there.rgb, float3(0.2126, 0.7152, 0.0722));
        least[pair] = min(least[pair], brightness);
        most[pair] = max(most[pair], brightness);
        whole = whole && weight > 0.5;
        brought[pair] += there * weight;
        weights[pair] += weight;
    }}
    if (weights[0] + weights[1] <= 0.0) return float4(0.0, 0.0, 0.0, -1.0);
    if (whole && roughness < {SHARP_BELOW}) {{
        // An edge or a line in what a mirror shows runs on between the two that are alike. Where either two
        // are, a line that glows crosses a darker ground.
        float2 apart = float2(most[0] - least[0], most[1] - least[1]);
        float2 share = apart.yx + 1e-3;
        float2 glow = float2(least[0], least[1]);
        if (glow.x > {GLOWS_FROM} && glow.x > most[1]) share = float2(1.0, 0.0);
        if (glow.y > {GLOWS_FROM} && glow.y > most[0]) share = float2(0.0, 1.0);
        brought[0] *= share.x;
        brought[1] *= share.y;
        weights[0] *= share.x;
        weights[1] *= share.y;
    }}
    return (brought[0] + brought[1]) / (weights[0] + weights[1]);
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float4 marched = {REFLECTIONS_MARCHED_BINDING}.Load(int3(pixel, 0));
    float left = 1.0 - marched.a;
    if (left <= 0.01) return marched;
    float4 normal_and_roughness = {RAYS_NORMALS_BINDING}.Load(int3(pixel, 0));
    int each_way = int(pixels_each_way);
    float4 found = float4(0.0, 0.0, 0.0, 0.0);
    if (checkered > 0.5) {{
        bool has_one = all(stands_for(traced_near(pixel)) == pixel);
        float roughness = roughness_held(normal_and_roughness.w);
        float3 n = normalize(normal_and_roughness.xyz);
        found.a = -1.0;
        if (roughness >= {SHARP_BELOW}) found = brought_around(pixel, n, roughness, has_one);
        if (found.a < 0.0 && has_one) {{
            found = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(traced_near(pixel), 0));
            found.rgb *= found.a;
        }} else if (found.a < 0.0) {{
            found = brought_beside(pixel, n, roughness);
            if (found.a < 0.0) return marched;
        }}
    }} else if (each_way == 1) {{
        found = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(pixel, 0));
        found.rgb *= found.a;
    }} else {{
        float nearness = {RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
        if (nearness <= 0.0) return marched;
        float3 n = normalize(normal_and_roughness.xyz);
        uint width, height;
        {RAYS_BROUGHT_BACK_BINDING}.GetDimensions(width, height);
        float2 from = float2(pixel) / float(each_way);
        int2 first = int2(floor(from));
        float2 past = from - float2(first);
        float weights = 0.0;
        for (int corner = 0; corner < 4; corner++) {{
            int2 across = int2(corner & 1, corner >> 1);
            int2 at = min(first + across, int2(int(width), int(height)) - 1);
            int2 there = stands_for(at);
            // One the march had whole has no ray.
            if ({REFLECTIONS_MARCHED_BINDING}.Load(int3(there, 0)).a > 0.99) continue;
            float same_depth = saturate(1.0 - abs({RAYS_NEARNESS_BINDING}.Load(int3(there, 0)).r - nearness) / (0.02 * nearness));
            float facing = saturate(dot(normalize({RAYS_NORMALS_BINDING}.Load(int3(there, 0)).xyz), n));
            float2 share = lerp(1.0 - past, past, float2(across));
            float weight = (share.x * share.y + 0.01) * same_depth * facing * facing;
            float4 brought_back = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(at, 0));
            found += float4(brought_back.rgb * brought_back.a, brought_back.a) * weight;
            weights += weight;
        }}
        if (weights <= 0.0) return marched;
        found /= weights;
    }}
    float4 both = float4(marched.rgb * marched.a, marched.a) + left * found;
    return both.a > 0.0 ? float4(both.rgb / both.a, both.a) : float4(0.0, 0.0, 0.0, 0.0);
}}
"""
