# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang of Scene Render's particles: rain, splashes, steam, dust or sparks, drawn as flat shapes
that turn to the eye, each lit where it is by the scene's lights.

Where a particle is follows from its number and the time alone, so nothing is kept from frame to frame
and any frame can be drawn on its own. Each lives its lifetime and is then born again somewhere else.

A splash is where a column of the scene, chosen from its number, meets what the picture shows facing up:
the column is walked down until it passes behind the surface drawn there. Where another surface hides
that place, there is no splash.
"""

from __future__ import annotations

from .materialx_shaders import AREA_LIGHTS_REACHING_SLANG
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_color_pass_bindings import AREA_LIGHT_TABLE_BINDING_NUMBER, ENVIRONMENT_FIRST_BINDING
from .scene_render_environment import IRRADIANCE_BINDING
from .scene_render_haze_shaders import LIGHT_IN_THE_AIR_SLANG
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_shaders import SCENE_RENDER_SHADOW_READ_SLANG, SCENE_RENDER_SHARED_SLANG
from .scene_render_traced_shadow_shaders import FIRST_BINDING_PAST_THE_SURFACES
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG
from .scene_render_what_rays_meet import RAYS_VIEW_FIELDS, SURFACE_OF_A_PIXEL_SLANG

PARTICLES_BINDING = "particles_of_the_air"
PARTICLES_NEARNESS_BINDING = "particles_nearness"
PARTICLES_NORMALS_BINDING = "particles_normals"
PARTICLES_COVERED_BINDING = "particles_covered"
PARTICLES_COVERED_WRITTEN_BINDING = "particles_covered_written"
PARTICLES_RAYS_SCENE_BINDING = "particles_rays_scene"
#: How many particles one group of the dispatch finding the covered ones looks at.
PARTICLES_IN_A_GROUP = 64

#: The fields of `_PARTICLES_FIELDS`, which come after `rays_view`'s numbers.
PARTICLES_OWN_FORMAT = "48f8I"
_PARTICLES_FIELDS = """
    // Where the box the particles are born in stands, a row for each of its axes, then where it is.
    float4 placed[4];
    // The box's sides, and how long a particle lives.
    float4 area_and_lifetime;
    // How fast each is born moving, and how far from that, any way.
    float4 velocity_and_spread;
    // How much faster it moves each second, and how far it swirls from its way.
    float4 pull_and_swirl;
    // How wide it is born and dies, how many seconds of its way it is drawn along, and how soft it is.
    float4 sizes_stretch_and_softness;
    float4 color_and_opacity;
    // How much light it gives off itself, how much of what it sends on goes on the way it came, how thick
    // the haze is, and how many splashes fall on each square unit each second.
    float4 glow_onward_haze_and_splashes;
    // How far the time is into a lifetime, and into a splash's; how wide a splash is and how long it lasts.
    float4 times_and_splash;
    // How far the time is into a ripple's life, how steep it is as it starts, how wide it grows, and where
    // the first of these particles is told whether something stands over it.
    float4 ripple;
    // How many there are, how many lifetimes and splashes have gone by, and 1 where the box stands
    // around the eye.
    uint4 counts;
    // How many splashes are alive at once, what tells these particles' random numbers from others', and
    // how many ripples are alive at once and how many of their lives have gone by.
    uint4 splashes_and_seed;
"""

_FIRST = FIRST_BINDING_PAST_THE_SURFACES

_OF_BOTH_STAGES_SLANG = (
    f"cbuffer {PARTICLES_BINDING} {{{RAYS_VIEW_FIELDS}{_PARTICLES_FIELDS}}};\n"
    + SURFACE_OF_A_PIXEL_SLANG
    + f"""
[[vk::binding({_FIRST + 1}, 0)]] Sampler2D {PARTICLES_NEARNESS_BINDING};

struct ParticleToFragment {{
    float4 clip_position : SV_Position;
    // Where on the shape: across and along it, each -1 to 1.
    float2 at : AT;
    nointerpolation float3 light : LIGHT;
    nointerpolation float opacity : OPACITY;
    nointerpolation float depth : DEPTH;
    // How deep a soft particle is, how old, as a share of its life, and its own random number.
    nointerpolation float3 deep_age_and_own : DEEP_AGE_AND_OWN;
}};
"""
)

_LIT_IN_THE_AIR_SLANG = (
    f"[[vk::binding({ENVIRONMENT_FIRST_BINDING + 1}, 0)]] SamplerCube {IRRADIANCE_BINDING};\n"
    + LIGHT_RECORDS_SLANG
    + SCENE_RENDER_SHADOW_READ_SLANG
    + AREA_LIGHT_FACES_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", str(AREA_LIGHT_TABLE_BINDING_NUMBER))
    + AREA_LIGHTS_REACHING_SLANG.replace(TRACED_SHADOWS_READ_SLANG, "")
    + LIGHT_IN_THE_AIR_SLANG
    + f"""
