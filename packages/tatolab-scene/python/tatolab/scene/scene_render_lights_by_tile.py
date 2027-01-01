# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which of a scene's rect and disk lights matter to each tile of Scene Render's picture, so that a
surface works out the light of those alone.

A street of signs lands light from tens of them on every wall, and a surface's shader works out each
one's whole face for each of its closures, which was over half of what a frame of the street cost. Most
of that light is from a few. Ahead of the surfaces, every other pixel each way of a tile works out once
what each light sends it, scattered and mirrored: a light that sends one of them more than a small share
of the whole matters to the tile, and the rest together are the share the surfaces make up for (after
Olsson et al., "Clustered Deferred and Forward Shading", 2012).

A surface's closures may be rougher or smoother than the roughness the depth and normals pass keeps of
it, as a coat over paint is, so what is mirrored is looked at for both.

A light with a picture of its own, whose color at the surface is not known here, always matters. Where
nothing tells of a tile, as where no surface was looked at in it, every light does.
"""

from __future__ import annotations

import functools
import struct
from typing import Any

from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG, AREA_LIGHT_TABLE_BINDING
from .scene_render_color_pass_bindings import LIGHTS_BY_TILE_BINDING_NUMBER
from .scene_render_frame_passes import SURFACE_ALPHA_SLANG, FramePass
from .scene_render_frame_program import Groups, PerFrame, ProgramTexture
from .scene_render_lights_at_hand import MOST_LIGHTS_AT_HAND
from .scene_render_shaders import TEXELS_HELD_SLANG

LIGHTS_BY_NEED_DESCRIPTION = (
    "Work out for each part of the picture only the lights that matter there, and make up for the rest, which "
    "is faster with many lights; off, every light everywhere. Used on a GPU that traces the lights' shadows."
)

#: The pixels each way of a tile.
TILE = 16
#: The share of the light a pixel is sent that a light must send it to matter to its tile.
from .scene_render_trial import SHARE as LEAST_THAT_MATTERS  # noqa: E402

#: The pictures too small to lay a tile's texels out for.
LEAST_SIDE = 128

LIGHTS_BY_TILE_BINDING = "lights_by_tile"
_NEARNESS_BINDING = "tiles_nearness"
_NORMALS_BINDING = "tiles_normals"
_TOLD_BINDING = "tiles_told"

# A tile's texels lie a row of tiles apart: the bits of the lights whose scattered light matters and
# of those whose mirrored light does, 32 to a texel, then the share of each that the others send.
_WORDS = (MOST_LIGHTS_AT_HAND + 31) // 32
_TEXELS_A_TILE = 2 * _WORDS + 1
# The most of the light the others are made up for: below it, 8 bits tell it well enough.
_MOST_OTHERS = 0.5

#: The ways of `rays_of`, the picture's size, the reciprocals of the near and far depths, and where
#: the lights' records start and how many there are.
LIGHTS_BY_TILE_PUSH_CONSTANT_FORMAT = "<28f2I"

#: `take_up_the_lights_of_the_tile(pixel, size)`, which has the surfaces' area lights leave out those
#: that do not matter to the tile of `pixel`, of a picture of `size`, where the pass told of them.
LIGHTS_BY_TILE_READ_SLANG = f"""
[[vk::binding({LIGHTS_BY_TILE_BINDING_NUMBER}, 0)]] Sampler2D {LIGHTS_BY_TILE_BINDING};

uint bits_of_a_texel(int2 at) {{
    uint4 bytes = uint4({LIGHTS_BY_TILE_BINDING}.Load(int3(at, 0)) * 255.0 + 0.5);
    return bytes.x | bytes.y << 8u | bytes.z << 16u | bytes.w << 24u;
}}

