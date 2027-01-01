# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light a Scene Render's glowing objects send, worked out from the objects themselves rather
than from the part of them the picture shows: a lamp lights the wall behind it, and one just
outside the picture lights what is in it.

`DrawingTextures.glowing_parts` tells each glowing object in a few numbers: where it is, how much
of its surface faces each way, and how bright it is. They are written into a texture, those of an
instanced object once for each of its copies, and the bounced light's scan adds the light they send
to each pixel it finds light for: of up to `MOST_PARTS_A_PIXEL` of them, and in a scene of more, of
every second, fourth and so on, each pixel of the 8x8 blocks the scan's average runs over taking
its turn, so the average holds all of them. One part, picked by how much light it sends the pixel,
is then looked for across the picture, and what stands in the way takes the light, so a block of
64 pixels looks at 64 places of the lamps around it, which gives their shadows soft edges.

The same parts shine in the surfaces that are not smooth enough for the reflections to mirror them:
each fills a share of the cone of directions such a surface reflects, seen in the picture or not.

A glowing surface told here sends nothing by the scan, which would count it twice. One whose glow
is an image, or that bends, is left to the scan.
"""

from __future__ import annotations

from typing import Any

import numpy

from . import _native
from .scene_render_instances import CopiesDrawn
from .scene_render_lights_casting_shadows import MOST_SHADOW_TILES
from .scene_render_texels_copied_in_on_the_gpu import (
    COPIED_INTO_AND_SAMPLED_USAGE,
    CopiesSubmittedTogether,
    TexelsCopiedInOnTheGpu,
)

#: The binding the scan reads the glowing parts through.
GLOWING_PARTS_BINDING = "glowing_parts"
#: Their texture: how many there are in the first texel, then each one's `FLOATS_PER_PART`.
GLOWING_PARTS_FORMAT = "rgba32_float"
GLOWING_PARTS_ROWS = 2
FLOATS_PER_PART = 16
TEXELS_PER_PART = FLOATS_PER_PART // 4
#: The most parts sending light, those sending the most kept.
MOST_GLOWING_PARTS = (GLOWING_PARTS_ROWS * _native.DrawingTextures.DATA_TEXTURE_WIDTH - 1) // TEXELS_PER_PART
#: The most of them one pixel adds up.
MOST_PARTS_A_PIXEL = 32
#: How many places between a pixel and a part are looked at for something in the way, at least and
#: at most, and how many on a way as long as the picture is high: a thin wall seen nearly edge on
#: covers little of it, and one stepped over lets the light through in bands.
FEWEST_STEPS_TOWARD_A_PART, MOST_STEPS_TOWARD_A_PART = 6, 24
STEPS_ON_THE_PICTURES_HEIGHT = 60
#: The roughness up to which a surface is not given the parts' shine, and from which it is whole.
SMOOTHEST_SHONE_IN, SHONE_IN_WHOLE_FROM = 0.1, 0.25

# What each column of a part's row holds, as `floats_of_the_glowing_parts` lays them out.
_MIDDLE, _OBJECT, _FACING, _ZZ = slice(0, 3), 3, slice(4, 7), 7
_XX_XY_XZ_YY, _RADIANCE, _YZ = slice(8, 12), slice(12, 15), 15


def parts_of_the_copies(parts: "numpy.ndarray", at: "numpy.ndarray", size: "numpy.ndarray") -> "numpy.ndarray":
    """`parts`, rows of one object's glowing parts where the object itself stands, once for each
    of its copies, `at` places and `size` sizes."""
    copies, each = len(at), len(parts)
    placed = numpy.tile(parts, (copies, 1))
    at, size = numpy.repeat(at, each, axis=0), numpy.repeat(size, each, axis=0)
    placed[:, _MIDDLE] = placed[:, _MIDDLE] * size + at
    # An area facing along an axis grows by the sizes along the other two; a copy turned over by a
    # size below zero still faces outward.
    areas = numpy.abs(size[:, [1, 2, 0]] * size[:, [2, 0, 1]])
    turned = numpy.sign(size)
    x, y, z = areas.T
    placed[:, _FACING] *= areas * turned
    placed[:, _XX_XY_XZ_YY] *= numpy.stack([x * x, x * y * turned[:, 0] * turned[:, 1], x * z * turned[:, 0] * turned[:, 2], y * y], axis=1)
    placed[:, _ZZ] *= z * z
    placed[:, _YZ] *= y * z * turned[:, 1] * turned[:, 2]
    return placed


def light_sent(parts: "numpy.ndarray") -> "numpy.ndarray":
    """How much light each of `parts` sends for its size and brightness, to tell the larger."""
    spread = parts[:, 8] + parts[:, 11] + parts[:, _ZZ]
    return numpy.sqrt(numpy.maximum(spread, 0.0)) * parts[:, _RADIANCE].max(axis=1)


class GlowingObjects:
    """The glowing parts of the drawing and copies a Scene Render draws, in the texture the
    bounced light's scan reads them from."""

    def __init__(self, copies: "CopiesSubmittedTogether | None" = None) -> None:
        #: The copies the frame reading them is drawn after, once they are submitted.
        self._copies = CopiesSubmittedTogether() if copies is None else copies
        self._held: Any = None
        self._filled_through = TexelsCopiedInOnTheGpu()
        self._written: "bytes | None" = None
        # The parts of the drawing they were read from.
        self._told: "tuple[Any, numpy.ndarray]" = (None, numpy.zeros((0, FLOATS_PER_PART), dtype="<f4"))

    def _parts(self, textures: Any, copies: CopiesDrawn) -> "numpy.ndarray":
        """Every glowing part drawn."""
        if self._told[0] is not textures:
            self._told = (textures, numpy.frombuffer(textures.glowing_parts, dtype="<f4").reshape(-1, FLOATS_PER_PART))
        told = self._told[1]
        if not len(told) or told[:, _OBJECT].max() < 0:
            return told
        drawn = [told[told[:, _OBJECT] < 0]]
        rows = copies.rows_as_drawn
        for place, each in copies.of_each_object.items():
            of_it = told[told[:, _OBJECT] == place]
            if len(of_it):
                first = each.first_instance - MOST_SHADOW_TILES
                of_each_copy = rows[first : first + each.copies]
                drawn.append(parts_of_the_copies(of_it, of_each_copy[:, 0:3], of_each_copy[:, 4:7]))
        return numpy.concatenate(drawn)

    def texture(self, gpu: Any, textures: Any, copies: CopiesDrawn) -> Any:
        """The texture holding the glowing parts of `textures` and `copies` as they are drawn now.
        Raises `RuntimeError` when the GPU refuses it."""
        parts = self._parts(textures, copies)
        if len(parts) > MOST_GLOWING_PARTS:
            most = numpy.argpartition(-light_sent(parts), MOST_GLOWING_PARTS)[:MOST_GLOWING_PARTS]
            parts = parts[numpy.sort(most)]
        written = parts.astype("<f4").tobytes()
        if self._held is None:
            self._held = gpu.acquire_texture(
                _native.DrawingTextures.DATA_TEXTURE_WIDTH, GLOWING_PARTS_ROWS, GLOWING_PARTS_FORMAT,
                COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True,
            )
        if written != self._written:
            texels = numpy.zeros((GLOWING_PARTS_ROWS * _native.DrawingTextures.DATA_TEXTURE_WIDTH, 4), dtype="<f4")
            texels[0, 0] = len(parts)
            texels[1 : 1 + TEXELS_PER_PART * len(parts)] = parts.reshape(-1, 4)
            # Written again next frame, whatever keeps this fill from the GPU.
            self._written = None
            self._filled_through.fill(
                gpu, self._held, texels.tobytes(), numpy.float32, (self._copies, self._were_never_copied)
            )
            self._written = written
        return self._held

    def _were_never_copied(self) -> None:
        self._written = None


