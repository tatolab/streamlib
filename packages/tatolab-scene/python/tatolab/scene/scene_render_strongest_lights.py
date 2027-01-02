# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light a scene's lights land where a ray meets a surface, most of it worked out. Working out the
light of every rect and disk light is most of what such a point costs in a scene of many lamps, and a
few send nearly all of it, so each is weighed first as if all of its face stood in one place, which
costs a fraction of its light. Only the heaviest are worked out, and one of the others, picked by its
share of what those weigh and taken as many times as it stands for them: on average the light of them
all, whichever lights moved or changed since the frame before."""

from __future__ import annotations

from .scene_render_area_lights import DISK_POLYGON_REACH

#: `meet_the_lights(p, n, number, picked)`, which has `picked` meet the lights landing on the point `p` of
#: a surface facing `n`, before their shadows, a `number` from 0 to 1 picking the one that stands for
#: others. It reads what `AREA_LIGHTS_REACHING_SLANG`, `SCENE_LIGHT_SLANG` and `PICKING_A_LIGHT_SLANG` declare.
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

// The strongest first, then one of the others, `others_light`, and what all of those weigh together.
static const uint STRONGEST_KEPT = 4u;
struct StrongestFaces {
    float4 weights;
    uint4 lights;
    float others;
    float others_weight;
    uint others_light;
    float number;
};

// How much of its light the rect or disk light `light` sends the point `p` of a surface facing `n`, were
// all of its face in one place: none of a light that lands none there, and some of every other.
float weight_of_a_face<Records : LightRecords>(uint light, float4 kind_intensity_cone_size, float3 p, float3 n) {
    float3 towards = Records::texel(light, 2u).xyz - p;
    float3 across = Records::texel(light, 4u).xyz;
    float3 up = Records::texel(light, 5u).xyz;
    float across_squared = dot(across, across);
    float up_squared = dot(up, up);
    float face_squared = across_squared + up_squared;
    // A face that the surface's horizon cuts lands the less the more of it is below.
    float reach = THE_DISK_POLYGON_REACH * sqrt(face_squared);
    float height = dot(towards, n);
    float above = max(height + reach, 0.0);
    above = height < reach ? above * above / (4.0 * reach) : height;
    float in_front = max(-dot(towards, Records::texel(light, 3u).xyz), 0.0);
    float distance_squared = dot(towards, towards) + 0.5 * face_squared;
    float3 radiance = radiance_of_a_face<Records>(light, kind_intensity_cone_size);
    return dot(radiance, float3(0.2126, 0.7152, 0.0722)) * sqrt(across_squared * up_squared) * in_front * above
         / (distance_squared * distance_squared);
}

void weigh(inout StrongestFaces strongest, uint light, float weight) {
    if (!(weight > 0.0)) return;
    // The weakest of the strongest makes room for a stronger one.
    if (weight > strongest.weights.w) {
        float4 w = strongest.weights;
        uint4 l = strongest.lights;
        float let_go = w.w;
        uint light_let_go = l.w;
        if (weight > w.x) {
            strongest.weights = float4(weight, w.xyz);
            strongest.lights = uint4(light, l.xyz);
        } else if (weight > w.y) {
            strongest.weights = float4(w.x, weight, w.yz);
            strongest.lights = uint4(l.x, light, l.yz);
        } else if (weight > w.z) {
            strongest.weights = float4(w.xy, weight, w.z);
            strongest.lights = uint4(l.xy, light, l.z);
        } else {
            strongest.weights.w = weight;
            strongest.lights.w = light;
        }
        weight = let_go;
        light = light_let_go;
    }
    if (weight <= 0.0) return;
    strongest.others += weight;
    float share = weight / strongest.others;
    if (strongest.number < share) {
        strongest.number /= share;
        strongest.others_light = light;
        strongest.others_weight = weight;
    } else {
        strongest.number = (strongest.number - share) / max(1.0 - share, 1e-6);
    }
}

// Meets each light from `first` up to `end` but the rect and disk lights, which are weighed.
void meet_or_weigh<Records : LightRecords>(uint first, uint end, float3 p, float3 n, inout StrongestFaces strongest,
                                           inout PickedLight picked) {
    for (uint light = first; light < end; light++) {
        float4 kind_intensity_cone_size = Records::texel(light, 0u);
        if (shines_from_a_face(kind_intensity_cone_size)) {
            weigh(strongest, light, weight_of_a_face<Records>(light, kind_intensity_cone_size, p, n));
        } else if (kind_intensity_cone_size.x < 1.5) {
            meet_from_afar<Records>(light, p, n, picked);
        }
    }
}

void meet_the_strongest<Records : LightRecords>(StrongestFaces strongest, float3 p, float3 n, inout PickedLight picked) {
    float3 t1, t2;
    fitted_frame(n, n, t1, t2);
    for (uint place = 0u; place <= STRONGEST_KEPT; place++) {
        bool is_kept = place < STRONGEST_KEPT;
        if ((is_kept ? strongest.weights[place] : strongest.others) <= 0.0) continue;
        uint light = is_kept ? strongest.lights[place] : strongest.others_light;
        float stands_for = is_kept ? 1.0 : strongest.others / strongest.others_weight;
        meet(picked, light, stands_for * scattered_of_a_face<Records>(light, p, n, t1, t2));
    }
}

void meet_the_lights(float3 p, float3 n, float number, inout PickedLight picked) {
    StrongestFaces strongest;
    strongest.weights = float4(0.0, 0.0, 0.0, 0.0);
    strongest.lights = uint4(0u, 0u, 0u, 0u);
    strongest.others = strongest.others_weight = 0.0;
    strongest.others_light = 0u;
    strongest.number = number;
    meet_or_weigh<LightsAtHand>(0u, min(view.light_count, MOST_LIGHTS_AT_HAND), p, n, strongest, picked);
    meet_or_weigh<LightsInTheTexture>(MOST_LIGHTS_AT_HAND, view.light_count, p, n, strongest, picked);
    if (view.light_count <= MOST_LIGHTS_AT_HAND) meet_the_strongest<LightsAtHand>(strongest, p, n, picked);
    else meet_the_strongest<LightsInTheTexture>(strongest, p, n, picked);
}
""".replace("THE_DISK_POLYGON_REACH", repr(DISK_POLYGON_REACH))