// How much more than evenly light turned by an angle of cosine `cosine` is sent on, `onward` 0 for evenly
// and towards 1 for straight on (Henyey and Greenstein, 1941).
float sent_onward(float cosine, float onward) {{
    float across = 1.0 + onward * onward - 2.0 * onward * cosine;
    return (1.0 - onward * onward) / max(across * sqrt(across), 1e-4);
}}

// Where in a puff `wide` across its light is read, off its middle by that much: past a shadow's edge or
// a lit face's plane, some of the four are before the others, so it dims a part at a time.
static const uint POINTS_OF_A_PUFF = 4u;
static const float3 IN_A_PUFF[POINTS_OF_A_PUFF] = {{
    float3(0.2, 0.2, 0.2), float3(0.2, -0.2, -0.2), float3(-0.2, 0.2, -0.2), float3(-0.2, -0.2, 0.2)
}};

float3 sent_by_a_light<Records : LightRecords>(uint light, float3 p, float wide, float3 from_the_eye, float onward) {{
    float4 kind_intensity_cone_size = Records::texel(light, 0u);
    if (kind_intensity_cone_size.x > 3.5) return float3(0.0, 0.0, 0.0);
    float3 center = Records::texel(light, 2u).xyz;
    bool distant = kind_intensity_cone_size.x < 0.5;
    float3 arrives = float3(0.0, 0.0, 0.0);
    // What is drawn thin is small, and read at its middle alone.
    uint points = sizes_stretch_and_softness.w > 0.0 ? POINTS_OF_A_PUFF : 1u;
    for (uint point = 0u; point < points; point++) {{
        float3 at = points > 1u ? p + IN_A_PUFF[point] * wide : p;
        float3 there = distant ? Records::texel(light, 1u).rgb * kind_intensity_cone_size.y
                               : sent_to_the_air<Records>(light, kind_intensity_cone_size, at);
        if (any(there > 0.0)) arrives += there * reaches_the_air(light, at, center) / float(points);
    }}
    if (all(arrives <= 0.0)) return float3(0.0, 0.0, 0.0);
    float3 to_the_light = distant ? center : center - p;
    // A lamp nearer than a puff is wide lights a part of it: what arrives is spread over the whole.
    if (!distant) arrives *= dot(to_the_light, to_the_light) / (dot(to_the_light, to_the_light) + 0.25 * wide * wide + 1e-6);
    // Straight on is light from a light behind the particle, as the eye sees it.
    float cosine = dot(from_the_eye, normalize(to_the_light));
    return arrives * sent_onward(cosine, onward);
}}

// The light a particle at `p`, `wide` across, sends the eye of the scene's.
float3 light_sent_from(float3 p, float wide, float3 from_the_eye, float onward) {{
    find_the_live_lights();
    st_slopes = float4(0.0, 0.0, 0.0, 0.0);
    float3 sent = float3(0.0, 0.0, 0.0);
    for (uint light = 0u; light < min(view.light_count, MOST_LIGHTS_AT_HAND); light++) {{
        sent += sent_by_a_light<LightsAtHand>(light, p, wide, from_the_eye, onward);
    }}
    for (uint light = MOST_LIGHTS_AT_HAND; light < view.light_count; light++) {{
        sent += sent_by_a_light<LightsInTheTexture>(light, p, wide, from_the_eye, onward);
    }}
    sent /= 4.0 * PI;
    float3 around = float3(0.0, 0.0, 0.0);
    if (any(from_the_domes_images.rgb > 0.0)) {{
        for (uint side = 0u; side < 6u; side++) {{
            float3 facing = float3(0.0, 0.0, 0.0);
            facing[side >> 1u] = (side & 1u) == 0u ? 1.0 : -1.0;
            around += {IRRADIANCE_BINDING}.SampleLevel(facing, 0.0).rgb / 6.0;
        }}
    }}
    return sent + from_every_way.rgb + from_the_domes_images.rgb * around;
}}
"""
)

_WHERE_THEY_ARE_SLANG = """
// Six corners a shape, the two triangles of a flat square.
static const float2 CORNERS[6] = {
    float2(-1.0, -1.0), float2(1.0, -1.0), float2(1.0, 1.0), float2(-1.0, -1.0), float2(1.0, 1.0), float2(-1.0, 1.0)
};