void take_up_the_lights_of_the_tile(int2 pixel, int2 size) {{
    uint width, height;
    {LIGHTS_BY_TILE_BINDING}.GetDimensions(width, height);
    if (width <= 1u) return;
    int2 tile = pixel / {TILE};
    int tiles_down = (size.y + {TILE - 1}) / {TILE};
    [ForceUnroll]
    for (int word = 0; word < {_WORDS}; word++) {{
        scattered_from[word] = bits_of_a_texel(tile + int2(0, word * tiles_down));
        mirrored_from[word] = bits_of_a_texel(tile + int2(0, ({_WORDS} + word) * tiles_down));
    }}
    float2 others = {LIGHTS_BY_TILE_BINDING}.Load(int3(tile + int2(0, {2 * _WORDS} * tiles_down), 0)).xy * {_MOST_OTHERS!r};
    made_up_for = 1.0 / (1.0 - others);
}}
"""

_VIEW_SLANG = """
struct View {
    float4 ray_origin;
    float4 ray_origin_x;
    float4 ray_origin_y;
    float4 ray_direction;
    float4 ray_direction_x;
    float4 ray_direction_y;
    float2 picture_size;
    float near_reciprocal;
    float far_reciprocal;
    uint first_light_texel;
    uint light_count;
};
[[vk::push_constant]] ConstantBuffer<View> view;
static const float PI = 3.14159265358979;
[[vk::binding(0, 0)]] Sampler2D records;
[[vk::binding(4, 0)]] Sampler2D clamped_images[MOST_IMAGES];
float srgb_to_linear(float c) { return c; }
interface LightRecords {
    static float4 texel(uint light, uint texel);
}
"""


@functools.cache
def lights_by_tile_slang() -> str:
    """The dispatch telling which lights matter to each tile, a group of it."""
    faces = AREA_LIGHT_FACES_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", "3")
    return (
        TEXELS_HELD_SLANG
        + _VIEW_SLANG
        + SURFACE_ALPHA_SLANG
        + faces
        + f"""
[[vk::binding(1, 0)]] Sampler2D {_NEARNESS_BINDING};
[[vk::binding(2, 0)]] Sampler2D {_NORMALS_BINDING};
[[vk::binding(5, 0)]] [format("rgba8")] RWTexture2D<float4> {_TOLD_BINDING};

