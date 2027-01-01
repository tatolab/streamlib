# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang that finds which rect and disk lights send a surface most of its light.

A surface deep in a scene of many lights is reached by most of them and lit by a few. For each pixel
the shadows are traced at, a pass works out what every light at hand sends the flat surface there,
scattered and mirrored: the surfaces drawn over it add up the few that matter from their own normal
and roughness, and take what the rest send from the pass.
"""

from __future__ import annotations

from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG
from .scene_render_traced_shadow_shaders import PICKS_FRAGMENT_SLANG, TRACED_NEARNESS_BINDING, TRACED_NORMALS_BINDING

#: A light sending less than this much of all a surface is sent is one of the rest.
WORTH_MORE_THAN = 0.02
#: How much rougher, its square beside the roughness's, a surface is also taken to be: a light its own
#: bumps turn to is then one of those that matter.
BUMPS_TURN_TO = 0.04

#: Chooses for the surface `area_lights_reach` was called for, every light of which rays find the shadow of.
CHOOSING_SLANG = f"""
struct WorthAdding {{
    // The lights at hand worth adding up where the surface scatters and where it mirrors, a bit for
    // each, and what the rest of them send it.
    uint2 lights[2];
    float3 rest[2];
}};

float brightness_of(float3 light) {{ return dot(light, float3(0.2126, 0.7152, 0.0722)); }}

static float3 sent_by[2][MOST_LIGHTS_AT_HAND];
static float mirrored_by_bumps[MOST_LIGHTS_AT_HAND];

WorthAdding worth_adding(float3 n, float3 v, float roughness) {{
    WorthAdding found;
    found.lights[0] = found.lights[1] = uint2(0u, 0u);
    found.rest[0] = found.rest[1] = float3(0.0, 0.0, 0.0);
    float3 t1, t2;
    fitted_frame(n, v, t1, t2);
    float4 mirrors = mirrored_by(roughness, saturate(dot(n, v)));
    float4 bumps_mirror = mirrored_by(min(sqrt(roughness * roughness + {BUMPS_TURN_TO!r}), 1.0), saturate(dot(n, v)));
    find_the_faces_landing_on(n);
    float all_scattered = 0.0, all_mirrored = 0.0, all_by_bumps = 0.0;
    uint2 untraced = uint2(0u, 0u);
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {{
        uint left = landing_at_hand[word];
        while (left != 0u) {{
            uint light = word * 32u + firstbitlow(left);
            left &= left - 1u;
            sent_by[0][light] = sent_by[1][light] = float3(0.0, 0.0, 0.0);
            mirrored_by_bumps[light] = 0.0;
            if (!is_traced<LightsAtHand>(light)) {{
                untraced[word] |= 1u << (light & 31u);
                continue;
            }}
            float4 kind_intensity_cone_size = LightsAtHand::texel(light, 0u);
            float3 radiance = radiance_of_a_face<LightsAtHand>(light, kind_intensity_cone_size);
            if (all(radiance <= 0.0)) continue;
            FaceSeen face = face_seen<LightsAtHand>(light, is_a_disk(kind_intensity_cone_size), lit_position, t1, t2, n);
            float mirrored_share = LightsAtHand::texel(light, 5u).w;
            sent_by[0][light] = radiance * light_off(face, SCATTERED);
            sent_by[1][light] = radiance * light_off(face, mirrors) * mirrored_share;
            mirrored_by_bumps[light] = brightness_of(radiance * light_off(face, bumps_mirror)) * mirrored_share;
            all_scattered += brightness_of(sent_by[0][light]);
            all_mirrored += brightness_of(sent_by[1][light]);
            all_by_bumps += mirrored_by_bumps[light];
        }}
    }}
    // Those whose shadow no ray found are not dimmed by the share the rest are.
    found.lights[0] = found.lights[1] = untraced;
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {{
        uint left = landing_at_hand[word] & ~untraced[word];
        while (left != 0u) {{
            uint light = word * 32u + firstbitlow(left);
            uint its_bit = 1u << (light & 31u);
            left &= left - 1u;
            if (brightness_of(sent_by[0][light]) > {WORTH_MORE_THAN!r} * all_scattered) found.lights[0][word] |= its_bit;
            else found.rest[0] += sent_by[0][light];
            if (brightness_of(sent_by[1][light]) > {WORTH_MORE_THAN!r} * all_mirrored
                || mirrored_by_bumps[light] > {WORTH_MORE_THAN!r} * all_by_bumps) found.lights[1][word] |= its_bit;
            else found.rest[1] += sent_by[1][light];
        }}
    }}
    return found;
}}
"""

#: Writes what the surfaces read: the lights, 16 of them a channel, and what the rest send, with the
#: depth of the surface it is for in alpha of the scattered and its roughness in the mirrored's, each
#: below 0 where there is none.
WORTH_FRAGMENT_SLANG = (
    PICKS_FRAGMENT_SLANG[: PICKS_FRAGMENT_SLANG.index("void meet_both<")]
    + CHOOSING_SLANG
    + f"""
