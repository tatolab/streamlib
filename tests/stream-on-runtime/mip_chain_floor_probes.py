# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Probes for a mip-chained texture drawn, filled and sampled from Python.

A producer draws a 1-texel checkerboard into level 0 of a chained texture,
has the engine fill the chain, and draws a floor seen at a grazing angle
sampling it into the frame it sends downstream, where `FloorRowsCpuReader`
reads the far rows. Through the chain with a trilinear anisotropic sampler
those rows are an even gray; from level 0 alone they alias into noise.
"""

import traceback
from collections.abc import Callable
from typing import Annotated

import numpy
from tatolab.stream import (
    GpuContextFullAccess,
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

FLOOR_SIDE = 256
CHECKERBOARD_SIDE = 256

# 256 halves down to 1 in eight steps: nine levels.
FULL_CHAIN_OF_THE_CHECKERBOARD = 9

# The floor rows close to the horizon, where a texel is far smaller than a
# pixel.
FAR_FLOOR_ROWS = range(66, 97)

# The most samples an anisotropic filter takes along a footprint; every
# device the suite runs on serves 16.
FLOOR_ANISOTROPY = 16

CHECKERBOARD_FRAGMENT_SLANG = """\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    uint2 texel = uint2(fragment_position.xy);
    float shade = ((texel.x + texel.y) & 1u) == 0u ? 0.0 : 1.0;
    return float4(shade, shade, shade, 1.0);
}
"""

# A floor seen from one unit above it, looking along it, in a 256x256 target:
# the horizon crosses row 64 and the rows below it are the floor, tiled with
# the bound texture once per unit and sampled with implicit derivatives, so
# the sampler picks the level and the anisotropy from each pixel's footprint.
GRAZING_FLOOR_FRAGMENT_SLANG = """\
[[vk::binding(0, 0)]] Sampler2D floor_texture;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float2 ndc = fragment_position.xy / 128.0 - 1.0;
    float3 view_ray = float3(ndc.x, -ndc.y - 0.5, 1.0);
    if (view_ray.y >= -0.001) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }
    float distance_along_the_ray = 1.0 / -view_ray.y;
    float2 floor_point = view_ray.xz * distance_along_the_ray;
    return floor_texture.Sample(floor_point);
}
"""


def _filled_checkerboard_chain(gpu: GpuContextFullAccess):
    """A full-chain texture whose level 0 is the checkerboard and whose other
    levels the engine filled from it."""
    checkerboard = gpu.acquire_texture(
        CHECKERBOARD_SIDE,
        CHECKERBOARD_SIDE,
        COLOR_ATTACHMENT_FORMAT,
        ["render_attachment", "texture_binding"],
        mip_level_count=FULL_CHAIN_OF_THE_CHECKERBOARD,
    )
    gpu.create_graphics_kernel(
        color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
        vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
        fragment_source=CHECKERBOARD_FRAGMENT_SLANG,
        label="python-checkerboard",
    ).draw(
        bindings={},
        color_targets=[checkerboard],
        extent=(CHECKERBOARD_SIDE, CHECKERBOARD_SIDE),
        vertex_count=3,
        color_target_mip_levels=[0],
    )
    gpu.fill_mip_chain(checkerboard)
    return checkerboard


def _floor_frame_producer(
    video_to_downstream, ctx: RuntimeContextFullAccess, mipmap: str
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws the grazing floor through a sampler blending levels as `mipmap`
    says, once, and sends that frame downstream on every tick."""
    floor_frame = None
    try:
        gpu = ctx.gpu_full_access
        checkerboard = _filled_checkerboard_chain(gpu)
        floor = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=GRAZING_FLOOR_FRAGMENT_SLANG,
            label=f"python-floor-{mipmap}",
            samplers={
                "floor_texture": {
                    "address": "repeat",
                    "anisotropy": FLOOR_ANISOTROPY,
                    "mipmap": mipmap,
                }
            },
        )
        floor_frame = NodeOutputTextureRing(
            COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE, depth=1
        ).next_texture_for_this_frame(gpu, FLOOR_SIDE, FLOOR_SIDE)
        floor.draw(
            bindings={"floor_texture": checkerboard},
            color_targets=[floor_frame],
            extent=(FLOOR_SIDE, FLOOR_SIDE),
            vertex_count=3,
        )
    except BaseException:
        _report(lambda: {"failure": "the producer: " + traceback.format_exc()})
        raise
    return _send_the_rendered_frame_each_tick(video_to_downstream, floor_frame)


