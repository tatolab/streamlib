# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How a rect or disk light lights a surface: across the light's whole face.

The light a polygon sends towards the eye off a GGX surface is integrated with linearly
transformed cosines (Heitz, Dupuy, Hill and Neubelt, "Real-Time Polygonal-Light Shading with
Linearly Transformed Cosines", 2016): a 3x3 matrix, looked up by the surface's roughness and
the angle it is seen at, turns the polygon into the space where the lobe is a plain cosine, and
the cosine's integral over a polygon has a closed form. The part of the polygon below the
surface's horizon is left out as Hill and Heitz do in "Real-Time Area Lighting: a Journey from
Research to Production" (2016): by the horizon-clipped light of a sphere with the same vector
form factor, with the sphere's closed form Lagarde and de Rousiers give in "Moving Frostbite to
Physically Based Rendering" (2014). A disk is integrated as a regular octagon of the same area.
A rect light's image colors its light by the image's texel where the polygon's plane is
nearest the shaded point, read from the mip level its distance blurs it to, as Heitz et al. do;
one standing on a surface whose glow is a live picture shines that picture, which
`scene_render_live_lights` draws beside the table.

The matrices are fitted ahead of time by `scripts/fit_area_light_table.py`, which writes
`area_light_table.f16`: 64 x 64 texels of four 16-bit floats, a row for each angle and a column
for each roughness.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any

import numpy

from .scene_render_images import IMAGE_CHANNEL_TYPES, FULL_SCREEN_TRIANGLE_SLANG, STAGED_USAGE, write_texels_into
from .scene_render_live_lights import AREA_LIGHT_TEXTURE_EXTENT, LIVE_LIGHTS_READ_SLANG, LiveLights

#: How many texels the table has along each side: one column for each roughness from 0 to 1,
#: one row for each angle, by `sqrt(1 - cos)` from 0 to 1.
AREA_LIGHT_TABLE_SIDE = 64
#: The table's texels, as the fit writes them.
AREA_LIGHT_TABLE_FILE = Path(__file__).with_name("area_light_table.f16")
#: The format the table is drawn into and read through.
AREA_LIGHT_TABLE_FORMAT = "rgba16_float"
#: The binding the surfaces read the table through.
AREA_LIGHT_TABLE_BINDING = "area_light_table"
#: The table and the live pictures beside it, drawn into and read.
_HELD_USAGE = ["render_attachment", "texture_binding"]
#: How many corners a disk light is integrated as.
DISK_CORNERS = 8
#: The binding the table's copy into the texture it is read through reads the written table by.
WRITTEN_TABLE_BINDING = "written_area_light_table"

_COPY_SLANG = f"""
[[vk::binding(0, 0)]] Sampler2D {WRITTEN_TABLE_BINDING};
float4 main(float4 position : SV_Position) : SV_Target0 {{
    if (any(position.xy >= {AREA_LIGHT_TABLE_SIDE}.0)) return float4(0.0, 0.0, 0.0, 0.0);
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
    node's life, with the live pictures lights shine beside it."""

    def __init__(self, gpu: Any) -> None:
        self._copy = gpu.create_graphics_kernel(
            color_attachment_formats=[AREA_LIGHT_TABLE_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=_COPY_SLANG,
            label="scene-render-area-light-table",
        )
        self._live = LiveLights(gpu, AREA_LIGHT_TABLE_FORMAT)
        self._held: Any = None

    def passes(self, shining: "list[tuple[Any, int]]") -> "list[Any]":
        """The passes drawing this frame's live pictures beside the table, as
        `LiveLights.passes` takes them."""
        return self._live.passes(self._held, shining)

    def binding(self, gpu: Any) -> "dict[str, Any]":
        """The surfaces' binding of the table, drawn first if it is not yet. Raises
        `RuntimeError` when the GPU refuses a texture, leaving nothing held."""
        if self._held is None:
            side = AREA_LIGHT_TABLE_SIDE
            held = gpu.acquire_texture(*AREA_LIGHT_TEXTURE_EXTENT, AREA_LIGHT_TABLE_FORMAT, _HELD_USAGE, stays_in_the_node=True)
            try:
                staged = gpu.acquire_texture(side, side, AREA_LIGHT_TABLE_FORMAT, STAGED_USAGE, stays_in_the_node=True)
                try:
                    write_texels_into(
                        staged,
                        area_light_table().tobytes(),
                        side,
                        side,
                        IMAGE_CHANNEL_TYPES[AREA_LIGHT_TABLE_FORMAT],
                    )
                    self._copy.draw(
                        bindings={WRITTEN_TABLE_BINDING: staged},
                        color_targets=[held],
                        extent=AREA_LIGHT_TEXTURE_EXTENT,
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


#: How far past its radius a disk light's polygon reaches, at most: its corners are stretched
#: out so the polygon's area is the disk's.
DISK_POLYGON_REACH = 1.1

#: What a rect or disk light's face lands on a point and sends the eye off it, with
#: `THE_AREA_LIGHT_TABLE_NUMBER` for the table's binding. It reads the records and the images
#: declared before it.
AREA_LIGHT_FACES_SLANG = (
    """
[[vk::binding(THE_AREA_LIGHT_TABLE_BINDING_NUMBER, 0)]] Sampler2D THE_AREA_LIGHT_TABLE_BINDING;
static const uint DISK_CORNERS = THE_DISK_CORNERS;

THE_LIVE_LIGHTS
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

// `corner`, from the shaded point in the frame whose z is the normal, taken to the cosine's
// space by the matrix ((m.x, 0, m.y), (0, 1, 0), (m.z, 0, m.w)), as a direction.
float3 taken(float3 corner, float4 m) {
    return normalize(float3(m.x * corner.x + m.y * corner.z, corner.y, m.z * corner.x + m.w * corner.z));
}

// The vector form factor of the rect light whose face, from the shaded point in its frame, has
// center `c` and half sides `a` and `u`, after `m` takes it to the cosine's space. Its corners
// run counter-clockwise about the light's +Z, so the vector points at the light from in front.
float3 rect_form_factor(float3 c, float3 a, float3 u, float4 m) {
    float3 first = taken(c - a - u, m);
    float3 second = taken(c + a - u, m);
    float3 third = taken(c + a + u, m);
    float3 fourth = taken(c - a + u, m);
    return edge_form_factor(first, second) + edge_form_factor(second, third)
         + edge_form_factor(third, fourth) + edge_form_factor(fourth, first);
}

// The vector form factor of the disk light of center `c` and radius vectors `a` and `u`, as a
// regular polygon of its area, after `m` takes it to the cosine's space.
float3 disk_form_factor(float3 c, float3 a, float3 u, float4 m) {
    float stretch = sqrt(2.0 * PI / (float(DISK_CORNERS) * sin(2.0 * PI / float(DISK_CORNERS))));
    float3 first = taken(c + stretch * a, m);
    float3 previous = first;
    float3 f = float3(0.0, 0.0, 0.0);
    [ForceUnroll]
    for (uint corner = 1u; corner < DISK_CORNERS; corner++) {
        float angle = 2.0 * PI * float(corner) / float(DISK_CORNERS);
        float3 next = taken(c + stretch * (cos(angle) * a + sin(angle) * u), m);
        f += edge_form_factor(previous, next);
        previous = next;
    }
    return f + edge_form_factor(previous, first);
}

// Where a rect light's image colors the light that reaches the shaded point at the origin, the
// light's face given by its center `c` and half sides `a` and `u`: where the face's plane is
// nearest the point, drawn towards the image's middle the farther the point is from the face for
// the face's size, which `far_for_its_size` is.
float2 light_image_read_at(float3 c, float3 a, float3 u, out float far_for_its_size) {
    float3 across = cross(a, u);
    float area_squared = max(dot(across, across), 1e-12);
    // The point's offset from the center in the plane, by the half sides.
    float3 off = -c + dot(across, c) * across / area_squared;
    float a_squared = max(dot(a, a), 1e-12);
    float a_u = dot(a, u);
    float3 u_alone = u - a * a_u / a_squared;
    float y = dot(u_alone, off) / max(dot(u_alone, u_alone), 1e-12);
    float x = (dot(a, off) - a_u * y) / a_squared;
    float2 uv = float2(x, y) * 0.5 + 0.5;
    float past_the_edge = length(uv - saturate(uv));
    far_for_its_size = abs(dot(across, c)) / pow(area_squared, 0.75) + past_the_edge;
    uv = lerp(saturate(uv), float2(0.5, 0.5), saturate(far_for_its_size * 0.5));
    // USD lays the image's coordinates (0, 0), its bottom left, at the light's +X, +Y corner and
    // (1, 1) at its -X, -Y corner; an image's rows run from its top.
    return float2(1.0 - uv.x, uv.y);
}

// How blurred an image `texels` on its longer side is read that far from it.
float light_image_level(float texels, float far_for_its_size) {
    return log2(1.0 + texels * far_for_its_size);
}

// The color of a rect light's image, `image` of the images, as the light that reaches the
// shaded point carries it.
float3 light_image_color(float3 c, float3 a, float3 u, uint image, bool srgb) {
    float far_for_its_size;
    float2 within = light_image_read_at(c, a, u, far_for_its_size);
    if (image >= MOST_IMAGES) return float3(1.0, 1.0, 1.0);
    uint width;
    uint height;
    uint levels;
    clamped_images[NonUniformResourceIndex(image)].GetDimensions(0, width, height, levels);
    float level = min(light_image_level(float(max(width, height)), far_for_its_size), float(levels) - 1.0);
    // Read through the sampler that clamps, so nothing of the far edge is taken in at a coarse level.
    float3 texel = clamped_images[NonUniformResourceIndex(image)].SampleLevel(within, level).rgb;
    if (srgb) texel = float3(srgb_to_linear(texel.r), srgb_to_linear(texel.g), srgb_to_linear(texel.b));
    return texel;
}

// The color of the live picture in slot `slot` as the light that reaches the shaded point carries it.
float3 live_light_color(float3 c, float3 a, float3 u, int slot) {
    float far_for_its_size;
    float2 within = light_image_read_at(c, a, u, far_for_its_size);
    return live_light_texel(slot, within, light_image_level(LIVE_LIGHT_SIDE, far_for_its_size));
}

// The radiance the light whose record starts at `at` sends from every point of its face, before
// its image: its own, or, where it shines a live picture, as bright as it is to the surface's fixed
// glow.
float3 face_radiance(uint at) {
    float4 image = texel_of(records, at + 6);
    if (live_light_of(image.w) >= 0) return float3(image.y, image.y, image.y);
    return texel_of(records, at + 1).rgb * texel_of(records, at).y;
}

// `d` in the frame whose z is the normal `n` and whose x is `t1`.
float3 in_frame(float3 d, float3 t1, float3 t2, float3 n) {
    return float3(dot(d, t1), dot(d, t2), dot(d, n));
}

// A rect or disk light's face as a point sees it, in the frame the table is fitted in, whose z is
// the normal and whose xz plane holds the eye: its center, and its half sides or radii.
struct FaceSeen {
    float3 center;
    float3 across;
    float3 up;
    float n_dot_v;
    bool disk;
    // A rect light's image: whether it has one, its index in the images, and whether it is sRGB.
    bool has_an_image;
    uint image;
    bool srgb;
    // The slot of the live picture it shines, or -1 for none.
    int live;
};

// The face of the rect or disk light whose record starts at `at`, a disk where `disk` says, from
// `p` facing `n` seen along `v`.
FaceSeen face_seen(uint at, bool disk, float3 p, float3 n, float3 v) {
    float3 t1 = v - n * dot(v, n);
    if (dot(t1, t1) < 1e-8) {
        t1 = abs(n.x) < 0.9 ? cross(n, float3(1.0, 0.0, 0.0)) : cross(n, float3(0.0, 1.0, 0.0));
    }
    t1 = normalize(t1);
    float3 t2 = cross(n, t1);
    float4 across_and_srgb = texel_of(records, at + 4);
    float4 image = texel_of(records, at + 6);
    FaceSeen face;
    face.center = in_frame(texel_of(records, at + 2).xyz - p, t1, t2, n);
    face.across = in_frame(across_and_srgb.xyz, t1, t2, n);
    face.up = in_frame(texel_of(records, at + 5).xyz, t1, t2, n);
    face.n_dot_v = saturate(dot(n, v));
    face.disk = disk;
    face.has_an_image = !disk && image.z > 0.0;
    face.image = uint(image.x + 0.5);
    face.srgb = across_and_srgb.w > 0.5;
    face.live = disk ? -1 : live_light_of(image.w);
    return face;
}

// The light `face` lands on the point's surface, over pi: what a plain white surface scatters of
// a radiance of 1 sent from every point of it, colored by its image.
float3 landed_from(FaceSeen face) {
    float4 plain = float4(1.0, 0.0, 0.0, 1.0);
    float3 c = face.center;
    float3 a = face.across;
    float3 u = face.up;
    float share = horizon_clipped(face.disk ? disk_form_factor(c, a, u, plain) : rect_form_factor(c, a, u, plain));
    float3 light = float3(share, share, share);
    if (face.live >= 0) light *= live_light_color(c, a, u, face.live);
    else if (face.has_an_image) light *= light_image_color(c, a, u, face.image, face.srgb);
    return light;
}

// The light `face` sends the eye off a GGX surface of `roughness` that reflects all of it, of a
// radiance of 1 sent from every point of it, colored by its image.
float3 mirrored_from(FaceSeen face, float roughness) {
    float2 table_at = float2(roughness, sqrt(1.0 - face.n_dot_v));
    // The table is the texture's first corner.
    table_at = (table_at * (THE_AREA_LIGHT_TABLE_SIDE - 1.0) + 0.5) / float2(THE_AREA_LIGHT_TEXTURE_EXTENT);
    float4 m = THE_AREA_LIGHT_TABLE_BINDING.SampleLevel(table_at, 0.0);
    float3 c = face.center;
    float3 a = face.across;
    float3 u = face.up;
    float share = horizon_clipped(face.disk ? disk_form_factor(c, a, u, m) : rect_form_factor(c, a, u, m));
    float3 light = float3(share, share, share);
    if (face.has_an_image || face.live >= 0) {
        // Linear, so the face taken to the cosine's space is its center and half sides taken.
        float3 mc = float3(m.x * c.x + m.y * c.z, c.y, m.z * c.x + m.w * c.z);
        float3 ma = float3(m.x * a.x + m.y * a.z, a.y, m.z * a.x + m.w * a.z);
        float3 mu = float3(m.x * u.x + m.y * u.z, u.y, m.z * u.x + m.w * u.z);
        light *= face.live >= 0 ? live_light_color(mc, ma, mu, face.live)
                                : light_image_color(mc, ma, mu, face.image, face.srgb);
    }
    return light;
}

// Whether nothing of the face of the rect or disk light whose record is at `at`, a disk where
// `disk` says, lands on a surface at `p` facing `n`: the surface lies behind the face, or the
// face lies wholly below the surface's horizon, past every corner of a rect, or of a disk's
// polygon, which reaches up to DISK_POLYGON_REACH times its radius.
bool face_cannot_land(uint at, bool disk, float3 p, float3 n) {
    float3 center = texel_of(records, at + 2).xyz;
    if (dot(p - center, texel_of(records, at + 3).xyz) <= 0.0) return true;
    float a = dot(texel_of(records, at + 4).xyz, n);
    float u = dot(texel_of(records, at + 5).xyz, n);
    float reach = disk ? DISK_POLYGON_REACH * sqrt(a * a + u * u) : abs(a) + abs(u);
    return dot(center - p, n) + reach <= 0.0;
}
"""
    .replace("THE_LIVE_LIGHTS", LIVE_LIGHTS_READ_SLANG)
    .replace("THE_AREA_LIGHT_TEXTURE_EXTENT", ", ".join(f"{side}.0" for side in AREA_LIGHT_TEXTURE_EXTENT))
    .replace("DISK_POLYGON_REACH", f"{DISK_POLYGON_REACH!r}")
    .replace("THE_AREA_LIGHT_TABLE_SIDE", f"{AREA_LIGHT_TABLE_SIDE}.0")
    .replace("THE_AREA_LIGHT_TABLE_BINDING_NUMBER", "THE_AREA_LIGHT_TABLE_NUMBER")
    .replace("THE_AREA_LIGHT_TABLE_BINDING", AREA_LIGHT_TABLE_BINDING)
    .replace("THE_DISK_CORNERS", f"{DISK_CORNERS}u")
)