// Random numbers a counter is mixed into (Jarzynski and Olano, "Hash Functions for GPU Rendering", 2020).
uint3 mixed(uint3 v) {
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> 16u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    return v;
}

float3 random3(uint particle, uint life, uint which) {
    return float3(mixed(uint3(particle, life, which + splashes_and_seed.y * 16u)) >> 8u) / 16777216.0;
}

float3 up_of_the_scene() {
    return (view.flags & FLAG_Z_UP) != 0u ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
}

float3 turned_as_placed(float3 way) {
    return way.x * placed[0].xyz + way.y * placed[1].xyz + way.z * placed[2].xyz;
}

// Particles around the eye fill the scene evenly: one that leaves its box at a side comes in at the
// other, and none moves with the eye.
float3 around_the_eye(float3 p, float3 sides) {
    float3 from_the_eye = (p - view.eye) / sides;
    return view.eye + (from_the_eye - round(from_the_eye)) * sides;
}

float4 clip_of(float3 p) {
    float4 at = float4(p, 1.0);
    return float4(dot(at, view.clip_column_0), dot(at, view.clip_column_1), dot(at, view.clip_column_2), dot(at, view.clip_column_3));
}

float depth_along_the_view(float3 p) {
    return dot(p - view.eye, view.forward);
}

// How wide a pixel is in the scene at `depth`.
float pixel_at(float depth) {
    float down = length(ray_origin_y.xyz + ray_direction_y.xyz * depth);
    return 2.0 * down / picture_size.y;
}

ParticleToFragment not_drawn() {
    ParticleToFragment output;
    output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
    output.at = float2(0.0, 0.0);
    output.light = float3(0.0, 0.0, 0.0);
    output.opacity = output.depth = 0.0;
    output.deep_age_and_own = float3(0.0, 0.0, 0.0);
    return output;
}

float3 way_from_the_eye(float3 p) {
    return ray_origin.w > 0.5 ? normalize(p - view.eye) : view.forward;
}

// Whether something stands over the particle, splash or ripple `number`, each counted after the ones before.
bool is_covered(uint number) { return false; }

// The share of the light from `p` the haze leaves.
float left_by_the_haze(float3 p) {
    return exp(-min(glow_onward_haze_and_splashes.z * length(p - view.eye), 80.0));
}

struct Particle {
    float3 p;
    float3 moves;
    // Its own random numbers, those of the life it is in, and how much of that has gone by.
    float3 own;
    uint life;
    float share;
};

Particle particle_now(uint particle) {
    Particle now;
    float lifetime = area_and_lifetime.w;
    // Each is born at a time of its own within a lifetime.
    float lived = times_and_splash.x + random3(particle, 0u, 0u).x;
    now.life = counts.y + (lived >= 1.0 ? 1u : 0u);
    now.share = frac(lived);
    float age = now.share * lifetime;
    float3 born = (random3(particle, now.life, 1u) - 0.5) * area_and_lifetime.xyz;
    now.own = random3(particle, now.life, 2u);
    // Any way, evenly.
    float turn = 2.0 * PI * now.own.x, height = 2.0 * now.own.y - 1.0;
    float3 any_way = float3(sqrt(1.0 - height * height) * float2(cos(turn), sin(turn)), height).xzy;
    float3 velocity = velocity_and_spread.xyz + any_way * velocity_and_spread.w * now.own.z;
    float3 swirl_phases = 2.0 * PI * random3(particle, now.life, 3u);
    float3 swirl_rates = float3(1.3, 1.9, 1.1) * (0.7 + 0.6 * now.own);
    float3 swirled = (sin(swirl_rates * age + swirl_phases) - sin(swirl_phases)) * pull_and_swirl.w;
    now.p = born + (velocity + 0.5 * pull_and_swirl.xyz * age) * age + swirled;
    now.moves = turned_as_placed(
        velocity + pull_and_swirl.xyz * age + cos(swirl_rates * age + swirl_phases) * swirl_rates * pull_and_swirl.w
    );
    now.p = turned_as_placed(now.p) + placed[3].xyz;
    if (counts.w != 0u) now.p = around_the_eye(now.p, max(area_and_lifetime.xyz, 1e-3));
    return now;
}

// Which of its lives the splash `splash` is in, and how much of it has gone by.
uint life_of_a_splash(uint splash, out float share) {
    float lived = times_and_splash.y + random3(splash, 0u, 4u).x;
    share = frac(lived);
    return counts.z + (lived >= 1.0 ? 1u : 0u);
}

