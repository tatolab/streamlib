# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for a cube texture drawn face by face and sampled by direction from
Python.

A producer draws each face of a chained cube its own colour, has the engine
fill the chain for all six faces, and draws a strip that samples the cube
along each axis into the frame it sends downstream, where `CubeAxesCpuReader`
reads one pixel per axis and level.
"""

import struct
import traceback
from collections.abc import Callable
from typing import Annotated

import numpy
from tatolab.stream import (
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    node,
)

from graphics_kernel_probes import (
    COLOR_ATTACHMENT_FORMAT,
    COLOR_TARGET_TEXTURE_USAGE,
    FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
    _refusal_of,
    _report,
    _send_the_rendered_frame_each_tick,
)

CUBE_SIDE = 16

# 16 halves down to 1 in four steps: five levels.
FULL_CHAIN_OF_THE_CUBE = 5

# Each face's colour, in face order +X, -X, +Y, -Y, +Z, -Z: six exactly
# representable colours no two alike.
FACE_COLOURS = [
    (255, 0, 0, 255),
    (0, 255, 255, 255),
    (0, 255, 0, 255),
    (255, 0, 255, 255),
    (0, 0, 255, 255),
    (255, 255, 0, 255),
]

# The side of each cell of the strip; one cell per face across, one row of
# cells per sampled level down.
STRIP_CELL_SIDE = 16

# The mip levels the strip samples, one row of cells each: the faces as drawn
# and a level the fill made.
SAMPLED_LEVELS = [0, 3]

STRIP_WIDTH = STRIP_CELL_SIDE * len(FACE_COLOURS)
STRIP_HEIGHT = STRIP_CELL_SIDE * len(SAMPLED_LEVELS)

FACE_COLOUR_FRAGMENT_SLANG = """\
struct FaceColour {
    float4 colour;
};
[[vk::push_constant]] ConstantBuffer<FaceColour> face;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return face.colour;
}
"""

# Each cell samples the cube straight through the centre of one face, the
# cell's column naming the face and its row the level.
SAMPLE_EACH_AXIS_FRAGMENT_SLANG = """\
[[vk::binding(0, 0)]] SamplerCube cube;
static const float3 FACE_AXES[6] = {
    float3(1.0, 0.0, 0.0),
    float3(-1.0, 0.0, 0.0),
    float3(0.0, 1.0, 0.0),
    float3(0.0, -1.0, 0.0),
    float3(0.0, 0.0, 1.0),
    float3(0.0, 0.0, -1.0),
};
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    uint face = uint(fragment_position.x) / 16u;
    float level = uint(fragment_position.y) < 16u ? 0.0 : 3.0;
    return cube.SampleLevel(FACE_AXES[face], level);
}
"""


FACE_COLOUR_PUSH_CONSTANT_SIZE = struct.calcsize("<4f")


def _face_colour_push_constants(face: int) -> bytes:
    return struct.pack("<4f", *(channel / 255.0 for channel in FACE_COLOURS[face]))


@node(execution="continuous", interval_ms=10)
def CubeAxesFrameProducer(
    *,
    video_to_downstream: OutputPin[
        Annotated[Texture, TexturePixelFormats("rgba8_unorm")]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws each face of the cube, fills its chain, and draws the strip
    sampling it along each axis, once; sends that strip on every tick."""
    strip_frame = None

    def draw() -> None:
        nonlocal strip_frame
        gpu = ctx.gpu_full_access
        cube = gpu.acquire_texture(
            CUBE_SIDE,
            CUBE_SIDE,
            COLOR_ATTACHMENT_FORMAT,
            ["render_attachment", "texture_binding"],
            mip_level_count=FULL_CHAIN_OF_THE_CUBE,
            cube=True,
        )
        face_colour = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=FACE_COLOUR_FRAGMENT_SLANG,
            push_constant_size=FACE_COLOUR_PUSH_CONSTANT_SIZE,
            label="python-cube-face-colour",
        )
        for face in range(len(FACE_COLOURS)):
            face_colour.draw(
                bindings={},
                color_targets=[cube],
                extent=(CUBE_SIDE, CUBE_SIDE),
                vertex_count=3,
                push_constants=_face_colour_push_constants(face),
                color_target_array_layers=[face],
            )
        gpu.fill_mip_chain(cube)
        strip_frame = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, STRIP_WIDTH, STRIP_HEIGHT)
        gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=SAMPLE_EACH_AXIS_FRAGMENT_SLANG,
            label="python-cube-sample-each-axis",
        ).draw(
            bindings={"cube": cube},
            color_targets=[strip_frame],
            extent=(STRIP_WIDTH, STRIP_HEIGHT),
            vertex_count=3,
        )

    try:
        draw()
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise
    return _send_the_rendered_frame_each_tick(video_to_downstream, strip_frame)


@node(execution="continuous", interval_ms=10)
def CubeAxesCpuReader(
    *,
    video_from_upstream: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads the first strip it is handed through `cpu()` and reports the
    centre pixel of each cell, by sampled level and then by face."""

    reported = False

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        if reported:
            return
        frame = video_from_upstream.read()
        if frame is None:
            return
        reported = True

        def observe() -> dict:
            with frame.cpu() as host_pixels:
                pixels = numpy.array(host_pixels, copy=True)
            centre = STRIP_CELL_SIDE // 2
            return {
                "shape": list(pixels.shape),
                "colour_by_level_and_face": [
                    [
                        pixels[
                            row * STRIP_CELL_SIDE + centre,
                            face * STRIP_CELL_SIDE + centre,
                        ].tolist()
                        for face in range(len(FACE_COLOURS))
                    ]
                    for row in range(len(SAMPLED_LEVELS))
                ],
            }

        _report(observe)

    return each_frame


@node.meta(description="Cube textures and face draws a Python node cannot ask for")
@node(execution="manual")
def CubeRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """A cube of faces that are not square, a draw naming faces for fewer
    targets than it renders into, and a draw into a seventh face are each
    refused by name."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        cube = gpu.acquire_texture(
            CUBE_SIDE,
            CUBE_SIDE,
            COLOR_ATTACHMENT_FORMAT,
            ["render_attachment", "texture_binding"],
            cube=True,
        )
        face_colour = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=FACE_COLOUR_FRAGMENT_SLANG,
            push_constant_size=FACE_COLOUR_PUSH_CONSTANT_SIZE,
            label="python-cube-refusals",
        )

        def draw_into_faces(faces: list[int]) -> None:
            face_colour.draw(
                bindings={},
                color_targets=[cube],
                extent=(CUBE_SIDE, CUBE_SIDE),
                vertex_count=3,
                push_constants=_face_colour_push_constants(0),
                color_target_array_layers=faces,
            )

        return {
            "faces_not_square": _refusal_of(
                lambda: gpu.acquire_texture(
                    CUBE_SIDE,
                    CUBE_SIDE // 2,
                    COLOR_ATTACHMENT_FORMAT,
                    ["render_attachment", "texture_binding"],
                    cube=True,
                )
            ),
            "faces_for_fewer_targets": _refusal_of(lambda: draw_into_faces([1, 2])),
            "a_seventh_face": _refusal_of(lambda: draw_into_faces([6])),
        }

    _report(observe)
