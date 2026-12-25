# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The nodes of the Bloom test: a source of two bright squares on gray, in light and in sRGB, with
a mask over the right one, and a node that reports the pixels it reads."""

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

WIDTH, HEIGHT = 96, 48
SQUARE_SIDE = 8
SQUARE_TOP = 20
LEFT_SQUARE_LEFT, RIGHT_SQUARE_LEFT = 20, WIDTH - 20 - SQUARE_SIDE
#: How bright the squares and what is around them are, in light.
SQUARE_LIGHT, AROUND_LIGHT = 16.0, 0.25
#: And in the sRGB picture's 8-bit levels.
SQUARE_LEVEL, AROUND_LEVEL = 255, 64
PICTURES_BEFORE_REPORTING = 8


def two_squares(square: float, around: float, opaque: float, dtype: type) -> numpy.ndarray:
    picture = numpy.full((HEIGHT, WIDTH, 4), around, dtype=dtype)
    for left in (LEFT_SQUARE_LEFT, RIGHT_SQUARE_LEFT):
        picture[SQUARE_TOP : SQUARE_TOP + SQUARE_SIDE, left : left + SQUARE_SIDE] = square
    picture[..., 3] = opaque
    return picture


def the_light() -> numpy.ndarray:
    return two_squares(SQUARE_LIGHT, AROUND_LIGHT, 1.0, numpy.float16)


def the_srgb() -> numpy.ndarray:
    return two_squares(SQUARE_LEVEL, AROUND_LEVEL, 255, numpy.uint8)


def the_mask() -> numpy.ndarray:
    """White over the right half."""
    mask = numpy.zeros((HEIGHT, WIDTH, 4), dtype=numpy.uint8)
    mask[:, WIDTH // 2 :] = 255
    return mask


@node.meta(description="Writes two bright squares, in light and in sRGB, and a mask over the right one.")
@node(execution="continuous", interval_ms=30)
def TwoBrightSquares(
    *,
    light: OutputPin[Annotated[Texture, TexturePixelFormats("rgba16_float")]],
    srgb: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
    mask: OutputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    # The mask first, so a bloom has it by the time the light it covers arrives.
    written_by_pin = [
        (pin, NodeOutputTextureRing(texture_format, ["texture_binding"]), pixels)
        for pin, texture_format, pixels in (
            (mask, "rgba8_unorm", the_mask()),
            (light, "rgba16_float", the_light()),
            (srgb, "rgba8_unorm", the_srgb()),
        )
    ]

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        for pin, ring, pixels in written_by_pin:
            slot = ring.next_texture_for_this_frame(ctx.gpu_limited_access, WIDTH, HEIGHT)
            slot.lock(read_only=False)
            try:
                slot.as_numpy()[:HEIGHT, :WIDTH] = pixels
            finally:
                slot.unlock()
            pin.write(TextureToWrite.of_texture(slot, ColorInfo()))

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
