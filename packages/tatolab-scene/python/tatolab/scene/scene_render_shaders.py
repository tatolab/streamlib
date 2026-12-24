# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Slang a Scene Render node draws with, and the push-constant block both its passes share.

One draw draws the whole scene. The vertex stage takes each corner from the vertex buffer, its
mesh's transforms from the records texture, and takes it into clip space. The color pass shades
each fragment with its material's Preview Surface inputs, read from the records texture and the
images, lit by the scene's lights; the depth pass writes how near each fragment is. The vertices'
and textures' layout is `drawing_textures` in the wheel's Rust.
"""

from __future__ import annotations

import struct

from . import _native
from .scene_render_card_slots import (
    CARD_BINDINGS_SLANG,
    CARD_EDGE_READ_SLANG,
    CARD_IMAGE_SLOTS,
    CARD_READS_SLANG,
)
from .scene_render_color_pass_outputs import COLOR_PASS_OUTPUTS_SLANG
from .scene_render_frame_passes import HDR_BRIGHTEST
from .scene_render_area_lights import AREA_LIGHT_SLANG
from .scene_render_occlusion import AMBIENT_OCCLUSION_READ_SLANG
from .scene_render_reflections import SCENE_REFLECTIONS_READ_SLANG
from .scene_render_dome_suns import dome_suns_read_slang
from .scene_render_shadows import SHADOW_READ_SLANG, SHADOW_VIEWS_BINDING
from .scene_render_environment import DFG_BINDING, IRRADIANCE_BINDING, SPECULAR_BINDING, SPECULAR_LEVELS
from .preview_surface_materialx import LEFT_TO_MATERIALX_SLANG

#: `float4 clip_column_0..3; float3 eye; uint light_count; float3 forward; uint
#: first_material_texel; uint first_light_texel; float near; float far; uint flags; uint
#: corner_count; uint card_slots_0; uint card_slots_1;`, little-endian.
SCENE_RENDER_PUSH_CONSTANT_FORMAT = "<16f3fI3fIIffIIII"
SCENE_RENDER_PUSH_CONSTANT_SIZE = struct.calcsize(SCENE_RENDER_PUSH_CONSTANT_FORMAT)

#: `flags`: the camera is orthographic.
FLAG_ORTHOGRAPHIC = 1
#: `flags`: the stage's up axis is Z.
FLAG_Z_UP = 2
#: `flags`: how many face points are bound in `face_points`, in the bits from this one up.
FACE_POINT_COUNT_SHIFT = 8
#: The most face points the vertex stage takes: each corner of a face's grid reads every point,
#: so a cloud of points wired in by mistake would stall the GPU. Face landmarks hands on 478.
MOST_FACE_POINTS = 1024

#: The binding of the deformations texture: after the records, the images and every image slot's.
DEFORMATIONS_BINDING = 2 + 3 * CARD_IMAGE_SLOTS
#: The binding of the face points the vertex stage lays each live face's grid over.
FACE_POINTS_BINDING = DEFORMATIONS_BINDING + 1
#: The bindings of the cubes and table the color pass lights a dome light's image with.
ENVIRONMENT_FIRST_BINDING = FACE_POINTS_BINDING + 1
#: The bindings of the shadow views and the shadow atlas, after the environment's three.
SHADOW_VIEWS_BINDING_NUMBER = ENVIRONMENT_FIRST_BINDING + 3
SHADOW_ATLAS_BINDING_NUMBER = SHADOW_VIEWS_BINDING_NUMBER + 1
#: The binding of the ambient occlusion the color pass dims the dome's light by.
AMBIENT_OCCLUSION_BINDING_NUMBER = SHADOW_ATLAS_BINDING_NUMBER + 1
#: The binding of the table the color pass lights a rect or disk light's face with.
AREA_LIGHT_TABLE_BINDING_NUMBER = AMBIENT_OCCLUSION_BINDING_NUMBER + 1
#: The binding of the atlas of the shadows camera cards cast, drawn again each frame.
CARD_SHADOW_ATLAS_BINDING_NUMBER = AREA_LIGHT_TABLE_BINDING_NUMBER + 1
#: The binding of the images again, read through a sampler that clamps at their edges.
CLAMPED_IMAGES_BINDING_NUMBER = CARD_SHADOW_ATLAS_BINDING_NUMBER + 1
#: The bindings of the scene's reflections the color pass reads in place of the dome's and the
#: nearness they were traced for, past the one a MaterialX pass binds its own values at.
SCENE_REFLECTIONS_BINDING_NUMBER = CLAMPED_IMAGES_BINDING_NUMBER + 2
SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER = SCENE_REFLECTIONS_BINDING_NUMBER + 1
#: The first of the two bindings of the cubes of the dome's suns' light, past the three the
#: picture behind clear glass is bound at.
SUNS_SPECULAR_BINDING_NUMBER = SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER + 4

#: The textures' layout, as the wheel's Rust writes them.
_LAYOUT_SLANG = "\n".join(
    f"static const uint {name} = {getattr(_native.DrawingTextures, name)};"
    for name in (
        "DATA_TEXTURE_WIDTH",
        "TEXELS_PER_MESH",
        "TEXELS_PER_MATERIAL_INPUT",
        "TEXELS_PER_MATERIAL",
        "TEXELS_PER_LIGHT",
        "TEXELS_PER_BLEND_SHAPE_POINT",
        "TEXELS_PER_SKINNED_POINT",
        "TEXELS_PER_JOINT",
        "GRID_KIND_BACKGROUND",
        "GRID_KIND_OCCLUDER",
        "GRID_KIND_FACE",
        "MOST_IMAGES",
    )
)

# Declared identically in every stage: reflection unions them.
_SHARED_SLANG = """
struct SceneRenderPushConstants {
    float4 clip_column_0;
    float4 clip_column_1;
    float4 clip_column_2;
    float4 clip_column_3;
    float3 eye;
    uint light_count;
    float3 forward;
    uint first_material_texel;
    uint first_light_texel;
    float near;
    float far;
    uint flags;
    uint corner_count;
    uint card_slots_0;
    uint card_slots_1;
};
[[vk::push_constant]] ConstantBuffer<SceneRenderPushConstants> view;