@node(execution="continuous", interval_ms=10)
def FloorThroughTheChainFrameProducer(
    *,
    video_to_downstream: OutputPin[
        Annotated[Texture, TexturePixelFormats("rgba8_unorm")]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """The floor through a trilinear anisotropic sampler over the filled
    chain."""
    return _floor_frame_producer(video_to_downstream, ctx, "linear")


@node(execution="continuous", interval_ms=10)
def FloorFromLevelZeroFrameProducer(
    *,
    video_to_downstream: OutputPin[
        Annotated[Texture, TexturePixelFormats("rgba8_unorm")]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """The floor through the same sampler reading level 0 alone: the control
    that shows the far rows alias without the chain."""
    return _floor_frame_producer(video_to_downstream, ctx, "base_level_only")


@node(execution="continuous", interval_ms=10)
def FloorRowsCpuReader(
    *,
    video_from_upstream: InputPin[Annotated[Texture, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads the first floor frame it is handed through `cpu()` and reports
    the red channel's mean and standard deviation along each far row."""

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
            far_rows = pixels[FAR_FLOOR_ROWS.start : FAR_FLOOR_ROWS.stop, :, 0].astype(
                numpy.float64
            )
            return {
                "shape": list(pixels.shape),
                "far_row_red_means": far_rows.mean(axis=1).tolist(),
                "far_row_red_deviations": far_rows.std(axis=1).tolist(),
            }

        _report(observe)

    return each_frame


@node.meta(
    description="Mip chain fills, samplers and level draws a Python node cannot ask for"
)
@node(execution="manual")
def MipChainRefusalProbe(*, ctx: RuntimeContextFullAccess) -> None:
    """A fill of a texture with no chain or one never written, a sampler for a
    binding the shaders do not declare or with an anisotropy no device serves,
    and a draw naming levels for fewer targets than it renders into are each
    refused by name."""

    def observe() -> dict:
        gpu = ctx.gpu_full_access
        single_level = gpu.acquire_texture(
            64, 64, COLOR_ATTACHMENT_FORMAT, COLOR_TARGET_TEXTURE_USAGE
        )
        never_written = gpu.acquire_texture(
            64,
            64,
            COLOR_ATTACHMENT_FORMAT,
            ["render_attachment", "texture_binding"],
            mip_level_count=7,
        )

        def floor_kernel_sampling(samplers) -> None:
            gpu.create_graphics_kernel(
                color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
                vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
                fragment_source=GRAZING_FLOOR_FRAGMENT_SLANG,
                label="python-refused-sampler",
                samplers=samplers,
            )

        checkerboard = gpu.create_graphics_kernel(
            color_attachment_formats=[COLOR_ATTACHMENT_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_VERTEX_SLANG,
            fragment_source=CHECKERBOARD_FRAGMENT_SLANG,
            label="python-checkerboard-refusals",
        )
        return {
            "fill_of_one_level": _refusal_of(lambda: gpu.fill_mip_chain(single_level)),
            "fill_never_written": _refusal_of(
                lambda: gpu.fill_mip_chain(never_written)
            ),
            "sampler_for_an_undeclared_binding": _refusal_of(
                lambda: floor_kernel_sampling({"wall_texture": {}})
            ),
            "anisotropy_no_device_serves": _refusal_of(
                lambda: floor_kernel_sampling({"floor_texture": {"anisotropy": 3}})
            ),
            "levels_for_fewer_targets": _refusal_of(
                lambda: checkerboard.draw(
                    bindings={},
                    color_targets=[never_written],
                    extent=(8, 8),
                    vertex_count=3,
                    color_target_mip_levels=[3, 0],
                )
            ),
        }

    _report(observe)
