# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How the colour pass lights a scene from a rect or disk light: across the light's whole face.

The light a polygon sends towards the eye off a GGX surface is integrated with linearly
transformed cosines (Heitz, Dupuy, Hill and Neubelt, "Real-Time Polygonal-Light Shading with
Linearly Transformed Cosines", 2016): a 3x3 matrix, looked up by the surface's roughness and
the angle it is seen at, turns the polygon into the space where the lobe is a plain cosine, and
the cosine's integral over a polygon has a closed form. The part of the polygon below the
surface's horizon is left out as Hill and Heitz do in "Real-Time Area Lighting: a Journey from
Research to Production" (2016): by the horizon-clipped light of a sphere with the same vector
form factor, with the sphere's closed form Lagarde and de Rousiers give in "Moving Frostbite to
Physically Based Rendering" (2014). A disk is integrated as a regular octagon of the same area.
A rect light's image colours its light by the image's texel where the polygon's plane is
nearest the shaded point, read from the mip level its distance blurs it to, as Heitz et al. do.

The matrices are fitted ahead of time by `scripts/fit_area_light_table.py`, which writes
`area_light_table.f16`: 64 x 64 texels of four 16-bit floats, a row for each angle and a column
for each roughness.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

import numpy

from . import _native
from .scene_render_atlas import ATLAS_CHANNEL_TYPES, FULL_SCREEN_TRIANGLE_SLANG, STAGED_USAGE, write_texels_into
from .scene_render_environment import DFG_BINDING

#: How many texels the table has along each side: one column for each roughness from 0 to 1,
#: one row for each angle, by `sqrt(1 - cos)` from 0 to 1.
AREA_LIGHT_TABLE_SIDE = 64
#: The table's texels, as the fit writes them.
AREA_LIGHT_TABLE_FILE = Path(__file__).with_name("area_light_table.f16")
#: The format the table is drawn into and read through.
AREA_LIGHT_TABLE_FORMAT = "rgba16_float"
#: The binding the colour pass reads the table through.
AREA_LIGHT_TABLE_BINDING = "area_light_table"
#: The table, drawn into once and then only read.
_HELD_USAGE = ["render_attachment", "texture_binding"]
#: How many corners a disk light is integrated as.
DISK_CORNERS = 8
#: The binding the table's copy into the texture it is read through reads the written table by.
WRITTEN_TABLE_BINDING = "written_area_light_table"

_COPY_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {WRITTEN_TABLE_BINDING};
float4 main(float4 position : SV_Position) : SV_Target0 {{
    return {WRITTEN_TABLE_BINDING}.Load(int3(int2(position.xy), 0));
}}
"""


def area_light_table() -> numpy.ndarray:
    """The fitted table: for each row of angle and column of roughness, the four entries of
    the inverse matrix that are not 0 or 1, as `(m00, m02, m20, m22)`."""
    texels = numpy.fromfile(AREA_LIGHT_TABLE_FILE, dtype="<f2")
    return texels.reshape(AREA_LIGHT_TABLE_SIDE, AREA_LIGHT_TABLE_SIDE, 4)


class AreaLightTable:
    """The table on the GPU, drawn the first time a drawing is taken up and kept for the
    node's life."""

    def __init__(self, gpu: Any) -> None:
        self._copy = gpu.create_graphics_kernel(
            color_attachment_formats=[AREA_LIGHT_TABLE_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=_COPY_SLANG,
            label="scene-render-area-light-table",
        )
        self._held: Any = None

    def binding(self, gpu: Any) -> "dict[str, Any]":
        """The colour pass's binding of the table, drawn first if it is not yet. Raises
        `RuntimeError` when the GPU refuses a texture, leaving nothing held."""
        if self._held is None:
            side = AREA_LIGHT_TABLE_SIDE
            held = gpu.acquire_texture(side, side, AREA_LIGHT_TABLE_FORMAT, _HELD_USAGE)
            try:
                staged = gpu.acquire_texture(side, side, AREA_LIGHT_TABLE_FORMAT, STAGED_USAGE)
                try:
                    write_texels_into(
                        staged,
                        area_light_table().tobytes(),
                        side,
                        side,
                        ATLAS_CHANNEL_TYPES[AREA_LIGHT_TABLE_FORMAT],
                    )
                    self._copy.draw(
                        bindings={WRITTEN_TABLE_BINDING: staged},
                        color_targets=[held],
                        extent=(side, side),
                        vertex_count=3,
                        color_target_mip_levels=[0],
                    )
                finally:
                    staged.close()
            except Exception:
                held.close()
                raise
            self._held = held
        return {AREA_LIGHT_TABLE_BINDING: self._held}


#: The colour pass's reading of a rect or disk light, with `THE_AREA_LIGHT_TABLE_NUMBER` for the
#: table's binding. It reads the records, the atlas and the DFG table the colour pass declares
#: before it.
AREA_LIGHT_SLANG = (
    """
[[vk::binding(THE_AREA_LIGHT_TABLE_BINDING_NUMBER, 0)]] Sampler2D THE_AREA_LIGHT_TABLE_BINDING;
static const uint DISK_CORNERS = THE_DISK_CORNERS;
static const float ATLAS_MOST_LEVEL = THE_ATLAS_MOST_LEVEL;

// The edge from `from` to `to`, two directions to its ends, as its share of the vector form
// factor: their cross product times Hill and Heitz's fit of the arc over its sine, over 2 pi.
float3 edge_form_factor(float3 from, float3 to) {
    float x = dot(from, to);
    float y = abs(x);
    float a = 0.8543985 + (0.4965155 + 0.0145206 * y) * y;
    float b = 3.4175940 + (4.1616724 + y) * y;
    float v = a / b;
    float arc_over_sine = x > 0.0 ? v : 0.5 * rsqrt(max(1.0 - x * x, 1e-7)) - v;
    return cross(from, to) * arc_over_sine;
}

// The form factor of what of a light with vector form factor `f` is above the horizon: that of
// the sphere seen with the same vector form factor, by Lagarde and de Rousiers' closed form.
float horizon_clipped(float3 f) {
    float sin_sigma_squared = min(length(f), 0.9999);
    if (sin_sigma_squared < 1e-7) return 0.0;
    float cos_theta = clamp(f.z / length(f), -1.0, 1.0);
    if (cos_theta * cos_theta > sin_sigma_squared) {
        return max(cos_theta, 0.0) * sin_sigma_squared;
    }
    float sin_theta = sqrt(1.0 - cos_theta * cos_theta);
    float cot_sigma = sqrt(1.0 / sin_sigma_squared - 1.0);
    float y = -cot_sigma * cos_theta / sin_theta;
    float sin_theta_sqrt_y = sin_theta * sqrt(max(1.0 - y * y, 0.0));
    return max(((cos_theta * acos(y) - cot_sigma * sin_theta_sqrt_y) * sin_sigma_squared
                + atan(sin_theta_sqrt_y / cot_sigma)) / PI, 0.0);
}

// The vector form factor of the polygon of `count` corners, each from the shaded point in the
// frame whose z is the normal, after `(m.x, m.y, m.z, m.w)` takes each to the cosine's space as
// the matrix ((m.x, 0, m.y), (0, 1, 0), (m.z, 0, m.w)).
float3 transformed_form_factor(float3 corners[8], uint count, float4 m) {
    float3 first = float3(0.0, 0.0, 0.0);
    float3 previous = float3(0.0, 0.0, 0.0);
    float3 f = float3(0.0, 0.0, 0.0);
    for (uint corner = 0u; corner < count; corner++) {
        float3 c = corners[corner];
        float3 taken = normalize(float3(m.x * c.x + m.y * c.z, c.y, m.z * c.x + m.w * c.z));
        if (corner == 0u) {
            first = taken;
        } else {
            f += edge_form_factor(previous, taken);
        }
        previous = taken;
    }
    f += edge_form_factor(previous, first);
    return f;
}

// The colour of a rect light's image, `rectangle` in the atlas, as the light that reaches the
// shaded point carries it: its texel where the plane of the light's first, second and fourth
// corners `c0`, `c1`, `c3` is nearest the shaded point at the origin, blurred by how far the
// plane is for its size.
float3 light_image_colour(float3 c0, float3 c1, float3 c3, float4 rectangle, bool srgb) {
    float3 along = c1 - c0;
    float3 up = c3 - c0;
    float3 across = cross(along, up);
    float area_squared = max(dot(across, across), 1e-12);
    float distance_by_area = dot(across, c0);
    float3 nearest = distance_by_area * across / area_squared - c0;
    float along_squared = max(dot(along, along), 1e-12);
    float along_up = dot(along, up);
    float3 up_alone = up - along * along_up / along_squared;
    float2 uv;
    uv.y = dot(up_alone, nearest) / max(dot(up_alone, up_alone), 1e-12);
    uv.x = (dot(along, nearest) - along_up * uv.y) / along_squared;
    uv = saturate(uv);
    uint atlas_width;
    uint atlas_height;
    atlas.GetDimensions(atlas_width, atlas_height);
    float texels = max(rectangle.z * float(atlas_width), rectangle.w * float(atlas_height));
    float far_for_its_size = abs(distance_by_area) / pow(area_squared, 0.75);
    float level = min(log2(1.0 + texels * far_for_its_size), ATLAS_MOST_LEVEL);
    // USD lays the image's coordinates (0, 0), its bottom left, at the light's +X, +Y corner and
    // (1, 1) at its -X, -Y corner; the atlas's rows run from an image's top.
    float2 within = float2(1.0 - uv.x, uv.y);
    float3 texel = atlas.SampleLevel(rectangle.xy + within * rectangle.zw, level).rgb;
    if (srgb) texel = float3(srgb_to_linear(texel.r), srgb_to_linear(texel.g), srgb_to_linear(texel.b));
    return texel;
}

// The light reflected towards the eye from the rect or disk light whose record starts at `at`,
// sending `radiance` from every point of its face, at `p` facing `n` seen along `v`. A disk is
// what `disk` says.
float3 area_light_reflected(uint at, bool disk, float3 p, float3 n, float3 v, float3 radiance,
                            float3 diffuse, float3 f0, float roughness) {
    float3 centre = texel_of(records, at + 2).xyz;
    float3 facing = texel_of(records, at + 3).xyz;
    float4 across_and_srgb = texel_of(records, at + 4);
    float3 across = across_and_srgb.xyz;
    float3 up = texel_of(records, at + 5).xyz;
    float4 image = texel_of(records, at + 6);
    // A light shines from its front only.
    if (dot(p - centre, facing) <= 0.0) return float3(0.0, 0.0, 0.0);
    // The frame the table is fitted in: z the normal, and the eye in the xz plane.
    float n_dot_v = saturate(dot(n, v));
    float3 t1 = v - n * dot(v, n);
    if (dot(t1, t1) < 1e-8) {
        t1 = abs(n.x) < 0.9 ? cross(n, float3(1.0, 0.0, 0.0)) : cross(n, float3(0.0, 1.0, 0.0));
    }
    t1 = normalize(t1);
    float3 t2 = cross(n, t1);
    // Counter-clockwise about the light's +Z, so the vector form factor points at the light
    // from in front of it.
    float3 corners[8];
    uint count = 4u;
    if (disk) {
        count = DISK_CORNERS;
        // A regular polygon of the disk's area.
        float stretch = sqrt(2.0 * PI / (float(DISK_CORNERS) * sin(2.0 * PI / float(DISK_CORNERS))));
        for (uint corner = 0u; corner < DISK_CORNERS; corner++) {
            float angle = 2.0 * PI * float(corner) / float(DISK_CORNERS);
            corners[corner] = centre + stretch * (cos(angle) * across + sin(angle) * up);
        }
    } else {
        corners[0] = centre - across - up;
        corners[1] = centre + across - up;
        corners[2] = centre + across + up;
        corners[3] = centre - across + up;
    }
    for (uint corner = 0u; corner < count; corner++) {
        float3 d = corners[corner] - p;
        corners[corner] = float3(dot(d, t1), dot(d, t2), dot(d, n));
    }
    float2 table_at = float2(roughness, sqrt(1.0 - n_dot_v));
    table_at = table_at * ((THE_AREA_LIGHT_TABLE_SIDE - 1.0) / THE_AREA_LIGHT_TABLE_SIDE)
             + 0.5 / THE_AREA_LIGHT_TABLE_SIDE;
    float4 m = THE_AREA_LIGHT_TABLE_BINDING.SampleLevel(table_at, 0.0);
    float scattered = horizon_clipped(transformed_form_factor(corners, count, float4(1.0, 0.0, 0.0, 1.0)));
    float reflected_share = horizon_clipped(transformed_form_factor(corners, count, m));
    float3 scattered_light = radiance;
    float3 reflected_light = radiance;
    if (!disk && image.z > 0.0) {
        bool srgb = across_and_srgb.w > 0.5;
        scattered_light *= light_image_colour(corners[0], corners[1], corners[3], image, srgb);
        float3 c0 = float3(m.x * corners[0].x + m.y * corners[0].z, corners[0].y,
                           m.z * corners[0].x + m.w * corners[0].z);
        float3 c1 = float3(m.x * corners[1].x + m.y * corners[1].z, corners[1].y,
                           m.z * corners[1].x + m.w * corners[1].z);
        float3 c3 = float3(m.x * corners[3].x + m.y * corners[3].z, corners[3].y,
                           m.z * corners[3].x + m.w * corners[3].z);
        reflected_light *= light_image_colour(c0, c1, c3, image, srgb);
    }
    float2 dfg = THE_DFG_BINDING.SampleLevel(float2(n_dot_v, roughness), 0.0).xy;
    float3 compensation = 1.0 + f0 * (1.0 / max(dfg.x + dfg.y, 1e-4) - 1.0);
    return diffuse * scattered_light * scattered
         + reflected_light * reflected_share * (f0 * dfg.x + dfg.y) * compensation;
}
"""
    .replace("THE_AREA_LIGHT_TABLE_SIDE", f"{AREA_LIGHT_TABLE_SIDE}.0")
    .replace("THE_AREA_LIGHT_TABLE_BINDING_NUMBER", "THE_AREA_LIGHT_TABLE_NUMBER")
    .replace("THE_AREA_LIGHT_TABLE_BINDING", AREA_LIGHT_TABLE_BINDING)
    .replace("THE_DFG_BINDING", DFG_BINDING)
    .replace("THE_DISK_CORNERS", f"{DISK_CORNERS}u")
    .replace("THE_ATLAS_MOST_LEVEL", f"{_native.DrawingTextures.ATLAS_MIP_LEVELS - 1}.0")
)