[[vk::binding(0, 0)]] Sampler2D records;
// Every image a material or a light reads, by the index its records name, white past them:
// through a sampler that repeats them, and through one that clamps at their edges, so a read of
// an image that does not repeat takes in nothing of its other edge at any mip level.
[[vk::binding(1, 0)]] Sampler2D images[MOST_IMAGES];
[[vk::binding(THE_CLAMPED_IMAGES_BINDING, 0)]] Sampler2D clamped_images[MOST_IMAGES];
THE_CARD_BINDINGS
[[vk::binding(THE_DEFORMATIONS_BINDING, 0)]] Sampler2D deformations;

THE_TEXTURES_LAYOUT
static const uint FLAG_ORTHOGRAPHIC = 1u;
static const uint FLAG_Z_UP = 2u;
static const float PI = 3.14159265358979;

// How the texture coordinates change from one pixel to the next across and down: `ddx` then
// `ddy`, taken at the top of each fragment stage, where every pixel of a quad runs, so a
// material's texture read picks its mip level from them wherever it is read.
static float4 st_slopes;

// The mask value below which a camera card, its shadow or a background is cut away. The depth,
// pick and shadow passes cut at the mask's middle; the color pass cuts lower and fades the
// card in over its mask's edge.
static float card_mask_cut = 0.5;

float4 texel_of(Sampler2D data, uint index) {
    return data.Load(int3(int(index % DATA_TEXTURE_WIDTH), int(index / DATA_TEXTURE_WIDTH), 0));
}

struct VertexToFragment {
    float4 clip_position : SV_Position;
    float3 world_position : WORLD_POSITION;
    float3 world_normal : WORLD_NORMAL;
    // The way the texture's s runs across the surface, in the stage's space, and in w which way
    // its t runs: along the normal crossed with it, or the other way.
    float4 world_tangent : WORLD_TANGENT;
    float2 texture_coordinates : TEXTURE_COORDINATES;
    nointerpolation int material : MATERIAL;
    nointerpolation float3 display_color : DISPLAY_COLOR;
    nointerpolation float double_sided : DOUBLE_SIDED;
    // Which of its mesh's faces the corner draws: FACES_OF_THE_MESH, or, for a double-sided
    // see-through mesh laid out twice, FACES_TURNED_AWAY or FACES_TURNED_TOWARD the eye.
    nointerpolation float faces : FACES;
    // The normal of the corner's triangle on its front, the side its corners wind
    // counter-clockwise around in the mesh's own space, in the stage's space.
    nointerpolation float3 face_normal : FACE_NORMAL;
    // How far ahead of the camera the corner is, along its view axis, in the units its clip
    // range is in.
    float camera_depth : CAMERA_DEPTH;
    // The index of the corner's mesh in the drawing plus one; 0 for a corner of no mesh.
    nointerpolation float mesh : MESH;
    // For a camera card or background, the image slot it draws from plus one, negated for a
    // card's shadow; 0 for any other corner.
    nointerpolation int card : CARD;
    // The kind of grid the corner is of: 0 for what stands in the scene, or
    // GRID_KIND_BACKGROUND or GRID_KIND_OCCLUDER, which a face's grid is drawn as.
    nointerpolation uint kind : KIND;
    // The shadow atlas's tile the shadow pass draws the corner into; 0 in every other pass.
    nointerpolation uint shadow_tile : SHADOW_TILE;
    // What a copy of an instanced object multiplies its surface's color by; white for
    // anything else.
    nointerpolation float3 tint : TINT;
    // Which copy of an instanced object the corner is of, plus one; 0 for anything else.
    nointerpolation float copy : COPY;
};

// Whether a fragment is of what stands in the scene: no background or occluder, which no depth
// is read of and no pick names.
bool stands_in_the_scene(VertexToFragment fragment) {
    return fragment.kind == 0u && fragment.card >= 0;
}

THE_CARD_READS

// The image slot camera card `number` draws from plus one, or 0 for a card not drawn.
uint card_slot_of(uint number) {
    if (number < 1u || number > 8u) return 0u;
    uint ordinal = number - 1u;
    uint packed = ordinal < 4u ? view.card_slots_0 : view.card_slots_1;
    return (packed >> ((ordinal % 4u) * 8u)) & 0xFFu;
}

// A camera card's texture coordinates as its images are read: their rows run down.
float2 card_st(float2 texture_coordinates) {
    return float2(texture_coordinates.x, 1.0 - texture_coordinates.y);
}

