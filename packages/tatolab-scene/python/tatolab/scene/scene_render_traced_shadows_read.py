# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surfaces' reading of how much of the rect and disk lights' light the rays traced to them find
to arrive, as `scene_render_traced_shadow_shaders` leaves it."""

from __future__ import annotations

from .scene_render_color_pass_bindings import TRACED_SHADOWS_BINDING_NUMBER

#: The bindings of the shares of the light a surface scatters and of the light it mirrors.
SCATTERED_SHARE_BINDING = "traced_scattered_share"
MIRRORED_SHARE_BINDING = "traced_mirrored_share"
#: Which lights make up most of what the surface at a pixel scatters, then mirrors, 16 of them a
#: channel, and what the rest of them send it: the depth it was found at, and the roughness.
WORTH_BINDINGS = ("lights_worth_scattering", "lights_worth_mirroring")
REST_BINDINGS = ("rest_scattered", "rest_mirrored")

_READ_AT_THE_FRAGMENT = "traced_shadows_reach(fragment.clip_position, fragment.camera_depth);"


def reading_no_traced_shadows(fragment: str) -> str:
    """The `fragment` of a see-through surface, which takes its lights' shadows from the atlas: the
    shares are those of the surface behind it, however close. None is found for a depth below 0."""
    assert fragment.count(_READ_AT_THE_FRAGMENT) == 1
    return fragment.replace(_READ_AT_THE_FRAGMENT, "traced_shadows_reach(fragment.clip_position, -1.0);")


#: Reads the shares at the fragment into what `AREA_LIGHTS_REACHING_SLANG` holds them in.
TRACED_SHADOWS_READ_SLANG = f"""
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER}, 0)]] Sampler2D {SCATTERED_SHARE_BINDING};
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER + 1}, 0)]] Sampler2D {MIRRORED_SHARE_BINDING};

[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER + 2}, 0)]] Sampler2D {WORTH_BINDINGS[0]};
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER + 3}, 0)]] Sampler2D {WORTH_BINDINGS[1]};
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER + 4}, 0)]] Sampler2D {REST_BINDINGS[0]};
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER + 5}, 0)]] Sampler2D {REST_BINDINGS[1]};

uint2 lights_held_in(float4 channels) {{
    uint4 each = uint4(channels + 0.5);
    return uint2(each.x | (each.y << 16u), each.z | (each.w << 16u));
}}

// Whether `found`, the depth shares were found at, is that of a surface `depth` ahead.
bool is_found_at(float found, float depth) {{
    return found != 0.0 && abs(abs(found) - depth) <= 0.02 * depth + 1e-3;
}}

// Takes up the shares found for the surface at `position` of the picture, `depth` ahead along the
// view: none where none were traced for the picture, or for this surface, as one seen through a
// see-through one in front of it, which reads its lights' shadows from the atlas. Their depth is below
// 0 where only the lights without a view there were traced.
void traced_shadows_reach(float4 position, float depth) {{
    if (!THE_LIGHTS_LIGHT || !THE_LIGHTS_CAST_SHADOWS) return;
    uint width, height;
    {SCATTERED_SHARE_BINDING}.GetDimensions(width, height);
    if (width <= 1u) return;
    int3 pixel = int3(int2(position.xy), 0);
    float4 scattered = {SCATTERED_SHARE_BINDING}.Load(pixel);
    bool of_this_surface = is_found_at(scattered.a, depth);
    if (!of_this_surface && depth > 0.0) {{
        // A fragment standing for a block of pixels lies at its middle, where another surface may be
        // in front or behind: the block's other pixels are those before it. The nearest in depth is
        // of the surface.
        int3 middle = pixel;
        for (int other = 1; other < 4; other++) {{
            int3 beside = int3(max(middle.xy - int2(other & 1, other >> 1), 0), 0);
            float4 there = {SCATTERED_SHARE_BINDING}.Load(beside);
            if (there.a == 0.0) continue;
            if (scattered.a != 0.0 && abs(abs(there.a) - depth) >= abs(abs(scattered.a) - depth)) continue;
            scattered = there;
            pixel = beside;
        }}
        of_this_surface = is_found_at(scattered.a, depth);
    }}
    if (A_FACES_SHADOW_IS_IN_THE_ATLAS && !of_this_surface) return;
    traced_faces = scattered.a > 0.0 ? EVERY_FACE_TRACED : THE_REST_TRACED;
    traced_shares[0] = scattered.rgb;
    traced_shares[1] = {MIRRORED_SHARE_BINDING}.Load(pixel).rgb;
    uint found_across, found_down;
    {REST_BINDINGS[0]}.GetDimensions(found_across, found_down);
    int3 at = int3(min(pixel.xy / max(int(width / found_across), 1), int2(found_across, found_down) - 1), 0);
    float4 rest = {REST_BINDINGS[0]}.Load(at);
    if (abs(rest.a - depth) > 0.02 * depth + 1e-3) return;
    worth[0] = lights_held_in({WORTH_BINDINGS[0]}.Load(at));
    worth[1] = lights_held_in({WORTH_BINDINGS[1]}.Load(at));
    rest_of_the_light[0] = rest.rgb;
    rest = {REST_BINDINGS[1]}.Load(at);
    rest_of_the_light[1] = rest.rgb;
    worth_at_the_roughness = rest.a;
}}
"""