// The same of the ripple `number`.
uint life_of_a_ripple(uint number, out float share) {
    float lived = ripple.x + random3(number, 0u, 7u).x;
    share = frac(lived);
    return splashes_and_seed.w + (lived >= 1.0 ? 1u : 0u);
}
"""

#: Draws each particle, six corners apiece.
PARTICLES_VERTEX_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + _LIT_IN_THE_AIR_SLANG
    + _WHERE_THEY_ARE_SLANG
    + """
ParticleToFragment main(uint corner : SV_VulkanVertexID) {
    uint particle = corner / 6u;
    if (particle >= counts.x || is_covered(particle)) return not_drawn();
    Particle now = particle_now(particle);
    float3 p = now.p, moves = now.moves, own = now.own;
    float share = now.share;
    uint life = now.life;

    float depth = depth_along_the_view(p);
    float near = 1.0 / near_reciprocal;
    if (depth <= near) return not_drawn();
    float wide = lerp(sizes_stretch_and_softness.x, sizes_stretch_and_softness.y, share);
    float soft = sizes_stretch_and_softness.w;
    float opacity = color_and_opacity.a;
    // Drops are of many sizes, more of them small, and fall into the view for longer or shorter.
    float3 of_its_own = random3(particle, life, 10u);
    bool streaks = sizes_stretch_and_softness.z > 0.0;
    if (streaks) {
        wide *= 0.6 + 0.9 * of_its_own.x * of_its_own.x;
        opacity *= 0.4 + 1.1 * of_its_own.y * of_its_own.y;
    }
    // Born and gone softly. One around the eye fades towards its box's sides, where it would jump.
    opacity *= saturate(share * 8.0) * saturate((1.0 - share) * 4.0);
    if (counts.w != 0u) {
        float3 out = abs(p - view.eye) / (0.5 * max(area_and_lifetime.xyz, 1e-3));
        opacity *= saturate((1.0 - max(out.x, max(out.y, out.z))) * 5.0);
    }
    // One as near as it is wide would cover the picture. A puff thins out from farther off, as the eye
    // may ride up to it.
    opacity *= saturate((depth - near) / max((soft > 0.0 ? 5.0 : 2.0) * wide, 1e-4) - 0.25);
    // Thinner than a pixel, it covers a part of one.
    float pixel = pixel_at(depth);
    float drawn_wide = max(wide, 1.2 * pixel);
    opacity *= wide / drawn_wide;
    if (opacity < 0.002) return not_drawn();

    float3 seen_along = way_from_the_eye(p);
    // Along its way as far as it is drawn out, or any way round.
    float3 trail = moves * sizes_stretch_and_softness.z * (streaks ? 0.5 + of_its_own.z : 1.0);
    float3 across_the_view = trail - seen_along * dot(trail, seen_along);
    float drawn_out = length(across_the_view);
    float3 along;
    if (drawn_out > 0.25 * drawn_wide) {
        along = across_the_view / drawn_out;
    } else {
        float3 sideways = normalize(cross(seen_along, abs(seen_along.y) < 0.9 ? float3(0.0, 1.0, 0.0) : float3(1.0, 0.0, 0.0)));
        float3 upward = cross(sideways, seen_along);
        float turned = 2.0 * PI * own.z;
        along = cos(turned) * sideways + sin(turned) * upward;
    }
    float3 across = normalize(cross(along, seen_along));
    float2 at = CORNERS[corner % 6u];
    float3 placed_at = p + across * at.x * 0.5 * drawn_wide + along * at.y * 0.5 * (drawn_wide + drawn_out);

    ParticleToFragment output;
    output.clip_position = clip_of(placed_at);
    output.at = at;
    output.light = color_and_opacity.rgb
                 * (light_sent_from(p, wide, seen_along, glow_onward_haze_and_splashes.y) + glow_onward_haze_and_splashes.x);
    output.opacity = opacity * left_by_the_haze(p);
    output.depth = depth;
    output.deep_age_and_own = float3(soft * wide, share, own.x + 10.0 * own.y);
    return output;
}
"""
)

#: How soft a particle is drawn, by how far across and along it a pixel lies.
PARTICLES_FRAGMENT_SLANG = (
    f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + """
float noise_corner(float3 at) {
    at = frac(at * float3(0.1031, 0.1030, 0.0973));
    at += dot(at, at.yzx + 33.33);
    return frac((at.x + at.y) * at.z);
}