#: `light_of_part(first, p, n)`, the light the part whose first texel is `first` sends the
#: surface at `p` facing `n`, as the share of the light around it that would light it as much, and
#: `radius_of_part(first, towards)`, how wide a ball as large as it looks from there is, and
#: `shine_of_part(first, p, n, v, alpha)`, what of it the surface reflects toward `v`.
#: Reads texels through `glowing_texel(index)`.
LIGHT_OF_A_GLOWING_PART_SLANG = f"""
static const float GLOW_PI = 3.14159265;
static const uint TEXELS_PER_PART = {TEXELS_PER_PART}u;

// The area of the part's front faces seen from the unit direction `v`, and in y what of it is a
// flat face's rather than a ball's.
float2 area_of_part(uint first, float3 v) {{
    float4 facing_and_zz = glowing_texel(first + 1u);
    float4 xx_xy_xz_yy = glowing_texel(first + 2u);
    float yz = glowing_texel(first + 3u).w;
    float3 square = v * v;
    float across = xx_xy_xz_yy.x * square.x + xx_xy_xz_yy.w * square.y + facing_and_zz.w * square.z
                 + 2.0 * (xx_xy_xz_yy.y * v.x * v.y + xx_xy_xz_yy.z * v.x * v.z + yz * v.y * v.z);
    float facing = dot(facing_and_zz.xyz, v);
    return float2(max(0.5 * (sqrt(max(across, 0.0)) + facing), 0.0), max(facing, 0.0));
}}

float radius_of_part(uint first, float3 towards) {{
    return sqrt(area_of_part(first, -towards).x / GLOW_PI);
}}

float3 light_of_part(uint first, float3 p, float3 n) {{
    float3 off = glowing_texel(first).xyz - p;
    float apart_squared = max(dot(off, off), 1e-8);
    float3 towards = off / sqrt(apart_squared);
    float2 area = area_of_part(first, -towards);
    // A ball sends what its disk seen from its middle's distance does; a flat face less, the
    // nearer it is for its size, as a disk does.
    float share = min(area.x / (GLOW_PI * apart_squared + area.y), 1.0);
    // What of it lies above the surface's own plane, one half sunk below it fading out.
    float sine = sqrt(share);
    float up = dot(towards, n);
    float above = up >= sine ? up : (up <= -sine ? 0.0 : (up + sine) * (up + sine) / (4.0 * max(sine, 1e-4)));
    return glowing_texel(first + 3u).rgb * share * above;
}}

// What of the part's light a surface at `p` facing `n` of GGX's `alpha` reflects toward `v`: the
// part's radiance by the share it fills of all the light reflected there. A ball of sine squared
// `share` spans half vectors of tangent squared `share / (4 v.h)`, which the distribution is widened
// by, so one filling the cone gives all of its light and a small one what the distribution holds
// at it. The light reflected in all is a fit to a white surface's.
float3 shine_of_part(uint first, float3 p, float3 n, float3 v, float alpha) {{
    float3 off = glowing_texel(first).xyz - p;
    float apart_squared = max(dot(off, off), 1e-8);
    float3 towards = off / sqrt(apart_squared);
    float2 area = area_of_part(first, -towards);
    float share = min(area.x / (GLOW_PI * apart_squared + area.y), 1.0);
    float sine = sqrt(share);
    float up = dot(towards, n);
    float above = saturate((up + sine) / (2.0 * max(sine, 1e-4)));
    float3 between = towards + v;
    float3 h = between / max(length(between), 1e-4);
    float a = alpha * alpha;
    float n_l = max(up, 0.5 * sine);
    float n_v = max(dot(n, v), 0.05);
    // Smith's masking and shadowing, by the height they share.
    float seen = 0.5 / max(n_l * sqrt(a + (1.0 - a) * n_v * n_v) + n_v * sqrt(a + (1.0 - a) * n_l * n_l), 1e-6);
    float wider = a + share / (4.0 * max(dot(h, v), 0.05));
    float n_h = saturate(dot(h, n));
    float lower = max(n_h * n_h * (wider - 1.0) + 1.0, 1e-6);
    float filled = share * n_l * seen / (1.0 - 0.4 * sqrt(alpha)) * wider / (lower * lower);
    return glowing_texel(first + 3u).rgb * min(filled, 1.0) * above;
}}
"""

