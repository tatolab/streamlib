# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The fragment stages Scene Render's depth and normals pass and its pick pass draw the scene's
corners with, after the vertex stage every pass places them with."""

from __future__ import annotations

from .scene_render_shaders import SCENE_RENDER_SHARED_SLANG

SCENE_RENDER_DEPTH_FRAGMENT_SLANG = SCENE_RENDER_SHARED_SLANG + """
// The roughness the reflections read a surface's reflection by, as the colour pass shades it:
// -1 for a glowing surface, which lights nothing and so is not reflected, and 1 for a camera
// card, whose video reflects nothing.
float reflected_roughness(VertexToFragment fragment) {
    if (fragment.card != 0) return 1.0;
    if (fragment.material < 0) return 0.5;
    uint record = material_record(fragment.material);
    float2 st = fragment.texture_coordinates;
    float3 glow = material_input(input_texel(record, 4), st).rgb;
    if (max(glow.r, max(glow.g, glow.b)) > 0.0) return -1.0;
    return saturate(material_input(input_texel(record, 3), st).x);
}

// What the depth and normals pass draws: each pixel's nearness, and its surface's normal with
// the roughness it reflects by in alpha.
struct DepthAndNormal {
    float nearness : SV_Target0;
    float4 normal : SV_Target1;
};

DepthAndNormal main(VertexToFragment fragment) {
    st_slopes = float4(ddx(fragment.texture_coordinates), ddy(fragment.texture_coordinates));
    discard_what_is_not_drawn(fragment);
    // A card's shadow is how light falls, a background is behind everything, and an occluder
    // is not seen: none is something drawn at a depth.
    if (!stands_in_the_scene(fragment)) discard;
    // A surface mostly see-through is the depth of what shows through it.
    if (blended_opacity(fragment) < 0.5) discard;
    float ahead = max(fragment.camera_depth, 1e-6);
    DepthAndNormal result;
    // Nearness, 1 at near and 0 at far, linear in inverse distance as a depth model's, for
    // either projection.
    result.nearness = saturate((1.0 / ahead - 1.0 / view.far) / (1.0 / view.near - 1.0 / view.far));
    // In world space, turned to the side the eye sees, as the colour pass lights it.
    float3 n = normalize(fragment.world_normal);
    if (dot(n, towards_the_eye(fragment)) < 0.0) n = -n;
    result.normal = float4(n, reflected_roughness(fragment));
    return result;
}
"""

SCENE_RENDER_PICK_FRAGMENT_SLANG = SCENE_RENDER_SHARED_SLANG + """
// Which mesh is drawn at each pixel, as the colour pass draws it: its index in the drawing plus
// one, and 0 where none is; then which copy of an instanced object it is of, plus one, and 0
// for a mesh drawn once.
float4 main(VertexToFragment fragment) : SV_Target0 {
    st_slopes = float4(ddx(fragment.texture_coordinates), ddy(fragment.texture_coordinates));
    discard_what_is_not_drawn(fragment);
    if (!stands_in_the_scene(fragment)) discard;
    return float4(fragment.mesh, fragment.copy, 0.0, 0.0);
}
"""
