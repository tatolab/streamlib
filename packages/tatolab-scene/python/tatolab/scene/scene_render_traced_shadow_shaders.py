# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang that finds how much of the scene's rect and disk lights their shadows leave, with rays.

Each surface works out what every rect and disk light sends it from the light's whole face, so what
the rays find is only the share of that light which arrives. For each pixel two rays are picked, one
for the light the surface scatters and one for the light it mirrors: a light, more often the more of
that light it sends, and a point of its face. Whether a ray arrives, in the colors of the light it
was picked for, is on average the share of all of them that arrives. The frames before are averaged
in where the pixel's surface was, and what noise is left is averaged over the pixels around it on the
same surface, farther the fewer frames it has.
"""

from __future__ import annotations

from .materialx_shaders import AREA_LIGHTS_REACHING_SLANG
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_color_pass_bindings import (
    AREA_LIGHT_TABLE_BINDING_NUMBER,
    SHADOW_VIEWS_BINDING_NUMBER,
    TRACED_SHADOWS_BINDING_NUMBER,
)
from .scene_render_frame_passes import SURFACE_ALPHA_SLANG
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_shaders import SCENE_RENDER_SHARED_SLANG
from .scene_render_shadows import SHADOW_VIEWS_BINDING
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

#: What the passes read the picture's surfaces, their numbers, the rays and what was found through.
TRACED_VIEW_BINDING = "traced_view"
TRACED_NEARNESS_BINDING = "traced_nearness"
TRACED_NORMALS_BINDING = "traced_normals"
TRACED_SCENE_BINDING = "traced_scene"
TRACED_MOTION_BINDING = "traced_motion"
#: The way from the surface to the point of a light's face a ray goes to, nothing where no light
#: reaches it, and the light's color over that of all of them: for the light scattered, then mirrored.
RAY_BINDINGS = ("scattered_ray", "mirrored_ray")
COLOR_BINDINGS = ("scattered_color", "mirrored_color")
#: Which of the two rays arrive, in red and green.
ARRIVES_BINDING = "rays_arriving"
#: The shares found so far, of the light scattered and mirrored, each with a number of its own in
#: alpha: how many frames it is the average of, and the depth of the surface it was found for.
FOUND_BINDINGS = ("scattered_found", "mirrored_found")
FOUND_BEFORE_BINDINGS = ("scattered_found_before", "mirrored_found_before")

#: `float4 origin, origin_x, origin_y, direction, direction_x, direction_y; float2 picture_size;
#: float pixels_each_way; float frame; float near_reciprocal; float far_reciprocal; float
#: goes_on; float stays; float every_light;` and three floats unused, each its own field since a
#: `float3` would start a register of its own: where each pixel's ray from the eye starts and runs
#: to as the occlusion's passes read them; the picture's size and how many of its pixels each way
#: one of those traced stands for; the frame's number; the reciprocals of the near
#: and far depths; whether there is a frame before; whether nothing that shadows or shines moved
#: since; and whether every rect and disk light is traced.
TRACED_VIEW_FORMAT = "<36f"

#: How many frames a pixel's share is the average of, at most, while nothing moves and otherwise.
MOST_FRAMES_STILL = 64
MOST_FRAMES_MOVING = 16
#: How far apart the pixels each step of the smoothing reads lie.
SMOOTHING_STEPS = (1, 2, 4, 8)
#: The pixels each way one group of the dispatch traces.
RAYS_GROUP = 8

_VIEW_FIELDS = """
    float4 ray_origin;
    float4 ray_origin_x;
    float4 ray_origin_y;
    float4 ray_direction;
    float4 ray_direction_x;
    float4 ray_direction_y;
    float2 picture_size;
    float pixels_each_way;
    float frame;
    float near_reciprocal;
    float far_reciprocal;
    float goes_on;
    float stays;
    float every_light;
    float unused_1;
    float unused_2;
    float unused_3;