struct Worth {{
    float4 scattering : SV_Target0;
    float4 mirroring : SV_Target1;
    float4 rest_scattered : SV_Target2;
    float4 rest_mirrored : SV_Target3;
}};

float4 in_channels(uint2 lights) {{
    return float4(lights.x & 0xffffu, lights.x >> 16u, lights.y & 0xffffu, lights.y >> 16u);
}}

Worth main(float4 position : SV_Position) {{
    Worth worth;
    worth.scattering = worth.mirroring = float4(0.0, 0.0, 0.0, 0.0);
    worth.rest_scattered = worth.rest_mirrored = float4(0.0, 0.0, 0.0, -1.0);
    int2 pixel = stands_for(int2(position.xy));
    float nearness = {TRACED_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness <= 0.0 || every_light < 0.5) return worth;
    float4 normal_and_roughness = {TRACED_NORMALS_BINDING}.Load(int3(pixel, 0));
    float3 n = normalize(normal_and_roughness.xyz);
    float roughness = clamp(roughness_held(normal_and_roughness.w), 0.0, 1.0);
    float depth = depth_of(nearness);
    float3 p = point_at(pixel, depth);
    float3 v = normalize(ray_origin.w > 0.5 ? view.eye - p : -view.forward);
    if (dot(n, v) < 0.0) n = -n;
    area_lights_reach(p, n);
    traced_faces = EVERY_FACE_TRACED;
    WorthAdding found = worth_adding(n, v, roughness);
    worth.scattering = in_channels(found.lights[0]);
    worth.mirroring = in_channels(found.lights[1]);
    worth.rest_scattered = float4(found.rest[0], depth);
    worth.rest_mirrored = float4(found.rest[1], roughness);
    return worth;
}}
"""
)

#: A measurement's: what lands on the surface at each pixel, scattered and mirrored, its shadows taken.
LANDED_PRELUDE_SLANG = (
    PICKS_FRAGMENT_SLANG[: PICKS_FRAGMENT_SLANG.index("void meet_both<")]
    .replace("static const bool TRIAL_LANDED = true;", "static const bool TRIAL_LANDED = false;")
    .replace("static const bool A_FACES_SHADOW_IS_IN_THE_ATLAS = true;", "static const bool A_FACES_SHADOW_IS_IN_THE_ATLAS = false;")
    + "static const bool THE_LIGHTS_CAST_SHADOWS = true;\n"
    + TRACED_SHADOWS_READ_SLANG
)
LANDED_FRAGMENT_SLANG = (
    LANDED_PRELUDE_SLANG
    + f"""
struct Landed {{
    float4 scattered : SV_Target0;
    float4 mirrored : SV_Target1;
}};

Landed main(float4 position : SV_Position) {{
    Landed landed;
    landed.scattered = landed.mirrored = float4(0.0, 0.0, 0.0, 0.0);
    int2 pixel = int2(position.xy);
    float nearness = {TRACED_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    if (nearness <= 0.0) return landed;
    float4 normal_and_roughness = {TRACED_NORMALS_BINDING}.Load(int3(pixel, 0));
    float3 n = normalize(normal_and_roughness.xyz);
    float depth = depth_of(nearness);
    float3 p = point_at(pixel, depth);
    float3 v = normalize(ray_origin.w > 0.5 ? view.eye - p : -view.forward);
    if (dot(n, v) < 0.0) n = -n;
    area_lights_reach(p, n);
    traced_shadows_reach(position, depth);
    landed.scattered = float4(area_lights_reaching(n, v, -1.0), depth);
    landed.mirrored = float4(area_lights_reaching(n, v, clamp(roughness_held(normal_and_roughness.w), 0.0, 1.0)), 1.0);
    return landed;
}}
"""
)