float srgb_to_linear(float c) {
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

// A texture coordinate past an edge, read as `wrap` says: 0 repeat, 1 clamp, 2 mirror, 3 black.
float wrapped(float t, float wrap) {
    if (wrap < 0.5) return frac(t);
    if (wrap < 2.5 && wrap > 1.5) {
        float twice = frac(t * 0.5) * 2.0;
        return twice > 1.0 ? 2.0 - twice : twice;
    }
    return saturate(t);
}

// One material input at the record texel `at`: its value, or its image read at `st`, made linear
// where it is sRGB, then scaled and biased, the channel it takes spread over three components.
// The fourth component is the texel's alpha.
float4 material_input(uint at, float2 st) {
    float4 value = texel_of(records, at);
    if (value.w < 0.5) {
        return float4(value.xyz, 1.0);
    }
    uint image = uint(texel_of(records, at + 1).x + 0.5);
    float4 scale = texel_of(records, at + 2);
    float4 bias = texel_of(records, at + 3);
    float4 read_mode = texel_of(records, at + 4);
    // Black past an edge only along the axis whose wrap is black.
    bool black_across = (st.x < 0.0 || st.x > 1.0) && read_mode.z > 2.5;
    bool black_down = (st.y < 0.0 || st.y > 1.0) && read_mode.w > 2.5;
    float4 texel = float4(0.0, 0.0, 0.0, 0.0);
    if (!black_across && !black_down) {
        if (image < MOST_IMAGES) {
            // Read through the mip level the coordinates' slopes call for. USD's coordinates
            // start at an image's bottom, its rows at its top.
            if (read_mode.z < 0.5 && read_mode.w < 0.5) {
                // Repeating both ways, as the sampler does, filtering across the seam.
                texel = images[NonUniformResourceIndex(image)].SampleGrad(
                    float2(st.x, 1.0 - st.y), st_slopes.xy, st_slopes.zw);
            } else {
                // Clamped, mirrored or black along either axis: wrapped here and read through
                // the sampler that clamps, so nothing of the other edge is taken in.
                float2 within = float2(wrapped(st.x, read_mode.z), 1.0 - wrapped(st.y, read_mode.w));
                texel = clamped_images[NonUniformResourceIndex(image)].SampleGrad(
                    within, st_slopes.xy, st_slopes.zw);
            }
        } else {
            // Past the images the shaders read: white, as an image that cannot be read is.
            texel = float4(1.0, 1.0, 1.0, 1.0);
        }
    }
    if (read_mode.y > 0.5) {
        texel.rgb = float3(srgb_to_linear(texel.r), srgb_to_linear(texel.g), srgb_to_linear(texel.b));
    }
    texel = texel * scale + bias;
    float channel = read_mode.x;
    if (channel < 0.5) return texel;
    float taken = channel < 1.5 ? texel.r : channel < 2.5 ? texel.g : channel < 3.5 ? texel.b : texel.a;
    return float4(taken, taken, taken, texel.a);
}

uint material_record(int material) {
    return view.first_material_texel + uint(material) * TEXELS_PER_MATERIAL;
}

uint input_texel(uint record, uint input) {
    return record + 1 + input * TEXELS_PER_MATERIAL_INPUT;
}

// How opaque a blended material leaves `fragment`, which the color pass lays over what is drawn
// behind it; 1 for a fragment of anything else.
float blended_opacity(VertexToFragment fragment) {
    if (fragment.card != 0 || fragment.material < 0) return 1.0;
    uint record = material_record(fragment.material);
    if (texel_of(records, record).x > 0.0) return 1.0;
    return saturate(material_input(input_texel(record, 1), fragment.texture_coordinates).x);
}

// Whether `fragment`'s opacity fades all of its light, as a Preview Surface's `presence` mode
// does; otherwise it fades the diffuse light only, and the reflection and the light the surface
// gives off stay whole, as clear glass still reflects.
bool fades_all_of_its_light(VertexToFragment fragment) {
    if (fragment.card != 0 || fragment.material < 0) return true;
    return texel_of(records, material_record(fragment.material)).y > 0.5;
}

// Which way the eye sees `fragment` from, unit length.
float3 towards_the_eye(VertexToFragment fragment) {
    return (view.flags & FLAG_ORTHOGRAPHIC) != 0u
         ? -view.forward
         : normalize(view.eye - fragment.world_position);
}

// Drop every fragment of a card shadow's caster, which only the card shadow pass draws, a
// fragment of a camera card or a camera background outside its mask, a fragment of a
// single-sided mesh's triangle that faces away from the eye, as a viewer culls it, one of the
// faces a double-sided see-through mesh's other layout draws, and one its
// material cuts away: below its opacity threshold, or, for a blended
// material whose opacity fades all of its light, where it is wholly transparent.
void discard_what_is_not_drawn(VertexToFragment fragment) {
    if (fragment.card < 0) discard;
    if (fragment.card != 0) {
        // A camera card is cut out by its mask, as a background is.
        float mask = card_mask(uint(abs(fragment.card)), card_st(fragment.texture_coordinates));
        if (mask < card_mask_cut) discard;
        return;
    }
    bool turned_toward = dot(fragment.face_normal, towards_the_eye(fragment)) >= 0.0;
    if (fragment.double_sided < 0.5 && !turned_toward) discard;
    // A double-sided see-through mesh is laid out twice, so its faces turned away from the eye
    // are drawn before, and seen through, those turned toward it.
    if (fragment.faces > 1.5 && !turned_toward) discard;
    if (fragment.faces > 0.5 && fragment.faces < 1.5 && turned_toward) discard;
    discard_what_its_material_cuts_away(fragment);
}

// Drop a fragment its material cuts away: below its opacity threshold, or, for a blended
// material whose opacity fades all of its light, where it is wholly transparent. Clear glass is
// kept, since it still reflects.
void discard_what_its_material_cuts_away(VertexToFragment fragment) {
    if (fragment.material < 0) return;
    uint record = material_record(fragment.material);
    float4 cut_and_fade = texel_of(records, record);
    float opacity = material_input(input_texel(record, 1), fragment.texture_coordinates).x;
    if (cut_and_fade.x > 0.0) {
        if (opacity < cut_and_fade.x) discard;
    } else if (opacity <= 0.0 && cut_and_fade.y > 0.5) {
        discard;
    }
}
""".replace("THE_TEXTURES_LAYOUT", _LAYOUT_SLANG).replace(
    "THE_CARD_BINDINGS", CARD_BINDINGS_SLANG
).replace("THE_CARD_READS", CARD_READS_SLANG).replace(
    "THE_DEFORMATIONS_BINDING", str(DEFORMATIONS_BINDING)
).replace("THE_CLAMPED_IMAGES_BINDING", str(CLAMPED_IMAGES_BINDING_NUMBER))

SCENE_RENDER_VERTEX_SLANG = _SHARED_SLANG + """
// The depth a camera background is drawn at: behind everything the far plane keeps.
static const float BACKGROUND_DEPTH = 0.999999;

// How far below a card's bottom edge its shadow's caster reaches, in the card's units.
static const float CARD_CASTER_REACH = 1.0;

// The face points wired into Scene Render, three numbers to a point: across and down the video
// from its top left, as shares of its width and height, and depth from the middle of the points
// on the scale of across. `flags` counts them.
[[vk::binding(THE_FACE_POINTS_BINDING, 0)]] StructuredBuffer<float> face_points;
static const uint FACE_POINT_COUNT_SHIFT = THE_FACE_POINT_COUNT_SHIFT;

// How far behind the face points a face's surface is drawn, in centimeters, beyond how far the
// points' depths stray from the face's.
static const float FACE_SET_BACK = 1.0;

// How many of its cells from the nearest face point a face grid's cell is still drawn: past
// that it is off the face.
static const float FACE_REACH_IN_CELLS = 1.0;

// How many cells a face's grid has along each side.
static const float FACE_GRID_CELLS = THE_FACE_GRID_CELLS;

// How far behind the nearest face point near a corner, in centimeters, the points it takes its
// depth from may be: a turned face's far cheek and eye, which the nose and brow hide, land on
// them in the video, and the surface there is the near one.
static const float FACE_FRONT_DEPTH = 1.5;

float3 face_point(uint index) {
    return float3(face_points[index * 3u], face_points[index * 3u + 1u],
                  face_points[index * 3u + 2u]);
}

// Where a corner of a face's grid is in front of the stage's camera, in centimeters, as the
// camera sees the face points: its place across and down the box the points fill, at the depth
// the nearest points in front have there, a little behind them. `projection` holds the tangents
// of half the camera's angles of view across and up, then the depth of the middle of the points
// in centimeters. Whether its cell is drawn comes back in `drawn`: not with fewer than three
// points, nor off the face.
float3 face_corner(float2 place_in_the_box, float2 middle_of_its_cell, float3 projection,
                   out bool drawn) {
    uint count = view.flags >> FACE_POINT_COUNT_SHIFT;
    drawn = false;
    if (count < 3u) return float3(0.0, 0.0, 0.0);
    // Down the video as far as across, at any depth.
    float2 to_across = float2(1.0, projection.y / max(projection.x, 1e-6));
    float points_depth = projection.z;
    float frame_width_there = 2.0 * projection.x * points_depth;
    float2 lowest = float2(1e9, 1e9);
    float2 highest = float2(-1e9, -1e9);
    for (uint index = 0u; index < count; index++) {
        float2 point = face_point(index).xy;
        lowest = min(lowest, point);
        highest = max(highest, point);
    }
    float2 span = highest - lowest;
    float2 place = lowest + place_in_the_box * span;
    float2 middle = lowest + middle_of_its_cell * span;
    // The same for every corner of the cell, so all six agree whether it is drawn.
    float2 cell = span * to_across / FACE_GRID_CELLS;
    float reach = FACE_REACH_IN_CELLS * max(cell.x, cell.y);
    float nearest = 1e9;
    // The depth of the frontmost point within reach of the corner.
    float front = 1e9;
    for (uint index = 0u; index < count; index++) {
        float3 point = face_point(index);
        float2 from_middle = (point.xy - middle) * to_across;
        nearest = min(nearest, dot(from_middle, from_middle));
        float2 from_place = (point.xy - place) * to_across;
        if (dot(from_place, from_place) <= reach * reach) front = min(front, point.z);
    }
    if (nearest > reach * reach) return float3(0.0, 0.0, 0.0);
    drawn = true;
    // A corner with no point within reach takes its depth from all of them.
    float deepest_taken = front < 1e8 ? front + FACE_FRONT_DEPTH / frame_width_there : 1e9;
    float weights = 0.0;
    float weighted_depth = 0.0;
    for (uint index = 0u; index < count; index++) {
        float3 point = face_point(index);
        if (point.z > deepest_taken) continue;
        // Weighed by the inverse fourth power of its distance, so the nearest points set the
        // depth.
        float2 from_place = (point.xy - place) * to_across;
        float apart = dot(from_place, from_place) + 1e-12;
        float weight = 1.0 / (apart * apart);
        weights += weight;
        weighted_depth += weight * point.z;
    }
    float ahead = points_depth + (weighted_depth / weights) * frame_width_there + FACE_SET_BACK;
    return float3((place.x * 2.0 - 1.0) * projection.x * ahead,
                  (1.0 - place.y * 2.0) * projection.y * ahead, -ahead);
}

// One corner as the vertex buffer holds it, `VERTEX_INPUT` in `scene_render`.
struct Corner {
    // Its position in its mesh's space, and its mesh's index.
    [[vk::location(0)]] float4 position_and_mesh : POSITION;
    [[vk::location(1)]] float3 normal : NORMAL;
    [[vk::location(2)]] float2 texture_coordinates : TEXCOORD0;
    // The normal of its triangle's front, the side its corners wind counter-clockwise around,
    // in its mesh's space.
    [[vk::location(3)]] float3 front : FRONT;
    // The index of its mesh's point it is at, which the mesh's blend shapes move.
    [[vk::location(4)]] float point : POINT;
    // Which of its mesh's faces it draws, as `VertexToFragment.faces` says.
    [[vk::location(5)]] float faces : FACES;
    // The way its texture's s runs, in its mesh's space, and in w which way t runs.
    [[vk::location(6)]] float4 tangent : TANGENT;
    // What the instance drawing it is, from its row of the instances buffer, as
    // `scene_render_instances` writes it: where the copy it draws is, and in w the shadow
    // atlas's tile it draws into; the copy's size along each axis, and in w which copy of an
    // instanced object it is plus one, 0 for an instance drawing the scene; and its color.
    [[vk::location(7)]] float4 copy_at_and_tile : COPY_AT;
    [[vk::location(8)]] float4 copy_size_and_number : COPY_SIZE;
    [[vk::location(9)]] float4 copy_color : COPY_COLOR;
};

// Move `position` and turn `normal` by each blend shape of the mesh whose record is at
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

VertexToFragment main(Corner corner, uint vertex_index : SV_VulkanVertexID) {
    VertexToFragment output;
    output.world_position = float3(0.0, 0.0, 0.0);
    output.world_normal = float3(0.0, 0.0, 1.0);
    output.world_tangent = float4(1.0, 0.0, 0.0, 1.0);
    output.texture_coordinates = float2(0.0, 0.0);
    output.material = -1;
    output.display_color = float3(1.0, 1.0, 1.0);
    output.double_sided = 1.0;
    output.faces = corner.faces;
    output.face_normal = float3(0.0, 0.0, 1.0);
    output.camera_depth = 0.0;
    output.mesh = 0.0;
    output.card = 0;
    output.kind = 0u;
    output.shadow_tile = 0u;
    output.tint = float3(1.0, 1.0, 1.0);
    output.copy = 0.0;
    if (vertex_index >= view.corner_count) {
        // Behind the near plane: an empty scene's draw draws nothing.
        output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
        return output;
    }
    float3 position = corner.position_and_mesh.xyz;
    float3 normal = corner.normal;
    uint record = uint(corner.position_and_mesh.w + 0.5) * TEXELS_PER_MESH;
    // The shadow atlas's tile the shadow pass draws this instance into.
    uint tile = uint(corner.copy_at_and_tile.w + 0.5);
    // Where a copy of an instanced object is and its size along each axis: the corner as its
    // mesh places it is scaled by the size and moved to where the copy is. An instance drawing
    // the scene is at the origin at size 1.
    float3 copy_at = corner.copy_at_and_tile.xyz;
    float3 copy_size = corner.copy_size_and_number.xyz;
    bool drawing_a_copy = corner.copy_size_and_number.w > 0.5;
    uint instanced_object = uint(texel_of(records, record + 10).w + 0.5);
    if ((instanced_object != 0u) != drawing_a_copy) {
        // An instanced mesh in a draw of the scene, which the draw of its copies draws instead,
        // or a mesh drawn once in a draw of copies: behind the near plane.
        output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
        return output;
    }
    output.tint = corner.copy_color.rgb;
    output.copy = corner.copy_size_and_number.w;
    uint point = uint(corner.point + 0.5);
    apply_the_blend_shapes(records, record, point, position, normal);
    // The front a single-sided triangle is culled by turns with its corners: the provoking
    // corner's, which the fragment reads.
    float3 front = corner.front;
    float3 tangent = corner.tangent.xyz;
    // The way t runs, turned with the rest, so a joint that mirrors turns it over too.
    float3 bitangent = cross(normal, tangent) * corner.tangent.w;
    apply_the_skin(records, record, point, position, normal, front, tangent, bitangent);
    float handedness = dot(cross(normal, tangent), bitangent) < 0.0 ? -1.0 : 1.0;
    float4 drawn_as = texel_of(records, record + 7);
    output.kind = uint(texel_of(records, record + 8).w + 0.5);
    float3 up = (view.flags & FLAG_Z_UP) != 0u ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
    if (output.kind == GRID_KIND_BACKGROUND) {
        // A camera background: its video spread over the picture from its quad's coordinates,
        // as tall as the picture and centered, behind everything.
        uint slot = card_slot_of(uint(drawn_as.z + 0.5));
        if (slot == 0u) {
            output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
            return output;
        }
        uint video_width = 1u, video_height = 1u;
        card_video_size(slot, video_width, video_height);
        float video_aspect = float(video_width) / float(max(video_height, 1u));
        // How wide the picture is for its height: the clip transform scales the eye's sideways
        // and upward axes by its height and its width.
        float picture_aspect = length(view.clip_column_1.xyz) / max(length(view.clip_column_0.xyz), 1e-12);
        float2 st = corner.texture_coordinates;
        output.texture_coordinates = st;
        output.card = int(slot);
        // Clip y points down, and the quad's coordinates run up from its bottom.
        output.clip_position = float4((st.x * 2.0 - 1.0) * video_aspect / picture_aspect,
                                      1.0 - st.y * 2.0, BACKGROUND_DEPTH, 1.0);
        output.camera_depth = view.far;
        return output;
    }
    if (output.kind == GRID_KIND_FACE) {
        // The grid of a live face: laid over the face points, where the stage's camera sees
        // them, and hiding what is behind it as a head occluder does.
        bool drawn;
        // Its record holds its projection after each row of its normal transform.
        float3 projection = float3(texel_of(records, record + 4).w,
                                   texel_of(records, record + 5).w,
                                   texel_of(records, record + 6).w);
        position = face_corner(corner.position_and_mesh.xy, corner.texture_coordinates,
                               projection, drawn);
        // Never in front of the face's front plane, which its record holds as its color and
        // relief, so what is worn on the face always shows: pushed back along its ray to it.
        float3 facing = texel_of(records, record + 8).xyz;
        float front_plane = drawn_as.w;
        if (drawn && dot(facing, position) > front_plane) {
            float3 ray = normalize(position);
            float toward = dot(facing, ray);
            // A face turned away from the camera has no front plane along the ray.
            drawn = toward < -1e-3;
            position = drawn ? ray * (front_plane / toward) : position;
        }
        if (!drawn) {
            output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
            return output;
        }
        normal = float3(0.0, 0.0, 1.0);
        output.kind = GRID_KIND_OCCLUDER;
    }
    if (drawn_as.z != 0.0) {
        // A camera card: as wide as its video for its height, pushed toward its front by its
        // depth picture, its nearest part `relief` ahead.
        uint slot = card_slot_of(uint(abs(drawn_as.z) + 0.5));
        if (slot == 0u) {
            // No video wired for it: behind the near plane.
            output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
            return output;
        }
        float2 st = card_st(corner.texture_coordinates);
        uint video_width = 1u, video_height = 1u;
        card_video_size(slot, video_width, video_height);
        position.x *= float(video_width) / float(max(video_height, 1u));
        position += normal * (drawn_as.w * saturate(card_depth(slot, st)));
        if (drawn_as.z < 0.0 && corner.texture_coordinates.y < 1e-4) {
            // A shadow's caster carries its bottom row on down, as the person goes on below
            // where the video cuts them off, so the shadow does not end in the frame's edge.
            position -= up * CARD_CASTER_REACH;
        }
        output.card = drawn_as.z > 0.0 ? int(slot) : -int(slot);
    }
    float3 placed = placed_by(records, record, position);
    float3 normal_row_0 = texel_of(records, record + 4).xyz;
    float3 normal_row_1 = texel_of(records, record + 5).xyz;
    float3 normal_row_2 = texel_of(records, record + 6).xyz;
    float3 world = placed * copy_size + copy_at;
    // A normal is scaled by the size's inverse, so it stays square to a surface stretched more
    // along one axis than another.
    float3 normal_scale = 1.0 / max(abs(copy_size), float3(1e-12, 1e-12, 1e-12)) * sign(copy_size);
    output.world_position = world;
    output.world_normal = (normal.x * normal_row_0 + normal.y * normal_row_1
                        + normal.z * normal_row_2) * normal_scale;
    // A tangent lies along the surface, so it is placed as a direction is, and a transform that
    // mirrors turns the way t runs over.
    float3 place_row_0 = texel_of(records, record).xyz;
    float3 place_row_1 = texel_of(records, record + 1).xyz;
    float3 place_row_2 = texel_of(records, record + 2).xyz;
    float mirrors = dot(place_row_0, cross(place_row_1, place_row_2)) < 0.0 ? -1.0 : 1.0;
    float copy_mirrors = copy_size.x * copy_size.y * copy_size.z < 0.0 ? -1.0 : 1.0;
    output.world_tangent = float4((tangent.x * place_row_0 + tangent.y * place_row_1
                                   + tangent.z * place_row_2) * copy_size,
                                  handedness * mirrors * copy_mirrors);
    // The triangle's front, so a face is culled whole or not at all, whatever way its corners'
    // normals lean at a silhouette or a crease. Taken as a normal is, it stays on the side its
    // corners wind counter-clockwise around, a transform that mirrors or not.
    output.face_normal = (front.x * normal_row_0 + front.y * normal_row_1
                        + front.z * normal_row_2) * normal_scale;
    output.texture_coordinates = corner.texture_coordinates;
    output.material = int(drawn_as.x);
    output.double_sided = drawn_as.y;
    output.display_color = texel_of(records, record + 8).xyz;
    output.mesh = corner.position_and_mesh.w + 1.0;
    float4 at = float4(world, 1.0);
    output.clip_position = float4(dot(at, view.clip_column_0), dot(at, view.clip_column_1),
                                  dot(at, view.clip_column_2), dot(at, view.clip_column_3));
    // A perspective clip w is the distance ahead; an orthographic clip z runs 0 at near to 1 at
    // far.
    output.camera_depth = (view.flags & FLAG_ORTHOGRAPHIC) != 0u
                        ? view.near + output.clip_position.z * (view.far - view.near)
                        : output.clip_position.w;
    return output;
}
"""

SCENE_RENDER_VERTEX_SLANG = (
    SCENE_RENDER_VERTEX_SLANG.replace("THE_FACE_POINTS_BINDING", str(FACE_POINTS_BINDING))
    .replace("THE_FACE_POINT_COUNT_SHIFT", f"{FACE_POINT_COUNT_SHIFT}u")
    .replace("THE_FACE_GRID_CELLS", f"{_native.DrawingTextures.FACE_GRID_CELLS}.0")
)

#: What every stage of the passes shares: the push constants, the bindings and the drops.
SCENE_RENDER_SHARED_SLANG = _SHARED_SLANG

#: The shadow views and atlases at the color pass's bindings, and `shadow_reaching` reading them.
SCENE_RENDER_SHADOW_READ_SLANG = (
    SHADOW_READ_SLANG.replace("THE_SHADOW_VIEWS_BINDING_NUMBER", str(SHADOW_VIEWS_BINDING_NUMBER))
    .replace("THE_SHADOW_ATLAS_BINDING_NUMBER", str(SHADOW_ATLAS_BINDING_NUMBER))
    .replace("THE_CARD_SHADOW_ATLAS_BINDING_NUMBER", str(CARD_SHADOW_ATLAS_BINDING_NUMBER))
)

#: The cubes of the dome's suns at the color pass's bindings, and the dome's light read in the suns'
#: shadows, after the shadows' own reading.
SCENE_RENDER_DOME_SUNS_READ_SLANG = dome_suns_read_slang(SUNS_SPECULAR_BINDING_NUMBER, SHADOW_VIEWS_BINDING)

#: The scene's reflections at the color pass's bindings, and `scene_reflection_reaching` reading
#: them.
SCENE_RENDER_REFLECTIONS_READ_SLANG = SCENE_REFLECTIONS_READ_SLANG.replace(
    "THE_SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER", str(SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER)
).replace("THE_SCENE_REFLECTIONS_BINDING_NUMBER", str(SCENE_REFLECTIONS_BINDING_NUMBER))

SCENE_RENDER_COLOR_FRAGMENT_SLANG = _SHARED_SLANG + """
float distribution_ggx(float n_dot_h, float alpha) {
    float alpha_squared = alpha * alpha;
    float d = n_dot_h * n_dot_h * (alpha_squared - 1.0) + 1.0;
    return alpha_squared / (PI * d * d);
}

float visibility_smith(float n_dot_v, float n_dot_l, float alpha) {
    float k = alpha * 0.5;
    float g_v = n_dot_v / (n_dot_v * (1.0 - k) + k);
    float g_l = n_dot_l / (n_dot_l * (1.0 - k) + k);
    return g_v * g_l / max(4.0 * n_dot_v * n_dot_l, 1e-4);
}

float3 fresnel_schlick(float cosine, float3 f0) {
    return f0 + (1.0 - f0) * pow(1.0 - saturate(cosine), 5.0);
}

[[vk::binding(THE_SPECULAR_BINDING_NUMBER, 0)]] SamplerCube THE_SPECULAR_BINDING;
[[vk::binding(THE_IRRADIANCE_BINDING_NUMBER, 0)]] SamplerCube THE_IRRADIANCE_BINDING;
[[vk::binding(THE_DFG_BINDING_NUMBER, 0)]] Sampler2D THE_DFG_BINDING;
static const float SPECULAR_LEVELS = THE_SPECULAR_LEVELS;
THE_SHADOW_READ
THE_DOME_SUNS_READ
THE_AMBIENT_OCCLUSION_READ
THE_SCENE_REFLECTIONS_READ
THE_AREA_LIGHT_READ

// The light a dome reflects towards the eye and scatters off the surface, by the split sum
// Filament lights an image with: the light around the reflected direction, prefiltered for the
// surface's roughness, scaled and biased by the table of F0's share, and the light over the
// hemisphere for the diffuse part. A dome lit from its image reads it from the cubes in the
// stage's space; one without an image, or the soft light a scene without lights is lit by,
// sends `radiance` from every direction. Its reflected light gives way by `scene_share` to the
// scene's own, which `scene_reflected` adds once. A surface `visible` of the sky scatters that
// share of the light and reflects what `specular_occlusion` leaves of it, but for the light of
// the image's suns, which their shadows dim.
float3 dome_reflected(float3 n, float3 v, float3 radiance, bool from_the_image, float3 diffuse,
                      float3 f0, float roughness, float scene_share, float visible) {
    float n_dot_v = saturate(dot(n, v));
    float2 dfg = THE_DFG_BINDING.SampleLevel(float2(n_dot_v, roughness), 0.0).xy;
    float reflected_visible = specular_occlusion(n_dot_v, visible, roughness * roughness);
    float3 reflected_light = radiance, scattered_light = radiance;
    if (from_the_image) {
        reflected_light *= dome_reflection_reaching(
            THE_SPECULAR_BINDING, reflect(-v, n), (SPECULAR_LEVELS - 1.0) * roughness * (2.0 - roughness),
            reflected_visible);
        scattered_light *= dome_irradiance_reaching(THE_IRRADIANCE_BINDING, n, visible);
    } else {
        reflected_light *= reflected_visible;
        scattered_light *= visible;
    }
    // The light the single-scattering lobe loses comes back as Filament's multiple-scattering
    // compensation does.
    float3 compensation = 1.0 + f0 * (1.0 / max(dfg.x + dfg.y, 1e-4) - 1.0);
    return diffuse * scattered_light
         + reflected_light * (1.0 - scene_share) * (f0 * dfg.x + dfg.y) * compensation;
}

// The scene's own light `reflection` holds, reflected towards the eye by the split sum's same
// share of F0, by the share the reflections found for it.
float3 scene_reflected(float3 n, float3 v, float3 f0, float roughness, float4 reflection) {
    if (reflection.a <= 0.0) return float3(0.0, 0.0, 0.0);
    float2 dfg = THE_DFG_BINDING.SampleLevel(float2(saturate(dot(n, v)), roughness), 0.0).xy;
    float3 compensation = 1.0 + f0 * (1.0 / max(dfg.x + dfg.y, 1e-4) - 1.0);
    return reflection.rgb * reflection.a * (f0 * dfg.x + dfg.y) * compensation;
}

// The light reflected towards the eye from one light arriving along `l` with `radiance`.
float3 reflected(float3 n, float3 v, float3 l, float3 radiance, float3 diffuse, float3 f0, float alpha) {
    float n_dot_l = dot(n, l);
    if (n_dot_l <= 0.0) return float3(0.0, 0.0, 0.0);
    float3 h = normalize(l + v);
    float n_dot_v = max(dot(n, v), 1e-4);
    float3 fresnel = fresnel_schlick(dot(h, v), f0);
    float3 specular = fresnel * distribution_ggx(max(dot(n, h), 0.0), alpha)
                    * visibility_smith(n_dot_v, n_dot_l, alpha);
    return ((1.0 - fresnel) * diffuse / PI + specular) * radiance * n_dot_l;
}

THE_CARD_EDGE_READ

THE_COLOR_PASS_OUTPUTS

Drawn main(VertexToFragment fragment) {
    st_slopes = float4(ddx(fragment.texture_coordinates), ddy(fragment.texture_coordinates));
    card_mask_cut = CARD_EDGE_FROM;
    discard_what_is_not_drawn(fragment);
    if (left_to_materialx(fragment)) return drawn(float3(0.0, 0.0, 0.0), 1.0);
    if (fragment.kind == GRID_KIND_OCCLUDER) {
        // Nothing of it shows: the blend keeps what is drawn, and its depth hides what is
        // behind it.
        return drawn(float3(0.0, 0.0, 0.0), 0.0);
    }
    if (fragment.card != 0) {
        uint slot = uint(abs(fragment.card));
        float2 st = card_st(fragment.texture_coordinates);
        float mask = card_mask(slot, st);
        // Faded in over the mask's edge rather than cut along it, so the edge has no steps.
        float coverage = smoothstep(CARD_EDGE_FROM, CARD_EDGE_TO, mask);
        // A camera card or background shows its video as it arrives, brightened and colored
        // by its exposure, white balance and tint: the tone map passes it through, sRGB-encoded
        // again.
        float3 video = card_video_within_its_mask(slot, st, mask);
        float3 light = float3(srgb_to_linear(video.r), srgb_to_linear(video.g), srgb_to_linear(video.b))
                     * fragment.display_color;
        return drawn_as_it_arrives(light, coverage);
    }
    float2 st = fragment.texture_coordinates;
    float3 base = fragment.display_color;
    float metallic = 0.0;
    float roughness = 0.5;
    float3 emissive = float3(0.0, 0.0, 0.0);
    float occlusion = 1.0;
    float3 n = normalize(fragment.world_normal);
    float3 v = towards_the_eye(fragment);
    // Facing away, as the inside of a double-sided surface: the side the eye sees is lit, its
    // whole tangent frame turned over with it.
    float facing = dot(n, v) < 0.0 ? -1.0 : 1.0;
    n *= facing;
    // The surface's own normal, before its normal map bends it, which its shadow is read along.
    float3 surface_normal = n;
    if (fragment.material >= 0) {
        uint record = material_record(fragment.material);
        base = material_input(input_texel(record, 0), st).rgb;
        metallic = saturate(material_input(input_texel(record, 2), st).x);
        roughness = saturate(material_input(input_texel(record, 3), st).x);
        emissive = material_input(input_texel(record, 4), st).rgb;
        occlusion = saturate(material_input(input_texel(record, 6), st).x);
        uint normal_at = input_texel(record, 5);
        if (texel_of(records, normal_at).w > 0.5) {
            // The tangent frame the mesh's tangents give, made square to the normal, which
            // interpolation leaves leaning.
            float3 tangent_space = material_input(normal_at, st).xyz;
            // Taken to unit length first, so how small the mesh is placed does not matter.
            float3 t = fragment.world_tangent.xyz;
            float placed_length = length(t);
            t = placed_length > 0.0 ? t * (facing / placed_length) : t;
            t -= n * dot(n, t);
            if (dot(t, t) > 1e-6) {
                t = normalize(t);
                // Crossed from the turned normal and tangent, b is turned over with them too.
                float3 b = cross(n, t) * (fragment.world_tangent.w < 0.0 ? -facing : facing);
                n = normalize(t * tangent_space.x + b * tangent_space.y + n * tangent_space.z);
            }
        }
    }
    base *= fragment.tint;
    float alpha = max(roughness * roughness, 0.002);
    float3 f0 = lerp(float3(0.04, 0.04, 0.04), base, metallic);
    float3 diffuse = base * (1.0 - metallic);
    occlusion *= ambient_occlusion_reaching(fragment.clip_position, fragment.camera_depth,
                                            dot(diffuse, float3(0.2126, 0.7152, 0.0722)));
    float opacity = blended_opacity(fragment);
    bool fades_all = fades_all_of_its_light(fragment);
    // A see-through surface that keeps its reflection scatters light only where it is opaque.
    if (!fades_all) diffuse *= opacity;
    float3 color = float3(0.0, 0.0, 0.0);
    dome_light_reaches(fragment.world_position, surface_normal);
    float4 reflection = scene_reflection_reaching(fragment.clip_position, fragment.camera_depth);
    if (view.light_count == 0u) {
        // A scene without lights is lit as a viewer opens a model: a soft light all around and
        // a key light from above the camera.
        float3 up = (view.flags & FLAG_Z_UP) != 0u ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
        color += dome_reflected(n, v, float3(0.6, 0.6, 0.6), false, diffuse, f0, roughness,
                                 reflection.a, occlusion);
        color += reflected(n, v, normalize(-view.forward + up * 0.6), float3(2.4, 2.4, 2.4),
                            diffuse, f0, alpha);
    }
    for (uint light = 0u; light < view.light_count; light++) {
        uint at = view.first_light_texel + light * TEXELS_PER_LIGHT;
        float4 kind_intensity_cone_size = texel_of(records, at);
        float4 color_from_the_image = texel_of(records, at + 1);
        float3 radiance = color_from_the_image.rgb * kind_intensity_cone_size.y;
        float4 position_and_softness = texel_of(records, at + 2);
        float3 position = position_and_softness.xyz;
        float3 facing = texel_of(records, at + 3).xyz;
        if (kind_intensity_cone_size.x > 3.5) {
            color += dome_reflected(n, v, radiance, color_from_the_image.w > 0.5, diffuse, f0,
                                     roughness, reflection.a, occlusion);
            continue;
        }
        float3 l = -facing;
        // A rect or disk light sends its radiance from every point of its face.
        bool area = kind_intensity_cone_size.x > 1.5;
        if (kind_intensity_cone_size.x > 0.5) {
            float3 to_light = position - fragment.world_position;
            float distance_squared = max(dot(to_light, to_light), 1e-6);
            l = to_light * rsqrt(distance_squared);
            if (!area) radiance /= distance_squared;
            // Where nothing of a light's face lands, nothing of it is read, its shadow included.
            bool disk = kind_intensity_cone_size.x > 2.5;
            if (area && face_cannot_land(at, disk, fragment.world_position, n)) continue;
            if (kind_intensity_cone_size.z > -1.5) {
                // Faded in over its softness's share of the cone, as Cycles fades a spot's blend.
                float fade = max((1.0 - kind_intensity_cone_size.z) * position_and_softness.w, 1e-4);
                radiance *= smoothstep(kind_intensity_cone_size.z, kind_intensity_cone_size.z + fade, dot(-l, facing));
            }
        }
        // A shadow is read only where the light lands, as reading one costs the most here: a
        // light with a face may land past the horizon of its center.
        if ((area || dot(n, l) > 0.0) && any(radiance > 0.0)) {
            radiance *= shadow_reaching(light, fragment.world_position, surface_normal, l, position);
        }
        if (area) {
            color += area_light_reflected(at, kind_intensity_cone_size.x > 2.5, fragment.world_position,
                                           n, v, radiance, diffuse, f0, roughness);
        } else {
            color += reflected(n, v, l, radiance, diffuse, f0, alpha);
        }
    }
    color += scene_reflected(n, v, f0, roughness, reflection);
    // A blended material is laid over what is drawn behind it, which the drawing orders before it.
    if (fades_all) return drawn(color + emissive, opacity);
    return drawn_over(color + emissive, opacity);
}
""".replace("THE_CARD_EDGE_READ", CARD_EDGE_READ_SLANG + LEFT_TO_MATERIALX_SLANG).replace("THE_COLOR_PASS_OUTPUTS", COLOR_PASS_OUTPUTS_SLANG).replace(
    "THE_HDR_BRIGHTEST", repr(HDR_BRIGHTEST)
).replace(
    "THE_SPECULAR_BINDING_NUMBER", str(ENVIRONMENT_FIRST_BINDING)
).replace("THE_IRRADIANCE_BINDING_NUMBER", str(ENVIRONMENT_FIRST_BINDING + 1)).replace(
    "THE_DFG_BINDING_NUMBER", str(ENVIRONMENT_FIRST_BINDING + 2)
).replace("THE_SPECULAR_BINDING", SPECULAR_BINDING).replace(
    "THE_IRRADIANCE_BINDING", IRRADIANCE_BINDING
).replace("THE_DFG_BINDING", DFG_BINDING).replace("THE_SPECULAR_LEVELS", f"{SPECULAR_LEVELS}.0").replace(
    "THE_SHADOW_READ", SCENE_RENDER_SHADOW_READ_SLANG
).replace(
    "THE_DOME_SUNS_READ", SCENE_RENDER_DOME_SUNS_READ_SLANG
).replace(
    "THE_AMBIENT_OCCLUSION_READ",
    AMBIENT_OCCLUSION_READ_SLANG.replace(
        "THE_AMBIENT_OCCLUSION_BINDING_NUMBER", str(AMBIENT_OCCLUSION_BINDING_NUMBER)
    ),
).replace(
    "THE_SCENE_REFLECTIONS_READ", SCENE_RENDER_REFLECTIONS_READ_SLANG
).replace(
    "THE_AREA_LIGHT_READ",
    AREA_LIGHT_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", str(AREA_LIGHT_TABLE_BINDING_NUMBER)),
)

SCENE_RENDER_DEPTH_FRAGMENT_SLANG = _SHARED_SLANG + """
// The roughness the reflections read a surface's reflection by, as the color pass shades it:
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
    // In world space, turned to the side the eye sees, as the color pass lights it.
    float3 n = normalize(fragment.world_normal);
    if (dot(n, towards_the_eye(fragment)) < 0.0) n = -n;
    result.normal = float4(n, reflected_roughness(fragment));
    return result;
}
"""

SCENE_RENDER_PICK_FRAGMENT_SLANG = _SHARED_SLANG + """
// Which mesh is drawn at each pixel, as the color pass draws it: its index in the drawing plus
// one, and 0 where none is; then which copy of an instanced object it is of, plus one, and 0
// for a mesh drawn once.
float4 main(VertexToFragment fragment) : SV_Target0 {
    st_slopes = float4(ddx(fragment.texture_coordinates), ddy(fragment.texture_coordinates));
    discard_what_is_not_drawn(fragment);
    if (!stands_in_the_scene(fragment)) discard;
    return float4(fragment.mesh, fragment.copy, 0.0, 0.0);
}
"""