"""

_SURFACES_SLANG = f"""
// The pixel of the picture whose surface a pixel traced stands for.
int2 stands_for(int2 pixel) {{
    int each_way = int(pixels_each_way);
    return min(pixel * each_way + each_way / 2, int2(picture_size) - 1);
}}

int2 traced_size() {{
    return max(int2(picture_size) / int(pixels_each_way), 1);
}}

// The depth along the view a nearness stands for, as the depth and normals pass wrote it.
float depth_of(float nearness) {{
    return 1.0 / (nearness * (near_reciprocal - far_reciprocal) + far_reciprocal);
}}

float3 point_at(int2 pixel, float depth) {{
    float2 at = (float2(pixel) + 0.5) / picture_size * 2.0 - 1.0;
    float3 starts = ray_origin.xyz + at.x * ray_origin_x.xyz + at.y * ray_origin_y.xyz;
    float3 runs = ray_direction.xyz + at.x * ray_direction_x.xyz + at.y * ray_direction_y.xyz;
    return starts + depth * runs;
}}
"""


def _view_slang(binding: int) -> str:
    return f"[[vk::binding({binding}, 0)]] cbuffer {TRACED_VIEW_BINDING} {{{_VIEW_FIELDS}}};\n" + _SURFACES_SLANG


# Past every binding the surfaces' own Slang declares.
_FIRST_BINDING = TRACED_SHADOWS_BINDING_NUMBER + 2

#: Picks each pixel's two rays.
PICKS_FRAGMENT_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + _view_slang(_FIRST_BINDING)
    + f"""
[[vk::binding({_FIRST_BINDING + 1}, 0)]] Sampler2D {TRACED_NEARNESS_BINDING};
[[vk::binding({_FIRST_BINDING + 2}, 0)]] Sampler2D {TRACED_NORMALS_BINDING};
[[vk::binding({SHADOW_VIEWS_BINDING_NUMBER}, 0)]] Sampler2D {SHADOW_VIEWS_BINDING};
{LIGHT_RECORDS_SLANG}
{SURFACE_ALPHA_SLANG}
// The shares are of the light before its shadow.
float shadow_reaching(uint light, float3 world, float3 n, float3 towards_the_light, float3 light_position) {{
    return 1.0;
}}
"""
    + AREA_LIGHT_FACES_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", str(AREA_LIGHT_TABLE_BINDING_NUMBER))
    + AREA_LIGHTS_REACHING_SLANG.replace(TRACED_SHADOWS_READ_SLANG, "")
    + """
// Four numbers from 0 to 1 for the pixel this frame: each a sequence of the frames that fills the
// range evenly however many of them are averaged, started elsewhere for each pixel.
float4 numbers_of_this_frame(uint2 pixel) {
    uint3 mixed = uint3(pixel, pixel.x ^ 0x5bd1e995u) * 1664525u + 1013904223u;
    mixed.x += mixed.y * mixed.z;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed ^= mixed >> 16u;
    mixed.x += mixed.y * mixed.z;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    float4 starts = float4(float3(mixed >> 8u), float((mixed.x ^ mixed.z) >> 8u)) / 16777216.0;
    // The powers of the root of x^5 = x + 1 (Roberts, "The Unreasonable Effectiveness of
    // Quasirandom Sequences", 2018).
    return frac(starts + frame * float4(0.8566748838545029, 0.733891856627126, 0.6287067210378087, 0.5385972572236101));
}

// The lights met so far, one of them picked by its share of what they send.
struct PickedLight {
    float3 sent;
    float weight;
    float number;
    uint light;
    float3 color;
};

void meet(inout PickedLight picked, uint light, float3 sent) {
    // Every channel alike: by brightness, a red or blue light is picked seldom and then counts for
    // many times its share, a bright dot of its color.
    float weight = dot(sent, 1.0 / 3.0);
    if (!(weight > 0.0)) return;
    picked.sent += sent;
    picked.weight += weight;
    float share = weight / picked.weight;
    // What is left of the number is as even from 0 to 1 as it was.
    if (picked.number < share) {
        picked.number /= share;
        picked.light = light;
        picked.color = sent / weight;
    } else {
        picked.number = (picked.number - share) / max(1.0 - share, 1e-6);
    }
}

