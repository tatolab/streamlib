# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A 16-bit float picture one node draws, as Scene Render draws `scene_linear`, read on the CPU
by another node in a process of its own.

The source draws a constant colour, past 1.0 in two channels as scene-linear light is, into a
slot of an `rgba16_float` ring with render-attachment usage, Scene Render's own flavour. The
sink reads a few frames through `numpy.from_dlpack(frame, device="cpu")` and reports what it
read, or the traceback of the read that failed.
"""

import json
import os
import traceback
from typing import Annotated, Callable

import numpy
from tatolab.stream import (
    ColorInfo,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

RESULT_MARKER = "MARKER:PROBE_RESULT "
PICTURE_FORMAT = "rgba16_float"
PICTURE_USAGE = ["render_attachment", "texture_binding"]
PICTURE_WIDTH, PICTURE_HEIGHT = 64, 32
#: The colour every pixel is drawn: each channel exact in half precision, two of them past 1.0.
DRAWN_COLOUR = (0.25, 1.5, 4.0, 1.0)
FRAMES_READ = 3

FULL_SCREEN_TRIANGLE_VERTEX = """
float4 main(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    return float4(at * 2.0 - 1.0, 0.0, 1.0);
}
"""
CONSTANT_COLOUR_FRAGMENT = """
float4 main(float4 position : SV_Position) : SV_Target0 {
    return float4(%s, %s, %s, %s);
}
""" % DRAWN_COLOUR


@node(execution="continuous", interval_ms=30)
def FloatPictureDrawingSource(
    *,
    ctx: RuntimeContextFullAccess,
    picture: OutputPin[Annotated[Texture, TexturePixelFormats(PICTURE_FORMAT)]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws `DRAWN_COLOUR` into a slot of its `rgba16_float` ring each frame and hands it on."""
    kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[PICTURE_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX,
        fragment_source=CONSTANT_COLOUR_FRAGMENT,
        label="float-picture-constant-colour",
    )
    ring = NodeOutputTextureRing(PICTURE_FORMAT, PICTURE_USAGE)

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        gpu = frame_ctx.gpu_limited_access
        slot = ring.next_texture_for_this_frame(gpu, PICTURE_WIDTH, PICTURE_HEIGHT)
        with gpu.graphics_draw_batch() as batch:
            batch.draw(kernel, bindings={}, color_targets=[slot], extent=(PICTURE_WIDTH, PICTURE_HEIGHT), vertex_count=3)
        picture.write(TextureToWrite.of_texture(slot, ColorInfo(space="Linear Rec.709 (sRGB)")))

    return each_frame


@node(execution="reactive")
def FloatPictureCpuReadingSink(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads `FRAMES_READ` frames on the CPU and reports what it read, or the first failure."""
    read: "list[dict]" = []
    reported = False

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal reported
        frame = picture.read()
        if frame is None or reported:
            return
        try:
            pixels = numpy.from_dlpack(frame, device="cpu")
            read.append(
                {
                    "dtype": str(pixels.dtype),
                    "shape": list(pixels.shape),
                    "top_left": [float(value) for value in pixels[0, 0]],
                    "bottom_right": [float(value) for value in pixels[-1, -1]],
                }
            )
            observation = {"frames": read} if len(read) == FRAMES_READ else None
        except BaseException:  # noqa: BLE001 — re-raised by the asserting test
            observation = {"failure": traceback.format_exc()}
        if observation is not None:
            reported = True
            log.info(RESULT_MARKER + json.dumps({"pid": os.getpid(), **observation}))

    return each_frame