float noise(float3 at) {
    float3 corner = floor(at), within = frac(at);
    within = within * within * (3.0 - 2.0 * within);
    float2 step = float2(0.0, 1.0);
    float4 near = float4(noise_corner(corner), noise_corner(corner + step.yxx), noise_corner(corner + step.xyx), noise_corner(corner + step.yyx));
    float4 far = float4(noise_corner(corner + step.xxy), noise_corner(corner + step.yxy), noise_corner(corner + step.xyy), noise_corner(corner + step.yyy));
    float4 between = lerp(near, far, within.z);
    float2 across = lerp(between.xz, between.yw, within.x);
    return lerp(across.x, across.y, within.y);
}

float4 main(ParticleToFragment particle) : SV_Target0 {
    float nearness = THE_NEARNESS.Load(int3(int2(particle.clip_position.xy), 0)).r;
    float behind = (nearness > 0.0 ? depth_of(nearness) : 1e9) - particle.depth;
    float deep = particle.deep_age_and_own.x;
    // A soft one thins out where it meets a surface; a hard one ends there.
    float shown = deep > 0.0 ? saturate(behind / deep + 0.5) : (behind > 0.0 ? 1.0 : 0.0);
    if (shown <= 0.0) discard;
    float covers;
    if (deep > 0.0) {
        // A puff: thick in its middle, its edges eaten into by noise that churns as it ages.
        float3 at = float3(particle.at * 1.6, particle.deep_age_and_own.y * 1.5) + particle.deep_age_and_own.z * 7.0;
        float churned = noise(at) * 0.6 + noise(at * 2.3 + 5.0) * 0.28 + noise(at * 5.1 + 9.0) * 0.12;
        float from_the_middle = length(particle.at);
        covers = smoothstep(0.0, 0.7, (1.0 - from_the_middle) + (churned - 0.6) * 1.2 * saturate(from_the_middle + 0.3))
               * saturate((1.0 - from_the_middle) * 4.0);
    } else {
        // Round across, and thinning out towards both ends.
        float across = particle.at.x, along = abs(particle.at.y);
        covers = (1.0 - across * across) * saturate((1.0 - along) * 3.0);
    }
    float opacity = saturate(covers * shown * particle.opacity);
    return float4(min(particle.light * opacity, 60000.0), opacity);
}
""".replace("THE_NEARNESS", PARTICLES_NEARNESS_BINDING)
)

#: The steps a splash's column is walked down in, and those halving the last.
_STEPS_DOWN = 14
_HALVINGS = 7

#: Finds where a drop falls on what the picture shows.
_WHERE_THEY_FALL_SLANG = f"""
// How far in front of what the picture shows there `p` is, below 0 behind it, with the pixel read.
// `outside` where the picture does not show there.
float in_front_by(float3 p, out int2 pixel, out bool outside) {{
    float4 clip = clip_of(p);
    float2 at = clip.xy / clip.w;
    outside = clip.w <= 0.0 || any(abs(at) >= 1.0);
    pixel = int2((at * 0.5 + 0.5) * picture_size);
    if (outside) return 0.0;
    float nearness = {PARTICLES_NEARNESS_BINDING}.Load(int3(pixel, 0)).r;
    return (nearness > 0.0 ? depth_of(nearness) : 1e9) - depth_along_the_view(p);
}}

// Where what falls down the column of the box `random` chooses meets what the picture shows, and its pixel.
bool falls_on(float3 random, float3 up, out float3 p, out int2 pixel) {{
    p = float3(0.0, 0.0, 0.0);
    pixel = int2(0, 0);
    float3 sides = max(area_and_lifetime.xyz, 1e-3);
    float3 chosen = (random - 0.5) * sides;
    // A column of the box, from its top to its bottom.
    float3 middle = counts.w != 0u ? around_the_eye(turned_as_placed(chosen) + placed[3].xyz, sides) : turned_as_placed(chosen) + placed[3].xyz;
    float tall = dot(sides, up);
    float center = counts.w != 0u ? dot(view.eye, up) : dot(placed[3].xyz, up);
    float3 foot = middle - up * dot(middle, up);
    float above = center + 0.5 * tall, below = above;
    bool outside;
    bool met = false;
    float before = -1.0;
    for (int step = 0; step <= {_STEPS_DOWN}; step++) {{
        float height = center + tall * (0.5 - float(step) / {_STEPS_DOWN}.0);
        float ahead = in_front_by(foot + up * height, pixel, outside);
        if (!outside && ahead <= 0.0 && before > 0.0) {{
            below = height;
            met = true;
            break;
        }}
        before = outside ? -1.0 : ahead;
        above = height;
    }}
    if (!met) return false;
    for (int halving = 0; halving < {_HALVINGS}; halving++) {{
        float height = 0.5 * (above + below);
        if (in_front_by(foot + up * height, pixel, outside) > 0.0) above = height; else below = height;
    }}
    p = foot + up * above;
    // Behind an edge rather than on a surface, or on one that does not face up.
    if (abs(in_front_by(p, pixel, outside)) > 0.1 + 0.01 * depth_along_the_view(p)) return false;
    return true;
}}
"""

#: Draws each splash, twelve corners apiece: on level ground a ring that widens over it, then the drops it
#: throws up.
SPLASHES_VERTEX_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + f"[[vk::binding({_FIRST + 2}, 0)]] Sampler2D {PARTICLES_NORMALS_BINDING};\n"
    + _LIT_IN_THE_AIR_SLANG
    + _WHERE_THEY_ARE_SLANG
    + _WHERE_THEY_FALL_SLANG
    + f"""
