# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang that finds the light the scene's surfaces bounce onto a pixel with rays, whether the
picture shows those surfaces or not.

From every other pixel each way one ray a frame leaves its surface, the more of them the straighter
they leave it, so what they find is on average the light the surface scatters. The 64 pixels of an
8x8 block share the hemisphere out between them, turned the same for all by the frame, and the
averages after it run over as many, so little noise is left to average over the frames.

Where a ray meets a surface the picture shows, that surface sends the light the frame before shows
of it, which holds what bounced onto it by then. Where it meets one the picture does not show, one
of the scene's lights is picked by what each sends that point, the dome among them, and a second ray
finds whether it arrives there. What meets nothing leaves its share of the hemisphere to the dome, and
brings back how much more or less the dome's image sends from there than over the whole hemisphere, so
a window lights a room with the sky it shows.
"""

from __future__ import annotations

from .scene_render_bounce import (
    BOUNCE_NEARNESS_BINDING,
    BOUNCE_NORMALS_BINDING,
    BRIGHTEST_BOUNCED,
    BRIGHTEST_GLOW,
    GLOWING_OBJECTS_READ_SLANG,
    ORDER_IN_ITS_BLOCK_SLANG,
    bounce_shared_slang,
)
from .scene_render_frame_passes import HDR_BRIGHTEST
from .scene_render_lights_at_hand import LIGHTS_AT_HAND_BINDING
from .scene_render_occlusion import SPECULAR_OCCLUSION_SLANG
from .scene_render_reflections import ROUGHNESS_FADED_BY, ROUGHNESS_FADING_FROM
from .scene_render_what_rays_meet import (
    RAYS_BROUGHT_BACK_BINDING,
    RAYS_MET_BINDING,
    RAYS_NEARNESS_BINDING,
    RAYS_NORMALS_BINDING,
    SURFACE_OF_A_PIXEL_SLANG,
    WHAT_RAYS_MEET_SLANG,
    light_rays_slang,
    of_the_push_constants,
    rays_slang,
)

#: The surface each traced pixel stands for and the ray that leaves it, the same in every pass.
_RAY_OF_A_PIXEL_SLANG = SURFACE_OF_A_PIXEL_SLANG + ORDER_IN_ITS_BLOCK_SLANG + """
// The way out of a surface facing `n` that the pixel traced takes this frame, each way as likely as
// its cosine with `n`: the 64 of a block lie on Hammersley's points, all shifted alike by the frame.
float3 way_out(uint2 traced, float3 n) {
    uint order = order_in_its_block(traced);
    float2 at = float2((float(order) + 0.5) / 64.0, float(reversebits(order) >> 26u) / 64.0);
    at = frac(at + frame * float2(0.7548776662466927, 0.5698402909980532));
    float across = sqrt(at.x);
    float around = 6.28318530717959 * at.y;
    // A frame about `n` without a seam but at one pole (Duff et al., "Building an Orthonormal Basis,
    // Revisited", 2017).
    float side = n.z >= 0.0 ? 1.0 : -1.0;
    float a = -1.0 / (side + n.z);
    float b = n.x * n.y * a;
    float3 t1 = float3(1.0 + side * n.x * n.x * a, side * b, -side * n.x);
    float3 t2 = float3(b, side + n.y * n.y * a, -n.y);
    return normalize(t1 * (across * cos(around)) + t2 * (across * sin(around)) + n * sqrt(max(1.0 - at.x, 1e-4)));
}
"""

#: The ray that leaves the surface each traced pixel stands for.
_LEAVES_SLANG = of_the_push_constants(_RAY_OF_A_PIXEL_SLANG) + """
static const float RAYS_START_AT = 0.0;