#: `light_of_the_glowing_objects(p, n, v, roughness, depth, order, shine)`, the light they all send
#: the surface at `p` facing `n`, `depth` ahead, whose pixel is `order` of the 64 of its block, and
#: `shine`, what of them it reflects toward `v`: right on the average of a block, not in one pixel. Uses the bounce's own
#: reading of the picture.
#: `BOUNCE_NEARNESS` and `BOUNCE_NORMALS` stand for the bindings it does.
GLOWING_OBJECTS_SLANG = f"""
[[vk::binding(4, 0)]] Sampler2D {GLOWING_PARTS_BINDING};

float4 glowing_texel(uint index) {{
    uint width = {_native.DrawingTextures.DATA_TEXTURE_WIDTH}u;
    return {GLOWING_PARTS_BINDING}.Load(int3(int(index % width), int(index / width), 0));
}}
{LIGHT_OF_A_GLOWING_PART_SLANG}
float3 clipped_now(float3 p) {{
    float4 p1 = float4(p, 1.0);
    return float3(dot(now_x, p1), dot(now_y, p1), dot(now_w, p1));
}}

// Whether nothing the picture shows stands between the surface at `p` and `there`, looked for at
// places evenly apart across the picture, the first `shift` of the way to the second.
bool is_seen_from(float3 p, float3 there, float shift) {{
    float3 from = clipped_now(p);
    float3 to = clipped_now(there);
    // As much of the way as lies ahead of the eye.
    float ahead = 0.01 * abs(from.z);
    float3 end = to.z >= ahead ? there : lerp(p, there, saturate((from.z - ahead) / max(from.z - to.z, 1e-6)));
    if (to.z < ahead) to = clipped_now(end);
    float2 on_the_picture = (to.xy / max(to.z, 1e-6) - from.xy / max(from.z, 1e-6)) * 0.5 * float2(picture_size.x / picture_size.y, 1.0);
    uint steps = uint(clamp(ceil(length(on_the_picture) * {STEPS_ON_THE_PICTURES_HEIGHT}.0), {FEWEST_STEPS_TOWARD_A_PART}.0, {MOST_STEPS_TOWARD_A_PART}.0));
    float3 at_last = p;
    for (uint index = 0u; index < steps; index++) {{
        float across = (float(index) + shift) / float(steps);
        // Even steps across the picture are uneven along the way, as what is farther is smaller.
        float along = across * from.z / max(lerp(to.z, from.z, across), 1e-6);
        float3 at = lerp(p, end, saturate(along));
        float3 clipped = clipped_now(at);
        float2 place = clipped.xy / max(clipped.z, 1e-6) * 0.5 + 0.5;
        if (any(place < 0.0) || any(place >= 1.0)) return true;
        int2 pixel = int2(place * picture_size / direction_x.w);
        float depth_here = dot(at - origin.xyz, direction.xyz);
        float nearness_there = BOUNCE_NEARNESS.Load(int3(pixel, 0)).r;
        float4 normal_there = BOUNCE_NORMALS.Load(int3(pixel, 0));
        float3 before = at_last;
        at_last = at;
        if (nearness_there <= 0.0 || glows(normal_there.w)) continue;
        float depth_there = depth_of(nearness_there);
        float behind = depth_here - depth_there;
        if (behind <= 0.0005 * depth_here) continue;
        // Behind a surface by less than it is thick, and by more than its own depth is read wrong.
        if (behind > 0.01 * depth_here && behind < 0.1 + 0.02 * depth_here) return false;
        // Or come through its plane since the last place, near enough to where it is seen: a wall
        // is met as far along it as the way went, times how foreshortened it is seen.
        float3 met = point_at(float2(pixel), depth_there);
        float off_before = dot(before - met, normal_there.xyz);
        float off_now = dot(at - met, normal_there.xyz);
        if (off_before <= 0.0 || off_now >= 0.0) continue;
        float3 through = lerp(before, at, off_before / (off_before - off_now));
        float foreshortened = max(abs(dot(normal_there.xyz, normalize(direction.w > 0.5 ? met - origin.xyz : direction.xyz))), 0.125);
        if (length(through - met) < length(at - before) / foreshortened) return false;
    }}
    return true;
}}

// How much of the shine a surface of `roughness` is given: none where it is smooth enough to
// mirror a lamp sharply, which light found over blocks of pixels cannot show.
float shine_given_to(float roughness) {{
    return smoothstep({SMOOTHEST_SHONE_IN!r}, {SHONE_IN_WHOLE_FROM!r}, roughness);
}}

float3 light_of_the_glowing_objects(float3 p, float3 n, float3 v, float roughness, float depth, uint order, out float3 shine) {{
    shine = float3(0.0, 0.0, 0.0);
    float shine_given = shine_given_to(roughness);
    uint count = uint(glowing_texel(0u).x + 0.5);
    if (count == 0u) return float3(0.0, 0.0, 0.0);
    // Every `stride`th part, a power of two, so each part is met by as many pixels of a block.
    uint stride = 1u;
    while (stride < 64u && count > stride * {MOST_PARTS_A_PIXEL}u) stride *= 2u;
    // Which part is looked for: each as likely as its share of the light, by the pixel's place
    // among those of its block that meet the same parts.
    float pick = (float(order / stride) + 0.5) * float(stride) / 64.0;
    float3 light = float3(0.0, 0.0, 0.0);
    float weight = 0.0;
    uint picked = 0u;
    float3 sent_by_it = float3(0.0, 0.0, 0.0);
    float3 shone_by_it = float3(0.0, 0.0, 0.0);
    for (uint part = order % stride; part < count; part += stride) {{
        uint first = 1u + part * TEXELS_PER_PART;
        float3 sent = light_of_part(first, p, n);
        float3 shone = shine_given > 0.0 ? shine_of_part(first, p, n, v, roughness * roughness) * shine_given : float3(0.0, 0.0, 0.0);
        float brightest = max(sent.r + shone.r, max(sent.g + shone.g, sent.b + shone.b));
        if (brightest <= 0.0) continue;
        light += sent;
        shine += shone;
        weight += brightest;
        float chance = brightest / weight;
        if (pick < chance) {{
            picked = first;
            sent_by_it = sent;
            shone_by_it = shone;
            pick /= chance;
        }} else {{
            pick = (pick - chance) / max(1.0 - chance, 1e-6);
        }}
    }}
    light *= float(stride);
    shine *= float(stride);
    if (weight * float(stride) <= 1e-4 * origin.w) return light;
    float3 middle = glowing_texel(picked).xyz;
    float3 towards = normalize(middle - p);
    // A place on the disk the part looks like, another for each pixel of a block, on a spiral.
    float3 aside = normalize(abs(towards.z) < 0.9 ? cross(towards, float3(0.0, 0.0, 1.0)) : cross(towards, float3(1.0, 0.0, 0.0)));
    uint on_the_spiral = (order * 37u + 17u) & 63u;
    float out_to = radius_of_part(picked, towards) * sqrt((float(on_the_spiral) + 0.5) / 64.0);
    float turn = 2.39996323 * float(on_the_spiral);
    float3 there = middle + out_to * (cos(turn) * aside + sin(turn) * cross(towards, aside));
    // One below the surface's own plane is not seen from it, which the light sent already counts.
    there -= n * min(dot(there - p, n) - 0.005 * depth, 0.0);
    float3 lifted = p + n * (0.005 * depth);
    float shift = float((order * 29u + 11u) & 63u) / 64.0;
    if (is_seen_from(lifted, there, shift)) return light;
    // What is hidden is the part picked, as often as its share of the light: taken out as many
    // times over, the pixels of a block are left with what reaches them, though one alone may
    // be left with less than none.
    float3 by_it = sent_by_it + shone_by_it;
    float times_over = float(stride) * weight / max(by_it.r, max(by_it.g, by_it.b));
    shine -= shone_by_it * times_over;
    return light - sent_by_it * times_over;
}}
"""