ParticleToFragment main(uint corner : SV_VulkanVertexID) {{
    uint splash = corner / 12u;
    if (splash >= splashes_and_seed.x || is_covered(counts.x + splash)) return not_drawn();
    float share;
    uint life = life_of_a_splash(splash, share);
    float3 up = up_of_the_scene(), p;
    int2 pixel;
    if (!falls_on(random3(splash, life, 5u), up, p, pixel)) return not_drawn();
    // Drawn smaller than the picture where the picture is rebuilt larger.
    uint wide_drawn, high_drawn;
    {PARTICLES_NORMALS_BINDING}.GetDimensions(wide_drawn, high_drawn);
    int2 drawn_at = int2((float2(pixel) + 0.5) / picture_size * float2(wide_drawn, high_drawn));
    float3 normal = {PARTICLES_NORMALS_BINDING}.Load(int3(drawn_at, 0)).xyz;
    if (dot(normal, normal) < 0.25) return not_drawn();
    normal = normalize(normal);
    if (dot(normal, up) < 0.6) return not_drawn();

    float3 own = random3(splash, life, 6u);
    float depth = depth_along_the_view(p);
    float wide = times_and_splash.z * (0.6 + 0.8 * own.x);
    // Smaller than a few pixels, it is told apart no more.
    float opacity = saturate(wide / pixel_at(depth) / 8.0 - 0.5) * left_by_the_haze(p);
    if (opacity < 0.01) return not_drawn();
    bool drops = corner % 12u >= 6u;
    // A ring runs over level ground alone: on a back or a tire a drop only bursts, into less.
    float level = smoothstep(0.85, 0.97, dot(normal, up));
    if (!drops) opacity *= level;
    if (opacity < 0.01) return not_drawn();
    wide *= lerp(0.4, 1.0, level);
    float3 sideways = normalize(cross(up, abs(view.forward.x) < 0.9 ? float3(1.0, 0.0, 0.0) : float3(0.0, 0.0, 1.0).yzx));
    float2 at = CORNERS[corner % 6u];
    float3 seen_along = way_from_the_eye(p);
    float3 placed_at;
    if (drops) {{
        float3 beside = normalize(cross(seen_along, up));
        placed_at = p + beside * at.x * 0.7 * wide + up * (at.y * 0.5 + 0.5) * 1.4 * wide;
    }} else {{
        float3 along = normalize(sideways - normal * dot(sideways, normal));
        placed_at = p + normal * 0.002 + (along * at.x + cross(normal, along) * at.y) * 0.5 * wide;
    }}
    ParticleToFragment output;
    output.clip_position = clip_of(placed_at);
    output.at = at;
    output.light = color_and_opacity.rgb * light_sent_from(p + up * 0.02, wide, seen_along, 0.5 * glow_onward_haze_and_splashes.y);
    output.opacity = opacity;
    output.depth = depth;
    output.deep_age_and_own = float3(drops ? 1.0 : 0.0, share, own.x + 10.0 * own.y);
    return output;
}}
"""
)

SPLASHES_FRAGMENT_SLANG = (
    f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + """
float4 main(ParticleToFragment splash) : SV_Target0 {
    float nearness = THE_NEARNESS.Load(int3(int2(splash.clip_position.xy), 0)).r;
    // The ring lies on the surface it fell on, which hides none of it.
    if (nearness > 0.0 && depth_of(nearness) < splash.depth - 0.15 - 0.02 * splash.depth) discard;
    float share = splash.deep_age_and_own.y, own = splash.deep_age_and_own.z;
    float covers = 0.0;
    float2 pixel = fwidth(splash.at);
    if (splash.deep_age_and_own.x > 0.5) {
        // Five drops thrown up and out, gone by half the splash's life.
        float flown = saturate(share * 2.0);
        for (int drop = 0; drop < 5; drop++) {
            float way = frac(own * (3.7 + float(drop)) + float(drop) * 0.618) * 2.0 - 1.0;
            float thrown = 0.55 + 0.45 * frac(own * (7.1 + 2.0 * float(drop)));
            float2 is_at = float2(way * flown * 0.85, -1.0 + 2.0 * thrown * 4.0 * flown * (1.0 - flown));
            float2 apart = (splash.at - is_at) / max(float2(0.09, 0.09), pixel);
            covers = max(covers, saturate(1.0 - dot(apart, apart)));
        }
        covers *= 1.0 - flown;
    } else {
        float pixel_across = max(pixel.x, pixel.y);
        float across = max(0.12, 1.5 * pixel_across);
        float from_the_ring = (length(splash.at) - (0.1 + 0.8 * sqrt(share))) / across;
        covers = saturate(1.0 - from_the_ring * from_the_ring) * (1.0 - share) * 0.5;
        // Seen so small or so flat that its middle fills, a ring looks like a square: it fades out first.
        covers *= saturate(1.5 - 6.0 * pixel_across);
    }
    float opacity = saturate(covers * splash.opacity);
    if (opacity <= 0.0) discard;
    return float4(min(splash.light * opacity, 60000.0), opacity);
}
""".replace("THE_NEARNESS", PARTICLES_NEARNESS_BINDING)
)

#: Draws each ripple, six corners apiece: a flat square over the water a drop fell on, as wide as the
#: ripple grows.
RIPPLES_VERTEX_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + _WHERE_THEY_ARE_SLANG
    + _WHERE_THEY_FALL_SLANG
    + """
ParticleToFragment main(uint corner : SV_VulkanVertexID) {
    uint number = corner / 6u;
    if (number >= splashes_and_seed.z || is_covered(counts.x + splashes_and_seed.x + number)) return not_drawn();
    float share;
    uint life = life_of_a_ripple(number, share);
    float3 up = up_of_the_scene(), p;
    int2 pixel;
    if (!falls_on(random3(number, life, 8u), up, p, pixel)) return not_drawn();
    float own = random3(number, life, 9u).x;
    float wide = ripple.z * (0.6 + 0.8 * own);
    // Rings thinner than a few pixels as they are seen, flat to the eye, shimmer: they fade out first.
    float3 seen_along = way_from_the_eye(p);
    float thin = 0.15 * wide * max(abs(dot(seen_along, up)), 0.02);
    float steep = ripple.y * saturate(thin / pixel_at(depth_along_the_view(p)) - 0.5);
    if (steep < 0.002) return not_drawn();
    float3 along = normalize(cross(up, up.y > 0.5 ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0)));
    float2 at = CORNERS[corner % 6u];
    float3 placed_at = p + (along * at.x + cross(up, along) * at.y) * 0.5 * wide;
    ParticleToFragment output;
    output.clip_position = clip_of(placed_at);
    output.at = at;
    output.light = along;
    output.opacity = steep;
    output.depth = depth_along_the_view(p);
    output.deep_age_and_own = float3(dot(p, up), share, own);
    return output;
}
"""
)

#: How a ripple leans the water it runs over: what it adds to the surface's own normal, which the
#: reflections are found by.
RIPPLES_FRAGMENT_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + """
float4 main(ParticleToFragment ring) : SV_Target0 {
    float2 pixel = ring.clip_position.xy;
    float nearness = THE_NEARNESS.Load(int3(int2(pixel), 0)).r;
    if (nearness <= 0.0) discard;
    float3 up = (view.flags & FLAG_Z_UP) != 0u ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
    // Only the surface the drop fell on, not what stands on it or lies below its edge.
    float3 shown = point_at(int2(pixel), depth_of(nearness));
    if (abs(dot(shown, up) - ring.deep_age_and_own.x) > 0.012 + 0.002 * ring.depth) discard;
    float share = ring.deep_age_and_own.y, from_the_middle = length(ring.at);
    // Three waves that run outward together and flatten as they go.
    float across = (from_the_middle - 0.85 * share) / 0.2;
    float lean = sin(across * 2.0 * PI) * exp(-across * across) * (1.0 - share) * (1.0 - share) * saturate(share * 10.0);
    lean *= saturate((1.0 - from_the_middle) * 6.0);
    float2 outward = ring.at / max(from_the_middle, 1e-3);
    float3 along = ring.light;
    return float4((along * outward.x + cross(up, along) * outward.y) * lean * ring.opacity, 0.0);
}
""".replace("THE_NEARNESS", PARTICLES_NEARNESS_BINDING)
)

#: Where a particle is told whether something stands over it, one after another along the texture's rows.
_TOLD_AT_SLANG = """
int3 told_at(uint number, uint wide) {
    uint texel = uint(ripple.w) + number;
    return int3(texel % wide, texel / wide, 0);
}
"""

#: Finds which of the particles, splashes and ripples falling now have something over them: a ray from each
#: goes up the way they fall, as far as the sky, or as the top of a box that stays where it is.
PARTICLES_COVERED_SLANG = (
    SCENE_RENDER_SHARED_SLANG
    + f"[[vk::binding({_FIRST}, 0)]] {_OF_BOTH_STAGES_SLANG}"
    + f"[[vk::binding({_FIRST + 2}, 0)]] RaytracingAccelerationStructure {PARTICLES_RAYS_SCENE_BINDING};\n"
    + f'[[vk::binding({_FIRST + 3}, 0)]] [format("rgba8")] RWTexture2D<float4> {PARTICLES_COVERED_WRITTEN_BINDING};\n'
    + _WHERE_THEY_ARE_SLANG
    + _WHERE_THEY_FALL_SLANG
    + _TOLD_AT_SLANG
    + f"""