static const uint MOST_LIGHTS = {MOST_LIGHTS_AT_HAND}u;
static const uint WORDS = {_WORDS}u;
static const uint LOOKED_AT = {(TILE // 2) ** 2}u;
// The roughness a surface's smoother and its rougher closures are looked at with, and between which
// of them one's own is taken as either.
static const float SMOOTH = 0.12;
static const float ROUGH = 0.5;
static const float BETWEEN = 0.3;
// What is summed, in whole numbers, which alone a group adds up.
static const float COUNTED_IN = 65536.0;

// The lights' records, read once for the tile's pixels.
groupshared float4 the_records[MOST_LIGHTS * TEXELS_PER_LIGHT];
// What each light sends each pixel, scattered and mirrored both ways, 10 bits of its logarithm each,
// which hold it to 3%.
groupshared uint sent[LOOKED_AT * MOST_LIGHTS];
// The bits of the lights that matter: scattered, then mirrored.
groupshared uint matters[2u * WORDS];
groupshared uint pixels_told;
groupshared uint others_scattered;
groupshared uint others_mirrored;

struct LightsOfTheGroup : LightRecords {{
    static float4 texel(uint light, uint texel) {{ return the_records[light * TEXELS_PER_LIGHT + texel]; }}
}}

uint3 packed_logarithm(float3 each) {{
    return uint3(clamp((log2(max(each, 1e-9)) + 30.0) * (1023.0 / 54.0) + 0.5, 0.0, 1023.0));
}}

float3 unpacked(uint packed) {{
    uint3 each = uint3(packed, packed >> 10u, packed >> 20u) & 1023u;
    float3 light = exp2(float3(each) * (54.0 / 1023.0) - 30.0);
    return float3(each.x == 0u ? 0.0 : light.x, each.y == 0u ? 0.0 : light.y, each.z == 0u ? 0.0 : light.z);
}}

// What the face of `light` sends a surface at `p`, in the frame of `t1`, `t2` and `n`: scattered, and
// mirrored as `own` and `other` take the light to the cosine's space.
float3 sent_by(uint light, float3 p, float3 n, float3 t1, float3 t2, float4 own, float4 other) {{
    float4 kind_intensity_cone_size = LightsOfTheGroup::texel(light, 0u);
    bool disk = kind_intensity_cone_size.x > 2.5;
    if (face_cannot_land<LightsOfTheGroup>(light, disk, p, n)) return float3(0.0, 0.0, 0.0);
    FaceSeen face = face_seen<LightsOfTheGroup>(light, disk, p, t1, t2, n);
    float brightness = dot(LightsOfTheGroup::texel(light, 1u).rgb * kind_intensity_cone_size.y, float3(0.2126, 0.7152, 0.0722));
    if (kind_intensity_cone_size.z > -1.5) {{
        float3 center = LightsOfTheGroup::texel(light, 2u).xyz;
        float fade = max((1.0 - kind_intensity_cone_size.z) * LightsOfTheGroup::texel(light, 2u).w, 1e-4);
        brightness *= smoothstep(kind_intensity_cone_size.z, kind_intensity_cone_size.z + fade,
                                 dot(normalize(p - center), LightsOfTheGroup::texel(light, 3u).xyz));
    }}
    float mirrored = brightness * LightsOfTheGroup::texel(light, 5u).w;
    return float3(
        brightness * face_form_factor(face.center, face.across, face.up, disk),
        mirrored * face_form_factor(taken(face.center, own), taken(face.across, own), taken(face.up, own), disk),
        mirrored * face_form_factor(taken(face.center, other), taken(face.across, other), taken(face.up, other), disk));
}}

[shader("compute")]
[numthreads({TILE // 2}, {TILE // 2}, 1)]
void main(uint3 tile : SV_GroupID, uint3 within : SV_GroupThreadID, uint index : SV_GroupIndex) {{
    uint count = min(view.light_count, MOST_LIGHTS);
    for (uint texel = index; texel < count * TEXELS_PER_LIGHT; texel += LOOKED_AT) {{
        the_records[texel] = texel_of(records, view.first_light_texel + texel);
    }}
    if (index < 2u * WORDS) matters[index] = 0u;
    if (index == 0u) pixels_told = others_scattered = others_mirrored = 0u;
    GroupMemoryBarrierWithGroupSync();

    find_the_live_lights();
    uint faces[WORDS];
    uint always[WORDS];
    uint stood_on[WORDS];
    for (uint word = 0u; word < WORDS; word++) faces[word] = always[word] = stood_on[word] = 0u;
    for (uint light = 0u; light < count; light++) {{
        float kind = LightsOfTheGroup::texel(light, 0u).x;
        if (kind < 1.5 || kind > 3.5) continue;
        uint its_bit = 1u << (light & 31u);
        float4 image = LightsOfTheGroup::texel(light, 6u);
        faces[light / 32u] |= its_bit;
        if (image.z > 0.0 || live_light_of(image.w) >= 0) always[light / 32u] |= its_bit;
        // Its glow may be shown as the image it is, which leaves less of the light it mirrors.
        else if (image.x > 0.5) stood_on[light / 32u] |= its_bit;
    }}

    int2 pixel = int2(tile.xy) * {TILE} + int2(within.xy) * 2;
    float nearness = all(pixel < int2(view.picture_size)) ? {_NEARNESS_BINDING}.Load(int3(pixel, 0)).r : 0.0;
    bool told = nearness > 0.0;
    float3 all_sent = float3(0.0, 0.0, 0.0);
    uint first = index * MOST_LIGHTS;
    if (told) {{
        float4 normal_and_roughness = {_NORMALS_BINDING}.Load(int3(pixel, 0));
        float3 n = normalize(normal_and_roughness.xyz);
        float roughness = clamp(roughness_held(normal_and_roughness.w), 0.0, 1.0);
        float depth = 1.0 / (nearness * (view.near_reciprocal - view.far_reciprocal) + view.far_reciprocal);
        float2 at = (float2(pixel) + 0.5) / view.picture_size * 2.0 - 1.0;
        float3 runs = view.ray_direction.xyz + at.x * view.ray_direction_x.xyz + at.y * view.ray_direction_y.xyz;
        float3 p = view.ray_origin.xyz + at.x * view.ray_origin_x.xyz + at.y * view.ray_origin_y.xyz + depth * runs;
        float3 v = -normalize(runs);
        if (dot(n, v) < 0.0) n = -n;
        float3 t1, t2;
        fitted_frame(n, v, t1, t2);
        float n_dot_v = saturate(dot(n, v));
        float4 own = mirrored_by(roughness, n_dot_v);
        float4 other = mirrored_by(roughness > BETWEEN ? SMOOTH : ROUGH, n_dot_v);
        for (uint light = 0u; light < count; light++) {{
            uint its_bit = 1u << (light & 31u);
            uint3 each = uint3(0u, 0u, 0u);
            if ((faces[light / 32u] & ~always[light / 32u] & its_bit) != 0u) {{
                float3 its_light = sent_by(light, p, n, t1, t2, own, other);
                each = packed_logarithm(its_light);
                all_sent += (stood_on[light / 32u] & its_bit) != 0u ? float3(its_light.x, 0.0, 0.0) : its_light;
            }}
            sent[first + light] = each.x | each.y << 10u | each.z << 20u;
        }}
        uint of_this[2u * WORDS];
        for (uint word = 0u; word < WORDS; word++) of_this[word] = of_this[WORDS + word] = 0u;
        for (uint light = 0u; light < count; light++) {{
            float3 its_light = unpacked(sent[first + light]);
            uint its_bit = 1u << (light & 31u);
            if (its_light.x > {LEAST_THAT_MATTERS!r} * all_sent.x) of_this[light / 32u] |= its_bit;
            if (any(its_light.yz > {LEAST_THAT_MATTERS!r} * all_sent.yz)) of_this[WORDS + light / 32u] |= its_bit;
        }}
        for (uint word = 0u; word < 2u * WORDS; word++) InterlockedOr(matters[word], of_this[word]);
        InterlockedAdd(pixels_told, 1u);
    }}
    GroupMemoryBarrierWithGroupSync();

    if (told) {{
        float2 others = float2(0.0, 0.0);
        for (uint light = 0u; light < count; light++) {{
            uint its_bit = 1u << (light & 31u);
            float3 its_light = unpacked(sent[first + light]);
            if ((matters[light / 32u] & its_bit) == 0u) others.x += its_light.x;
            if ((matters[WORDS + light / 32u] & its_bit) == 0u) others.y += its_light.y;
        }}
        others = saturate(others / max(all_sent.xy, 1e-9));
        InterlockedAdd(others_scattered, uint(others.x * COUNTED_IN));
        InterlockedAdd(others_mirrored, uint(others.y * COUNTED_IN));
    }}
    GroupMemoryBarrierWithGroupSync();

    if (index > 2u * WORDS) return;
    int tiles_down = (int(view.picture_size.y) + {TILE - 1}) / {TILE};
    float4 texel = float4(1.0, 1.0, 1.0, 1.0);
    if (index == 2u * WORDS) {{
        float2 others = float2(float(others_scattered), float(others_mirrored)) / (COUNTED_IN * float(max(pixels_told, 1u)));
        texel = float4(saturate(others / {_MOST_OTHERS!r}), 0.0, 0.0);
    }} else if (pixels_told > 0u) {{
        uint bits = matters[index] | always[index % WORDS];
        texel = float4(uint4(bits, bits >> 8u, bits >> 16u, bits >> 24u) & 255u) / 255.0;
    }}
    {_TOLD_BINDING}[int2(tile.xy) + int2(0, int(index) * tiles_down)] = texel;
}}
"""
    )


class LightsByTile:
    """The kernel telling which lights matter to each tile, and the texture it leaves them in."""

    def __init__(self, frame_gpu: Any) -> None:
        self._kernel = frame_gpu.create_compute_kernel(
            source=lights_by_tile_slang(), push_constant_size=struct.calcsize(LIGHTS_BY_TILE_PUSH_CONSTANT_FORMAT)
        )
        self.told = ProgramTexture("lights by tile", "rgba8_unorm", ("storage_binding", "texture_binding"), 1)

    def pass_telling_them(
        self, nearness: Any, normals: Any, seen: "list[float]", extent: "tuple[int, int]", depths: "list[float]",
        lights: "tuple[int, int]", scene_bindings: "dict[str, Any]",
    ) -> FramePass:
        """The pass telling the lights of each tile of a picture `extent` pixels from its `nearness` and
        `normals`, seen along `seen`, the numbers of `rays_of`, between `depths`, the reciprocals of the
        near and far depths. `lights` says where their records start, in texels, and how many they are,
        in the records `scene_bindings` holds."""
        across, down = extent
        return FramePass(
            "lights by tile",
            self._kernel,
            {
                "bindings": {
                    "records": scene_bindings["records"],
                    AREA_LIGHT_TABLE_BINDING: scene_bindings[AREA_LIGHT_TABLE_BINDING],
                    _NEARNESS_BINDING: nearness,
                    _NORMALS_BINDING: normals,
                    _TOLD_BINDING: self.told,
                },
                "group_count": Groups((-(-across // TILE), -(-down // TILE), 1)),
                "push_constants": PerFrame(
                    struct.pack(LIGHTS_BY_TILE_PUSH_CONSTANT_FORMAT, *seen, float(across), float(down), *depths, *lights)
                ),
            },
        )


def can_tell(extent: "tuple[int, int]") -> bool:
    """Whether a picture of `extent` is large enough to lay out every tile's texels, which take a row of
    tiles each of a texture half as high."""
    return min(extent) >= LEAST_SIDE
