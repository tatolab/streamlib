# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a surface's shader adds of the rect and disk lights at hand that are as good as one point to
it: those far off for their size, and those that send it so little beside the others that what a point
gets wrong does not show. Most of a big scene's are. What they are as points is laid out beside their
records, so that such a light costs a pixel one turn into the cosine's space and a few products. The
rest go through `add_area_light` of `materialx_shaders`."""

from __future__ import annotations

from .scene_render_area_lights import FAR_FACE

#: The faces as good as one point for how little they send: what share of what the lights before them
#: send they send at most, and what their half sides' squares add up to at most over that of the
#: distance to them. Over a street of 56 signs, all of its light is 0.1% off on average by these.
FAINT_SHARE = 0.02
FAINT_FACE = 0.25

#: `find_the_faces_landing_on(n)` and `points_added(word, taken, traced)`, for the lights of
#: `LIGHT_RECORDS_SLANG`. For a stage that declares what `materialx_shaders` lights its surfaces by.
FACES_AS_POINTS_SLANG = f"""
// The rect and disk lights at hand, a bit for each light, those of them that may land on a surface
// facing `landing_on`, and of those the ones that may be lit as points, whose shadows rays found:
// closures of one normal, a surface's scattering and its mirroring, find them once.
static const uint WORDS_AT_HAND = (MOST_LIGHTS_AT_HAND + 31u) / 32u;
static uint faces_at_hand[WORDS_AT_HAND];
static uint landing_at_hand[WORDS_AT_HAND];
static uint points_at_hand[WORDS_AT_HAND];
static float3 landing_on;

void find_the_faces_landing_on(float3 n) {{
    uint past = min(view.light_count, MOST_LIGHTS_AT_HAND);
    bool any_points = traced_faces != NO_FACE_TRACED && !SHADOWS_ITSELF;
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {{
        uint faces = 0u;
        uint landing = 0u;
        uint points = 0u;
        for (uint light = word * 32u; light < min(past, word * 32u + 32u); light++) {{
            float4 center_and_size = as_a_point(light, 0u);
            if (center_and_size.w < 0.0) continue;
            uint its_bit = 1u << (light & 31u);
            faces |= its_bit;
            float3 c = center_and_size.xyz - lit_position;
            float height = dot(c, n);
            // Half sides whose squares add up to a size reach at most the root of twice it up.
            bool wholly_above_or_below = height * height > 2.0 * center_and_size.w;
            if (dot(as_a_point(light, 1u).xyz, c) <= 0.0 || (wholly_above_or_below && height <= 0.0)) continue;
            landing |= its_bit;
            if (!any_points) continue;
            float stood_on = as_a_point(light, 2u).w;
            if (stood_on >= 0.0 && live_light_of(floor(stood_on)) < 0 && is_traced<LightsAtHand>(light)) points |= its_bit;
        }}
        faces_at_hand[word] = faces;
        landing_at_hand[word] = landing;
        points_at_hand[word] = points;
    }}
    landing_on = n;
}}

// A matrix that takes a way to the cosine's space, and what it does to a face there.
struct TakenFaces {{
    float3x3 to_the_cosine;
    // What it multiplies volumes by, the most it multiplies a square length by, and twice that of
    // the height.
    float volumes;
    float squares;
    float heights;
}};

// That of `to_the_cosine`, the turn into the frame of a surface and then the table's `m`.
TakenFaces taken_by(float3x3 to_the_cosine, float4 m) {{
    TakenFaces taken;
    taken.to_the_cosine = to_the_cosine;
    taken.volumes = m.x * m.w - m.y * m.z;
    float sum = 0.5 * dot(m, m);
    taken.squares = max(sum + sqrt(max(sum * sum - taken.volumes * taken.volumes, 0.0)), 1.0);
    taken.heights = 2.0 * (m.z * m.z + m.w * m.w);
    return taken;
}}

// The brightest channel of what the points and the faces left to `add_area_light` send a closure,
// as points.
static float sent_by_the_lights_before;

// Adds to `traced` what the faces of word `word` that are as good as points send the closure `taken`
// is of, and gives those it added. Word 0 comes first.
uint points_added(uint word, TakenFaces taken, inout float3 traced) {{
    if (word == 0u) sent_by_the_lights_before = 0.0;
    uint added = 0u;
    uint left = points_at_hand[word];
    while (left != 0u) {{
        uint place = firstbitlow(left);
        left &= left - 1u;
        uint light = word * 32u + place;
        float4 center_and_size = as_a_point(light, 0u);
        float4 facing_and_mirrored = as_a_point(light, 1u);
        float4 radiance_and_stood_on = as_a_point(light, 2u);
        float3 towards = center_and_size.xyz - lit_position;
        float3 c = mul(taken.to_the_cosine, towards);
        float distance_squared = dot(c, c);
        float size = taken.squares * center_and_size.w;
        float height_reached = taken.heights * center_and_size.w;
        float share = taken.volumes * dot(facing_and_mirrored.xyz, towards) / (distance_squared * distance_squared);
        if (it_mirrors) share *= facing_and_mirrored.w;
        if (frac(radiance_and_stood_on.w) > 0.0) share *= 1.0 - images_shown;
        float seen = share * max(c.z, 0.0);
        float brightest = max(max(radiance_and_stood_on.r, radiance_and_stood_on.g), radiance_and_stood_on.b);
        // Near the horizon, no more than a face as high over it as this one reaches.
        float at_most = share * max(c.z, sqrt(height_reached)) * brightest;
        bool far = size < {FAR_FACE!r} * distance_squared && c.z > 0.0 && c.z * c.z > height_reached;
        bool faint = size < {FAINT_FACE!r} * distance_squared && at_most < {FAINT_SHARE!r} * sent_by_the_lights_before;
        sent_by_the_lights_before += min(seen, 1.0) * brightest;
        if (!far && !faint) continue;
        added |= 1u << place;
        traced += seen * radiance_and_stood_on.rgb;
    }}
    return added;
}}
"""
