# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The left-hand half: the showcase scene rasterized by a graphics kernel.

Importable as `nodes.rasterized_scene_renderer:RasterizedSceneRenderer`, which
is the name the runtime spawns this node's child interpreter with. It reads the
same generated scene table, camera and shading function as the ray tracer, so
what differs across the divider is only what a ray buys.
"""

from __future__ import annotations

import struct
from typing import Annotated, Callable

from tatolab.stream import (
    Description,
    Input,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    node,
)

from nodes.showcase_box_scene import (
    SHOWCASE_BOXES,
    SHOWCASE_CUBE_MESH_SLANG,
    SHOWCASE_RENDERED_FRAME_COLOUR,
    SHOWCASE_SCENE_SLANG,
    UNIT_CUBE_VERTEX_COUNT,
    orbit_azimuths_at,
    packed_ring_draw_order_furthest_first,
)

TEXTURE_FORMAT = "rgba8_unorm"
# Drawn into as a colour attachment, then sampled by the compositor in its own
# process.
RENDER_ATTACHMENT_AND_SAMPLED_TEXTURE_USAGE = ["render_attachment", "texture_binding"]

# `float camera_azimuth; float light_azimuth; float aspect; uint ring_draw_order;`
# little-endian like every push constant. `ring_draw_order` is the ring's whole
# back-to-front order, four bits per cube.
RASTER_PUSH_CONSTANT_FORMAT = "<fffI"
RASTER_PUSH_CONSTANT_SIZE = struct.calcsize(RASTER_PUSH_CONSTANT_FORMAT)

SHOWCASE_BOX_COUNT = len(SHOWCASE_BOXES)

# Declared identically in both stages: reflection unions them, and a block one
# stage spells shorter than the other is a size the declaration cannot match.
_RASTER_PUSH_CONSTANTS_SLANG = """
struct RasterPushConstants {
    float camera_azimuth;
    float light_azimuth;
    float aspect;
    uint ring_draw_order;
};
[[vk::push_constant]] ConstantBuffer<RasterPushConstants> raster;
"""

# What the vertex stage hands the fragment stage, declared identically in both.
_RASTER_VERTEX_TO_FRAGMENT_SLANG = """
struct RasterVertexToFragment {
    float4 clip_position : SV_Position;
    float3 fragment_in_unit_cube : UNIT_CUBE_POSITION;
    float3 fragment_world_position : WORLD_POSITION;
    float3 fragment_world_normal : WORLD_NORMAL;
    nointerpolation int fragment_box : BOX_INDEX;
};
"""

RASTER_VERTEX_SLANG = (
    SHOWCASE_SCENE_SLANG
    + SHOWCASE_CUBE_MESH_SLANG
    + _RASTER_PUSH_CONSTANTS_SLANG
    + _RASTER_VERTEX_TO_FRAGMENT_SLANG
    + """
RasterVertexToFragment main(uint vertex_index : SV_VulkanVertexID,
                            uint instance_index : SV_VulkanInstanceID) {
    // Instance 0 is the sky box and instance 1 the floor; the rest are the
    // ring, in the furthest-first order the node packed.
    int instance = int(instance_index);
    int box = instance < FIRST_RING_CUBE_BOX_INDEX
        ? instance
        : FIRST_RING_CUBE_BOX_INDEX
          + int((raster.ring_draw_order
                 >> uint(DRAW_ORDER_BITS_PER_CUBE
                         * (instance - FIRST_RING_CUBE_BOX_INDEX)))
                & 0xFu);

    float3 in_unit_cube = UNIT_CUBE_CORNERS[UNIT_CUBE_TRIANGLE_INDICES[vertex_index]];
    float3 face_normal = UNIT_CUBE_FACE_NORMALS[vertex_index / 6];

    float3 centre = SHOWCASE_BOX_CENTRES[box];
    float3 size = SHOWCASE_BOX_SIZES[box];
    float3 world_position = centre + in_unit_cube * size;

    RasterVertexToFragment output;
    output.fragment_in_unit_cube = in_unit_cube;
    output.fragment_world_position = world_position;
    output.fragment_world_normal = face_normal;
    output.fragment_box = box;

    float3 eye, forward, right, up;
    showcase_camera_basis(raster.camera_azimuth, eye, forward, right, up);

    // Back-face culling against the face's own centre, so all six of its
    // vertices agree and a hidden face collapses whole, with no winding
    // convention to get right. The camera stands inside the sky box, so its
    // visible faces are the ones pointing away.
    float facing = dot(face_normal, eye - (centre + face_normal * 0.5 * size));
    if ((box == SKY_BOX_INDEX) ? (facing >= 0.0) : (facing <= 0.0)) {
        // Behind the near plane for every vertex of the face: clipped away.
        output.clip_position = float4(0.0, 0.0, -1.0, 1.0);
        return output;
    }

    // The inverse of the ray generator's pixel-to-ray mapping over the same
    // basis. The y negation is Vulkan's clip space having its origin at the top.
    float3 from_eye = world_position - eye;
    float3 in_view = float3(dot(from_eye, right), dot(from_eye, up), dot(from_eye, forward));
    float half_height = tan(CAMERA_FIELD_OF_VIEW_RADIANS * 0.5);
    output.clip_position = float4(in_view.x / (half_height * raster.aspect),
                                  -in_view.y / half_height,
                                  FAR_PLANE * (in_view.z - NEAR_PLANE) / (FAR_PLANE - NEAR_PLANE),
                                  in_view.z);
    return output;
}
"""
)

RASTER_FRAGMENT_SLANG = (
    SHOWCASE_SCENE_SLANG
    + _RASTER_PUSH_CONSTANTS_SLANG
    + _RASTER_VERTEX_TO_FRAGMENT_SLANG
    + """
