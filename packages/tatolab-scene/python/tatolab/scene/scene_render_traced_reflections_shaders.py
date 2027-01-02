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

#: The roughness below which each pixel keeps a ray of its own where the others share theirs: a nearly
#: flat mirror shows thin things sharply, which the rays of a rougher surface blur anyway.
EACH_PIXEL_ITS_RAY_BELOW = 0.1

_LEAVES = f"""
// Whether the pixel traced at `traced` has a ray of its own, rather than a share of those around it.
bool has_its_ray(int2 traced, float roughness) {{
    return roughness < {EACH_PIXEL_ITS_RAY_BELOW} || all(traced % int(rays_apart) == 0);
}}
""" + """
bool leaves(int2 traced, int2 pixel, float depth, float4 normal_and_roughness, out float3 from, out float3 way) {
    float3 n = normalize(normal_and_roughness.xyz);
    float3 p = point_at(pixel, depth);
    from = p + n * depth * 7e-4;
    way = n;
    float roughness = roughness_held(normal_and_roughness.w);
    if (roughness >= THE_ROUGHNESS_FADED_BY || !has_its_ray(traced, roughness)) return false;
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

#: How many times as bright as the mean of the rays around it a shared ray is taken at most. A rough
#: surface's ray that alone meets a neon tube would show over its four pixels as a speck, elsewhere in
#: each picture; where the surface reflects the tube, more than one of them meets it.
MOST_OVER_THE_RAYS_AROUND = 3.0

#: Adds what the rays brought back where the march left some of the dome's light, from the pixels
#: traced around each on its surface where they are fewer than the picture's.
REFLECTIONS_FILLED_FRAGMENT_SLANG = f"""
[[vk::binding(0, 0)]] cbuffer {REFLECTIONS_RAYS_VIEW_BINDING} {{{RAYS_VIEW_FIELDS}}};
[[vk::binding(1, 0)]] Sampler2D {REFLECTIONS_MARCHED_BINDING};
[[vk::binding(2, 0)]] Sampler2D {RAYS_BROUGHT_BACK_BINDING};
[[vk::binding(3, 0)]] Sampler2D {RAYS_NEARNESS_BINDING};
[[vk::binding(4, 0)]] Sampler2D {RAYS_NORMALS_BINDING};
{SURFACE_ALPHA_SLANG}
{SURFACE_OF_A_PIXEL_SLANG}
// What the rays shared around `pixel` brought back to its surface, facing `n`: the light times its
// share, and the share, below 0 where there is none of them.
float4 shared_by(int2 pixel, float3 n) {{
    float nearness = {RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    int apart = int(rays_apart);
    int2 last = (int2(picture_size) - 1) / apart;
    float2 from = float2(pixel) / float(apart);
    int2 nearest = int2(round(from));
    float4 brought[9];
    float brightness[9];
    float weight[9];
    float weights = 0.0;
    float of_all = 0.0;
    for (int place = 0; place < 9; place++) {{
        int2 held = nearest + int2(place % 3, place / 3) - 1;
        int2 at = clamp(held, int2(0, 0), last) * apart;
        float4 normal_there = {RAYS_NORMALS_BINDING}.Load(int3(at, 0));
        float roughness_there = roughness_held(normal_there.w);
        float same_depth = saturate(1.0 - abs({RAYS_NEARNESS_BINDING}.Load(int3(at, 0)).r - nearness) / (0.02 * nearness));
        float facing = saturate(dot(normalize(normal_there.xyz), n));
        float2 off = float2(held) - from;
        weight[place] = exp(-0.5 * dot(off, off)) * same_depth * facing * facing;
        // One of a mirror shows too sharp a light for this surface, and is better than none.
        if (roughness_there < {EACH_PIXEL_ITS_RAY_BELOW}) weight[place] *= 0.05;
        // One the march had whole has no ray, nor has one off the picture or too rough for one.
        if (any(held != clamp(held, int2(0, 0), last)) || roughness_there >= {ROUGHNESS_FADED_BY}
            || {REFLECTIONS_MARCHED_BINDING}.Load(int3(at, 0)).a > 0.99) weight[place] = 0.0;
        brought[place] = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(at, 0));
        brightness[place] = dot(brought[place].rgb, float3(0.2126, 0.7152, 0.0722)) * brought[place].a;
        weights += weight[place];
        of_all += brightness[place] * weight[place];
    }}
    if (weights <= 0.0) return float4(0.0, 0.0, 0.0, -1.0);
    float4 found = float4(0.0, 0.0, 0.0, 0.0);
    for (int place = 0; place < 9; place++) {{
        float others = weights - weight[place];
        float around = others > 1e-4 ? (of_all - brightness[place] * weight[place]) / others : brightness[place];
        float kept = min(1.0, {MOST_OVER_THE_RAYS_AROUND} * around / max(brightness[place], 1e-6));
        found += float4(brought[place].rgb * brought[place].a * kept, brought[place].a) * weight[place];
    }}
    return found / weights;
}}

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int2 pixel = int2(position.xy);
    float4 marched = {REFLECTIONS_MARCHED_BINDING}.Load(int3(pixel, 0));
    float left = 1.0 - marched.a;
    if (left <= 0.01) return marched;
    float4 normal_and_roughness = {RAYS_NORMALS_BINDING}.Load(int3(pixel, 0));
    int each_way = int(pixels_each_way);
    float4 found = float4(0.0, 0.0, 0.0, 0.0);
    if (rays_apart > 1.5 && roughness_held(normal_and_roughness.w) >= {EACH_PIXEL_ITS_RAY_BELOW}) {{
        found = shared_by(pixel, normalize(normal_and_roughness.xyz));
        if (found.a < 0.0) return marched;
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