bool leaves(int2 traced, int2 pixel, float depth, float4 normal_and_roughness, out float3 from, out float3 way) {
    float3 n = normalize(normal_and_roughness.xyz);
    // Off the surface, so it does not meet itself.
    from = point_at(pixel, depth) + n * depth * 7e-4;
    way = way_out(uint2(traced), n);
    return true;
}
"""
#: Traces each pixel's ray to the first surface it meets.
BOUNCE_RAYS_SLANG = rays_slang(_LEAVES_SLANG)
#: Traces the ray from what each pixel's met to the light picked there.
BOUNCE_LIGHT_RAYS_SLANG = light_rays_slang(_LEAVES_SLANG)

#: Finds the light what each pixel's ray met sends back along it, and the way to the light it is of.
BOUNCE_MET_FRAGMENT_SLANG = (
    WHAT_RAYS_MEET_SLANG
    + _RAY_OF_A_PIXEL_SLANG.replace(SURFACE_OF_A_PIXEL_SLANG, "")
    + f"""
struct Met {{
    float4 way : SV_Target0;
    float4 sent : SV_Target1;
}};

// The most light a point of a surface with `surface_alpha` among the normals sends.
float brightest_sent(float surface_alpha) {{
    if (is_lit_for(surface_alpha) || is_told_apart(surface_alpha)) return 0.0;
    return min(glows(surface_alpha) ? most_sent * {BRIGHTEST_GLOW / BRIGHTEST_BOUNCED!r} : most_sent, {HDR_BRIGHTEST!r});
}}

// Whether the picture shows the point `q` of a surface facing `n`, and the light it then sends, as the
// frame before shows it.
bool light_the_picture_shows(float3 q, float3 n, out float3 light) {{
    light = float3(0.0, 0.0, 0.0);
    float2 at;
    if (!the_picture_shows(q, n, at)) return false;
    float most = brightest_sent({RAYS_NORMALS_BINDING}.Load(int3(int2(at * picture_size), 0)).w);
    if (most <= 0.0) return true;
    // Beside a surface that sends none, the light seen is partly that surface's.
    float4 beside = {RAYS_NORMALS_BINDING}.GatherAlpha(at);
    for (int corner = 0; corner < 4; corner++) {{
        if (brightest_sent(beside[corner]) <= 0.0) return false;
    }}
    if (!light_the_frame_before(q, light)) return false;
    light = no_brighter_than(light, most);
    return true;
}}

