# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shaders adding a scene's rect and disk lights up for what its opaque surfaces left of them.

A surface deep in a scene of many lights is reached by most of them and lit by a few. So once
for a few pixels beside each other, one pass works out what every light at hand sends each way the surface
there sends light on, and keeps the few that matter; at each pixel of the picture a second adds those
up by the surface's own bumps, and takes what the rest send from the first.
"""

from __future__ import annotations

from .scene_render_area_lights_reaching import AREA_LIGHTS_TOLD_SLANG
from .scene_render_color_pass_bindings import SHADOW_VIEWS_BINDING_NUMBER, TRACED_SHADOWS_BINDING_NUMBER
from .scene_render_frame_passes import HDR_BRIGHTEST
from .scene_render_reflections import SHARE_SHOWN_SLANG
from .scene_render_shaders import SCENE_RENDER_SHADOW_READ_SLANG
from .scene_render_shadows import SHADOW_VIEWS_BINDING
from .scene_render_traced_shadow_shaders import PICKS_FRAGMENT_SLANG, TRACED_NEARNESS_BINDING, TRACED_NORMALS_BINDING
from .scene_render_traced_shadows_read import TRACED_SHADOWS_READ_SLANG

#: A light sending less than this much of all the light a surface sends the eye of every light is one of the rest.
WORTH_MORE_THAN = 0.02

#: What the surfaces left is read as, and which lights are worth adding up for it with what the rest send.
LEFT_BINDINGS = ("left_scattered", "left_mirrored", "left_by")
FEW_BINDINGS = ("few_lights", "more_of_the_few")
REST_BINDINGS = ("rest_scattered", "rest_mirrored")
# Past those the passes finding the traced shadows bind.
_FIRST_BINDING = TRACED_SHADOWS_BINDING_NUMBER + 5

#: Two numbers from 0 to 1 in one float, 12 bits each, which it holds whole, a way folded into two, and
#: three: both roughnesses, and the share the scene's reflections found. And a color with three more such
#: numbers of 8 bits: how bright the light beside what is left is, by steps of its exponent, and how much
#: of it is mirrored, as it is and were it even all around.
PACKING_SLANG = """
float brightness_of(float3 light) { return dot(light, float3(0.2126, 0.7152, 0.0722)); }

float step_of_brightness(float brightness) { return (log2(max(brightness, 1e-3)) + 10.0) / 26.0; }

float brightness_of_step(float at) { return exp2(at * 26.0 - 10.0); }

float3 packed_beside(float3 color, float3 three) {
    return float3(f32tof16(max(color, 0.0)) * 256u + uint3(round(saturate(three) * 255.0)));
}

float3 unpacked_color(float3 both) { return f16tof32(uint3(both) >> 8u); }

float3 unpacked_beside(float3 both) { return float3(uint3(both) & 255u) / 255.0; }

float packed(float2 pair) {
    float2 steps = round(saturate(pair) * 4095.0);
    return steps.x * 4096.0 + steps.y;
}

float2 unpacked(float both) {
    float high = floor(both / 4096.0);
    return float2(high, both - high * 4096.0) / 4095.0;
}

float packed_three(float3 three) {
    float3 steps = round(saturate(three) * float3(511.0, 255.0, 127.0));
    return (steps.x * 256.0 + steps.y) * 128.0 + steps.z;
}

float3 unpacked_three(float all) {
    uint whole = uint(all);
    return float3(float(whole >> 15u), float((whole >> 7u) & 255u), float(whole & 127u)) / float3(511.0, 255.0, 127.0);
}

float packed_way(float3 n) {
    n /= abs(n.x) + abs(n.y) + abs(n.z);
    float2 folded = n.z >= 0.0 ? n.xy : (1.0 - abs(n.yx)) * select(n.xy >= 0.0, 1.0, -1.0);
    return packed(folded * 0.5 + 0.5);
}