void meet_both<Records : LightRecords>(uint light, float3 n, float3 t1, float3 t2, float4 mirrors,
                                       inout PickedLight scattered, inout PickedLight mirrored) {
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    if (!is_traced<Records>(light)) return;
    float3 radiance = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
    if (all(radiance <= 0.0)) return;
    FaceSeen face = face_seen<Records>(light, kind_intensity_cone_size.x > 2.5, lit_position, t1, t2, n);
    meet(scattered, light, radiance * face_form_factor(face.center, face.across, face.up, face.disk));
    meet(mirrored, light, radiance * face_form_factor(taken(face.center, mirrors), taken(face.across, mirrors),
                                                      taken(face.up, mirrors), face.disk));
}

// The way from the surface to the point (x, y) of the face of `light`, from -1 to 1 along its half
// sides or, for a disk, laid out over it as evenly.
float3 way_to(uint light, float2 at) {
    if (LightsInTheTexture::texel(light, 0u).x > 2.5 && any(at != 0.0)) {
        bool wide = abs(at.x) > abs(at.y);
        float radius = wide ? at.x : at.y;
        float angle = wide ? PI / 4.0 * at.y / at.x : PI / 2.0 - PI / 4.0 * at.x / at.y;
        at = radius * float2(cos(angle), sin(angle));
    }
    // As wide as its shadow is drawn soft.
    at *= max(LightsInTheTexture::texel(light, 3u).w, 0.0);
    return LightsInTheTexture::texel(light, 2u).xyz + at.x * LightsInTheTexture::texel(light, 4u).xyz
         + at.y * LightsInTheTexture::texel(light, 5u).xyz - lit_position;
}

// Where on the face of `light`, along its half sides, the way `d` from the surface comes nearest,
// from -1 to 1; `otherwise` where it never meets the face's plane.
float2 met_by(uint light, float3 d, float2 otherwise) {
    float3 center = LightsInTheTexture::texel(light, 2u).xyz - lit_position;
    float3 across = LightsInTheTexture::texel(light, 4u).xyz;
    float3 up = LightsInTheTexture::texel(light, 5u).xyz;
    float3 facing = LightsInTheTexture::texel(light, 3u).xyz;
    float towards = dot(d, facing);
    if (towards > -1e-4) return otherwise;
    float3 off = d * (dot(center, facing) / towards) - center;
    return clamp(float2(dot(off, across) / max(dot(across, across), 1e-12), dot(off, up) / max(dot(up, up), 1e-12)),
                 -1.0, 1.0);
}

struct Rays {
    float4 scattered : SV_Target0;
    float4 mirrored : SV_Target1;
    float4 scattered_color : SV_Target2;
    float4 mirrored_color : SV_Target3;
};

// The least the lights send in all for their colors to be told apart, and the least of it a channel has.
static const float TOLD_APART = 1e-6;
static const float LEAST_OF_A_CHANNEL = 1e-3;

// The color `picked`'s light adds to the average, over what all of them send. A channel the lights
// send next to nothing of takes the light as it arrives, never none of it: a surface's other layers
// may mirror far more of that channel than the one the rays are picked for.
float3 color_over_all(PickedLight picked) {
    if (picked.weight < TOLD_APART) return float3(1.0, 1.0, 1.0);
    float3 color = picked.color * picked.weight / max(picked.sent, 1e-12);
    return lerp(float3(1.0, 1.0, 1.0), color, float3(picked.sent > LEAST_OF_A_CHANNEL * picked.weight));
}

