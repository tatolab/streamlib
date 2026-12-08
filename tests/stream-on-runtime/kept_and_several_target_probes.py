# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for draws that keep what their targets hold, and a pass that writes
two colour targets, each a producer whose frame `RenderedFrameCpuReader` reads
downstream."""

import traceback
from typing import Annotated, Callable

from tatolab.stream import (
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    Texture,
    TexturePixelFormats,
    node,
)

from graphics_kernel_probes import (
    COLOR_ATTACHMENT_FORMAT,
    COLOR_TARGET_TEXTURE_USAGE,
    DEPTH_TARGET_FORMAT,
    DEPTH_TARGET_USAGE,
    FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
    NEAR_LEFT_HALF_THEN_FAR_WHOLE_FRAME_VERTEX_SLANG,
    SURFACE_HEIGHT,
    SURFACE_WIDTH,
    VERTEX_COLOR_FRAGMENT_SLANG,
    _report,
    _send_the_rendered_frame_each_tick,
)


@node(execution="continuous", interval_ms=10)
def KeptTargetsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the near left-half quad, then in a second draw that keeps its
    colour and depth targets the far whole-frame quad, once, and sends that
    frame downstream on every tick: the two halves read back only if the second
    draw kept both, since a cleared colour target loses the left half and a
    cleared depth target lets the far quad paint over it."""

    _color_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=NEAR_LEFT_HALF_THEN_FAR_WHOLE_FRAME_VERTEX_SLANG,
            fragment_source=VERTEX_COLOR_FRAGMENT_SLANG,
            label="python-kept-targets",
            depth_test="less",
        )
        depth_target = gpu.acquire_texture(
            SURFACE_WIDTH, SURFACE_HEIGHT, DEPTH_TARGET_FORMAT, DEPTH_TARGET_USAGE
        )
        _color_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=6,
            first_instance=0,
            depth_target=depth_target,
        )
        kernel.draw(
            bindings={},
            color_targets=[_color_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=6,
            first_instance=1,
            depth_target=depth_target,
            keep=[_color_target, depth_target],
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _color_target)


# The first output paints its whole target one colour; the second paints the
# two halves, so the frame read downstream from the second target shows them
# only if the second output landed in the second target.
FIRST_OUTPUT_SOLID_SECOND_OUTPUT_TWO_HALVES_FRAGMENT_SLANG = f"""\
struct Outputs {{
    float4 solid : SV_Target0;
    float4 halves : SV_Target1;
}};
Outputs main(float4 fragment_position : SV_Position) {{
    Outputs outputs;
    outputs.solid = float4(0.0, 1.0, 0.0, 1.0);
    outputs.halves = fragment_position.x < {SURFACE_WIDTH // 2}.0
        ? float4(1.0, 0.0, 0.0, 1.0)
        : float4(0.0, 0.0, 1.0, 1.0);
    return outputs;
}}
"""


@node(execution="continuous", interval_ms=10)
def TwoColourTargetsFrameProducer(
    *,
    video_to_downstream: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws one pass into two colour targets, once, and sends the second
    downstream on every tick: it holds the two halves only if the fragment
    stage's second output landed in it."""

    _second_target = None

    try:
        gpu = ctx.gpu_full_access
        kernel = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT, COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=FIRST_OUTPUT_SOLID_SECOND_OUTPUT_TWO_HALVES_FRAGMENT_SLANG,
            label="python-two-colour-targets",
        )
        first_target = gpu.acquire_texture(
            SURFACE_WIDTH,
            SURFACE_HEIGHT,
            COLOR_ATTACHMENT_FORMAT,
            COLOR_TARGET_TEXTURE_USAGE,
        )
        _second_target = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, SURFACE_WIDTH, SURFACE_HEIGHT)
        kernel.draw(
            bindings={},
            color_targets=[first_target, _second_target],
            extent=(SURFACE_WIDTH, SURFACE_HEIGHT),
            vertex_count=3,
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise

    return _send_the_rendered_frame_each_tick(video_to_downstream, _second_target)