Met main(float4 position : SV_Position) {{
    Met result;
    result.way = float4(0.0, 0.0, 0.0, 0.0);
    result.sent = float4(0.0, 0.0, 0.0, 1.0);
    int2 traced = int2(position.xy);
    float4 met = {RAYS_MET_BINDING}.Load(int3(traced, 0));
    if (met.x < 0.0) return result;
    int2 pixel = stands_for(traced);
    float depth = depth_of({RAYS_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
    float3 leaves = normalize({RAYS_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    float3 along = way_out(uint2(traced), leaves);
    if (met.x == 0.0) {{
        // The surface takes its share of the sky as if it saw all of it alike: what the sky sends from
        // where it is seen, more or less than that, before the dome's color and intensity.
        if (any(from_the_domes_images.rgb > 0.0)) result.sent.rgb = image_seen_along(along) - image_over(leaves);
        return result;
    }}
    result.sent.a = 0.0;
    float3 p = point_at(pixel, depth) + leaves * depth * 7e-4 + along * met.x;
    // A thirty-second of an image across: its color around the point met, without its grain.
    SurfaceMet surface = surface_met(met, along, 1.0 / 32.0);
    float3 glow = surface.glow;
    // One whose light is worked out from the object itself, which the bounce adds apart, sends none,
    // nor does one a rect or disk light stands in for, which lights the scene for all its sides.
    if (any(glow > 0.0) && (surface.told_apart || a_light_stands_in_for(p))) return result;
    float3 light;
    if (light_the_picture_shows(p, surface.n, light)) {{
        result.sent.rgb = light;
        return result;
    }}
    if (any(glow > 0.0)) {{
        result.sent.rgb = no_brighter_than(glow, most_sent * {BRIGHTEST_GLOW / BRIGHTEST_BOUNCED!r});
        return result;
    }}
    PickedLight picked = a_light_of(p, surface.n, uint2(traced), result.way.xyz);
    result.sent.rgb = no_brighter_than(surface.color * picked.color * picked.weight, most_sent);
    return result;
}}
"""
)

#: The light the surfaces met sent back over the frames so far, and what the rays meeting nothing
#: brought, with their share, in two textures, since a kernel draws into four at the most: in the first
#: the light and the red of the sky's, in the second the sky's green and blue, the depth of the surface
#: they were found for, and twice how many frames they are of with that share added.
BOUNCE_SO_FAR_BINDINGS = ("bounce_so_far", "bounce_sky_and_frames_so_far")
BOUNCE_MOTION_BINDING = "bounce_motion"
#: The most frames the light is averaged over: few, as a lamp may move and a video light a room.
MOST_FRAMES_AVERAGED = 8
#: The same of where the sky is seen, which no lamp changes, nor the dome's own brightness: more, as few of
#: the rays find a small window, but not so many that the shade under what moves trails behind it.
MOST_FRAMES_OF_THE_SKY = 16

#: The share of its hemisphere a surface leaves to the dome from which on it is less and less lit by
#: where it sees the sky, and takes it as if it saw all of it.
SEES_MOST_OF_THE_SKY = 0.9

#: The bounced light a rough surface reflects to the eye.
BOUNCE_REFLECTED_SLANG = f"""
{SPECULAR_OCCLUSION_SLANG}
// What hides the dome from a rough surface's reflection, all but the share `sky` of it, sends the
// reflection the `light` it bounces onto the surface, as much from every way. A smooth surface shows
// what its own rays meet instead.
float3 bounce_reflected(float3 light, float sky, float n_dot_v, float roughness) {{
    float hidden = 1.0 - specular_occlusion(n_dot_v, sky, roughness * roughness);
    return max(light, 0.0) * min(hidden / max(1.0 - sky, 1e-3), 1.0)
         * smoothstep({ROUGHNESS_FADING_FROM}, {ROUGHNESS_FADED_BY}, roughness);
}}
"""

#: Averages what the rays bring back this frame into what those of the frames before did for the same
#: surface, and adds the light of the glowing objects, as the scan of the picture does.
BOUNCE_OVER_THE_FRAMES_FRAGMENT_SLANG = (
    bounce_shared_slang()
    + f"""
[[vk::binding(3, 0)]] Sampler2D {RAYS_BROUGHT_BACK_BINDING};
[[vk::binding(5, 0)]] Sampler2D {BOUNCE_MOTION_BINDING};
[[vk::binding(6, 0)]] Sampler2D {BOUNCE_SO_FAR_BINDINGS[0]};
[[vk::binding(7, 0)]] Sampler2D {BOUNCE_SO_FAR_BINDINGS[1]};
[[vk::binding(8, 0)]] cbuffer {LIGHTS_AT_HAND_BINDING} {{
    float4 from_the_domes_images;
}};
{GLOWING_OBJECTS_READ_SLANG}
{ORDER_IN_ITS_BLOCK_SLANG}
{BOUNCE_REFLECTED_SLANG}
struct OverTheFrames {{
    float4 bounced : SV_Target0;
    float4 shine : SV_Target1;
    float4 so_far : SV_Target2;
    float4 sky_and_frames_so_far : SV_Target3;
}};

OverTheFrames main(float4 position : SV_Position) {{
    OverTheFrames found;
    found.bounced = float4(0.0, 0.0, 0.0, 1.0);
    found.so_far = float4(0.0, 0.0, 0.0, 0.0);
    found.shine = float4(0.0, 0.0, 0.0, 1.0);
    found.sky_and_frames_so_far = float4(0.0, 0.0, 0.0, 0.0);
    int2 at_half = int2(position.xy);
    int2 pixel = stands_for(at_half);
    float nearness_here = {BOUNCE_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness_here <= 0.0) return found;
    float depth = depth_of(nearness_here);
    float3 p = point_at(float2(pixel), depth);
    float4 normal_and_roughness = {BOUNCE_NORMALS_BINDING}.Load(int3(pixel, 0));
    float3 n = normalize(normal_and_roughness.xyz);

    uint width, height;
    {RAYS_BROUGHT_BACK_BINDING}.GetDimensions(width, height);
    int2 size = int2(int(width), int(height));
    int each_way = 2 * pixels_each_way();
    float2 from = float2(at_half) - {BOUNCE_MOTION_BINDING}.Load(int3(min(at_half * each_way, int2(picture_size) - 1), 0)).xy / float(each_way);
    int2 first = int2(floor(from));
    float2 past = from - float2(first);
    // How far the surface's depth goes from one of these pixels to the next.
    float2 next = float2(depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(at_half + int2(1, 0)), 0)).r),
                         depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(at_half + int2(0, 1)), 0)).r));
    float2 last = float2(depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(max(at_half - int2(1, 0), 0)), 0)).r),
                         depth_of({BOUNCE_NEARNESS_BINDING}.Load(int3(stands_for(max(at_half - int2(0, 1), 0)), 0)).r));
    float2 steps = min(abs(next - depth), abs(last - depth));
    float allowed = 0.015 * depth + 2.0 * max(steps.x, steps.y);
    float3 so_far = float3(0.0, 0.0, 0.0);
    float4 sky_so_far = float4(0.0, 0.0, 0.0, 0.0);
    float frames = 0.0;
    float weights = 0.0;
    for (int corner = 0; corner < (direction_y.w > 0.5 ? 4 : 0); corner++) {{
        int2 across = int2(corner & 1, corner >> 1);
        int2 at = first + across;
        if (any(at < 0) || any(at >= size)) continue;
        float4 told = {BOUNCE_SO_FAR_BINDINGS[1]}.Load(int3(at, 0));
        if (told.w <= 0.0 || abs(told.z - depth) > allowed) continue;
        float frames_there = floor(0.5 * told.w);
        float2 share = lerp(1.0 - past, past, float2(across));
        float weight = share.x * share.y;
        float4 light_there = {BOUNCE_SO_FAR_BINDINGS[0]}.Load(int3(at, 0));
        so_far += light_there.rgb * weight;
        sky_so_far += float4(light_there.a, told.xy, told.w - 2.0 * frames_there) * weight;
        frames += frames_there * weight;
        weights += weight;
    }}
    if (weights > 0.05) {{
        so_far /= weights;
        sky_so_far /= weights;
        frames = min(round(frames / weights), {MOST_FRAMES_OF_THE_SKY - 1}.0);
    }} else {{
        frames = 0.0;
    }}
    float4 brought_back = {RAYS_BROUGHT_BACK_BINDING}.Load(int3(at_half, 0));
    bool met_nothing = brought_back.a > 0.99;
    float3 light = lerp(so_far, met_nothing ? float3(0.0, 0.0, 0.0) : brought_back.rgb,
                        1.0 / (min(frames, {MOST_FRAMES_AVERAGED - 1}.0) + 1.0));
    float4 sky = lerp(sky_so_far, met_nothing ? brought_back : float4(0.0, 0.0, 0.0, 0.0), 1.0 / (frames + 1.0));
    found.so_far = float4(light, sky.r);
    found.sky_and_frames_so_far = float4(sky.gb, depth, 2.0 * (frames + 1.0) + min(sky.a, 1.0));
    // A surface seeing the whole sky takes it smoothly as it is.
    float3 from_the_sky = from_the_domes_images.rgb * sky.rgb * (1.0 - smoothstep({SEES_MOST_OF_THE_SKY}, 1.0, sky.a));

    float3 v = direction.w > 0.5 ? normalize(origin.xyz - p) : -normalize(direction.xyz);
    float roughness = roughness_held(normal_and_roughness.w);
    float3 shine;
    float3 glow = light_of_the_glowing_objects(p, n, v, roughness, depth,
                                               order_in_its_block(uint2(at_half)), shine);
    found.bounced = float4(min(light + from_the_sky + glow, {HDR_BRIGHTEST!r}), sky.a);
    shine += bounce_reflected(light + from_the_sky, sky.a, dot(n, v), roughness);
    found.shine.rgb = min(shine, {HDR_BRIGHTEST!r});
    return found;
}}
"""
)
