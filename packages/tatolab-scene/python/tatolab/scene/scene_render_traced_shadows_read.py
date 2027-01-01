# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surfaces' reading of how much of the rect and disk lights' light the rays traced to them find
to arrive, as `scene_render_traced_shadow_shaders` leaves it."""

from __future__ import annotations

from .scene_render_color_pass_bindings import TRACED_SHADOWS_BINDING_NUMBER
from .scene_render_lights_by_tile import LIGHTS_BY_TILE_READ_SLANG

#: The bindings of the shares of the light a surface scatters and of the light it mirrors.
SCATTERED_SHARE_BINDING = "traced_scattered_share"
MIRRORED_SHARE_BINDING = "traced_mirrored_share"

_READ_AT_THE_FRAGMENT = "traced_shadows_reach(fragment.clip_position, fragment.camera_depth);"


def reading_no_traced_shadows(fragment: str) -> str:
    """The `fragment` of a see-through surface, which takes its lights' shadows from the atlas: the
    shares are those of the surface behind it, however close. None is found for a depth below 0."""
    assert fragment.count(_READ_AT_THE_FRAGMENT) == 1
    return fragment.replace(_READ_AT_THE_FRAGMENT, "traced_shadows_reach(fragment.clip_position, -1.0);")


#: Reads the shares at the fragment into what `AREA_LIGHTS_REACHING_SLANG` holds them in.
TRACED_SHADOWS_READ_SLANG = LIGHTS_BY_TILE_READ_SLANG + f"""
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER}, 0)]] Sampler2D {SCATTERED_SHARE_BINDING};
[[vk::binding({TRACED_SHADOWS_BINDING_NUMBER + 1}, 0)]] Sampler2D {MIRRORED_SHARE_BINDING};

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
    if (scattered.a == 0.0 || abs(abs(scattered.a) - depth) > 0.02 * depth + 1e-3) return;
    traced_faces = scattered.a > 0.0 ? EVERY_FACE_TRACED : THE_REST_TRACED;
    traced_shares[0] = scattered.rgb;
    traced_shares[1] = {MIRRORED_SHARE_BINDING}.Load(pixel).rgb;
    // The others are made up for with those that matter, whose shadow in the atlas is not theirs.
    if (traced_faces == EVERY_FACE_TRACED) take_up_the_lights_of_the_tile(pixel.xy, int2(int(width), int(height)));
}}
"""
