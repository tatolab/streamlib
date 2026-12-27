# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang the vertex stage moves a mesh's corners with: its blend shapes, its skeleton's joints
and its transform, then the height map of its material, which moves each corner of the divided mesh
out along its normal, so the outline, the depth and the shadows are the relief's own."""

from __future__ import annotations

#: A mesh's blend shapes, joints and transform, read from the records it is handed.
DEFORMATIONS_SLANG = """// Move `position` and turn `normal` by each blend shape of the mesh whose record is at
// `record` of the records `held`, at the weight it is drawn at.
void apply_the_blend_shapes(Sampler2D held, uint record, uint point, inout float3 position,
                            inout float3 normal) {
    float4 blend_shapes = texel_of(held, record + 9);
    uint shape_count = uint(blend_shapes.z + 0.5);
    uint first = uint(blend_shapes.x + 0.5);
    uint point_count = uint(blend_shapes.y + 0.5);
    uint first_weight = uint(blend_shapes.w + 0.5);
    for (uint shape = 0u; shape < shape_count; shape++) {
        float weight = texel_of(held, first_weight + shape / 4u)[shape % 4u];
        if (weight == 0.0) continue;
        uint at = first + (shape * point_count + point) * TEXELS_PER_BLEND_SHAPE_POINT;
        position += weight * texel_of(deformations, at).xyz;
        normal += weight * texel_of(deformations, at + 1u).xyz;
    }
}

// Move `position` and turn `normal`, `front`, its triangle's front, `tangent` and `bitangent` by
// the joints of the skinned mesh whose record is at `record` of the records `held` that move its
// point `point`, each by its share: into its skeleton's space.
void apply_the_skin(Sampler2D held, uint record, uint point, inout float3 position,
                    inout float3 normal, inout float3 front, inout float3 tangent,
                    inout float3 bitangent) {
    float4 skin = texel_of(held, record + 10);
    uint joint_count = uint(skin.y + 0.5);
    if (joint_count == 0u) return;
    uint at = uint(skin.x + 0.5) + point * TEXELS_PER_SKINNED_POINT;
    float4 joints = texel_of(deformations, at);
    float4 weights = texel_of(deformations, at + 1u);
    uint first_joint = uint(skin.z + 0.5);
    // The joints' share-weighted transform: each texel is a column of a joint's transform, which
    // multiplies a row.
    float4 x = float4(0.0, 0.0, 0.0, 0.0), y = x, z = x;
    for (uint influence = 0u; influence < 4u; influence++) {
        float weight = weights[influence];
        if (weight == 0.0) continue;
        uint joint = min(uint(joints[influence] + 0.5), joint_count - 1u);
        uint column = first_joint + joint * TEXELS_PER_JOINT;
        x += weight * texel_of(held, column);
        y += weight * texel_of(held, column + 1u);
        z += weight * texel_of(held, column + 2u);
    }
    float4 point_row = float4(position, 1.0);
    position = float3(dot(point_row, x), dot(point_row, y), dot(point_row, z));
    normal = float3(dot(normal, x.xyz), dot(normal, y.xyz), dot(normal, z.xyz));
    front = float3(dot(front, x.xyz), dot(front, y.xyz), dot(front, z.xyz));
    tangent = float3(dot(tangent, x.xyz), dot(tangent, y.xyz), dot(tangent, z.xyz));
    bitangent = float3(dot(bitangent, x.xyz), dot(bitangent, y.xyz), dot(bitangent, z.xyz));
}

// Where the mesh whose record is at `record` of the records `held` places `position` of its own
// space. Row vectors, as USD: a point lands at `p * M`.
float3 placed_by(Sampler2D held, uint record, float3 position) {
    return position.x * texel_of(held, record).xyz + position.y * texel_of(held, record + 1).xyz
         + position.z * texel_of(held, record + 2).xyz + texel_of(held, record + 3).xyz;
}

"""

#: What the displacement of a corner starts with, which `NOT_DISPLACED_SLANG` leaves it at.
_DISPLACED_SLANG = """// How far the height map of `material`, as the records `held` give it, moves a corner whose texture
// coordinates are `st` out along its normal, in the stage's units, and `along`, the way it goes in its mesh's space; 0 for a corner
// of a mesh without heights, or of a seam, which stays where it is. `moved_along` is the way as
// `displaced_surfaces` packs it, and `record` the mesh's.
float height_of(Sampler2D held, uint record, int material, uint moved_along, float2 st, out float3 along) {
    along = float3(0.0, 0.0, 1.0);
"""

_READ_FROM_THE_HEIGHT_MAP_SLANG = """    float level = texel_of(held, record + 12u).x - 1.0;
    if (level < 0.0 || material < 0 || moved_along == 0u) return 0.0;
    float4 map = texel_of(held, material_record(material) + TEXELS_PER_MATERIAL - 2u);
    if (map.x < 0.5) return 0.0;
    uint packed = moved_along - 1u;
    along.xy = float2(float(packed % 4096u), float(packed / 4096u)) / 4095.0 * 2.0 - 1.0;
    along.z = 1.0 - abs(along.x) - abs(along.y);
    if (along.z < 0.0) {
        along.xy = float2((1.0 - abs(along.y)) * (along.x < 0.0 ? -1.0 : 1.0),
                          (1.0 - abs(along.x)) * (along.y < 0.0 ? -1.0 : 1.0));
    }
    float4 placed = texel_of(held, material_record(material) + TEXELS_PER_MATERIAL - 1u);
    float2 at = st * placed.xy - placed.zw;
    float4 texel = images[NonUniformResourceIndex(uint(map.x - 0.5))].SampleLevel(float2(at.x, 1.0 - at.y), level);
    return texel[uint(map.w + 0.5)] * map.y + map.z;
}

"""

_MOVED_BY_THE_HEIGHTS_SLANG = """// How a corner of a copy of `copy_size` is moved on the stage by the `height` that `height_of` reads,
// as the records `held` place its mesh.
float3 moved_by_its_heights(Sampler2D held, uint record, int material, uint moved_along, float2 st,
                            float3 copy_size, out float height) {
    float3 along;
    height = height_of(held, record, material, moved_along, st, along);
    float3 outward = (along.x * texel_of(held, record + 4u).xyz + along.y * texel_of(held, record + 5u).xyz
                    + along.z * texel_of(held, record + 6u).xyz)
                   / max(abs(copy_size), float3(1e-12, 1e-12, 1e-12)) * sign(copy_size);
    return outward * (height / max(length(outward), 1e-12));
}

"""

#: How far a corner is moved by its material's heights, and where to.
DISPLACEMENT_SLANG = _DISPLACED_SLANG + _READ_FROM_THE_HEIGHT_MAP_SLANG + _MOVED_BY_THE_HEIGHTS_SLANG


def without_heights(vertex_source: str) -> str:
    """`vertex_source` moving no corner by a height map, for a pass that draws none its material's
    heights move and binds no images."""
    assert vertex_source.count(_READ_FROM_THE_HEIGHT_MAP_SLANG) == 1
    return vertex_source.replace(_READ_FROM_THE_HEIGHT_MAP_SLANG, "    return 0.0;\n}\n\n")