// Where the particle, splash or ripple `number` is, and whether it is anywhere the eye may see.
bool is_at(uint number, float3 up, out float3 p) {{
    if (number < counts.x) {{
        p = particle_now(number).p;
        return depth_along_the_view(p) > 0.0;
    }}
    number -= counts.x;
    bool splash = number < splashes_and_seed.x;
    if (!splash) number -= splashes_and_seed.x;
    float share;
    uint life = splash ? life_of_a_splash(number, share) : life_of_a_ripple(number, share);
    int2 pixel;
    return falls_on(random3(number, life, splash ? 5u : 8u), up, p, pixel);
}}

[shader("compute")]
[numthreads({PARTICLES_IN_A_GROUP}, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {{
    uint number = invocation.x, wide, high;
    {PARTICLES_COVERED_WRITTEN_BINDING}.GetDimensions(wide, high);
    int2 at = told_at(number, wide).xy;
    if (number >= counts.x + splashes_and_seed.x + splashes_and_seed.z || at.y >= int(high)) return;
    float3 up = up_of_the_scene(), p;
    bool covered = false;
    if (is_at(number, up, p)) {{
        float3 falls = turned_as_placed(velocity_and_spread.xyz + 0.5 * pull_and_swirl.xyz * area_and_lifetime.w);
        RayDesc ray;
        ray.Origin = p;
        ray.Direction = -normalize(falls);
        // What a splash fell on does not cover it.
        ray.TMin = 0.02 + 1e-3 * depth_along_the_view(p);
        ray.TMax = 1e30;
        if (counts.w == 0u) {{
            float top = dot(placed[3].xyz, up);
            for (int side = 0; side < 3; side++) top += 0.5 * abs(dot(placed[side].xyz, up)) * area_and_lifetime[side];
            ray.TMax = max((top - dot(p, up)) / max(dot(ray.Direction, up), 1e-3), ray.TMin);
        }}
        RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
        query.TraceRayInline({PARTICLES_RAYS_SCENE_BINDING}, RAY_FLAG_NONE, 0xff, ray);
        query.Proceed();
        covered = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
    }}
    {PARTICLES_COVERED_WRITTEN_BINDING}[at] = float4(covered ? 1.0 : 0.0, 0.0, 0.0, 0.0);
}}
"""
)


def leaving_out_the_covered(vertex: str) -> str:
    """The vertex shader `vertex` of particles, splashes or ripples drawing none the rays found covered."""
    told = f"""{_TOLD_AT_SLANG}
[[vk::binding({_FIRST + 3}, 0)]] Sampler2D {PARTICLES_COVERED_BINDING};
bool is_covered(uint number) {{
    uint wide, high;
    {PARTICLES_COVERED_BINDING}.GetDimensions(wide, high);
    int3 at = told_at(number, wide);
    return at.y < int(high) && {PARTICLES_COVERED_BINDING}.Load(at).r > 0.5;
}}"""
    return vertex.replace("bool is_covered(uint number) { return false; }", told)