float3 unpacked_way(float both) {
    float2 folded = unpacked(both) * 2.0 - 1.0;
    float3 n = float3(folded, 1.0 - abs(folded.x) - abs(folded.y));
    if (n.z < 0.0) n.xy = (1.0 - abs(n.yx)) * select(n.xy >= 0.0, 1.0, -1.0);
    return normalize(n);
}
"""

_THE_LIGHTS_CAST_SHADOWS = "static const bool THE_LIGHTS_CAST_SHADOWS = true;\n"

_LANDING_SLANG = (
    PICKS_FRAGMENT_SLANG[: PICKS_FRAGMENT_SLANG.index("// Four numbers from 0 to 1 for the pixel this frame")]
    + _THE_LIGHTS_CAST_SHADOWS
    + TRACED_SHADOWS_READ_SLANG
    + PACKING_SLANG
    + "".join(f"[[vk::binding({_FIRST_BINDING + at}, 0)]] Sampler2D {name};\n" for at, name in enumerate(LEFT_BINDINGS))
    + f"""
// The ways a surface sends the lamps' light on: it scatters it, mirrors it off what lies under, and
// mirrors it off a film over that, each by a normal and, for those that mirror, a roughness.
static const uint WAYS = 3u;
static float3 sends_on[WAYS];
static float3 facing[WAYS];
static float rough[WAYS];

// Takes up what the surface at `pixel` left; whether it left anything.
bool left_at(int2 pixel) {{
    float4 scattered = {LEFT_BINDINGS[0]}.Load(int3(pixel, 0));
    float4 mirrored = {LEFT_BINDINGS[1]}.Load(int3(pixel, 0));
    mirrored.rgb = unpacked_color(mirrored.rgb);
    if (all(scattered <= 0.0) && all(mirrored.rgb <= 0.0)) return false;
    float4 by = {LEFT_BINDINGS[2]}.Load(int3(pixel, 0));
    float3 roughness_and_found = unpacked_three(by.w);
    sends_on[0] = scattered.rgb;
    sends_on[1] = mirrored.rgb;
    sends_on[2] = scattered.aaa;
    for (uint way = 0u; way < WAYS; way++) facing[way] = unpacked_way(by[way]);
    rough[0] = -1.0;
    rough[1] = roughness_and_found.x;
    rough[2] = roughness_and_found.y;
    reflections_found = roughness_and_found.z;
    return true;
}}

// The pixels each way that share one finding of the lights, and the one of them it is found for.
int found_each_way() {{ return 2 * int(pixels_each_way); }}
int2 found_for(int2 at) {{ return min(at * found_each_way() + found_each_way() / 2, int2(picture_size) - 1); }}

static float3 along_the_view;
static float depth_there;

// Begins with the surface that left its light at `pixel`. It may lie behind what the picture's depth is
// of, a cut-out such as a railing or glass: its own depth, rounder, is then the one it left.
void begin_at(int2 pixel) {{
    depth_there = depth_of({TRACED_NEARNESS_BINDING}.Load(int3(pixel, 0)).r);
    float left_at_depth = {LEFT_BINDINGS[1]}.Load(int3(pixel, 0)).a;
    if (abs(depth_there - left_at_depth) > 0.002 * left_at_depth) depth_there = left_at_depth;
    float3 p = point_at(pixel, depth_there);
    along_the_view = normalize(ray_origin.w > 0.5 ? view.eye - p : -view.forward);
    float3 n = normalize({TRACED_NORMALS_BINDING}.Load(int3(pixel, 0)).xyz);
    area_lights_reach(p, dot(n, along_the_view) < 0.0 ? -n : n);
}}

float3x3 turned_to(uint way) {{
    return turned_to_a_closure(facing[way], way == 0u ? facing[way] : along_the_view, rough[way]);
}}
"""
)

#: Finds, once for each two pixels each way the shadows are traced at, which lights are worth adding up each way, 24 of
#: them a channel, and what the rest send, with the depth of the surface it is for, below 0 where none is.
FEW_LIGHTS_FRAGMENT_SLANG = (
    _LANDING_SLANG
    + f"""