Rays main(float4 position : SV_Position) {
    Rays rays;
    rays.scattered = rays.mirrored = float4(0.0, 0.0, 0.0, 0.0);
    rays.scattered_color = rays.mirrored_color = float4(1.0, 1.0, 1.0, 1.0);
    int2 traced = int2(position.xy);
    int2 pixel = stands_for(traced);
    float nearness = THE_NEARNESS.Load(int3(pixel, 0)).r;
    if (nearness <= 0.0) return rays;
    float4 normal_and_roughness = THE_NORMALS.Load(int3(pixel, 0));
    float3 n = normalize(normal_and_roughness.xyz);
    float roughness = clamp(roughness_held(normal_and_roughness.w), 0.0, 1.0);
    float depth = depth_of(nearness);
    float3 p = point_at(pixel, depth);
    float3 v = normalize(ray_origin.w > 0.5 ? view.eye - p : -view.forward);
    if (dot(n, v) < 0.0) n = -n;
    area_lights_reach(p, n);
    traced_faces = every_light > 0.5 ? EVERY_FACE_TRACED : THE_REST_TRACED;
    float3 t1, t2;
    fitted_frame(n, v, t1, t2);
    float4 mirrors = mirrored_by(roughness, saturate(dot(n, v)));
    float4 numbers = numbers_of_this_frame(uint2(traced));
    PickedLight scattered;
    scattered.sent = scattered.color = float3(0.0, 0.0, 0.0);
    scattered.weight = 0.0;
    scattered.number = numbers.x;
    scattered.light = 0u;
    PickedLight mirrored = scattered;
    mirrored.number = numbers.y;
    find_the_faces_landing_on(n);
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {
        uint left = landing_at_hand[word];
        while (left != 0u) {
            uint place = firstbitlow(left);
            left &= left - 1u;
            meet_both<LightsAtHand>(word * 32u + place, n, t1, t2, mirrors, scattered, mirrored);
        }
    }
    for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {
        float4 kind_intensity_cone_size = LightsInTheTexture::texel(light, 0u);
        if (!shines_from_a_face(kind_intensity_cone_size)) continue;
        if (face_cannot_land<LightsInTheTexture>(light, kind_intensity_cone_size.x > 2.5, p, n)) continue;
        meet_both<LightsInTheTexture>(light, n, t1, t2, mirrors, scattered, mirrored);
    }
    float2 at = numbers.zw * 2.0 - 1.0;
    if (scattered.weight > 0.0) {
        rays.scattered.xyz = way_to(scattered.light, at);
        // Below the surface's horizon the face sends it nothing: from the point across it instead.
        if (dot(rays.scattered.xyz, n) <= 0.0) rays.scattered.xyz = way_to(scattered.light, -at);
        rays.scattered_color.rgb = color_over_all(scattered);
    }
    if (mirrored.weight > 0.0) {
        // A facet of the surface, by how rough it is, and the way the eye sees through it.
        float alpha = max(roughness * roughness, 1e-3);
        float height = sqrt((1.0 - numbers.z) / (1.0 + (alpha * alpha - 1.0) * numbers.z));
        float around = 2.0 * PI * numbers.w;
        float across = sqrt(max(1.0 - height * height, 0.0));
        float3 facet = t1 * (across * cos(around)) + t2 * (across * sin(around)) + n * height;
        rays.mirrored.xyz = way_to(mirrored.light, met_by(mirrored.light, reflect(-v, facet), at));
        if (dot(rays.mirrored.xyz, n) <= 0.0) rays.mirrored.xyz = way_to(mirrored.light, float2(0.0, 0.0));
        rays.mirrored_color.rgb = color_over_all(mirrored);
    }
    return rays;
}
"""
).replace("THE_NEARNESS", TRACED_NEARNESS_BINDING).replace("THE_NORMALS", TRACED_NORMALS_BINDING)

#: `float4 origin, origin_x, origin_y, direction, direction_x, direction_y; float2 picture_size;
#: float pixels_each_way; float unused; float near_reciprocal; float far_reciprocal; float2 unused;`
RAYS_PUSH_CONSTANT_FORMAT = "<32f"

#: Traces both rays of each pixel.
RAYS_SLANG = (
    f"""
