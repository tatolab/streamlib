# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light a scene's lights land where a ray meets a surface, most of it worked out. Working out the
light of every rect and disk light is most of what such a point costs in a scene of many lamps, and a
few send nearly all of it, so each at hand is weighed first as if all of its face stood in one place,
by two texels worked out for it once a frame. Only the heaviest are worked out, and one of the others,
picked by its share of what those weigh and taken as many times as it stands for them: on average the
light of them all, whichever lights moved or changed since the frame before. The lights past those at
hand are all worked out."""

from __future__ import annotations

#: `meet_the_lights(p, n, number, picked)`, which has `picked` meet the lights landing on the point `p` of
#: a surface facing `n`, before their shadows, a `number` from 0 to 1 picking the one that stands for
#: others. It reads what `LIGHT_RECORDS_SLANG`, `AREA_LIGHTS_REACHING_SLANG`, `SCENE_LIGHT_SLANG` and
#: `PICKING_A_LIGHT_SLANG` declare.
STRONGEST_LIGHTS_SLANG = """
// What the rect or disk light `light` lands on the point `p` of a surface facing `n`, before its shadow.
float3 scattered_of_a_face<Records : LightRecords>(uint light, float3 p, float3 n, float3 t1, float3 t2) {
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    bool disk = kind_intensity_cone_size.x > 2.5;
    if (face_cannot_land<Records>(light, disk, p, n)) return float3(0.0, 0.0, 0.0);
    float3 radiance = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
    if (all(radiance <= 0.0)) return float3(0.0, 0.0, 0.0);
    return radiance * light_off(face_seen<Records>(light, disk, p, t1, t2, n), SCATTERED);
}

void meet_from_afar<Records : LightRecords>(uint light, float3 p, float3 n, inout PickedLight picked) {
    lightshader reaching;
    scene_light<Records>(int(light), p, n, p + n, reaching);
    meet(picked, light, reaching.intensity * saturate(dot(n, reaching.direction)) / PI);
}

// How much of its light the light `light` at hand sends the point `p` of a surface facing `n`, were all
// of its face in one place: none of one that lands none there or shines from no face, and some of every other.
float weight_at_hand(uint light, float3 p, float3 n) {
    float4 center_and_reach = center_and_reach_at_hand(light);
    float4 sent_and_cone = sent_and_cone_at_hand(light);
    float3 towards = center_and_reach.xyz - p;
    float reach = center_and_reach.w;
    float squared = dot(towards, towards);
    // A face that the surface's horizon cuts lands the less the more of it is below.
    float height = dot(towards, n);
    float some_above = max(height + reach, 0.0);
    float above = height < reach ? some_above * some_above / (4.0 * reach) : height;
    float in_front = -dot(towards, sent_and_cone.xyz);
    bool lands = in_front > max(sent_and_cone.w * sqrt(squared), 0.0);
    float spread = squared + 0.4 * reach * reach;
    return lands ? in_front * above / (spread * spread) : 0.0;
}

// A light at hand with its weight, in one number that is the larger the heavier the light is: the last
// bits of the weight are the light's.
static const uint THE_LIGHTS_BITS = MOST_LIGHTS_AT_HAND - 1u;
float weight_of(uint weighed) { return asfloat(weighed & ~THE_LIGHTS_BITS); }

void meet_a_face_at_hand(uint weighed, float stands_for, float3 p, float3 n, float3 t1, float3 t2, inout PickedLight picked) {
    if (weight_of(weighed) <= 0.0) return;
    uint light = weighed & THE_LIGHTS_BITS;
    meet(picked, light, stands_for * scattered_of_a_face<LightsAtHand>(light, p, n, t1, t2));
}

void meet_the_lights(float3 p, float3 n, float number, inout PickedLight picked) {
    uint at_hand = min(view.light_count, MOST_LIGHTS_AT_HAND);
    // The four heaviest, the heaviest first, and one of the others with what all of those weigh.
    uint4 heaviest = uint4(0u, 0u, 0u, 0u);
    uint one_other = 0u;
    float others = 0.0;
    for (uint light = 0u; light < at_hand; light++) {
        uint weighed = (asuint(weight_at_hand(light, p, n)) & ~THE_LIGHTS_BITS) | light;
        // Each place keeps the heavier and hands the lighter on. No branch, so neighboring rays keep step.
        uint4 before = heaviest;
        heaviest.x = max(before.x, weighed);
        weighed = min(before.x, weighed);
        heaviest.y = max(before.y, weighed);
        weighed = min(before.y, weighed);
        heaviest.z = max(before.z, weighed);
        weighed = min(before.z, weighed);
        heaviest.w = max(before.w, weighed);
        weighed = min(before.w, weighed);
        float weight = weight_of(weighed);
        others += weight;
        float at = number * others;
        bool is_picked = at < weight;
        one_other = is_picked ? weighed : one_other;
        // What is left of the number is as even from 0 to 1 as it was.
        float left = is_picked ? at / max(weight, 1e-30) : (at - weight) / max(others - weight, 1e-30);
        number = weight > 0.0 ? left : number;
    }
    float3 t1, t2;
    fitted_frame(n, n, t1, t2);
    for (uint place = 0u; place < 4u; place++) meet_a_face_at_hand(heaviest[place], 1.0, p, n, t1, t2, picked);
    meet_a_face_at_hand(one_other, others / max(weight_of(one_other), 1e-30), p, n, t1, t2, picked);
    uint2 from_afar = uint2(shining_from_a_point_0, shining_from_a_point_1);
    for (uint word = 0u; word < 2u; word++) {
        for (uint left = from_afar[word]; left != 0u; left &= left - 1u) {
            meet_from_afar<LightsAtHand>(word * 32u + firstbitlow(left), p, n, picked);
        }
    }
    for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {
        float4 kind_intensity_cone_size = LightsInTheTexture::texel(light, 0u);
        if (shines_from_a_face(kind_intensity_cone_size)) {
            meet(picked, light, scattered_of_a_face<LightsInTheTexture>(light, p, n, t1, t2));
        } else if (kind_intensity_cone_size.x < 1.5) {
            meet_from_afar<LightsInTheTexture>(light, p, n, picked);
        }
    }
}
"""
