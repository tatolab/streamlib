# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang Scene Render's shadow passes draw with: the scene's corners as every pass places
them, each instance of a draw drawing them into its tile of a shadow atlas, and the fragment
stages writing what casts a shadow there."""

from __future__ import annotations

from .scene_render_color_pass_bindings import SHADOW_VIEWS_BINDING_NUMBER
from .scene_render_deformations import without_heights
from .scene_render_shaders import SCENE_RENDER_SHARED_SLANG, SCENE_RENDER_VERTEX_SLANG
from .scene_render_lights_casting_shadows import SHADOW_ATLAS_TILES
from .scene_render_shadows import (
    CARD_SHADOW_TILE_SIZE,
    FIRST_TILE_AFTER_THE_LIGHTS,
    SHADOW_TILE_SIZE,
    SHADOW_VIEWS_BINDING,
    TEXELS_PER_SHADOW_TILE,
)

#: Where every pass drawing the scene puts a corner on its picture, which the shadow pass puts
#: in its tile of the shadow atlas instead.
_THROUGH_THE_VIEW_SLANG = """    float4 at = float4(world, 1.0);
    output.clip_position = float4(dot(at, view.clip_column_0), dot(at, view.clip_column_1),
                                  dot(at, view.clip_column_2), dot(at, view.clip_column_3));
    // A perspective clip w is the distance ahead; an orthographic clip z runs 0 at near to 1 at
    // far.
    output.camera_depth = (view.flags & FLAG_ORTHOGRAPHIC) != 0u
                        ? view.near + output.clip_position.z * (view.far - view.near)
                        : output.clip_position.w;
    // The depth tested runs from 1 at near to 0 at far: a float is finest near 0, so surfaces
    // millimeters apart stay apart far off.
    output.clip_position.z = (view.flags & FLAG_ORTHOGRAPHIC) != 0u
                           ? 1.0 - output.clip_position.z
                           : view.near * (view.far - output.camera_depth) / (view.far - view.near);
    return output;
}"""
_MAIN_SIGNATURE_SLANG = "VertexToFragment main(Corner corner, uint vertex_index : SV_VulkanVertexID) {"
assert SCENE_RENDER_VERTEX_SLANG.count(_THROUGH_THE_VIEW_SLANG) == 1
assert SCENE_RENDER_VERTEX_SLANG.count(_MAIN_SIGNATURE_SLANG) == 1

#: The shadow pass's vertex stage: the scene's corners as every pass places them, each instance
#: drawing them through its tile's view into that tile of the shadow atlas, with their depth
#: along the view.
SCENE_RENDER_SHADOW_VERTEX_SLANG = SCENE_RENDER_VERTEX_SLANG.replace(
    _MAIN_SIGNATURE_SLANG,
    f"""[[vk::binding({SHADOW_VIEWS_BINDING_NUMBER}, 0)]] Sampler2D {SHADOW_VIEWS_BINDING};

// `output` at `at` through tile `tile`'s view, squeezed into that tile of the atlas; the
// fragment stage drops what lands outside it.
VertexToFragment into_its_shadow_tile(VertexToFragment output, float4 at, uint tile) {{
    uint first = view.light_count + {FIRST_TILE_AFTER_THE_LIGHTS}u + tile * {TEXELS_PER_SHADOW_TILE}u;
    float4 clip = float4(dot(at, texel_of({SHADOW_VIEWS_BINDING}, first)),
                         dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 1u)),
                         dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 2u)),
                         dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 3u)));
    float tiles = {SHADOW_ATLAS_TILES}.0;
    float2 placed = float2(float(tile % {SHADOW_ATLAS_TILES}u), float(tile / {SHADOW_ATLAS_TILES}u));
    clip.xy = (clip.xy + clip.w) / tiles + clip.w * (2.0 * placed / tiles - 1.0);
    output.clip_position = clip;
    output.camera_depth = dot(at, texel_of({SHADOW_VIEWS_BINDING}, first + 4u));
    output.shadow_tile = tile;
    return output;
}}

{_MAIN_SIGNATURE_SLANG}""",
).replace(
    _THROUGH_THE_VIEW_SLANG,
    """    return into_its_shadow_tile(output, float4(world, 1.0), tile);
}""",
)

#: The card shadow pass's vertex stage: a card has no height map.
SCENE_RENDER_CARD_SHADOW_VERTEX_SLANG = without_heights(SCENE_RENDER_SHADOW_VERTEX_SLANG)

#: The shadow pass's fragment stage: what casts a shadow, its depth along the view as
#: `1 / (1 + d)`. A camera card, a background, an occluder and a surface below half opacity cast
#: none, and a surface casts from either side.
SCENE_RENDER_SHADOW_FRAGMENT_SLANG = SCENE_RENDER_SHARED_SLANG + f"""
float main(VertexToFragment fragment) : SV_Target0 {{
    take_the_texture_coordinates(fragment, 1.0);
    uint2 tile = uint2(fragment.clip_position.xy) / {SHADOW_TILE_SIZE}u;
    if (tile.x != fragment.shadow_tile % {SHADOW_ATLAS_TILES}u
        || tile.y != fragment.shadow_tile / {SHADOW_ATLAS_TILES}u) discard;
    if (!stands_in_the_scene(fragment) || fragment.card != 0) discard;
    discard_what_its_material_cuts_away(fragment);
    if (blended_opacity(fragment) < 0.5) discard;
    return 1.0 / (1.0 + max(fragment.camera_depth, 0.0));
}}
"""

#: The card shadow pass's fragment stage: a card shadow's caster, cut out by its card's mask, as
#: its depth along the view as `1 / (1 + d)` and its card's shadow strength, which its record's
#: color holds.
SCENE_RENDER_CARD_SHADOW_FRAGMENT_SLANG = SCENE_RENDER_SHARED_SLANG + f"""
float2 main(VertexToFragment fragment) : SV_Target0 {{
    uint2 tile = uint2(fragment.clip_position.xy) / {CARD_SHADOW_TILE_SIZE}u;
    if (tile.x != fragment.shadow_tile % {SHADOW_ATLAS_TILES}u
        || tile.y != fragment.shadow_tile / {SHADOW_ATLAS_TILES}u) discard;
    if (fragment.card >= 0) discard;
    if (card_mask(uint(-fragment.card), card_st(fragment.texture_coordinates)) < 0.5) discard;
    return float2(1.0 / (1.0 + max(fragment.camera_depth, 0.0)), fragment.display_color.r);
}}
"""
