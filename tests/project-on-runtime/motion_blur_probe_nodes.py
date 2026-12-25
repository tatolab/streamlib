# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The nodes of the Motion Blur test: a source of two bright squares on black that both move right,
in light and in sRGB, with their motion, their depth and a mask over the right one, and a node that
reports the pixels it reads."""

import json
import traceback
from typing import Annotated, Callable

import numpy
from tatolab.sdk import (
    ColorInfo,
    Input,
    InputPin,
    NodeOutputTextureRing,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    log,
    node,
)

WIDTH, HEIGHT = 160, 64
SQUARE_SIDE = 24
SQUARE_TOP = 20
LEFT_SQUARE_LEFT, RIGHT_SQUARE_LEFT = 24, 112
#: How far each square moves to the right in a picture, in pixels.
MOVED = 16.0
#: How bright the squares are, in light and in the sRGB picture's 8-bit levels.
SQUARE_LIGHT, SQUARE_LEVEL = 4.0, 255
PICTURES_BEFORE_REPORTING = 8


def of_the_squares(value: "float | tuple[float, ...]", channels: int, dtype: type) -> numpy.ndarray:
    """`value` over both squares, and 0 around them."""
    picture = numpy.zeros((HEIGHT, WIDTH, channels), dtype=dtype)
    for left in (LEFT_SQUARE_LEFT, RIGHT_SQUARE_LEFT):
        picture[SQUARE_TOP : SQUARE_TOP + SQUARE_SIDE, left : left + SQUARE_SIDE] = value
    return picture


def the_light() -> numpy.ndarray:
    light = of_the_squares(SQUARE_LIGHT, 4, numpy.float16)
    light[..., 3] = 1.0
    return light


def the_srgb() -> numpy.ndarray:
    srgb = of_the_squares(SQUARE_LEVEL, 4, numpy.uint8)
    srgb[..., 3] = 255
    return srgb


def the_mask() -> numpy.ndarray:
    """White over the right half."""
    mask = numpy.zeros((HEIGHT, WIDTH, 4), dtype=numpy.uint8)
    mask[:, WIDTH // 2 :] = 255
    return mask


@node.meta(description="Writes two bright squares that move right, with their motion, depth and a mask over the right one.")
@node(execution="continuous", interval_ms=30)
def TwoMovingSquares(
    *,
    light: OutputPin[Annotated[Texture, TexturePixelFormats("rgba16_float")]],
    srgb: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    motion: OutputPin[Annotated[Texture, TexturePixelFormats("rg16_float")]],
    depth: OutputPin[Annotated[Texture, TexturePixelFormats("r32_float")]],
    mask: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    # The pictures first, so a blur has each before the motion it is to wait for.
    written_by_pin = [
        (pin, NodeOutputTextureRing(texture_format, ["texture_binding"]), pixels)
        for pin, texture_format, pixels in (
            (light, "rgba16_float", the_light()),
            (srgb, "rgba8_unorm", the_srgb()),
            (mask, "rgba8_unorm", the_mask()),
            (depth, "r32_float", (0.2 + of_the_squares(0.5, 1, numpy.float32))[..., 0]),
            (motion, "rg16_float", of_the_squares((MOVED, 0.0), 2, numpy.float16)),
        )
    ]

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        # One time for all of them, which says they are of one picture.
        time = ctx.time
        for pin, ring, pixels in written_by_pin:
            slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, WIDTH, HEIGHT)
            slot.lock(read_only=False)
            try:
                held = slot.as_numpy()
                held[:HEIGHT, :WIDTH] = pixels.reshape(HEIGHT, WIDTH, *held.shape[2:])
            finally:
                slot.unlock()
            pin.write(TextureToWrite.of_texture(slot, ColorInfo()), timestamp_ns=time)

    return each_frame


@node.meta(description="Reports the pixels of a picture once several arrived.")
@node(execution="reactive")
def ReportsPixels(
    *,
    picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    marker: Input[str] = Input(""),
) -> Callable[[RuntimeContextLimitedAccess], None]:
    pictures_read = 0

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal pictures_read
        del ctx
        frame = picture.read()
        if frame is None:
            return
        pictures_read += 1
        if pictures_read != PICTURES_BEFORE_REPORTING:
            return
        try:
            with frame.cpu() as pixels:
                observation = {"format": frame.format, "pixels": numpy.asarray(pixels, dtype=numpy.float64).tolist()}
        except BaseException:  # noqa: BLE001 — reported for the asserting test
            observation = {"failure": traceback.format_exc()}
        log.info(f"MARKER:{marker.get()} " + json.dumps(observation))

    return each_frame
