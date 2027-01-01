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

#: The faces whose light is summed over four of their points, which costs a fraction of their
#: whole outline: the squares of the half sides, over that of the distance to the face, that a small
#: face's two add up to at most, and that a thin strip's shorter and longer have at most. Against the
#: whole outline, a face's light is less than 0.5% off on average.
SMALL_FACE = 0.1
THIN_STRIP = 0.0025
SHORT_STRIP = 0.6
#: The faces seen as one point, by what their half sides' squares add up to over that of the distance to
#: them. Such a face's light is under 2% off, and over a street of 35 signs all of it under 0.5%.
FAR_FACE = 0.04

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

// `d`, in the frame whose z is the normal, taken to the cosine's space by the matrix
// ((m.x, 0, m.y), (0, 1, 0), (m.z, 0, m.w)).
float3 taken(float3 d, float4 m) {
    return float3(m.x * d.x + m.y * d.z, d.y, m.z * d.x + m.w * d.z);
}

// The vector form factor of the rect light whose face, from the shaded point in the cosine's
// space, has center `c` and half sides `a` and `u`. Its corners run counter-clockwise about the
// light's +Z, so the vector points at the light from in front.
float3 rect_form_factor(float3 c, float3 a, float3 u) {
    float3 first = normalize(c - a - u);
    float3 second = normalize(c + a - u);
    float3 third = normalize(c + a + u);
    float3 fourth = normalize(c - a + u);
    return edge_form_factor(first, second) + edge_form_factor(second, third)
         + edge_form_factor(third, fourth) + edge_form_factor(fourth, first);
}

// The vector form factor of the disk light of center `c` and radius vectors `a` and `u` in the
// cosine's space, as a regular polygon of its area.
float3 disk_form_factor(float3 c, float3 a, float3 u) {
    float stretch = sqrt(2.0 * PI / (float(DISK_CORNERS) * sin(2.0 * PI / float(DISK_CORNERS))));
    float3 first = normalize(c + stretch * a);
    float3 previous = first;
    float3 f = float3(0.0, 0.0, 0.0);
    [ForceUnroll]
    for (uint corner = 1u; corner < DISK_CORNERS; corner++) {
        float angle = 2.0 * PI * float(corner) / float(DISK_CORNERS);
        float3 next = normalize(c + stretch * (cos(angle) * a + sin(angle) * u));
        f += edge_form_factor(previous, next);
        previous = next;
    }
    return f + edge_form_factor(previous, first);
}

// The form factor of the face of center `c` and half sides or radius vectors `a` and `u` in the
// cosine's space, wholly above the horizon, summed over four of its points by Gauss' rule: two by
// two over a small face, or, where `strip` says, four along the longer side of a thin one.
float form_factor_of_four_points(float3 c, float3 a, float3 u, bool disk, bool strip) {
    float a_squared = dot(a, a);
    float u_squared = dot(u, u);
    bool a_is_longer = a_squared >= u_squared;
    float3 longer = a_is_longer ? a : u;
    float3 shorter = a_is_longer ? u : a;
    float across = disk ? 0.5 : 0.57735027;
    float4 x = strip ? float4(-0.86113631, -0.33998104, 0.33998104, 0.86113631) : across * float4(-1.0, -1.0, 1.0, 1.0);
    float4 y = strip ? float4(0.0, 0.0, 0.0, 0.0) : across * float4(-1.0, 1.0, -1.0, 1.0);
    float4 area = strip ? float4(0.69570969, 1.30429031, 1.30429031, 0.69570969) : float4(1.0, 1.0, 1.0, 1.0);
    if (disk) area *= PI / 4.0;
    float4 distance_squared = dot(c, c) + x * x * max(a_squared, u_squared) + y * y * min(a_squared, u_squared)
                            + 2.0 * (x * dot(c, longer) + y * dot(c, shorter) + x * y * dot(a, u));
    float4 height = c.z + x * longer.z + y * shorter.z;
    return max(dot(cross(a, u), c), 0.0) * dot(area, height / (distance_squared * distance_squared)) / PI;
}