float4 main(RasterVertexToFragment fragment) : SV_Target0 {
    if (fragment.fragment_box == SKY_BOX_INDEX) {
        // The same gradient the ray tracer's miss shader answers with, so the
        // divider draws no seam of its own.
        float3 eye = camera_position_at(raster.camera_azimuth);
        return float4(sky_colour_towards(normalize(fragment.fragment_world_position - eye)), 1.0);
    }

    float3 base_colour = SHOWCASE_BOX_COLOURS[fragment.fragment_box]
                         * box_edge_darkening(fragment.fragment_in_unit_cube);
    // Fully lit, always: whether the light reaches this point, and what the
    // floor reflects, are questions only a ray can ask.
    return float4(directly_lit_colour(base_colour,
                                      fragment.fragment_world_position,
                                      fragment.fragment_world_normal,
                                      raster.light_azimuth,
                                      1.0),
                  1.0);
}
"""
)


@node.meta(description="The showcase scene rasterized — direct lighting and nothing else")
@node(execution="continuous", interval_ms=16)
def RasterizedSceneRenderer(
    *,
    width: Input[
        Annotated[int, NumberRange(minimum=1), Description("The frame's width in pixels.")]
    ] = Input(1280),
    height: Input[
        Annotated[int, NumberRange(minimum=1), Description("The frame's height in pixels.")]
    ] = Input(720),
    rasterized_frame_to_downstream: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(TEXTURE_FORMAT),
            Description("The scene with direct lighting only — no rays cast"),
            Label("Rasterized"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Ray tracing off: flat direct lighting, no shadows, no reflections."""

    output_ring = NodeOutputTextureRing(
        TEXTURE_FORMAT, RENDER_ATTACHMENT_AND_SAMPLED_TEXTURE_USAGE
    )
    raster_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[TEXTURE_FORMAT],
        vertex_source=RASTER_VERTEX_SLANG,
        fragment_source=RASTER_FRAGMENT_SLANG,
        push_constant_size=RASTER_PUSH_CONSTANT_SIZE,
        # The vertex stage collapses hidden faces itself.
        cull_mode="none",
        label="showcase-rasterizer",
    )

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        frame_time_ns = ctx.time
        camera_azimuth, light_azimuth = orbit_azimuths_at(frame_time_ns)

        rasterized_frame_texture = output_ring.next_texture_for_this_frame(
            ctx.gpu_limited_access, width.get(), height.get()
        )
        raster_kernel.draw(
            bindings={},
            color_targets=[rasterized_frame_texture],
            extent=(width.get(), height.get()),
            vertex_count=UNIT_CUBE_VERTEX_COUNT,
            instance_count=SHOWCASE_BOX_COUNT,
            push_constants=struct.pack(
                RASTER_PUSH_CONSTANT_FORMAT,
                camera_azimuth,
                light_azimuth,
                width.get() / height.get(),
                packed_ring_draw_order_furthest_first(camera_azimuth),
            ),
        )

        rasterized_frame_to_downstream.write(
            TextureToWrite.of_texture(
                rasterized_frame_texture, SHOWCASE_RENDERED_FRAME_COLOUR
            ),
            timestamp_ns=frame_time_ns,
        )

    return each_frame