struct FewLights {{
    float4 few : SV_Target0;
    float4 more : SV_Target1;
    float4 rest_scattered : SV_Target2;
    float4 rest_mirrored : SV_Target3;
}};

static float3 sent[WAYS][MOST_LIGHTS_AT_HAND];

float4 in_channels(uint3 words) {{
    return float4(words.x & 0xffffffu, (words.x >> 24u) | ((words.y & 0xffffu) << 8u),
                  (words.y >> 16u) | ((words.z & 0xffu) << 16u), words.z >> 8u);
}}

FewLights main(float4 position : SV_Position) {{
    FewLights found;
    found.few = found.more = found.rest_mirrored = float4(0.0, 0.0, 0.0, 0.0);
    found.rest_scattered = float4(0.0, 0.0, 0.0, -1.0);
    int2 pixel = found_for(int2(position.xy));
    begin_at(pixel);
    if (!left_at(pixel)) return found;
    traced_faces = EVERY_FACE_TRACED;
    uint2 lands[WAYS];
    float all_sent = 0.0;
    [loop]
    for (uint way = 0u; way < WAYS; way++) {{
        lands[way] = uint2(0u, 0u);
        if (all(sends_on[way] <= 0.0)) continue;
        float3x3 to_the_cosine = turned_to(way);
        if (any(landing_on != facing[way])) find_the_faces_landing_on(facing[way]);
        for (uint word = 0u; word < WORDS_AT_HAND; word++) {{
            lands[way][word] = landing_at_hand[word];
            uint left = landing_at_hand[word];
            while (left != 0u) {{
                uint light = word * 32u + firstbitlow(left);
                left &= left - 1u;
                float3 by_it = sent_by_a_face<LightsAtHand>(light, to_the_cosine);
                sent[way][light] = by_it;
                all_sent += brightness_of(by_it * sends_on[way]);
            }}
        }}
    }}
    float3 rest[WAYS];
    for (uint way = 0u; way < WAYS; way++) {{
        rest[way] = float3(0.0, 0.0, 0.0);
        for (uint word = 0u; word < WORDS_AT_HAND; word++) {{
            uint left = lands[way][word];
            while (left != 0u) {{
                uint light = word * 32u + firstbitlow(left);
                uint its_bit = left & (~left + 1u);
                left &= left - 1u;
                float3 by_it = sent[way][light];
                if (brightness_of(by_it * sends_on[way]) > {WORTH_MORE_THAN!r} * all_sent) continue;
                // One that casts no shadow is not dimmed by the share the rest are.
                if (any(by_it > 0.0) && !is_traced<LightsAtHand>(light)) continue;
                lands[way][word] &= ~its_bit;
                rest[way] += by_it;
            }}
        }}
    }}
    found.few = in_channels(uint3(lands[0], lands[1].x));
    found.more = in_channels(uint3(lands[1].y, lands[2]));
    found.rest_scattered = float4(rest[0], depth_there);
    found.rest_mirrored = float4(rest[1], dot(rest[2], float3(1.0 / 3.0)));
    for (uint word = 0u; word < WORDS_AT_HAND; word++) area_lights_to_choose_from += countbits(faces_at_hand[word]);
{AREA_LIGHTS_TOLD_SLANG}
    return found;
}}
"""
)


def _in_the_shadows_of_the_atlas(slang: str) -> str:
    """`slang`, which finds rays' shares of light and so leaves its shadows out, reading them as the
    surfaces do: no ray was traced for what lies behind glass or a cut-out."""
    views = f"[[vk::binding({SHADOW_VIEWS_BINDING_NUMBER}, 0)]] Sampler2D {SHADOW_VIEWS_BINDING};\n"
    first = slang.index("// The shares are of the light before its shadow.")
    reading_none = slang[first : slang.index("}\n", first) + 2]
    for left_out in (views, _THE_LIGHTS_CAST_SHADOWS):
        if slang.count(left_out) != 1:
            raise ValueError(f"the lights' reading holds {left_out!r} {slang.count(left_out)} times")
        slang = slang.replace(left_out, "")
    return slang.replace(reading_none, SCENE_RENDER_SHADOW_READ_SLANG)


#: Adds to the picture what the lights land on what the surface at each pixel left.
LANDING_FRAGMENT_SLANG = (
    _in_the_shadows_of_the_atlas(_LANDING_SLANG)
    + "".join(
        f"[[vk::binding({_FIRST_BINDING + len(LEFT_BINDINGS) + at}, 0)]] Sampler2D {name};\n"
        for at, name in enumerate((*FEW_BINDINGS, *REST_BINDINGS))
    )
    + SHARE_SHOWN_SLANG
    + f"""