struct TracedView {{
    float4 ray_origin;
    float4 ray_origin_x;
    float4 ray_origin_y;
    float4 ray_direction;
    float4 ray_direction_x;
    float4 ray_direction_y;
    float2 picture_size;
    float pixels_each_way;
    float unused;
    float near_reciprocal;
    float far_reciprocal;
    float2 unused_too;
}};
[[vk::push_constant]] ConstantBuffer<TracedView> seen;
[[vk::binding(0, 0)]] RaytracingAccelerationStructure {TRACED_SCENE_BINDING};
[[vk::binding(1, 0)]] Sampler2D {TRACED_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {TRACED_NORMALS_BINDING};
[[vk::binding(3, 0)]] Sampler2D {RAY_BINDINGS[0]};
[[vk::binding(4, 0)]] Sampler2D {RAY_BINDINGS[1]};
[[vk::binding(5, 0)]] [format("rgba8")] RWTexture2D<float4> {ARRIVES_BINDING};
"""
    + _SURFACES_SLANG.replace("pixels_each_way", "seen.pixels_each_way")
    .replace("picture_size", "seen.picture_size")
    .replace("near_reciprocal", "seen.near_reciprocal")
    .replace("far_reciprocal", "seen.far_reciprocal")
    .replace("ray_", "seen.ray_")
    + f"""
// How much of the way to the light a ray looks along: what the light stands on, or in, hides none of it.
static const float SHORT_OF_THE_LIGHT = 0.985;

float arrives(float3 from, float3 way) {{
    if (all(way == 0.0)) return 1.0;
    RayDesc ray;
    ray.Origin = from;
    ray.Direction = way;
    ray.TMin = 0.0;
    ray.TMax = SHORT_OF_THE_LIGHT;
    RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
    query.TraceRayInline({TRACED_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
    query.Proceed();
    return query.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 0.0 : 1.0;
}}

[shader("compute")]
[numthreads({RAYS_GROUP}, {RAYS_GROUP}, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    int2 traced = int2(invocation.xy);
    if (any(traced >= traced_size())) return;
    int2 pixel = stands_for(traced);
    float nearness = {TRACED_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    float4 found = float4(1.0, 1.0, 1.0, 1.0);
    if (nearness > 0.0) {{
        float depth = depth_of(nearness);
        float3 p = point_at(pixel, depth);
        float3 n = normalize({TRACED_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
        for (uint index = 0u; index < 2u; index++) {{
            float3 way = index == 0u ? {RAY_BINDINGS[0]}.Load(int3(traced, 0)).xyz : {RAY_BINDINGS[1]}.Load(int3(traced, 0)).xyz;
            // Off the surface on the light's side, so it does not shadow itself.
            float3 off = n * (dot(n, way) < 0.0 ? -1.0 : 1.0) * depth * 7e-4;
            found[index] = arrives(p + off, way - off);
        }}
    }}
    {ARRIVES_BINDING}[traced] = found;
}}
"""
)

_FOUND_SLANG = """
struct Found {
    float4 scattered : SV_Target0;
    float4 mirrored : SV_Target1;
};
float brightness(float3 share) { return dot(share, float3(0.2126, 0.7152, 0.0722)); }
"""

#: Averages this frame's rays into what the frames before found of the same surface.
AVERAGE_FRAGMENT_SLANG = (
    _view_slang(0)
    + _FOUND_SLANG
    + f"""
[[vk::binding(1, 0)]] Sampler2D {TRACED_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {TRACED_MOTION_BINDING};
[[vk::binding(3, 0)]] Sampler2D {ARRIVES_BINDING};
[[vk::binding(4, 0)]] Sampler2D {COLOR_BINDINGS[0]};
[[vk::binding(5, 0)]] Sampler2D {COLOR_BINDINGS[1]};
[[vk::binding(6, 0)]] Sampler2D {FOUND_BEFORE_BINDINGS[0]};
[[vk::binding(7, 0)]] Sampler2D {FOUND_BEFORE_BINDINGS[1]};

// `share` no farther from what the rays around the pixel find than they may by chance.
float3 near_the_rays(float3 share, float middle, float apart) {{
    float now = brightness(share);
    float held = clamp(now, middle - 1.5 * apart - 0.1, middle + 1.5 * apart + 0.1);
    // Less by its share, which keeps its color: taking as much off every channel of a warm share
    // leaves its red alone.
    return held < now ? share * (held / now) : share + (held - now);
}}

Found main(float4 position : SV_Position) {{
    int2 traced = int2(position.xy);
    int2 pixel = stands_for(traced);
    Found found;
    found.scattered = found.mirrored = float4(1.0, 1.0, 1.0, 0.0);
    float nearness = {TRACED_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness <= 0.0) return found;
    float depth = depth_of(nearness);
    float2 arrives = {ARRIVES_BINDING}.Load(int3(traced, 0)).rg;
    float4 scattered_before = float4(0.0, 0.0, 0.0, 0.0);
    float4 mirrored_before = float4(0.0, 0.0, 0.0, 0.0);
    float weights = 0.0;
    if (goes_on > 0.5) {{
        // How far the surface's depth goes from one pixel traced to the next.
        float2 next = float2(depth_of({TRACED_NEARNESS_BINDING}.Load(int3(stands_for(traced + int2(1, 0)), 0)).r),
                             depth_of({TRACED_NEARNESS_BINDING}.Load(int3(stands_for(traced + int2(0, 1)), 0)).r));
        float2 last = float2(depth_of({TRACED_NEARNESS_BINDING}.Load(int3(stands_for(max(traced - int2(1, 0), 0)), 0)).r),
                             depth_of({TRACED_NEARNESS_BINDING}.Load(int3(stands_for(max(traced - int2(0, 1), 0)), 0)).r));
        float2 steps = min(abs(next - depth), abs(last - depth));
        float allowed = 0.015 * depth + 2.0 * max(steps.x, steps.y);
        float2 from = float2(traced) - {TRACED_MOTION_BINDING}.Load(int3(pixel, 0)).xy / pixels_each_way;
        int2 first = int2(floor(from));
        float2 past = from - float2(first);
        for (int corner = 0; corner < 4; corner++) {{
            int2 across = int2(corner & 1, corner >> 1);
            int2 at = first + across;
            if (any(at < 0) || any(at >= traced_size())) continue;
            float4 there = {FOUND_BEFORE_BINDINGS[1]}.Load(int3(at, 0));
            if (there.a <= 0.0 || abs(there.a - depth) > allowed) continue;
            float2 share = lerp(1.0 - past, past, float2(across));
            float weight = share.x * share.y;
            scattered_before += {FOUND_BEFORE_BINDINGS[0]}.Load(int3(at, 0)) * weight;
            mirrored_before += there * weight;
            weights += weight;
        }}
    }}
    float frames = 1.0;
    if (weights > 0.01) {{
        scattered_before /= weights;
        mirrored_before /= weights;
        if (stays < 0.5) {{
            // What moves takes its shadow with it: the rays of the pixels around say which of what
            // was found still holds.
            float2 sum = float2(0.0, 0.0);
            float count = 0.0;
            for (int y = -2; y <= 2; y++) {{
                for (int x = -2; x <= 2; x++) {{
                    int2 at = traced + int2(x, y);
                    if (any(at < 0) || any(at >= traced_size())) continue;
                    sum += {ARRIVES_BINDING}.Load(int3(at, 0)).rg;
                    count += 1.0;
                }}
            }}
            float2 middle = sum / count;
            float2 apart = sqrt(middle * (1.0 - middle));
            scattered_before.rgb = near_the_rays(scattered_before.rgb, middle.x, apart.x);
            mirrored_before.rgb = near_the_rays(mirrored_before.rgb, middle.y, apart.y);
        }}
        frames = min(scattered_before.a, stays > 0.5 ? {MOST_FRAMES_STILL - 1}.0 : {MOST_FRAMES_MOVING - 1}.0) + 1.0;
    }}
    // A ray's color makes up for how seldom its light is picked, many times over for a channel the
    // light sends most of: right on average, and a bright dot of that channel alone where one ray is
    // all there is. So the first frames' rays count by brightness, the same in every channel.
    float colored = saturate(0.25 * frames - 0.25);
    float3 scattered = lerp(1.0, {COLOR_BINDINGS[0]}.Load(int3(traced, 0)).rgb, colored) * arrives.x;
    float3 mirrored = lerp(1.0, {COLOR_BINDINGS[1]}.Load(int3(traced, 0)).rgb, colored) * arrives.y;
    scattered = lerp(scattered_before.rgb, scattered, 1.0 / frames);
    mirrored = lerp(mirrored_before.rgb, mirrored, 1.0 / frames);
    found.scattered = float4(scattered, frames);
    found.mirrored = float4(mirrored, depth);
    return found;
}}
"""
)


def smoothing_fragment_slang(step: int) -> str:
    """The fragment averaging the shares over the pixels `step` apart around each that lie on its
    surface and differ from it by no more than chance."""
    return (
        _view_slang(0)
        + _FOUND_SLANG
        + f"""
[[vk::binding(1, 0)]] Sampler2D {TRACED_NORMALS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {FOUND_BINDINGS[0]};
[[vk::binding(3, 0)]] Sampler2D {FOUND_BINDINGS[1]};

Found main(float4 position : SV_Position) {{
    int2 traced = int2(position.xy);
    Found here;
    here.scattered = {FOUND_BINDINGS[0]}.Load(int3(traced, 0));
    here.mirrored = {FOUND_BINDINGS[1]}.Load(int3(traced, 0));
    float depth = here.mirrored.a;
    if (depth <= 0.0) return here;
    float3 p = point_at(stands_for(traced), depth);
    float3 n = normalize({TRACED_NORMALS_BINDING}.Load(int3(stands_for(traced), 0)).xyz);
    float3 scattered[9];
    float3 mirrored[9];
    float weight[9];
    float2 sum = float2(0.0, 0.0);
    float weights = 0.0;
    // How far a pixel has only a frame or two behind it, as where its surface changes from frame to
    // frame at a thing's edge: its own rays then say little, and the pixels around count for more,
    // those a little off its plane or turned away from it too.
    float young = saturate(1.25 - 0.25 * here.scattered.a);
    for (int place = 0; place < 9; place++) {{
        int2 across = int2(place % 3, place / 3) - 1;
        int2 at = traced + across * {step};
        weight[place] = 0.0;
        if (any(at < 0) || any(at >= traced_size())) continue;
        float4 there = {FOUND_BINDINGS[1]}.Load(int3(at, 0));
        if (there.a <= 0.0) continue;
        int2 pixel = stands_for(at);
        float off_the_plane = abs(dot(point_at(pixel, there.a) - p, n));
        float facing = saturate(dot(normalize({TRACED_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz), n));
        facing *= facing;
        facing *= facing;
        float alike = saturate(1.0 - off_the_plane / (0.01 * depth)) * facing * facing;
        // A frame's one ray counts no more than one of the pixels around.
        bool itself = all(across == 0);
        alike = itself ? lerp(1.0, 0.25, young)
                       : max(alike, young * 0.25 * saturate(1.0 - off_the_plane / (0.05 * depth)));
        weight[place] = (across.x == 0 ? 2.0 : 1.0) * (across.y == 0 ? 2.0 : 1.0) * alike;
        scattered[place] = {FOUND_BINDINGS[0]}.Load(int3(at, 0)).rgb;
        mirrored[place] = there.rgb;
        sum += weight[place] * float2(brightness(scattered[place]), brightness(mirrored[place]));
        weights += weight[place];
    }}
    if (weights <= 0.0) return here;
    // How far apart two averages of as many rays lie by chance, less after each step before.
    float2 middle = saturate(sum / weights);
    float2 chance = sqrt(max(middle * (1.0 - middle), 0.002) / max(here.scattered.a, 1.0)) / {float(step)!r};
    float2 now = float2(brightness(here.scattered.rgb), brightness(here.mirrored.rgb));
    float3 scattered_sum = float3(0.0, 0.0, 0.0), mirrored_sum = scattered_sum;
    float2 share = float2(0.0, 0.0);
    for (int place = 0; place < 9; place++) {{
        if (weight[place] <= 0.0) continue;
        float2 differs = abs(float2(brightness(scattered[place]), brightness(mirrored[place])) - now);
        float2 each = weight[place] * lerp(exp(-differs / (3.0 * chance + 1e-3)), 1.0, young);
        scattered_sum += scattered[place] * each.x;
        mirrored_sum += mirrored[place] * each.y;
        share += each;
    }}
    here.scattered.rgb = scattered_sum / share.x;
    here.mirrored.rgb = mirrored_sum / share.y;
    return here;
}}
"""
    )


#: What the surfaces read: the shares of the pixel's own surface, from the four pixels traced
#: around it on its surface, in alpha of the first its depth, below 0 where only the lights without
#: a view in the shadow atlas were traced.
SPREAD_FRAGMENT_SLANG = (
    _view_slang(0)
    + _FOUND_SLANG
    + f"""
[[vk::binding(1, 0)]] Sampler2D {TRACED_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {TRACED_NORMALS_BINDING};
[[vk::binding(3, 0)]] Sampler2D {FOUND_BINDINGS[0]};
[[vk::binding(4, 0)]] Sampler2D {FOUND_BINDINGS[1]};

// No more than all of the light arrives, but for what chance adds around that: the few rays of a
// pixel at a thing's edge, whose surface changes from frame to frame, can come to many times it.
static const float MOST_OF_A_SHARE = 1.25;

Found main(float4 position : SV_Position) {{
    int2 pixel = int2(position.xy);
    Found found;
    found.scattered = found.mirrored = float4(1.0, 1.0, 1.0, 0.0);
    float nearness = {TRACED_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness <= 0.0) return found;
    float depth = depth_of(nearness);
    float3 scattered = float3(0.0, 0.0, 0.0), mirrored = scattered;
    float weights = 0.0;
    int each_way = int(pixels_each_way);
    if (each_way == 1) {{
        scattered = {FOUND_BINDINGS[0]}.Load(int3(pixel, 0)).rgb;
        mirrored = {FOUND_BINDINGS[1]}.Load(int3(pixel, 0)).rgb;
        weights = 1.0;
    }} else {{
        float3 p = point_at(pixel, depth);
        float3 n = normalize({TRACED_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
        float2 from = (float2(pixel) - float(each_way / 2)) / float(each_way);
        int2 first = int2(floor(from));
        float2 past = from - float2(first);
        for (int corner = 0; corner < 4; corner++) {{
            int2 across = int2(corner & 1, corner >> 1);
            int2 at = clamp(first + across, int2(0, 0), traced_size() - 1);
            float4 there = {FOUND_BINDINGS[1]}.Load(int3(at, 0));
            if (there.a <= 0.0) continue;
            int2 drawn_at = stands_for(at);
            float off_the_plane = abs(dot(point_at(drawn_at, there.a) - p, n));
            float facing = saturate(dot(normalize({TRACED_NORMALS_BINDING}.Load(int3(drawn_at, 0)).xyz), n));
            float2 share = lerp(1.0 - past, past, float2(across));
            // One of another surface counts for a little, so a thing thinner than the pixels traced
            // takes the light of what is most like it.
            float weight = (share.x * share.y + 0.01) * (saturate(1.0 - off_the_plane / (0.01 * depth)) * facing * facing
                         + 1e-4 / (1.0 + 100.0 * off_the_plane / depth));
            scattered += {FOUND_BINDINGS[0]}.Load(int3(at, 0)).rgb * weight;
            mirrored += there.rgb * weight;
            weights += weight;
        }}
    }}
    if (weights <= 0.0) return found;
    found.scattered = float4(clamp(scattered / weights, 0.0, MOST_OF_A_SHARE), every_light > 0.5 ? depth : -depth);
    found.mirrored = float4(clamp(mirrored / weights, 0.0, MOST_OF_A_SHARE), 1.0);
    return found;
}}
"""
)