// Whether the face of center `c` and half sides or radius vectors `a` and `u` in the cosine's space
// lies wholly above the horizon and so far for its size that it is as good as one point.
bool is_far(float3 c, float3 a, float3 u, bool disk) {
    float reach = disk ? DISK_POLYGON_REACH * sqrt(a.z * a.z + u.z * u.z) : abs(a.z) + abs(u.z);
    return c.z - reach > 0.0 && dot(a, a) + dot(u, u) < FAR_FACE * dot(c, c);
}

// The form factor of a face `is_far` says that of.
float form_factor_of_a_far_face(float3 c, float3 a, float3 u, bool disk) {
    float distance_squared = dot(c, c);
    return (disk ? 1.0 : 4.0 / PI) * max(dot(cross(a, u), c), 0.0) * c.z / (distance_squared * distance_squared);
}

// The form factor of what is above the horizon of the face of center `c` and half sides or radius
// vectors `a` and `u` in the cosine's space, a disk where `disk` says.
float face_form_factor(float3 c, float3 a, float3 u, bool disk) {
    float reach = disk ? DISK_POLYGON_REACH * sqrt(a.z * a.z + u.z * u.z) : abs(a.z) + abs(u.z);
    if (c.z + reach <= 0.0) return 0.0;
    if (c.z - reach > 0.0) {
        float a_squared = dot(a, a);
        float u_squared = dot(u, u);
        float far_squared = dot(c, c);
        bool small = a_squared + u_squared < SMALL_FACE * far_squared;
        bool strip = !disk && min(a_squared, u_squared) < THIN_STRIP * far_squared
                  && max(a_squared, u_squared) < SHORT_STRIP * far_squared;
        if (small || strip) return form_factor_of_four_points(c, a, u, disk, strip);
    }
    return horizon_clipped(disk ? disk_form_factor(c, a, u) : rect_form_factor(c, a, u));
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

// The radiance the light `light` sends from every point of its face, before
// its image: its own, or, where it shines a live picture, as bright as it is to the surface's fixed
// glow.
float3 face_radiance<Records : LightRecords>(uint light) {
    float4 image = Records::texel(light, 6u);
    if (live_light_of(image.w) >= 0) return float3(image.y, image.y, image.y);
    return Records::texel(light, 1u).rgb * Records::texel(light, 0u).y;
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
    bool disk;
    // A rect light's image: whether it has one, its index in the images, and whether it is sRGB.
    bool has_an_image;
    uint image;
    bool srgb;
    // The slot of the live picture it shines, or -1 for none.
    int live;
};

// The x and y, `t1` and `t2`, of the frame the table is fitted in, for a surface facing `n` seen
// along `v`.
void fitted_frame(float3 n, float3 v, out float3 t1, out float3 t2) {
    t1 = v - n * dot(v, n);
    if (dot(t1, t1) < 1e-8) {
        t1 = abs(n.x) < 0.9 ? cross(n, float3(1.0, 0.0, 0.0)) : cross(n, float3(0.0, 1.0, 0.0));
    }
    t1 = normalize(t1);
    t2 = cross(n, t1);
}

// The face of the rect or disk light `light`, a disk where `disk` says, from `p`, in the frame of
// `t1`, `t2` and `n` that `fitted_frame` makes.
FaceSeen face_seen<Records : LightRecords>(uint light, bool disk, float3 p, float3 t1, float3 t2, float3 n) {
    float4 across_and_srgb = Records::texel(light, 4u);
    float4 image = Records::texel(light, 6u);
    FaceSeen face;
    face.center = in_frame(Records::texel(light, 2u).xyz - p, t1, t2, n);
    face.across = in_frame(across_and_srgb.xyz, t1, t2, n);
    face.up = in_frame(Records::texel(light, 5u).xyz, t1, t2, n);
    face.disk = disk;
    face.has_an_image = !disk && image.z > 0.0;
    face.image = uint(image.x + 0.5);
    face.srgb = across_and_srgb.w > 0.5;
    face.live = disk ? -1 : live_light_of(image.w);
    return face;
}

// The matrix that takes the light a plain white surface scatters to the cosine's space, where it is
// already.
static const float4 SCATTERED = float4(1.0, 0.0, 0.0, 1.0);

// The matrix that takes the light a GGX surface of `roughness` that reflects all of it mirrors to
// the eye, `n_dot_v` off its normal, to the cosine's space.
float4 mirrored_by(float roughness, float n_dot_v) {
    float2 table_at = float2(roughness, sqrt(1.0 - n_dot_v));
    // The table is the texture's first corner.
    table_at = (table_at * (THE_AREA_LIGHT_TABLE_SIDE - 1.0) + 0.5) / float2(THE_AREA_LIGHT_TEXTURE_EXTENT);
    return THE_AREA_LIGHT_TABLE_BINDING.SampleLevel(table_at, 0.0);
}

// The light `face` sends the eye off the surface `m` takes to the cosine's space, of a radiance of
// 1 sent from every point of it, colored by its image: over pi where the surface scatters it.
float3 light_off(FaceSeen face, float4 m) {
    // Linear, so the face taken to the cosine's space is its center and half sides taken.
    float3 c = taken(face.center, m);
    float3 a = taken(face.across, m);
    float3 u = taken(face.up, m);
    [branch]
    if (is_far(c, a, u, face.disk) && !face.has_an_image) {
        // That far off, a live picture is read as blurred as it gets.
        float seen = form_factor_of_a_far_face(c, a, u, face.disk);
        return face.live >= 0 ? seen * live_light_mean(face.live) : float3(seen, seen, seen);
    }
    float share = face_form_factor(c, a, u, face.disk);
    float3 light = float3(share, share, share);
    if (share <= 0.0) return light;
    if (face.live >= 0) light *= live_light_color(c, a, u, face.live);
    else if (face.has_an_image) light *= light_image_color(c, a, u, face.image, face.srgb);
    return light;
}

// Whether nothing of the face of the rect or disk light `light`, a disk where
// `disk` says, lands on a surface at `p` facing `n`: the surface lies behind the face, or the
// face lies wholly below the surface's horizon, past every corner of a rect, or of a disk's
// polygon, which reaches up to DISK_POLYGON_REACH times its radius.
bool face_cannot_land<Records : LightRecords>(uint light, bool disk, float3 p, float3 n) {
    float3 center = Records::texel(light, 2u).xyz;
    if (dot(p - center, Records::texel(light, 3u).xyz) <= 0.0) return true;
    float a = dot(Records::texel(light, 4u).xyz, n);
    float u = dot(Records::texel(light, 5u).xyz, n);
    float reach = disk ? DISK_POLYGON_REACH * sqrt(a * a + u * u) : abs(a) + abs(u);
    return dot(center - p, n) + reach <= 0.0;
}
"""
    .replace("THE_LIVE_LIGHTS", LIVE_LIGHTS_READ_SLANG)
    .replace("THE_AREA_LIGHT_TEXTURE_EXTENT", ", ".join(f"{side}.0" for side in AREA_LIGHT_TEXTURE_EXTENT))
    .replace("DISK_POLYGON_REACH", f"{DISK_POLYGON_REACH!r}")
    .replace("SMALL_FACE", f"{SMALL_FACE!r}")
    .replace("FAR_FACE", f"{FAR_FACE!r}")
    .replace("THIN_STRIP", f"{THIN_STRIP!r}")
    .replace("SHORT_STRIP", f"{SHORT_STRIP!r}")
    .replace("THE_AREA_LIGHT_TABLE_SIDE", f"{AREA_LIGHT_TABLE_SIDE}.0")
    .replace("THE_AREA_LIGHT_TABLE_BINDING_NUMBER", "THE_AREA_LIGHT_TABLE_NUMBER")
    .replace("THE_AREA_LIGHT_TABLE_BINDING", AREA_LIGHT_TABLE_BINDING)
    .replace("THE_DISK_CORNERS", f"{DISK_CORNERS}u")
)

from .scene_render_trial import of_the_faces  # noqa: E402

AREA_LIGHT_FACES_SLANG = of_the_faces(AREA_LIGHT_FACES_SLANG)