struct Landed {{
    float4 light : SV_Target0;
    float4 shown_as_it_arrives : SV_Target1;
}};

// How much of its light the surface at `pixel` mirrors, with the lamps' `landed` added to what it left beside,
// of which it mirrors `landed_mirrored`: none where it tells nothing of it.
float share_mirrored(int2 pixel, float landed, float landed_mirrored) {{
    float3 told = unpacked_beside({LEFT_BINDINGS[1]}.Load(int3(pixel, 0)).rgb);
    if (all(told <= 0.0)) return 0.0;
    float beside = brightness_of_step(told.x);
    return saturate(max((told.y * beside + landed_mirrored) / (beside + landed), told.z));
}}

uint3 held_in(float4 channels) {{
    uint4 each = uint4(channels);
    return uint3(each.x | (each.y << 24u), (each.y >> 8u) | (each.z << 16u), (each.z >> 16u) | (each.w << 8u));
}}

// What the lights of `to_add` and the `rest` send on the way `way`, each in its shadow: one loop
// for every surface, as a second costs each pixel though it takes none of it.
float3 landing(uint way, uint2 to_add, float3 rest) {{
    float3x3 to_the_cosine = turned_to(way);
    float3 traced = rest;
    float3 whole = float3(0.0, 0.0, 0.0);
    [loop]
    for (uint word = 0u; word < WORDS_AT_HAND; word++) {{
        uint left = to_add[word];
        [loop]
        while (left != 0u) {{
            uint light = word * 32u + firstbitlow(left);
            left &= left - 1u;
            float3 by_it = sent_by_a_face<LightsAtHand>(light, to_the_cosine);
            if (is_traced<LightsAtHand>(light)) traced += by_it;
            else if (any(by_it > 0.0)) whole += by_it * left_by_the_shadow_of_a_face<LightsAtHand>(light);
        }}
    }}
    return whole + traced * traced_shares[way == 0u ? 0 : 1];
}}

// How far apart the normals of two surfaces may be for the lights worth adding for one to be the other's.
float how_far_bent_alike(uint way, float roughness) {{ return way == 0u ? 0.25 : 0.02 + 0.4 * roughness; }}

Landed main(float4 position : SV_Position) {{
    Landed landed;
    landed.light = landed.shown_as_it_arrives = float4(0.0, 0.0, 0.0, 0.0);
    int2 pixel = int2(position.xy);
    begin_at(pixel);
    traced_shadows_reach(position, depth_there);
    if (!left_at(pixel)) {{
        landed.shown_as_it_arrives.g = share_mirrored(pixel, 0.0, 0.0);
        if (landed.shown_as_it_arrives.g <= 0.0) discard;
        return landed;
    }}
    float3 own_sends_on[WAYS] = sends_on;
    float3 own_facing[WAYS] = facing;
    float own_rough[WAYS] = rough;
    float own_reflections_found = reflections_found;
    uint first_way = any(sends_on[0] > 0.0) ? 0u : 1u;
    // The lights found nearest the pixel, or for a surface more like its own of the three beside.
    int each_way = found_each_way();
    int2 last = max(int2(picture_size) / each_way, 1) - 1, own_cell = min(pixel / each_way, last), at = own_cell;
    int2 beside = select(pixel - own_cell * each_way >= each_way / 2, 1, -1);
    float4 by_the_rest = float4(0.0, 0.0, 0.0, -1.0);
    bool found = false;
    for (uint cell = 0u; cell < 4u && !found; cell++) {{
        at = own_cell + int2(int(cell & 1u), int(cell >> 1u)) * beside;
        if (any(at < 0) || any(at > last)) continue;
        by_the_rest = {REST_BINDINGS[0]}.Load(int3(at, 0));
        // On one plane with it: the lights of a wall are not those of a rail a hand's breadth ahead of it.
        float3 apart = point_at(found_for(at), by_the_rest.a) - lit_position;
        if (by_the_rest.a <= 0.0 || abs(dot(apart, lit_surface_normal)) > 0.002 * depth_there + 0.005) continue;
        found = left_at(found_for(at)) && any(sends_on[first_way] > 0.0)
             && length(facing[first_way] - own_facing[first_way]) < how_far_bent_alike(first_way, own_rough[first_way]);
    }}
    float4 mirrored_of_the_rest = {REST_BINDINGS[1]}.Load(int3(at, 0));
    float3 found_facing[WAYS] = facing;
    float found_rough[WAYS] = rough;
    bool found_on[WAYS] = {{any(sends_on[0] > 0.0), any(sends_on[1] > 0.0), any(sends_on[2] > 0.0)}};
    sends_on = own_sends_on;
    facing = own_facing;
    rough = own_rough;
    reflections_found = own_reflections_found;
    // What lies behind glass or a cut-out, whose normal is the one held.
    if (traced_faces == NO_FACE_TRACED) lit_surface_normal = facing[first_way];
    uint3 few = held_in({FEW_BINDINGS[0]}.Load(int3(at, 0))), more = held_in({FEW_BINDINGS[1]}.Load(int3(at, 0)));
    uint2 few_of[WAYS] = {{few.xy, uint2(few.z, more.x), more.yz}};
    float3 rest_of[WAYS] = {{by_the_rest.rgb, mirrored_of_the_rest.rgb, mirrored_of_the_rest.aaa}};
    float3 light = float3(0.0, 0.0, 0.0);
    float light_mirrored = 0.0;
    [loop]
    for (uint way = 0u; way < WAYS; way++) {{
        if (all(sends_on[way] <= 0.0)) continue;
        // A surface bent or polished away from the one they were found for may be lit by any other,
        // and where no share was traced each light has a shadow of its own.
        bool alike = found && traced_faces != NO_FACE_TRACED && found_on[way]
                  && length(facing[way] - found_facing[way]) < how_far_bent_alike(way, rough[way])
                  && abs(rough[way] - found_rough[way]) < 0.1;
        uint2 to_add = few_of[way];
        if (!alike) {{
            if (any(landing_on != facing[way])) find_the_faces_landing_on(facing[way]);
            to_add = uint2(landing_at_hand[0], landing_at_hand[1]);
        }}
        area_lights_to_choose_from += countbits(to_add.x) + countbits(to_add.y);
        float3 sent_on = sends_on[way] * landing(way, to_add, alike ? rest_of[way] : float3(0.0, 0.0, 0.0));
        light += sent_on;
        if (way > 0u) light_mirrored += brightness_of(sent_on) * share_shown_by(rough[way]);
    }}
{AREA_LIGHTS_TOLD_SLANG}
    landed.light.rgb = min(light, {HDR_BRIGHTEST!r});
    landed.shown_as_it_arrives.g = share_mirrored(pixel, brightness_of(light), light_mirrored);
    return landed;
}}
"""
)
